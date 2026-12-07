//! Compares ungrabbed input focus and grab effects against pinned Mutter.

use std::ffi::{CStr, CString, c_int, c_uint, c_void};
use std::fs;
use std::path::Path;
use std::process::Command;

const REFERENCE: &str = "9134e3a5869ce232bf95b77519005865747ba603";
const SEED: u64 = 0xff13_f829_9552_bae3;
const CASES: u32 = 4096;

#[derive(Clone, Debug)]
#[repr(C)]
struct Input {
    event_type: c_uint,
    timestamp: c_uint,
    button: c_uint,
    resize_button: c_int,
    menu_button: c_int,
    event_modifiers: c_uint,
    grab_modifiers: c_uint,
    flags: c_uint,
    focus_result: c_uint,
    x: f32,
    y: f32,
}

#[derive(Debug, Default, PartialEq, Eq)]
#[repr(C)]
struct Output {
    events: [c_uint; 16],
    count: c_uint,
    stop: c_uint,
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

fn write_adapter(path: &Path, source: &str, name: &str, start: &str) {
    let (_, functions) = source.split_once(start).expect("click entry");
    let (functions, _) = functions
        .split_once("gboolean\nmeta_window_can_maximize")
        .expect("click end");
    fs::write(
        path,
        format!(
            "#define meta_window_handle_ungrabbed_event {name}_click\n\
             #define run_probe {name}_probe\n{HEADER}{start}{functions}{BODY}"
        ),
    )
    .expect("write fixture in ignored build directory");
}

fn prepare() -> CString {
    let directory = Path::new("build/click-focus-parity");
    fs::create_dir_all(directory).expect("prepare ignored build directory");
    let original = Command::new("git")
        .args(["show", &format!("{REFERENCE}:src/core/window.c")])
        .output()
        .expect("read pinned source");
    assert!(original.status.success());
    write_adapter(
        &directory.join("original.c"),
        &String::from_utf8(original.stdout).expect("source is UTF-8"),
        "original",
        "gboolean\nmeta_window_handle_ungrabbed_event",
    );
    write_adapter(
        &directory.join("fork.c"),
        &fs::read_to_string("mutter/src/core/window.c").expect("read GR8 source"),
        "fork",
        "gboolean\nmeta_window_focus_request_is_current",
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
    let library = directory.join("fixture.so");
    let compiler = std::env::var_os("CC").unwrap_or_else(|| "cc".into());
    assert!(
        Command::new(compiler)
            .args(["-std=c17", "-O2", "-shared", "-fPIC", "-Wl,-z,defs"])
            .arg(directory.join("original.c"))
            .arg(directory.join("fork.c"))
            .arg(object)
            .arg(format!("-L{}", mtk.display()))
            .arg(format!("-Wl,-rpath,{}", mtk.display()))
            .args(["-lmutter-mtk-51", "-lm"])
            .args(flags.split_whitespace())
            .arg("-o")
            .arg(&library)
            .status()
            .expect("compile click adapters")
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
        Input {
            event_type: [1, 1, 2, 0][self.next(4) as usize],
            timestamp: [0, 1, 2, u32::MAX][self.next(4) as usize],
            button: self.next(5),
            resize_button: self.next(5) as i32 - 1,
            menu_button: self.next(5) as i32 - 1,
            event_modifiers: self.next(16),
            grab_modifiers: self.next(16),
            flags: self.next(64) | if self.next(6) == 1 { 64 } else { 0 },
            focus_result: self.next(3),
            x: self.next(101) as f32 - 50.0,
            y: self.next(101) as f32 - 50.0,
        }
    }
}

fn run(probe: Probe, input: &Input) -> Output {
    let mut output = Output::default();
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
        // SAFETY: This symbol is the matching C function.
        unsafe { std::mem::transmute::<*mut c_void, Probe>(symbol) }
    };
    let original = load(c"original_probe");
    let fork = load(c"fork_probe");
    let mut generator = Generator(SEED);
    for _ in 0..CASES {
        let input = generator.input();
        assert_eq!(run(original, &input), run(fork, &input), "{input:?}");
    }

    let mut input = Input {
        event_type: 1,
        timestamp: 9,
        button: 1,
        resize_button: 2,
        menu_button: 3,
        event_modifiers: 2,
        grab_modifiers: 2,
        flags: 4 | 32,
        focus_result: 3,
        x: 0.0,
        y: 0.0,
    };
    let original_nested = run(original, &input);
    let fork_nested = run(fork, &input);
    assert_eq!(&original_nested.events[..3], &[10, 20, 50]);
    assert_eq!(&fork_nested.events[..2], &[10, 20]);
    assert_eq!(fork_nested.count, 2, "stale move must not start");
    input.focus_result = 4;
    let original_removed = run(original, &input);
    let fork_removed = run(fork, &input);
    assert_eq!(&original_removed.events[..3], &[10, 20, 50]);
    assert_eq!(&fork_removed.events[..1], &[10]);
    assert_eq!(
        fork_removed.count, 1,
        "removed target cannot be pinged or moved"
    );
    input.focus_result = 5;
    input.flags |= 128 | 256;
    assert_eq!(run(original, &input), run(fork, &input));
    // SAFETY: No probe calls follow closing this live handle.
    assert_eq!(unsafe { dlclose(handle) }, 0);
    println!("{CASES} generated click and touch traces matched Mutter 51.1 (seed {SEED:#x})");
    println!(
        "Intentional differences: stale move suppressed after nested focus and removed target"
    );
}

const HEADER: &str = r#"
#include <glib-object.h>
#include <stdint.h>

typedef struct {
  guint event_type, timestamp, button;
  int resize_button, menu_button;
  guint event_modifiers, grab_modifiers, flags, focus_result;
  float x, y;
} Input;
typedef struct { guint events[16], count, stop; } Output;
typedef struct { int x, y, width, height; } MtkRectangle;
typedef guint ClutterModifierType;
typedef guint ClutterEventType;
typedef guint MetaGrabOp;
typedef Input ClutterEvent;
typedef void ClutterStage;
typedef void ClutterBackend;
typedef void ClutterSprite;
typedef void ClutterInputDevice;
typedef void MetaContext;
typedef void MetaBackend;
typedef struct _MetaWindow MetaWindow;
typedef struct {
  MetaWindow *focus_window;
  guint64 generation;
  gboolean closing;
} MetaDisplay;
struct _MetaWindow {
  MetaDisplay *display;
  const char *desc;
  guint type;
  gboolean unmanaging, override_redirect, has_resize_func, has_move_func;
};
enum { CLUTTER_BUTTON_PRESS = 1, CLUTTER_TOUCH_BEGIN = 2, CLUTTER_BUTTON_PRIMARY = 1 };
enum { CLUTTER_EVENT_PROPAGATE, CLUTTER_EVENT_STOP, META_WINDOW_DOCK, META_WINDOW_MENU_WM };
enum {
  META_GRAB_OP_WINDOW_BASE = 1, META_GRAB_OP_MOVING = 2,
  META_GRAB_OP_WINDOW_FLAG_UNCONSTRAINED = 4,
  META_GRAB_OP_WINDOW_DIR_WEST = 8, META_GRAB_OP_WINDOW_DIR_EAST = 16,
  META_GRAB_OP_WINDOW_DIR_NORTH = 32, META_GRAB_OP_WINDOW_DIR_SOUTH = 64
};
static void discard_ref (void *object) {}
G_DEFINE_AUTOPTR_CLEANUP_FUNC (MetaWindow, discard_ref)
static void discard_gobject_ref (GObject **object) { *object = NULL; }
#undef G_OBJECT
#define G_OBJECT(object) ((GObject *) (object))
#define glib_autoptr_cleanup_GObject discard_gobject_ref
#undef g_object_ref
#define g_object_ref(object) (object)
#define CLUTTER_STAGE(object) (object)
#define meta_topic(...) ((void) 0)

static const Input *input;
static Output *output;
static MetaDisplay display;
static MetaWindow target, modal, other;

static void record (guint event) {
  g_assert (output->count < G_N_ELEMENTS (output->events));
  output->events[output->count++] = event;
}
static MetaContext *meta_display_get_context (MetaDisplay *display) { return display; }
static MetaBackend *meta_context_get_backend (MetaContext *context) { return context; }
static ClutterStage *meta_backend_get_stage (MetaBackend *backend) { return backend; }
static ClutterBackend *meta_backend_get_clutter_backend (MetaBackend *backend) { return backend; }
static ClutterEventType clutter_event_type (const ClutterEvent *event) { return event->event_type; }
static guint32 clutter_event_get_time (const ClutterEvent *event) { return event->timestamp; }
static guint clutter_event_get_button (const ClutterEvent *event) { return event->button; }
static ClutterModifierType clutter_event_get_state (const ClutterEvent *event) {
  return event->event_modifiers;
}
static ClutterInputDevice *clutter_event_get_source_device (const ClutterEvent *event) { return NULL; }
static void clutter_event_get_coords (const ClutterEvent *event, float *x, float *y) {
  *x = event->x;
  *y = event->y;
}
static ClutterSprite *clutter_backend_get_sprite (ClutterBackend *backend, ClutterStage *stage,
                                                  const ClutterEvent *event) { return NULL; }
static guint64 meta_display_get_focus_operation (MetaDisplay *d) { return d->generation; }
static inline MetaWindow *meta_display_get_focus_window (MetaDisplay *d) { return d->focus_window; }
gboolean gr8_focus_request_owns_effects (guint64, guint64, gboolean);
static MetaWindow *get_modal_transient (MetaWindow *window) { return &modal; }
static gboolean meta_window_transient_can_focus (MetaWindow *window) { return TRUE; }
static gboolean meta_window_is_focus_async (MetaWindow *window) { return (input->flags & 256) != 0; }
static void meta_window_focus (MetaWindow *window, guint32 timestamp) {
  g_assert (timestamp == input->timestamp);
  record (10);
  switch (input->focus_result) {
  case 0:
    break;
  case 1:
    display.generation++;
    display.focus_window = window;
    break;
  case 2:
    display.generation++;
    display.focus_window = &modal;
    break;
  case 3:
    display.generation += 2;
    display.focus_window = &other;
    break;
  case 4:
    window->unmanaging = TRUE;
    break;
  case 5:
    display.generation++;
    display.focus_window = NULL;
    break;
  }
}
static void meta_window_check_alive (MetaWindow *window, guint32 timestamp) {
  g_assert (timestamp == input->timestamp);
  record (20);
}
static ClutterModifierType meta_display_get_compositor_modifiers (MetaDisplay *display) {
  return input->grab_modifiers;
}
static gboolean meta_window_shortcuts_inhibited (MetaWindow *window, ClutterInputDevice *source) {
  return (input->flags & 8) != 0;
}
static gboolean meta_prefs_get_raise_on_click (void) { return (input->flags & 4) != 0; }
static int meta_prefs_get_mouse_button_resize (void) { return input->resize_button; }
static int meta_prefs_get_mouse_button_menu (void) { return input->menu_button; }
static void meta_window_raise (MetaWindow *window) { record (30); }
static void meta_window_get_frame_rect (MetaWindow *window, MtkRectangle *frame) {
  *frame = (MtkRectangle) { -30, -30, 60, 60 };
}
static void meta_window_show_menu (MetaWindow *window, guint menu, int x, int y) {
  g_assert (menu == META_WINDOW_MENU_WM && x == (int) input->x && y == (int) input->y);
  record (40);
}
static gboolean meta_window_begin_grab_op (MetaWindow *window, MetaGrabOp op, ClutterSprite *sprite,
                                           guint32 timestamp, void *target) {
  g_assert (timestamp == input->timestamp);
  record (50);
  record (op);
  return TRUE;
}
"#;

const BODY: &str = r#"
void run_probe (const Input *test, Output *result)
{
  input = test;
  output = result;
  display = (MetaDisplay) {
    .focus_window = &other,
    .generation = G_MAXUINT64,
  };
  other.unmanaging = (input->flags & 128) != 0;
  target = (MetaWindow) {
    .display = &display,
    .desc = "fixture",
    .type = input->flags & 1 ? META_WINDOW_DOCK : 0,
    .override_redirect = (input->flags & 2) != 0,
    .has_resize_func = (input->flags & 16) != 0,
    .has_move_func = (input->flags & 32) != 0,
    .unmanaging = (input->flags & 64) != 0,
  };
  output->stop = meta_window_handle_ungrabbed_event (&target, input);
}
"#;
