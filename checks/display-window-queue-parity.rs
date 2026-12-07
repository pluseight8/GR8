// SPDX-License-Identifier: GPL-2.0-or-later

//! Compare display batch order and MetaLater registration with Mutter 51.1.

use std::ffi::{CStr, CString, c_char, c_int, c_uint, c_void};
use std::fs;
use std::path::Path;
use std::process::Command;

const REFERENCE: &str = "9134e3a5869ce232bf95b77519005865747ba603:src/core/display.c";
const STEPS: usize = 32;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
struct Observation {
    trace: u64,
    registrations: c_uint,
}

// SAFETY: Linux dynamic loader functions.
unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlclose(handle: *mut c_void) -> c_int;
}

fn wrappers(source: &str, prefix: &str) -> String {
    let names = [
        "window_queue_run_later_func",
        "schedule_window_queue_later",
        "meta_display_queue_window",
        "meta_display_unqueue_window",
        "meta_display_flush_queued_window",
    ];
    let mut output = String::new();
    for (index, name) in names.into_iter().enumerate() {
        let header = format!("\n{name} (");
        let Some(function) = source.find(&header) else {
            assert_eq!(index, 1, "missing {name}");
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
    let port = fs::read_to_string("mutter/src/core/display.c").expect("read Rust-backed wrappers");
    let directory = Path::new("build/display-window-queue-parity");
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
            .expect("compile display queue fixture")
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
    type Lifetime = unsafe extern "C" fn();
    // SAFETY: The fixture implements these exact function signatures.
    let (probe, lifetime) = unsafe {
        (
            std::mem::transmute::<*mut c_void, Probe>(load(c"run_display_queue_fixture")),
            std::mem::transmute::<*mut c_void, Lifetime>(load(c"check_batch_lifetime")),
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
    let mut random = 0x997d_59a0_4871_276au64;
    const CASES: usize = 512;
    for sequence in 0..CASES {
        let mut operations = std::array::from_fn(|_| {
            random ^= random << 13;
            random ^= random >> 7;
            random ^= random << 17;
            (random % 12) as u8
        });
        operations[..13].copy_from_slice(&[0, 1, 2, 8, 3, 5, 6, 9, 0, 1, 10, 8, 11]);
        let reference = run(1, &operations);
        assert_eq!(reference[3].trace, 0x5ba93); // Prepend order, then cancel registration.
        assert_eq!(reference[4].trace, 0x12); // Both phases register in order.
        assert_eq!(reference[5].trace, 0x3); // Cancel showing only when its list is empty.
        assert_eq!(reference[6].trace, 0x5a); // Flush only its selected window.
        assert_eq!(reference[10].registrations, 1); // Nested successor has a new registration.
        assert_eq!(reference[11].trace, 0x5b3);
        assert_eq!(
            run(0, &operations),
            reference,
            "display queue sequence {sequence}"
        );
    }
    // SAFETY: The fixture provides and releases a real GObject window.
    unsafe { lifetime() };
    // SAFETY: No fixture functions will be called after this point.
    assert_eq!(unsafe { dlclose(library) }, 0);
    println!(
        "{CASES} sequences of {STEPS} display list and MetaLater operations matched Mutter 51.1"
    );
    println!("Detached batch retained its window through synchronous effects");
}

const HEADER: &str = r#"
#include <glib-object.h>
#define META_N_QUEUE_TYPES 2
typedef enum { META_LATER_CALC_SHOWING, META_LATER_RESIZE } MetaLaterType;
typedef enum { SHOWING = 1, RESIZE = 2, BOTH = 3 } MetaQueueType;
typedef GObject MetaWindow;
typedef struct _MetaDisplay MetaDisplay;
typedef struct { gsize storage[4]; } Gr8DisplayWindowQueues;
typedef struct { MetaDisplay *display; int queue_idx; } MetaQueueRunData;
typedef struct {
  guint id;
  MetaLaterType when;
  GSourceFunc invoke;
  gpointer data;
  GDestroyNotify destroy;
} Later;
typedef struct {
  Later items[100];
  MetaDisplay *display;
  guint next_id;
} MetaLaters;
typedef MetaLaters MetaCompositor;
typedef struct {
  guint queue_later_ids[META_N_QUEUE_TYPES];
  GList *queue_windows[META_N_QUEUE_TYPES];
  Gr8DisplayWindowQueues window_queues;
} MetaDisplayPrivate;
typedef void (*QueueWindow) (MetaDisplay *, MetaWindow *, MetaQueueType);
struct _MetaDisplay {
  MetaDisplayPrivate priv;
  MetaCompositor *compositor;
  QueueWindow enqueue;
  MetaWindow *successor;
  MetaWindow **release_during_batch;
  gboolean window_finalized;
  guint64 trace;
};
typedef struct { guint64 trace; guint registrations; } Observation;

static void discard_display (MetaDisplay *display) { (void) display; }
G_DEFINE_AUTOPTR_CLEANUP_FUNC (MetaDisplay, discard_display)
G_DEFINE_AUTOPTR_CLEANUP_FUNC (MetaWindow, g_object_unref)
static MetaDisplay *identity_display (MetaDisplay *display) { return display; }
static MetaWindow *ref_window (MetaWindow *window) { return g_object_ref (window); }
#undef g_object_ref
#define g_object_ref(value) _Generic((value), MetaDisplay*: identity_display, MetaWindow*: ref_window)(value)
#define meta_topic(...) ((void) 0)

void gr8_display_window_queues_init (Gr8DisplayWindowQueues *);
void gr8_display_window_queues_finalize (const Gr8DisplayWindowQueues *);
void gr8_display_window_queues_cancel (const Gr8DisplayWindowQueues *, MetaLaters *,
                                      void (*) (MetaLaters *, guint));
void gr8_display_window_queue_prepend (const Gr8DisplayWindowQueues *, guint, MetaDisplay *, MetaLaters *,
                                       MetaWindow *, guint (*) (MetaDisplay *, MetaLaters *, guint));
void gr8_display_window_queue_remove (const Gr8DisplayWindowQueues *, guint, MetaLaters *, MetaWindow *,
                                      void (*) (MetaLaters *, guint));
GList *gr8_display_window_queue_take (const Gr8DisplayWindowQueues *, guint);

static MetaDisplayPrivate *meta_display_get_instance_private (MetaDisplay *display) { return &display->priv; }
static MetaLaters *meta_compositor_get_laters (MetaCompositor *compositor) { return compositor; }
static void record (MetaDisplay *display, guint event) { display->trace = (display->trace << 4) + event; }

static guint meta_laters_add (MetaLaters *laters, MetaLaterType when, GSourceFunc invoke,
                             gpointer data, GDestroyNotify destroy) {
  guint id = ++laters->next_id;
  g_assert (id < G_N_ELEMENTS (laters->items));
  laters->items[id] = (Later) { id, when, invoke, data, destroy };
  record (laters->display, 1 + when);
  return id;
}

static void meta_laters_remove (MetaLaters *laters, guint id) {
  Later later = laters->items[id];
  g_assert_cmpuint (later.id, ==, id);
  laters->items[id].id = 0;
  record (laters->display, 3 + later.when);
  later.destroy (later.data);
}

static void consume (MetaDisplay *display, GList *windows, MetaQueueType type) {
  record (display, 5 + (type == RESIZE));
  for (GList *link = windows; link; link = link->next)
    record (display, GPOINTER_TO_UINT (g_object_get_data (link->data, "id")));
  if (display->release_during_batch) {
    g_clear_object (display->release_during_batch);
    g_assert_false (display->window_finalized);
  }
  if (display->successor) {
    MetaWindow *successor = g_steal_pointer (&display->successor);
    display->enqueue (display, successor, type);
  }
}

static void show (MetaDisplay *display, GList *windows) { consume (display, windows, SHOWING); }
static void resize (MetaDisplay *display, GList *windows) { consume (display, windows, RESIZE); }
static void (*window_queue_func[])(MetaDisplay *, GList *) = { show, resize };
"#;

const DRIVER: &str = r#"
static MetaWindow *window_new (guint id) {
  MetaWindow *window = g_object_new (G_TYPE_OBJECT, NULL);
  g_object_set_data (window, "id", GUINT_TO_POINTER (id));
  return window;
}

static void run_later (MetaLaters *laters, MetaLaterType when) {
  for (guint id = 1; id <= laters->next_id; id++) {
    Later later = laters->items[id];
    if (later.id != 0 && later.when == when) {
      g_assert_false (later.invoke (later.data));
      meta_laters_remove (laters, id);
      return;
    }
  }
}

void run_display_queue_fixture (gboolean original, const guint8 *operations, guint len,
                                Observation *observations) {
  MetaLaters laters = { 0 };
  MetaDisplay display = { .compositor = &laters };
  laters.display = &display;
  g_autoptr (MetaWindow) a = window_new (9);
  g_autoptr (MetaWindow) b = window_new (10);
  g_autoptr (MetaWindow) c = window_new (11);
  display.enqueue = original ? reference_meta_display_queue_window : port_meta_display_queue_window;
  QueueWindow remove = original ? reference_meta_display_unqueue_window : port_meta_display_unqueue_window;
  QueueWindow flush = original ? reference_meta_display_flush_queued_window : port_meta_display_flush_queued_window;
  if (!original)
    gr8_display_window_queues_init (&display.priv.window_queues);
  for (guint i = 0; i < len; i++) {
    display.trace = 0;
    switch (operations[i]) {
      case 0: display.enqueue (&display, a, SHOWING); break;
      case 1: display.enqueue (&display, b, SHOWING); break;
      case 2: display.enqueue (&display, c, SHOWING); break;
      case 3: display.enqueue (&display, a, BOTH); break;
      case 4: remove (&display, b, SHOWING); break;
      case 5: remove (&display, a, SHOWING); break;
      case 6: flush (&display, b, SHOWING); break;
      case 7: flush (&display, c, BOTH); break;
      case 8: run_later (&laters, META_LATER_CALC_SHOWING); break;
      case 9: run_later (&laters, META_LATER_RESIZE); break;
      case 10:
        display.successor = c;
        run_later (&laters, META_LATER_CALC_SHOWING);
        display.successor = NULL;
        break;
      case 11: remove (&display, c, BOTH); break;
      default: g_assert_not_reached ();
    }
    guint registrations = 0;
    for (guint id = 1; id <= laters.next_id; id++)
      registrations += laters.items[id].id != 0;
    observations[i] = (Observation) { display.trace, registrations };
  }
  if (original) {
    run_later (&laters, META_LATER_CALC_SHOWING);
    run_later (&laters, META_LATER_RESIZE);
  } else {
    gr8_display_window_queues_cancel (&display.priv.window_queues, &laters, meta_laters_remove);
    gr8_display_window_queues_finalize (&display.priv.window_queues);
  }
}

static void on_window_finalized (gpointer data, GObject *window) {
  MetaDisplay *display = data;
  (void) window;
  display->window_finalized = TRUE;
}

void check_batch_lifetime (void) {
  MetaLaters laters = { 0 };
  MetaDisplay display = { .compositor = &laters, .enqueue = port_meta_display_queue_window };
  laters.display = &display;
  MetaWindow *window = window_new (9);
  g_object_weak_ref (window, on_window_finalized, &display);
  display.release_during_batch = &window;
  gr8_display_window_queues_init (&display.priv.window_queues);
  display.enqueue (&display, window, SHOWING);
  run_later (&laters, META_LATER_CALC_SHOWING);
  g_assert_true (display.window_finalized);
  gr8_display_window_queues_finalize (&display.priv.window_queues);
}
"#;
