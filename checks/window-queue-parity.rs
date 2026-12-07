// SPDX-License-Identifier: GPL-2.0-or-later

//! Compare window scheduling decisions with the pinned Mutter entry points.

use std::ffi::{CStr, CString, c_char, c_int, c_uint, c_void};
use std::fs;
use std::path::Path;
use std::process::Command;

const REFERENCE: &str = "9134e3a5869ce232bf95b77519005865747ba603:src/core/window.c";
const STEPS: usize = 32;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
struct Observation {
    show: c_uint,
    resize: c_uint,
    trace: c_uint,
    rejected: c_uint,
}

// SAFETY: Linux dynamic loader functions.
unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlclose(handle: *mut c_void) -> c_int;
}

fn wrappers(source: &str, prefix: &str) -> String {
    let names = [
        "meta_window_clear_queued",
        "meta_window_unqueue",
        "meta_window_flush_calc_showing",
        "meta_window_queue",
    ];
    let mut output = String::new();
    for name in names {
        let header = format!("\n{name} (");
        let function = source.find(&header).expect("find pinned wrapper");
        let start = source[..function].rfind('\n').expect("find declaration") + 1;
        let end = function + source[function..].find("\n}\n").expect("find wrapper end") + 3;
        output.push_str(&source[start..end]);
    }
    for name in names {
        output = output.replace(name, &format!("{prefix}_{name}"));
    }
    output
}

fn compare_library() -> CString {
    let output = Command::new("git")
        .args(["show", REFERENCE])
        .output()
        .expect("read pinned source");
    assert!(output.status.success());
    let original = String::from_utf8(output.stdout).expect("reference source UTF-8");
    let port = fs::read_to_string("mutter/src/core/window.c").expect("read Rust-backed wrappers");
    let directory = Path::new("build/window-queue-parity");
    fs::create_dir_all(directory).expect("create fixture directory");
    let fixture = directory.join("fixture.c");
    let library = directory.join("fixture.so");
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
            .arg(&library)
            .status()
            .expect("compile window queue fixture")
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
    type Probe = unsafe extern "C" fn(c_int, *const u8, c_uint, *mut Observation);
    // SAFETY: The fixture implements the exact Probe signature.
    let probe = unsafe { std::mem::transmute::<*mut c_void, Probe>(load(c"run_queue_fixture")) };
    let run = |original, operations: &[u8; STEPS]| {
        let mut output = [Observation::default(); STEPS];
        // SAFETY: Both slices are live and contain STEPS elements.
        unsafe {
            probe(
                original,
                operations.as_ptr(),
                STEPS as c_uint,
                output.as_mut_ptr(),
            )
        };
        output
    };

    let mut random = 0xfe3a_138a_1421_47b5u64;
    const CASES: usize = 2048;
    for sequence in 0..CASES {
        let mut operations = std::array::from_fn(|_| {
            random ^= random << 13;
            random ^= random >> 7;
            random ^= random << 17;
            (random % 10) as u8
        });
        operations[..12].copy_from_slice(&[4, 8, 7, 9, 0, 2, 4, 6, 1, 5, 0, 3]);
        let reference = run(1, &operations);
        assert_eq!(reference[0].trace, 0);
        assert_eq!(reference[1].rejected, 1);
        assert_eq!(reference[2].trace, 0);
        assert_eq!(reference[3].trace, 3);
        assert_eq!(reference[4].trace, 0);
        assert_eq!(reference[5].trace, 0);
        assert_eq!(reference[6].trace, 0x59);
        assert_eq!(reference[6].resize, 1);
        assert_eq!(reference[7].resize, 0);
        assert_eq!(reference[8].resize, 1);
        assert_eq!(reference[9].resize, 0);
        assert_eq!(reference[11].show, 0);
        assert_eq!(run(0, &operations), reference, "queue sequence {sequence}");
    }

    let mut successor = [5; STEPS];
    successor[..3].copy_from_slice(&[0, 10, 0]);
    let reference = run(1, &successor);
    let port = run(0, &successor);
    assert_eq!(reference[..2], port[..2]);
    assert_eq!(reference[2].show, 2);
    assert_eq!(port[2].show, 1);
    assert_eq!(port[2].trace, 0);

    // SAFETY: No fixture functions will be called after this point.
    assert_eq!(unsafe { dlclose(library) }, 0);
    println!("{CASES} sequences of {STEPS} window queue decisions matched Mutter 51.1");
    println!("An enqueue from the visibility notification remained coalesced");
}

const HEADER: &str = r#"
#include <glib.h>
typedef struct { guint storage; } Gr8WindowQueue;
typedef enum {
  META_QUEUE_CALC_SHOWING = 1,
  META_QUEUE_MOVE_RESIZE = 2,
  BOTH = META_QUEUE_CALC_SHOWING | META_QUEUE_MOVE_RESIZE,
} MetaQueueType;
typedef struct { MetaQueueType queued_types; Gr8WindowQueue queue; } MetaWindowPrivate;
typedef struct { guint show, resize; } MetaDisplay;
typedef struct _MetaWindow MetaWindow;
typedef void (*Action) (MetaWindow *);
typedef void (*Queue) (MetaWindow *, MetaQueueType);
typedef void (*Effect) (MetaDisplay *, MetaWindow *, MetaQueueType);
struct _MetaWindow {
  MetaWindowPrivate priv;
  MetaDisplay *display;
  gboolean override_redirect, unmanaging, successor, repeat_enqueue;
  guint trace, rejected;
  Action complete;
  Queue enqueue;
};
typedef struct { guint show, resize, trace, rejected; } Observation;

void gr8_window_queue_init (Gr8WindowQueue *);
void gr8_window_queue_enqueue (const Gr8WindowQueue *, MetaDisplay *, MetaWindow *, MetaQueueType, Effect);
void gr8_window_queue_remove (const Gr8WindowQueue *, MetaDisplay *, MetaWindow *, MetaQueueType, Effect);
void gr8_window_queue_flush_showing (const Gr8WindowQueue *, MetaDisplay *, MetaWindow *, Effect);
void gr8_window_queue_complete_showing (const Gr8WindowQueue *);

static MetaWindowPrivate *meta_window_get_instance_private (MetaWindow *window) {
  return &window->priv;
}

static void meta_display_queue_window (MetaDisplay *display, MetaWindow *window, MetaQueueType types) {
  window->trace = (window->trace << 4) + types;
  display->show += (types & META_QUEUE_CALC_SHOWING) != 0;
  display->resize += (types & META_QUEUE_MOVE_RESIZE) != 0;
  if (window->repeat_enqueue) {
    window->repeat_enqueue = FALSE;
    window->enqueue (window, types);
  }
}

static void meta_display_unqueue_window (MetaDisplay *display, MetaWindow *window, MetaQueueType types) {
  window->trace = (window->trace << 4) + 4 + types;
  display->show -= display->show != 0 && (types & META_QUEUE_CALC_SHOWING) != 0;
  display->resize -= display->resize != 0 && (types & META_QUEUE_MOVE_RESIZE) != 0;
}

static void meta_display_flush_queued_window (MetaDisplay *display, MetaWindow *window, MetaQueueType types) {
  g_assert (types == META_QUEUE_CALC_SHOWING);
  meta_display_unqueue_window (display, window, types);
  window->trace = (window->trace << 4) + 8 + types;
  /* The display completes the batch before emitting window-visibility-updated. */
  window->complete (window);
  if (window->successor) {
    window->successor = FALSE;
    window->enqueue (window, META_QUEUE_CALC_SHOWING);
  }
}

#undef g_return_if_fail
#define g_return_if_fail(condition) G_STMT_START { if (!(condition)) { window->rejected++; return; } } G_STMT_END
"#;

const DRIVER: &str = r#"
void run_queue_fixture (gboolean original, const guint8 *operations, guint len,
                        Observation *observations) {
  MetaDisplay display = { 0 };
  MetaWindow window = { .display = &display };
  window.complete = original ? reference_meta_window_clear_queued : port_meta_window_clear_queued;
  window.enqueue = original ? reference_meta_window_queue : port_meta_window_queue;
  Queue unqueue = original ? reference_meta_window_unqueue : port_meta_window_unqueue;
  Action flush = original ? reference_meta_window_flush_calc_showing : port_meta_window_flush_calc_showing;
  if (!original)
    gr8_window_queue_init (&window.priv.queue);
  for (guint i = 0; i < len; i++) {
    window.trace = 0;
    window.rejected = 0;
    switch (operations[i]) {
      case 0: window.enqueue (&window, META_QUEUE_CALC_SHOWING); break;
      case 1: window.enqueue (&window, META_QUEUE_MOVE_RESIZE); break;
      case 2: window.enqueue (&window, BOTH); break;
      case 3: display.show = 0; window.complete (&window); break;
      case 4: flush (&window); break;
      case 5: unqueue (&window, BOTH); break;
      case 6: display.resize = 0; unqueue (&window, META_QUEUE_MOVE_RESIZE); break;
      case 7:
        window.unmanaging = TRUE;
        window.enqueue (&window, BOTH);
        window.unmanaging = FALSE;
        break;
      case 8:
        window.override_redirect = TRUE;
        window.enqueue (&window, BOTH);
        window.override_redirect = FALSE;
        break;
      case 9:
        window.repeat_enqueue = TRUE;
        window.enqueue (&window, BOTH);
        window.repeat_enqueue = FALSE;
        break;
      case 10:
        window.successor = TRUE;
        flush (&window);
        window.successor = FALSE;
        break;
      default: g_assert_not_reached ();
    }
    observations[i] = (Observation) { display.show, display.resize, window.trace, window.rejected };
  }
}
"#;
