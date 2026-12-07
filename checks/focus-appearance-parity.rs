//! Compares attached-window focus appearance traversal against pinned Mutter.

use std::ffi::{CStr, CString, c_int, c_uint, c_void};
use std::fs;
use std::path::Path;
use std::process::Command;

const REFERENCE: &str = "9134e3a5869ce232bf95b77519005865747ba603";
const START: &str = "static void\nmeta_window_propagate_focus_appearance";
const END: &str = "\nvoid\nmeta_window_set_focused_internal";

type Probe = unsafe extern "C" fn(c_uint) -> c_uint;

// SAFETY: Linux loader ABI. Probe functions are used only while loaded.
#[link(name = "dl")]
unsafe extern "C" {
    fn dlopen(name: *const std::ffi::c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const std::ffi::c_char) -> *mut c_void;
    fn dlerror() -> *const std::ffi::c_char;
    fn dlclose(handle: *mut c_void) -> c_int;
}

fn write_adapter(path: &Path, source: &str, name: &str) {
    let (_, functions) = source.split_once(START).expect("appearance function");
    let (function, _) = functions.split_once(END).expect("appearance function end");
    fs::write(
        path,
        format!("#define run_probe {name}_probe\n{HEADER}{START}{function}{BODY}"),
    )
    .expect("write fixture in ignored build directory");
}

fn main() {
    let directory = Path::new("build/focus-appearance-parity");
    fs::create_dir_all(directory).expect("prepare ignored build directory");
    let original = Command::new("git")
        .args(["show", &format!("{REFERENCE}:src/core/window.c")])
        .output()
        .expect("read pinned source");
    assert!(original.status.success());
    write_adapter(
        &directory.join("original.c"),
        &String::from_utf8(original.stdout).expect("source is UTF-8"),
        "original",
    );
    write_adapter(
        &directory.join("fork.c"),
        &fs::read_to_string("mutter/src/core/window.c").expect("read GR8 source"),
        "fork",
    );
    let flags = Command::new("pkg-config")
        .args(["--cflags", "--libs", "gobject-2.0"])
        .output()
        .expect("locate GLib");
    assert!(flags.status.success());
    let flags = std::str::from_utf8(&flags.stdout).expect("GLib flags are UTF-8");
    let library = directory.join("fixture.so");
    let compiler = std::env::var_os("CC").unwrap_or_else(|| "cc".into());
    assert!(
        Command::new(compiler)
            .args(["-std=c17", "-O2", "-shared", "-fPIC", "-Wl,-z,defs"])
            .arg(directory.join("original.c"))
            .arg(directory.join("fork.c"))
            .args(flags.split_whitespace())
            .arg("-o")
            .arg(&library)
            .status()
            .expect("compile focus appearance adapters")
            .success()
    );
    let library =
        CString::new(library.as_os_str().as_encoded_bytes()).expect("shared library path");
    // SAFETY: The library path is a NUL-terminated string.
    let handle = unsafe { dlopen(library.as_ptr(), 2) };
    if handle.is_null() {
        // SAFETY: Failed dlopen leaves a diagnostic valid until the next call.
        panic!("open probe: {:?}", unsafe { CStr::from_ptr(dlerror()) });
    }
    let load = |name: &CStr| {
        // SAFETY: The live handle contains the named probe with the Probe ABI.
        let symbol = unsafe { dlsym(handle, name.as_ptr()) };
        assert!(!symbol.is_null(), "missing probe {name:?}");
        // SAFETY: This symbol is the matching C function.
        unsafe { std::mem::transmute::<*mut c_void, Probe>(symbol) }
    };
    let original = load(c"original_probe");
    let fork = load(c"fork_probe");
    for (mode, expected_original, expected_fork) in [
        (0, 3, 3), // Normal focus reaches both ancestors.
        (1, 2, 0), // A nested focus supersedes the first one.
        (2, 3, 1), // The child is detached inside the parent notification.
        (3, 3, 1), // The parent starts unmanaging in the notification.
        (4, 5, 1), // The parent switches to a different transient ancestor.
        (5, 0, 0), // Normal blur clears both ancestors.
    ] {
        // SAFETY: The handle remains live and the case number is valid.
        assert_eq!(unsafe { original(mode) }, expected_original, "case {mode}");
        // SAFETY: The handle remains live and the case number is valid.
        assert_eq!(unsafe { fork(mode) }, expected_fork, "case {mode}");
    }
    // SAFETY: No probe calls follow closing this live handle.
    assert_eq!(unsafe { dlclose(handle) }, 0);
    println!("Attached-focus appearance: 2 matching traces and 4 expected stale writes prevented");
}

const HEADER: &str = r#"
#include <glib-object.h>

typedef struct _MetaWindow MetaWindow;
typedef struct {
  MetaWindow *focus_window;
  guint64 generation;
  int closing;
} MetaDisplay;
struct _MetaWindow {
  MetaDisplay *display;
  MetaWindow *transient_for, *attached_focus_window;
  gboolean has_focus, unmanaging;
};

static void discard_ref (void *object) {}
G_DEFINE_AUTOPTR_CLEANUP_FUNC (MetaWindow, discard_ref)
static void discard_gobject_ref (GObject **object) { *object = NULL; }
#undef G_OBJECT
#define G_OBJECT(object) ((GObject *) (object))
#define glib_autoptr_cleanup_GObject discard_gobject_ref
#undef g_set_object
#define g_set_object(dest, src) (*(dest) = (src))
#undef g_object_ref
#define g_object_ref(object) (object)

static MetaDisplay display;
static MetaWindow child, parent, ancestor, replacement, other;
static guint mode;

static MetaWindow *meta_window_get_transient_for (MetaWindow *window) {
  return window->transient_for;
}
static guint64 meta_display_get_focus_operation (MetaDisplay *display) {
  return display->generation;
}
static inline MetaWindow *meta_display_get_focus_window (MetaDisplay *display) {
  return display->focus_window;
}
static gboolean should_propagate_focus_appearance (MetaWindow *window) { return TRUE; }
static void meta_window_update_appears_focused (MetaWindow *window) {
  if (window != &parent)
    return;
  switch (mode) {
  case 1:
    display.focus_window = &other;
    display.generation++;
    parent.attached_focus_window = &other;
    break;
  case 2:
    child.transient_for = NULL;
    break;
  case 3:
    parent.unmanaging = TRUE;
    break;
  case 4:
    parent.transient_for = &replacement;
    break;
  }
}
"#;

const BODY: &str = r#"
guint run_probe (guint scenario)
{
  mode = scenario;
  display = (MetaDisplay) { .focus_window = &child };
  child = (MetaWindow) { .display = &display, .transient_for = &parent };
  parent = (MetaWindow) { .display = &display, .transient_for = &ancestor };
  ancestor = (MetaWindow) { .display = &display };
  replacement = (MetaWindow) { .display = &display };
  if (mode == 5) {
    parent.attached_focus_window = &child;
    ancestor.attached_focus_window = &child;
  }

  meta_window_propagate_focus_appearance (&child, mode != 5);

  return (parent.attached_focus_window == &child) |
         ((ancestor.attached_focus_window == &child) << 1) |
         ((replacement.attached_focus_window == &child) << 2);
}
"#;
