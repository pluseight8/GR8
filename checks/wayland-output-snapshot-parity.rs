// SPDX-License-Identifier: GPL-2.0-or-later

//! Compare output publication through the archived and current Mutter handlers.

use std::{
    ffi::{CStr, CString, c_char, c_int, c_uint, c_void},
    fs, mem,
    path::Path,
    process::Command,
};

// SAFETY: Linux loader APIs with a live local fixture. GLib frees its result.
#[link(name = "dl")]
#[link(name = "glib-2.0")]
unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(library: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlclose(library: *mut c_void) -> c_int;
    fn g_free(memory: *mut c_void);
}

fn block<'a>(source: &'a str, signature: &str) -> &'a str {
    let tail = &source[source.rfind(signature).expect("find output handler")..];
    &tail[..tail.find("\n}\n").expect("find output handler end") + 3]
}

fn fixture() -> CString {
    let path = "src/wayland/meta-wayland-outputs.c";
    let original = Command::new("git")
        .args(["show", &format!("9134e3a58:{path}")])
        .output()
        .unwrap();
    assert!(original.status.success());
    let original = String::from_utf8(original.stdout).unwrap();
    let port = fs::read_to_string(format!("mutter/{path}")).unwrap();
    let types = "typedef struct\n{\n  MtkRectangle layout;";
    let start = port.find(types).unwrap();
    let (api, _) = port[start..]
        .split_once("struct _MetaWaylandOutput\n")
        .unwrap();
    let mut source = format!("{HEAD}{api}{SERVICES}");
    for signature in [
        "static enum wl_output_subpixel\nmeta_subpixel_order_to_wl_output_subpixel (",
        "static enum wl_output_transform\nwl_output_transform_from_transform (",
        "static gboolean\nis_xwayland_resource (",
        "static void\nmaybe_scale_for_xwayland (",
    ] {
        source.push_str(block(&original, signature));
    }
    source.push_str(block(
        &original,
        "static void\nmeta_wayland_output_update_xwayland_effective_scale (",
    ));
    source.push_str(block(&port, "static void\ndetach_output_resource ("));
    for (signature, name) in [
        (
            "const GList *\nmeta_wayland_output_get_resources (",
            "meta_wayland_output_get_resources",
        ),
        (
            "MetaMonitor *\nmeta_wayland_output_get_monitor (",
            "meta_wayland_output_get_monitor",
        ),
        (
            "MetaMonitorMode *\nmeta_wayland_output_get_monitor_mode (",
            "meta_wayland_output_get_monitor_mode",
        ),
        (
            "static gboolean\nxwayland_scale_changed (",
            "xwayland_scale_changed",
        ),
        ("static void\nsend_output_events (", "send_output_events"),
        (
            "static void\nsend_xdg_output_events (",
            "send_xdg_output_events",
        ),
        (
            "static void\nmeta_wayland_output_set_monitor (",
            "meta_wayland_output_set_monitor",
        ),
        (
            "static void\noutput_resource_destroy (",
            "output_resource_destroy",
        ),
        ("static void\nbind_output (", "bind_output"),
        (
            "static void\nmeta_xdg_output_destructor (",
            "meta_xdg_output_destructor",
        ),
        (
            "static void\nmeta_xdg_output_manager_get_xdg_output (",
            "meta_xdg_output_manager_get_xdg_output",
        ),
        (
            "static void\nwayland_output_update_for_output (",
            "wayland_output_update_for_output",
        ),
        (
            "static void\nmake_output_resources_inert (",
            "make_output_resources_inert",
        ),
        ("static void\nmake_output_inert (", "make_output_inert"),
        (
            "static void\nmeta_wayland_output_finalize (",
            "meta_wayland_output_finalize",
        ),
    ] {
        let mut body = block(&original, signature).replace(name, &format!("old_{name}"));
        for called in [
            "xwayland_scale_changed",
            "send_output_events",
            "send_xdg_output_events",
            "meta_wayland_output_set_monitor",
            "make_output_resources_inert",
            "output_resource_destroy",
            "meta_xdg_output_destructor",
        ] {
            if name != called {
                body = body.replace(called, &format!("old_{called}"));
            }
        }
        source.push_str(&body);
        source.push_str(block(&port, signature));
    }
    source.push_str(block(&port, "static void\nmeta_wayland_output_init ("));
    source.push_str(DRIVER);

    let directory = Path::new("build/wayland-output-snapshot-parity");
    fs::create_dir_all(directory).unwrap();
    let fixture = directory.join("fixture.c");
    let library = directory.join("fixture.so");
    fs::write(&fixture, source).unwrap();
    let flags = Command::new("pkg-config")
        .args(["--cflags", "--libs", "gobject-2.0"])
        .output()
        .unwrap();
    assert!(flags.status.success());
    let placement = std::env::var_os("GR8_PLACEMENT_OBJECT")
        .unwrap_or_else(|| "build/mutter/src/gr8-placement.o".into());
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
            .arg(fixture)
            .arg(placement)
            .arg(archive)
            .args(
                std::str::from_utf8(&flags.stdout)
                    .unwrap()
                    .split_whitespace()
            )
            .args(["-lm", "-o"])
            .arg(&library)
            .status()
            .unwrap()
            .success()
    );
    CString::new(library.as_os_str().as_encoded_bytes()).unwrap()
}

fn main() {
    let path = fixture();
    // SAFETY: The fixture defines this driver and returns a GLib C string.
    unsafe {
        let library = dlopen(path.as_ptr(), 2);
        assert!(!library.is_null());
        let symbol = dlsym(library, c"run_output_snapshot".as_ptr());
        assert!(!symbol.is_null());
        let run: unsafe extern "C" fn(c_uint, c_int) -> *mut c_char = mem::transmute(symbol);
        for seed in 0..256 {
            let original = run(seed, 0);
            let candidate = run(seed, 1);
            assert!(!original.is_null() && !candidate.is_null());
            assert_eq!(
                CStr::from_ptr(candidate),
                CStr::from_ptr(original),
                "Wayland output trace {seed:#x}",
            );
            g_free(original.cast());
            g_free(candidate.cast());
        }
        for name in [c"check_mode_lifetime", c"check_binding_publication"] {
            let verify = dlsym(library, name.as_ptr());
            assert!(!verify.is_null());
            let verify: unsafe extern "C" fn() = mem::transmute(verify);
            verify();
        }
        assert_eq!(dlclose(library), 0);
    }
    println!("256 output binding and update sequences matched Mutter 51.1; retirement passed");
}

const HEAD: &str = r#"
#include <glib-object.h>
#include <math.h>
#include <stdarg.h>
#include <stdint.h>

struct wl_client;
struct wl_resource;
typedef struct _MetaWaylandOutput MetaWaylandOutput;
enum { WL_OUTPUT_DONE_SINCE_VERSION = 2, NO_XDG_OUTPUT_DONE_SINCE_VERSION = 3 };

typedef struct { int x, y, width, height; } MtkRectangle;
typedef enum {
  MTK_MONITOR_TRANSFORM_NORMAL, MTK_MONITOR_TRANSFORM_90,
  MTK_MONITOR_TRANSFORM_180, MTK_MONITOR_TRANSFORM_270,
  MTK_MONITOR_TRANSFORM_FLIPPED, MTK_MONITOR_TRANSFORM_FLIPPED_90,
  MTK_MONITOR_TRANSFORM_FLIPPED_180, MTK_MONITOR_TRANSFORM_FLIPPED_270,
} MtkMonitorTransform;
typedef GObject MetaMonitorMode;
typedef struct {
  MtkRectangle layout;
  MtkMonitorTransform transform;
  float scale;
} MetaLogicalMonitor;
typedef struct {
  MetaLogicalMonitor logical;
  MetaMonitorMode *mode, *preferred;
  int id;
} MetaMonitor;
"#;

const SERVICES: &str = r#"
enum wl_output_transform {
  WL_OUTPUT_TRANSFORM_NORMAL, WL_OUTPUT_TRANSFORM_90,
  WL_OUTPUT_TRANSFORM_180, WL_OUTPUT_TRANSFORM_270,
  WL_OUTPUT_TRANSFORM_FLIPPED, WL_OUTPUT_TRANSFORM_FLIPPED_90,
  WL_OUTPUT_TRANSFORM_FLIPPED_180, WL_OUTPUT_TRANSFORM_FLIPPED_270,
};
typedef enum {
  META_SUBPIXEL_ORDER_UNKNOWN, META_SUBPIXEL_ORDER_NONE, META_SUBPIXEL_ORDER_HORIZONTAL_RGB,
  META_SUBPIXEL_ORDER_HORIZONTAL_BGR, META_SUBPIXEL_ORDER_VERTICAL_RGB, META_SUBPIXEL_ORDER_VERTICAL_BGR,
} MetaSubpixelOrder;
enum wl_output_subpixel {
  WL_OUTPUT_SUBPIXEL_UNKNOWN, WL_OUTPUT_SUBPIXEL_NONE, WL_OUTPUT_SUBPIXEL_HORIZONTAL_RGB,
  WL_OUTPUT_SUBPIXEL_HORIZONTAL_BGR, WL_OUTPUT_SUBPIXEL_VERTICAL_RGB, WL_OUTPUT_SUBPIXEL_VERTICAL_BGR,
};
enum {
  OUTPUT_DESTROYED, OUTPUT_BOUND, WL_OUTPUT_MODE_CURRENT = 1, WL_OUTPUT_MODE_PREFERRED = 2,
  WL_OUTPUT_SCALE_SINCE_VERSION = 2,
  WL_OUTPUT_NAME_SINCE_VERSION = 4, WL_OUTPUT_DESCRIPTION_SINCE_VERSION = 4,
  ZXDG_OUTPUT_V1_NAME_SINCE_VERSION = 2, ZXDG_OUTPUT_V1_DESCRIPTION_SINCE_VERSION = 2,
};
#define HAVE_XWAYLAND 1
typedef struct {
  gpointer compositor, client;
  int scale;
} MetaXWaylandManager;
typedef struct { MetaXWaylandManager xwayland_manager; } MetaWaylandCompositor;
struct _MetaWaylandOutput {
  MetaWaylandCompositor *compositor;
  void *global;
  GList *resources, *xdg_output_resources;
  Gr8OutputBindings *bindings;
  Gr8OutputSnapshotState snapshot;
  MtkRectangle layout;
  MtkMonitorTransform transform;
  MetaMonitorMode *mode, *preferred_mode;
  float scale;
  MetaMonitor *monitor;
  int xwayland_scale;
};
struct wl_resource {
  int id, version;
  gpointer client, data;
  void (*destroy) (struct wl_resource *);
};
typedef struct { int width, height; float hz; } ModeInfo;
static GString *trace;
static gboolean candidate;
static guint signals[] = { OUTPUT_DESTROYED, OUTPUT_BOUND };
static struct wl_resource *resource_bank;
static const int wl_output_interface;
static const int zxdg_output_v1_interface;
static const int meta_wl_output_interface;
static const int meta_xdg_output_interface;

G_GNUC_PRINTF (1, 2)
static void note (const char *format, ...) {
  va_list args;
  va_start (args, format);
  g_string_append_vprintf (trace, format, args);
  va_end (args);
}
static void signal_output (MetaWaylandOutput *output, guint id, int detail, ...) {
  if (id == OUTPUT_BOUND) {
    va_list args;
    va_start (args, detail);
    struct wl_resource *resource = va_arg (args, struct wl_resource *);
    va_end (args);
    const GList *resources = candidate ?
      gr8_wayland_output_bindings_list (output->bindings, GR8_WAYLAND_OUTPUT) :
      output->resources;
    g_assert_true (resources->data == resource);
    note ("bound %d;", resource->id);
    return;
  }
  MetaMonitor *monitor = candidate ?
    gr8_wayland_output_snapshot_get (&output->snapshot).monitor : output->monitor;
  note ("removed monitor %d;", monitor->id);
}
#undef g_signal_emit
#define g_signal_emit(...) signal_output (__VA_ARGS__)
#define META_WAYLAND_OUTPUT(object) ((MetaWaylandOutput *) (object))
#undef G_OBJECT_CLASS
#define G_OBJECT_CLASS(klass) (klass)
static void parent_finalize (GObject *object) { note ("finalized;"); }
static GObjectClass parent_class = { .finalize = parent_finalize };
static GObjectClass *meta_wayland_output_parent_class = &parent_class;
static void no_release (void *object) {}
G_DEFINE_AUTOPTR_CLEANUP_FUNC (MetaWaylandOutput, no_release)
G_DEFINE_AUTOPTR_CLEANUP_FUNC (MetaMonitor, no_release)
#undef g_object_ref
#define g_object_ref(object) (object)

static MetaLogicalMonitor *meta_monitor_get_logical_monitor (MetaMonitor *m) { return &m->logical; }
static MtkRectangle meta_logical_monitor_get_layout (MetaLogicalMonitor *m) { return m->layout; }
static MtkMonitorTransform meta_logical_monitor_get_transform (MetaLogicalMonitor *m) { return m->transform; }
static float meta_logical_monitor_get_scale (MetaLogicalMonitor *m) { return m->scale; }
static MetaMonitorMode *meta_monitor_get_current_mode (MetaMonitor *m) { return m->mode; }
static MetaMonitorMode *meta_monitor_get_preferred_mode (MetaMonitor *m) { return m->preferred; }
static const char *meta_monitor_get_vendor (MetaMonitor *m) { return "vendor"; }
static const char *meta_monitor_get_product (MetaMonitor *m) { return NULL; }
static const char *meta_monitor_get_connector (MetaMonitor *m) { return "Virtual-1"; }
static const char *meta_monitor_get_display_name (MetaMonitor *m) { return "Virtual Display"; }
static MetaSubpixelOrder meta_monitor_get_subpixel_order (MetaMonitor *m) { return META_SUBPIXEL_ORDER_NONE; }
static void meta_monitor_get_physical_dimensions (MetaMonitor *m, int *w, int *h) { *w = 300; *h = 200; }
static ModeInfo *mode_info (MetaMonitorMode *m) { return g_object_get_data (m, "mode"); }
static float meta_monitor_mode_get_refresh_rate (MetaMonitorMode *m) { return mode_info (m)->hz; }
static void meta_monitor_mode_get_resolution (MetaMonitorMode *m, int *w, int *h) {
  *w = mode_info (m)->width;
  *h = mode_info (m)->height;
}
static int meta_xwayland_get_effective_scale (MetaXWaylandManager *m) {
  g_assert_nonnull (m->compositor);
  return m->scale;
}
static gpointer wl_resource_get_client (struct wl_resource *r) { return r->client; }
static int wl_resource_get_version (const struct wl_resource *r) { return r->version; }
static gpointer wl_resource_get_user_data (struct wl_resource *r) { return r->data; }
static struct wl_resource *wl_resource_create (struct wl_client *client,
                                               const void *interface,
                                               int version, guint32 id) {
  g_assert_true (interface == &wl_output_interface || interface == &zxdg_output_v1_interface);
  struct wl_resource *resource = &resource_bank[id - 1];
  g_assert_null (resource->destroy);
  g_assert_cmpint (resource->version, ==, version);
  resource->client = client;
  note ("create %u;", id);
  return resource;
}
static void wl_resource_set_implementation (struct wl_resource *resource,
                                            const void *implementation, gpointer data,
                                            void (*destroy) (struct wl_resource *)) {
  g_assert_true (implementation == &meta_wl_output_interface || implementation == &meta_xdg_output_interface);
  resource->data = data;
  resource->destroy = destroy;
  note ("install %d;", resource->id);
}
static void release_resource (struct wl_resource *resource) {
  if (resource->destroy)
    resource->destroy (resource);
  resource->data = NULL;
  resource->destroy = NULL;
  note ("release %d;", resource->id);
}
static void wl_resource_set_user_data (struct wl_resource *r, gpointer data) {
  r->data = data;
  note ("detach %d;", r->id);
}
static void wl_global_remove (void *global) { note ("global remove;"); }
static void wl_global_destroy (void *global) { note ("global destroy;"); }
#define EVENT_NONE(name) static void name (struct wl_resource *r) { note (#name "%d;", r->id); }
#define EVENT_STRING(name) static void name (struct wl_resource *r, const char *s) { note (#name "%d [%s];", r->id, s); }
#define EVENT_PAIR(name) static void name (struct wl_resource *r, int x, int y) { note (#name "%d %d %d;", r->id, x, y); }
EVENT_NONE (wl_output_send_done)
EVENT_NONE (zxdg_output_v1_send_done)
EVENT_STRING (wl_output_send_name)
EVENT_STRING (wl_output_send_description)
EVENT_STRING (zxdg_output_v1_send_name)
EVENT_STRING (zxdg_output_v1_send_description)
EVENT_PAIR (zxdg_output_v1_send_logical_position)
EVENT_PAIR (zxdg_output_v1_send_logical_size)
static void wl_output_send_geometry (struct wl_resource *r,
                                     int x, int y, int w, int h, guint subpixel,
                                     const char *vendor, const char *product, guint transform) {
  note ("geometry %d %d %d %d %d %u %s %s %u;", r->id, x, y, w, h, subpixel, vendor, product, transform);
}
static void wl_output_send_mode (struct wl_resource *r, guint flags, int w, int h, int hz) {
  note ("mode %d %u %d %d %d;", r->id, flags, w, h, hz);
}
static void wl_output_send_scale (struct wl_resource *r, int scale) { note ("scale %d %d;", r->id, scale); }
"#;

const DRIVER: &str = r#"
static void bind_pair (MetaWaylandOutput *output, struct wl_resource *resources,
                       guint i, gboolean port) {
  struct wl_resource *plain = &resources[i];
  struct wl_resource *xdg = &resources[i + 3];
  struct wl_resource manager = { .version = xdg->version };
  void (*bind) (struct wl_client *, void *, guint32, guint32) =
    port ? bind_output : old_bind_output;
  void (*get_xdg) (struct wl_client *, struct wl_resource *, uint32_t, struct wl_resource *) =
    port ? meta_xdg_output_manager_get_xdg_output : old_meta_xdg_output_manager_get_xdg_output;
  bind (plain->client, output, plain->version, plain->id);
  get_xdg (xdg->client, &manager, xdg->id, plain);
}

char *run_output_snapshot (guint seed, gboolean port) {
  MetaWaylandCompositor compositor = { 0 };
  MetaWaylandOutput output = { .compositor = &compositor };
  MetaXWaylandManager *xwayland = &compositor.xwayland_manager;
  struct wl_resource resources[] = {
    { 1, 1, &output, NULL, NULL }, { 2, 2, &output, NULL, NULL }, { 3, 4, xwayland, NULL, NULL },
    { 4, 1, &output, NULL, NULL }, { 5, 2, xwayland, NULL, NULL }, { 6, 3, &output, NULL, NULL },
  };
  ModeInfo infos[] = { {1920, 1080, 59.94f}, {2560, 1440, 60.0f}, {1920, 1080, 120.0f} };
  MetaMonitorMode *modes[G_N_ELEMENTS (infos)];
  MetaMonitor monitors[2] = { { .id = 1 }, { .id = 2 } };
  const float scales[] = { 1.0f, 1.25f, 1.5f, 1.75f, 2.0f, 2.25f };
  void (*set) (MetaWaylandOutput *, MetaMonitor *) =
    port ? meta_wayland_output_set_monitor : old_meta_wayland_output_set_monitor;
  void (*update) (MetaWaylandOutput *, MetaMonitor *) =
    port ? wayland_output_update_for_output : old_wayland_output_update_for_output;
  MetaMonitor *(*monitor) (MetaWaylandOutput *) =
    port ? meta_wayland_output_get_monitor : old_meta_wayland_output_get_monitor;
  MetaMonitorMode *(*mode) (MetaWaylandOutput *) =
    port ? meta_wayland_output_get_monitor_mode : old_meta_wayland_output_get_monitor_mode;
  const GList *(*list) (MetaWaylandOutput *) =
    port ? meta_wayland_output_get_resources : old_meta_wayland_output_get_resources;
  trace = g_string_new (NULL);
  resource_bank = resources;
  candidate = port;
  if (port)
    meta_wayland_output_init (&output);
  g_assert_null (monitor (&output));
  g_assert_null (mode (&output));
  for (guint i = 0; i < G_N_ELEMENTS (modes); i++) {
    modes[i] = g_object_new (G_TYPE_OBJECT, NULL);
    g_object_set_data (modes[i], "mode", &infos[i]);
  }
  guint random = seed + 1;
  for (guint step = 0; step < 12; step++) {
    random ^= random << 13;
    random ^= random >> 17;
    random ^= random << 5;
    // Disabled XWayland has no client resource but retains its last cached scale.
    gboolean x_enabled = (random & 4) != 0;
    xwayland->compositor = x_enabled ? &compositor : NULL;
    xwayland->client = x_enabled ? xwayland : NULL;
    xwayland->scale = 1 + ((random >> 8) % 3);
    MetaMonitor *next = &monitors[step % 2];
    next->logical = (MetaLogicalMonitor) {
      .layout = { (int)(random % 4) * 750 - 1500, (int)((random >> 4) % 3) * 500, 1000, 700 + (int)(random % 2) * 100 },
      .transform = (random >> 7) % 8, .scale = scales[(random >> 5) % G_N_ELEMENTS (scales)],
    };
    next->mode = modes[(random >> 4) % G_N_ELEMENTS (modes)];
    next->preferred = modes[(random >> 9) % G_N_ELEMENTS (modes)];
    if (step == 0) {
      set (&output, next);
      for (guint i = 0; i < 3; i++)
        bind_pair (&output, resources, i, port);
    } else {
      update (&output, next);
    }
    if (step == 5) {
      guint i = seed % 3;
      release_resource (&resources[i]);
      release_resource (&resources[i + 3]);
      bind_pair (&output, resources, i, port);
    }
    const GList *previous = NULL;
    for (const GList *link = list (&output); link; link = link->next) {
      g_assert_true (link->prev == previous);
      struct wl_resource *resource = link->data;
      note ("member %d;", resource->id);
      previous = link;
    }
    g_assert_true (monitor (&output) == next);
    g_assert_true (mode (&output) == next->mode);
    int scale = port ? gr8_wayland_output_snapshot_get (&output.snapshot).xwayland_scale : output.xwayland_scale;
    note ("current XWayland scale %d;", scale);
    update (&output, next);
  }
  MetaMonitor *last = monitor (&output);
  last->logical.scale = 1.25f;
  update (&output, last);
  last->logical.scale = 1.5f;
  update (&output, last);
  if (port)
    make_output_inert (NULL, &output, NULL);
  else
    old_make_output_inert (NULL, &output, NULL);
  g_assert_null (monitor (&output));
  g_assert_null (list (&output));
  for (guint i = 0; i < G_N_ELEMENTS (resources); i++) {
    g_assert_null (resources[i].data);
    release_resource (&resources[i]);
  }
  bind_pair (&output, resources, seed % 3, port);
  g_assert_null (list (&output));
  release_resource (&resources[seed % 3]);
  release_resource (&resources[seed % 3 + 3]);
  for (guint i = 0; i < G_N_ELEMENTS (modes); i++)
    g_object_unref (modes[i]);
  if (port)
    meta_wayland_output_finalize ((GObject *) &output);
  else
    old_meta_wayland_output_finalize ((GObject *) &output);
  return g_string_free (trace, FALSE);
}

typedef struct { MetaWaylandOutput *output; MetaMonitor *next; guint releases; } Retirement;
static void old_mode_released (gpointer data, GObject *mode) {
  Retirement *retirement = data;
  Gr8OutputSnapshot snapshot = gr8_wayland_output_snapshot_get (&retirement->output->snapshot);
  g_assert_true (snapshot.monitor == retirement->next);
  g_assert_true (snapshot.mode == retirement->next->mode);
  g_assert_true (snapshot.preferred_mode == retirement->next->preferred);
  g_assert_cmpfloat (snapshot.scale, ==, retirement->next->logical.scale);
  retirement->releases++;
}

void check_mode_lifetime (void) {
  MetaWaylandCompositor compositor = { 0 };
  MetaWaylandOutput output = { .compositor = &compositor };
  MetaMonitor old = { .mode = g_object_new (G_TYPE_OBJECT, NULL) };
  MetaMonitor next = { .mode = g_object_new (G_TYPE_OBJECT, NULL), .logical = { .scale = 1.75f } };
  old.preferred = old.mode;
  next.preferred = next.mode;
  Retirement retirement = { &output, &next, 0 };
  meta_wayland_output_init (&output);
  meta_wayland_output_set_monitor (&output, &old);
  g_object_weak_ref (old.mode, old_mode_released, &retirement);
  g_object_unref (old.mode);
  g_assert_cmpuint (retirement.releases, ==, 0);
  meta_wayland_output_set_monitor (&output, &next);
  g_assert_cmpuint (retirement.releases, ==, 1);
  g_object_unref (next.mode);
  gr8_wayland_output_snapshot_finalize (&output.snapshot);
  gr8_wayland_output_bindings_retire (output.bindings, detach_output_resource);
  gr8_wayland_output_bindings_free (output.bindings);
}

static int reentrant_effect;
static MetaMonitor nested_monitor = { .id = 2 };
static void nested_update (struct wl_resource *, MetaWaylandOutput *, MetaMonitor *,
                            gboolean, gboolean *);
static void nested_commit (MetaWaylandOutput *output, MetaMonitor *monitor) {
  note ("commit %d;", monitor->id);
}
static const Gr8OutputPublicationServices nested_services = {
  .output_update = nested_update, .xdg_update = nested_update,
  .version = wl_resource_get_version, .output_done = wl_output_send_done,
  .xdg_done = zxdg_output_v1_send_done, .commit = nested_commit,
};
static void nested_update (struct wl_resource *resource,
                            MetaWaylandOutput *output,
                            MetaMonitor *monitor,
                            gboolean all,
                            gboolean *done) {
  note ("update %d:%d;", resource->id, monitor->id);
  *done = TRUE;
  if (resource->id != 3)
    return;
  int effect = reentrant_effect;
  reentrant_effect = 0;
  if (effect == 1) {
    gr8_wayland_output_bindings_remove (output->bindings, GR8_WAYLAND_OUTPUT, &resource_bank[1]);
    g_assert_true (gr8_wayland_output_bindings_add (output->bindings, GR8_WAYLAND_OUTPUT, &resource_bank[1]));
  } else if (effect == 2) {
    gr8_wayland_output_bindings_retire (output->bindings, detach_output_resource);
  } else if (effect == 3) {
    gr8_wayland_output_bindings_publish (output->bindings, output, &nested_monitor, &nested_services);
  }
}

void check_binding_publication (void) {
  const char *expected[] = {
    "update 3:1;update 1:1;update 4:1;wl_output_send_done2;wl_output_send_done3;zxdg_output_v1_send_done4;commit 1;",
    "update 3:1;detach 3;detach 2;detach 1;detach 4;",
    "update 3:1;update 3:2;update 2:2;update 1:2;update 4:2;wl_output_send_done3;wl_output_send_done2;zxdg_output_v1_send_done4;commit 2;",
  };
  for (guint test = 0; test < G_N_ELEMENTS (expected); test++) {
    MetaWaylandOutput output = { 0 };
    MetaMonitor monitor = { .id = 1 };
    struct wl_resource resources[] = {
      { .id = 1, .version = 1 }, { .id = 2, .version = 2 },
      { .id = 3, .version = 4 }, { .id = 4, .version = 2 },
    };
    trace = g_string_new (NULL);
    resource_bank = resources;
    reentrant_effect = test + 1;
    meta_wayland_output_init (&output);
    for (guint i = 0; i < G_N_ELEMENTS (resources); i++) {
      Gr8OutputBindingKind kind = i == 3 ? GR8_WAYLAND_XDG_OUTPUT : GR8_WAYLAND_OUTPUT;
      g_assert_true (gr8_wayland_output_bindings_add (output.bindings, kind, &resources[i]));
    }
    gr8_wayland_output_bindings_publish (output.bindings, &output, &monitor, &nested_services);
    g_assert_cmpstr (trace->str, ==, expected[test]);
    gr8_wayland_output_bindings_retire (output.bindings, detach_output_resource);
    gr8_wayland_output_bindings_free (output.bindings);
    g_string_free (trace, TRUE);
  }
}
"#;
