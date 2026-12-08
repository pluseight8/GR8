// SPDX-License-Identifier: GPL-2.0-or-later

//! Compare Wayland frame deadlines and real GLib source lifetimes with Mutter 51.1.

use std::ffi::{CStr, CString, c_char, c_int, c_uint, c_void};
use std::{fs, path::Path, process::Command};

const PIN: &str = "9134e3a5869ce232bf95b77519005865747ba603";
const SOURCE: &str = "src/wayland/meta-wayland.c";

// SAFETY: Linux loader APIs with a live local fixture. GLib frees trace strings.
#[link(name = "dl")]
#[link(name = "glib-2.0")]
unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlclose(handle: *mut c_void) -> c_int;
    fn dlerror() -> *const c_char;
    fn g_free(memory: *mut c_void);
}

fn function<'a>(source: &'a str, signature: &str) -> &'a str {
    let tail = &source[source.rfind(signature).expect("find archived function")..];
    &tail[..tail.find("\n}\n").expect("find function end") + 3]
}

fn fixture() -> CString {
    let output = Command::new("git")
        .args(["show", &format!("{PIN}:{SOURCE}")])
        .output()
        .expect("read archived compositor");
    assert!(output.status.success());
    let old = String::from_utf8(output.stdout).expect("UTF-8 compositor source");
    let role_source = old.split_once("} WaylandEventSource;").unwrap().1;
    let (frame_source, _) = role_source.split_once("} FrameCallbackSource;").unwrap();
    let functions = old
        .split_once("static gboolean\nframe_callback_source_prepare (")
        .unwrap()
        .1
        .split_once("static gboolean\nclear_time_constraints_for_stage_view_transactions (")
        .unwrap()
        .0;
    let update = function(&old, "static void\non_after_update (");
    let contents = format!(
        "{HEAD}\n{frame_source}}} FrameCallbackSource;\n\
         static gboolean\nframe_callback_source_prepare ({functions}\n{update}\n\
         {PORT}\n{DRIVER}"
    );
    let dir = Path::new("build/wayland-frame-deadlines-parity");
    fs::create_dir_all(dir).expect("fixture directory");
    let source = dir.join("fixture.c");
    let library = dir.join("fixture.so");
    fs::write(&source, contents).expect("write fixture");
    let flags = Command::new("pkg-config")
        .args(["--cflags", "--libs", "gobject-2.0"])
        .output()
        .expect("query GObject flags");
    assert!(flags.status.success());
    let archive = std::env::var_os("GR8_WORKAREA_ARCHIVE")
        .unwrap_or_else(|| "build/mutter/src/libgr8-workarea.a".into());
    assert!(
        Command::new(std::env::var_os("CC").unwrap_or_else(|| "cc".into()))
            .args([
                "-std=c17",
                "-Wall",
                "-Wextra",
                "-Werror",
                "-Wno-unused-parameter",
                "-fPIC",
                "-shared",
                "-Wl,--exclude-libs,ALL,--gc-sections,-z,defs",
                "-Wl,--wrap=g_source_attach",
                "-Wl,--wrap=g_get_monotonic_time",
            ])
            .arg(source)
            .arg(archive)
            .args(
                std::str::from_utf8(&flags.stdout)
                    .unwrap()
                    .split_whitespace()
            )
            .args(["-lm", "-o"])
            .arg(&library)
            .status()
            .expect("compile comparison fixture")
            .success()
    );
    CString::new(library.as_os_str().as_encoded_bytes()).expect("fixture pathname")
}

fn main() {
    let path = fixture();
    // SAFETY: The fixtures define the loader symbols and own Rust and GLib
    // values across the calls. All returned strings are GLib allocations.
    unsafe {
        let library = dlopen(path.as_ptr(), 2);
        if library.is_null() {
            let error = dlerror();
            assert!(!error.is_null());
            panic!("{}", CStr::from_ptr(error).to_string_lossy());
        }
        let symbol = dlsym(library, c"replay".as_ptr());
        assert!(!symbol.is_null());
        let replay: unsafe extern "C" fn(c_uint, c_int) -> *mut c_char =
            std::mem::transmute(symbol);
        for seed in 0..128 {
            let original = replay(seed, 0);
            let candidate = replay(seed, 1);
            assert!(!original.is_null() && !candidate.is_null());
            assert_eq!(
                CStr::from_ptr(candidate),
                CStr::from_ptr(original),
                "Wayland deadline trace {seed:#x}",
            );
            g_free(original.cast());
            g_free(candidate.cast());
        }
        let symbol = dlsym(library, c"verify_reentry".as_ptr());
        assert!(!symbol.is_null());
        let verify: unsafe extern "C" fn() = std::mem::transmute(symbol);
        verify();
        assert_eq!(dlclose(library), 0);
    }
    println!("128 Wayland frame deadline traces matched Mutter 51.1");
    println!("Rust callbacks preserved nested deadlines and retired live GLib sources");
}

const HEAD: &str = r#"
#define _GNU_SOURCE
#include <glib-object.h>
#include <glib/gstdio.h>
#include <stdarg.h>
#include <stdint.h>
#include <string.h>
#include <sys/timerfd.h>
#include <time.h>
#include <unistd.h>

#define HAVE_TIMERFD 1
#define CLUTTER_PRIORITY_REDRAW (G_PRIORITY_HIGH_IDLE + 20)
enum { CLUTTER_FRAME_RESULT_IDLE, CLUTTER_FRAME_RESULT_PENDING_PRESENTED };
enum { NUM_VIEWS = 3 };
typedef struct { int result; gboolean has_deadline; int64_t deadline; } ClutterFrame;
typedef GObject ClutterStage;
typedef GObject ClutterStageView;
typedef struct { gboolean native; } MetaBackend;
typedef struct { MetaBackend backend; } MetaContext;
typedef struct { GHashTable *frame_callback_sources; } MetaWaylandCompositorPrivate;
typedef struct _MetaWaylandCompositor {
  GObject parent;
  MetaWaylandCompositorPrivate priv;
  MetaContext context;
  void *owner;
} MetaWaylandCompositor;
typedef GObjectClass MetaWaylandCompositorClass;
G_DEFINE_TYPE (MetaWaylandCompositor, fixture_compositor, G_TYPE_OBJECT)
G_DEFINE_AUTOPTR_CLEANUP_FUNC (MetaWaylandCompositor, g_object_unref)
G_DEFINE_AUTOPTR_CLEANUP_FUNC (ClutterStageView, g_object_unref)
static void fixture_compositor_init (MetaWaylandCompositor *compositor) {}
static void fixture_compositor_class_init (MetaWaylandCompositorClass *klass) {}

typedef struct _FixtureView { GObject parent; guint slot; } FixtureView;
typedef GObjectClass FixtureViewClass;
G_DEFINE_TYPE (FixtureView, fixture_view, G_TYPE_OBJECT)
static guint destroy_signal;
static void fixture_view_init (FixtureView *view) {}
static void fixture_view_class_init (FixtureViewClass *klass) {
  destroy_signal = g_signal_new ("destroy", G_TYPE_FROM_CLASS (klass),
                                  G_SIGNAL_RUN_LAST, 0, NULL, NULL, NULL,
                                  G_TYPE_NONE, 0);
}

typedef struct {
  MetaWaylandCompositor *compositor;
  FixtureView *views[NUM_VIEWS];
  guint ids[NUM_VIEWS];
  gulong handlers[NUM_VIEWS];
  GMainContext *context;
  GString *trace;
  gboolean port;
  guint active_view;
  guint emit_count;
  guint attached_count;
  guint finalized_count;
  guint nested;
  gint64 clock;
} Fixture;

static Fixture *active;
static G_GNUC_PRINTF (1, 2) void note (const char *format, ...) {
  va_list args;
  va_start (args, format);
  g_string_append_vprintf (active->trace, format, args);
  va_end (args);
}
static guint slot (ClutterStageView *view) { return ((FixtureView *) view)->slot; }
static MetaContext *meta_wayland_compositor_get_context (MetaWaylandCompositor *compositor) {
  return &compositor->context;
}
static MetaBackend *meta_context_get_backend (MetaContext *context) { return &context->backend; }
static MetaWaylandCompositorPrivate *meta_wayland_compositor_get_instance_private (MetaWaylandCompositor *compositor) {
  return &compositor->priv;
}
static int clutter_frame_get_result (ClutterFrame *frame) { return frame->result; }
static gboolean clutter_frame_get_frame_deadline (ClutterFrame *frame, int64_t *deadline) {
  *deadline = frame->deadline;
  return frame->has_deadline;
}
#define META_IS_BACKEND_NATIVE(backend) ((backend)->native)
gint64 __real_g_get_monotonic_time (void);
gint64 __wrap_g_get_monotonic_time (void) { return active->clock; }

static void clear_barrier_for_stage_view_surfaces (MetaWaylandCompositor *compositor,
                                                   ClutterStageView *view) {
  note ("B%u;", slot (view));
}
static void emit_frame_callbacks_for_stage_view (MetaWaylandCompositor *compositor,
                                                  ClutterStageView *view);

guint __real_g_source_attach (GSource *source, GMainContext *context);
guint __wrap_g_source_attach (GSource *source, GMainContext *context) {
  g_assert_true (context == active->context);
  g_assert_cmpint (g_source_get_priority (source), ==, CLUTTER_PRIORITY_REDRAW);
  g_assert_false (g_source_get_can_recurse (source));
  guint id = __real_g_source_attach (source, context);
  g_assert_cmpuint (id, >, 0);
  guint old_id = active->ids[active->active_view];
  if (old_id)
    g_assert_null (g_main_context_find_source_by_id (context, old_id));
  active->ids[active->active_view] = id;
  active->attached_count++;
  note ("A%u;", active->active_view);
  return id;
}

/* Preserve the timerfd preparation path without arming a kernel timer from the
 * fixture's virtual clock. Dispatch is driven by the actual GLib ready time. */
static int fixture_timerfd_create (int clock_id, int flags) {
  g_assert_cmpint (clock_id, ==, CLOCK_MONOTONIC);
  g_assert_cmpint (flags, ==, TFD_NONBLOCK | TFD_CLOEXEC);
  return -1;
}
#define timerfd_create fixture_timerfd_create
"#;

const PORT: &str = r#"
typedef struct _Gr8FrameSources Gr8FrameSources;
extern Gr8FrameSources *gr8_frame_sources_new (void);
extern void gr8_frame_sources_free (Gr8FrameSources *);
extern void gr8_frame_sources_remove (Gr8FrameSources *, ClutterStageView *, GSource *);
extern void gr8_frame_sources_update (Gr8FrameSources *, MetaWaylandCompositor *, ClutterStageView *,
                                      gboolean, gboolean, int64_t,
                                      GSource *(*create) (MetaWaylandCompositor *, ClutterStageView *, gulong *),
                                      void (*emit) (MetaWaylandCompositor *, ClutterStageView *));
extern void gr8_frame_sources_dispatch (GSource *, MetaWaylandCompositor *, ClutterStageView *,
                                        void (*emit) (MetaWaylandCompositor *, ClutterStageView *));

static void port_view_destroyed (ClutterStageView *view, GSource *base) {
  FrameCallbackSource *source = (FrameCallbackSource *) base;
  gr8_frame_sources_remove (source->compositor->owner, view, base);
}

static gboolean port_dispatch (GSource *base, GSourceFunc callback, gpointer data) {
  FrameCallbackSource *source = (FrameCallbackSource *) base;
  g_autoptr (MetaWaylandCompositor) compositor = g_object_ref (source->compositor);
  g_autoptr (ClutterStageView) view = g_object_ref (source->stage_view);
  gr8_frame_sources_dispatch (base, compositor, view, emit_frame_callbacks_for_stage_view);
  return G_SOURCE_CONTINUE;
}

static void port_finalize (GSource *source) {
  active->finalized_count++;
}

static GSourceFuncs port_source_funcs = {
  .prepare = frame_callback_source_prepare,
  .dispatch = port_dispatch,
  .finalize = port_finalize,
};

static GSource *port_source_new (MetaWaylandCompositor *compositor, ClutterStageView *view,
                                 gulong *destroy_handler) {
  GSource *base = g_source_new (&port_source_funcs, sizeof (FrameCallbackSource));
  FrameCallbackSource *source = (FrameCallbackSource *) base;
  source->compositor = compositor;
  source->stage_view = view;
  source->tfd = -1;
  g_source_set_priority (base, CLUTTER_PRIORITY_REDRAW);
  g_source_set_can_recurse (base, FALSE);
  *destroy_handler = g_signal_connect (view, "destroy", G_CALLBACK (port_view_destroyed), base);
  active->handlers[slot (view)] = *destroy_handler;
  return base;
}

static void init_port (MetaWaylandCompositor *compositor) {
  compositor->owner = gr8_frame_sources_new ();
}

static void after_update_port (MetaWaylandCompositor *compositor, ClutterStageView *view,
                                ClutterFrame *frame) {
  int64_t deadline = 0;
  clear_barrier_for_stage_view_surfaces (compositor, view);
  gboolean has_candidate = clutter_frame_get_result (frame) != CLUTTER_FRAME_RESULT_PENDING_PRESENTED &&
                           clutter_frame_get_frame_deadline (frame, &deadline);
  gr8_frame_sources_update (compositor->owner, compositor, view, compositor->context.backend.native,
                             has_candidate, deadline, port_source_new,
                             emit_frame_callbacks_for_stage_view);
}

static void clear_port (MetaWaylandCompositor *compositor) {
  gr8_frame_sources_free (g_steal_pointer (&compositor->owner));
}
"#;

const DRIVER: &str = r#"
static void setup (gboolean port) {
  g_assert_null (active);
  gint64 now = __real_g_get_monotonic_time ();
  active = g_new0 (Fixture, 1);
  active->port = port;
  active->clock = now + INT64_C (1000000000);
  active->trace = g_string_new (NULL);
  active->context = g_main_context_new ();
  g_main_context_push_thread_default (active->context);
  active->compositor = g_object_new (fixture_compositor_get_type (), NULL);
  if (port)
    init_port (active->compositor);
  else
    active->compositor->priv.frame_callback_sources =
      g_hash_table_new_full (NULL, NULL, NULL, (GDestroyNotify) g_source_destroy);
}

static FixtureView *view_at (guint index) {
  FixtureView *view = active->views[index];
  if (!view) {
    view = g_object_new (fixture_view_get_type (), NULL);
    view->slot = index;
    active->views[index] = view;
  }
  return view;
}

static GSource *source_at (guint index) {
  guint id = active->ids[index];
  return id ? g_main_context_find_source_by_id (active->context, id) : NULL;
}

static void update (guint index, gboolean native, gboolean pending,
                    gboolean has_deadline, gint64 until) {
  ClutterFrame frame = {
    .result = pending ? CLUTTER_FRAME_RESULT_PENDING_PRESENTED : CLUTTER_FRAME_RESULT_IDLE,
    .has_deadline = has_deadline,
    .deadline = active->clock + until,
  };
  guint was_view = active->active_view;
  active->active_view = index;
  active->compositor->context.backend.native = native;
  ClutterStageView *view = G_OBJECT (view_at (index));
  if (active->port)
    after_update_port (active->compositor, view, &frame);
  else
    on_after_update (NULL, view, &frame, active->compositor);
  active->active_view = was_view;
}

static void assert_detached (guint index) {
  if (active->handlers[index])
    g_assert_false (g_signal_handler_is_connected (active->views[index], active->handlers[index]));
  active->handlers[index] = 0;
}

static void retire (guint index) {
  if (active->views[index]) {
    g_signal_emit (active->views[index], destroy_signal, 0);
    g_assert_null (source_at (index));
    assert_detached (index);
    g_clear_object (&active->views[index]);
    note ("X%u;", index);
  }
}

static void dispatch (guint index) {
  GSource *source = source_at (index);
  if (!source)
    return;
  guint before = active->emit_count;
  g_source_set_ready_time (source, 0);
  g_assert_true (g_main_context_iteration (active->context, FALSE));
  g_assert_cmpuint (active->emit_count, ==, before + 1);
}

static void emit_frame_callbacks_for_stage_view (MetaWaylandCompositor *compositor,
                                                  ClutterStageView *view) {
  guint index = slot (view);
  active->emit_count++;
  note ("E%u;", index);
  if (active->nested == 1) {
    active->nested = 0;
    update (index, TRUE, FALSE, TRUE, 37);
  } else if (active->nested == 2) {
    active->nested = 0;
    retire (index);
    update (index, TRUE, FALSE, TRUE, 71);
  }
}

static void snapshot (void) {
  for (guint i = 0; i < NUM_VIEWS; i++) {
    GSource *source = source_at (i);
    if (!source) {
      note ("-;");
      continue;
    }
    gint64 time = g_source_get_ready_time (source);
    if (time == -1)
      note ("I;");
    else
      note ("D%" G_GINT64_FORMAT ";", time - active->clock);
  }
  note ("\n");
}

static char *finish (void) {
  if (active->port)
    clear_port (active->compositor);
  else
    g_clear_pointer (&active->compositor->priv.frame_callback_sources, g_hash_table_destroy);
  for (guint i = 0; i < NUM_VIEWS; i++) {
    g_assert_null (source_at (i));
    assert_detached (i);
    g_clear_object (&active->views[i]);
  }
  g_assert_false (g_main_context_iteration (active->context, FALSE));
  if (active->port)
    g_assert_cmpuint (active->finalized_count, ==, active->attached_count);
  g_main_context_pop_thread_default (active->context);
  g_main_context_unref (active->context);
  g_object_unref (active->compositor);
  char *result = g_string_free (active->trace, FALSE);
  g_clear_pointer (&active, g_free);
  return result;
}

char *replay (guint seed, gboolean port) {
  setup (port);
  update (0, FALSE, FALSE, FALSE, 0);
  snapshot ();
  update (0, TRUE, FALSE, TRUE, 39);
  snapshot ();
  update (0, TRUE, FALSE, TRUE, 22);
  snapshot ();
  update (1, TRUE, FALSE, TRUE, 0);
  snapshot ();
  update (1, TRUE, FALSE, TRUE, -1);
  snapshot ();
  update (0, TRUE, TRUE, TRUE, 17);
  snapshot ();
  update (0, TRUE, FALSE, FALSE, 0);
  snapshot ();
  dispatch (1);
  snapshot ();
  retire (1);
  snapshot ();
  update (1, TRUE, FALSE, TRUE, 81);
  snapshot ();
  for (guint i = 0; i < 80; i++) {
    seed = seed * 1664525u + 1013904223u;
    guint index = (seed >> 8) % NUM_VIEWS;
    switch ((seed >> 16) % 8) {
    case 0:
      retire (index);
      break;
    case 1:
      dispatch (index);
      break;
    default:
      update (index, !(seed & 1), seed & 2, seed & 4, ((gint64) (seed >> 20) % 33) - 7);
      break;
    }
    snapshot ();
  }
  return finish ();
}

void verify_reentry (void) {
  setup (TRUE);
  update (0, TRUE, FALSE, TRUE, 99);
  active->nested = 1;
  dispatch (0);
  GSource *source = source_at (0);
  g_assert_nonnull (source);
  g_assert_cmpint (g_source_get_ready_time (source), ==, active->clock + 37);

  active->nested = 2;
  guint old_id = active->ids[0];
  dispatch (0);
  g_assert_null (g_main_context_find_source_by_id (active->context, old_id));
  g_assert_cmpuint (active->ids[0], !=, old_id);
  source = source_at (0);
  g_assert_nonnull (source);
  g_assert_cmpint (g_source_get_ready_time (source), ==, active->clock + 71);
  g_source_set_ready_time (source, 0);
  g_assert_true (g_main_context_pending (active->context));
  g_free (finish ());
}
"#;
