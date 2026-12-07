// SPDX-License-Identifier: GPL-2.0-or-later
//! Compare pointer-rest sources against the pinned Mutter 51.1 callbacks.

use std::ffi::{CString, c_int, c_uint, c_void};
use std::fs;
use std::path::Path;
use std::process::Command;

const REFERENCE: &str = "9134e3a5869ce232bf95b77519005865747ba603:src/core/display.c";
const FIXTURE: &str = r#"
#include <glib-object.h>
#include <stdint.h>

typedef struct { int x, y; } Gr8PointerPosition;
typedef struct { gsize storage[3]; } Gr8PointerRest;
typedef struct _FixtureObject FixtureObject;
typedef FixtureObject MetaDisplay;
typedef FixtureObject MetaWindow;
typedef FixtureObject MetaBackend;
typedef FixtureObject MetaCursorTracker;
typedef struct { GObjectClass parent; } FixtureObjectClass;
typedef struct { float x, y; } graphene_point_t;
typedef struct {
  guint length;
  guint events[24][2];
} Trace;

struct _FixtureObject {
  GObject parent;
  guint focus_timeout_id;
  Gr8PointerRest timer;
  guint name;
  gboolean unmanaging, contains;
};

G_DEFINE_TYPE (FixtureObject, fixture_object, G_TYPE_OBJECT)

static void fixture_object_class_init (FixtureObjectClass *klass) { (void) klass; }
static void fixture_object_init (FixtureObject *object) { object->contains = TRUE; }

typedef struct {
  guint (*attach) (GSourceFunc, gpointer, GDestroyNotify);
  gboolean (*remove) (guint);
  int (*mode) (void);
  gboolean (*unmanaging) (MetaWindow *);
  Gr8PointerPosition (*position) (MetaDisplay *);
  gboolean (*has_pointer) (MetaWindow *);
  void (*focus) (MetaDisplay *, MetaWindow *);
} Gr8PointerRestServices;

void gr8_pointer_rest_init (Gr8PointerRest *, const Gr8PointerRestServices *);
void gr8_pointer_rest_queue (const Gr8PointerRest *, MetaDisplay *, MetaWindow *, int, int);
void gr8_pointer_rest_shutdown (const Gr8PointerRest *);

enum { ATTACH = 1, REMOVE, SAMPLE, HIT, TIME, FOCUS, RELEASE, CHECK };
enum { G_DESKTOP_FOCUS_MODE_CLICK = 0, G_DESKTOP_FOCUS_MODE_SLOPPY = 1 };

static Trace *trace;
static GMainContext *context;
static guint newest_source;
static gboolean original;
static int focus_mode;
static Gr8PointerPosition position;
static MetaWindow *replacement;
static MetaDisplay *release_display;
static MetaWindow *release_replacement;

static void emit (guint event, guint value) {
  g_assert_cmpuint (trace->length, <, G_N_ELEMENTS (trace->events));
  trace->events[trace->length][0] = event;
  trace->events[trace->length++][1] = value;
}

static guint mtk_timeout_add_full (int priority, guint milliseconds,
                                 GSourceFunc run, gpointer data, GDestroyNotify destroy) {
  g_autoptr (GSource) source = g_timeout_source_new (milliseconds);
  g_assert_cmpint (priority, ==, G_PRIORITY_DEFAULT);
  g_assert_cmpuint (milliseconds, ==, 25);
  g_assert (context == g_main_context_get_thread_default ());
  g_source_set_callback (source, run, data, destroy);
  g_source_set_ready_time (source, -1);
  newest_source = g_source_attach (source, context);
  emit (ATTACH, 0);
  return newest_source;
}

static gboolean mtk_source_remove (guint id) {
  GSource *source = g_main_context_find_source_by_id (context, id);
  g_assert_nonnull (source);
  emit (REMOVE, 0);
  g_source_destroy (source);
  return TRUE;
}

static void mtk_source_set_name_by_id (guint id, const char *name) {
  GSource *source = g_main_context_find_source_by_id (context, id);
  g_assert_nonnull (source);
  g_source_set_name (source, name);
}

static MetaBackend *backend_from_display (MetaDisplay *display) { return display; }
static MetaCursorTracker *meta_backend_get_cursor_tracker (MetaBackend *backend) { return backend; }
static int meta_prefs_get_focus_mode (void) { return focus_mode; }

static gboolean meta_window_has_pointer (MetaWindow *window) {
  emit (HIT, window->name);
  return window->contains;
}

static void meta_cursor_tracker_get_pointer (MetaCursorTracker *tracker,
                                            graphene_point_t *point, gpointer flags) {
  (void) tracker;
  (void) flags;
  emit (SAMPLE, position.x);
  *point = (graphene_point_t) {position.x, position.y};
}

static guint32 meta_display_get_current_time_roundtrip (MetaDisplay *display) {
  (void) display;
  emit (TIME, 0);
  return 42;
}

static void focus_mouse_mode (MetaDisplay *, MetaWindow *, guint32);
"#;

const DRIVERS: &str = r#"
static guint attach (GSourceFunc run, gpointer data, GDestroyNotify destroy) {
  guint id = mtk_timeout_add_full (G_PRIORITY_DEFAULT, 25, run, data, destroy);
  mtk_source_set_name_by_id (id, "[mutter] focus_on_pointer_rest_callback");
  return id;
}
static gboolean unmanaging (MetaWindow *window) { return window->unmanaging; }
static Gr8PointerPosition sample (MetaDisplay *display) {
  graphene_point_t point;
  meta_cursor_tracker_get_pointer (display, &point, NULL);
  return (Gr8PointerPosition) {point.x, point.y};
}
static void focus (MetaDisplay *display, MetaWindow *window) {
  focus_mouse_mode (display, window, meta_display_get_current_time_roundtrip (display));
}
static const Gr8PointerRestServices services = {
  attach, mtk_source_remove, meta_prefs_get_focus_mode, unmanaging, sample,
  meta_window_has_pointer, focus,
};

static void queue (MetaDisplay *display, MetaWindow *window) {
  if (original)
    queue_pointer_rest_callback (display, window, 0, 0);
  else
    gr8_pointer_rest_queue (&display->timer, display, window, 0, 0);
}

static void cancel (MetaDisplay *display) {
  if (original)
    g_clear_handle_id (&display->focus_timeout_id, mtk_source_remove);
  else
    gr8_pointer_rest_shutdown (&display->timer);
}

static void focus_mouse_mode (MetaDisplay *display, MetaWindow *window, guint32 timestamp) {
  g_assert_cmpuint (timestamp, ==, 42);
  emit (FOCUS, window ? window->name : 0);
  if (replacement) {
    MetaWindow *next = g_steal_pointer (&replacement);
    queue (display, next);
    g_object_unref (next);
    /* Removing the currently dispatched source must keep its target alive. */
    emit (CHECK, window->name);
  }
}

static void retired (gpointer data, GObject *dead) {
  (void) dead;
  guint name = GPOINTER_TO_UINT (data);
  emit (RELEASE, name);
  if (name == 1 && release_replacement) {
    MetaWindow *nested = g_steal_pointer (&release_replacement);
    queue (release_display, nested);
    g_object_unref (nested);
  }
}

static MetaWindow *window_new (guint name) {
  MetaWindow *window = g_object_new (fixture_object_get_type (), NULL);
  window->name = name;
  g_object_weak_ref (G_OBJECT (window), retired, GUINT_TO_POINTER (name));
  return window;
}

static void dispatch (void) {
  GSource *source = g_main_context_find_source_by_id (context, newest_source);
  if (source) {
    g_assert_cmpstr (g_source_get_name (source), ==, "[mutter] focus_on_pointer_rest_callback");
    g_source_set_ready_time (source, 0);
    g_assert_true (g_main_context_iteration (context, FALSE));
  }
}

void compare (gboolean compare_original, guint scenario, Trace *result) {
  MetaDisplay *display = g_object_new (fixture_object_get_type (), NULL);
  original = compare_original;
  trace = result;
  newest_source = 0;
  position = (Gr8PointerPosition) {0, 0};
  focus_mode = scenario == 3 ? G_DESKTOP_FOCUS_MODE_CLICK : G_DESKTOP_FOCUS_MODE_SLOPPY;
  context = g_main_context_new ();
  g_main_context_push_thread_default (context);
  if (!original)
    gr8_pointer_rest_init (&display->timer, &services);

  MetaWindow *first = scenario == 7 ? NULL : window_new (1);
  if (first) {
    first->unmanaging = scenario == 4;
    first->contains = scenario != 5;
  }
  queue (display, first);
  g_clear_object (&first);

  if (scenario == 1) {
    position.x = 50;
    dispatch ();
    emit (CHECK, g_main_context_find_source_by_id (context, newest_source) != NULL);
  } else if (scenario == 2 || scenario == 9) {
    if (scenario == 9) {
      release_display = display;
      release_replacement = window_new (3);
    }
    MetaWindow *next = window_new (2);
    queue (display, next);
    g_object_unref (next);
  } else if (scenario == 6) {
    cancel (display);
  } else if (scenario == 8) {
    replacement = window_new (2);
  } else if (scenario == 10) {
    release_display = display;
    release_replacement = window_new (3);
    cancel (display);
  }

  dispatch ();
  cancel (display);
  dispatch ();
  g_assert_null (replacement);
  g_assert_null (release_replacement);
  release_display = NULL;
  g_object_unref (display);
  g_main_context_pop_thread_default (context);
  g_main_context_unref (context);
}
"#;

#[repr(C)]
#[derive(Debug, Default, PartialEq, Eq)]
struct Trace {
    length: c_uint,
    events: [[c_uint; 2]; 24],
}

unsafe extern "C" {
    fn dlopen(name: *const std::ffi::c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const std::ffi::c_char) -> *mut c_void;
    fn dlclose(handle: *mut c_void) -> c_int;
}

fn main() {
    let archived = Command::new("git")
        .args(["show", REFERENCE])
        .output()
        .expect("read pinned Mutter sources");
    assert!(archived.status.success());
    let archived = String::from_utf8(archived.stdout).expect("UTF-8 source");
    let payload = archived
        .split_once(
            "typedef struct\n{\n  MetaDisplay *display;\n  MetaWindow *window;\n  int pointer_x;",
        )
        .expect("pinned pointer payload")
        .1
        .split_once("\nstatic void\nfocus_mouse_mode (")
        .expect("pinned pointer payload end")
        .0;
    let original = archived
        .split_once("static gboolean\nfocus_on_pointer_rest_callback (")
        .expect("pinned timer callback")
        .1
        .split_once("\nstatic void\non_pointer_window_unmanaging (")
        .expect("pinned timer callback and queue end")
        .0;
    let source = format!(
        "{FIXTURE}\ntypedef struct\n{{\n  MetaDisplay *display;\n  MetaWindow *window;\n  int pointer_x;{payload}\n\
         static gboolean\nfocus_on_pointer_rest_callback ({original}\n{DRIVERS}",
    );
    let build = Path::new("build/pointer-rest-parity");
    fs::create_dir_all(build).unwrap();
    let fixture = build.join("fixture.c");
    let library = build.join("fixture.so");
    fs::write(&fixture, source).unwrap();
    let flags = Command::new("pkg-config")
        .args(["--cflags", "--libs", "gobject-2.0"])
        .output()
        .expect("read GLib native flags");
    assert!(flags.status.success());
    let flags = String::from_utf8(flags.stdout).expect("UTF-8 build flags");
    let status = Command::new(std::env::var_os("CC").unwrap_or_else(|| "cc".into()))
        .args([
            "-std=c17",
            "-Wall",
            "-Wextra",
            "-Werror",
            "-fPIC",
            "-shared",
            "-Wl,-z,defs",
        ])
        .arg(&fixture)
        .arg("build/mutter/src/gr8-placement.o")
        .args(flags.split_whitespace())
        .arg("-lm")
        .arg("-o")
        .arg(&library)
        .status()
        .expect("compile exact pointer-rest comparison");
    assert!(status.success());

    let path = CString::new(library.as_os_str().as_encoded_bytes()).expect("library path");
    // SAFETY: The test just built this comparison library. Its handle is kept until the end.
    let library = unsafe { dlopen(path.as_ptr(), 2) };
    assert!(!library.is_null());
    // SAFETY: The fixture defines an exported `compare` with the signature declared below.
    let symbol = unsafe { dlsym(library, c"compare".as_ptr()) };
    assert!(!symbol.is_null());
    type Compare = unsafe extern "C" fn(c_int, c_uint, *mut Trace);
    // SAFETY: The fixture's source and ABI match exactly.
    let compare = unsafe { std::mem::transmute::<*mut c_void, Compare>(symbol) };
    let run = |original, scenario| {
        let mut result = Trace::default();
        // SAFETY: `result` lives until the synchronous check finishes.
        unsafe { compare(original, scenario, &mut result) };
        result
    };
    for scenario in 0..8 {
        assert_eq!(run(1, scenario), run(0, scenario), "scenario {scenario}");
    }
    let original = run(1, 8);
    let port = run(0, 8);
    assert_eq!(&original.events[..9], &port.events[..9]);
    // The pinned implementation clears the replacement's ID after nested
    // focus, so cancel cannot remove it. GR8 already retained that ID.
    assert_eq!(
        &original.events[9..original.length as usize],
        &[[3, 0], [4, 2], [5, 0], [6, 2], [7, 2]]
    );
    assert_eq!(&port.events[9..port.length as usize], &[[2, 0], [7, 2]]);

    let original = run(1, 9);
    let port = run(0, 9);
    // The old target's weak notification queues window 3 while window 2 is
    // replacing it. The pinned order installs an orphan source for 3.
    assert_eq!(
        &original.events[..original.length as usize],
        &[
            [1, 0],
            [2, 0],
            [7, 1],
            [1, 0],
            [1, 0],
            [3, 0],
            [4, 2],
            [5, 0],
            [6, 2],
            [7, 2],
            [7, 3],
        ]
    );
    // The nested request supersedes the as-yet unattached outer request.
    assert_eq!(
        &port.events[..port.length as usize],
        &[
            [1, 0],
            [2, 0],
            [7, 1],
            [1, 0],
            [7, 2],
            [3, 0],
            [4, 3],
            [5, 0],
            [6, 3],
            [7, 3],
        ]
    );

    let original = run(1, 10);
    let port = run(0, 10);
    // The same GObject notification can queue a new source during teardown.
    // Once the owner has shut down, no replacement may outlive that owner.
    assert_eq!(
        &original.events[..original.length as usize],
        &[
            [1, 0],
            [2, 0],
            [7, 1],
            [1, 0],
            [3, 0],
            [4, 3],
            [5, 0],
            [6, 3],
            [7, 3]
        ]
    );
    assert_eq!(
        &port.events[..port.length as usize],
        &[[1, 0], [2, 0], [7, 1], [7, 3]]
    );
    // SAFETY: No subsequent call uses the handle or fixture function.
    assert_eq!(unsafe { dlclose(library) }, 0);
    println!("Pointer-rest parity: 8 exact-source traces and 3 nested lifetime checks");
}
