//! Compares workspace focus routing and effect order against pinned Mutter.

use std::ffi::{CStr, CString, c_int, c_uint, c_void};
use std::fs;
use std::path::Path;
use std::process::Command;

const REFERENCE: &str = "9134e3a5869ce232bf95b77519005865747ba603";
const SEED: u64 = 0x7bb5_4214_815f_c27d;
const GENERATED_CASES: u32 = 4096;

#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
struct Window {
    x: c_int,
    y: c_int,
    width: c_int,
    height: c_int,
    kind: c_uint,
    flags: c_uint,
    parent: c_uint,
}

#[derive(Clone, Debug)]
#[repr(C)]
struct Input {
    windows: [Window; 6],
    count: c_uint,
    focused: c_uint,
    excluded: c_uint,
    autoraise: c_uint,
    preferences: c_uint,
    later_preferences: c_uint,
    timestamp: c_uint,
    newest: c_uint,
    x: f32,
    y: f32,
}

#[derive(Debug, PartialEq, Eq)]
#[repr(C)]
struct Output {
    events: [c_uint; 128],
    count: c_uint,
    focused: c_uint,
    autoraise: c_uint,
}

type Probe = unsafe extern "C" fn(*const Input, *mut Output);

// SAFETY: Linux loader ABI. Probe functions are used only while loaded.
#[link(name = "dl")]
unsafe extern "C" {
    fn dlopen(name: *const std::ffi::c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const std::ffi::c_char) -> *mut c_void;
    fn dlerror() -> *const std::ffi::c_char;
    fn dlclose(handle: *mut c_void) -> c_int;
}

fn adapter(path: &Path, source: &str, name: &str, start: &str) {
    let (_, functions) = source.split_once(start).expect("workspace focus entry");
    let (functions, _) = functions
        .split_once("/**\n * meta_workspace_get_display:")
        .expect("workspace focus end");
    let remap = [
        "meta_workspace_focus_default_window",
        "meta_workspace_get_default_focus_window",
        "meta_workspace_get_default_focus_window_at_point",
        "meta_workspace_get_default_focus_candidates",
        "run_probe",
    ]
    .map(|symbol| format!("#define {symbol} {name}_{symbol}\n"))
    .concat();
    fs::write(path, format!("{remap}{HEADER}{start}{functions}{BODY}"))
        .expect("write fixture in ignored build directory");
}

fn prepare() -> CString {
    let dir = Path::new("build/focus-selection-parity");
    fs::create_dir_all(dir).expect("prepare ignored build directory");
    let original = Command::new("git")
        .args(["show", &format!("{REFERENCE}:src/core/workspace.c")])
        .output()
        .expect("read pinned workspace source");
    assert!(original.status.success());
    let original = String::from_utf8(original.stdout).expect("source is UTF-8");
    let fork = fs::read_to_string("mutter/src/core/workspace.c").expect("read GR8 workspace");
    adapter(
        &dir.join("original.c"),
        &original,
        "original",
        "static MetaWindow *\nworkspace_find_focused_window",
    );
    adapter(
        &dir.join("fork.c"),
        &fork,
        "fork",
        "static gboolean\nworkspace_has_focused_window",
    );
    let flags = Command::new("pkg-config")
        .args(["--cflags", "--libs", "gobject-2.0"])
        .output()
        .expect("locate GLib");
    assert!(flags.status.success());
    let flags = std::str::from_utf8(&flags.stdout).expect("GLib flags are UTF-8");
    let mtk = fs::canonicalize("build/original/mtk/mtk").expect("build pinned Mutter first");
    let object = std::env::var_os("GR8_PLACEMENT_OBJECT")
        .unwrap_or_else(|| "build/mutter/src/gr8-placement.o".into());
    let library = dir.join("fixture.so");
    let compiler = std::env::var_os("CC").unwrap_or_else(|| "cc".into());
    assert!(
        Command::new(compiler)
            .args(["-std=c17", "-O2", "-shared", "-fPIC", "-Wl,-z,defs"])
            .arg(dir.join("original.c"))
            .arg(dir.join("fork.c"))
            .arg(object)
            .arg(format!("-L{}", mtk.display()))
            .arg(format!("-Wl,-rpath,{}", mtk.display()))
            .args(["-lmutter-mtk-51", "-lm"])
            .args(flags.split_whitespace())
            .arg("-o")
            .arg(&library)
            .status()
            .expect("compile focus adapters")
            .success()
    );
    CString::new(library.as_os_str().as_encoded_bytes()).expect("shared library path")
}

struct Generator(u64);

impl Generator {
    fn next(&mut self, bound: u32) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % u64::from(bound)) as u32
    }

    fn input(&mut self) -> Input {
        let count = self.next(7);
        Input {
            windows: std::array::from_fn(|i| Window {
                x: self.next(90) as i32 - 60,
                y: self.next(90) as i32 - 60,
                width: self.next(75) as i32,
                height: self.next(75) as i32,
                kind: self.next(5),
                flags: [3, 3, 3, 67, 35, 19, 7, 11, 1, 2][self.next(10) as usize],
                parent: self.next(i as u32 + 1),
            }),
            count,
            focused: self.next(count + 1),
            excluded: self.next(count + 1),
            autoraise: self.next(count + 1),
            preferences: self.next(3) | (self.next(16) << 2),
            later_preferences: self.next(3) | (self.next(16) << 2),
            timestamp: [0, 1, 69, u32::MAX][self.next(4) as usize],
            newest: self.next(count + 1),
            x: self.next(180) as f32 * 0.5 - 60.0,
            y: self.next(180) as f32 * 0.5 - 60.0,
        }
    }
}

fn run(probe: Probe, input: &Input) -> Output {
    let mut output = Output {
        events: [0; 128],
        count: 0,
        focused: 0,
        autoraise: 0,
    };
    // SAFETY: C reads this initialized input and mutates one live output.
    unsafe { probe(input, &mut output) };
    output
}

fn main() {
    let library = prepare();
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
        // SAFETY: The named symbol is the matching C function.
        unsafe { std::mem::transmute::<*mut c_void, Probe>(symbol) }
    };
    let reference = load(c"original_run_probe");
    let fork = load(c"fork_run_probe");
    let compare = |input: &Input| {
        assert_eq!(run(reference, input), run(fork, input), "{input:?}");
    };
    let mut generator = Generator(SEED);
    for _ in 0..GENERATED_CASES {
        compare(&generator.input());
    }

    let normal = Window {
        width: 10,
        height: 10,
        flags: 3,
        ..Window::default()
    };
    let mut input = Input {
        windows: [normal; 6],
        count: 6,
        focused: 0,
        excluded: 6,
        autoraise: 0,
        preferences: 0,
        later_preferences: 0,
        timestamp: 0,
        newest: 2,
        x: 0.0,
        y: 0.0,
    };
    input.windows[5].parent = 1;
    input.windows[0].flags |= 64;
    input.windows[1].kind = 2;
    input.windows[4].kind = 1;
    for mode in 0..3 {
        input.preferences = mode | 4 | 8 | 16 | 32;
        input.later_preferences = mode | 4 | 8 | 16;
        for timestamp in [0, 1, u32::MAX] {
            input.timestamp = timestamp;
            for x in [-0.5, 0.0, 9.5, 10.0] {
                input.x = x;
                for focused in [0, 6] {
                    input.focused = focused;
                    compare(&input);
                }
            }
        }
    }

    input.preferences = 8;
    input.focused = 0;
    input.windows[0].flags = 3 | 128;
    let upstream = run(reference, &input);
    let port = run(fork, &input);
    assert!(
        upstream.events.contains(&81),
        "upstream raises removed ancestor"
    );
    assert!(!port.events.contains(&81), "GR8 skips raise after removal");
    assert_eq!(upstream.focused, port.focused);

    input.windows[0].flags = 3 | 256;
    let upstream = run(reference, &input);
    let port = run(fork, &input);
    assert!(
        upstream.events.contains(&81),
        "upstream raises superseded ancestor"
    );
    assert!(!port.events.contains(&81), "GR8 skips superseded raise");
    assert_eq!(upstream.focused, port.focused);

    input.focused = input.excluded;
    input.windows[0].flags = 3 | 128;
    compare(&input);
    assert_eq!(run(fork, &input).focused, 3, "retry with the current MRU");
    for window in &mut input.windows[1..5] {
        window.flags = 0;
    }
    compare(&input);
    assert_eq!(
        run(fork, &input).focused,
        0,
        "clear if no candidate remains"
    );
    // SAFETY: No probe calls follow closing this live handle.
    assert_eq!(unsafe { dlclose(handle) }, 0);
    println!(
        "{GENERATED_CASES} generated and 74 directed workspace focus traces matched Mutter 51.1 (seed {SEED:#x})"
    );
    println!("Intentional differences: a removed or superseded focus candidate is not raised");
}

const HEADER: &str = r#"
#include <glib-object.h>
#include <stdint.h>

typedef struct { int x, y, width, height; } MtkRectangle;
typedef struct { MtkRectangle frame; guint kind, flags, parent; } Window;
typedef struct {
  Window windows[6];
  guint count, focused, excluded, autoraise, preferences, later_preferences, timestamp, newest;
  float x, y;
} Input;
typedef struct { guint events[128], count, focused, autoraise; } Output;
typedef struct { float x, y; } graphene_point_t;
typedef struct _MetaWorkspace MetaWorkspace;
typedef struct { MetaWorkspace *active; } MetaWorkspaceManager;
typedef void MetaStack;
typedef void MetaBackend;
typedef void MetaContext;
typedef void MetaCursorTracker;
typedef struct _MetaWindow MetaWindow;
typedef struct {
  MetaWindow *focus_window, *autoraise_window;
  MetaStack *stack;
  gboolean mouse_mode;
  int closing;
  guint64 generation;
} MetaDisplay;
struct _MetaWindow {
  MetaDisplay *display;
  const char *desc;
  guint id, type, flags, unmaps_pending;
  gboolean hidden, unmanaging;
  MtkRectangle frame;
  MetaWindow *parent;
};
struct _MetaWorkspace {
  MetaDisplay *display;
  MetaWorkspaceManager *manager;
  GList *windows, *mru_list;
};
typedef struct {
  MetaWorkspace *workspace;
  MetaWindow *out_window;
} MetaWorkspaceFocusableAncestorData;

enum { G_DESKTOP_FOCUS_MODE_CLICK, G_DESKTOP_FOCUS_MODE_SLOPPY, G_DESKTOP_FOCUS_MODE_MOUSE };
enum { META_WINDOW_NORMAL, META_WINDOW_DESKTOP, META_WINDOW_DOCK };
enum { META_CURRENT_TIME = 0 };
#define META_IS_WORKSPACE(object) ((object) != NULL)
#define META_IS_STACK(object) ((object) != NULL)
#define META_IS_WINDOW(object) ((object) != NULL)
#define meta_topic(...) ((void) 0)
#undef g_set_object
#define g_set_object(dest, src) (*(dest) = (src))
#undef g_clear_object
#define g_clear_object(dest) (*(dest) = NULL)
#undef g_object_ref
#define g_object_ref(ptr) (ptr)
#undef G_OBJECT
#define G_OBJECT(object) ((GObject *) (object))
static void discard_gobject_ref (GObject **object) { *object = NULL; }
#define glib_autoptr_cleanup_GObject discard_gobject_ref
static void discard_gobject_list (GList **list) { g_list_free (*list); }
#define glib_listautoptr_cleanup_GObject discard_gobject_list

static void focus_ancestor_or_mru_window (MetaWorkspace *, MetaWindow *, guint32);
static MetaWindow *get_pointer_window (MetaWorkspace *, MetaWindow *);
static const Input *input;
static Output *output;
static MetaWindow windows[7];
static MetaDisplay display;
static MetaWorkspace workspace;
static MetaWorkspaceManager manager;
static guint preferences;

static guint id (MetaWindow *window) { return window ? window->id : 0; }
static void record (guint event) {
  g_assert (output->count < G_N_ELEMENTS (output->events));
  output->events[output->count++] = event;
}
static gboolean meta_window_has_focus (MetaWindow *window) { return display.focus_window == window; }
enum { META_WINDOW_FRAME_UNMAP_PENDING };
static inline int meta_window_frame_transition (MetaWindow *window, int transition) {
  g_assert (transition == META_WINDOW_FRAME_UNMAP_PENDING);
  return window->unmaps_pending != 0;
}
static gboolean meta_window_is_focusable (MetaWindow *window) { return (window->flags & 1) != 0; }
static gboolean meta_window_should_be_showing_on_workspace (MetaWindow *window, MetaWorkspace *ws) {
  return (window->flags & 2) != 0;
}
static gboolean meta_window_is_focus_async (MetaWindow *window) { return (window->flags & 32) != 0; }
static guint meta_prefs_get_focus_mode (void) { return preferences & 3; }
static gboolean meta_prefs_get_raise_on_click (void) { return (preferences & 8) != 0; }
static gboolean meta_prefs_get_auto_raise (void) { return (preferences & 16) != 0; }
static MetaWindow *meta_display_get_focus_window (MetaDisplay *d) { return d->focus_window; }
static guint64 meta_display_get_focus_operation (MetaDisplay *d) { return d->generation; }
static gboolean meta_window_focus_request_is_current (MetaWindow *window, guint64 previous,
                                                       gboolean previous_focus_unmanaging) {
  return !window->unmanaging && window->display->generation == previous;
}
static MetaWorkspace *meta_workspace_manager_get_active_workspace (MetaWorkspaceManager *m) {
  return m->active;
}
static MetaContext *meta_display_get_context (MetaDisplay *d) { return d; }
static MetaBackend *meta_context_get_backend (MetaContext *c) { return c; }
static MetaCursorTracker *meta_backend_get_cursor_tracker (MetaBackend *b) { return b; }
static void meta_cursor_tracker_get_pointer (MetaCursorTracker *t, graphene_point_t *point, void *mods) {
  record (70);
  *point = (graphene_point_t) { input->x, input->y };
}
static void meta_window_foreach_ancestor (MetaWindow *w,
    gboolean (*visit) (MetaWindow *, gpointer), gpointer data) {
  record (90 + w->id);
  for (MetaWindow *parent = w->parent; parent; parent = parent->parent)
    if (!visit (parent, data))
      break;
}
static GList *meta_stack_list_windows (MetaStack *stack, MetaWorkspace *ws) {
  return g_list_copy (ws->windows);
}
static GList *meta_workspace_ref_member_snapshot (MetaWorkspace *ws) {
  return g_list_copy (ws->windows);
}
static GList *meta_workspace_ref_mru_snapshot (MetaWorkspace *ws) {
  return g_list_copy (ws->mru_list);
}
static void meta_window_get_frame_rect (MetaWindow *window, MtkRectangle *frame) {
  *frame = window->frame;
}
gboolean mtk_rectangle_contains_point (const MtkRectangle *, int, int);
static void meta_window_focus (MetaWindow *window, guint32 timestamp) {
  record (40 + window->id);
  record (timestamp);
  if ((window->flags & (32 | 64 | 128)) == 0)
    display.focus_window = window;
  if (preferences & 32) {
    preferences = input->later_preferences;
    if (input->newest) {
      MetaWindow *next = &windows[input->newest];
      workspace.mru_list = g_list_remove (workspace.mru_list, next);
      workspace.mru_list = g_list_prepend (workspace.mru_list, next);
    }
  }
  if (window->flags & 128)
    window->unmanaging = TRUE;
  if (window->flags & 256) {
    display.generation += 2;
    display.focus_window = &windows[2];
  }
}
static void meta_window_raise (MetaWindow *window) { record (80 + window->id); }
static void meta_display_queue_autoraise_callback (MetaDisplay *d, MetaWindow *window) {
  record (60 + window->id);
  d->autoraise_window = window;
}
static gboolean meta_display_is_autoraise_target (MetaDisplay *d, MetaWindow *window) {
  return d->autoraise_window == window;
}
static void meta_display_unset_input_focus (MetaDisplay *d, guint32 timestamp) {
  record (50);
  record (timestamp);
  d->focus_window = NULL;
}
"#;

const BODY: &str = r#"
void run_probe (const Input *test, Output *result)
{
  input = test;
  output = result;
  preferences = input->preferences;
  display = (MetaDisplay) {
    .mouse_mode = (preferences & 4) != 0,
    .stack = &display,
    .focus_window = input->focused ? &windows[input->focused] : NULL,
    .autoraise_window = input->autoraise ? &windows[input->autoraise] : NULL,
  };
  manager.active = &workspace;
  workspace = (MetaWorkspace) { .display = &display, .manager = &manager };
  for (guint i = 1; i <= input->count; i++) {
    const Window *data = &input->windows[i - 1];
    windows[i] = (MetaWindow) {
      .display = &display,
      .id = i,
      .type = data->kind,
      .flags = data->flags,
      .hidden = (data->flags & 16) != 0,
      .unmanaging = (data->flags & 8) != 0,
      .unmaps_pending = (data->flags & 4) != 0,
      .frame = data->frame,
      .parent = data->parent ? &windows[data->parent] : NULL,
    };
    workspace.windows = g_list_prepend (workspace.windows, &windows[i]);
    workspace.mru_list = g_list_append (workspace.mru_list, &windows[i]);
  }
  MetaWindow *excluded = input->excluded ? &windows[input->excluded] : NULL;
  record (100 + id (meta_workspace_get_default_focus_window (&workspace, excluded)));
  record (110 + id (meta_workspace_get_default_focus_window_at_point (
    &workspace, excluded, (int) input->x, (int) input->y)));
  GList *list = meta_workspace_get_default_focus_candidates (&workspace);
  for (GList *entry = list; entry; entry = entry->next)
    record (120 + id (entry->data));
  g_list_free (list);
  meta_workspace_focus_default_window (&workspace, excluded, input->timestamp);
  output->focused = id (display.focus_window);
  output->autoraise = id (display.autoraise_window);
  g_clear_pointer (&workspace.windows, g_list_free);
  g_clear_pointer (&workspace.mru_list, g_list_free);
}
"#;
