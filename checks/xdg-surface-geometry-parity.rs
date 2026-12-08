// SPDX-License-Identifier: GPL-2.0-or-later

//! Compare the archived XDG role geometry apply, warning, fallback and reset order.

use std::ffi::{CString, c_char, c_int, c_void};
use std::{fs, path::Path, process::Command};

const PIN: &str = "9134e3a5869ce232bf95b77519005865747ba603";
const STEPS: usize = 8;

#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
struct Rectangle(c_int, c_int, c_int, c_int);

#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
struct Step {
    requested: Rectangle,
    bounds: Rectangle,
    has_request: c_int,
    reset: c_int,
    warning_effect: c_int,
    pending_mode: c_int,
}

#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
struct Trace {
    resolved: Rectangle,
    at_warning: Rectangle,
    warning_hash: u32,
    changed: c_int,
    source_changed: c_int,
    events: [c_int; 6],
}

// SAFETY: Linux dynamic loader signatures.
unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlclose(handle: *mut c_void) -> c_int;
}

fn pinned_source(path: &str) -> String {
    let output = Command::new("git")
        .args(["show", &format!("{PIN}:{path}")])
        .output()
        .expect("read pinned source");
    assert!(output.status.success());
    String::from_utf8(output.stdout).expect("UTF-8 source")
}

fn block<'a>(source: &'a str, begin: &str, end: &str) -> &'a str {
    source
        .split_once(begin)
        .expect(begin)
        .1
        .split_once(end)
        .expect(end)
        .0
}

fn function<'a>(source: &'a str, name: &str) -> &'a str {
    block(source, &format!("\n{name} ("), "\n}\n")
}

fn build_fixture() -> CString {
    let path = "src/wayland/meta-wayland-xdg-shell.c";
    let reference = pinned_source(path);
    let port = fs::read_to_string(format!("mutter/{path}")).expect("read port source");
    let rectangles = pinned_source("mtk/mtk/mtk-rectangle.c");
    let shell = pinned_source("src/wayland/meta-wayland-shell-surface.c");
    let reference_state = pinned_source("src/wayland/meta-wayland-surface.c");
    let port_state = fs::read_to_string("mutter/src/wayland/meta-wayland-surface.c")
        .expect("read port surface state");
    let pending_header = fs::read_to_string("mutter/src/wayland/meta-wayland-surface-private.h")
        .expect("read port pending boundary");
    let get = "meta_wayland_xdg_surface_get_window_geometry";
    let reset = "meta_wayland_xdg_surface_real_reset";
    let apply = "meta_wayland_xdg_surface_post_apply_state";
    let store = "xdg_surface_set_window_geometry";
    let pending_ffi = block(
        &pending_header,
        "/* Rust pending XDG geometry boundary. */\n",
        "\n#pragma GCC visibility pop",
    );
    let ffi = block(
        &port,
        "/* Rust applied XDG surface geometry boundary. */\n",
        "\ntypedef struct _MetaWaylandXdgSurfacePrivate",
    );
    let reference_get = function(&reference, get);
    let port_get = function(&port, get);
    let reference_reset = function(&reference, reset);
    let port_reset = function(&port, reset);
    let reference_apply = function(&reference, apply);
    let port_apply = function(&port, apply);
    let reference_store = function(&reference, store);
    let port_store = function(&port, store);
    let reference_clear = block(
        &reference_state,
        "  state->has_new_geometry",
        "\n  state->has_acked_configure_serial",
    );
    let reference_merge = block(
        &reference_state,
        "  if (from->has_new_geometry)",
        "\n\n  if (from->has_acked_configure_serial)",
    );
    let port_clear = block(
        &port_state,
        "  gr8_pending_xdg_geometry_clear",
        "\n  gr8_pending_configure_ack_reset",
    );
    let port_merge = block(
        &port_state,
        "  gr8_pending_xdg_geometry_merge",
        "\n  gr8_pending_configure_ack_merge",
    );
    let equal = function(&rectangles, "mtk_rectangle_equal");
    let intersect = function(&rectangles, "mtk_rectangle_intersect");
    let determine = function(&shell, "meta_wayland_shell_surface_determine_geometry");

    let directory = Path::new("build/xdg-surface-geometry-parity");
    fs::create_dir_all(directory).expect("fixture directory");
    let source = directory.join("fixture.c");
    let library = directory.join("fixture.so");
    fs::write(&source, format!(
        "#include <glib.h>\n#include <stdarg.h>\n#include <stdint.h>\n\
         typedef struct {{ int x, y, width, height; }} MtkRectangle;\n{pending_ffi}\n#pragma GCC visibility pop\n{ffi}{HEADER}\n\
         static gboolean mtk_rectangle_equal ({equal}\n}}\n\
         static gboolean mtk_rectangle_intersect ({intersect}\n}}\n\
         static void meta_wayland_shell_surface_determine_geometry ({determine}\n}}\n\
         static MtkRectangle reference_get ({reference_get}\n}}\n\
         static void reference_reset ({reference_reset}\n}}\n\
         static void reference_apply ({reference_apply}\n}}\n\
         static void reference_store ({reference_store}\n}}\n\
         static void reference_clear (MetaWaylandSurfaceState *state) {{\n  state->has_new_geometry{reference_clear}\n}}\n\
         static void reference_merge (MetaWaylandSurfaceState *from, MetaWaylandSurfaceState *to) {{\n  if (from->has_new_geometry){reference_merge}\n}}\n\
         static MtkRectangle port_get ({port_get}\n}}\n\
         static void port_reset ({port_reset}\n}}\n\
         static void port_apply ({port_apply}\n}}\n\
         static void port_store ({port_store}\n}}\n\
         static void port_clear (MetaWaylandSurfaceState *state) {{\n  gr8_pending_xdg_geometry_clear{port_clear}\n}}\n\
         static void port_merge (MetaWaylandSurfaceState *from, MetaWaylandSurfaceState *to) {{\n  gr8_pending_xdg_geometry_merge{port_merge}\n}}\n{DRIVER}"
    )).expect("write comparison fixture");
    let flags = Command::new("pkg-config")
        .args(["--cflags", "--libs", "gobject-2.0"])
        .output()
        .expect("GLib flags");
    assert!(flags.status.success());
    let flags = String::from_utf8(flags.stdout).expect("UTF-8 flags");
    let compiler = std::env::var_os("CC").unwrap_or_else(|| "cc".into());
    let object = std::env::var_os("GR8_PLACEMENT_OBJECT")
        .unwrap_or_else(|| "build/mutter/src/gr8-placement.o".into());
    assert!(
        Command::new(compiler)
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
            .arg(&source)
            .arg(object)
            .args(flags.split_whitespace())
            .arg("-lm")
            .arg("-o")
            .arg(&library)
            .status()
            .expect("compile XDG geometry fixture")
            .success()
    );
    CString::new(library.as_os_str().as_encoded_bytes()).expect("fixture path")
}

fn main() {
    let fixture = build_fixture();
    // SAFETY: The produced library remains loaded during fixture calls.
    let library = unsafe { dlopen(fixture.as_ptr(), 2) };
    assert!(!library.is_null());
    // SAFETY: The symbol name is NUL-terminated and the library is live.
    let symbol = unsafe { dlsym(library, c"run_xdg_surface_geometry".as_ptr()) };
    assert!(!symbol.is_null());
    type Probe = unsafe extern "C" fn(c_int, *const Step, *mut Trace);
    // SAFETY: The fixture defines this exact function signature.
    let probe = unsafe { std::mem::transmute::<*mut c_void, Probe>(symbol) };
    let compare = |steps: &[Step; STEPS]| {
        let run = |original| {
            let mut trace = [Trace::default(); STEPS];
            // SAFETY: The fixture reads eight steps and writes eight traces.
            unsafe { probe(original, steps.as_ptr(), trace.as_mut_ptr()) };
            trace
        };
        let reference = run(1);
        assert_eq!(reference, run(0), "steps: {steps:?}");
        reference
    };

    let bounds = Rectangle(0, 0, 100, 100);
    let mut directed = [Step {
        bounds,
        ..Step::default()
    }; STEPS];
    directed[1].requested = Rectangle(200, 200, 40, 30);
    directed[1].has_request = 1;
    directed[1].warning_effect = 2;
    directed[1].pending_mode = 1;
    directed[3].reset = 1;
    directed[5].requested = Rectangle(200, 200, 40, 30);
    directed[5].has_request = 1;
    directed[5].warning_effect = 1;
    directed[6].has_request = 1;
    directed[6].pending_mode = 4;
    directed[7].has_request = 1;
    directed[7].requested = Rectangle(4, 3, 10, 20);
    directed[7].pending_mode = 4;
    let trace = compare(&directed);
    assert_eq!(trace[0].changed, 1);
    assert_eq!(trace[1].at_warning, bounds);
    assert_eq!(trace[1].events, [1, 2, 1, 1, 0, 0]);
    assert_eq!(trace[1].source_changed, 1);
    assert_eq!(trace[1].resolved, bounds);
    assert_eq!(trace[2].resolved, Rectangle(15, 14, 30, 20));
    assert_eq!(trace[3].resolved, bounds);
    assert_eq!(trace[4].changed, 0);
    assert_eq!(trace[5].events, [1, 2, 1, 0, 0, 0]);
    assert_eq!(trace[6].changed, 0);
    assert_eq!(trace[6].events, [3, 1, 0, 0, 0, 0]);
    assert_eq!(trace[7].events, [4, 1, 0, 0, 0, 0]);

    let mut seed = 0x31fba9e8_u32;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed
    };
    for _ in 0..2048 {
        let steps = std::array::from_fn(|_| Step {
            requested: Rectangle(
                (next() % 160) as i32 - 40,
                (next() % 140) as i32 - 30,
                (next() % 120) as i32 - 10,
                (next() % 100) as i32 - 10,
            ),
            bounds: Rectangle(0, 0, (next() % 160) as i32, (next() % 140) as i32),
            has_request: (next() % 2) as c_int,
            reset: c_int::from(next() % 8 == 0),
            warning_effect: (next() % 3) as c_int,
            pending_mode: (next() % 8) as c_int,
        });
        compare(&steps);
    }
    // SAFETY: No fixture function or data is used after closing the library.
    assert_eq!(unsafe { dlclose(library) }, 0);
    println!(
        "2048 sequences of {STEPS} XDG geometry requests, merges, applies, fallbacks and resets matched Mutter 51.1"
    );
}

const HEADER: &str = r#"
#define META_WAYLAND_XDG_SURFACE(role) (role)
#define META_WAYLAND_SHELL_SURFACE(role) (role)

typedef struct Fixture MetaWaylandXdgSurface;
typedef struct Fixture MetaWaylandSurfaceRole;
typedef struct Fixture MetaWaylandShellSurface;
typedef struct Fixture MetaWaylandSurface;
typedef struct { const char *res_class, *desc; } MetaWindow;
#define meta_window_get_wm_class(window) ((window)->res_class)
typedef struct {
  gboolean has_new_geometry;
  MtkRectangle new_geometry;
  Gr8PendingXdgGeometry xdg_geometry;
} MetaWaylandSurfaceState;
typedef struct { MtkRectangle requested, bounds; int has_request, reset, warning_effect, pending_mode; } Step;
typedef struct { MtkRectangle resolved, at_warning; guint warning_hash; int changed, source_changed, events[6]; } Trace;
struct wl_client;
struct wl_resource { int id; MetaWaylandSurface *surface; };

typedef struct {
  struct wl_resource *resource;
  gboolean first_buffer_attached, configure_sent, has_initial_config, has_set_geometry;
  MtkRectangle geometry, unconstrained_geometry;
  Gr8XdgSurfaceGeometry geometry_state;
} MetaWaylandXdgSurfacePrivate;

struct Fixture {
  MetaWaylandXdgSurfacePrivate priv;
  MetaWindow window;
  MtkRectangle bounds;
  MtkRectangle (*get) (MetaWaylandXdgSurface *);
  void (*reset) (MetaWaylandXdgSurface *);
  void (*apply) (MetaWaylandSurfaceRole *, MetaWaylandSurfaceState *);
  void (*store) (struct wl_client *, struct wl_resource *, int32_t, int32_t, int32_t, int32_t);
  void (*clear) (MetaWaylandSurfaceState *);
  void (*merge) (MetaWaylandSurfaceState *, MetaWaylandSurfaceState *);
  MetaWaylandSurfaceState *wire_pending;
  gboolean original;
  int warning_effect;
  guint event_index;
  Trace *trace;
};

/* g_log handlers can reenter. The real bounds computation is synchronous. */
static struct Fixture *notifying;
static void record_warning (const char *format, ...);
#undef g_warning
#define g_warning(...) record_warning (__VA_ARGS__)

static MetaWaylandXdgSurfacePrivate *meta_wayland_xdg_surface_get_instance_private (MetaWaylandXdgSurface *surface) {
  return &surface->priv;
}

static MetaWaylandSurface *meta_wayland_surface_role_get_surface (MetaWaylandSurfaceRole *role) {
  return role;
}

static MetaWindow *meta_wayland_surface_get_window (MetaWaylandSurface *surface) {
  return &surface->window;
}

static int wl_resource_get_id (const struct wl_resource *resource) {
  return resource->id;
}

static MetaWaylandSurface *surface_from_xdg_surface_resource (struct wl_resource *resource) {
  return resource->surface;
}

static MetaWaylandSurfaceState *meta_wayland_surface_get_pending_state (MetaWaylandSurface *surface) {
  return surface->wire_pending;
}

static void record (struct Fixture *fixture, int event) {
  g_assert_cmpuint (fixture->event_index, <, G_N_ELEMENTS (fixture->trace->events));
  fixture->trace->events[fixture->event_index++] = event;
}

enum { XDG_WM_BASE_ERROR_INVALID_SURFACE_STATE = 4 };
static void wl_resource_post_error (struct wl_resource *resource, int error, const char *message) {
  g_assert_cmpint (error, ==, XDG_WM_BASE_ERROR_INVALID_SURFACE_STATE);
  g_assert_cmpstr (message, ==, "underlying wl_surface already destroyed");
  record (resource->surface, 4);
}

static void meta_wayland_shell_surface_calculate_geometry (MetaWaylandShellSurface *surface,
                                                          MtkRectangle *out_geometry) {
  record (surface, 1);
  *out_geometry = surface->bounds;
}
"#;

const DRIVER: &str = r#"
static void store_geometry (struct Fixture *fixture, MetaWaylandSurfaceState *pending, MtkRectangle requested) {
  MetaWaylandSurfaceState *previous = fixture->wire_pending;
  fixture->wire_pending = pending;
  fixture->store (NULL, fixture->priv.resource, requested.x, requested.y,
                  requested.width, requested.height);
  fixture->wire_pending = previous;
}

static gboolean is_changed (struct Fixture *fixture, MetaWaylandSurfaceState *pending) {
  return fixture->original ? pending->has_new_geometry : gr8_pending_xdg_geometry_changed (&pending->xdg_geometry);
}

static void record_warning (const char *format, ...) {
  struct Fixture *fixture = notifying;
  int effect = fixture->warning_effect;
  va_list arguments;
  va_start (arguments, format);
  char *warning = g_strdup_vprintf (format, arguments);
  va_end (arguments);
  fixture->trace->warning_hash ^= g_str_hash (warning);
  if (g_str_has_prefix (warning, "Invalid geometry")) {
    g_free (warning);
    record (fixture, 3);
    return;
  }
  g_assert_cmpstr (warning, ==, "Client provided invalid window geometry for xdg_surface#42 (test-app - test-window). Working around.");
  g_free (warning);
  record (fixture, 2);
  fixture->trace->at_warning = fixture->get (fixture);
  fixture->warning_effect = 0;
  if (effect == 1)
    fixture->reset (fixture);
  else if (effect == 2) {
    MtkRectangle saved_bounds = fixture->bounds;
    MetaWaylandSurfaceState nested = { 0 };
    if (!fixture->original)
      gr8_pending_xdg_geometry_init (&nested.xdg_geometry);
    fixture->bounds = (MtkRectangle) { 0, 0, 100, 100 };
    store_geometry (fixture, &nested, (MtkRectangle) { 15, 14, 30, 20 });
    fixture->apply (fixture, &nested);
    fixture->bounds = saved_bounds;
  }
}

void run_xdg_surface_geometry (int original, const Step steps[8], Trace trace[8]) {
  struct wl_resource resource = { .id = 42 };
  MetaWaylandSurfaceState queued = { 0 };
  struct Fixture fixture = {
    .priv = { .resource = &resource },
    .window = { "test-app", "test-window" },
    .get = original ? reference_get : port_get,
    .reset = original ? reference_reset : port_reset,
    .apply = original ? reference_apply : port_apply,
    .store = original ? reference_store : port_store,
    .clear = original ? reference_clear : port_clear,
    .merge = original ? reference_merge : port_merge,
    .original = original,
  };
  resource.surface = &fixture;
  if (!original)
    gr8_pending_xdg_geometry_init (&queued.xdg_geometry);
  fixture.reset (&fixture);
  notifying = &fixture;
  for (guint i = 0; i < 8; i++) {
    MetaWaylandSurfaceState incoming = { 0 };
    gboolean merge = (steps[i].pending_mode & 1) != 0;
    MetaWaylandSurfaceState *wire_pending = merge ? &incoming : &queued;
    fixture.bounds = steps[i].bounds;
    fixture.warning_effect = steps[i].warning_effect;
    fixture.event_index = 0;
    fixture.trace = &trace[i];
    if (!original)
      gr8_pending_xdg_geometry_init (&incoming.xdg_geometry);
    if (!(steps[i].pending_mode & 2))
      fixture.clear (&queued);
    if (steps[i].reset)
      fixture.reset (&fixture);
    if (steps[i].has_request)
      store_geometry (&fixture, steps[i].pending_mode & 4 ? NULL : wire_pending, steps[i].requested);
    if (merge) {
      fixture.merge (&incoming, &queued);
      trace[i].source_changed = is_changed (&fixture, &incoming);
    }
    fixture.apply (&fixture, &queued);
    trace[i].changed = is_changed (&fixture, &queued);
    trace[i].resolved = fixture.get (&fixture);
  }
  notifying = NULL;
}
"#;
