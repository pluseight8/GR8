// SPDX-License-Identifier: GPL-2.0-or-later

//! Compare X11 and Wayland size hints with Mutter 51.1.

use std::ffi::{CString, c_int, c_long, c_void};
use std::fs;
use std::path::Path;
use std::process::Command;

const REFERENCE: &str = "9134e3a5869ce232bf95b77519005865747ba603";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
struct Rect([c_int; 4]);

#[derive(Debug)]
#[repr(C)]
struct Input {
    first: Rect,
    second: Rect,
    hints: Hints,
    wayland_min: [c_int; 2],
    wayland_max: [c_int; 2],
    border: [i16; 4],
    scale: c_int,
    scale_change: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
struct Hints {
    flags: c_long,
    request: Rect,
    min: [c_int; 2],
    max: [c_int; 2],
    increment: [c_int; 2],
    min_aspect: [c_int; 2],
    max_aspect: [c_int; 2],
    base: [c_int; 2],
    gravity: c_int,
}

#[derive(Debug, Default)]
#[repr(C)]
struct Trace {
    observations: [Hints; 4],
    native_coordinates: Rect,
    wayland: [Hints; 3],
    diagnostics: u64,
}

// SAFETY: Linux dynamic loader functions.
unsafe extern "C" {
    fn dlopen(name: *const std::ffi::c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const std::ffi::c_char) -> *mut c_void;
    fn dlclose(handle: *mut c_void) -> c_int;
}

fn archived(path: &str) -> String {
    let output = Command::new("git")
        .args(["show", &format!("{REFERENCE}:{path}")])
        .output()
        .expect("read pinned source");
    assert!(output.status.success(), "missing pinned {path}");
    String::from_utf8(output.stdout).expect("reference source UTF-8")
}

fn normalizer(source: &str, name: &str) -> String {
    let (_, tail) = source
        .split_once("void\nmeta_window_set_normal_hints (")
        .expect("normal hint adapter");
    let (body, _) = tail
        .split_once("\n/**\n * meta_window_stage_to_protocol_rect:")
        .expect("end of normalization and its native adapters");
    format!("static void\n{name} ({body}\n")
}

fn compare_library() -> CString {
    let original = archived("src/core/window.c");
    let original_x11 = archived("src/x11/window-x11.c");
    let port = fs::read_to_string("mutter/src/core/window.c").expect("read GR8 wrappers");
    let port_x11 =
        fs::read_to_string("mutter/src/x11/window-props.c").expect("read GR8 X11 adapter");
    let original_wayland = archived("src/wayland/meta-window-wayland.c");
    let port_wayland = fs::read_to_string("mutter/src/wayland/meta-window-wayland.c")
        .expect("read GR8 Wayland adapter");
    let (_, scale) = original_wayland
        .split_once("static void\nscale_size (")
        .expect("original scaling helper");
    let (scale, _) = scale
        .split_once("\nstatic void\nscale_rect_size (")
        .unwrap();
    let (_, reference_limits) = original_wayland
        .split_once("void\nmeta_window_wayland_set_min_size (")
        .expect("original Wayland minimum setter");
    let (reference_limits, _) = reference_limits
        .split_once("\nvoid\nmeta_window_wayland_get_min_size (")
        .unwrap();
    let (_, port_limits) = port_wayland
        .split_once("static void\nset_wayland_size_hint (")
        .expect("GR8 Wayland hint adapter");
    let (port_limits, _) = port_limits
        .split_once("\nvoid\nmeta_window_wayland_get_min_size (")
        .unwrap();
    let (_, original_request) = original_x11
        .split_once("  /* size_hints are the \"request\" */\n")
        .expect("original request copy");
    let (original_request, _) = original_request
        .split_once("\n\n  priv->xvisual")
        .expect("end of original request copy");
    let (_, port_accessors) = port
        .split_once("MtkRectangle\nmeta_window_get_requested_geometry (")
        .expect("Rust-backed request accessors");
    let (port_accessors, _) = port_accessors
        .split_once("\nvoid\nmeta_window_set_normal_hints (")
        .expect("end of request accessors");
    let (_, diagnostic) = port
        .split_once("typedef enum\n{\n  GR8_SIZE_HINT_BASE,")
        .expect("normal hint diagnostic type");
    let (diagnostic, _) = diagnostic
        .split_once("\ntypedef void (* Gr8DescribeSizeHints)")
        .expect("end of normal hint diagnostic type");
    let (_, port_snapshot) = port_x11
        .split_once("static MetaSizeHints\nget_size_hints_snapshot (")
        .expect("normal hint snapshot");
    let (port_snapshot, _) = port_snapshot
        .split_once("\nstatic void\nreload_normal_hints (")
        .expect("end of normal hint snapshot");

    let directory = Path::new("build/window-requested-geometry-parity");
    fs::create_dir_all(directory).expect("create fixture directory");
    let fixture = directory.join("fixture.c");
    let library_path = directory.join("fixture.so");
    fs::write(
        &fixture,
        format!(
            "{HEADER}typedef enum\n{{\n  GR8_SIZE_HINT_BASE,{diagnostic}{}\nstatic void reference_request (MetaWindow *window, MtkRectangle rect)\n{{\n{original_request}\n}}\n\
             MtkRectangle\nmeta_window_get_requested_geometry ({port_accessors}\n\
             {}\n\
             static MetaSizeHints\nget_size_hints_snapshot ({port_snapshot}\n\
             static void\nscale_size ({scale}\n\
             #define meta_window_wayland_set_min_size reference_min\n\
             #define meta_window_wayland_set_max_size reference_max\n\
             void\nmeta_window_wayland_set_min_size ({reference_limits}\n\
             #undef meta_window_wayland_set_min_size\n\
             #undef meta_window_wayland_set_max_size\n\
             static void\nset_wayland_size_hint ({port_limits}\n{DRIVER}",
            normalizer(&original, "reference_hints"),
            normalizer(&port, "port_hints"),
        ),
    )
    .expect("write fixture");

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
                "-Wno-unused-variable",
                "-fPIC",
                "-shared",
                "-Wl,-z,defs",
            ])
            .arg(fixture)
            .arg(object)
            .args(flags.split_whitespace())
            .arg("-lm")
            .arg("-o")
            .arg(&library_path)
            .status()
            .expect("compile request geometry fixture")
            .success()
    );
    CString::new(library_path.as_os_str().as_encoded_bytes()).expect("fixture library path")
}

fn main() {
    let path = compare_library();
    // SAFETY: The produced library remains loaded throughout all fixture calls.
    let library = unsafe { dlopen(path.as_ptr(), 2) };
    assert!(!library.is_null());
    // SAFETY: Look up a NUL-terminated symbol in the loaded fixture.
    let symbol = unsafe { dlsym(library, c"run_requested_geometry_fixture".as_ptr()) };
    assert!(!symbol.is_null());
    type Probe = unsafe extern "C" fn(c_int, *const Input, *mut Trace);
    // SAFETY: The fixture defines this exact function signature.
    let probe = unsafe { std::mem::transmute::<*mut c_void, Probe>(symbol) };
    let run = |original, input: &Input| {
        let mut output = Trace::default();
        // SAFETY: Both arguments remain live during the synchronous operation.
        unsafe { probe(original, input, &mut output) };
        output
    };

    let mut random = 0xc13e_25bb_8d72_69f1u64;
    let mut next = || {
        random ^= random << 13;
        random ^= random >> 7;
        random ^= random << 17;
        random as c_int
    };
    const CASES: usize = 2048;
    for sequence in 0..CASES {
        let first = Rect(std::array::from_fn(|_| next()));
        let second = Rect(std::array::from_fn(|_| next()));
        let property = Rect(std::array::from_fn(|_| next()));
        let flags = c_long::from(next());
        let mut size = || std::array::from_fn(|_| next() % 1600);
        let mut hints = Hints {
            flags,
            request: property,
            min: size(),
            max: size(),
            increment: size(),
            min_aspect: size(),
            max_aspect: size(),
            base: size(),
            gravity: next() % 11,
        };
        if sequence % 4 == 0 {
            hints.max[sequence % 2] = c_int::MAX;
        }
        let input = Input {
            first,
            second,
            hints,
            wayland_min: [next().rem_euclid(400), next().rem_euclid(320)],
            wayland_max: [next().rem_euclid(640), 0],
            border: std::array::from_fn(|_| (next() % 24) as i16),
            scale: 1 + sequence as c_int % 3,
            scale_change: [0.5, 1.25, 2.0][sequence % 3],
        };
        let reference = run(1, &input);
        assert_eq!(reference.observations[0].request, Rect::default());
        assert_eq!(reference.observations[1].request, first);
        assert_eq!(reference.observations[2].request, second);
        assert_eq!(reference.observations[3].request, second);
        let port = run(0, &input);
        assert_eq!(
            port.observations, reference.observations,
            "request sequence {sequence}"
        );
        assert_eq!(
            port.diagnostics, reference.diagnostics,
            "diagnostic order {sequence}"
        );
        assert_eq!(port.native_coordinates, Rect::default());
        assert_eq!(port.wayland, reference.wayland, "Wayland limits {sequence}");
    }

    // SAFETY: All fixture calls have ended.
    assert_eq!(unsafe { dlclose(library) }, 0);
    println!(
        "{CASES} X11 normalization, request and diagnostic sequences and {CASES} Wayland limits and scaling sequences matched Mutter 51.1"
    );
}

const HEADER: &str = r#"
#include <glib.h>
#include <stdarg.h>
typedef struct { int x, y, width, height; } MtkRectangle;
typedef struct {
  long flags;
  int x, y, width, height, min_width, min_height, max_width, max_height, width_inc, height_inc;
  struct { int x, y; } min_aspect, max_aspect;
  int base_width, base_height, win_gravity;
} MetaSizeHints;
typedef struct { gint16 left, right, top, bottom; } MetaFrameBorder;
typedef struct _Gr8SizeHintsDiagnostic Gr8SizeHintsDiagnostic;
typedef struct { long alignment; int storage[17]; } Gr8WindowSizeHints;
typedef struct { int storage[4]; } Gr8WindowRequestedGeometry;
typedef struct {
  Gr8WindowRequestedGeometry requested_geometry;
  Gr8WindowSizeHints size_hints;
} MetaWindowPrivate;
typedef struct {
  MetaSizeHints size_hints;
  MetaWindowPrivate priv;
  const char *desc;
  MetaFrameBorder custom_frame_extents;
  int scale;
} MetaWindow;

#define META_SIZE_HINTS_PROGRAM_MIN_SIZE (1L << 4)
#define META_SIZE_HINTS_PROGRAM_MAX_SIZE (1L << 5)
#define META_SIZE_HINTS_PROGRAM_RESIZE_INCREMENTS (1L << 6)
#define META_SIZE_HINTS_PROGRAM_ASPECT (1L << 7)
#define META_SIZE_HINTS_PROGRAM_BASE_SIZE (1L << 8)
#define META_SIZE_HINTS_PROGRAM_WIN_GRAVITY (1L << 9)
#define META_GRAVITY_NORTH_WEST 1
#define WITH_VERBOSE_MODE 1
#define meta_is_topic_enabled(topic) TRUE
#define meta_topic(topic, ...) collect_diagnostic (__VA_ARGS__)

static guint64 diagnostics;

static void collect_diagnostic (const char *format, ...) {
  va_list args;
  va_start (args, format);
  g_autofree char *message = g_strdup_vprintf (format, args);
  va_end (args);
  for (size_t i = 0; i <= strlen (message); i++)
    diagnostics = (diagnostics ^ (guint8) message[i]) * G_GUINT64_CONSTANT (1099511628211);
}

void gr8_window_requested_geometry_init (Gr8WindowRequestedGeometry *);
void gr8_window_requested_geometry_finalize (Gr8WindowRequestedGeometry *);
MtkRectangle gr8_window_requested_geometry_read (const Gr8WindowRequestedGeometry *);
void gr8_window_requested_geometry_store (Gr8WindowRequestedGeometry *, MtkRectangle);
MetaSizeHints gr8_window_size_hints_read (const Gr8WindowSizeHints *);
void gr8_window_size_hints_normalize (Gr8WindowSizeHints *, const MetaSizeHints *, const char *,
                                      void (*)(const char *, const Gr8SizeHintsDiagnostic *));
void gr8_window_size_hints_rescale (Gr8WindowSizeHints *, float);
void gr8_window_size_hints_set_wayland (Gr8WindowSizeHints *, gboolean, int, int, float, MetaFrameBorder);

static MetaWindowPrivate *meta_window_get_instance_private (MetaWindow *window) {
  return &window->priv;
}

static int meta_window_wayland_get_geometry_scale (MetaWindow *window) {
  return window->scale;
}

static MetaFrameBorder meta_window_get_custom_frame_extents (MetaWindow *window) {
  return window->custom_frame_extents;
}
"#;

const DRIVER: &str = r#"
typedef struct {
  MtkRectangle first, second;
  MetaSizeHints hints;
  int wayland_min[2], wayland_max[2];
  MetaFrameBorder border;
  int scale;
  float scale_change;
} Input;
typedef struct {
  MetaSizeHints observations[4];
  MtkRectangle native_coordinates;
  MetaSizeHints wayland[3];
  guint64 diagnostics;
} Trace;

static MetaSizeHints observe (gboolean original, MetaWindow *window) {
  return original ? window->size_hints : get_size_hints_snapshot (window);
}

void run_requested_geometry_fixture (gboolean original, const Input *input, Trace *trace) {
  MetaWindow window = {
    .desc = "fixture",
    .custom_frame_extents = input->border,
    .scale = input->scale,
  };
  void (*request) (MetaWindow *, MtkRectangle) =
    original ? reference_request : meta_window_set_requested_geometry;
  MetaSizeHints hints = input->hints;

  diagnostics = G_GUINT64_CONSTANT (14695981039346656037);
  if (!original)
    gr8_window_requested_geometry_init (&window.priv.requested_geometry);
  trace->observations[0] = observe (original, &window);
  request (&window, input->first);
  if (original)
    reference_hints (&window, &hints);
  else
    port_hints (&window, &hints);
  trace->observations[1] = observe (original, &window);
  request (&window, input->second);
  trace->observations[2] = observe (original, &window);
  if (original)
    reference_hints (&window, NULL);
  else
    port_hints (&window, NULL);
  trace->observations[3] = observe (original, &window);
  hints = original ? window.size_hints : meta_window_get_normal_hints (&window);
  trace->native_coordinates = (MtkRectangle) {
    hints.x, hints.y, hints.width, hints.height
  };

  void (*min_size) (MetaWindow *, int, int) = original ? reference_min : meta_window_wayland_set_min_size;
  void (*max_size) (MetaWindow *, int, int) = original ? reference_max : meta_window_wayland_set_max_size;
  min_size (&window, input->wayland_min[0], input->wayland_min[1]);
  max_size (&window, input->wayland_max[0], input->wayland_max[1]);
  trace->wayland[0] = observe (original, &window);
  if (original) {
    scale_size (&window.size_hints.min_width, &window.size_hints.min_height, input->scale_change);
    scale_size (&window.size_hints.max_width, &window.size_hints.max_height, input->scale_change);
  } else {
    meta_window_rescale_size_hints (&window, input->scale_change);
  }
  trace->wayland[1] = observe (original, &window);
  min_size (&window, 0, 0);
  max_size (&window, 0, 0);
  trace->wayland[2] = observe (original, &window);
  trace->diagnostics = diagnostics;
  if (!original)
    gr8_window_requested_geometry_finalize (&window.priv.requested_geometry);
}
"#;
