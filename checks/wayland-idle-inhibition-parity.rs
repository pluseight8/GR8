// SPDX-License-Identifier: GPL-2.0-or-later

//! Compare the archived Wayland idle inhibition state machine with GR8.

use std::ffi::{CString, c_char, c_int, c_void};
use std::{fs, path::Path, process::Command};

const PIN: &str = "9134e3a5869ce232bf95b77519005865747ba603";
const STEPS: usize = 32;
const EVENTS: usize = 256;
type Replay = unsafe extern "C" fn(c_int, *const u8, usize, *mut u64) -> usize;

// SAFETY: Linux dynamic loader signatures.
unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlclose(handle: *mut c_void) -> c_int;
}

fn excerpt<'a>(source: &'a str, begin: &str) -> &'a str {
    let position = source.find(begin).expect("state adapter start");
    source[position..]
        .split_once("\nstatic void\nattach_actor (")
        .expect("state adapter end")
        .0
}

fn build_fixture(body: &str, port: bool) -> CString {
    let directory = Path::new("build/wayland-idle-inhibition-parity");
    fs::create_dir_all(directory).expect("fixture directory");
    let tree = if port { "current" } else { "original" };
    let source = directory.join(format!("{tree}.c"));
    let library = directory.join(format!("{tree}.so"));
    fs::write(
        &source,
        format!(
            "#define PORT {}\n{HEADER}\n{body}\n{DRIVER}",
            u8::from(port)
        ),
    )
    .expect("write comparison fixture");

    let glib = Command::new("pkg-config")
        .args(["--cflags", "--libs", "gobject-2.0"])
        .output()
        .expect("query GLib");
    assert!(glib.status.success());
    let flags = std::str::from_utf8(&glib.stdout).expect("UTF-8 GLib flags");
    let mut compiler = Command::new(std::env::var_os("CC").unwrap_or_else(|| "cc".into()));
    compiler
        .args([
            "-std=c17",
            "-Wall",
            "-Wextra",
            "-Werror",
            "-Wno-unused-parameter",
            "-fPIC",
            "-shared",
            "-Wl,-z,defs",
        ])
        .arg(source);
    if port {
        compiler.arg(
            std::env::var_os("GR8_PLACEMENT_OBJECT")
                .unwrap_or_else(|| "build/mutter/src/gr8-placement.o".into()),
        );
    }
    assert!(
        compiler
            .args(flags.split_whitespace())
            .arg("-lm")
            .arg("-o")
            .arg(&library)
            .status()
            .expect("compile idle inhibition adapter")
            .success()
    );
    CString::new(library.as_os_str().as_encoded_bytes()).expect("fixture pathname")
}

fn main() {
    let archive = Command::new("git")
        .args([
            "show",
            &format!("{PIN}:src/wayland/meta-wayland-idle-inhibit.c"),
        ])
        .output()
        .expect("read archived Mutter");
    assert!(archive.status.success());
    let archive = String::from_utf8(archive.stdout).expect("UTF-8 archived source");
    let port = fs::read_to_string("mutter/src/wayland/meta-wayland-idle-inhibit.c")
        .expect("read native adapter");
    let paths = [
        build_fixture(excerpt(&archive, "typedef enum _IdleState"), false),
        build_fixture(
            excerpt(&port, "typedef struct\n{\n  guintptr opaque[5];"),
            true,
        ),
    ];
    // SAFETY: Each library defines the selected function with the declared
    // ABI. The input and output buffers remain live for all calls.
    unsafe {
        let handles = paths.map(|path| dlopen(path.as_ptr(), 2));
        let replay = handles.map(|handle| {
            assert!(!handle.is_null());
            let symbol = dlsym(handle, c"replay".as_ptr());
            assert!(!symbol.is_null());
            std::mem::transmute::<*mut c_void, Replay>(symbol)
        });
        let compare = |mode, steps: &[u8]| {
            let traces = replay.map(|run| {
                let mut events = [0; EVENTS];
                let len = run(mode, steps.as_ptr(), steps.len(), events.as_mut_ptr());
                events[..len].to_vec()
            });
            assert_eq!(traces[0], traces[1], "mode={mode}, steps={steps:?}");
        };
        let mut seed = 0x7d52_9ce3_u32;
        for _ in 0..1024 {
            let steps = std::array::from_fn::<_, STEPS, _>(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (seed >> 24) as u8
            });
            compare(0, &steps);
        }
        for mode in 1..=4 {
            compare(mode, &[]);
        }
        for handle in handles {
            assert_eq!(dlclose(handle), 0);
        }
    }
    println!(
        "1,028 archived idle inhibition traces matched; current retirement releases the session proxy"
    );
}

const HEADER: &str = r#"
#include <glib-object.h>
#include <stdint.h>
#include <string.h>

typedef GObject GDBusProxy;
typedef struct { gboolean inhibit, cancelled; uint32_t cookie; } GAsyncResult;
typedef struct { gboolean obscured; } MetaSurfaceActor;
typedef void MetaWaylandSurface;
struct wl_client;
struct wl_resource { void *data; };

typedef void (*Reply)(GObject *, GAsyncResult *, void *);
enum { QUERY = 1, INHIBIT, UNINHIBIT, DISCONNECT, RETIRE, COMPLETE, DESTROY, LOST_TARGET };
#define G_DBUS_PROXY(object) (object)
#define G_DBUS_CALL_FLAGS_NONE 0
#define G_IO_ERROR (g_quark_from_static_string("fixture-error"))
#define G_IO_ERROR_CANCELLED 1

static struct {
    uint64_t *events;
    size_t count;
    void *inhibitor;
    struct wl_resource resource;
    MetaSurfaceActor actor;
    GDBusProxy *proxy;
    Reply reply;
    gboolean inhibit_reply, proxy_created, finalized, resource_alive;
} fixture;

static void record(uint64_t effect, uint32_t value)
{
    g_assert(fixture.count < 256);
    fixture.events[fixture.count++] = effect << 32 | value;
}

static void clear_handler(gulong *id, void *owner)
{
    if (*id != 0) {
        g_assert_nonnull(owner);
        record(DISCONNECT, *id);
        *id = 0;
    }
}

#undef g_clear_signal_handler
#define g_clear_signal_handler clear_handler

static void free_inhibitor(void *inhibitor)
{
    g_assert_true(inhibitor == fixture.inhibitor);
    record(RETIRE, 0);
    fixture.inhibitor = NULL;
    g_free(inhibitor);
}

#undef g_free
#define g_free free_inhibitor

static void proxy_finalized(void *data, GObject *object)
{
    g_assert_true(object == fixture.proxy);
    fixture.proxy = NULL;
    fixture.finalized = TRUE;
}

static gboolean cancelled(GAsyncResult *reply, GError **error)
{
    if (!reply->cancelled)
        return FALSE;
    g_set_error_literal(error, G_IO_ERROR, G_IO_ERROR_CANCELLED, "cancelled");
    return TRUE;
}

static GDBusProxy *g_dbus_proxy_new_finish(GAsyncResult *reply, GError **error)
{
    if (cancelled(reply, error))
        return NULL;
    g_assert_null(fixture.proxy);
    fixture.proxy = g_object_new(G_TYPE_OBJECT, NULL);
    fixture.proxy_created = TRUE;
    g_object_weak_ref(fixture.proxy, proxy_finalized, NULL);
    return fixture.proxy;
}

static GVariant *g_dbus_proxy_call_finish(GDBusProxy *proxy, GAsyncResult *reply, GError **error)
{
    g_assert_true(proxy == fixture.proxy);
    if (cancelled(reply, error))
        return NULL;
    return g_variant_ref_sink(reply->inhibit ? g_variant_new("(u)", reply->cookie)
                                            : g_variant_new("()"));
}

static void g_dbus_proxy_call(GDBusProxy *proxy, const char *method, GVariant *args,
                              int flags, int timeout, void *cancel, Reply reply, void *data)
{
    g_assert_true(proxy == fixture.proxy);
    g_assert_true(data == fixture.inhibitor);
    g_assert_null(fixture.reply);
    g_assert_cmpint(flags, ==, G_DBUS_CALL_FLAGS_NONE);
    g_assert_cmpint(timeout, ==, -1);
    g_assert_null(cancel);
    fixture.reply = reply;
    fixture.inhibit_reply = strcmp(method, "Inhibit") == 0;
    if (fixture.inhibit_reply) {
        const char *app, *reason;
        g_variant_get(args, "(&s&s)", &app, &reason);
        g_assert_cmpstr(app, ==, "mutter");
        g_assert_cmpstr(reason, ==, "idle-inhibit");
        record(INHIBIT, 0);
    } else {
        uint32_t cookie;
        g_assert_cmpstr(method, ==, "UnInhibit");
        g_variant_get(args, "(u)", &cookie);
        record(UNINHIBIT, cookie);
    }
    g_variant_unref(g_variant_ref_sink(args));
}

static gboolean meta_surface_actor_is_effectively_obscured(MetaSurfaceActor *actor)
{
    g_assert_true(actor == &fixture.actor);
    record(QUERY, actor->obscured);
    return actor->obscured;
}

static void *wl_resource_get_user_data(struct wl_resource *resource) { return resource->data; }
static void wl_resource_destroy(struct wl_resource *resource);
"#;

const DRIVER: &str = r#"
static void wl_resource_destroy(struct wl_resource *resource)
{
    g_assert_true(fixture.resource_alive);
    fixture.resource_alive = FALSE;
    record(DESTROY, 0);
    idle_inhibitor_destructor(resource);
    resource->data = NULL;
}

static void start(uint64_t *events)
{
    memset(&fixture, 0, sizeof fixture);
    fixture.events = events;
    fixture.resource_alive = TRUE;
    fixture.actor.obscured = TRUE;
    MetaWaylandIdleInhibitor *inhibitor = g_new0(MetaWaylandIdleInhibitor, 1);
    fixture.inhibitor = fixture.resource.data = inhibitor;
    fixture.reply = inhibitor_proxy_completed;
    inhibitor->surface = (MetaWaylandSurface *) &fixture;
    inhibitor->actor = &fixture.actor;
    inhibitor->is_obscured_changed_handler = 1;
    inhibitor->actor_destroyed_handler_id = 2;
    inhibitor->actor_changed_handler_id = 3;
    inhibitor->surface_destroy_handler_id = 4;
#if PORT
    gr8_idle_inhibition_init(&inhibitor->session, inhibitor, TRUE, &idle_inhibition_services);
#else
    inhibitor->resource = &fixture.resource;
#endif
}

static void visibility(gboolean obscured)
{
    fixture.actor.obscured = obscured;
    MetaWaylandIdleInhibitor *inhibitor = fixture.inhibitor;
    if (inhibitor && inhibitor->actor)
        is_obscured_changed(&fixture.actor, NULL, inhibitor);
}

static void lose_target(gboolean surface)
{
    MetaWaylandIdleInhibitor *inhibitor = fixture.inhibitor;
    if (surface && inhibitor && inhibitor->surface) {
        record(LOST_TARGET, TRUE);
        on_surface_destroyed(inhibitor->surface, inhibitor);
    } else if (!surface && inhibitor && inhibitor->actor) {
        record(LOST_TARGET, FALSE);
        on_actor_destroyed(inhibitor->actor, inhibitor);
    }
}

static void complete(gboolean cancel, uint32_t cookie)
{
    Reply callback = fixture.reply;
    if (!callback)
        return;
    fixture.reply = NULL;
    record(COMPLETE, cancel);
    GAsyncResult result = { fixture.inhibit_reply, cancel, cookie };
    callback(fixture.proxy, &result, fixture.inhibitor);
}

static void destroy_resource(void)
{
    if (fixture.resource_alive)
        idle_inhibit_destroy(NULL, &fixture.resource);
}

size_t replay(int mode, const uint8_t *steps, size_t count, uint64_t events[256])
{
    start(events);
    if (mode == 1) {
        destroy_resource();
        complete(FALSE, 0);
    } else if (mode == 2) {
        visibility(FALSE);
        complete(FALSE, 0);
        destroy_resource();
        complete(FALSE, UINT32_MAX);
        complete(FALSE, 0);
    } else if (mode == 3) {
        visibility(FALSE);
        complete(FALSE, 0);
        complete(FALSE, 0x80000000);
        visibility(TRUE);
        visibility(FALSE);
        complete(FALSE, 0);
    } else if (mode == 4) {
        complete(TRUE, 0);
        visibility(FALSE);
    }
    for (size_t i = 0; i < count; i++) {
        uint8_t step = steps[i];
        switch (step % 8) {
            case 0: case 1: case 2: complete(FALSE, 0xffff0000 | step); break;
            case 3: case 4: visibility(FALSE); break;
            case 5: visibility(TRUE); break;
            case 6: if (i > count / 2) lose_target((step >> 3) & 1); break;
            case 7: if (i > count / 2) destroy_resource(); break;
        }
    }
    destroy_resource();
    for (int i = 0; fixture.reply && i < 3; i++)
        complete(FALSE, 0);
    g_assert_null(fixture.reply);
    if (mode == 4) {
        g_assert_nonnull(fixture.inhibitor);
        // Both machines retain failed initialization after Wayland teardown.
        // Reset the isolated fixture without counting its manual cleanup.
        free_inhibitor(fixture.inhibitor);
        fixture.count--;
    }
    g_assert_null(fixture.inhibitor);
    if (fixture.proxy_created) {
#if PORT
        g_assert_true(fixture.finalized);
#else
        g_assert_false(fixture.finalized);
        g_object_unref(fixture.proxy);
#endif
    }
    return fixture.count;
}
"#;
