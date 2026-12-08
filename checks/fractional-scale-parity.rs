// SPDX-License-Identifier: GPL-2.0-or-later

//! Compare fractional-scale events and resource transitions with pinned Mutter.

use std::{
    ffi::{CString, c_char, c_int, c_void},
    fs,
    path::Path,
    process::Command,
};

const PIN: &str = "9134e3a5869ce232bf95b77519005865747ba603";
const SOURCE: &str = "src/wayland/meta-wayland-fractional-scale.c";
const HANDLERS: [(&str, &str); 4] = [
    ("static void", "wp_fractional_scale_destructor"),
    ("static void", "on_surface_destroyed"),
    (
        "static void",
        "wp_fractional_scale_manager_get_fractional_scale",
    ),
    (
        "void",
        "meta_wayland_fractional_scale_maybe_send_preferred_scale",
    ),
];

unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlclose(handle: *mut c_void) -> c_int;
}

fn handlers(source: &str, prefix: &str) -> String {
    let mut result = String::new();
    for (_, name) in HANDLERS {
        result.push_str(&format!("#define {name} {prefix}_{name}\n"));
    }
    for (ty, name) in HANDLERS {
        let body = source
            .split_once(&format!("\n{name} ("))
            .unwrap_or_else(|| panic!("missing {name}"))
            .1
            .split_once("\n}\n")
            .expect("function body")
            .0;
        result.push_str(&format!("{ty}\n{name} ({body}\n}}\n"));
    }
    for (_, name) in HANDLERS {
        result.push_str(&format!("#undef {name}\n"));
    }
    result
}

fn fixture() -> CString {
    let output = Command::new("git")
        .args(["show", &format!("{PIN}:{SOURCE}")])
        .output()
        .expect("read pinned source");
    assert!(output.status.success());
    let old = handlers(&String::from_utf8(output.stdout).unwrap(), "archived");
    let current = handlers(
        &fs::read_to_string(format!("mutter/{SOURCE}")).unwrap(),
        "gr8",
    );
    let directory = Path::new("build/fractional-scale-parity");
    fs::create_dir_all(directory).unwrap();
    let c = directory.join("fixture.c");
    let so = directory.join("fixture.so");
    fs::write(
        &c,
        format!("{NATIVE}\n#define fractional_scale inherited\n{old}\n#undef fractional_scale\n{current}\n{DRIVER}"),
    )
    .unwrap();
    let flags = Command::new("pkg-config")
        .args(["--cflags", "--libs", "gobject-2.0"])
        .output()
        .unwrap();
    assert!(flags.status.success());
    let flags = String::from_utf8(flags.stdout).unwrap();
    assert!(
        Command::new("cc")
            .args([
                "-std=c17",
                "-Wall",
                "-Wextra",
                "-Werror",
                "-Wno-unused-parameter",
                "-fPIC",
                "-shared",
                "-Wl,-z,defs"
            ])
            .arg(c)
            .arg("build/mutter/src/gr8-placement.o")
            .args(flags.split_whitespace())
            .args(["-lm", "-o"])
            .arg(&so)
            .status()
            .unwrap()
            .success()
    );
    CString::new(so.as_os_str().as_encoded_bytes()).unwrap()
}

fn main() {
    let path = fixture();
    // SAFETY: The produced library remains open throughout the probe call.
    let library = unsafe { dlopen(path.as_ptr(), 2) };
    assert!(!library.is_null());
    // SAFETY: The loaded fixture exports this NUL-terminated symbol.
    let entry = unsafe { dlsym(library, c"run_cases".as_ptr()) };
    assert!(!entry.is_null());
    // SAFETY: The fixture defines this exact function signature.
    let run: unsafe extern "C" fn() = unsafe { std::mem::transmute(entry) };
    // SAFETY: The probe owns all its simulated resources and takes no inputs.
    unsafe { run() };
    // SAFETY: No executable pointer survives the scope of the probe call.
    assert_eq!(unsafe { dlclose(library) }, 0);
    println!("1,536 fractional-scale resource and publication traces matched Mutter 51.1");
    println!("Rust cached nested publication and retired bindings before callbacks");
}

const NATIVE: &str = r#"
#include <glib.h>
#include <float.h>
#include <math.h>
#include <stdint.h>

struct wl_client { int value; };
struct wl_resource { guint id; void *data; };
typedef struct { double scale; } MetaLogicalMonitor;
typedef struct {
  struct { struct wl_resource *resource; gulong destroy_handler_id; double scale; } inherited;
  double fractional_scale[3];
  MetaLogicalMonitor *preferred;
} MetaWaylandSurface;

extern void gr8_fractional_scale_init (void *);
extern gboolean gr8_fractional_scale_is_bound (const void *);
extern void gr8_fractional_scale_attach (void *, struct wl_resource *, gulong);
extern gulong gr8_fractional_scale_detach (void *, struct wl_resource *);
extern struct wl_resource *gr8_fractional_scale_retire (void *);
extern void gr8_fractional_scale_publish (void *, double, void (*) (struct wl_resource *, uint32_t));

#define WP_FRACTIONAL_SCALE_MANAGER_V1_ERROR_FRACTIONAL_SCALE_EXISTS 1
enum { CREATE = 1, CONNECT, DISCONNECT, WIRE, ERROR, DETACH };
typedef struct { guint kind, object, value; } Event;
typedef struct { Event events[32]; guint len; } Trace;
static Trace *trace;
static struct wl_resource resources[4];
static guint next_resource;
static gulong next_handler;
static const int wp_fractional_scale_v1_interface = 0;
static const int meta_wayland_fractional_scale_interface = 0;

static void record (guint kind, guint object, guint value) {
  g_assert_cmpuint (trace->len, <, G_N_ELEMENTS (trace->events));
  trace->events[trace->len++] = (Event) {kind, object, value};
}

static void *wl_resource_get_user_data (struct wl_resource *resource) {
  return resource->data;
}

static void wl_resource_set_user_data (struct wl_resource *resource, void *data) {
  record (DETACH, resource->id, 0);
  resource->data = data;
}

static struct wl_resource *wl_resource_create (struct wl_client *client, const int *interface,
                                               uint32_t version, uint32_t id) {
  g_assert_cmpuint (next_resource, <, G_N_ELEMENTS (resources));
  struct wl_resource *resource = &resources[next_resource++];
  *resource = (struct wl_resource) {id, NULL};
  record (CREATE, id, version);
  return resource;
}

static void wl_resource_set_implementation (struct wl_resource *resource,
                                            const int *interface, void *data,
                                            void (*destroy) (struct wl_resource *)) {
  resource->data = data;
}

static guint wl_resource_get_version (struct wl_resource *resource) {
  return 1;
}

static void wl_resource_post_error (struct wl_resource *resource, guint error, const char *description) {
  record (ERROR, resource->id, error);
}

static gulong connect (MetaWaylandSurface *surface, const char *signal,
                       void (*callback) (MetaWaylandSurface *), void *data) {
  g_assert_cmpstr (signal, ==, "destroy");
  record (CONNECT, 0, ++next_handler);
  return next_handler;
}

static void disconnect (gulong *handler, MetaWaylandSurface *surface) {
  if (*handler)
    record (DISCONNECT, 0, *handler);
  *handler = 0;
}

#define G_CALLBACK(callback) (callback)
#define g_signal_connect connect
#define g_clear_signal_handler disconnect

static MetaLogicalMonitor *meta_wayland_surface_get_preferred_scale_monitor (MetaWaylandSurface *surface) {
  return surface->preferred;
}

static double meta_logical_monitor_get_scale (MetaLogicalMonitor *monitor) {
  return monitor->scale;
}

static void wp_fractional_scale_v1_send_preferred_scale (struct wl_resource *resource, uint32_t scale) {
  record (WIRE, resource->id, scale);
}

void archived_meta_wayland_fractional_scale_maybe_send_preferred_scale (MetaWaylandSurface *, double);
void gr8_meta_wayland_fractional_scale_maybe_send_preferred_scale (MetaWaylandSurface *, double);
"#;

const DRIVER: &str = r#"
static Trace run (gboolean original, double initial, double next, guint options) {
  Trace result = {0};
  MetaLogicalMonitor monitor = {initial};
  MetaWaylandSurface surface = {0};
  surface.preferred = options & 1 ? &monitor : NULL;
  struct wl_client client = {0};
  struct wl_resource manager = {99, NULL};
  struct wl_resource surface_resource = {100, &surface};
  trace = &result;
  next_handler = 0;
  next_resource = 0;
  if (!original)
    gr8_fractional_scale_init (surface.fractional_scale);

  void (*get) (struct wl_client *, struct wl_resource *, uint32_t, struct wl_resource *) =
    original ? archived_wp_fractional_scale_manager_get_fractional_scale : gr8_wp_fractional_scale_manager_get_fractional_scale;
  void (*publish) (MetaWaylandSurface *, double) =
    original ? archived_meta_wayland_fractional_scale_maybe_send_preferred_scale : gr8_meta_wayland_fractional_scale_maybe_send_preferred_scale;
  void (*unbind) (struct wl_resource *) = original ? archived_wp_fractional_scale_destructor : gr8_wp_fractional_scale_destructor;
  void (*retire) (MetaWaylandSurface *) = original ? archived_on_surface_destroyed : gr8_on_surface_destroyed;

  publish (&surface, 1.25);
  get (&client, &manager, 1, &surface_resource);
  if (options & 2)
    get (&client, &manager, 9, &surface_resource);
  publish (&surface, 0.0);
  publish (&surface, initial);
  publish (&surface, initial + FLT_EPSILON / 2.0);
  publish (&surface, next);
  unbind (&resources[0]);
  publish (&surface, next);
  get (&client, &manager, 2, &surface_resource);
  publish (&surface, next);
  publish (&surface, next + FLT_EPSILON);
  if (options & 4)
    retire (&surface);
  unbind (&resources[1]);
  g_assert_cmpuint (next_resource, ==, 2);
  return result;
}

static void nested_send (struct wl_resource *resource, uint32_t scale) {
  wp_fractional_scale_v1_send_preferred_scale (resource, scale);
  MetaWaylandSurface *surface = resource->data;
  gr8_meta_wayland_fractional_scale_maybe_send_preferred_scale (surface, 1.5);
}

void run_cases (void) {
  const double scales[] = {FLT_EPSILON / 2.0, FLT_EPSILON, 1.0, 1.25, 1.5, 2.0, 1.0/240.0, 167.0/120.0};
  const double offsets[] = {0.0, -FLT_EPSILON, FLT_EPSILON};
  for (guint options = 0; options < 8; options++)
    for (guint i = 0; i < G_N_ELEMENTS (scales); i++)
      for (guint j = 0; j < G_N_ELEMENTS (scales); j++)
        for (guint k = 0; k < G_N_ELEMENTS (offsets); k++) {
          Trace a = run (TRUE, scales[i], scales[j] + offsets[k], options);
          Trace b = run (FALSE, scales[i], scales[j] + offsets[k], options);
          g_assert_cmpuint (a.len, ==, b.len);
          for (guint n = 0; n < a.len; n++) {
            g_assert_cmpuint (a.events[n].kind, ==, b.events[n].kind);
            g_assert_cmpuint (a.events[n].object, ==, b.events[n].object);
            g_assert_cmpuint (a.events[n].value, ==, b.events[n].value);
          }
        }

  Trace directed = {0};
  MetaWaylandSurface surface = {0};
  struct wl_resource resource = {3, &surface};
  trace = &directed;
  gr8_fractional_scale_init (surface.fractional_scale);
  gr8_fractional_scale_attach (surface.fractional_scale, &resource, 22);
  gr8_fractional_scale_publish (surface.fractional_scale, 1.25, nested_send);
  gr8_meta_wayland_fractional_scale_maybe_send_preferred_scale (&surface, 1.5);
  g_assert_cmpuint (directed.len, ==, 2);
  g_assert_cmpuint (directed.events[0].value, ==, 150);
  g_assert_cmpuint (directed.events[1].value, ==, 180);
  gr8_on_surface_destroyed (&surface);
  gr8_meta_wayland_fractional_scale_maybe_send_preferred_scale (&surface, 2.0);
  g_assert_cmpuint (directed.len, ==, 3);
  g_assert_cmpuint (directed.events[2].kind, ==, DETACH);
  g_assert_null (resource.data);
}
"#;
