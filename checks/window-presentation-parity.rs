// SPDX-License-Identifier: GPL-2.0-or-later

//! Compare the exact Mutter 51.1 compositor publication branches.

use std::ffi::{CStr, CString, c_char, c_int, c_uint, c_void};
use std::fs;
use std::path::Path;
use std::process::Command;

const REFERENCE: &str = "9134e3a5869ce232bf95b77519005865747ba603:src/core/window.c";
const STEPS: usize = 24;

#[derive(Clone, Copy)]
#[repr(C)]
struct Operation {
    action: c_uint,
    pending: c_int,
    buffer: c_int,
    tied: c_int,
    replacement: c_int,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
struct Observation {
    trace: u64,
    pending: c_int,
    visible: c_int,
}

// SAFETY: Linux dynamic loader functions.
unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlclose(handle: *mut c_void) -> c_int;
}

fn section<'a>(source: &'a str, header: &str, end: &str) -> &'a str {
    let tail = &source[source.find(header).expect("find pinned presentation block")..];
    &tail[..tail.find(end).expect("find presentation block end")]
}

fn reference_wrappers(source: &str) -> String {
    let show = section(
        source,
        "  if (!window->visible_to_compositor && window_has_buffer (window))",
        "\n\n  /* We don't want to worry",
    );
    let hide = section(
        &source[source.find("\nmeta_window_hide (").unwrap()..],
        "  if (window->visible_to_compositor)",
        "\n\n  did_hide",
    );
    let destroy = section(
        &source[source.find("\nmeta_window_unmanage (").unwrap()..],
        "  if (window->visible_to_compositor)",
        "\n\n  meta_compositor_remove_window",
    );
    format!(
        "static void reference_show (MetaWindow *window) {{\n{show}\n}}\n\
         static void reference_hide (MetaWindow *window) {{\n{hide}\n}}\n\
         static void reference_destroy (MetaWindow *window) {{\n{destroy}\n}}\n"
    )
}

fn compare_library() -> CString {
    let output = Command::new("git")
        .args(["show", REFERENCE])
        .output()
        .expect("read pinned source");
    assert!(output.status.success());
    let original = String::from_utf8(output.stdout).expect("reference source UTF-8");
    let port = fs::read_to_string("mutter/src/core/window.c").expect("read Rust-backed wrappers");
    let wrappers = section(
        &port,
        "\nstatic void\nwindow_apply_presentation (",
        "\ngboolean\nmeta_window_is_showing_for_first_time (",
    );
    let visibility_declarations = section(
        &port,
        "\ntypedef enum\n{\n  GR8_VISIBILITY_DESKTOP_STATE,",
        "\nvoid gr8_window_presentation_init (",
    );
    fn showing(source: &str) -> &str {
        section(
            source,
            "\ngboolean\nmeta_window_showing_on_its_workspace (",
            "\nstatic gboolean\nwindow_has_buffer (",
        )
    }
    fn showable(source: &str) -> &str {
        section(
            source,
            "\nstatic gboolean\nmeta_window_is_showable (",
            "\n/**\n * meta_window_should_show_on_workspace:",
        )
    }
    let reference_showing = showing(&original).replace(
        "meta_window_showing_on_its_workspace",
        "reference_showing_on_workspace",
    );
    let reference_showable =
        showable(&original).replace("meta_window_is_showable", "reference_can_show");
    let visibility_adapter = section(
        &port,
        "\nstatic guint\nwindow_observe_visibility (",
        "\ngboolean\nmeta_window_showing_on_its_workspace (",
    );
    let candidate_showing = showing(&port);
    let candidate_showable = showable(&port);
    let constructor = section(
        &original,
        "  /* Must add window to stack before doing move/resize",
        "\n}\n\nstatic gboolean\nmeta_window_initable_init (",
    );
    let construction_adapter = section(
        &port,
        "\ntypedef enum\n{\n  GR8_CONSTRUCT_IS_STACKABLE,",
        "\nstatic void\nfinish_window_construction (",
    );
    let display = Command::new("git")
        .args(["show", "9134e3a58:src/core/display.c"])
        .output()
        .expect("read pinned display source");
    assert!(display.status.success());
    let display = String::from_utf8(display.stdout).expect("reference display UTF-8");
    let created = section(
        &display,
        "\nvoid\nmeta_display_notify_window_created (",
        "\n/**\n * meta_display_is_grabbed:",
    )
    .replace(
        "void\nmeta_display_notify_window_created",
        "static void\nreference_created",
    );
    let port_display =
        fs::read_to_string("mutter/src/core/display.c").expect("read GR8 creation adapter");
    let creation_adapter = section(
        &port_display,
        "\ntypedef struct\n{\n  MetaDisplay *display;\n  MetaWindow *window;\n} Gr8WindowCreation;",
        "\nvoid\nmeta_display_notify_window_created (",
    );
    let directory = Path::new("build/window-presentation-parity");
    fs::create_dir_all(directory).expect("create fixture directory");
    let fixture = directory.join("fixture.c");
    let library = directory.join("fixture.so");
    fs::write(
        &fixture,
        format!(
            "{HEADER}{}{wrappers}{visibility_declarations}
{reference_showing}{reference_showable}{visibility_adapter}
{candidate_showing}{candidate_showable}{DRIVER}{CONSTRUCTION_HEADER}
static void reference_construct (MetaWindow *window, MetaDisplay *display) {{\n{constructor}\n}}
{construction_adapter}{created}{creation_adapter}{CONSTRUCTION_DRIVER}",
            reference_wrappers(&original)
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
            .expect("compile window presentation fixture")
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
    type Probe = unsafe extern "C" fn(c_int, *const Operation, c_uint, *mut Observation);
    type Visibility = unsafe extern "C" fn(c_int, c_uint, c_int) -> u64;
    type Construction = unsafe extern "C" fn(c_int, c_uint) -> u64;
    type Check = unsafe extern "C" fn();
    // SAFETY: The fixture implements these exact function signatures.
    let (probe, lifetime, superseded, visibility) = unsafe {
        (
            std::mem::transmute::<*mut c_void, Probe>(load(c"run_presentation_fixture")),
            std::mem::transmute::<*mut c_void, Check>(load(c"check_presentation_lifetimes")),
            std::mem::transmute::<*mut c_void, Check>(load(c"check_replaced_visibility")),
            std::mem::transmute::<*mut c_void, Visibility>(load(c"run_visibility_policy")),
        )
    };
    let run = |original, operations: &[Operation]| {
        let mut output = vec![Observation::default(); operations.len()];
        // SAFETY: Both slices remain live and contain the declared length.
        unsafe {
            probe(
                original,
                operations.as_ptr(),
                operations.len() as c_uint,
                output.as_mut_ptr(),
            )
        };
        output
    };
    let mut random = 0xc98e_6918_b872_e369u64;
    let mut step = |bound: u64| {
        random ^= random << 13;
        random ^= random >> 7;
        random ^= random << 17;
        (random % bound) as c_int
    };
    const CASES: usize = 512;
    for sequence in 0..CASES {
        let operations: [Operation; STEPS] = std::array::from_fn(|_| Operation {
            action: step(3) as c_uint,
            pending: step(6) - 1,
            buffer: step(2),
            tied: step(2),
            replacement: -1,
        });
        assert_eq!(
            run(0, &operations),
            run(1, &operations),
            "presentation sequence {sequence}"
        );
    }

    let replace_in_show = Operation {
        action: 0,
        pending: 0,
        buffer: 1,
        tied: 0,
        replacement: 3,
    };
    let hide = Operation {
        action: 1,
        pending: -1,
        replacement: -1,
        ..replace_in_show
    };
    let reference = run(1, &[replace_in_show, hide]);
    let candidate = run(0, &[replace_in_show, hide]);
    assert_eq!(reference[0].trace, candidate[0].trace);
    assert_eq!(reference[0].pending, 4);
    assert_eq!(candidate[0].pending, 3);
    assert_ne!(reference[1].trace, candidate[1].trace);
    assert_eq!(candidate[1].pending, 4);
    // SAFETY: The fixtures create and release all of their GObjects.
    unsafe {
        superseded();
        lifetime();
    }
    for protocol in 0..2 {
        for flags in 0..2048 {
            // SAFETY: The fixture owns all of the native observations.
            unsafe {
                assert_eq!(
                    visibility(0, flags, protocol),
                    visibility(1, flags, protocol),
                    "protocol {protocol}, flags {flags:#x}"
                );
            }
        }
    }
    // SAFETY: The fixture owns both window constructions and returns a trace.
    unsafe {
        let construction =
            std::mem::transmute::<*mut c_void, Construction>(load(c"run_construction"));
        for flags in 0..256 {
            assert_eq!(
                construction(0, flags),
                construction(1, flags),
                "construction flags {flags:#x}"
            );
        }
    }
    // SAFETY: No fixture functions will be called after this point.
    assert_eq!(unsafe { dlclose(library) }, 0);
    println!("{CASES} sequences of {STEPS} window presentation operations matched Mutter 51.1");
    println!("Current visibility and pending effect survived synchronous replacement");
    println!("Window, compositor and actor survived their native effect callback");
    println!("4096 workspace visibility and protocol readiness traces matched Mutter 51.1");
    println!("256 window construction and creation-signal traces matched Mutter 51.1");
}

const HEADER: &str = r#"
#include <glib-object.h>
#define HAVE_XWAYLAND 1
typedef GObject MetaCompositor;
typedef enum {
  META_COMP_EFFECT_CREATE, META_COMP_EFFECT_UNMINIMIZE, META_COMP_EFFECT_DESTROY,
  META_COMP_EFFECT_MINIMIZE, META_COMP_EFFECT_NONE
} MetaCompEffect;
typedef enum { GR8_PRESENT_SHOW, GR8_PRESENT_HIDE, GR8_PRESENT_DESTROY } Gr8PresentationAction;
typedef struct { guint64 storage[3]; } Gr8WindowPresentation;
typedef struct {
  Gr8WindowPresentation presentation;
  guint mapped_inhibit_count, mapped_inhibition;
} MetaWindowPrivate;
typedef enum { META_WINDOW_CLIENT_TYPE_WAYLAND, META_WINDOW_CLIENT_TYPE_X11 } MetaWindowClientType;
typedef struct { gboolean showing_desktop; } MetaWorkspace;
typedef struct _MetaWindow MetaWindow;
typedef struct {
  MetaCompositor *compositor;
  MetaWindow *stack, *stack_tracker;
  gboolean display_opening;
} MetaDisplay;
typedef struct {
  MetaWindow *window;
  MetaCompositor *compositor;
  GObject *actor;
  gboolean window_finalized, compositor_finalized, actor_finalized;
} Owners;
struct _MetaWindow {
  GObject parent;
  MetaWindowPrivate priv;
  MetaDisplay *display;
  GObject *actor;
  gboolean original, visible_to_compositor, buffer, tied, replace_before;
  gboolean minimized, has_workspace, desktop_role, ancestor_desktop, ancestor_minimized;
  gboolean postponed, decorated, frame;
  MetaWindowClientType client_type;
  MetaWorkspace workspace;
  int pending_compositor_effect, replacement;
  guint64 trace;
  guint applied;
  Owners *release;
  gboolean stackable, override_redirect, initially_iconic, constructing, known_to_compositor;
  gboolean wm_state_demands_attention;
  int layer;
  guint construction_flags;
  guint64 construction_trace;
};
typedef GObjectClass MetaWindowClass;
G_DEFINE_TYPE (MetaWindow, meta_window, G_TYPE_OBJECT)
G_DEFINE_AUTOPTR_CLEANUP_FUNC (MetaWindow, g_object_unref)
G_DEFINE_AUTOPTR_CLEANUP_FUNC (MetaCompositor, g_object_unref)
static void meta_window_class_init (MetaWindowClass *klass) { (void) klass; }
static void meta_window_init (MetaWindow *window) { (void) window; }

typedef struct { guint action; int pending, buffer, tied, replacement; } Operation;
typedef struct { guint64 trace; int pending; gboolean visible; } Observation;

void gr8_window_presentation_init (Gr8WindowPresentation *);
gboolean gr8_window_presentation_visible (const Gr8WindowPresentation *);
int gr8_window_presentation_pending (const Gr8WindowPresentation *);
void gr8_window_presentation_set_pending (const Gr8WindowPresentation *, int);
void gr8_window_presentation_publish (const Gr8WindowPresentation *, MetaWindow *, guint,
                                      gboolean (*) (MetaWindow *), gboolean (*) (MetaWindow *),
                                      void (*) (MetaWindow *, gboolean, int));

static void window_publish_to_compositor (MetaWindow *, Gr8PresentationAction);
#define meta_window_get_instance_private(window) (&(window)->priv)
#define gr8_window_mapped_inhibition_blocked(state) (*(state) > 0)
#define meta_topic(topic, ...) record (window, 0xf0)
static GObject *meta_window_get_compositor_private (MetaWindow *window) { return window->actor; }
static gboolean visible (MetaWindow *window) {
  return window->original ? window->visible_to_compositor : gr8_window_presentation_visible (&window->priv.presentation);
}
static int pending (MetaWindow *window) {
  return window->original ? window->pending_compositor_effect : gr8_window_presentation_pending (&window->priv.presentation);
}
static void set_pending (MetaWindow *window, int effect) {
  if (window->original)
    window->pending_compositor_effect = effect;
  else
    gr8_window_presentation_set_pending (&window->priv.presentation, effect);
}
static void record (MetaWindow *window, guint event) {
  window->trace = (window->trace << 8) | event | (visible (window) ? 8 : 0) | pending (window);
}
static gboolean window_has_buffer (MetaWindow *window) {
  record (window, 0x10);
  return window->buffer;
}
static gboolean is_desktop_or_dock_foreach (MetaWindow *window, void *data) {
  gboolean *desktop = data;
  *desktop |= window->desktop_role;
  return !window->desktop_role;
}
static void meta_window_foreach_ancestor (MetaWindow *window,
                                         gboolean (*visit) (MetaWindow *, void *),
                                         void *data) {
  MetaWindow ancestor = { .desktop_role = window->ancestor_desktop };
  record (window, 0xa0);
  visit (&ancestor, data);
}
static MetaWorkspace *meta_window_get_workspace (MetaWindow *window) {
  record (window, 0xb0);
  return window->has_workspace ? &window->workspace : NULL;
}
static gboolean ancestor_is_minimized (MetaWindow *window) {
  record (window, 0xc0);
  return window->ancestor_minimized;
}
static gboolean should_show_be_postponed (MetaWindow *window) {
  record (window, 0xd0);
  return window->postponed;
}
static gboolean meta_window_x11_is_ssd (MetaWindow *window) {
  record (window, 0xe0);
  return window->frame;
}
static gboolean meta_window_is_tied_to_drag (MetaWindow *window) {
  record (window, 0x20);
  if (window->replace_before) {
    window->replace_before = FALSE;
    window_publish_to_compositor (window, GR8_PRESENT_HIDE);
  }
  return window->tied;
}
static void emit_effect (MetaWindow *window, guint code, MetaCompEffect effect) {
  record (window, code + effect * 0x10);
  window->applied++;
  if (window->replacement >= 0)
    set_pending (window, window->replacement);
  if (window->release) {
    Owners *owners = window->release;
    g_clear_object (&owners->window);
    g_clear_object (&owners->compositor);
    g_clear_object (&owners->actor);
    g_assert_false (owners->window_finalized);
    g_assert_false (owners->compositor_finalized);
    g_assert_false (owners->actor_finalized);
  }
}
static void meta_compositor_show_window (MetaCompositor *compositor, MetaWindow *window,
                                         MetaCompEffect effect) {
  g_assert_true (compositor == window->display->compositor);
  emit_effect (window, 0x30, effect);
}
static void meta_compositor_hide_window (MetaCompositor *compositor, MetaWindow *window,
                                         MetaCompEffect effect) {
  g_assert_true (compositor == window->display->compositor);
  emit_effect (window, 0x80, effect);
}
"#;

const DRIVER: &str = r#"
static MetaWindow *new_window (MetaDisplay *display, GObject *actor, gboolean original) {
  MetaWindow *window = g_object_new (meta_window_get_type (), NULL);
  window->display = display;
  window->actor = actor;
  window->original = original;
  window->replacement = -1;
  gr8_window_presentation_init (&window->priv.presentation);
  set_pending (window, META_COMP_EFFECT_NONE);
  return window;
}

guint64 run_visibility_policy (gboolean original, guint flags, MetaWindowClientType protocol) {
  g_autoptr (MetaWindow) window = new_window (NULL, NULL, original);
  gboolean showing, showable;
  window->minimized = !!(flags & (1u << 0));
  window->priv.mapped_inhibit_count = !!(flags & (1u << 1));
  window->priv.mapped_inhibition = window->priv.mapped_inhibit_count;
  window->desktop_role = !!(flags & (1u << 2));
  window->ancestor_desktop = !!(flags & (1u << 3));
  window->has_workspace = !!(flags & (1u << 4));
  window->workspace.showing_desktop = !!(flags & (1u << 5));
  window->ancestor_minimized = !!(flags & (1u << 6));
  window->postponed = !!(flags & (1u << 7));
  window->buffer = !!(flags & (1u << 8));
  window->decorated = !!(flags & (1u << 9));
  window->frame = !!(flags & (1u << 10));
  window->client_type = protocol;
  if (original) {
    showing = reference_showing_on_workspace (window);
    showable = reference_can_show (window);
  } else {
    showing = meta_window_showing_on_its_workspace (window);
    showable = meta_window_is_showable (window);
  }
  return window->trace | ((guint64) showing << 63) | ((guint64) showable << 62);
}

void run_presentation_fixture (gboolean original, const Operation *operations, guint len,
                                Observation *observations) {
  g_autoptr (MetaCompositor) compositor = g_object_new (G_TYPE_OBJECT, NULL);
  g_autoptr (GObject) actor = g_object_new (G_TYPE_OBJECT, NULL);
  MetaDisplay display = { .compositor = compositor };
  g_autoptr (MetaWindow) window = new_window (&display, actor, original);
  for (guint i = 0; i < len; i++) {
    const Operation *operation = &operations[i];
    window->trace = 0;
    window->buffer = operation->buffer;
    window->tied = operation->tied;
    window->replacement = operation->replacement;
    if (operation->pending >= 0)
      set_pending (window, operation->pending);
    if (!original) {
      window_publish_to_compositor (window, operation->action);
    } else {
      switch (operation->action) {
        case GR8_PRESENT_SHOW: reference_show (window); break;
        case GR8_PRESENT_HIDE: reference_hide (window); break;
        case GR8_PRESENT_DESTROY: reference_destroy (window); break;
        default: g_assert_not_reached ();
      }
    }
    observations[i] = (Observation) { window->trace, pending (window), visible (window) };
  }
}

static void finalized (gpointer data, GObject *object) {
  (void) object;
  *(gboolean *) data = TRUE;
}

void check_presentation_lifetimes (void) {
  Owners owners = { 0 };
  owners.actor = g_object_new (G_TYPE_OBJECT, NULL);
  owners.compositor = g_object_new (G_TYPE_OBJECT, NULL);
  MetaDisplay display = { .compositor = owners.compositor };
  owners.window = new_window (&display, owners.actor, FALSE);
  owners.window->buffer = TRUE;
  owners.window->release = &owners;
  g_object_weak_ref (owners.actor, finalized, &owners.actor_finalized);
  g_object_weak_ref (G_OBJECT (owners.compositor), finalized, &owners.compositor_finalized);
  g_object_weak_ref (G_OBJECT (owners.window), finalized, &owners.window_finalized);
  window_publish_to_compositor (owners.window, GR8_PRESENT_SHOW);
  g_assert_true (owners.window_finalized);
  g_assert_true (owners.compositor_finalized);
  g_assert_true (owners.actor_finalized);
}

void check_replaced_visibility (void) {
  g_autoptr (MetaCompositor) compositor = g_object_new (G_TYPE_OBJECT, NULL);
  g_autoptr (GObject) actor = g_object_new (G_TYPE_OBJECT, NULL);
  MetaDisplay display = { .compositor = compositor };
  g_autoptr (MetaWindow) window = new_window (&display, actor, FALSE);
  window->buffer = TRUE;
  window->replace_before = TRUE;
  window_publish_to_compositor (window, GR8_PRESENT_SHOW);
  g_assert_false (visible (window));
  g_assert_cmpuint (window->applied, ==, 1);
}
"#;

const CONSTRUCTION_HEADER: &str = r#"
#define META_LAYER_OVERRIDE_REDIRECT 3
#define META_QUEUE_CALC_SHOWING 1
#define WINDOW_CREATED 0
#define COGL_TRACE_BEGIN_SCOPED(scope, name) ((void) 0)
static const guint display_signals[] = {7};

gboolean gr8_window_presentation_registered (const Gr8WindowPresentation *);

static void construction_record (MetaWindow *window, guint effect) {
  window->construction_trace =
    (window->construction_trace ^ effect) * G_GUINT64_CONSTANT (1099511628211);
}
static gboolean construction_registered (MetaWindow *window) {
  return window->original ? window->known_to_compositor :
    gr8_window_presentation_registered (&window->priv.presentation);
}
static gboolean meta_window_is_stackable (MetaWindow *window) {
  construction_record (window, 1);
  return window->stackable;
}
static void meta_stack_add (MetaWindow *stack, MetaWindow *window) {
  g_assert_true (stack == window);
  construction_record (window, 2);
  if (window->construction_flags & 16)
    window->override_redirect = TRUE;
}
static void set_wm_state (MetaWindow *window) { construction_record (window, 3); }
static void set_net_wm_state (MetaWindow *window) { construction_record (window, 4); }
static void meta_compositor_add_window (MetaCompositor *compositor, MetaWindow *window) {
  g_assert_true (compositor == window->display->compositor);
  g_assert_false (construction_registered (window));
  construction_record (window, 5);
}
static void meta_stack_thaw (MetaWindow *window) {
  g_assert_true (construction_registered (window));
  construction_record (window, 6);
}
static void meta_stack_tracker_queue_sync_stack (MetaWindow *window) { construction_record (window, 7); }
static void maybe_leave_show_desktop_mode (MetaWindow *window) { construction_record (window, 8); }
static void meta_window_queue (MetaWindow *window, int reason) {
  g_assert_cmpint (reason, ==, META_QUEUE_CALC_SHOWING);
  construction_record (window, 9);
  if (window->construction_flags & 32)
    window->initially_iconic = TRUE;
}
static gboolean queue_calc_showing_func (MetaWindow *window, gpointer data) {
  g_assert_null (data);
  construction_record (window, 10);
  return TRUE;
}
static void meta_window_foreach_transient (MetaWindow *window,
                                           gboolean (*visit) (MetaWindow *, gpointer),
                                           gpointer data) {
  visit (window, data);
}
static void unminimize_window_and_all_transient_parents (MetaWindow *window) {
  construction_record (window, 11);
}
static void probe_created (MetaDisplay *display, guint signal, guint detail, MetaWindow *window) {
  g_assert_true (display == window->display);
  g_assert_cmpuint (signal, ==, display_signals[WINDOW_CREATED]);
  g_assert_cmpuint (detail, ==, 0);
  g_assert_false (window->constructing);
  g_assert_true (construction_registered (window));
  construction_record (window, 12);
  if (window->construction_flags & 64)
    window->wm_state_demands_attention = !window->wm_state_demands_attention;
}
static void probe_attention (MetaDisplay *display, const char *name, MetaWindow *window) {
  g_assert_true (display == window->display);
  g_assert_cmpstr (name, ==, "window-demands-attention");
  construction_record (window, 13);
}
#define g_signal_emit(display, signal, detail, window) probe_created (display, signal, detail, window)
#define g_signal_emit_by_name(display, name, window) probe_attention (display, name, window)
"#;

const CONSTRUCTION_DRIVER: &str = r#"
guint64 run_construction (gboolean original, guint flags) {
  MetaDisplay display = { .display_opening = !!(flags & 4) };
  g_autoptr (MetaWindow) window = new_window (&display, NULL, original);
  display.stack = display.stack_tracker = window;
  window->stackable = !!(flags & 1);
  window->override_redirect = !!(flags & 2);
  window->initially_iconic = !!(flags & 8);
  window->wm_state_demands_attention = !!(flags & 128);
  window->constructing = TRUE;
  window->construction_flags = flags;
  if (original) {
    reference_construct (window, &display);
    reference_created (&display, window);
  } else {
    Gr8Construction construction = { window, &display };
    Gr8WindowCreation creation = { &display, window };
    gr8_window_finish_construction (&window->priv.presentation, &construction,
                                    apply_window_construction);
    gr8_window_publish_creation (&creation, emit_window_created, emit_creation_attention);
  }
  construction_record (window, window->layer);
  return window->construction_trace;
}
"#;
