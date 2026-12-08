// SPDX-License-Identifier: GPL-2.0-or-later

//! Compare the archived xdg-foreign export registry and native effect ordering.

use std::ffi::{CString, c_char, c_int, c_void};
use std::{fs, path::Path, process::Command};

const PIN: &str = "9134e3a5869ce232bf95b77519005865747ba603";
const EVENTS: usize = 192;
type Replay = unsafe extern "C" fn(c_int, u32, *mut u32) -> usize;

// SAFETY: Linux dynamic loader signatures.
unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlclose(handle: *mut c_void) -> c_int;
}

fn archive(path: &str) -> String {
    let source = Command::new("git")
        .args(["show", &format!("{PIN}:{path}")])
        .output()
        .expect("read archived Mutter");
    assert!(source.status.success());
    String::from_utf8(source.stdout).expect("UTF-8 source")
}

fn build_fixture(body: &str, helper: &str, port: bool) -> CString {
    let directory = Path::new("build/wayland-xdg-foreign-parity");
    fs::create_dir_all(directory).expect("fixture directory");
    let tree = if port { "current" } else { "original" };
    let source = directory.join(format!("{tree}.c"));
    let library = directory.join(format!("{tree}.so"));
    fs::write(
        &source,
        format!(
            "#define PORT {}\n{HEADER}\n{helper}\n{body}\n{DRIVER}",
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
            "-Wl,--exclude-libs,ALL,--gc-sections,-z,defs",
            "-Wl,--wrap=g_rand_new,--wrap=g_rand_free,--wrap=g_rand_int_range",
            "-Wl,--wrap=g_hash_table_insert,--wrap=g_hash_table_remove",
        ])
        .arg(source);
    if port {
        compiler.arg(
            std::env::var_os("GR8_WORKAREA_ARCHIVE")
                .unwrap_or_else(|| "build/mutter/src/libgr8-workarea.a".into()),
        );
    }
    assert!(
        compiler
            .args(flags.split_whitespace())
            .arg("-lm")
            .arg("-o")
            .arg(&library)
            .status()
            .expect("compile xdg-foreign fixtures")
            .success()
    );
    CString::new(library.as_os_str().as_encoded_bytes()).expect("fixture pathname")
}

fn main() {
    let pinned = archive("src/wayland/meta-wayland-xdg-foreign.c");
    let old = pinned
        .find("#define META_XDG_FOREIGN_HANDLE_LENGTH")
        .unwrap();
    let utilities = archive("src/core/util.c");
    let (_, generator) = utilities.split_once("\nmeta_generate_random_id (").unwrap();
    let (body, _) = generator.split_once("\n}\n").unwrap();
    let helper = format!("static char *\nmeta_generate_random_id ({body}\n}}\n");
    let port = fs::read_to_string("mutter/src/wayland/meta-wayland-xdg-foreign.c")
        .expect("read native adapter");
    let new = port.find("typedef struct _MetaWaylandXdgExported").unwrap();
    let paths = [
        build_fixture(&pinned[old..], &helper, false),
        build_fixture(&port[new..], "", true),
    ];
    // SAFETY: Both libraries expose the specified replay ABI. The trace is
    // writable during replay, and each symbol is used before its dlclose.
    unsafe {
        let handles = paths.map(|path| dlopen(path.as_ptr(), 2));
        let replay = handles.map(|handle| {
            assert!(!handle.is_null());
            let symbol = dlsym(handle, c"replay".as_ptr());
            assert!(!symbol.is_null());
            std::mem::transmute::<*mut c_void, Replay>(symbol)
        });
        let compare = |mode, seed| {
            let traces = replay.map(|run| {
                let mut events = [0; EVENTS];
                let len = run(mode, seed, events.as_mut_ptr());
                events[..len].to_vec()
            });
            assert_eq!(traces[0], traces[1], "mode={mode}, seed={seed}");
        };
        let mut seed = 0xc98a_27f1_u32;
        for _ in 0..128 {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            compare(0, seed);
        }
        for mode in 1..=3 {
            compare(mode, 19);
        }
        for mode in 4..=5 {
            let mut events = [0; EVENTS];
            replay[1](mode, 19, events.as_mut_ptr());
        }
        for handle in handles {
            assert_eq!(dlclose(handle), 0);
        }
    }
    println!("131 archived xdg-foreign lifecycle traces and two Rust retirement cases passed");
}

const HEADER: &str = r#"
#include <glib-object.h>
#include <stdint.h>
#include <string.h>

typedef struct _MetaWaylandXdgForeign MetaWaylandXdgForeign;
typedef struct _MetaWaylandXdgExported MetaWaylandXdgExported;
typedef struct _MetaWaylandXdgImported MetaWaylandXdgImported;
typedef struct { int id; } MetaWindow;
typedef struct { MetaWindow *window; void *role; } MetaWaylandSurface;
typedef struct { MetaWaylandXdgForeign *foreign; void *wayland_display; } MetaWaylandCompositor;
struct wl_client;
struct wl_resource {
    int id;
    void *data;
    void (*destructor)(struct wl_resource *);
};
typedef void (*MetaWaylandResourceFunc)(struct wl_resource *);
typedef void (*DestroyRequest)(struct wl_client *, struct wl_resource *);
typedef void (*ParentRequest)(struct wl_client *, struct wl_resource *, struct wl_resource *);
typedef void (*ExportRequest)(struct wl_client *, struct wl_resource *, uint32_t, struct wl_resource *);
typedef void (*ImportRequest)(struct wl_client *, struct wl_resource *, uint32_t, const char *);
typedef void (*Bind)(struct wl_client *, void *, uint32_t, uint32_t);
struct zxdg_exported_v2_interface { DestroyRequest destroy; };
struct zxdg_imported_v2_interface { DestroyRequest destroy; ParentRequest parent; };
struct zxdg_exporter_v2_interface { DestroyRequest destroy; ExportRequest export; };
struct zxdg_importer_v2_interface { DestroyRequest destroy; ImportRequest import; };
static const int zxdg_exported_v2_interface = 1, zxdg_imported_v2_interface = 2;
static const int zxdg_exporter_v2_interface = 3, zxdg_importer_v2_interface = 4;
enum { META_ZXDG_EXPORTER_V2_VERSION = 1, META_ZXDG_IMPORTER_V2_VERSION = 1 };
enum { WL_DISPLAY_ERROR_INVALID_OBJECT = 0 };
#define META_IS_WAYLAND_XDG_SURFACE(role) ((role) != NULL)
#define META_IS_WAYLAND_XDG_TOPLEVEL(role) ((role) != NULL)

void meta_wayland_xdg_imported_destroy(MetaWaylandXdgImported *imported);
const char *meta_wayland_xdg_exported_get_handle(MetaWaylandXdgExported *exported);

enum {
    RNG_NEW = 1, RNG_FREE, GLOBAL, CONNECT, DISCONNECT, SET_DATA, REGISTER, UNREGISTER,
    DESTROYED, TRANSIENT, LOOKUP, HANDLE, UNMAPPED, ERROR,
};
static struct {
    uint32_t *events;
    size_t count;
    int mode, draws, globals, surface_pins;
    uint32_t seed;
    GRand *random;
    struct wl_resource *retire_during_clear;
    gulong observer_count;
    struct { MetaWaylandSurface *surface; GCallback callback; void *data; } observers[16];
} fixture;

#if PORT
static MetaWaylandSurface *pin_surface(MetaWaylandSurface *surface)
{
    g_assert_nonnull(surface);
    fixture.surface_pins++;
    return surface;
}

static void unpin_surface(MetaWaylandSurface *surface)
{
    g_assert_cmpint(fixture.surface_pins, >, 0);
    fixture.surface_pins--;
}
G_DEFINE_AUTOPTR_CLEANUP_FUNC(MetaWaylandSurface, unpin_surface)
#undef g_object_ref
#define g_object_ref pin_surface
#endif

static void record(uint32_t event, uint32_t value)
{
    g_assert(fixture.count < 192);
    fixture.events[fixture.count++] = event << 16 | value;
}

GRand *__wrap_g_rand_new(void)
{
    g_assert_null(fixture.random);
    fixture.random = g_rand_new_with_seed(fixture.seed);
    record(RNG_NEW, 0);
    return fixture.random;
}

void __real_g_rand_free(GRand *random);
void __wrap_g_rand_free(GRand *random)
{
    g_assert_true(random == fixture.random);
    fixture.random = NULL;
    record(RNG_FREE, 0);
    __real_g_rand_free(random);
}

gint32 __real_g_rand_int_range(GRand *random, gint32 begin, gint32 end);
gint32 __wrap_g_rand_int_range(GRand *random, gint32 begin, gint32 end)
{
    g_assert_true(random == fixture.random);
    g_assert_cmpint(begin, ==, 32);
    g_assert_cmpint(end, ==, 127);
    int draw = fixture.draws++ / 32;
    if (fixture.mode == 1) {
        g_assert_cmpint(draw, <, 4);
        return draw == 2 ? 'b' : 'a';
    }
    return __real_g_rand_int_range(random, begin, end);
}

gboolean __real_g_hash_table_insert(GHashTable *, gpointer, gpointer);
gboolean __wrap_g_hash_table_insert(GHashTable *table, gpointer key, gpointer value)
{
    record(REGISTER, ((const unsigned char *) key)[0]);
    return __real_g_hash_table_insert(table, key, value);
}

gboolean __real_g_hash_table_remove(GHashTable *, gconstpointer);
gboolean __wrap_g_hash_table_remove(GHashTable *table, gconstpointer key)
{
#if PORT
    g_assert_cmpint(fixture.surface_pins, >, 0);
#endif
    record(UNREGISTER, ((const unsigned char *) key)[0]);
    return __real_g_hash_table_remove(table, key);
}

static gulong observe(MetaWaylandSurface *surface, const char *signal,
                     GCallback callback, void *data)
{
    g_assert_cmpstr(signal, ==, "unmapped");
    gulong id = ++fixture.observer_count;
    g_assert_cmpuint(id, <, G_N_ELEMENTS(fixture.observers));
    fixture.observers[id].surface = surface;
    fixture.observers[id].callback = callback;
    fixture.observers[id].data = data;
    record(CONNECT, id);
    return id;
}

static void unobserve(gulong *id, MetaWaylandSurface *surface)
{
    if (*id != 0) {
        g_assert_true(fixture.observers[*id].surface == surface);
        fixture.observers[*id].surface = NULL;
        record(DISCONNECT, *id);
        *id = 0;
    }
}

#undef g_signal_connect
#define g_signal_connect observe
#undef g_clear_signal_handler
#define g_clear_signal_handler unobserve

static MetaWindow *meta_wayland_surface_get_window(MetaWaylandSurface *surface)
{
    return surface->window;
}

static void wl_resource_destroy(struct wl_resource *resource);

static void meta_window_set_transient_for(MetaWindow *window, MetaWindow *parent)
{
    record(TRANSIENT, window->id * 256 + (parent ? parent->id : 0));
    if (!parent && fixture.retire_during_clear) {
        struct wl_resource *resource = g_steal_pointer(&fixture.retire_during_clear);
        wl_resource_destroy(resource);
    }
}

static void *wl_global_create(void *display, const int *interface, int version,
                              void *data, Bind bind)
{
    g_assert_nonnull(display);
    g_assert_nonnull(data);
    g_assert_nonnull(bind);
    g_assert_cmpint(version, ==, 1);
    int stage = ++fixture.globals;
    record(GLOBAL, *interface);
    return fixture.mode == stage + 1 ? NULL : display;
}

static struct wl_resource *wl_resource_create(struct wl_client *client, const int *interface,
                                                uint32_t version, uint32_t id)
{
    g_assert_not_reached();
}

static uint32_t wl_resource_get_version(struct wl_resource *resource) { return 1; }
static void *wl_resource_get_user_data(struct wl_resource *resource) { return resource->data; }

static void wl_resource_set_user_data(struct wl_resource *resource, void *data)
{
    resource->data = data;
    record(SET_DATA, resource->id * 256 + (data != NULL));
}

static void wl_resource_set_implementation(struct wl_resource *resource, const void *interface,
                                            void *data, MetaWaylandResourceFunc destructor)
{
    resource->destructor = destructor;
    wl_resource_set_user_data(resource, data);
}

static void wl_resource_destroy(struct wl_resource *resource)
{
    if (resource->destructor)
        resource->destructor(resource);
}

static void wl_resource_post_error(struct wl_resource *resource, uint32_t code,
                                   const char *message, ...)
{
    g_assert_not_reached();
}
static void wl_client_post_no_memory(struct wl_client *client) { g_assert_not_reached(); }
static void zxdg_exported_v2_send_handle(struct wl_resource *resource, const char *handle)
{
    g_assert_not_reached();
}
static void zxdg_imported_v2_send_destroyed(struct wl_resource *resource)
{
    record(DESTROYED, resource->id * 256 + 2);
}
static void zxdg_imported_v1_send_destroyed(struct wl_resource *resource)
{
    record(DESTROYED, resource->id * 256 + 1);
}
"#;

const DRIVER: &str = r#"
static void copy_handle(MetaWaylandXdgExported *exported, char output[33])
{
    const char *handle = meta_wayland_xdg_exported_get_handle(exported);
    g_assert_cmpuint(strlen(handle), ==, 32);
    memcpy(output, handle, 33);
    for (size_t i = 0; i < 32; i++)
        record(HANDLE, (unsigned char) output[i]);
}

static MetaWaylandXdgImported *try_import(MetaWaylandXdgForeign *foreign,
                                         struct wl_resource *resource, const char *name,
                                         MetaWaylandResourceFunc destroyed)
{
    MetaWaylandXdgImported *imported =
        meta_wayland_xdg_foreign_import(foreign, resource, name, destroyed);
    record(LOOKUP, resource->id * 256 + (imported != NULL));
    wl_resource_set_implementation(resource, &meta_xdg_imported_interface,
                                   imported, xdg_imported_destructor);
    return imported;
}

static void emit_unmapped(MetaWaylandSurface *surface, gulong id)
{
    g_assert_true(fixture.observers[id].surface == surface);
    record(UNMAPPED, surface->window->id);
    ((void (*)(MetaWaylandSurface *, void *)) fixture.observers[id].callback)
        (surface, fixture.observers[id].data);
}

static void assert_cleared_once(struct wl_resource *resource)
{
    size_t clears = 0;
    for (size_t i = 0; i < fixture.count; i++)
        clears += fixture.events[i] == ((SET_DATA << 16) | (resource->id * 256u));
    g_assert_cmpuint(clears, ==, 1);
}

size_t replay(int mode, uint32_t seed, uint32_t events[192])
{
    memset(&fixture, 0, sizeof fixture);
    fixture.mode = mode;
    fixture.seed = seed;
    fixture.events = events;
    MetaWaylandCompositor compositor = { .wayland_display = &compositor };
    gboolean installed = meta_wayland_xdg_foreign_init(&compositor);
    g_assert_cmpint(installed, ==, mode != 2 && mode != 3);
    if (!installed) {
        meta_wayland_xdg_foreign_finalize(&compositor);
        g_assert_null(compositor.foreign);
        g_assert_null(fixture.random);
        return fixture.count;
    }

    MetaWindow parent = { 1 }, other = { 2 }, child = { 3 }, replacement = { 4 };
    MetaWaylandSurface parents[] = { { &parent, &parent }, { &other, &other } };
    MetaWaylandSurface child_surface = { &child, &child };
    MetaWaylandSurface replacement_surface = { &replacement, &replacement };
    struct wl_resource exports[] = { { .id = 1 }, { .id = 2 }, { .id = 3 } };
    struct wl_resource imports[] = { { .id = 4 }, { .id = 5 }, { .id = 6 }, { .id = 7 }, { .id = 8 } };
    struct wl_resource child_resource = { .data = &child_surface };
    struct wl_resource replacement_resource = { .data = &replacement_surface };
    MetaWaylandXdgForeign *foreign = compositor.foreign;
    char handles[3][33];
    for (int i = 0; i < 2; i++)
        copy_handle(meta_wayland_xdg_foreign_export(foreign, &exports[i], &parents[i]), handles[i]);
    g_assert_cmpstr(handles[0], !=, handles[1]);
    MetaWaylandXdgImported *first = try_import(foreign, &imports[0], handles[0],
                                               zxdg_imported_v1_send_destroyed);
    MetaWaylandXdgImported *second = try_import(foreign, &imports[1], handles[0],
                                                zxdg_imported_v2_send_destroyed);
    g_assert_nonnull(first);
    g_assert_nonnull(second);
    meta_wayland_xdg_imported_set_parent_of(first, &child_resource);
    meta_wayland_xdg_imported_set_parent_of(first, NULL);
    meta_wayland_xdg_imported_set_parent_of(first, &replacement_resource);
    emit_unmapped(&replacement_surface, fixture.observer_count);
    meta_wayland_xdg_imported_set_parent_of(second, &child_resource);
    meta_wayland_xdg_imported_set_parent_of(second, &replacement_resource);
    MetaWaylandXdgImported *closed = try_import(foreign, &imports[4], handles[1],
                                                zxdg_imported_v2_send_destroyed);
    g_assert_nonnull(closed);
    meta_wayland_xdg_imported_set_parent_of(closed, &child_resource);
    wl_resource_destroy(&imports[4]);
    g_assert_null(imports[4].data);
    parents[1].role = NULL;
    g_assert_null(try_import(foreign, &imports[2], handles[1], zxdg_imported_v2_send_destroyed));
    parents[1].role = &other;
    if (mode == 4)
        fixture.retire_during_clear = &imports[1];
    else if (mode == 5)
        fixture.retire_during_clear = &exports[0];
    emit_unmapped(&parents[0], 1);
    g_assert_null(fixture.retire_during_clear);
    if (mode >= 4) {
        assert_cleared_once(&exports[0]);
        assert_cleared_once(&imports[1]);
    }
    g_assert_null(exports[0].data);
    g_assert_null(imports[0].data);
    g_assert_null(imports[1].data);
    g_assert_null(try_import(foreign, &imports[3], handles[0], zxdg_imported_v1_send_destroyed));

    copy_handle(meta_wayland_xdg_foreign_export(foreign, &exports[2], &parents[0]), handles[2]);
    g_assert_cmpint(fixture.draws, ==, mode == 1 ? 128 : 96);
    if (mode == 1)
        g_assert_cmpstr(handles[0], ==, handles[2]);
    wl_resource_destroy(&exports[0]);
    wl_resource_destroy(&exports[1]);
    wl_resource_destroy(&exports[2]);
    g_assert_cmpint(fixture.surface_pins, ==, 0);
    meta_wayland_xdg_foreign_finalize(&compositor);
    g_assert_null(compositor.foreign);
    g_assert_null(fixture.random);
    return fixture.count;
}
"#;
