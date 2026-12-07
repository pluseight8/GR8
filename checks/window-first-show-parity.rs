// SPDX-License-Identifier: GPL-2.0-or-later

//! Compare first-show focus effects and startup times with Mutter 51.1.

use std::ffi::{CStr, CString, c_char, c_int, c_uint, c_void};
use std::fs;
use std::path::Path;
use std::process::Command;

const REFERENCE: &str = "9134e3a5869ce232bf95b77519005865747ba603:src/core/window.c";
const STEPS: usize = 16;

#[derive(Clone, Copy)]
#[repr(C)]
struct Operation {
    focus: c_int,
    interactable: c_int,
    nested: c_int,
    close_during_roundtrip: c_int,
    time: c_uint,
    startup: c_uint,
    change_startup: c_int,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
struct Observation {
    trace: c_uint,
    timestamp: c_uint,
    startup_at_focus: c_int,
    startup_at_shown: c_int,
    last_startup: c_uint,
}

// SAFETY: Linux dynamic loader functions.
unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlclose(handle: *mut c_void) -> c_int;
}

fn section<'a>(source: &'a str, header: &str, end: &str) -> &'a str {
    let tail = &source[source.find(header).expect("find first-show block")..];
    &tail[..tail.find(end).expect("find first-show block end")]
}

fn compare_library() -> CString {
    let output = Command::new("git")
        .args(["show", REFERENCE])
        .output()
        .expect("read pinned source");
    assert!(output.status.success());
    let original = String::from_utf8(output.stdout).expect("reference source UTF-8");
    let original_show = &original[original.find("\nmeta_window_show (").unwrap()..];
    let focus = section(
        original_show,
        "  if (window->showing_for_first_time)",
        "\n\n  set_net_wm_state",
    );
    let clear = section(
        original_show,
        "  window->initial_timestamp_set = FALSE;",
        "\n\n  if (notify_demands_attention)",
    );
    let port = fs::read_to_string("mutter/src/core/window.c").expect("read Rust-backed wrappers");
    let wrappers = section(
        &port,
        "\nstatic guint\napply_first_show_focus (",
        "\nstatic void\nmeta_window_show (",
    );
    let directory = Path::new("build/window-first-show-parity");
    fs::create_dir_all(directory).expect("create fixture directory");
    let fixture = directory.join("fixture.c");
    let library = directory.join("fixture.so");
    fs::write(
        &fixture,
        format!(
            "{HEADER}\nstatic void reference_complete (MetaWindow *window, gboolean takes_focus_on_map) {{\n{focus}\n}}\n\
             static void reference_clear (MetaWindow *window) {{\n{clear}\n}}\n{wrappers}{DRIVER}",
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
            .arg(&library)
            .status()
            .expect("compile first-show fixture")
            .success()
    );
    CString::new(library.as_os_str().as_encoded_bytes()).expect("fixture library path")
}

fn main() {
    let path = compare_library();
    // SAFETY: The produced library remains loaded throughout all fixture calls.
    let library = unsafe { dlopen(path.as_ptr(), 2) };
    assert!(!library.is_null());
    let load = |name: &CStr| {
        // SAFETY: The fixture defines each requested NUL-terminated symbol.
        let symbol = unsafe { dlsym(library, name.as_ptr()) };
        assert!(!symbol.is_null());
        symbol
    };
    type Probe = unsafe extern "C" fn(c_int, c_int, *const Operation, c_uint, *mut Observation);
    // SAFETY: The fixture implements the exact Probe signature.
    let probe =
        unsafe { std::mem::transmute::<*mut c_void, Probe>(load(c"run_first_show_fixture")) };
    let run = |original, mapped, operations: &[Operation]| {
        let mut output = vec![Observation::default(); operations.len()];
        // SAFETY: Both slices remain live and contain the declared length.
        unsafe {
            probe(
                original,
                mapped,
                operations.as_ptr(),
                operations.len() as c_uint,
                output.as_mut_ptr(),
            )
        };
        output
    };

    let mut random = 0xc3b9_b2e8_a9a2_f834u64;
    let mut step = |bound: u64| {
        random ^= random << 13;
        random ^= random >> 7;
        random ^= random << 17;
        (random % bound) as c_int
    };
    const CASES: usize = 512;
    for sequence in 0..CASES {
        let mapped = step(2);
        let operations: [Operation; STEPS] = std::array::from_fn(|_| Operation {
            focus: step(2),
            interactable: step(2),
            nested: step(2),
            close_during_roundtrip: 0,
            time: [0, 1, 200, u32::MAX][step(4) as usize],
            startup: [0, 1, 200, u32::MAX][step(4) as usize],
            change_startup: step(3) - 1,
        });
        assert_eq!(
            run(0, mapped, &operations),
            run(1, mapped, &operations),
            "first-show sequence {sequence}"
        );
    }

    let initial = Operation {
        focus: 1,
        interactable: 1,
        nested: 1,
        close_during_roundtrip: 0,
        time: u32::MAX,
        startup: 0,
        change_startup: 1,
    };
    let repeated = Operation {
        startup: u32::MAX,
        ..initial
    };
    let observe = run(0, 0, &[initial, repeated]);
    assert_eq!(observe[0].trace, 0x1235);
    assert_eq!(observe[0].timestamp, u32::MAX);
    assert_eq!(observe[0].startup_at_focus, 1);
    assert_eq!(observe[0].startup_at_shown, 0);
    assert_eq!(observe[1].trace, 5);
    assert_eq!(observe[1].last_startup, u32::MAX);
    assert_eq!(run(0, 1, &[initial])[0].trace, 5);
    let queued = Operation {
        interactable: 0,
        ..initial
    };
    assert_eq!(run(0, 0, &[queued])[0].trace, 0x1245);
    let closed = Operation {
        close_during_roundtrip: 1,
        ..queued
    };
    assert_eq!(run(1, 0, &[closed])[0].trace, 0x1245);
    assert_eq!(run(0, 0, &[closed])[0].trace, 0x15);

    // SAFETY: No fixture functions will be called after this point.
    assert_eq!(unsafe { dlclose(library) }, 0);
    println!("{CASES} sequences of {STEPS} first-show and startup operations matched Mutter 51.1");
    println!("Nested first show consumed once and lost windows did not receive deferred focus");
}

const HEADER: &str = r#"
#include <glib.h>
typedef struct { guint storage[3]; } Gr8WindowFirstShow;
typedef struct { Gr8WindowFirstShow first_show; } MetaWindowPrivate;
typedef struct { guint32 value; gboolean present; } MetaWindowStartupTime;
typedef struct _MetaWindow MetaWindow;
typedef struct { MetaWindow *window; int closing; } MetaDisplay;
typedef struct {
  gboolean request_focus, interactable, nested, close_during_roundtrip;
  guint32 time, startup;
  int change_startup;
} Operation;
typedef struct {
  guint trace;
  guint32 timestamp;
  gboolean startup_at_focus, startup_at_shown;
  guint32 last_startup;
} Observation;
typedef void (*Complete) (MetaWindow *, gboolean);
struct _MetaWindow {
  MetaWindowPrivate priv;
  MetaDisplay *display;
  gboolean showing_for_first_time, initial_timestamp_set, unmanaging, original;
  guint32 initial_timestamp;
  Complete complete;
  Operation operation;
  Observation observed;
};
typedef enum {
  GR8_FIRST_SHOW_ROUNDTRIP, GR8_FIRST_SHOW_TARGET_STATUS, GR8_FIRST_SHOW_FOCUS,
  GR8_FIRST_SHOW_QUEUE_FOCUS
} Gr8FirstShowAction;
enum { GR8_FIRST_SHOW_LIVE = 1, GR8_FIRST_SHOW_INTERACTABLE = 2 };
void gr8_window_first_show_init (Gr8WindowFirstShow *);
void gr8_window_first_show_prepare (const Gr8WindowFirstShow *, gboolean);
gboolean gr8_window_first_show_pending (const Gr8WindowFirstShow *);
MetaWindowStartupTime gr8_window_first_show_startup_time (const Gr8WindowFirstShow *);
void gr8_window_first_show_set_startup (const Gr8WindowFirstShow *, guint32);
void gr8_window_first_show_clear_startup (const Gr8WindowFirstShow *);
void gr8_window_first_show_complete (const Gr8WindowFirstShow *, MetaWindow *, gboolean,
                                      guint (*) (MetaWindow *, guint, guint32));

static MetaWindowPrivate *meta_window_get_instance_private (MetaWindow *window) { return &window->priv; }
static MetaWindowStartupTime startup (MetaWindow *window) {
  if (window->original)
    return (MetaWindowStartupTime) { window->initial_timestamp, window->initial_timestamp_set };
  return gr8_window_first_show_startup_time (&window->priv.first_show);
}
static void record (MetaWindow *window, guint code) {
  gboolean first = window->original ? window->showing_for_first_time :
    gr8_window_first_show_pending (&window->priv.first_show);
  g_assert_false (first);
  window->observed.trace = (window->observed.trace << 4) + code;
}
static guint32 meta_display_get_current_time_roundtrip (MetaDisplay *display) {
  MetaWindow *window = display->window;
  record (window, 1);
  if (window->operation.nested) {
    window->operation.nested = FALSE;
    window->complete (window, TRUE);
  }
  if (window->operation.close_during_roundtrip)
    window->unmanaging = TRUE;
  return window->operation.time;
}
static gboolean meta_display_windows_are_interactable (MetaDisplay *display) {
  record (display->window, 2);
  return display->window->operation.interactable;
}
static void record_focus (MetaWindow *window, guint32 timestamp, guint code) {
  record (window, code);
  window->observed.timestamp = timestamp;
  window->observed.startup_at_focus = startup (window).present;
}
static void meta_window_focus (MetaWindow *window, guint32 timestamp) {
  record_focus (window, timestamp, 3);
}
static void meta_display_queue_focus (MetaDisplay *display, MetaWindow *window) {
  g_assert (display->window == window);
  record_focus (window, 0, 4);
}
"#;

const DRIVER: &str = r#"
void run_first_show_fixture (gboolean original, gboolean mapped, const Operation *operations,
                             guint len, Observation *observations) {
  MetaWindow window = { .original = original };
  MetaDisplay display = { .window = &window };
  window.display = &display;
  window.complete = original ? reference_complete : window_complete_first_show;
  window.showing_for_first_time = !mapped;
  gr8_window_first_show_init (&window.priv.first_show);
  gr8_window_first_show_prepare (&window.priv.first_show, mapped);
  for (guint i = 0; i < len; i++) {
    window.operation = operations[i];
    window.observed = (Observation) { 0 };
    if (window.operation.change_startup == 1) {
      if (original) {
        window.initial_timestamp = window.operation.startup;
        window.initial_timestamp_set = TRUE;
      } else {
        gr8_window_first_show_set_startup (&window.priv.first_show, window.operation.startup);
      }
    } else if (window.operation.change_startup == -1) {
      if (original)
        reference_clear (&window);
      else
        gr8_window_first_show_clear_startup (&window.priv.first_show);
    }
    window.complete (&window, window.operation.request_focus);
    if (original)
      reference_clear (&window);
    else
      gr8_window_first_show_clear_startup (&window.priv.first_show);
    record (&window, 5);
    MetaWindowStartupTime current = startup (&window);
    window.observed.startup_at_shown = current.present;
    window.observed.last_startup = current.value;
    observations[i] = window.observed;
  }
}
"#;
