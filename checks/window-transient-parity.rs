// SPDX-License-Identifier: GPL-2.0-or-later

//! Compare the archived transient setter and unmanage retirement order.

use std::ffi::{CStr, CString, c_char, c_int, c_uint, c_void};
use std::fs;
use std::path::Path;
use std::process::Command;

const PIN: &str = "9134e3a5869ce232bf95b77519005865747ba603:src/core/window.c";
const WINDOWS: usize = 6;
const STEPS: usize = 24;
const CASES: usize = 512;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
struct Operation {
    child: c_uint,
    parent: c_uint,
    flags: c_uint,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Trace {
    length: c_uint,
    events: [[c_uint; 4]; 8],
    parents: [c_uint; WINDOWS],
    children: [[c_uint; WINDOWS]; WINDOWS],
}

// SAFETY: Linux dynamic loader signatures.
unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlclose(handle: *mut c_void) -> c_int;
}

fn block<'a>(source: &'a str, name: &str) -> &'a str {
    let tail = &source[source.find(name).expect("source contains function")..];
    &tail[..tail.find("\n}\n").expect("find end of function") + 3]
}

fn retirement<'a>(source: &'a str, end: &str) -> &'a str {
    let start = "  g_signal_emit (window, window_signals[UNMANAGED], 0);";
    let tail = &source[source.find(start).expect("find UNMANAGED emission")..];
    &tail[..tail.find(end).expect("find end of UNMANAGED retirement")]
}

fn prepare() -> CString {
    let reference = Command::new("git")
        .args(["show", PIN])
        .output()
        .expect("read pin");
    assert!(reference.status.success());
    let reference = String::from_utf8(reference.stdout).expect("reference source");
    let port = fs::read_to_string("mutter/src/core/window.c").expect("GR8 source");
    let directory = Path::new("build/window-transient-parity");
    fs::create_dir_all(directory).expect("prepare discarded fixture directory");
    let fixture = directory.join("fixture.c");
    let library = directory.join("fixture.so");
    let mut source = String::from(HEADER);
    for (name, variant) in [("reference", reference.as_str()), ("port", port.as_str())] {
        for signature in if name == "reference" {
            [
                "static void\nmeta_window_add_transient_child (",
                "static void\nmeta_window_remove_transient_child (",
            ]
        } else {
            [
                "static const Gr8WindowTransient *\nget_window_transient_state (",
                "static void\nwindow_replace_transient_parent (",
            ]
        } {
            source.push_str(block(variant, signature));
        }
        for (signature, replace) in [
            (
                "GPtrArray *\nmeta_window_get_transient_children (",
                "meta_window_get_transient_children",
            ),
            (
                "MetaWindow *\nmeta_window_get_transient_for (",
                "meta_window_get_transient_for",
            ),
            (
                "static gboolean\ncheck_transient_for_loop (",
                "check_transient_for_loop",
            ),
            (
                "void\nmeta_window_set_transient_for (",
                "meta_window_set_transient_for",
            ),
        ] {
            let mut function =
                block(variant, signature).replace(replace, &format!("{name}_{replace}"));
            if replace == "meta_window_set_transient_for" {
                function = function
                    .replace(
                        "check_transient_for_loop",
                        &format!("{name}_check_transient_for_loop"),
                    )
                    .replace(
                        "meta_window_get_transient_for",
                        &format!("{name}_meta_window_get_transient_for"),
                    );
            }
            source.push_str(&function);
        }
        let retirement_end = if name == "reference" {
            "\n  g_object_unref (window);"
        } else {
            "\n      break;\n\n    case GR8_UNMANAGE_RELEASE:"
        };
        source.push_str(&format!(
            "static void {name}_retire (MetaWindow *window) {{\n{}\n}}\n",
            retirement(variant, retirement_end)
        ));
    }
    source.push_str(DRIVER);
    fs::write(&fixture, source).expect("write fixture");
    let flags = Command::new("pkg-config")
        .args(["--cflags", "--libs", "gobject-2.0"])
        .output()
        .expect("find GLib");
    assert!(flags.status.success());
    let flags = String::from_utf8(flags.stdout).expect("GLib flags");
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
    let find = |name: &CStr| {
        // SAFETY: The handle is live and name has a terminating NUL.
        let address = unsafe { dlsym(handle, name.as_ptr()) };
        assert!(!address.is_null());
        address
    };
    type Run = unsafe extern "C" fn(c_int, *const Operation, c_uint, *mut Trace);
    type Release = unsafe extern "C" fn(c_int, c_int, *mut Trace);
    type Rewire = unsafe extern "C" fn(*mut Trace);
    // SAFETY: The symbols match the signatures exported by DRIVER.
    let (run, release, rewire) = unsafe {
        (
            std::mem::transmute::<*mut c_void, Run>(find(c"run_transients")),
            std::mem::transmute::<*mut c_void, Release>(find(c"release_parent")),
            std::mem::transmute::<*mut c_void, Rewire>(find(c"rewire_during_set")),
        )
    };
    let mut random = 0x7efe_a2ae_f8d0_8611_u64;
    let mut next = |limit: c_uint| {
        random ^= random << 13;
        random ^= random >> 7;
        random ^= random << 17;
        (random % u64::from(limit)) as c_uint
    };
    for _ in 0..CASES {
        let operations: [Operation; STEPS] = std::array::from_fn(|_| Operation {
            child: next(WINDOWS as c_uint),
            parent: next(WINDOWS as c_uint + 1),
            flags: next(64),
        });
        let mut original = [Trace::default(); STEPS];
        let mut port = [Trace::default(); STEPS];
        // SAFETY: Both runs read a full operation list and write full traces.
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
    println!("{CASES} sequences of {STEPS} transient transitions matched Mutter 51.1");

    let mut original = Trace::default();
    let mut port = Trace::default();
    let mut nested = Trace::default();
    // SAFETY: Each release test writes a live Trace for its nested observations.
    unsafe {
        release(1, 0, &mut original);
        release(0, 0, &mut port);
        release(0, 1, &mut nested);
    }
    assert_eq!(original.events[1], [8, 1, 3, 0]);
    assert_eq!(port.events[1], [8, 1, 3, 1]);
    assert_eq!(port.parents[0], 3);
    assert_eq!(nested.parents[0], 4);
    assert_eq!(nested.children[2], [0; WINDOWS]);
    assert_eq!(nested.children[3], [1, 0, 0, 0, 0, 0]);
    assert!(
        nested.events[..nested.length as usize]
            .iter()
            .all(|event| event[0] != 10),
        "the retired sticky parent must not change the child's workspace scope"
    );
    println!("A finalizer observes both new links and may replace the parent synchronously");

    let mut rewired = Trace::default();
    // SAFETY: The fixture writes a single initialized Trace.
    unsafe { rewire(&mut rewired) };
    assert_eq!(rewired.parents, [0, 1, 0, 0, 0, 0]);
    assert_eq!(rewired.events[rewired.length as usize - 1], [2, 1, 0, 0]);
    println!("A backend callback cannot make the active parent change introduce a cycle");
    // SAFETY: No fixture functions remain in use.
    assert_eq!(unsafe { dlclose(handle) }, 0);
}

const HEADER: &str = r#"
#include <glib-object.h>
#define WINDOWS 6
typedef struct { guint child, parent, flags; } Operation;
typedef struct { guint length, events[8][4], parents[WINDOWS], children[WINDOWS][WINDOWS]; } Trace;
typedef struct { gpointer storage[2]; } Gr8WindowTransient;
typedef struct { Gr8WindowTransient transient; GPtrArray *transient_children; } MetaWindowPrivate;
typedef struct _MetaWindow MetaWindow;
typedef struct {
  GObjectClass parent;
  gboolean (*set_transient_for) (MetaWindow *, MetaWindow *);
} MetaWindowClass;
typedef struct { MetaWindow *window; gpointer stack; } MetaDisplay;
struct _MetaWindow {
  GObject parent;
  MetaWindowPrivate priv;
  MetaWindow *transient_for;
  MetaDisplay *display;
  const char *desc;
  gboolean override_redirect, constructing, appears_focused, attached, unmanaging, on_all_workspaces;
  guint id;
};
typedef const Gr8WindowTransient * (* Gr8GetTransient) (MetaWindow *);
void gr8_window_transient_init (Gr8WindowTransient *);
void gr8_window_transient_finalize (const Gr8WindowTransient *);
MetaWindow *gr8_window_transient_parent (const Gr8WindowTransient *);
GPtrArray *gr8_window_transient_children (const Gr8WindowTransient *);
gboolean gr8_window_transient_would_loop (MetaWindow *, MetaWindow *, Gr8GetTransient);
void gr8_window_transient_replace (const Gr8WindowTransient *, MetaWindow *, MetaWindow *, Gr8GetTransient);
G_DEFINE_TYPE (MetaWindow, meta_window, G_TYPE_OBJECT)
G_DEFINE_AUTOPTR_CLEANUP_FUNC (MetaWindow, g_object_unref)
#define META_WINDOW_GET_CLASS(w) ((MetaWindowClass *) G_OBJECT_GET_CLASS (w))
#define META_IS_WINDOW(w) (G_TYPE_CHECK_INSTANCE_TYPE (w, meta_window_get_type ()))
#define meta_window_get_instance_private(window) (&(window)->priv)
static MetaWindow *reference_meta_window_get_transient_for (MetaWindow *window);
static MetaWindow *port_meta_window_get_transient_for (MetaWindow *window);
static GPtrArray *reference_meta_window_get_transient_children (MetaWindow *window);
static GPtrArray *port_meta_window_get_transient_children (MetaWindow *window);
static Trace *trace;
static MetaWindow *target;
static MetaWindow *rewire;
static gboolean original, accept;
static void bind_parent (MetaWindow *window, MetaWindow *parent);
static MetaWindow *parent_of (MetaWindow *window) {
  return original ? reference_meta_window_get_transient_for (window) : port_meta_window_get_transient_for (window);
}
static GPtrArray *children_of (MetaWindow *window) {
  return original ? reference_meta_window_get_transient_children (window) : port_meta_window_get_transient_children (window);
}
static void record (guint event, MetaWindow *window) {
  if (!trace)
    return;
  MetaWindow *parent = parent_of (window);
  GPtrArray *children = parent ? children_of (parent) : NULL;
  guint index = trace->length++;
  g_assert (index < G_N_ELEMENTS (trace->events));
  trace->events[index][0] = event;
  trace->events[index][1] = window->id;
  trace->events[index][2] = parent ? parent->id : 0;
  trace->events[index][3] = children && g_ptr_array_find (children, window, NULL);
}
static void retire_fixture_window (GObject *object) {
  MetaWindow *window = (MetaWindow *) object;
  g_assert (!window->transient_for);
  g_clear_pointer (&window->priv.transient_children, g_ptr_array_unref);
  gr8_window_transient_finalize (&window->priv.transient);
  G_OBJECT_CLASS (meta_window_parent_class)->finalize (object);
}
static void meta_window_init (MetaWindow *window) { gr8_window_transient_init (&window->priv.transient); }
static gboolean set_parent (MetaWindow *window, MetaWindow *parent) {
  (void) parent;
  record (1, window);
  if (rewire) {
    MetaWindow *child = g_steal_pointer (&rewire);
    bind_parent (child, window);
  }
  return accept;
}
static void meta_window_class_init (MetaWindowClass *klass) {
  G_OBJECT_CLASS (klass)->finalize = retire_fixture_window;
  klass->set_transient_for = set_parent;
}
#undef g_warning
#define g_warning(...) record (2, target)
static void meta_window_propagate_focus_appearance (MetaWindow *window, gboolean focused) {
  record (focused ? 3 : 4, window);
}
static guint32 meta_display_get_current_time_roundtrip (MetaDisplay *display) {
  record (5, display->window);
  return 17;
}
static void meta_window_delete (MetaWindow *window, guint32 timestamp) {
  g_assert_cmpuint (timestamp, ==, 17);
  record (6, window);
}
static void meta_stack_update_transient (gpointer stack) { record (7, stack); }
enum { UNMANAGED, META_QUEUE_MOVE_RESIZE = 1, META_QUEUE_CALC_SHOWING = 2 };
static void meta_window_queue (MetaWindow *window, guint mask) {
  g_assert_cmpuint (mask, ==, 3);
  record (9, window);
}
static void meta_window_stick (MetaWindow *window) { record (10, window); }
#define g_signal_emit(window, signal, detail) record (11, window)
"#;

const DRIVER: &str = r#"
static void bind_parent (MetaWindow *window, MetaWindow *parent) {
  if (original)
    reference_meta_window_set_transient_for (window, parent);
  else
    port_meta_window_set_transient_for (window, parent);
}
static void retire (MetaWindow *window) {
  if (original)
    reference_retire (window);
  else
    port_retire (window);
}
static void snapshot (MetaWindow **windows) {
  for (guint i = 0; i < WINDOWS; i++) {
    if (!windows[i]) continue;
    MetaWindow *parent = parent_of (windows[i]);
    trace->parents[i] = parent ? parent->id : 0;
    GPtrArray *children = children_of (windows[i]);
    if (!children) continue;
    for (guint j = 0; j < children->len; j++) {
      g_assert (j < WINDOWS);
      trace->children[i][j] = ((MetaWindow *) g_ptr_array_index (children, j))->id;
    }
  }
}
static void allocate (MetaWindow **windows, MetaDisplay *displays) {
  for (guint i = 0; i < WINDOWS; i++) {
    MetaWindow *window = g_object_new (meta_window_get_type (), NULL);
    window->id = i + 1;
    window->display = &displays[i];
    window->display->window = window;
    window->display->stack = window;
    window->desc = "fixture window";
    windows[i] = window;
  }
}
static void cleanup (MetaWindow **windows) {
  trace = NULL;
  for (guint i = 0; i < WINDOWS; i++)
    if (windows[i]) retire (windows[i]);
  for (guint i = 0; i < WINDOWS; i++)
    g_clear_object (&windows[i]);
}
void run_transients (gboolean pin, const Operation *operations, guint len, Trace *traces) {
  MetaWindow *windows[WINDOWS];
  MetaDisplay displays[WINDOWS];
  allocate (windows, displays);
  original = pin;
  for (guint i = 0; i < len; i++) {
    Operation operation = operations[i];
    trace = &traces[i];
    *trace = (Trace) { 0 };
    target = windows[operation.child];
    if (operation.flags & 32) {
      retire (target);
    } else {
      target->constructing = (operation.flags & 1) != 0;
      target->override_redirect = (operation.flags & 2) != 0;
      target->appears_focused = (operation.flags & 4) != 0;
      target->attached = (operation.flags & 8) != 0;
      accept = (operation.flags & 16) != 0;
      MetaWindow *parent = operation.parent ? windows[operation.parent - 1] : NULL;
      if (parent) parent->on_all_workspaces = (operation.flags & 4) != 0;
      bind_parent (target, parent);
    }
    snapshot (windows);
  }
  cleanup (windows);
}
typedef struct { MetaWindow *child, *replace; } ReleaseData;
static void parent_destroyed (gpointer data, GObject *parent) {
  ReleaseData *release = data;
  (void) parent;
  record (8, release->child);
  if (release->replace) bind_parent (release->child, release->replace);
}
void release_parent (gboolean pin, gboolean reenter, Trace *result) {
  MetaWindow *windows[WINDOWS];
  MetaDisplay displays[WINDOWS];
  allocate (windows, displays);
  original = pin;
  accept = TRUE;
  MetaWindow *child = windows[0];
  ReleaseData release = { child, reenter ? windows[3] : NULL };
  bind_parent (child, windows[1]);
  g_object_weak_ref (G_OBJECT (windows[1]), parent_destroyed, &release);
  g_clear_object (&windows[1]);
  windows[2]->on_all_workspaces = reenter;
  trace = result;
  bind_parent (child, windows[2]);
  snapshot (windows);
  cleanup (windows);
}
void rewire_during_set (Trace *result) {
  MetaWindow *windows[WINDOWS];
  MetaDisplay displays[WINDOWS];
  allocate (windows, displays);
  original = FALSE;
  accept = TRUE;
  target = windows[0];
  rewire = windows[1];
  trace = result;
  bind_parent (target, rewire);
  snapshot (windows);
  cleanup (windows);
}
"#;
