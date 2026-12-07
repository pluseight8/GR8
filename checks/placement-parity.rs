//! Compares ordinary window placement against the pinned Mutter C implementation.

use std::ffi::{CStr, CString, c_int, c_uint, c_void};
use std::fs;
use std::path::Path;
use std::process::Command;

const REFERENCE: &str = "9134e3a5869ce232bf95b77519005865747ba603";
const SEED: u64 = 0xc13f_571c_64b2_9abd;
const GENERATED_CASES: u32 = 8192;
const CASES: u32 = GENERATED_CASES + 3;
const WINDOWS: usize = 6;
const EVENTS: usize = 64;

#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
struct Rectangle {
    x: c_int,
    y: c_int,
    width: c_int,
    height: c_int,
}

#[derive(Debug)]
#[repr(C)]
struct Input {
    request: Rectangle,
    frame: Rectangle,
    parent: Rectangle,
    focus: Rectangle,
    focus_area: Rectangle,
    attributes: c_uint,
    window_type: c_uint,
    focus_type: c_uint,
    monitors: c_uint,
    preferences: c_uint,
    window_count: c_uint,
    frames: [Rectangle; WINDOWS],
    types: [c_uint; WINDOWS],
    visibility: [c_uint; WINDOWS],
}

#[derive(Debug, PartialEq, Eq)]
#[repr(C)]
struct Output {
    x: c_int,
    y: c_int,
    event_count: c_uint,
    events: [c_uint; EVENTS],
}

impl Default for Output {
    fn default() -> Self {
        Self {
            x: 0,
            y: 0,
            event_count: 0,
            events: [0; EVENTS],
        }
    }
}

type Probe = unsafe extern "C" fn(*const Input, *mut Output);

// SAFETY: Linux loader ABI. Probe entry points are used only while loaded.
#[link(name = "dl")]
unsafe extern "C" {
    fn dlopen(name: *const std::ffi::c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const std::ffi::c_char) -> *mut c_void;
    fn dlerror() -> *const std::ffi::c_char;
    fn dlclose(handle: *mut c_void) -> c_int;
}

fn source_file(path: &str) -> String {
    let output = Command::new("git")
        .args(["show", &format!("{REFERENCE}:{path}")])
        .output()
        .expect("read pinned source");
    assert!(output.status.success(), "missing pinned source {path}");
    String::from_utf8(output.stdout).expect("upstream source is UTF-8")
}

fn write_adapter(path: &Path, source: &str, name: &str) {
    let mut adapter = format!(
        "#define meta_window_place {name}_place\n\
         #define meta_window_process_placement {name}_anchored\n\
         #define run_probe {name}_probe\n{ADAPTER_HEADER}"
    );
    for line in source.lines().filter(|line| !line.starts_with("#include")) {
        adapter.push_str(line);
        adapter.push('\n');
    }
    adapter.push_str(ADAPTER_BODY);
    fs::write(path, adapter).expect("write C source adapter");
}

fn build_adapter(directory: &Path, xwayland: bool) -> CString {
    fs::create_dir_all(directory).expect("prepare ignored build directory");
    let reference = directory.join("reference.c");
    let port = directory.join("port.c");
    write_adapter(&reference, &source_file("src/core/place.c"), "reference");
    write_adapter(
        &port,
        &fs::read_to_string("mutter/src/core/place.c").expect("read the fork adapter"),
        "port",
    );

    let flags = Command::new("pkg-config")
        .args(["--cflags", "--libs", "gobject-2.0"])
        .output()
        .expect("locate GLib headers and libraries");
    assert!(flags.status.success(), "pkg-config could not locate GLib");
    let flags = std::str::from_utf8(&flags.stdout).expect("GLib flags are UTF-8");
    let mtk = fs::canonicalize("build/original/mtk/mtk").expect("build original Mtk first");
    let library = directory.join(if xwayland {
        "xwayland.so"
    } else {
        "wayland.so"
    });
    let compiler = std::env::var_os("CC").unwrap_or_else(|| "cc".into());
    let mut command = Command::new(compiler);
    command.args(["-std=c17", "-O2", "-shared", "-fPIC", "-Wl,-z,defs"]);
    if xwayland {
        command.arg("-DHAVE_XWAYLAND=1");
    }
    assert!(
        command
            .arg(&reference)
            .arg(&port)
            .arg("build/mutter/src/gr8-placement.o")
            .arg(format!("-L{}", mtk.display()))
            .arg(format!("-Wl,-rpath,{}", mtk.display()))
            .args(["-lmutter-mtk-51", "-lm"])
            .args(flags.split_whitespace())
            .arg("-o")
            .arg(&library)
            .status()
            .expect("run the C compiler")
            .success(),
        "build placement reference adapter"
    );
    CString::new(library.as_os_str().as_encoded_bytes()).expect("library path")
}

struct Generator(u64);

impl Generator {
    fn next(&mut self, bound: u32) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % u64::from(bound)) as u32
    }

    fn rectangle(&mut self) -> Rectangle {
        Rectangle {
            x: self.next(1800) as i32 - 700,
            y: self.next(820) as i32 - 150,
            width: self.next(950) as i32 + 1,
            height: self.next(650) as i32 + 1,
        }
    }
}

fn input(case: u32, generator: &mut Generator) -> Input {
    let mut input = Input {
        request: generator.rectangle(),
        frame: generator.rectangle(),
        parent: generator.rectangle(),
        focus: generator.rectangle(),
        focus_area: Rectangle {
            x: 640,
            y: -100,
            width: 640,
            height: 520,
        },
        attributes: case & 63,
        window_type: [0, 3, 4, 8][((case >> 6) & 3) as usize],
        focus_type: generator.next(16),
        monitors: (case >> 8) & 7,
        preferences: generator.next(128),
        window_count: generator.next(WINDOWS as u32 + 1),
        frames: std::array::from_fn(|_| generator.rectangle()),
        types: std::array::from_fn(|_| generator.next(16)),
        visibility: std::array::from_fn(|_| generator.next(4)),
    };
    match case / 2048 {
        1 => {
            input.preferences &= !PARENT;
            input.focus = input.focus_area;
            input.focus_type = 0;
            input.frame.width = 700;
            input.frame.height = 600;
            input.request.width = 700;
            input.request.height = 600;
        }
        2 => {
            input.window_type = (case >> 6) & 15;
            input.frame.width = 0;
            input.request.width = 0;
            input.frames[0].height = 0;
        }
        3 => {
            input.preferences &= !(PARENT | CENTER);
            input.request.width = 100;
            input.request.height = 80;
            input.monitors = 2;
            input.window_count = 3;
            input.frames[..3].copy_from_slice(&[
                Rectangle {
                    x: 20,
                    y: 29,
                    width: 128,
                    height: 110,
                },
                Rectangle {
                    x: 20,
                    y: 29,
                    width: 120,
                    height: 100,
                },
                Rectangle {
                    x: 20,
                    y: 29,
                    width: 800,
                    height: 580,
                },
            ]);
            input.types[..3].copy_from_slice(&[0, 4, 0]);
            input.visibility[..3].copy_from_slice(&[3, 3, 1]);
            input.focus = input.frames[0];
            input.focus_type = 0;
        }
        _ => {}
    }
    if case >= GENERATED_CASES {
        // A 770 × 541 work area puts the 80% boundary at 616 × 541.
        input.attributes = 16 | 32;
        input.preferences = 4;
        input.window_type = 0;
        input.monitors = 2;
        input.window_count = 0;
        input.request.width = 615 + (case - GENERATED_CASES) as i32;
        input.request.height = 541;
    }
    input
}

const CENTER: u32 = 1 << 1;
const PARENT: u32 = 1 << 4;

fn main() {
    let directory = Path::new("build/placement-parity");
    for xwayland in [false, true] {
        let path = build_adapter(directory, xwayland);
        // SAFETY: path is a NUL-terminated library path. RTLD_NOW is 2 on Linux.
        let handle = unsafe { dlopen(path.as_ptr(), 2) };
        if handle.is_null() {
            // SAFETY: dlopen failed and dlerror returns a NUL-terminated diagnostic.
            panic!("{}", unsafe { CStr::from_ptr(dlerror()) }.to_string_lossy());
        }
        let load = |name: &CStr| {
            // SAFETY: Both probe symbols are defined by the adapter with the
            // Probe ABI. The handle stays open throughout the comparisons.
            unsafe {
                let symbol = dlsym(handle, name.as_ptr());
                assert!(!symbol.is_null(), "missing {name:?}");
                std::mem::transmute::<*mut c_void, Probe>(symbol)
            }
        };
        let original = load(c"reference_probe");
        let port = load(c"port_probe");
        let mut generator = Generator(SEED);
        for case in 0..CASES {
            let input = input(case, &mut generator);
            let mut original_output = Output::default();
            let mut port_output = Output::default();
            // SAFETY: Both probes consume this initialized input and write
            // the provided exclusive output records synchronously.
            unsafe {
                original(&input, &mut original_output);
                port(&input, &mut port_output);
            }
            assert_eq!(
                port_output, original_output,
                "xwayland={xwayland} case {case}: {input:?}"
            );
        }
        // SAFETY: This closes the live handle after its last use.
        assert_eq!(unsafe { dlclose(handle) }, 0);
        println!("{CASES} placement decisions and effect traces matched with XWayland {xwayland}");
    }
}

const ADAPTER_HEADER: &str = r#"
#include <glib.h>
#include <string.h>
#define WITH_VERBOSE_MODE 1
#define RECT_LENGTH 64
#define META_LIST_DEFAULT 0
#define META_DEBUG_PLACEMENT 0
#define META_WINDOW_TITLEBAR_HEIGHT 50
#define MAX_UNMAXIMIZED_WINDOW_AREA .8
#define CLUTTER_TEXT_DIRECTION_LTR 1
#define META_SIZE_HINTS_USER_POSITION (1L << 0)
#define META_SIZE_HINTS_PROGRAM_POSITION (1L << 2)
#define META_PLACE_FLAG_DENIED_FOCUS_AND_NOT_TRANSIENT (1 << 1)
#define META_WINDOW_CLIENT_TYPE_WAYLAND 0
#define MTK_RECTANGLE_INIT(x, y, w, h) ((MtkRectangle) {x, y, w, h})
#define META_PLACEMENT_ANCHOR_TOP (1 << 0)
#define META_PLACEMENT_ANCHOR_BOTTOM (1 << 1)
#define META_PLACEMENT_ANCHOR_LEFT (1 << 2)
#define META_PLACEMENT_ANCHOR_RIGHT (1 << 3)
#define META_PLACEMENT_GRAVITY_TOP (1 << 0)
#define META_PLACEMENT_GRAVITY_BOTTOM (1 << 1)
#define META_PLACEMENT_GRAVITY_LEFT (1 << 2)
#define META_PLACEMENT_GRAVITY_RIGHT (1 << 3)
typedef guint MetaPlaceFlag;
typedef struct { int x, y, width, height; } MtkRectangle;
typedef struct { MtkRectangle rect, work_area; int number; } MetaLogicalMonitor;
typedef struct { MtkRectangle anchor_rect; guint anchor, gravity; int width, height, offset_x, offset_y; } MetaPlacementRule;
typedef struct _MetaWindow MetaWindow;
typedef struct { MetaWindow *focus_window; } MetaDisplay;
static inline MetaWindow *meta_display_get_focus_window (MetaDisplay *display) {
  return display->focus_window;
}
typedef struct { int dummy; } MetaBackend, MetaContext, MetaMonitorManager;
typedef enum {
  META_WINDOW_NORMAL, META_WINDOW_DESKTOP, META_WINDOW_DOCK, META_WINDOW_DIALOG,
  META_WINDOW_MODAL_DIALOG, META_WINDOW_TOOLBAR, META_WINDOW_MENU, META_WINDOW_UTILITY,
  META_WINDOW_SPLASHSCREEN, META_WINDOW_DROPDOWN_MENU, META_WINDOW_POPUP_MENU,
  META_WINDOW_TOOLTIP, META_WINDOW_NOTIFICATION, META_WINDOW_COMBO, META_WINDOW_DND,
  META_WINDOW_OVERRIDE_OTHER
} MetaWindowType;
typedef struct { long flags; } MetaSizeHints;
struct _MetaWindow {
  MetaDisplay *display;
  const char *desc;
  MetaWindowType type;
  int client_type;
  struct { void *rule; } placement;
  MetaSizeHints size_hints;
  gboolean showing_for_first_time, has_maximize_func, on_all_workspaces;
  gboolean showing, on_workspace;
  void *workspace;
  MtkRectangle frame;
};
#define meta_window_get_normal_hints(window) ((window)->size_hints)
typedef struct {
  MtkRectangle request, frame, parent, focus, focus_area;
  guint attributes, window_type, focus_type, monitors, preferences, window_count;
  MtkRectangle frames[6];
  guint types[6], visibility[6];
} Input;
typedef struct { int x, y; guint event_count, events[64]; } Output;
static const Input *input;
static Output *output;
static MetaDisplay display;
static MetaBackend backend;
static MetaContext context;
static MetaMonitorManager manager;
static MetaWindow window, parent, focus, others[6];
static MetaLogicalMonitor monitors[] = {
  {{-600, 10, 600, 480}, {-580, 22, 560, 440}, 0},
  {{0, 0, 800, 600}, {20, 29, 770, 541}, 1},
  {{640, -100, 640, 520}, {660, -90, 605, 470}, 2},
};
enum {
  WARN = 1, WORKAROUNDS, WINDOW_MONITOR, POINTER_MONITOR, PRIMARY_MONITOR,
  WORK_AREA_0, WORK_AREA_1, WORK_AREA_2, PARENT, WINDOWS, CENTER,
  SAME_APPLICATION, FOCUS_AREA, AUTO_PREFERENCE, QUEUE_MAXIMIZE, TOPIC
};
static void record (guint event) {
  g_assert (output->event_count < G_N_ELEMENTS (output->events));
  output->events[output->event_count++] = event;
}
#undef g_warn_if_fail
#define g_warn_if_fail(expr) G_STMT_START { if (!(expr)) record (WARN); } G_STMT_END
static void meta_topic(int kind, const char *format, ...) {
  static const char *prefixes[] = {
    "Placing window", "Honoring USER_POSITION", "Not placing window",
    "Centered window %s over transient parent", "Centered window %s on monitor",
    "Natural monitor", "Dialog window"
  };
  for (guint i = 0; i < G_N_ELEMENTS (prefixes); i++)
    if (g_str_has_prefix (format, prefixes[i])) {
      record (TOPIC + i);
      return;
    }
  g_assert_not_reached ();
}
static MetaDisplay *meta_window_get_display (MetaWindow *w) { return &display; }
static gboolean meta_window_is_showing_for_first_time (MetaWindow *w) {
  return w->showing_for_first_time;
}
static MetaContext *meta_display_get_context (MetaDisplay *d) { return &context; }
static MetaBackend *meta_context_get_backend (MetaContext *c) { return &backend; }
static MetaMonitorManager *meta_backend_get_monitor_manager (MetaBackend *b) { return &manager; }
static MetaLogicalMonitor *meta_window_get_main_logical_monitor (MetaWindow *w) {
  record (WINDOW_MONITOR);
  return input->monitors & 1 ? &monitors[0] : NULL;
}
static MetaLogicalMonitor *meta_backend_get_current_logical_monitor (MetaBackend *b) {
  record (POINTER_MONITOR);
  return input->monitors & 2 ? &monitors[1] : NULL;
}
static MetaLogicalMonitor *meta_monitor_manager_get_primary_logical_monitor (MetaMonitorManager *m) {
  record (PRIMARY_MONITOR);
  return input->monitors & 4 ? &monitors[2] : NULL;
}
static void meta_window_get_work_area_for_logical_monitor (MetaWindow *w, MetaLogicalMonitor *m,
                                                           MtkRectangle *r) {
  record (WORK_AREA_0 + m->number);
  *r = m->work_area;
}
static void meta_window_get_work_area_current_monitor (MetaWindow *w, MtkRectangle *r) {
  record (FOCUS_AREA);
  g_assert (w == &focus);
  *r = input->focus_area;
}
static void meta_window_get_frame_rect (MetaWindow *w, MtkRectangle *r) { *r = w->frame; }
static MetaWindow *meta_window_get_transient_for (MetaWindow *w) {
  record (PARENT);
  return input->preferences & 16 ? &parent : NULL;
}
static gboolean meta_window_x11_same_application (MetaWindow *w, MetaWindow *f) {
  record (SAME_APPLICATION);
  g_assert (f == &focus);
  return (input->preferences & 32) != 0;
}
static GSList *meta_display_list_windows (MetaDisplay *d, int flags) {
  GSList *list = NULL;
  record (WINDOWS);
  for (guint i = input->window_count; i > 0; i--)
    list = g_slist_prepend (list, &others[i - 1]);
  return g_slist_prepend (list, &window);
}
static gboolean meta_window_showing_on_its_workspace (MetaWindow *w) { return w->showing; }
static gboolean meta_window_located_on_workspace (MetaWindow *w, void *space) { return w->on_workspace; }
static gboolean meta_prefs_get_disable_workarounds (void) { record (WORKAROUNDS); return input->preferences & 1; }
static gboolean meta_prefs_get_center_new_windows (void) { record (CENTER); return input->preferences & 2; }
static gboolean meta_prefs_get_auto_maximize (void) { record (AUTO_PREFERENCE); return input->preferences & 4; }
static int clutter_get_text_direction (void) { return (input->preferences & 8) != 0; }
static void meta_window_queue_auto_maximize (MetaWindow *w) { record (QUEUE_MAXIMIZE); }
static void meta_rectangle_to_string (const MtkRectangle *r, char *out) { strcpy (out, "monitor"); }
gboolean mtk_rectangle_intersect (const MtkRectangle *, const MtkRectangle *, MtkRectangle *);
gboolean mtk_rectangle_contains_rect (const MtkRectangle *, const MtkRectangle *);
"#;

const ADAPTER_BODY: &str = r#"
void run_probe (const Input *test, Output *result)
{
  input = test;
  output = result;
  display.focus_window = &focus;
  window = (MetaWindow) {
    .display = &display,
    .desc = "fixture",
    .type = input->window_type,
    .client_type = (input->attributes & 8) == 0,
    .showing_for_first_time = (input->attributes & 16) != 0,
    .has_maximize_func = (input->attributes & 32) != 0,
    .on_all_workspaces = (input->preferences & 64) != 0,
    .frame = input->frame,
  };
  if (input->attributes & 1)
    window.size_hints.flags |= META_SIZE_HINTS_USER_POSITION;
  if (input->attributes & 2)
    window.size_hints.flags |= META_SIZE_HINTS_PROGRAM_POSITION;
  focus = (MetaWindow) { .type = input->focus_type, .frame = input->focus };
  parent = (MetaWindow) { .frame = input->parent };
  for (guint i = 0; i < input->window_count; i++)
    others[i] = (MetaWindow) {
      .frame = input->frames[i],
      .type = input->types[i],
      .showing = (input->visibility[i] & 1) != 0,
      .on_workspace = (input->visibility[i] & 2) != 0,
    };
  meta_window_place (&window,
                     input->attributes & 4 ? META_PLACE_FLAG_DENIED_FOCUS_AND_NOT_TRANSIENT : 0,
                     input->request.x, input->request.y,
                     input->request.width, input->request.height,
                     &result->x, &result->y);
}
"#;
