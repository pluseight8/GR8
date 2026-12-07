// SPDX-License-Identifier: GPL-2.0-or-later

//! Compare the archived X11 frame and event branches with the Rust owner.

use std::ffi::{CString, c_char, c_int, c_uint, c_void};
use std::fs;
use std::path::Path;
use std::process::Command;

const PIN: &str = "9134e3a5869ce232bf95b77519005865747ba603";
const CASES: usize = 512;
const STEPS: usize = 32;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
struct Operation {
    kind: c_uint,
    flags: c_uint,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Observation {
    length: c_uint,
    effects: [c_uint; 8],
    pending: [c_int; 2],
    has_frame: c_int,
    mapped: c_int,
    withdrawn: c_int,
    restore_on_map: c_int,
}

// SAFETY: Linux dynamic loader signatures.
unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlclose(handle: *mut c_void) -> c_int;
}

fn source(original: bool, file: &str) -> String {
    if original {
        let output = Command::new("git")
            .args(["show", &format!("{PIN}:{file}")])
            .output()
            .expect("read pin");
        assert!(output.status.success());
        String::from_utf8(output.stdout).expect("UTF-8 source")
    } else {
        fs::read_to_string(Path::new("mutter").join(file)).expect("read GR8 source")
    }
}

fn tail<'a>(source: &'a str, start: &str) -> &'a str {
    &source[source.find(start).expect("find native source marker")..]
}

fn section<'a>(source: &'a str, start: &str, end: &str) -> &'a str {
    let tail = tail(source, start);
    &tail[..tail.find(end).expect("find native source end")]
}

fn variant(original: bool, name: &str) -> String {
    let events = source(original, "src/x11/events.c");
    let events = tail(&events, "\nhandle_other_xevent (");
    let unmap_and_map = section(events, "    case UnmapNotify:", "    case MapRequest:");
    let reparent = section(
        events,
        "    case ReparentNotify:",
        "    case ConfigureNotify:",
    );
    let frame = source(original, "src/x11/meta-x11-frame.c");
    let attach = section(
        tail(&frame, "\nmeta_window_x11_set_frame_xwindow ("),
        "  if (window->mapped)",
        "  meta_window_reload_property_from_xwindow",
    );
    let detach = tail(&frame, "\nmeta_window_destroy_frame (");
    let detach_unmap = section(
        detach,
        "  if (window->mapped)",
        "  if (!x11_display->closing)",
    );
    let detach_reparent = tail(detach, "    XReparentWindow");
    let detach_reparent = tail(detach_reparent, "child_x, child_y);\n");
    let detach_reparent = &detach_reparent["child_x, child_y);\n".len()..];
    let detach_reparent = &detach_reparent[..detach_reparent.find("    }").unwrap()];
    let detach_focus = section(
        detach,
        "  if (meta_window_has_focus (window))",
        "  meta_x11_display_unregister_x_window",
    );
    let x11 = source(original, "src/x11/window-x11.c");
    let mapped_changed = section(&x11, "static void\non_mapped_changed (", "\n\nstatic ")
        .replace("on_mapped_changed", &format!("{name}_mapped_changed"));
    let common = source(original, "src/core/window.c");
    let clear_focus = section(
        tail(&common, "\nmeta_window_type_changed ("),
        "      guint32 timestamp = meta_display_get_current_time_roundtrip (window->display);",
        "      meta_workspace_focus_default_window",
    );
    format!(
        "{mapped_changed}\n\n
        static gboolean {name}_event (MetaWindow *window, XEvent *event, gboolean frame_was_receiver) {{
          MetaDisplay *display = window->display;
          MetaX11Display *x11_display = display->x11_display;
          switch (event->type) {{
            {unmap_and_map}{reparent}
            default: g_assert_not_reached ();
          }}
          return window != NULL;
        }}
        static void {name}_attach (MetaWindow *window) {{
          MetaWindow *priv = window;
          gpointer frame = GINT_TO_POINTER (1);
          {attach}
        }}
        static void {name}_detach (MetaWindow *window) {{
          MetaX11Display *x11_display = window->display->x11_display;
          window->frame = NULL;
          {detach_unmap}
          if (!x11_display->closing) {{
            record (FRAME_REQUEST);
            {detach_reparent}
          }}
          {detach_focus}
        }}
        static void {name}_clear_focus (MetaWindow *window) {{
          {clear_focus}
          (void) timestamp;
        }}\n"
    )
}

fn prepare() -> CString {
    let directory = Path::new("build/window-frame-transitions-parity");
    fs::create_dir_all(directory).expect("prepare discarded fixture directory");
    let fixture = directory.join("fixture.c");
    let library = directory.join("fixture.so");
    fs::write(
        &fixture,
        format!(
            "{HEADER}{}{}{DRIVER}",
            variant(true, "reference"),
            variant(false, "port")
        ),
    )
    .expect("write source-backed fixture");
    let flags = Command::new("pkg-config")
        .args(["--cflags", "--libs", "gobject-2.0"])
        .output()
        .expect("find GLib flags");
    assert!(flags.status.success());
    let flags = String::from_utf8(flags.stdout).expect("UTF-8 build flags");
    let object = std::env::var_os("GR8_PLACEMENT_OBJECT")
        .unwrap_or_else(|| "build/mutter/src/gr8-placement.o".into());
    let compiler = std::env::var_os("CC").unwrap_or_else(|| "cc".into());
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
            .args(["-lm", "-o"])
            .arg(&library)
            .status()
            .expect("compile source comparison")
            .success()
    );
    CString::new(library.as_os_str().as_encoded_bytes()).expect("binary path")
}

fn main() {
    let library = prepare();
    // SAFETY: The fixture path has a terminating NUL.
    let handle = unsafe { dlopen(library.as_ptr(), 2) };
    assert!(!handle.is_null());
    // SAFETY: The opened fixture contains this exact entry point.
    let address = unsafe { dlsym(handle, c"run_frame_fixture".as_ptr()) };
    assert!(!address.is_null());
    type Run = unsafe extern "C" fn(c_int, *const Operation, c_uint, *mut Observation);
    // SAFETY: The symbol has the signature exported by DRIVER.
    let run = unsafe { std::mem::transmute::<*mut c_void, Run>(address) };
    let mut random = 0xc063_7f1a_b583_fb12_u64;
    let mut next = |limit: c_uint| {
        random ^= random << 13;
        random ^= random >> 7;
        random ^= random << 17;
        (random % u64::from(limit)) as c_uint
    };
    for _ in 0..CASES {
        let operations: [Operation; STEPS] = std::array::from_fn(|_| Operation {
            kind: next(8),
            flags: next(32),
        });
        let mut original = [Observation::default(); STEPS];
        let mut port = [Observation::default(); STEPS];
        // SAFETY: Each run reads and writes fully initialized slices of length STEPS.
        unsafe {
            run(
                1,
                operations.as_ptr(),
                STEPS as c_uint,
                original.as_mut_ptr(),
            );
            run(0, operations.as_ptr(), STEPS as c_uint, port.as_mut_ptr());
        }
        for (index, (original, port)) in original.iter().zip(&port).enumerate() {
            assert_eq!(original, port, "step {index}: {operations:?}");
        }
    }
    println!(
        "{CASES} sequences of {STEPS} X11 frame and notification operations matched Mutter 51.1"
    );
    // SAFETY: No fixture functions remain in use.
    assert_eq!(unsafe { dlclose(handle) }, 0);
}

const HEADER: &str = r#"
#include <glib.h>
#include <stdarg.h>
typedef struct { guint kind, flags; } Operation;
typedef struct {
  guint length, effects[8];
  int pending[2];
  gboolean has_frame, mapped, withdrawn, restore_on_map;
} Observation;
typedef struct { guint storage[3]; } FrameTransitions;
void gr8_window_frame_transitions_init (FrameTransitions *);
int gr8_window_frame_transition (const FrameTransitions *, guint);
typedef struct { gboolean closing; int xdisplay, xroot; } MetaX11Display;
typedef struct { MetaX11Display *x11_display; gpointer stack_tracker; } MetaDisplay;
typedef struct {
  MetaDisplay *display;
  gboolean mapped, withdrawn, restore_focus_on_map, focused;
  int unmaps_pending, reparents_pending;
  gpointer frame;
  const char *desc;
  FrameTransitions transitions;
} MetaWindow;
enum {
  META_WINDOW_FRAME_EXPECT_UNMAP, META_WINDOW_FRAME_REQUEST_REPARENT,
  META_WINDOW_FRAME_REMEMBER_FOCUS, META_WINDOW_FRAME_CLEAR_FOCUS,
  META_WINDOW_FRAME_UNMAP_NOTIFY, META_WINDOW_FRAME_REPARENT_NOTIFY,
  META_WINDOW_FRAME_MAP_NOTIFY, META_WINDOW_FRAME_UNMAP_PENDING,
  META_WINDOW_FRAME_REPARENT_PENDING,
};
enum {
  UnmapNotify = 4, ReparentNotify, MapNotify,
  META_DEBUG_WINDOW_STATE, META_COMP_EFFECT_CREATE, META_QUEUE_MOVE_RESIZE,
};
enum { TIMESTAMP = 1, WITHDRAW, QUEUE_GEOMETRY, STACK_REPARENT, FOCUS,
       NATIVE_MAP, NATIVE_UNMAP, FRAME_REQUEST, REMAINING_UNMAPS = 100 };
typedef struct { int type; struct { int event, window; } xmap, xreparent; } XEvent;
static Observation *trace;
static gboolean original;
static void record (guint effect) {
  g_assert (trace->length < G_N_ELEMENTS (trace->effects));
  trace->effects[trace->length++] = effect;
}
static int meta_window_frame_transition (MetaWindow *window, guint action) {
  return gr8_window_frame_transition (&window->transitions, action);
}
static guint32 meta_display_get_current_time_roundtrip (MetaDisplay *display) {
  g_assert_nonnull (display);
  record (TIMESTAMP);
  return 7;
}
static void meta_topic (int topic, const char *format, ...) {
  g_assert_cmpint (topic, ==, META_DEBUG_WINDOW_STATE);
  if (g_str_has_prefix (format, "Received pending unmap")) {
    va_list args;
    va_start (args, format);
    record (REMAINING_UNMAPS + va_arg (args, int));
    va_end (args);
  }
}
static gboolean meta_window_has_focus (MetaWindow *window) { return window->focused; }
static void meta_window_unmanage (MetaWindow *window, guint32 timestamp) {
  g_assert_true (window->withdrawn);
  g_assert_cmpuint (timestamp, ==, 7);
  record (WITHDRAW);
}
static void meta_window_focus (MetaWindow *window, guint32 timestamp) {
  g_assert_cmpuint (timestamp, ==, 7);
  record (FOCUS);
  if (original) window->restore_focus_on_map = FALSE;
  else meta_window_frame_transition (window, META_WINDOW_FRAME_CLEAR_FOCUS);
}
static void meta_window_queue (MetaWindow *window, int kind) {
  g_assert_nonnull (window);
  g_assert_cmpint (kind, ==, META_QUEUE_MOVE_RESIZE);
  record (QUEUE_GEOMETRY);
}
static void meta_stack_tracker_reparent_event (gpointer tracker, gpointer event) {
  g_assert_nonnull (tracker);
  g_assert_nonnull (event);
  record (STACK_REPARENT);
}
static MetaWindow *meta_window_x11_new (MetaDisplay *display, int window, gboolean mapped, int effect) {
  (void) display; (void) window; (void) mapped; (void) effect;
  return NULL;
}
static void meta_window_x11_configure (MetaWindow *window) { (void) window; }
static int meta_window_x11_get_xwindow (MetaWindow *window) { return window != NULL; }
static void XMapWindow (int display, int window) { (void) display; (void) window; record (NATIVE_MAP); }
static void XUnmapWindow (int display, int window) { (void) display; (void) window; record (NATIVE_UNMAP); }
static void mtk_x11_error_trap_push (int display) { (void) display; }
static void mtk_x11_error_trap_pop (int display) { (void) display; }
"#;

const DRIVER: &str = r#"
void run_frame_fixture (gboolean pin, const Operation *operations, guint len, Observation *out) {
  MetaX11Display x11 = { .xroot = 1 };
  MetaDisplay display = { .x11_display = &x11, .stack_tracker = &x11 };
  MetaWindow window = { .display = &display, .desc = "fixture window" };
  gr8_window_frame_transitions_init (&window.transitions);
  original = pin;
  for (guint i = 0; i < len; i++) {
    Operation op = operations[i];
    trace = &out[i];
    *trace = (Observation) { 0 };
    window.focused = (op.flags & 1) != 0;
    x11.closing = (op.flags & 2) != 0;
    if (op.kind == 0) {
      window.mapped = (op.flags & 4) != 0;
      if (pin) reference_attach (&window); else port_attach (&window);
    } else if (op.kind == 1) {
      window.mapped = (op.flags & 4) != 0;
      if (pin) reference_detach (&window); else port_detach (&window);
    } else if (op.kind == 2) {
      window.mapped = (op.flags & 4) != 0;
      if (pin) reference_mapped_changed (&window); else port_mapped_changed (&window);
    } else if (op.kind == 3) {
      if (pin) reference_clear_focus (&window); else port_clear_focus (&window);
    } else if (op.kind == 4) {
      window.withdrawn = FALSE;
    } else {
      XEvent event = { .type = op.kind - 1, .xreparent.event = (op.flags & 8) != 0 };
      gboolean frame = (op.flags & 16) != 0;
      if (pin) reference_event (&window, &event, frame); else port_event (&window, &event, frame);
    }
    trace->pending[0] = pin ? window.unmaps_pending != 0
                            : meta_window_frame_transition (&window, META_WINDOW_FRAME_UNMAP_PENDING);
    trace->pending[1] = pin ? window.reparents_pending != 0
                            : meta_window_frame_transition (&window, META_WINDOW_FRAME_REPARENT_PENDING);
    trace->restore_on_map = pin ? (window.restore_focus_on_map && window.reparents_pending == 0)
                               : meta_window_frame_transition (&window, META_WINDOW_FRAME_MAP_NOTIFY);
    trace->has_frame = window.frame != NULL;
    trace->mapped = window.mapped;
    trace->withdrawn = window.withdrawn;
  }
}
"#;
