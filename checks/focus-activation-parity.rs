// SPDX-License-Identifier: GPL-2.0-or-later
//! Compare pinned Mutter focus timestamp decisions and activation effects with GR8.

use std::ffi::{CStr, CString, c_int, c_uint, c_void};
use std::fs;
use std::path::Path;
use std::process::Command;

const REFERENCE: &str = "9134e3a5869ce232bf95b77519005865747ba603";
const TIMES: [u32; 14] = [
    0,
    1,
    2,
    20,
    99,
    100,
    0x7fff_fffe,
    0x7fff_ffff,
    0x8000_0000,
    0x8000_0001,
    0x8000_0002,
    0xffff_fffd,
    0xffff_fffe,
    u32::MAX,
];

#[repr(C)]
#[derive(Clone, Copy, Debug)]
struct Activation {
    timestamp: u32,
    last_user_time: u32,
    source: c_uint,
    flags: c_uint,
    requested_workspace: c_uint,
    window_workspace: c_uint,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
struct Clocks {
    last_focus: u32,
    last_user: u32,
    timestamp: u32,
    window_times: [u32; 2],
    flags: c_uint,
}

#[repr(C)]
#[derive(Debug, Default, PartialEq, Eq)]
struct Trace {
    length: c_uint,
    events: [[c_uint; 3]; 16],
}

const FIXTURE_TYPES: &str = r#"
#include <assert.h>
#include <stddef.h>
#include <stdint.h>

typedef uint32_t guint32;
typedef uint64_t guint64;
typedef unsigned int guint;
typedef int gboolean;
#define TRUE 1
#define FALSE 0
#define META_CURRENT_TIME 0
#define META_CLIENT_TYPE_PAGER 2
#define g_assert_not_reached() __builtin_unreachable ()
typedef guint MetaClientType;
"#;

const FIXTURE: &str = r#"
typedef struct { guint id; } MetaWorkspace;
typedef struct { MetaWorkspace *active_workspace; } MetaWorkspaceManager;
static MetaWorkspace *meta_workspace_manager_get_active_workspace (MetaWorkspaceManager *manager) {
  return manager->active_workspace;
}
typedef struct {
  guint32 last_focus_time, last_user_time;
  MetaWorkspaceManager *workspace_manager;
  Gr8DisplayTimestamps timestamps;
} MetaDisplay;
typedef MetaDisplay MetaDisplayPrivate;
typedef struct {
  MetaDisplay *display;
  MetaWorkspace *workspace;
  void *transient_for;
  const char *desc;
  gboolean unmanaging, on_all_workspaces;
  gboolean net_wm_user_time_set, override_redirect;
  guint32 net_wm_user_time;
  guint index;
} MetaWindow;

static inline void *meta_window_get_transient_for (MetaWindow *window) {
  return window->transient_for;
}

typedef struct _GSList { void *data; struct _GSList *next; } GSList;
typedef struct {
  guint32 timestamp, last_user_time;
  guint source, flags, requested_workspace, window_workspace;
} Activation;
typedef struct {
  guint32 last_focus, last_user, timestamp, window_times[2];
  guint flags;
} Clocks;
typedef struct { guint length, events[16][3]; } Trace;
static Trace *trace;
static guint flags;
static MetaWorkspace workspaces[] = {{0}, {1}, {2}, {3}};

enum {
  UNMANAGING = 1 << 0,
  TRANSIENT = 1 << 1,
  STICKY = 1 << 2,
  RAISE_ON_CLICK = 1 << 3,
  SWITCH_ACTIVE_ON_USER_TIME = 1 << 4,
  MOVE_ON_UNMINIMIZE = 1 << 5,
  MOVE_ON_RAISE = 1 << 6,
};
enum {
  WARNING = 1, ACTIVATION_REQUEST, STALE_REQUEST, FOCUSING,
  ROUNDTRIP, USER_TIME, LEAVE_DESKTOP, ATTENTION, MOVE, UNMINIMIZE,
  RAISE, FOCUS, ACTIVATE_WORKSPACE, STICKY_MOUSE_FOCUS, CHECK_ALIVE,
  CLOCK_LOG, CLOCK_NOTIFY, CLOCK_DISPLAY, CLOCK_WINDOW,
};

static void emit (guint event, guint first, guint second) {
  guint i = trace->length++;
  assert (i < 16);
  trace->events[i][0] = event;
  trace->events[i][1] = first;
  trace->events[i][2] = second;
}

static MetaDisplay *clock_display;
static gboolean clock_original;
static GSList *clock_windows;
static void (*clock_nested_user_time) (MetaWindow *, guint32);
static guint32 clock_nested_timestamp;

static MetaDisplayPrivate *meta_display_get_instance_private (MetaDisplay *display) {
  return display;
}

static void init_display (MetaDisplay *display, guint32 last_focus, guint32 last_user) {
  display->last_focus_time = last_focus;
  display->last_user_time = last_user;
  gr8_display_timestamps_init (&display->timestamps, last_user);
  gr8_display_timestamps_set_focus (&display->timestamps, last_focus);
}

static guint32 clock_focus (void) {
  return clock_original ? clock_display->last_focus_time
    : gr8_display_timestamps_last_focus (&clock_display->timestamps);
}

static guint32 clock_user (void) {
  return clock_original ? clock_display->last_user_time
    : gr8_display_timestamps_last_user (&clock_display->timestamps);
}

static void record_topic (const char *format) {
  if (clock_display) {
    emit (CLOCK_LOG, clock_focus (), clock_user ());
    if (clock_nested_user_time && format[0] == 'l' && format[5] == 'f') {
      void (*nested) (MetaWindow *, guint32) = clock_nested_user_time;
      clock_nested_user_time = NULL;
      nested (clock_windows->next->data, clock_nested_timestamp);
    }
  } else {
    emit (format[0] == '_' ? ACTIVATION_REQUEST :
          format[0] == 'l' ? STALE_REQUEST : FOCUSING, 0, 0);
  }
}

#define META_LIST_DEFAULT 0
#define G_OBJECT(window) (window)
#define g_return_if_fail(condition) do { if (!(condition)) return; } while (0)
#define g_object_notify_by_pspec(window, pspec) emit (CLOCK_NOTIFY, (window)->index, clock_user ())
#define g_warning(...) emit (WARNING, 0, 0)
#define meta_topic(topic, format, ...) record_topic (format)

static GSList *meta_display_list_windows (MetaDisplay *display, int mode) {
  assert (display == clock_display && mode == META_LIST_DEFAULT);
  return clock_windows;
}

static void g_slist_free (GSList *list) {
  assert (list == clock_windows);
}

static guint32 meta_display_get_current_time_roundtrip (MetaDisplay *display) {
  (void) display;
  emit (ROUNDTRIP, 123, 0);
  return 123;
}
static void activation_user_time (MetaWindow *window, guint32 timestamp) {
  emit (USER_TIME, timestamp, 0);
  if (flags & SWITCH_ACTIVE_ON_USER_TIME)
    window->display->workspace_manager->active_workspace = &workspaces[2];
}
static void maybe_leave_show_desktop_mode (MetaWindow *window) {
  (void) window;
  emit (LEAVE_DESKTOP, 0, 0);
}
static void meta_window_set_demands_attention (MetaWindow *window) {
  (void) window;
  emit (ATTENTION, 0, 0);
}
static gboolean meta_window_located_on_workspace (MetaWindow *window, MetaWorkspace *workspace) {
  return window->on_all_workspaces || window->workspace == workspace;
}
static void meta_window_change_workspace (MetaWindow *window, MetaWorkspace *workspace) {
  emit (MOVE, workspace->id, 0);
  window->workspace = workspace;
}
static void unminimize_window_and_all_transient_parents (MetaWindow *window) {
  emit (UNMINIMIZE, 0, 0);
  if (flags & MOVE_ON_UNMINIMIZE)
    window->workspace = &workspaces[3];
}
static gboolean meta_prefs_get_raise_on_click (void) {
  return (flags & RAISE_ON_CLICK) != 0;
}
static void meta_window_raise (MetaWindow *window) {
  emit (RAISE, 0, 0);
  if (flags & MOVE_ON_RAISE)
    window->workspace = &workspaces[3];
}
static void meta_window_focus (MetaWindow *window, guint32 timestamp) {
  emit (FOCUS, window->workspace->id, timestamp);
}
static void meta_workspace_activate_with_focus (MetaWorkspace *workspace,
                                                 MetaWindow *window, guint32 timestamp) {
  (void) window;
  emit (ACTIVATE_WORKSPACE, workspace->id, timestamp);
}
static void meta_display_maybe_update_sticky_mouse_focus (MetaDisplay *display) {
  (void) display;
  emit (STICKY_MOUSE_FOCUS, 0, 0);
}
static void meta_window_check_alive (MetaWindow *window, guint32 timestamp) {
  (void) window;
  emit (CHECK_ALIVE, timestamp, 0);
}
"#;

const ARCHIVED_COMPARATOR: &str = r#"
gboolean reference_before_32 (guint32 first, guint32 second) {
  return XSERVER_TIME_IS_BEFORE (first, second);
}
gboolean reference_before_64 (guint64 first, guint64 second) {
  return XSERVER_TIME_IS_BEFORE (first, second);
}
"#;

const DRIVERS: &str = r#"
gboolean port_before (guint64 first, guint64 second) {
  return XSERVER_TIME_IS_BEFORE (first, second);
}

void focus_timestamp (gboolean original, guint32 timestamp,
                      guint32 last_focus, guint32 last_user, Trace *result) {
  MetaDisplay display = {0};
  init_display (&display, last_focus, last_user);
  trace = result;
  gboolean rejected = original ? reference_timestamp_too_old (&display, &timestamp)
                               : port_timestamp_too_old (&display, &timestamp);
  emit (0, timestamp, rejected);
}

void activate (gboolean original, const Activation *input, Trace *result) {
  MetaWorkspaceManager workspace_manager = {&workspaces[1]};
  MetaDisplay display = {.workspace_manager = &workspace_manager};
  init_display (&display, 0, input->last_user_time);
  MetaWindow window = {
    .display = &display,
    .workspace = &workspaces[input->window_workspace],
    .transient_for = (input->flags & TRANSIENT) ? &display : NULL,
    .desc = "window",
    .unmanaging = (input->flags & UNMANAGING) != 0,
    .on_all_workspaces = (input->flags & STICKY) != 0,
  };
  trace = result;
  flags = input->flags;
  MetaWorkspace *requested = input->requested_workspace ? &workspaces[input->requested_workspace]
                                                        : NULL;
  if (original)
    reference_activate (&window, input->timestamp, input->source, requested);
  else
    port_activate (&window, input->timestamp, input->source, requested);
}

void timestamps (gboolean original, const Clocks *input, Trace *result) {
  MetaDisplay display = {0};
  MetaWindow windows[2];
  GSList nodes[2];
  init_display (&display, input->last_focus, input->last_user);
  for (guint i = 0; i < 2; i++) {
    windows[i] = (MetaWindow) {
      .display = &display, .desc = "window", .index = i,
      .net_wm_user_time = input->window_times[i],
      .net_wm_user_time_set = (input->flags & (1u << i)) != 0,
    };
    nodes[i] = (GSList) {&windows[i], i == 0 ? &nodes[1] : NULL};
  }
  trace = result;
  clock_display = &display;
  clock_original = original;
  clock_windows = nodes;

  if (input->flags & 8) {
    clock_nested_user_time = original ? reference_window_user_time : port_window_user_time;
    clock_nested_timestamp = input->last_focus;
  }

  if (input->flags & 4) {
    if (original)
      reference_sanity_check (&display, input->timestamp);
    else
      port_sanity_check (&display, input->timestamp);
  } else {
    if (original)
      reference_window_user_time (&windows[0], input->timestamp);
    else
      port_window_user_time (&windows[0], input->timestamp);
  }

  emit (CLOCK_DISPLAY, clock_focus (), clock_user ());
  for (guint i = 0; i < 2; i++)
    emit (CLOCK_WINDOW, windows[i].net_wm_user_time, windows[i].net_wm_user_time_set);
  assert (!clock_nested_user_time);
  clock_display = NULL;
  clock_windows = NULL;
}
"#;

fn archived(path: &str) -> String {
    let output = Command::new("git")
        .args(["show", &format!("{REFERENCE}:src/core/{path}")])
        .output()
        .expect("run git show");
    assert!(output.status.success(), "missing pinned Mutter {path}");
    String::from_utf8(output.stdout).expect("UTF-8 upstream source")
}

fn from_marker<'a>(source: &'a str, marker: &str) -> &'a str {
    &source[source
        .find(marker)
        .unwrap_or_else(|| panic!("missing {marker}"))..]
}

fn definition<'a>(source: &'a str, marker: &str, name: &str) -> &'a str {
    let start = from_marker(source, marker);
    let function = from_marker(start, name);
    let end = function.find("\n}\n").expect("end of C definition") + 2;
    &start[..start.len() - function.len() + end]
}

fn build_adapter() -> CString {
    const TIMESTAMP: &str = "static gboolean\nmeta_display_timestamp_too_old (";
    const ACTIVATE: &str = "\nvoid\nmeta_window_activate_full (";
    const SANITY: &str = "\nvoid\nmeta_display_sanity_check_timestamps (";
    const SET_USER_TIME: &str = "\nvoid\nmeta_window_set_user_time (";
    const GET_USER_TIME: &str = "\nguint32\nmeta_display_get_last_user_time (";
    const NOTE_USER_TIME: &str = "\nvoid\nmeta_display_note_user_time (";
    let original_header = archived("display-private.h");
    let original_display = archived("display.c");
    let original_window = archived("window.c");
    let port_header = fs::read_to_string("mutter/src/core/display-private.h").unwrap();
    let port_display = fs::read_to_string("mutter/src/core/display.c").unwrap();
    let port_window = fs::read_to_string("mutter/src/core/window.c").unwrap();
    let declarations = from_marker(
        &port_display,
        "typedef struct\n{\n  guint32 private_storage[2];\n} Gr8DisplayTimestamps;",
    );
    let user_clock = "void gr8_display_timestamps_note_user";
    let (clocks, tail) = declarations.split_once(user_clock).expect(user_clock);
    let (parameters, _) = tail.split_once(';').expect("end of user clock declaration");
    let clocks = format!("{clocks}{user_clock}{parameters};");
    let comparer = |source: &str, marker: &str| {
        from_marker(source, marker)
            .split_once("\nMetaDisplay * meta_display_new")
            .expect("end of comparator declarations")
            .0
            .to_owned()
    };
    let source = format!(
        "{FIXTURE_TYPES}\n{clocks}\n{FIXTURE}\n{}\n{ARCHIVED_COMPARATOR}\n\
         #define meta_display_timestamp_too_old reference_timestamp_too_old\n{}\n\
         #define meta_window_set_user_time activation_user_time\n\
         #define meta_window_activate_full reference_activate\n{}\n#undef meta_window_set_user_time\n\
         #define meta_window_set_user_time reference_window_user_time\n{}\n\
         #define meta_display_sanity_check_timestamps reference_sanity_check\n{}\n\
         #undef meta_display_timestamp_too_old\n#undef meta_window_activate_full\n\
         #undef meta_window_set_user_time\n#undef meta_display_sanity_check_timestamps\n\
         #undef XSERVER_TIME_IS_BEFORE\n#undef XSERVER_TIME_IS_BEFORE_ASSUMING_REAL_TIMESTAMPS\n{}\n\
         #define meta_display_timestamp_too_old port_timestamp_too_old\n{}\n\
         {}\n{}\n\
         #define meta_window_set_user_time activation_user_time\n\
         #define meta_window_activate_full port_activate\n{}\n#undef meta_window_set_user_time\n\
         #define meta_window_set_user_time port_window_user_time\n{}\n\
         #define meta_display_sanity_check_timestamps port_sanity_check\n{}\n{DRIVERS}",
        comparer(
            &original_header,
            "#define XSERVER_TIME_IS_BEFORE_ASSUMING_REAL_TIMESTAMPS"
        ),
        definition(&original_display, TIMESTAMP, TIMESTAMP),
        definition(&original_window, ACTIVATE, ACTIVATE),
        definition(&original_window, SET_USER_TIME, SET_USER_TIME),
        definition(&original_display, SANITY, SANITY),
        comparer(
            &port_header,
            "__attribute__ ((visibility (\"hidden\")))\ngboolean gr8_xserver_time_is_before"
        ),
        definition(
            &port_display,
            "enum\n{\n  GR8_FOCUS_TIMESTAMP_ACCEPT,",
            TIMESTAMP
        ),
        definition(&port_display, GET_USER_TIME, GET_USER_TIME),
        definition(&port_display, NOTE_USER_TIME, NOTE_USER_TIME),
        definition(
            &port_window,
            "enum\n{\n  GR8_ACTIVATION_TIMESTAMP_ALLOW_SWITCH,",
            ACTIVATE
        ),
        definition(&port_window, SET_USER_TIME, SET_USER_TIME),
        definition(&port_display, SANITY, SANITY),
    );

    let directory = Path::new("build/focus-activation-parity");
    fs::create_dir_all(directory).expect("prepare ignored build directory");
    let code = directory.join("comparison.c");
    let library = directory.join("comparison.so");
    fs::write(&code, source).expect("write native comparison adapter");
    let gobject = Command::new("pkg-config")
        .args(["--libs", "gobject-2.0"])
        .output()
        .expect("run pkg-config");
    assert!(gobject.status.success(), "find GObject development files");
    let gobject_link_flags = String::from_utf8(gobject.stdout).expect("pkg-config flags");
    let status = Command::new(std::env::var_os("CC").unwrap_or_else(|| "cc".into()))
        .args([
            "-std=c17",
            "-Wall",
            "-Wextra",
            "-Werror",
            "-O2",
            "-shared",
            "-fPIC",
            "-Wl,-z,defs",
        ])
        .arg(&code)
        .arg("build/mutter/src/gr8-placement.o")
        .args(gobject_link_flags.split_whitespace())
        .args(["-lm", "-o"])
        .arg(&library)
        .status()
        .expect("run native compiler");
    assert!(
        status.success(),
        "build activation reference and port adapter"
    );
    CString::new(library.as_os_str().as_encoded_bytes()).expect("library path")
}

unsafe extern "C" {
    fn dlopen(name: *const std::ffi::c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const std::ffi::c_char) -> *mut c_void;
    fn dlclose(handle: *mut c_void) -> c_int;
}

fn main() {
    let path = build_adapter();
    // SAFETY: The native fixture exists at this C path. The handle is used
    // synchronously and stays open until after the last function call.
    let library = unsafe { dlopen(path.as_ptr(), 2) };
    assert!(!library.is_null(), "open activation comparison library");
    let symbol = |name: &CStr| {
        // SAFETY: The library owns these exported fixture functions.
        let address = unsafe { dlsym(library, name.as_ptr()) };
        assert!(!address.is_null(), "missing {name:?}");
        address
    };
    type Before32 = unsafe extern "C" fn(u32, u32) -> c_int;
    type Before64 = unsafe extern "C" fn(u64, u64) -> c_int;
    type FocusTimestamp = unsafe extern "C" fn(c_int, u32, u32, u32, *mut Trace);
    type Activate = unsafe extern "C" fn(c_int, *const Activation, *mut Trace);
    type Timestamps = unsafe extern "C" fn(c_int, *const Clocks, *mut Trace);
    // SAFETY: These types match the fixture signatures. Every call passes live
    // plain data and fresh result storage; the fixture is single-threaded.
    let (reference_before_32, reference_before_64, port_before, focus_timestamp, activate) = unsafe {
        (
            std::mem::transmute::<*mut c_void, Before32>(symbol(c"reference_before_32")),
            std::mem::transmute::<*mut c_void, Before64>(symbol(c"reference_before_64")),
            std::mem::transmute::<*mut c_void, Before64>(symbol(c"port_before")),
            std::mem::transmute::<*mut c_void, FocusTimestamp>(symbol(c"focus_timestamp")),
            std::mem::transmute::<*mut c_void, Activate>(symbol(c"activate")),
        )
    };
    // SAFETY: The type matches `timestamps` in the same fixture.
    let timestamps =
        unsafe { std::mem::transmute::<*mut c_void, Timestamps>(symbol(c"timestamps")) };
    let compare_time = |first: u32, second: u32| {
        // SAFETY: Both functions take integer values only.
        unsafe {
            assert_eq!(
                port_before(first.into(), second.into()),
                reference_before_32(first, second),
                "X time {first:#010x}, {second:#010x}"
            );
        }
    };
    let compare_focus = |timestamp: u32, last_focus: u32, last_user: u32| {
        let mut reference = Trace::default();
        let mut port = Trace::default();
        // SAFETY: Each call writes only inside its scoped result.
        unsafe {
            focus_timestamp(1, timestamp, last_focus, last_user, &mut reference);
            focus_timestamp(0, timestamp, last_focus, last_user, &mut port);
        }
        assert_eq!(
            port, reference,
            "focus time {timestamp:#010x}, {last_focus:#010x}, {last_user:#010x}"
        );
    };
    for first in TIMES {
        for second in TIMES {
            compare_time(first, second);
            for last_user in TIMES {
                compare_focus(first, second, last_user);
            }
        }
    }
    let widened = [
        0,
        1,
        0x7fff_ffff,
        u64::from(u32::MAX),
        1 << 32,
        50u64.wrapping_sub(100),
    ];
    for first in widened {
        for second in widened {
            // SAFETY: Both functions take integer values only.
            unsafe {
                assert_eq!(
                    port_before(first, second),
                    reference_before_64(first, second)
                );
            }
        }
    }
    let mut seed = 0xa82f_a249u32;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed
    };
    for _ in 0..16_384 {
        let first = next();
        let second = next();
        compare_time(first, second);
        compare_focus(first, second, next());
    }

    let mut activation_cases = 0;
    for (timestamp, last_user_time) in [
        (0, 99),
        (1, 2),
        (20, 20),
        (20, 19),
        (1, 0x8000_0000),
        (u32::MAX, 1),
    ] {
        for source in 0..=2 {
            for flags in 0..128 {
                for requested_workspace in 0..=2 {
                    for window_workspace in 1..=2 {
                        let input = Activation {
                            timestamp,
                            last_user_time,
                            source,
                            flags,
                            requested_workspace,
                            window_workspace,
                        };
                        let mut reference = Trace::default();
                        let mut port = Trace::default();
                        // SAFETY: Both input and result stay live through the synchronous call.
                        unsafe {
                            activate(1, &input, &mut reference);
                            activate(0, &input, &mut port);
                        }
                        assert_eq!(port, reference, "activation {input:?}");
                        activation_cases += 1;
                    }
                }
            }
        }
    }

    let compare_clocks = |input: Clocks| {
        let mut reference = Trace::default();
        let mut port = Trace::default();
        // SAFETY: Both synchronous calls use their own result and the same live input.
        unsafe {
            timestamps(1, &input, &mut reference);
            timestamps(0, &input, &mut port);
        }
        assert_eq!(port, reference, "display clocks {input:?}");
    };
    let mut clock_cases = 0;
    for (i, timestamp) in TIMES.into_iter().enumerate() {
        for last_focus in TIMES {
            for last_user in TIMES {
                for flags in 0..8 {
                    compare_clocks(Clocks {
                        last_focus,
                        last_user,
                        timestamp,
                        window_times: [TIMES[(i + 1) % TIMES.len()], TIMES[(i + 7) % TIMES.len()]],
                        flags,
                    });
                    clock_cases += 1;
                }
            }
        }
    }
    for _ in 0..4096 {
        compare_clocks(Clocks {
            last_focus: next(),
            last_user: next(),
            timestamp: next(),
            window_times: [next(), next()],
            flags: next() % 8,
        });
        clock_cases += 1;
    }
    // The focus rewind diagnostic runs a callback that advances the user clock.
    // Recovery must check that clock only after finishing the focus rewind.
    compare_clocks(Clocks {
        last_focus: 200,
        last_user: 50,
        timestamp: 100,
        window_times: [45, 25],
        flags: 15,
    });
    clock_cases += 1;
    // SAFETY: No subsequent call uses the handle or any of its functions.
    assert_eq!(unsafe { dlclose(library) }, 0);
    println!(
        "Focus parity: {} X timestamp pairs, {} display focus timestamps, {activation_cases} ordered activation traces, {clock_cases} ordered display clock traces",
        TIMES.len().pow(2) + widened.len().pow(2) + 16_384,
        TIMES.len().pow(3) + 16_384
    );
}
