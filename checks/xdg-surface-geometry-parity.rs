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
}

#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
struct Trace {
    resolved: Rectangle,
    at_warning: Rectangle,
    changed: c_int,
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
    let get = "meta_wayland_xdg_surface_get_window_geometry";
    let reset = "meta_wayland_xdg_surface_real_reset";
    let apply = "meta_wayland_xdg_surface_post_apply_state";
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
    let equal = function(&rectangles, "mtk_rectangle_equal");
    let intersect = function(&rectangles, "mtk_rectangle_intersect");
    let determine = function(&shell, "meta_wayland_shell_surface_determine_geometry");

    let directory = Path::new("build/xdg-surface-geometry-parity");
    fs::create_dir_all(directory).expect("fixture directory");
    let source = directory.join("fixture.c");
    let library = directory.join("fixture.so");
    fs::write(&source, format!(
        "#include <glib.h>\ntypedef struct {{ int x, y, width, height; }} MtkRectangle;\n{ffi}{HEADER}\n\
         static gboolean mtk_rectangle_equal ({equal}\n}}\n\
         static gboolean mtk_rectangle_intersect ({intersect}\n}}\n\
         static void meta_wayland_shell_surface_determine_geometry ({determine}\n}}\n\
         static MtkRectangle reference_get ({reference_get}\n}}\n\
         static void reference_reset ({reference_reset}\n}}\n\
         static void reference_apply ({reference_apply}\n}}\n\
         static MtkRectangle port_get ({port_get}\n}}\n\
         static void port_reset ({port_reset}\n}}\n\
         static void port_apply ({port_apply}\n}}\n{DRIVER}"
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
    directed[3].reset = 1;
    directed[5].requested = Rectangle(200, 200, 40, 30);
    directed[5].has_request = 1;
    directed[5].warning_effect = 1;
    let trace = compare(&directed);
    assert_eq!(trace[0].changed, 1);
    assert_eq!(trace[1].at_warning, bounds);
    assert_eq!(trace[1].events, [1, 2, 1, 1, 0, 0]);
    assert_eq!(trace[1].resolved, bounds);
    assert_eq!(trace[2].resolved, Rectangle(15, 14, 30, 20));
    assert_eq!(trace[3].resolved, bounds);
    assert_eq!(trace[4].changed, 0);
    assert_eq!(trace[5].events, [1, 2, 1, 0, 0, 0]);
    assert_eq!(trace[6].changed, 0);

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
                (next() % 120) as i32,
                (next() % 100) as i32,
            ),
            bounds: Rectangle(0, 0, (next() % 160) as i32, (next() % 140) as i32),
            has_request: (next() % 2) as c_int,
            reset: c_int::from(next() % 8 == 0),
            warning_effect: (next() % 3) as c_int,
        });
        compare(&steps);
    }
    // SAFETY: No fixture function or data is used after closing the library.
    assert_eq!(unsafe { dlclose(library) }, 0);
    println!(
        "2048 sequences of {STEPS} XDG geometry applies, fallbacks and resets matched Mutter 51.1"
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
typedef struct { gboolean has_new_geometry; MtkRectangle new_geometry; } MetaWaylandSurfaceState;
typedef struct { MtkRectangle requested, bounds; int has_request, reset, warning_effect; } Step;
typedef struct { MtkRectangle resolved, at_warning; int changed, events[6]; } Trace;

typedef struct {
  int *resource;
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
  int warning_effect;
  guint event_index;
  Trace *trace;
};

/* g_log handlers can reenter. The real bounds computation is synchronous. */
static struct Fixture *notifying;
static void record_warning (const char *format, int resource_id, const char *res_class, const char *desc);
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

static int wl_resource_get_id (const int *resource) {
  return *resource;
}

static void record (struct Fixture *fixture, int event) {
  g_assert_cmpuint (fixture->event_index, <, G_N_ELEMENTS (fixture->trace->events));
  fixture->trace->events[fixture->event_index++] = event;
}

static void meta_wayland_shell_surface_calculate_geometry (MetaWaylandShellSurface *surface,
                                                          MtkRectangle *out_geometry) {
  record (surface, 1);
  *out_geometry = surface->bounds;
}
"#;

const DRIVER: &str = r#"
static void record_warning (const char *format, int resource_id, const char *res_class, const char *desc) {
  struct Fixture *fixture = notifying;
  int effect = fixture->warning_effect;
  char *warning = g_strdup_printf (format, resource_id, res_class, desc);
  g_assert_cmpstr (warning, ==, "Client provided invalid window geometry for xdg_surface#42 (test-app - test-window). Working around.");
  g_free (warning);
  record (fixture, 2);
  fixture->trace->at_warning = fixture->get (fixture);
  fixture->warning_effect = 0;
  if (effect == 1)
    fixture->reset (fixture);
  else if (effect == 2) {
    MtkRectangle saved_bounds = fixture->bounds;
    MetaWaylandSurfaceState nested = { TRUE, { 15, 14, 30, 20 } };
    fixture->bounds = (MtkRectangle) { 0, 0, 100, 100 };
    fixture->apply (fixture, &nested);
    fixture->bounds = saved_bounds;
  }
}

void run_xdg_surface_geometry (int original, const Step steps[8], Trace trace[8]) {
  int resource = 42;
  struct Fixture fixture = {
    .priv = { .resource = &resource },
    .window = { "test-app", "test-window" },
    .get = original ? reference_get : port_get,
    .reset = original ? reference_reset : port_reset,
    .apply = original ? reference_apply : port_apply,
  };
  fixture.reset (&fixture);
  notifying = &fixture;
  for (guint i = 0; i < 8; i++) {
    MetaWaylandSurfaceState pending = { steps[i].has_request, steps[i].requested };
    fixture.bounds = steps[i].bounds;
    fixture.warning_effect = steps[i].warning_effect;
    fixture.event_index = 0;
    fixture.trace = &trace[i];
    if (steps[i].reset)
      fixture.reset (&fixture);
    fixture.apply (&fixture, &pending);
    trace[i].changed = pending.has_new_geometry;
    trace[i].resolved = fixture.get (&fixture);
  }
  notifying = NULL;
}
"#;
