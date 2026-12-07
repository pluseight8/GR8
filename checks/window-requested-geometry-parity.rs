// SPDX-License-Identifier: GPL-2.0-or-later

//! Compare the X11 request rectangle and WM_NORMAL_HINTS copy from Mutter 51.1.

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
    property: Rect,
    flags: c_long,
    min_width: c_int,
    min_height: c_int,
}

#[derive(Debug, Default, PartialEq, Eq)]
#[repr(C)]
struct Snapshot {
    request: Rect,
    flags: c_long,
    min_width: c_int,
    min_height: c_int,
}

#[derive(Debug, Default)]
#[repr(C)]
struct Trace {
    observations: [Snapshot; 4],
    native_coordinates: Rect,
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

fn hint_copy(source: &str, name: &str) -> String {
    let (_, tail) = source
        .split_once("void\nmeta_window_set_normal_hints (")
        .expect("normal hint adapter");
    let (body, _) = tail
        .split_once("  /* Get base size hints */")
        .expect("hint copy ends before normalization");
    format!("static void\n{name} ({body}\n}}\n")
}

fn compare_library() -> CString {
    let original = archived("src/core/window.c");
    let original_x11 = archived("src/x11/window-x11.c");
    let port = fs::read_to_string("mutter/src/core/window.c").expect("read GR8 wrappers");
    let port_x11 =
        fs::read_to_string("mutter/src/x11/window-props.c").expect("read GR8 X11 adapter");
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
            "{HEADER}{}{}\nstatic void reference_request (MetaWindow *window, MtkRectangle rect)\n{{\n{original_request}\n}}\n\
             MtkRectangle\nmeta_window_get_requested_geometry ({port_accessors}\n\
             static MetaSizeHints\nget_size_hints_snapshot ({port_snapshot}\n{DRIVER}",
            hint_copy(&original, "reference_hints"),
            hint_copy(&port, "port_hints"),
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
        let input = Input {
            first,
            second,
            property,
            flags: c_long::from(next()),
            min_width: next(),
            min_height: next(),
        };
        let reference = run(1, &input);
        assert_eq!(reference.observations[0].request, Rect::default());
        assert_eq!(reference.observations[1].request, first);
        assert_eq!(reference.observations[2].request, second);
        assert_eq!(reference.observations[3].request, second);
        assert_eq!(reference.observations[1].flags, input.flags);
        assert_eq!(reference.observations[3].flags, 0);
        let port = run(0, &input);
        assert_eq!(
            port.observations, reference.observations,
            "request sequence {sequence}"
        );
        assert_eq!(port.native_coordinates, Rect::default());
    }

    // SAFETY: All fixture calls have ended.
    assert_eq!(unsafe { dlclose(library) }, 0);
    println!("{CASES} X11 request and normal-hint copy sequences matched Mutter 51.1");
}

const HEADER: &str = r#"
#include <glib.h>
typedef struct { int x, y, width, height; } MtkRectangle;
typedef struct { long flags; int x, y, width, height; int min_width, min_height; } MetaSizeHints;
typedef struct { int storage[4]; } Gr8WindowRequestedGeometry;
typedef struct { Gr8WindowRequestedGeometry requested_geometry; } MetaWindowPrivate;
typedef struct { MetaSizeHints size_hints; MetaWindowPrivate priv; } MetaWindow;

void gr8_window_requested_geometry_init (Gr8WindowRequestedGeometry *);
void gr8_window_requested_geometry_finalize (Gr8WindowRequestedGeometry *);
MtkRectangle gr8_window_requested_geometry_read (const Gr8WindowRequestedGeometry *);
void gr8_window_requested_geometry_store (Gr8WindowRequestedGeometry *, MtkRectangle);

static MetaWindowPrivate *meta_window_get_instance_private (MetaWindow *window) {
  return &window->priv;
}
"#;

const DRIVER: &str = r#"
typedef struct { MtkRectangle first, second, property; long flags; int min_width, min_height; } Input;
typedef struct { MtkRectangle request; long flags; int min_width, min_height; } Snapshot;
typedef struct { Snapshot observations[4]; MtkRectangle native_coordinates; } Trace;

static Snapshot observe (gboolean original, MetaWindow *window) {
  MetaSizeHints hints = original ? window->size_hints : get_size_hints_snapshot (window);
  return (Snapshot) {
    { hints.x, hints.y, hints.width, hints.height },
    hints.flags, hints.min_width, hints.min_height
  };
}

void run_requested_geometry_fixture (gboolean original, const Input *input, Trace *trace) {
  MetaWindow window = { 0 };
  void (*request) (MetaWindow *, MtkRectangle) =
    original ? reference_request : meta_window_set_requested_geometry;
  void (*install) (MetaWindow *, MetaSizeHints *) = original ? reference_hints : port_hints;
  MetaSizeHints hints = {
    input->flags, input->property.x, input->property.y, input->property.width, input->property.height,
    input->min_width, input->min_height
  };

  if (!original)
    gr8_window_requested_geometry_init (&window.priv.requested_geometry);
  trace->observations[0] = observe (original, &window);
  request (&window, input->first);
  install (&window, &hints);
  trace->observations[1] = observe (original, &window);
  request (&window, input->second);
  trace->observations[2] = observe (original, &window);
  install (&window, NULL);
  trace->observations[3] = observe (original, &window);
  trace->native_coordinates = (MtkRectangle) {
    window.size_hints.x, window.size_hints.y, window.size_hints.width, window.size_hints.height
  };
  if (!original)
    gr8_window_requested_geometry_finalize (&window.priv.requested_geometry);
}
"#;
