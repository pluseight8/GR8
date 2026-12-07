// SPDX-License-Identifier: GPL-2.0-or-later

//! Compare first-show maximization against the pinned source with real GLib idles.

use std::ffi::{CStr, CString, c_char, c_int, c_uint, c_void};
use std::fs;
use std::path::Path;
use std::process::Command;

const REFERENCE: &str = "9134e3a5869ce232bf95b77519005865747ba603:src/core/window.c";
const STEPS: usize = 32;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
struct Observation {
    postponed: c_int,
    idle_ready: c_int,
    effects: c_uint,
}

// SAFETY: Linux dynamic loader functions.
unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlclose(handle: *mut c_void) -> c_int;
}

fn wrappers(source: &str, prefix: &str) -> String {
    let names = [
        "should_show_be_postponed",
        "reset_pending_auto_maximize",
        "idle_auto_maximize_cb",
        "meta_window_queue_auto_maximize",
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
    let directory = Path::new("build/window-auto-maximize-parity");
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
    let mtk = fs::canonicalize("build/original/mtk/mtk").expect("build pinned Mutter first");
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
            .arg(format!("-L{}", mtk.display()))
            .arg(format!("-Wl,-rpath,{}", mtk.display()))
            .args(["-lmutter-mtk-51", "-lm"])
            .args(flags.split_whitespace())
            .arg("-o")
            .arg(&library)
            .status()
            .expect("compile auto-maximize fixture")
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
    type ContextCheck = unsafe extern "C" fn() -> c_uint;
    // SAFETY: The fixture implements these exact function signatures.
    let (probe, context_check) = unsafe {
        (
            std::mem::transmute::<*mut c_void, Probe>(load(c"run_auto_maximize_fixture")),
            std::mem::transmute::<*mut c_void, ContextCheck>(load(c"run_context_check")),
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

    let mut random = 0xead6_c9d8_3b62_9721u64;
    const CASES: usize = 512;
    for sequence in 0..CASES {
        let mut operations = std::array::from_fn(|_| {
            random ^= random << 13;
            random ^= random >> 7;
            random ^= random << 17;
            (random % 9) as u8
        });
        operations[..14].copy_from_slice(&[0, 0, 2, 1, 0, 3, 0, 7, 0, 4, 0, 8, 2, 2]);
        let reference = run(1, &operations);
        assert_eq!(reference[0].postponed, 1);
        assert_eq!(reference[2].effects, 6);
        assert_eq!(reference[4].postponed, 1);
        assert_eq!(reference[4].idle_ready, 0);
        assert_eq!(reference[5].postponed, 0);
        assert_eq!(reference[6].idle_ready, 0);
        assert_eq!(reference[8].idle_ready, 1);
        assert_eq!(reference[9].effects, 0);
        assert_eq!(reference[9].idle_ready, 0);
        assert_eq!(reference[12].effects, 6);
        assert_eq!(reference[12].idle_ready, 1);
        assert_eq!(reference[13].effects, 6);
        assert_eq!(reference[13].idle_ready, 0);
        assert_eq!(
            run(0, &operations),
            reference,
            "auto-maximize sequence {sequence}"
        );
    }

    // SAFETY: The fixture owns both private contexts until teardown.
    assert_eq!(
        unsafe { context_check() },
        0,
        "Cancellation kept a source pending"
    );
    // SAFETY: No fixture functions will be called after this point.
    assert_eq!(unsafe { dlclose(library) }, 0);
    println!("{CASES} sequences of {STEPS} first-show operations matched Mutter 51.1");
    println!("Exact-source cancellation survived a thread-default context change");
}

const HEADER: &str = r#"
#include <glib-object.h>
typedef struct { gsize storage[2]; } Gr8AutoMaximize;
typedef struct {
  struct { gboolean is_queued; guint idle_handle_id; } auto_maximize;
  Gr8AutoMaximize pending_auto_maximize;
} MetaWindowPrivate;
typedef struct _MetaWindow MetaWindow;
typedef void (*Update) (MetaWindow *);
struct _MetaWindow {
  MetaWindowPrivate priv;
  gboolean showing_for_first_time, requeue_on_maximize;
  int reparents_pending;
  guint effects;
  Update reset, request;
};
typedef struct {
  gboolean postponed, idle_ready;
  guint effects;
} Observation;
enum { META_QUEUE_CALC_SHOWING = 1 };
#define META_WINDOW(object) ((MetaWindow *) (object))
static void discard_ref (MetaWindow *window) { (void) window; }
G_DEFINE_AUTOPTR_CLEANUP_FUNC (MetaWindow, discard_ref)
#undef g_object_ref
#define g_object_ref(window) (window)

guint mtk_idle_add_once (GSourceOnceFunc, gpointer);
gboolean mtk_source_remove (guint);
void mtk_source_set_name_by_id (guint, const char *);

void gr8_window_auto_maximize_init (Gr8AutoMaximize *);
void gr8_window_auto_maximize_reset (const Gr8AutoMaximize *);
gboolean gr8_window_auto_maximize_postpones_showing (const Gr8AutoMaximize *, int);
gboolean gr8_window_auto_maximize_begin_idle (const Gr8AutoMaximize *);
void gr8_window_auto_maximize_request (const Gr8AutoMaximize *, int, GSourceFunc, gpointer);

static MetaWindowPrivate *meta_window_get_instance_private (MetaWindow *window) {
  return &window->priv;
}
static gboolean meta_window_is_showing_for_first_time (MetaWindow *window) {
  return window->showing_for_first_time;
}
enum { META_WINDOW_FRAME_REPARENT_PENDING };
static inline int meta_window_frame_transition (MetaWindow *window, int transition) {
  g_assert (transition == META_WINDOW_FRAME_REPARENT_PENDING);
  return window->reparents_pending > 0;
}

static void meta_window_maximize (MetaWindow *window) {
  window->reset (window);
  window->effects = (window->effects << 2) | 1;
  if (window->requeue_on_maximize) {
    window->requeue_on_maximize = FALSE;
    window->request (window);
  }
}

static void meta_window_queue (MetaWindow *window, int kind) {
  g_assert (kind == META_QUEUE_CALC_SHOWING);
  window->effects = (window->effects << 2) | 2;
}
"#;

const DRIVER: &str = r#"
typedef gboolean (*Postponed) (MetaWindow *);

void run_auto_maximize_fixture (gboolean original, const guint8 *operations, guint len,
                                Observation *observations) {
  g_autoptr (GMainContext) context = g_main_context_new ();
  MetaWindow window = { 0 };
  window.showing_for_first_time = TRUE;
  window.reset = original ? reference_reset_pending_auto_maximize : port_reset_pending_auto_maximize;
  window.request = original ? reference_meta_window_queue_auto_maximize : port_meta_window_queue_auto_maximize;
  Postponed postponed = original ? reference_should_show_be_postponed : port_should_show_be_postponed;
  g_main_context_push_thread_default (context);
  if (!original)
    gr8_window_auto_maximize_init (&window.priv.pending_auto_maximize);
  for (guint i = 0; i < len; i++) {
    window.effects = 0;
    switch (operations[i]) {
      case 0: window.request (&window); break;
      case 1: window.reparents_pending = 1; break;
      case 2: g_main_context_iteration (context, FALSE); break;
      case 3: window.reparents_pending = 0; break;
      case 4:
        window.reset (&window);
        g_main_context_iteration (context, FALSE);
        break;
      case 5: window.reparents_pending = 2; break;
      case 6: window.reparents_pending = -1; break;
      case 7: window.reset (&window); break;
      case 8: window.requeue_on_maximize = TRUE; break;
      default: g_assert_not_reached ();
    }
    observations[i] = (Observation) {
      postponed (&window),
      g_main_context_pending (context),
      window.effects,
    };
  }
  window.reset (&window);
  g_main_context_pop_thread_default (context);
}

guint run_context_check (void) {
  g_autoptr (GMainContext) first = g_main_context_new ();
  g_autoptr (GMainContext) nested = g_main_context_new ();
  MetaWindow window = { 0 };
  window.showing_for_first_time = TRUE;
  window.reset = port_reset_pending_auto_maximize;
  gr8_window_auto_maximize_init (&window.priv.pending_auto_maximize);
  g_main_context_push_thread_default (first);
  port_meta_window_queue_auto_maximize (&window);
  g_assert_true (g_main_context_pending (first));
  g_main_context_push_thread_default (nested);
  window.reset (&window);
  g_main_context_pop_thread_default (nested);
  g_assert_false (g_main_context_pending (first));
  g_main_context_pop_thread_default (first);
  return window.effects;
}
"#;
