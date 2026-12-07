// SPDX-License-Identifier: GPL-2.0-or-later

//! Compare exact Mutter 51.1 icon-geometry wrappers with the Rust-backed ones.

use std::ffi::{CString, c_int, c_uint, c_void};
use std::fs;
use std::path::Path;
use std::process::Command;

const REFERENCE: &str = "9134e3a5869ce232bf95b77519005865747ba603:src/core/window.c";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
struct Rect([c_int; 4]);

#[derive(Debug)]
#[repr(C)]
struct Input {
    first: Rect,
    replacement: Rect,
    sentinel: Rect,
}

#[derive(Debug, Default, PartialEq, Eq)]
#[repr(C)]
struct Observation {
    present: c_int,
    copied: c_int,
    output: Rect,
}

#[derive(Debug, Default, PartialEq, Eq)]
#[repr(C)]
struct Trace {
    observations: [Observation; 7],
    rejected: c_uint,
}

// SAFETY: Linux dynamic loader functions.
unsafe extern "C" {
    fn dlopen(name: *const std::ffi::c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const std::ffi::c_char) -> *mut c_void;
    fn dlclose(handle: *mut c_void) -> c_int;
}

fn wrappers(source: &str, prefix: &str) -> String {
    let start = "gboolean\nmeta_window_get_icon_geometry (";
    let (_, after_start) = source.split_once(start).expect("icon geometry getter");
    let (wrapped, _) = after_start
        .split_once("\nstatic GList*\nmeta_window_get_workspaces (")
        .expect("end of icon geometry wrappers");
    format!("{start}{wrapped}")
        .replace("meta_window_get_icon_geometry", &format!("{prefix}_get"))
        .replace("meta_window_set_icon_geometry", &format!("{prefix}_set"))
}

fn compare_library() -> CString {
    let output = Command::new("git")
        .args(["show", REFERENCE])
        .output()
        .expect("read pinned window sources");
    assert!(output.status.success());
    let original = String::from_utf8(output.stdout).expect("reference source UTF-8");
    let port = fs::read_to_string("mutter/src/core/window.c").expect("read Rust-backed wrappers");
    let directory = Path::new("build/window-icon-geometry-parity");
    fs::create_dir_all(directory).expect("create fixture directory");
    let fixture = directory.join("fixture.c");
    let library_path = directory.join("fixture.so");
    fs::write(
        &fixture,
        format!(
            "{HEADER}{}{}{DRIVER}",
            wrappers(&original, "reference"),
            wrappers(&port, "port")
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
            .expect("compile icon geometry fixture")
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
    let symbol = unsafe { dlsym(library, c"run_icon_geometry_fixture".as_ptr()) };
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

    let mut random = 0x726f_64bc_b654_c175u64;
    let mut next_rect = || {
        Rect(std::array::from_fn(|_| {
            random ^= random << 13;
            random ^= random >> 7;
            random ^= random << 17;
            random as c_int
        }))
    };
    const CASES: usize = 2048;
    for sequence in 0..CASES {
        let input = Input {
            first: next_rect(),
            replacement: next_rect(),
            sentinel: next_rect(),
        };
        let reference = run(1, &input);
        assert_eq!(reference.rejected, 4);
        assert_eq!(reference.observations[0].output, input.sentinel);
        assert_eq!(reference.observations[1].output, input.first);
        assert_eq!(reference.observations[4].output, input.replacement);
        assert_eq!(reference.observations[5].output, input.sentinel);
        assert_eq!(reference.observations[6].present, 1);
        assert_eq!(reference.observations[6].output, Rect::default());
        assert_eq!(
            run(0, &input),
            reference,
            "icon geometry sequence {sequence}"
        );
    }

    // SAFETY: All fixture calls have ended.
    assert_eq!(unsafe { dlclose(library) }, 0);
    println!("{CASES} icon geometry sequences matched Mutter 51.1");
}

const HEADER: &str = r#"
#include <glib.h>
typedef struct { int x, y, width, height; } MtkRectangle;
typedef struct { int storage[5]; } Gr8WindowIconGeometry;
typedef struct { Gr8WindowIconGeometry icon_geometry; } MetaWindowPrivate;
typedef struct {
  gboolean override_redirect;
  gboolean icon_geometry_set;
  MtkRectangle icon_geometry;
  MetaWindowPrivate priv;
} MetaWindow;

void gr8_window_icon_geometry_init (Gr8WindowIconGeometry *);
void gr8_window_icon_geometry_finalize (Gr8WindowIconGeometry *);
gboolean gr8_window_icon_geometry_get (const Gr8WindowIconGeometry *, MtkRectangle *);
void gr8_window_icon_geometry_set (Gr8WindowIconGeometry *, const MtkRectangle *);

static MetaWindowPrivate *meta_window_get_instance_private (MetaWindow *window) {
  return &window->priv;
}

static guint rejected;
/* Keep the exact guard expression and return but count diagnostic calls. */
#undef g_return_val_if_fail
#define g_return_val_if_fail(condition, result) \
  G_STMT_START { if (!(condition)) { rejected++; return (result); } } G_STMT_END
"#;

const DRIVER: &str = r#"
typedef struct { MtkRectangle first, replacement, sentinel; } Input;
typedef struct { gboolean present, copied; MtkRectangle output; } Observation;
typedef struct { Observation observations[7]; guint rejected; } Trace;

typedef gboolean (*Get) (MetaWindow *, MtkRectangle *);
typedef void (*Set) (MetaWindow *, MtkRectangle *);

static Observation observe (Get get, MetaWindow *window, MtkRectangle sentinel) {
  Observation record = { 0 };
  record.output = sentinel;
  record.present = get (window, NULL);
  record.copied = get (window, &record.output);
  return record;
}

void run_icon_geometry_fixture (gboolean original, const Input *input, Trace *trace) {
  MetaWindow window = { 0 };
  Get get = original ? reference_get : port_get;
  Set set = original ? reference_set : port_set;
  MtkRectangle first = input->first;
  MtkRectangle replacement = input->replacement;
  MtkRectangle zero = { 0 };

  if (!original)
    gr8_window_icon_geometry_init (&window.priv.icon_geometry);
  rejected = 0;
  trace->observations[0] = observe (get, &window, input->sentinel);
  set (&window, &first);
  trace->observations[1] = observe (get, &window, input->sentinel);
  window.override_redirect = TRUE;
  trace->observations[2] = observe (get, &window, input->sentinel);
  set (&window, &replacement);
  trace->observations[3] = observe (get, &window, input->sentinel);
  window.override_redirect = FALSE;
  trace->observations[4] = observe (get, &window, input->sentinel);
  set (&window, NULL);
  trace->observations[5] = observe (get, &window, input->sentinel);
  set (&window, &zero);
  trace->observations[6] = observe (get, &window, input->sentinel);
  trace->rejected = rejected;
  if (!original)
    gr8_window_icon_geometry_finalize (&window.priv.icon_geometry);
}
"#;
