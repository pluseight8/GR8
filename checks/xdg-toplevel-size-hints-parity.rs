// SPDX-License-Identifier: GPL-2.0-or-later

//! Compare the order of Mutter 51.1's committed xdg_toplevel size hints.

use std::ffi::{CString, c_char, c_int, c_uint, c_void};
use std::fs;
use std::path::Path;
use std::process::Command;

const PIN: &str = "9134e3a5869ce232bf95b77519005865747ba603";
const STEPS: usize = 8;
const EVENTS: usize = 6;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
struct Size {
    width: c_int,
    height: c_int,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
struct Step {
    changes: c_uint,
    minimum: Size,
    maximum: Size,
    effective_minimum: Size,
    effective_maximum: Size,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Event {
    kind: c_int,
    width: c_int,
    height: c_int,
}

// SAFETY: Linux dynamic loader signatures.
unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlclose(handle: *mut c_void) -> c_int;
}

fn build_fixture() -> CString {
    let path = "src/wayland/meta-wayland-xdg-shell.c";
    let upstream = Command::new("git")
        .args(["show", &format!("{PIN}:{path}")])
        .output()
        .expect("read pinned source");
    assert!(upstream.status.success());
    let upstream = String::from_utf8(upstream.stdout).expect("upstream source UTF-8");
    let (_, original_validation) = upstream
        .split_once("static gboolean\nis_new_size_hints_valid (")
        .expect("original validation");
    let (original_validation, _) = original_validation
        .split_once("\nstatic void\nmeta_wayland_xdg_toplevel_apply_state (")
        .expect("original validation ends");
    let (_, original_apply) = upstream
        .split_once("  /* When we get to this point, we ought to have valid size hints */\n")
        .expect("original size hint dispatch");
    let (original_apply, _) = original_apply
        .split_once("\nstatic MetaWaylandSurface *\nmeta_wayland_xdg_toplevel_get_toplevel (")
        .expect("original hint dispatch ends");
    let port = fs::read_to_string(format!("mutter/{path}")).expect("read GR8 source");
    let (_, port_apply) = port
        .split_once("static void\napply_toplevel_size_hints (")
        .expect("ported size hint dispatch");
    let (port_apply, _) = port_apply
        .split_once("\nstatic void\nmeta_wayland_xdg_toplevel_apply_state (")
        .expect("ported hint dispatch ends");
    let (_, port_types) = port
        .split_once("/* Rust xdg_toplevel size hints boundary. */\n")
        .expect("C boundary starts");
    let (port_types, _) = port_types
        .split_once("\nstruct _MetaWaylandXdgToplevel\n")
        .expect("C boundary ends");

    let dir = Path::new("build/xdg-toplevel-size-hints-parity");
    fs::create_dir_all(dir).expect("fixture directory");
    let fixture = dir.join("fixture.c");
    let library_path = dir.join("fixture.so");
    fs::write(
        &fixture,
        format!(
            "{HEADER}{port_types}{MOCK}\nstatic gboolean\nis_new_size_hints_valid ({original_validation}\n\
             static void reference_apply (MetaWaylandXdgToplevel *xdg_toplevel, MetaWindow *window, MetaWaylandSurfaceState *pending)\n\
             {{\n gboolean update_min_size = FALSE;\n gboolean update_max_size = FALSE;\n{original_apply}\n\
             static void\napply_toplevel_size_hints ({port_apply}\n{DRIVER}"
        ),
    )
    .expect("write comparison fixture");

    let flags = Command::new("pkg-config")
        .args(["--cflags", "--libs", "gobject-2.0"])
        .output()
        .expect("GLib flags");
    assert!(flags.status.success());
    let flags = String::from_utf8(flags.stdout).expect("GLib flags UTF-8");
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
            .arg(fixture)
            .arg(object)
            .args(flags.split_whitespace())
            .arg("-lm")
            .arg("-o")
            .arg(&library_path)
            .status()
            .expect("compile xdg_toplevel size fixture")
            .success()
    );
    CString::new(library_path.as_os_str().as_encoded_bytes()).expect("fixture library path")
}

fn main() {
    let path = build_fixture();
    // SAFETY: The produced library remains loaded during fixture calls.
    let library = unsafe { dlopen(path.as_ptr(), 2) };
    assert!(!library.is_null());
    // SAFETY: The symbol name is NUL-terminated and the library is live.
    let symbol = unsafe { dlsym(library, c"run_size_hint_fixture".as_ptr()) };
    assert!(!symbol.is_null());
    type Probe = unsafe extern "C" fn(c_int, *const Step, *mut [Event; EVENTS]);
    // SAFETY: The fixture defines this exact function signature.
    let probe = unsafe { std::mem::transmute::<*mut c_void, Probe>(symbol) };
    let run = |original, steps: &[Step; STEPS]| {
        let mut events = [[Event::default(); EVENTS]; STEPS];
        // SAFETY: The fixture reads eight steps and writes six events per step.
        unsafe { probe(original, steps.as_ptr(), events.as_mut_ptr()) };
        events
    };
    let mut random = 0x9fad_11d5_c83a_569du64;
    const CASES: usize = 2048;
    for sequence in 0..CASES {
        let steps = std::array::from_fn(|_| {
            let mut next = || {
                random ^= random << 13;
                random ^= random >> 7;
                random ^= random << 17;
                random as u32
            };
            let changes = next() & 15;
            let mut size = || Size {
                width: ((next() % 5) * 100) as c_int,
                height: ((next() % 5) * 80) as c_int,
            };
            Step {
                changes,
                minimum: size(),
                maximum: size(),
                effective_minimum: size(),
                effective_maximum: size(),
            }
        });
        assert_eq!(
            run(0, &steps),
            run(1, &steps),
            "xdg size sequence {sequence}"
        );
    }
    // SAFETY: All fixture calls have ended.
    assert_eq!(unsafe { dlclose(library) }, 0);
    println!("{CASES} sequences of {STEPS} xdg_toplevel size commits matched Mutter 51.1");
}

const HEADER: &str = r#"
#include <glib.h>
#include <string.h>
typedef struct { int kind, width, height; } Event;
typedef struct { int width, height; } Size;
typedef struct { unsigned int changes; Size minimum, maximum, effective_minimum, effective_maximum; } Step;
typedef struct { Step step; Event *events; unsigned int count; } MetaWindow;
typedef struct {
  gboolean has_new_min_size, has_new_max_size, has_new_geometry;
  int new_min_width, new_min_height, new_max_width, new_max_height;
} MetaWaylandSurfaceState;
"#;

const MOCK: &str = r#"
typedef struct {
  MetaWindow *resource;
  gboolean has_min_size, has_max_size;
  int min_width, min_height, max_width, max_height;
  Gr8XdgToplevelSizeHints size_hints;
} MetaWaylandXdgToplevel;

static void record (MetaWindow *window, int kind, int width, int height) {
  g_assert_cmpuint (window->count, <, 6);
  window->events[window->count++] = (Event) { kind, width, height };
}
static void meta_window_wayland_get_min_size (MetaWindow *window, int *width, int *height) {
  *width = window->step.effective_minimum.width;
  *height = window->step.effective_minimum.height;
  record (window, 1, *width, *height);
}
static void meta_window_wayland_get_max_size (MetaWindow *window, int *width, int *height) {
  *width = window->step.effective_maximum.width;
  *height = window->step.effective_maximum.height;
  record (window, 2, *width, *height);
}
enum { XDG_TOPLEVEL_ERROR_INVALID_SIZE = 2 };
static void wl_resource_post_error (MetaWindow *window, int error, const char *message) {
  g_assert_cmpint (error, ==, XDG_TOPLEVEL_ERROR_INVALID_SIZE);
  g_assert_cmpstr (message, ==, "Invalid min/max size");
  record (window, 3, 0, 0);
}
static void meta_window_wayland_set_min_size (MetaWindow *window, int width, int height) {
  record (window, 4, width, height);
}
static void meta_window_wayland_set_max_size (MetaWindow *window, int width, int height) {
  record (window, 5, width, height);
}
static void meta_window_recalc_features (MetaWindow *window) {
  record (window, 6, 0, 0);
}
"#;

const DRIVER: &str = r#"
void run_size_hint_fixture (gboolean original, const Step steps[8], Event events[8][6]) {
  MetaWaylandXdgToplevel xdg_toplevel = { 0 };
  MetaWindow window = { 0 };
  void (*apply) (MetaWaylandXdgToplevel *, MetaWindow *, MetaWaylandSurfaceState *) =
    original ? reference_apply : apply_toplevel_size_hints;

  if (!original)
    gr8_xdg_toplevel_size_hints_init (&xdg_toplevel.size_hints);
  for (int step = 0; step < 8; step++) {
    const Step input = steps[step];
    MetaWaylandSurfaceState pending = {
      .has_new_min_size = (input.changes & 1) != 0,
      .has_new_max_size = (input.changes & 2) != 0,
      .has_new_geometry = (input.changes & 4) != 0,
      .new_min_width = input.minimum.width,
      .new_min_height = input.minimum.height,
      .new_max_width = input.maximum.width,
      .new_max_height = input.maximum.height,
    };
    window = (MetaWindow) { input, events[step], 0 };
    xdg_toplevel.resource = (input.changes & 8) ? &window : NULL;
    apply (&xdg_toplevel, &window, &pending);
  }
  if (!original)
    gr8_xdg_toplevel_size_hints_finalize (&xdg_toplevel.size_hints);
}
"#;
