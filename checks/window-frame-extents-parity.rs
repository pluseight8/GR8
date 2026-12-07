// SPDX-License-Identifier: GPL-2.0-or-later

//! Compare X11 custom frame properties and Wayland stage borders with Mutter 51.1.

use std::ffi::{CString, c_char, c_float, c_int, c_uint, c_void};
use std::{fs, path::Path, process::Command};

const PIN: &str = "9134e3a5869ce232bf95b77519005865747ba603";
const STEPS: usize = 6;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Border([i16; 4]);

#[repr(C)]
#[derive(Clone, Copy, Debug)]
struct Step {
    flags: c_uint,
    property: Border,
    geometry: [c_int; 4],
    surface_size: [c_int; 2],
    scale: c_int,
    factor: c_float,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Trace {
    x11: Border,
    wayland: Border,
    rescaled: Border,
    x11_present: c_int,
    effects: c_uint,
    x11_frame: [c_int; 4],
    x11_unconstrained: [c_int; 4],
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
        .expect("read pin");
    assert!(output.status.success());
    String::from_utf8(output.stdout).expect("pin UTF-8")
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

fn compare_library() -> CString {
    let x11_path = "src/x11/window-props.c";
    let wayland_path = "src/wayland/meta-window-wayland.c";
    let reference = pinned_source(x11_path);
    let reference_wayland = pinned_source(wayland_path);
    let port_x11 = fs::read_to_string(format!("mutter/{x11_path}")).expect("port X11 source");
    let port_wayland =
        fs::read_to_string(format!("mutter/{wayland_path}")).expect("port Wayland source");
    let setter = "static void\nmeta_window_set_custom_frame_extents (";
    let reference_x11 = block(&reference, setter, "\n}\n");
    let port_x11 = block(&port_x11, setter, "\n}\n");
    let reference_wayland_set = block(
        &reference_wayland,
        "  /* XXX: Find a better place to store the window geometry offsets. */\n",
        "\n  flags = META_MOVE_RESIZE_WAYLAND_FINISH_MOVE_RESIZE;",
    );
    let reference_scale = block(
        &reference_wayland,
        "   * meta_window_wayland_finish_move_resize). */\n",
        "\n  /* Buffer rect. */",
    );
    let port_wayland_set = block(
        &port_wayland,
        "static void\nupdate_wayland_frame_extents (",
        "\n}\n",
    );

    let dir = Path::new("build/window-frame-extents-parity");
    fs::create_dir_all(dir).expect("fixture directory");
    let fixture = dir.join("fixture.c");
    let library_path = dir.join("fixture.so");
    fs::write(
        &fixture,
        format!(
            "{HEADER}\nstatic void reference_set_x11 ({reference_x11}\n}}\n\
             static void port_set_x11 ({port_x11}\n}}\n\
             static void reference_set_wayland (MetaWindow *window, MetaWaylandSurface *surface, MtkRectangle new_geom, int geometry_scale) {{\n{reference_wayland_set}\n}}\n\
             static void update_wayland_frame_extents ({port_wayland_set}\n}}\n\
             static void reference_scale_wayland (MetaWindow *window, float scale_factor) {{\n{reference_scale}\n}}\n{DRIVER}"
        ),
    )
    .expect("write comparison fixture");

    let flags = Command::new("pkg-config")
        .args(["--libs", "gobject-2.0"])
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
            .expect("compile frame extent fixture")
            .success()
    );
    CString::new(library_path.as_os_str().as_encoded_bytes()).expect("fixture library path")
}

fn main() {
    let path = compare_library();
    // SAFETY: Keep the produced library loaded while its functions are called.
    let library = unsafe { dlopen(path.as_ptr(), 2) };
    assert!(!library.is_null());
    // SAFETY: The symbol name is NUL-terminated and the library is live.
    let symbol = unsafe { dlsym(library, c"run_frame_extents_fixture".as_ptr()) };
    assert!(!symbol.is_null());
    type Probe = unsafe extern "C" fn(c_int, *const Step, *mut Trace);
    // SAFETY: The fixture defines this exact function signature.
    let probe = unsafe { std::mem::transmute::<*mut c_void, Probe>(symbol) };
    let run = |original, steps: &[Step; STEPS]| {
        let mut traces = [Trace::default(); STEPS];
        // SAFETY: Both arrays remain live across the synchronous fixture.
        unsafe { probe(original, steps.as_ptr(), traces.as_mut_ptr()) };
        traces
    };

    let mut random = 0xc395_acde_4b58_3f83u64;
    let mut next = || {
        random ^= random << 13;
        random ^= random >> 7;
        random ^= random << 17;
        random as u32
    };
    const CASES: usize = 2048;
    for sequence in 0..CASES {
        let property = Border(std::array::from_fn(|_| (next() % 600) as i16 - 300));
        let steps = std::array::from_fn(|index| Step {
            flags: [0, 3, 1, 1, 0, 0][index] | (next() & 4),
            property: if index == 3 {
                Border::default()
            } else {
                property
            },
            geometry: [
                (next() % 5000) as c_int - 2500,
                (next() % 5000) as c_int - 2500,
                (next() % 32000) as c_int + 1,
                (next() % 32000) as c_int + 1,
            ],
            surface_size: [(next() % 32000) as c_int, (next() % 32000) as c_int],
            scale: (next() % 4) as c_int + 1,
            factor: [0.5, 0.75, 1.0, 1.5, 2.0, 3.0][index],
        });
        let reference = run(1, &steps);
        assert_eq!(reference[1].effects, 123);
        assert_eq!(reference[2].effects, 0);
        assert_eq!(reference[3].x11_present, 1);
        assert_eq!(reference[3].x11, Border::default());
        assert_eq!(reference[4].effects, 3);
        assert_eq!(reference[4].x11_present, 0);
        assert_eq!(reference[5].effects, 0);
        assert_eq!(
            run(0, &steps),
            reference,
            "frame extent sequence {sequence}"
        );
    }
    // SAFETY: No later code calls the fixture.
    assert_eq!(unsafe { dlclose(library) }, 0);
    println!(
        "{CASES} sequences of {STEPS} X11 property and Wayland stage border updates matched Mutter 51.1"
    );
}

const HEADER: &str = r#"
#include <stddef.h>
#include <stdint.h>
#include <string.h>
typedef int gboolean;
#define TRUE 1
#define FALSE 0
#define META_QUEUE_MOVE_RESIZE 1
typedef struct { int16_t left, right, top, bottom; } MetaFrameBorder;
typedef struct { int16_t storage[5]; } Gr8WindowFrameExtents;
typedef struct { int x, y, width, height; } MtkRectangle;
typedef struct { int has_custom_frame_extents; } MetaWindowX11Private;
typedef struct {
  unsigned int flags;
  MetaFrameBorder property;
  MtkRectangle geometry;
  int surface_width, surface_height, scale;
  float factor;
} Step;
typedef struct {
  MetaFrameBorder x11, wayland, rescaled;
  int x11_present;
  unsigned int effects;
  MtkRectangle x11_frame, x11_unconstrained;
} Trace;
typedef struct MetaWindow {
  MetaWindowX11Private x11;
  MetaFrameBorder custom_frame_extents;
  Gr8WindowFrameExtents owner;
  MtkRectangle frame, unconstrained_rect;
  struct MetaWindow *config;
  unsigned int effects;
  int original;
} MetaWindow;
typedef MetaWindow MetaWindowX11;
typedef const Step MetaWaylandSurface;
#define META_WINDOW_X11(value) (value)
void gr8_window_frame_extents_init (Gr8WindowFrameExtents *);
MetaFrameBorder gr8_window_frame_extents_read (const Gr8WindowFrameExtents *);
gboolean gr8_window_frame_extents_has_x11 (const Gr8WindowFrameExtents *);
gboolean gr8_window_frame_extents_update_x11 (Gr8WindowFrameExtents *, const MetaFrameBorder *);
void gr8_window_frame_extents_set_wayland (Gr8WindowFrameExtents *, MetaFrameBorder);
MetaFrameBorder gr8_window_frame_extents_scale_wayland (Gr8WindowFrameExtents *, float);

static MetaFrameBorder read_border (MetaWindow *window) {
  return window->original ? window->custom_frame_extents : gr8_window_frame_extents_read (&window->owner);
}
static MetaWindowX11Private *meta_window_x11_get_private (MetaWindowX11 *window) {
  return &window->x11;
}
static gboolean meta_window_update_x11_custom_frame_extents (MetaWindow *window, const MetaFrameBorder *border) {
  return gr8_window_frame_extents_update_x11 (&window->owner, border);
}
static void meta_window_set_wayland_custom_frame_extents (MetaWindow *window, MetaFrameBorder border) {
  gr8_window_frame_extents_set_wayland (&window->owner, border);
}
static gboolean meta_wayland_surface_get_buffer (MetaWaylandSurface *surface) { return surface->flags & 4; }
static int meta_wayland_surface_get_width (MetaWaylandSurface *surface) { return surface->surface_width; }
static int meta_wayland_surface_get_height (MetaWaylandSurface *surface) { return surface->surface_height; }
static MtkRectangle meta_window_config_get_rect (MetaWindow *config) { return config->frame; }
static void meta_window_config_update_rect (struct MetaWindow *config, MtkRectangle rect) {
  config->frame = rect;
  config->effects = config->effects * 10 + 1;
}
static MtkRectangle meta_window_get_unconstrained_rect (MetaWindow *window) { return window->unconstrained_rect; }
static void meta_window_update_unconstrained_rect (MetaWindow *window, MtkRectangle rect) {
  window->unconstrained_rect = rect;
  window->effects = window->effects * 10 + 2;
}
static void meta_window_client_rect_to_frame_rect (MetaWindow *window, const MtkRectangle *rect, MtkRectangle *output) {
  MetaFrameBorder border = read_border (window);
  if (output == &window->unconstrained_rect)
    window->effects = window->effects * 10 + 2;
  *output = (MtkRectangle) { rect->x + border.left, rect->y + border.top,
                            rect->width - border.left - border.right,
                            rect->height - border.top - border.bottom };
}
static void meta_window_queue (MetaWindow *window, int queue) {
  (void) queue;
  window->effects = window->effects * 10 + 3;
}
"#;

const DRIVER: &str = r#"
void run_frame_extents_fixture (int original, const Step steps[6], Trace traces[6]) {
  MetaWindow x11 = { .original = original, .frame = { 10, 20, 600, 450 }, .unconstrained_rect = { 5, 15, 700, 500 } };
  MetaWindow wayland = { .original = original };
  x11.config = &x11;
  if (!original) {
    gr8_window_frame_extents_init (&x11.owner);
    gr8_window_frame_extents_init (&wayland.owner);
  }
  for (int i = 0; i < 6; i++) {
    const Step *step = &steps[i];
    MetaFrameBorder border = step->property;
    MetaFrameBorder *property = (step->flags & 1) ? &border : NULL;
    x11.effects = 0;
    if (original) {
      reference_set_x11 (&x11, property, step->flags & 2);
      reference_set_wayland (&wayland, step, step->geometry, step->scale);
      traces[i].wayland = read_border (&wayland);
      reference_scale_wayland (&wayland, step->factor);
      traces[i].rescaled = read_border (&wayland);
      traces[i].x11_present = x11.x11.has_custom_frame_extents;
    } else {
      port_set_x11 (&x11, property, step->flags & 2);
      update_wayland_frame_extents (&wayland, step, step->geometry, step->scale);
      traces[i].wayland = read_border (&wayland);
      traces[i].rescaled = gr8_window_frame_extents_scale_wayland (&wayland.owner, step->factor);
      traces[i].x11_present = gr8_window_frame_extents_has_x11 (&x11.owner);
    }
    traces[i].x11 = read_border (&x11);
    traces[i].effects = x11.effects;
    traces[i].x11_frame = x11.frame;
    traces[i].x11_unconstrained = x11.unconstrained_rect;
  }
}
"#;
