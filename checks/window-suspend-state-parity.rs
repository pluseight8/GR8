// SPDX-License-Identifier: GPL-2.0-or-later

//! Compare the native suspension lifecycle with scheduled GLib sources.

use std::collections::HashMap;
use std::ffi::{CStr, CString, c_char, c_int, c_uint, c_void};
use std::fs;
use std::path::Path;
use std::process::Command;

const REFERENCE: &str = "9134e3a5869ce232bf95b77519005865747ba603:src/core/window.c";
const STEPS: usize = 32;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
struct Observation {
    state: c_int,
    suspended: c_int,
    sources: c_uint,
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
        "notify_suspend_state",
        "enter_suspend_state_cb",
        "set_hidden_suspended_state",
        "update_suspend_state",
        "meta_window_inhibit_suspend_state",
        "meta_window_uninhibit_suspend_state",
        "meta_window_is_suspended",
    ];
    let mut output = String::new();
    for (index, name) in names.into_iter().enumerate() {
        let header = format!("\n{name} (");
        let Some(function) = source.find(&header) else {
            assert!(index == 0 || index == 2, "missing {name}");
            continue;
        };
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
    let directory = Path::new("build/window-suspend-state-parity");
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
                "-Wl,-z,defs",
                "-Wl,--wrap=g_timeout_source_new_seconds",
            ])
            .arg(fixture)
            .arg(object)
            .args(flags.split_whitespace())
            .arg("-lm")
            .arg("-o")
            .arg(&library)
            .status()
            .expect("compile suspend-state fixture")
            .success()
    );
    CString::new(library.as_os_str().as_encoded_bytes()).expect("fixture library path")
}

#[derive(Debug, PartialEq, Eq)]
struct WireEvent {
    interface: String,
    object: usize,
    method: String,
    args: String,
}

fn wire_trace(path: &Path) -> Vec<WireEvent> {
    let log = fs::read_to_string(path).expect("read Meson Wayland log");
    let mut objects = HashMap::new();
    let mut serials = HashMap::new();
    let mut trace = Vec::new();
    let mut next_object = 0;
    let mut selected = false;
    for line in log.lines() {
        if line.starts_with("test:") {
            selected = line.ends_with("mutter:wayland-xdg-toplevel-suspended");
        }
        if !selected {
            continue;
        }
        let Some((_, event)) = line.split_once("{Default Queue}") else {
            continue;
        };
        let event = event.trim().trim_start_matches("-> ");
        let Some((object, call)) = event.split_once('.') else {
            continue;
        };
        let Some((interface, _id)) = object.split_once('#') else {
            continue;
        };
        let Some((method, args)) = call.split_once('(') else {
            continue;
        };
        if method == "destroy" {
            objects.remove(object);
            continue;
        }
        let mut normalized_object = || {
            *objects.entry(object).or_insert_with(|| {
                let id = next_object;
                next_object += 1;
                id
            })
        };
        let (object, args) = match (interface, method) {
            ("xdg_toplevel", "configure") | ("wl_surface", "commit") => {
                (normalized_object(), args.to_owned())
            }
            ("xdg_surface", "configure" | "ack_configure") => {
                let object = normalized_object();
                let serial: u32 = args.strip_suffix(')').unwrap().parse().unwrap();
                let next_serial = serials.len();
                let serial = if method == "configure" {
                    *serials.entry((object, serial)).or_insert(next_serial)
                } else {
                    *serials
                        .get(&(object, serial))
                        .expect("ack must refer to a configure on the same xdg_surface")
                };
                (object, serial.to_string())
            }
            _ => continue,
        };
        trace.push(WireEvent {
            interface: interface.to_owned(),
            object,
            method: method.to_owned(),
            args,
        });
    }
    trace
}

fn compare_wire(original: &Path, port: &Path) {
    let reference = wire_trace(original);
    let candidate = wire_trace(port);
    let ack_count = reference
        .iter()
        .filter(|event| event.method == "ack_configure")
        .count();
    assert!(ack_count > 0, "missing acknowledged Wayland configures");
    assert_eq!(candidate, reference, "normalized Wayland trace");
    println!(
        "{} normalized Wayland configure, ack and commit events matched, including {ack_count} acknowledgments",
        reference.len(),
    );
}

fn main() {
    let logs: Vec<_> = std::env::args_os().skip(1).collect();
    match logs.as_slice() {
        [] => {}
        [original, port] => {
            compare_wire(Path::new(original), Path::new(port));
            return;
        }
        _ => panic!("expected zero arguments, or the original and GR8 Meson logs"),
    }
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
    type Nested = unsafe extern "C" fn(c_int, *mut Observation);
    // SAFETY: The fixture implements these exact function signatures.
    let (probe, nested) = unsafe {
        (
            std::mem::transmute::<*mut c_void, Probe>(load(c"run_suspend_fixture")),
            std::mem::transmute::<*mut c_void, Nested>(load(c"run_nested_suspend_fixture")),
        )
    };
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
    let mut random = 0x14e3_2ed3_62e5_bf8du64;
    const CASES: usize = 512;
    for sequence in 0..CASES {
        let mut operations = std::array::from_fn(|_| {
            random ^= random << 13;
            random ^= random >> 7;
            random ^= random << 17;
            (random % 6) as u8
        });
        operations[..14].copy_from_slice(&[0, 3, 0, 1, 1, 2, 2, 5, 1, 2, 5, 4, 1, 2]);
        let reference = run(1, &operations);
        assert_eq!(reference[0].state, 1);
        assert_eq!(reference[2].trace, 2 * 4 + 1);
        assert_eq!(reference[3].trace, 5);
        assert_eq!(reference[3].sources, 0);
        assert_eq!(reference[4].trace, 0);
        assert_eq!(reference[5].trace, 0);
        assert_eq!(reference[6].trace, 2 * 4 + 1);
        assert_eq!(reference[7].trace, 3 * 4 + 1);
        assert_eq!(reference[7].sources, 0);
        assert_eq!(reference[7].suspended, 1);
        assert_eq!(reference[8].trace, 4);
        assert_eq!(reference[12].trace, 4);
        assert_eq!(reference[13].state, 1);
        assert_eq!(
            run(0, &operations),
            reference,
            "suspend sequence {sequence}"
        );
    }
    let mut reference = Observation::default();
    let mut port = Observation::default();
    // SAFETY: Each argument owns one writable observation for the entire call.
    unsafe {
        nested(1, &mut reference);
        nested(0, &mut port);
    }
    assert_eq!(reference.rejected, 1);
    assert_eq!(reference.state, 2);
    assert_eq!(reference.sources, 0);
    assert_eq!(port.rejected, 0);
    assert_eq!(port.state, 2);
    assert_eq!(port.sources, 1, "preserve the replacement timer");

    // SAFETY: No fixture functions will be called after this point.
    assert_eq!(unsafe { dlclose(library) }, 0);
    println!("{CASES} sequences of {STEPS} suspend-state operations matched Mutter 51.1");
    println!("A nested hidden notification retained its replacement timeout");
}

const HEADER: &str = r#"
#include <glib-object.h>
typedef struct { gsize storage[3]; } Gr8WindowSuspend;
typedef struct {
  int suspend_state, suspend_state_inhibitors;
  guint suspend_timoeut_id;
  Gr8WindowSuspend suspend;
} MetaWindowPrivate;
typedef struct _MetaWindow MetaWindow;
typedef void (*Update) (MetaWindow *);
struct _MetaWindow {
  MetaWindowPrivate priv;
  gboolean unmanaging, showable, original, release_on_notify;
  guint trace, rejected;
  Update release;
};
typedef struct {
  int state;
  gboolean suspended;
  guint sources, trace, rejected;
} Observation;
enum {
  META_WINDOW_SUSPEND_STATE_ACTIVE = 1,
  META_WINDOW_SUSPEND_STATE_HIDDEN,
  META_WINDOW_SUSPEND_STATE_SUSPENDED,
  GR8_SUSPEND_INHIBITOR_INVALID = -1,
  GR8_SUSPEND_INHIBITOR_UPDATE = 1,
};
#define META_WINDOW(object) ((MetaWindow *) (object))
#undef G_OBJECT
#define G_OBJECT(object) ((MetaWindow *) (object))
#define SUSPEND_HIDDEN_TIMEOUT_S 3
static void discard_ref (MetaWindow *window) { (void) window; }
G_DEFINE_AUTOPTR_CLEANUP_FUNC (MetaWindow, discard_ref)
#undef g_object_ref
#define g_object_ref(window) (window)
#undef g_return_if_fail
#define g_return_if_fail(condition) G_STMT_START { if (!(condition)) { window->rejected++; return; } } G_STMT_END

void gr8_window_suspend_init (Gr8WindowSuspend *);
void gr8_window_suspend_cancel (const Gr8WindowSuspend *);
int gr8_window_suspend_state (const Gr8WindowSuspend *);
gboolean gr8_window_suspend_begin_timeout (const Gr8WindowSuspend *);
int gr8_window_suspend_change_inhibitor (const Gr8WindowSuspend *, gboolean);
void gr8_window_suspend_update (const Gr8WindowSuspend *, guint, GSourceFunc,
                                gboolean (*) (MetaWindow *), Update, MetaWindow *);

static GPtrArray *sources;
GSource *__real_g_timeout_source_new_seconds (guint);
GSource *__wrap_g_timeout_source_new_seconds (guint seconds) {
  g_assert_cmpuint (seconds, ==, SUSPEND_HIDDEN_TIMEOUT_S);
  GSource *source = __real_g_timeout_source_new_seconds (seconds);
  /* Deterministically advance only on the Rust driver's explicit step. */
  g_source_set_ready_time (source, -1);
  g_ptr_array_add (sources, g_source_ref (source));
  return source;
}

typedef struct { GSourceOnceFunc invoke; void *data; } Once;
static gboolean invoke_once (gpointer data) {
  Once *once = data;
  once->invoke (once->data);
  return G_SOURCE_REMOVE;
}

static guint mtk_timeout_add_seconds_once (guint seconds, GSourceOnceFunc fn, void *data) {
  g_autoptr (GSource) source = g_timeout_source_new_seconds (seconds);
  Once *once = g_new (Once, 1);
  *once = (Once) { fn, data };
  g_source_set_callback (source, invoke_once, once, g_free);
  return g_source_attach (source, g_main_context_get_thread_default ());
}

static gboolean mtk_source_remove (guint id) {
  GSource *source = g_main_context_find_source_by_id (g_main_context_get_thread_default (), id);
  g_assert_nonnull (source);
  g_source_destroy (source);
  return TRUE;
}

static void mtk_source_set_name_by_id (guint id, const char *name) {
  GSource *source = g_main_context_find_source_by_id (g_main_context_get_thread_default (), id);
  g_assert_nonnull (source);
  g_source_set_name (source, name);
}

static MetaWindowPrivate *meta_window_get_instance_private (MetaWindow *window) {
  return &window->priv;
}

static gboolean meta_window_is_showable (MetaWindow *window) {
  return window->showable;
}

static int state_of (MetaWindow *window) {
  return window->original ? window->priv.suspend_state : gr8_window_suspend_state (&window->priv.suspend);
}

static guint running_sources (void) {
  guint total = 0;
  for (guint i = 0; i < sources->len; i++)
    total += !g_source_is_destroyed (g_ptr_array_index (sources, i));
  return total;
}

static void record_notification (MetaWindow *window) {
  window->trace = (window->trace << 4) + state_of (window) * 4 + running_sources ();
  if (state_of (window) == META_WINDOW_SUSPEND_STATE_ACTIVE && window->release_on_notify) {
    window->release_on_notify = FALSE;
    window->release (window);
  }
}
#define g_object_notify_by_pspec(window, pspec) record_notification (META_WINDOW (window))
"#;

const DRIVER: &str = r#"
typedef gboolean (*Suspended) (MetaWindow *);
static void cancel (MetaWindow *window) {
  if (window->original)
    g_clear_handle_id (&window->priv.suspend_timoeut_id, mtk_source_remove);
  else
    gr8_window_suspend_cancel (&window->priv.suspend);
}

static void init (MetaWindow *window, gboolean original) {
  window->original = original;
  window->release = original ? reference_meta_window_uninhibit_suspend_state : port_meta_window_uninhibit_suspend_state;
  window->priv.suspend_state = META_WINDOW_SUSPEND_STATE_ACTIVE;
  if (!original)
    gr8_window_suspend_init (&window->priv.suspend);
}

static Observation observe (MetaWindow *window) {
  Suspended suspended = window->original ? reference_meta_window_is_suspended : port_meta_window_is_suspended;
  return (Observation) {
    state_of (window), suspended (window), running_sources (), window->trace, window->rejected
  };
}

void run_suspend_fixture (gboolean original, const guint8 *operations, guint len,
                          Observation *observations) {
  g_autoptr (GMainContext) context = g_main_context_new ();
  MetaWindow window = { 0 };
  sources = g_ptr_array_new_with_free_func ((GDestroyNotify) g_source_unref);
  g_main_context_push_thread_default (context);
  init (&window, original);
  Update refresh = original ? reference_update_suspend_state : port_update_suspend_state;
  Update inhibit = original ? reference_meta_window_inhibit_suspend_state : port_meta_window_inhibit_suspend_state;
  for (guint i = 0; i < len; i++) {
    window.trace = 0;
    window.rejected = 0;
    switch (operations[i]) {
      case 0: refresh (&window); break;
      case 1: inhibit (&window); break;
      case 2: window.release (&window); break;
      case 3: window.showable = TRUE; break;
      case 4: window.showable = FALSE; break;
      case 5:
        for (guint j = 0; j < sources->len; j++) {
          GSource *source = g_ptr_array_index (sources, j);
          if (!g_source_is_destroyed (source))
            g_source_set_ready_time (source, 0);
        }
        g_main_context_iteration (context, FALSE);
        break;
      default: g_assert_not_reached ();
    }
    observations[i] = observe (&window);
  }
  cancel (&window);
  g_main_context_pop_thread_default (context);
  g_ptr_array_unref (sources);
}

void run_nested_suspend_fixture (gboolean original, Observation *observation) {
  g_autoptr (GMainContext) context = g_main_context_new ();
  MetaWindow window = { .showable = TRUE, .release_on_notify = TRUE };
  sources = g_ptr_array_new_with_free_func ((GDestroyNotify) g_source_unref);
  g_main_context_push_thread_default (context);
  init (&window, original);
  if (original) {
    reference_update_suspend_state (&window);
    reference_meta_window_inhibit_suspend_state (&window);
  } else {
    port_update_suspend_state (&window);
    port_meta_window_inhibit_suspend_state (&window);
  }
  *observation = observe (&window);
  cancel (&window);
  g_main_context_pop_thread_default (context);
  g_ptr_array_unref (sources);
}
"#;
