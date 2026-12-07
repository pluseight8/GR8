// SPDX-License-Identifier: GPL-2.0-or-later

//! Compare the archived teardown and production adapter with recorded effects.

#[path = "../mutter/src/core/window-unmanage.rs"]
mod unmanage;

use std::{
    ffi::{CString, c_char, c_int, c_uint, c_void},
    fs, mem,
    path::Path,
    process::Command,
};

const CASES: c_uint = 1 << 16;
const REENTER_SIGNAL: c_uint = 1 << 16;
const SWITCH_WORKSPACE: c_uint = 1 << 17;
const REENTER_DIAGNOSTIC: c_uint = 1 << 18;
const ATTACHED_CHILDREN: c_uint = 1 << 19;
const CLOSE_SIBLING: c_uint = 1 << 20;

#[derive(Debug, PartialEq, Eq)]
#[repr(C)]
struct Trace {
    len: c_uint,
    events: [c_uint; 128],
}

impl Trace {
    fn new() -> Self {
        Self {
            len: 0,
            events: [0; 128],
        }
    }
}

// SAFETY: Linux loader APIs with a live local fixture and C strings.
#[link(name = "dl")]
unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(library: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlclose(library: *mut c_void) -> c_int;
}

fn extract(source: &str) -> String {
    let start = "static gboolean\ndetach_foreach_func (";
    let (_, source) = source.split_once(start).expect("teardown start");
    let (source, _) = source
        .split_once("static void\nset_wm_state (")
        .expect("teardown end");
    format!("{start}{source}")
}

fn fixture() -> CString {
    let archive = Command::new("git")
        .args(["show", "9134e3a58:src/core/window.c"])
        .output()
        .expect("read pinned Mutter sources");
    assert!(archive.status.success());
    let reference = extract(&String::from_utf8(archive.stdout).unwrap())
        .replace("meta_window_unmanage", "archived_unmanage")
        .replace("detach_foreach_func", "archived_detach");
    let port = extract(&fs::read_to_string("mutter/src/core/window.c").unwrap());
    let directory = Path::new("build/window-unmanage-parity");
    fs::create_dir_all(directory).unwrap();
    let source = directory.join("fixture.c");
    let library = directory.join("fixture.so");
    fs::write(&source, format!("{HEADER}{reference}{port}{DRIVER}")).unwrap();
    let pkg = Command::new("pkg-config")
        .args(["--cflags", "--libs", "glib-2.0"])
        .output()
        .unwrap();
    assert!(pkg.status.success());
    assert!(
        Command::new(std::env::var_os("CC").unwrap_or_else(|| "cc".into()))
            .args(["-std=c17", "-shared", "-fPIC"])
            .args(["-DHAVE_XWAYLAND=1", "-Wl,-z,defs"])
            .arg(source)
            .args(std::str::from_utf8(&pkg.stdout).unwrap().split_whitespace())
            .arg("-o")
            .arg(&library)
            .status()
            .unwrap()
            .success()
    );
    CString::new(library.as_os_str().as_encoded_bytes()).unwrap()
}

fn main() {
    let path = fixture();
    // SAFETY: The fixture defines this runner and executes the Rust driver
    // synchronously with a matching callback and writable trace.
    unsafe {
        let library = dlopen(path.as_ptr(), 2);
        assert!(!library.is_null());
        let symbol = dlsym(library, c"run_unmanage".as_ptr());
        assert!(!symbol.is_null());
        let run: unsafe extern "C" fn(c_uint, c_int, *const c_void, *mut Trace) =
            mem::transmute(symbol);
        let drive = unmanage::gr8_window_unmanage as *const c_void;
        let observed = |flags, reference| {
            let mut trace = Trace::new();
            run(flags, reference, drive, &mut trace);
            assert_ne!(trace.len, 0);
            assert_eq!(trace.events[trace.len as usize - 1], 31);
            trace
        };
        for flags in 0..CASES {
            assert_eq!(observed(flags, 1), observed(flags, 0), "flags {flags:#x}");
        }
        let focused = 1 << 5;
        assert_eq!(
            observed(focused | SWITCH_WORKSPACE, 1),
            observed(focused | SWITCH_WORKSPACE, 0)
        );
        for reenter in [REENTER_SIGNAL, REENTER_DIAGNOSTIC] {
            assert_eq!(observed(CASES - 1, 1), observed((CASES - 1) | reenter, 0));
        }
        let children = ATTACHED_CHILDREN | 1;
        let read_releases = |trace: Trace| {
            trace.events[..trace.len as usize]
                .iter()
                .copied()
                .filter(|event| *event & 0xff == 31)
                .map(|event| event >> 8)
                .collect::<Vec<_>>()
        };
        assert_eq!(observed(children, 1), observed(children, 0));
        assert_eq!(read_releases(observed(children, 0)), [2, 1, 0]);
        assert_eq!(
            read_releases(observed(children | CLOSE_SIBLING, 0)),
            [1, 2, 0]
        );
        assert_eq!(dlclose(library), 0);
    }
    println!("{CASES} pinned window teardown traces and single retirement checked");
}

const HEADER: &str = r#"
#include <glib.h>
typedef struct { GList *windows, *mru_list; guint marker; } MetaWorkspace;
typedef struct { MetaWorkspace *active_workspace; GList *workspaces; } MetaWorkspaceManager;
typedef struct { int number; } MetaLogicalMonitor;
typedef struct { int marker; } MetaGroup;
typedef struct Window MetaWindow;
typedef struct {
  MetaWindow *focus_window, *autoraise_window;
  MetaWorkspaceManager *workspace_manager;
  gpointer compositor, stack, stack_tracker;
} MetaDisplay;
typedef struct {
  union { guint suspend_timoeut_id; guint suspend; };
  guint close_dialog, presentation, struts;
} MetaWindowPrivate;
struct Window {
  MetaWindowPrivate priv;
  MetaDisplay *display;
  MetaWorkspace *workspace;
  MetaLogicalMonitor *monitor;
  MetaWindow *transient_for;
  gpointer config;
  GSList *struts;
  guint close_dialog_timeout_id, stamp, client_type;
  gboolean unmanaging, attached, known_to_compositor, visible_to_compositor, has_focus, appears_focused;
};
typedef struct { guint len, events[128]; } Trace;
static Trace *trace;
static guint options;
static MetaGroup fixture_group;
static MetaWindow *subject;
static MetaWindow *children[2];
static MetaWorkspace replacement_workspace = { .marker = 2 };
enum { UNMANAGING, UNMANAGED };
static const guint window_signals[] = {4, 29};
enum { META_WINDOW_CLIENT_TYPE_X11 = 1, META_COMP_EFFECT_DESTROY = 2,
       GR8_PRESENT_DESTROY = 2, META_QUEUE_CALC_SHOWING = 1, META_QUEUE_MOVE_RESIZE = 2 };
enum { META_DEBUG_WINDOW_STATE, META_DEBUG_FOCUS, META_DEBUG_WORKAREA };
#define OPT(bit) (!!(options & (1u << (bit))))

static void record (guint event) {
  g_assert (trace->len < G_N_ELEMENTS (trace->events));
  trace->events[trace->len++] = event;
}

void meta_window_unmanage (MetaWindow *window, guint32 timestamp);
static void diagnostic (MetaWindow *window, guint kind) {
  if (kind == META_DEBUG_WINDOW_STATE && OPT(18)) {
    options &= ~(1u << 18);
    meta_window_unmanage (window, 9);
  }
  if (kind == META_DEBUG_FOCUS && OPT(17))
    window->display->workspace_manager->active_workspace = &replacement_workspace;
}
static void emit_signal (MetaWindow *window, guint event) {
  g_assert (window->unmanaging);
  record (event);
  if (event == 4 && OPT(16)) {
    options &= ~(1u << 16);
    meta_window_unmanage (window, 9);
  }
  if (event == 4 && window->stamp == 2 && OPT(20)) {
    options &= ~(1u << 20);
    meta_window_unmanage (children[0], 9);
  }
}
static void visit_transients (MetaWindow *window,
                              gboolean (*visit) (MetaWindow *, void *),
                              void *data) {
  record (9);
  if (window == subject && OPT(19)) {
    visit (children[0], data);
    visit (children[1], data);
  }
}
static void focus_appearance (MetaWindow *window) {
  record (16);
  if (OPT(7)) {
    window->has_focus = !window->has_focus;
    window->display->focus_window = window->has_focus ? window : NULL;
  }
}
static void hide_presentation (MetaWindow *window) {
  if (window->visible_to_compositor) {
    window->visible_to_compositor = FALSE;
    record (6);
  }
}
static gboolean clear_struts (guint *slot) {
  gboolean had_struts = *slot != 0;
  *slot = 0;
  return had_struts;
}
static void scope_only (gpointer ignored) { (void) ignored; }
static void release_window (MetaWindow *window) { record (31 | (window->stamp << 8)); }
static void mtk_source_remove (guint id) { record (id); }
G_DEFINE_AUTOPTR_CLEANUP_FUNC (MetaWindow, scope_only)
G_DEFINE_AUTOPTR_CLEANUP_FUNC (MetaLogicalMonitor, scope_only)

#define g_object_ref(obj) (obj)
#define g_object_unref(obj) release_window (obj)
#define g_clear_object(slot) (*(slot) = NULL)
#define meta_window_get_instance_private(window) (&(window)->priv)
#define meta_topic(kind, ...) diagnostic (window, kind)
#define reset_pending_auto_maximize(window) record (1)
#define gr8_window_suspend_cancel(slot) g_clear_handle_id (slot, mtk_source_remove)
#define gr8_window_close_dialog_cancel_retry(slot) g_clear_handle_id (slot, mtk_source_remove)
#define g_signal_emit(window, signal, detail) emit_signal (window, signal)
#define meta_window_free_delete_dialog(window) record (5)
#define gr8_window_close_dialog_retire(slot, hide) record (5)
#define meta_compositor_hide_window(compositor, window, effect) record (6)
#define window_publish_to_compositor(window, effect) hide_presentation (window)
#define meta_compositor_remove_window(compositor, window) record (7)
#define gr8_window_presentation_set_registered(slot, registered) (*(slot) = (registered))
#define meta_display_unregister_stamp(display, stamp) record (8)
#define meta_prefs_get_attach_modal_dialogs() OPT(0)
#define meta_window_get_transient_for(window) ((window)->transient_for)
#define meta_window_foreach_transient(window, callback, data) visit_transients (window, callback, data)
#define meta_prefs_get_workspaces_only_on_primary() OPT(1)
#define meta_window_on_all_workspaces_changed(window) record (10)
#define meta_window_is_fullscreen(window) OPT(2)
#define meta_stack_freeze(stack) record (11)
#define meta_window_x11_get_group(window) (OPT(4) ? &fixture_group : NULL)
#define meta_group_update_layers(group) record (12)
#define meta_stack_thaw(stack) record (13)
#define meta_display_remove_pending_pings_for_window(display, window) record (14)
#define meta_window_x11_shutdown_group(window) record (15)
#define meta_window_propagate_focus_appearance(window, appearance) focus_appearance (window)
#define meta_workspace_manager_get_active_workspace(manager) ((manager)->active_workspace)
#define meta_workspace_focus_default_window(workspace, window, timestamp) do { \
  (window)->display->focus_window = NULL; record (17 | ((timestamp) << 8) | ((workspace)->marker << 20)); \
} while (0)
#define meta_display_get_focus_window(display) ((display)->focus_window)
#define gr8_window_struts_clear(slot) clear_struts (slot)
#define invalidate_work_areas(window) record (18)
#define meta_window_config_is_any_maximized(config) ((config) != NULL)
#define unmaximize_window_before_freeing(window) record (19)
#define meta_window_unqueue(window, flags) record (20 | ((flags) << 8))
#define set_workspace_state(window, sticky, workspace_id) do { (window)->workspace = NULL; record (21); } while (0)
#define meta_workspace_manager_get_workspaces(manager) ((manager)->workspaces)
#define meta_workspace_contains_window(space, window) ((window)->workspace == (space))
#define meta_window_main_monitor_changed(window, old) record (22 | ((old)->number << 8))
#define meta_window_is_in_stack(window) OPT(11)
#define meta_stack_remove(stack, window) record (23)
#define meta_stack_tracker_queue_sync_stack(tracker) record (24)
#define meta_display_is_autoraise_target(display, window) ((display)->autoraise_window == (window))
#define meta_display_remove_autoraise_callback(display) record (25)
static void backend_unmanage (MetaWindow *window) { record (26 | (window->client_type << 8)); }
static const struct { void (*unmanage) (MetaWindow *); } backend = { backend_unmanage };
#define META_WINDOW_GET_CLASS(window) (&backend)
#define meta_prefs_remove_listener(callback, window) record (27)
#define meta_display_queue_check_fullscreen(display) record (28)
#define meta_window_remove_transient_child(parent, window) record (30)
#define window_replace_transient_parent(window, parent) do { \
  if ((window)->transient_for) { record (30); (window)->transient_for = (parent); } \
} while (0)
#define gr8_window_unmanage fixture_drive
"#;

const DRIVER: &str = r#"
typedef void (*RustDrive) (void *, void *);
static RustDrive rust_drive;
void fixture_drive (Gr8WindowUnmanage *context,
                    guint (*apply) (Gr8WindowUnmanage *, Gr8WindowUnmanageStep))
{
  rust_drive (context, (void *) apply);
}
void run_unmanage (guint flags, int reference, void *drive, Trace *output)
{
  options = flags;
  trace = output;
  rust_drive = (RustDrive) drive;
  MetaLogicalMonitor monitor = { 7 };
  MetaWorkspace workspace = { .marker = 1 };
  GList workspace_list = { &workspace, NULL, NULL };
  MetaWorkspaceManager manager = { &workspace, &workspace_list };
  MetaDisplay display = { .workspace_manager = &manager };
  MetaWindow parent = { 0 };
  MetaWindow window = {
    .priv = { .suspend = OPT(15) ? 2 : 0, .close_dialog = OPT(15) ? 3 : 0, .struts = OPT(8) },
    .close_dialog_timeout_id = OPT(15) ? 3 : 0, .client_type = OPT(3),
    .display = &display, .workspace = &workspace, .monitor = OPT(10) ? &monitor : NULL,
    .visible_to_compositor = OPT(13), .transient_for = OPT(14) ? &parent : NULL,
    .config = OPT(9) ? &window : NULL, .has_focus = OPT(5), .appears_focused = OPT(6)
  };
  MetaWindow first_child = { .display = &display, .transient_for = &window, .attached = TRUE, .stamp = 1 };
  MetaWindow second_child = { .display = &display, .transient_for = &window, .attached = TRUE, .stamp = 2 };
  children[0] = &first_child;
  children[1] = &second_child;
  window.struts = OPT(8) ? g_slist_prepend (NULL, g_malloc0 (1)) : NULL;
  display.focus_window = window.has_focus ? &window : NULL;
  display.autoraise_window = OPT(12) ? &window : NULL;
  subject = &window;
  if (reference)
    archived_unmanage (&window, 37);
  else
    meta_window_unmanage (&window, 37);
  g_slist_free_full (window.struts, g_free);
}
"#;
