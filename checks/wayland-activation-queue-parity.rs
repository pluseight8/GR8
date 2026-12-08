// SPDX-License-Identifier: GPL-2.0-or-later

//! Compare the archived Wayland activation queue with the Rust owner.

use std::ffi::{CString, c_char, c_int, c_void};
use std::{fs, path::Path, process::Command};

const PIN: &str = "9134e3a5869ce232bf95b77519005865747ba603";
const STEPS: usize = 48;
const EVENTS: usize = 256;

// SAFETY: Linux dynamic loader signatures.
unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlclose(handle: *mut c_void) -> c_int;
}

type Replay = unsafe extern "C" fn(c_int, c_int, *const u8, usize, *mut u32) -> usize;

fn excerpt<'a>(source: &'a str, begin: &str) -> &'a str {
    let position = source.find(begin).expect("start of queue adapter");
    source[position..]
        .split_once("\nstatic const struct xdg_activation_v1_interface activation_interface")
        .expect("end of queue adapter")
        .0
}

fn build_fixture() -> CString {
    let original = Command::new("git")
        .args([
            "show",
            &format!("{PIN}:src/wayland/meta-wayland-activation.c"),
        ])
        .output()
        .expect("read archived Mutter");
    assert!(original.status.success());
    let original = String::from_utf8(original.stdout).expect("UTF-8 archive");
    let original = excerpt(&original, "static void\ncomplete_pending_activate (");
    let original = [
        "complete_pending_activate",
        "on_window_mapped_notify",
        "on_window_unmanaged",
        "add_pending_activate",
        "activation_activate",
    ]
    .into_iter()
    .fold(original.to_owned(), |body, name| {
        body.replace(name, &format!("archived_{name}"))
    });
    let current = fs::read_to_string("mutter/src/wayland/meta-wayland-activation.c")
        .expect("read native adapter");
    let current = excerpt(
        &current,
        "typedef struct\n{\n  gboolean (*dispatch) (MetaWaylandActivation *activation,",
    );
    let build = Path::new("build/wayland-activation-queue-parity");
    fs::create_dir_all(build).expect("fixture directory");
    let source = build.join("queue.c");
    let library = build.join("queue.so");
    fs::write(
        &source,
        format!("{HEADER}\n{original}\n{current}\n{DRIVER}"),
    )
    .expect("write comparison fixture");

    let glib = Command::new("pkg-config")
        .args(["--cflags", "--libs", "gobject-2.0"])
        .output()
        .expect("query GLib");
    assert!(glib.status.success());
    let flags = std::str::from_utf8(&glib.stdout).expect("UTF-8 GLib flags");
    let archive = std::env::var_os("GR8_WORKAREA_ARCHIVE")
        .unwrap_or_else(|| "build/mutter/src/libgr8-workarea.a".into());
    assert!(
        Command::new(std::env::var_os("CC").unwrap_or_else(|| "cc".into()))
            .args([
                "-std=c17",
                "-Wall",
                "-Wextra",
                "-Werror",
                "-Wno-unused-parameter",
                "-fPIC",
                "-shared",
                "-Wl,--exclude-libs,ALL,--gc-sections,-z,defs",
            ])
            .arg(source)
            .arg(archive)
            .args(flags.split_whitespace())
            .arg("-lm")
            .arg("-o")
            .arg(&library)
            .status()
            .expect("compile archived and current queue adapters")
            .success()
    );
    CString::new(library.as_os_str().as_encoded_bytes()).expect("fixture pathname")
}

fn main() {
    let path = build_fixture();
    // SAFETY: The fixture defines both symbols with the declared ABI. Buffers
    // remain live and writable as applicable while the library stays open.
    unsafe {
        let handle = dlopen(path.as_ptr(), 2);
        assert!(!handle.is_null());
        let replay = dlsym(handle, c"replay".as_ptr());
        assert!(!replay.is_null());
        let replay = std::mem::transmute::<*mut c_void, Replay>(replay);
        let compare = |mode, steps: &[u8]| {
            let trace = [0, 1].map(|port| {
                let mut events = [0; EVENTS];
                let count = replay(port, mode, steps.as_ptr(), steps.len(), events.as_mut_ptr());
                events[..count].to_vec()
            });
            assert_eq!(trace[0], trace[1], "mode={mode}, steps={steps:?}");
        };
        let mut seed = 0x2b36_44e5_u32;
        for _ in 0..1024 {
            let steps = std::array::from_fn::<_, STEPS, _>(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (seed >> 24) as u8
            });
            compare(0, &steps);
        }
        compare(1, &[]);
        compare(2, &[]);

        let lifetime = dlsym(handle, c"retire_during_dispatch".as_ptr());
        assert!(!lifetime.is_null());
        let lifetime = std::mem::transmute::<*mut c_void, unsafe extern "C" fn(c_int)>(lifetime);
        for retire_queue in 0..=1 {
            lifetime(retire_queue);
        }
        assert_eq!(dlclose(handle), 0);
    }
    println!(
        "1,026 archived activation queue traces matched; Rust retained its window and cancelled retired requests"
    );
}

const HEADER: &str = r#"
#include <glib-object.h>
#include <stdint.h>
#include <string.h>

typedef struct {
    GObject parent;
    int id;
    gboolean unmanaging, mapped;
} FixtureWindow;
typedef GObjectClass FixtureWindowClass;
G_DEFINE_TYPE(FixtureWindow, fixture_window, G_TYPE_OBJECT)
typedef FixtureWindow MetaWindow;

static guint unmanaged_signal;
static GParamSpec *mapped_property;

static void fixture_window_get_property(GObject *object, guint id, GValue *value,
                                        GParamSpec *spec)
{
    g_assert_cmpuint(id, ==, 1);
    g_value_set_boolean(value, ((MetaWindow *) object)->mapped);
}

static void fixture_window_class_init(FixtureWindowClass *type)
{
    type->get_property = fixture_window_get_property;
    mapped_property = g_param_spec_boolean("mapped", "mapped", "mapped", FALSE, G_PARAM_READABLE);
    g_object_class_install_property(type, 1, mapped_property);
    unmanaged_signal = g_signal_new("unmanaged", G_TYPE_FROM_CLASS(type), G_SIGNAL_RUN_LAST,
                                    0, NULL, NULL, NULL, G_TYPE_NONE, 0);
}

static void fixture_window_init(FixtureWindow *window) { }

typedef struct _Gr8WaylandActivationQueue Gr8WaylandActivationQueue;
typedef struct { void *pending_activations; } MetaWaylandActivation;
typedef MetaWindow MetaWaylandSurface;
struct wl_client;
struct wl_resource { void *data; };

static struct {
    uint32_t *events;
    size_t count;
    gboolean port, nested, finalized;
    int mode, applied;
    MetaWindow *held, *second;
    MetaWaylandActivation activation;
} fixture;

enum { REQUEST = 1, DISPATCH, WATCH, UNWATCH, MAP, UNMANAGE };

static void record(uint32_t effect, uint32_t window, uint32_t value)
{
    g_assert(fixture.count < 256);
    fixture.events[fixture.count++] = effect << 24 | window << 16 | value;
}

static void drive_request(MetaWindow *window, char key);
static void map(MetaWindow *window, gboolean mapped);
static void unmanage(MetaWindow *window);
static void retire_queue(void);

static gboolean maybe_activate(MetaWaylandActivation *activation, MetaWindow *window,
                               const char *token)
{
    int result = !window || window->unmanaging || window->mapped;
    int eligible = window && window->mapped && !window->unmanaging;
    record(DISPATCH, window ? window->id : 0, result * 256 + eligible * 512 + (uint8_t) token[0]);
    if (!eligible)
        return result;

    fixture.applied++;
    if (token[0] == 'n' && !fixture.nested) {
        fixture.nested = TRUE;
        if (fixture.mode == 1) {
            g_object_freeze_notify(G_OBJECT(window));
            map(window, FALSE);
            drive_request(window, 'r');
            drive_request(fixture.second, 's');
            map(fixture.second, TRUE);
        } else if (fixture.mode == 2) {
            unmanage(window);
        } else if (fixture.mode == 3) {
            retire_queue();
        } else if (fixture.mode == 4) {
            g_clear_object(&fixture.held);
            g_assert_false(fixture.finalized);
        }
    }
    return result;
}

static void *wl_resource_get_user_data(struct wl_resource *resource) { return resource->data; }
static MetaWindow *meta_wayland_surface_get_window(MetaWaylandSurface *surface) { return surface; }

static gulong observe(void *window, const char *signal, GCallback callback, void *data)
{
    record(WATCH, ((MetaWindow *) window)->id, strcmp(signal, "unmanaged") == 0);
    return g_signal_connect_data(window, signal, callback, data, NULL, 0);
}

static guint unobserve(void *window, void *data)
{
    guint removed = g_signal_handlers_disconnect_matched(window, G_SIGNAL_MATCH_DATA,
                                                          0, 0, NULL, NULL, data);
    record(UNWATCH, ((MetaWindow *) window)->id, removed);
    return removed;
}

#undef g_signal_connect
#define g_signal_connect observe
#undef g_signal_handlers_disconnect_by_data
#define g_signal_handlers_disconnect_by_data unobserve
"#;

const DRIVER: &str = r#"
static void drive_request(MetaWindow *window, char key)
{
    char token[] = { key, 0 };
    struct wl_resource resource = { &fixture.activation };
    struct wl_resource surface = { window };
    record(REQUEST, window ? window->id : 0, (uint8_t) key);
    if (fixture.port)
        activation_activate(NULL, &resource, token, &surface);
    else
        archived_activation_activate(NULL, &resource, token, &surface);
    token[0] = 0;
}

static void map(MetaWindow *window, gboolean mapped)
{
    if (window->unmanaging || window->mapped == mapped)
        return;
    window->mapped = mapped;
    record(MAP, window->id, mapped);
    g_object_notify_by_pspec(G_OBJECT(window), mapped_property);
}

static void unmanage(MetaWindow *window)
{
    if (window->unmanaging)
        return;
    window->unmanaging = TRUE;
    record(UNMANAGE, window->id, 0);
    g_signal_emit(window, unmanaged_signal, 0);
}

static void start(int port, int mode, uint32_t *events)
{
    fixture.port = port;
    fixture.mode = mode;
    fixture.events = events;
    fixture.count = fixture.applied = 0;
    fixture.nested = fixture.finalized = FALSE;
    fixture.activation.pending_activations = port
        ? (void *) gr8_wayland_activation_queue_new(&fixture.activation, &queue_services)
        : (void *) g_hash_table_new_full(NULL, NULL, NULL, (GDestroyNotify) g_ptr_array_unref);
}

static void retire_queue(void)
{
    if (fixture.port) {
        Gr8WaylandActivationQueue *queue = g_steal_pointer(&fixture.activation.pending_activations);
        gr8_wayland_activation_queue_free(queue);
    } else {
        g_assert_cmpuint(g_hash_table_size(fixture.activation.pending_activations), ==, 0);
        g_clear_pointer(&fixture.activation.pending_activations, g_hash_table_destroy);
    }
}

size_t replay(int port, int mode, const uint8_t *steps, size_t count, uint32_t events[256])
{
    start(port, mode, events);
    MetaWindow *windows[] = {
        g_object_new(fixture_window_get_type(), NULL),
        g_object_new(fixture_window_get_type(), NULL),
    };
    for (int i = 0; i < 2; i++)
        windows[i]->id = i + 1;
    if (mode != 0) {
        fixture.second = windows[1];
        drive_request(windows[0], 'n');
        drive_request(windows[0], 'b');
        map(windows[0], TRUE);
        if (mode == 1) {
            g_assert_cmpint(fixture.applied, ==, 2);
            map(windows[0], TRUE);
            g_object_thaw_notify(G_OBJECT(windows[0]));
        }
        g_assert_cmpint(fixture.applied, ==, mode == 1 ? 3 : 1);
    }
    for (size_t i = 0; i < count; i++) {
        MetaWindow *window = windows[steps[i] & 1];
        switch ((steps[i] >> 1) % 8) {
            case 0: case 1: case 2: case 3:
                drive_request(window, 'a' + steps[i] % 26);
                break;
            case 4: map(window, TRUE); break;
            case 5: map(window, FALSE); break;
            case 6: if (i > count / 2) unmanage(window); break;
            case 7: drive_request(NULL, 'u'); break;
        }
    }
    for (int i = 0; i < 2; i++) {
        unmanage(windows[i]);
        g_object_unref(windows[i]);
    }
    retire_queue();
    return fixture.count;
}

static void finalized(void *data, GObject *object) { fixture.finalized = TRUE; }

void retire_during_dispatch(int retire)
{
    uint32_t events[256];
    start(TRUE, retire ? 3 : 4, events);
    fixture.held = g_object_new(fixture_window_get_type(), NULL);
    MetaWindow *window = fixture.held;
    window->id = 1;
    g_object_weak_ref(G_OBJECT(window), finalized, NULL);
    drive_request(window, 'n');
    drive_request(window, 'b');
    if (retire) {
        MetaWindow *other = g_object_new(fixture_window_get_type(), NULL);
        other->id = 2;
        drive_request(other, 'q');
        map(window, TRUE);
        g_assert_null(fixture.activation.pending_activations);
        g_assert_cmpint(fixture.applied, ==, 1);
        size_t before = fixture.count;
        map(other, TRUE);
        g_assert_cmpuint(fixture.count, ==, before + 1);
        g_object_unref(other);
        g_clear_object(&fixture.held);
    } else {
        window->mapped = TRUE;
        gr8_wayland_activation_queue_drain(fixture.activation.pending_activations, window);
        g_assert_null(fixture.held);
        g_assert_cmpint(fixture.applied, ==, 2);
        retire_queue();
    }
    g_assert_true(fixture.finalized);
}
"#;
