// SPDX-License-Identifier: GPL-2.0-or-later

//! Compare X11 window property publication and requests with pinned Mutter.

#[path = "../mutter/src/x11/window-property-publication.rs"]
mod publication;

use publication::{ActionAtoms, StateAtoms, StateEffect};
use publication::{RequestFacts, RequestPhase, StateRequest, apply_state_request};
use publication::{
    gr8_x11_allowed_action_atoms, gr8_x11_publish_net_wm_state, gr8_x11_wm_state_value, state_atoms,
};
use std::{
    ffi::{CString, c_char, c_int, c_uint, c_ulong, c_void},
    fs, mem,
    path::Path,
    process::Command,
};

const STATE: StateAtoms = StateAtoms {
    modal: 17,
    skip_pager: 3,
    skip_taskbar: 29,
    maximized_horz: 5,
    maximized_vert: 13,
    fullscreen: 7,
    hidden: 37,
    above: 19,
    below: 31,
    demands_attention: 41,
    sticky: 11,
    focused: 23,
};

const ACTION: ActionAtoms = ActionAtoms {
    move_window: 43,
    resize: 53,
    fullscreen: 47,
    minimize: 61,
    maximize_horz: 67,
    maximize_vert: 59,
    change_desktop: 73,
    close: 79,
    above: 71,
    below: 83,
};

// SAFETY: Linux loader APIs with a live local shared library and C strings.
#[link(name = "dl")]
unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(library: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlclose(library: *mut c_void) -> c_int;
}

fn excerpt<'a>(content: &'a str, from: &str, until: &str) -> &'a str {
    let (_, after) = content.split_once(from).expect("archived start");
    after.split_once(until).expect("archived end").0
}

fn fixture() -> CString {
    let directory = Path::new("build/x11-window-property-parity");
    fs::create_dir_all(directory).unwrap();
    let source = directory.join("original.c");
    let library = directory.join("original.so");
    let archive = Command::new("git")
        .args(["show", "9134e3a58:src/x11/window-x11.c"])
        .output()
        .expect("read archived Mutter source");
    assert!(archive.status.success());
    let archive = String::from_utf8(archive.stdout).unwrap();
    let state_start = "  i = 0;\n  if (priv->wm_state_modal)";
    let action_start = "  i = 0;\n  if (window->has_move_func)";
    let wm_start = "meta_window_x11_set_wm_state (MetaWindow *window)\n{";
    let request_start = "      if (first == x11_display->atom__NET_WM_STATE_FULLSCREEN ||";
    let state = excerpt(&archive, state_start, "  meta_topic");
    let action = excerpt(&archive, action_start, "  g_assert");
    let wm_state = excerpt(&archive, wm_start, "  set_wm_state_on_xwindow");
    let request = excerpt(&archive, request_start, "\n      return TRUE;");
    fs::write(
        &source,
        format!(
            "{HEADER}{STATE_FIXTURE}{state_start}{state}  return i;\n}}\n\
             {ACTION_FIXTURE}{action_start}{action}  return i;\n}}\n\
             {WM_FIXTURE}{wm_state}  return state;\n}}\n\
             {REQUEST_FIXTURE}{request_start}{request}\n}}\n"
        ),
    )
    .unwrap();
    assert!(
        Command::new(std::env::var_os("CC").unwrap_or_else(|| "cc".into()))
            .args([
                "-std=c17", "-shared", "-fPIC", "-Wall", "-Wextra", "-Werror"
            ])
            .arg(source)
            .arg("-o")
            .arg(&library)
            .status()
            .unwrap()
            .success()
    );
    CString::new(library.as_os_str().as_encoded_bytes()).unwrap()
}

const HEADER: &str = r#"
#include <X11/Xutil.h>
#define BIT(i) (!!(bits & (1u << (i))))
static const struct X11AtomTable {
  Atom atom__NET_WM_STATE_MODAL, atom__NET_WM_STATE_SKIP_PAGER, atom__NET_WM_STATE_SKIP_TASKBAR;
  Atom atom__NET_WM_STATE_MAXIMIZED_HORZ, atom__NET_WM_STATE_MAXIMIZED_VERT, atom__NET_WM_STATE_FULLSCREEN;
  Atom atom__NET_WM_STATE_HIDDEN, atom__NET_WM_STATE_ABOVE, atom__NET_WM_STATE_BELOW;
  Atom atom__NET_WM_STATE_DEMANDS_ATTENTION, atom__NET_WM_STATE_STICKY, atom__NET_WM_STATE_FOCUSED;
  Atom atom__NET_WM_ACTION_MOVE, atom__NET_WM_ACTION_RESIZE, atom__NET_WM_ACTION_FULLSCREEN;
  Atom atom__NET_WM_ACTION_MINIMIZE, atom__NET_WM_ACTION_MAXIMIZE_HORZ, atom__NET_WM_ACTION_MAXIMIZE_VERT;
  Atom atom__NET_WM_ACTION_CHANGE_DESKTOP, atom__NET_WM_ACTION_CLOSE;
  Atom atom__NET_WM_ACTION_ABOVE, atom__NET_WM_ACTION_BELOW;
} atom_table = {
  17, 3, 29, 5, 13, 7, 37, 19, 31, 41, 11, 23, 43, 53, 47, 61, 67, 59, 73, 79, 71, 83
};
static const struct X11AtomTable *x11_display = &atom_table;
#define meta_window_config_is_maximized_horizontally(config) BIT(3)
#define meta_window_config_is_maximized_vertically(config) BIT(4)
#define meta_window_is_fullscreen(window) BIT(5)
#define meta_window_showing_on_its_workspace(window) BIT(6)
#define meta_window_appears_focused(window) BIT(11)
"#;

const STATE_FIXTURE: &str = r#"
int archived_state(unsigned int bits, Atom data[12]) {
  const struct Modal { int wm_state_modal; } *priv = &(const struct Modal){BIT(0)};
  const struct WindowState {
    int skip_pager, skip_taskbar, wm_state_above, wm_state_below, wm_state_demands_attention, on_all_workspaces_requested;
  } *window = &(const struct WindowState){BIT(1), BIT(2), BIT(7), BIT(8), BIT(9), BIT(10)};
  int i;
"#;

const ACTION_FIXTURE: &str = r#"
int archived_actions(unsigned int bits, Atom data[10]) {
  const struct WindowActions {
    int has_move_func, has_resize_func, has_fullscreen_func, has_minimize_func, has_maximize_func, has_close_func;
  } *window = &(const struct WindowActions){BIT(0), BIT(1), BIT(2), BIT(3), BIT(4), BIT(5)};
  int i;
"#;

const WM_FIXTURE: &str = r#"
int archived_wm_state(int withdrawn, int iconic) {
  const struct IcccmState { int withdrawn, iconic; } *window = &(const struct IcccmState){withdrawn, iconic};
"#;

const REQUEST_FIXTURE: &str = r#"
#undef meta_window_is_fullscreen
#undef meta_window_config_is_maximized_horizontally
#define _NET_WM_STATE_ADD 1ul
#define _NET_WM_STATE_TOGGLE 2ul
#define META_MAXIMIZE_HORIZONTAL 1
#define META_MAXIMIZE_VERTICAL 2
#define META_QUEUE_MOVE_RESIZE 1
typedef int gboolean;
typedef unsigned int MetaMaximizeFlags;
typedef struct { unsigned int len, values[8]; } IncomingTrace;
typedef struct {
  int has_fullscreen_func, has_maximize_func, horizontal, wm_state_modal, skip_pager, skip_taskbar;
  int wm_state_skip_pager, wm_state_skip_taskbar, wm_state_below, wm_state_demands_attention;
  int on_all_workspaces_requested;
} RequestWindow;
#define EMIT(kind, value) (trace->values[trace->len++] = (kind) | ((unsigned)(value) << 8))
#define meta_window_is_fullscreen(window) BIT(0)
#define meta_window_config_is_maximized_horizontally(config) (window->horizontal)
#define meta_window_make_fullscreen(window) do { EMIT(1, 1); window->horizontal ^= BIT(13); } while (0)
#define meta_window_unmake_fullscreen(window) do { EMIT(1, 0); window->horizontal ^= BIT(13); } while (0)
#define meta_prefs_get_raise_on_click() BIT(4)
#define meta_window_raise(window) EMIT(2, 0)
#define meta_window_set_maximize_flags(window, directions) EMIT(3, (directions) | 4)
#define meta_window_set_unmaximize_flags(window, directions) EMIT(3, directions)
#define meta_window_x11_recalc_window_type(window) EMIT(4, window->wm_state_modal)
#define meta_window_queue(window, reason) EMIT(5, reason)
#define meta_window_recalc_features(window) do { \
  window->skip_pager = window->wm_state_skip_pager; \
  window->skip_taskbar = window->wm_state_skip_taskbar; \
  EMIT(6, window->skip_pager | (window->skip_taskbar << 1)); \
} while (0)
#define meta_window_x11_set_net_wm_state(window) \
  EMIT(7, window->wm_state_below | (window->skip_pager << 1) | (window->skip_taskbar << 2))
#define meta_window_make_above(window) EMIT(8, 1)
#define meta_window_unmake_above(window) EMIT(8, 0)
#define meta_window_update_layer(window) EMIT(9, window->wm_state_below)
#define meta_window_set_demands_attention(window) EMIT(10, 1)
#define meta_window_unset_demands_attention(window) EMIT(10, 0)
#define meta_window_stick(window) EMIT(11, 1)
#define meta_window_unstick(window) EMIT(11, 0)

void archived_request(unsigned long action, Atom first, Atom second, unsigned int bits,
                      IncomingTrace *trace) {
  RequestWindow model = {
    .has_fullscreen_func = BIT(1), .horizontal = BIT(2), .has_maximize_func = BIT(3),
    .wm_state_modal = BIT(5), .skip_pager = BIT(6), .skip_taskbar = BIT(7),
    .wm_state_demands_attention = BIT(8), .wm_state_below = BIT(9),
    .on_all_workspaces_requested = BIT(10), .wm_state_skip_pager = BIT(11),
    .wm_state_skip_taskbar = BIT(12)
  };
  RequestWindow *window = &model;
  RequestWindow *priv = &model;
"#;

#[derive(Debug, Default, PartialEq, Eq)]
#[repr(C)]
struct IncomingTrace {
    len: c_uint,
    values: [c_uint; 8],
}

impl IncomingTrace {
    fn record(&mut self, effect: c_uint, argument: c_uint) {
        self.values[self.len as usize] = effect | (argument << 8);
        self.len += 1;
    }
}

fn candidate_request(
    action: c_ulong,
    first: c_ulong,
    second: c_ulong,
    mut bits: u32,
) -> IncomingTrace {
    use StateRequest::*;

    let mut trace = IncomingTrace::default();
    let has = |bits: u32, bit: u32| bits & (1_u32 << bit) != 0;
    apply_state_request(action, first, second, STATE, |request, phase, axes| {
        let current = match request {
            Fullscreen => 0,
            Maximize => 2,
            Modal => 5,
            SkipPager => 6,
            SkipTaskbar => 7,
            Above | DemandsAttention => 8,
            Below => 9,
            Sticky => 10,
        };
        let allowed = match request {
            Fullscreen => has(bits, 1),
            Maximize => has(bits, 3),
            _ => true,
        };
        if matches!(phase, RequestPhase::Read) {
            return RequestFacts {
                live: 1,
                current: c_int::from(has(bits, current)),
                allowed: c_int::from(allowed),
                raise: c_int::from(has(bits, 4)),
            };
        }

        let enable = u32::from(matches!(phase, RequestPhase::Enable));
        match request {
            Fullscreen => {
                trace.record(1, enable);
                if has(bits, 13) {
                    bits ^= 1 << 2;
                }
            }
            Maximize if matches!(phase, RequestPhase::Raise) => trace.record(2, 0),
            Maximize => trace.record(3, axes | (enable << 2)),
            Modal => {
                trace.record(4, enable);
                trace.record(5, 1);
            }
            SkipPager | SkipTaskbar => {
                let hint = match request {
                    SkipPager => 11,
                    _ => 12,
                };
                bits = (bits & !(1 << hint)) | (enable << hint);
                let hints = (bits >> 11) & 3;
                bits = (bits & !(3 << 6)) | (hints << 6);
                trace.record(6, hints);
                trace.record(7, ((bits >> 9) & 1) | (hints << 1));
            }
            Above => trace.record(8, enable),
            Below => {
                trace.record(9, enable);
                trace.record(7, enable | (((bits >> 6) & 3) << 1));
            }
            DemandsAttention => trace.record(10, enable),
            Sticky => trace.record(11, enable),
        }
        RequestFacts {
            live: 1,
            ..RequestFacts::default()
        }
    });
    trace
}

type ArchivedRequest = unsafe extern "C" fn(c_ulong, c_ulong, c_ulong, c_uint, *mut IncomingTrace);

fn compare_requests(reference: ArchivedRequest) {
    let atoms = [
        0,
        STATE.fullscreen,
        STATE.maximized_horz,
        STATE.maximized_vert,
        STATE.modal,
        STATE.skip_pager,
        STATE.skip_taskbar,
        STATE.above,
        STATE.below,
        STATE.demands_attention,
        STATE.sticky,
        STATE.hidden,
        STATE.focused,
    ];
    let mut seed = 0x587a_ccd3_u32;
    for action in [0, 1, 2, 3, c_ulong::MAX] {
        for first in atoms {
            for second in atoms {
                for _ in 0..16 {
                    seed ^= seed << 13;
                    seed ^= seed >> 17;
                    seed ^= seed << 5;
                    let mut expected = IncomingTrace::default();
                    // SAFETY: The fixture reads these values and writes the trace.
                    unsafe { reference(action, first, second, seed, &mut expected) };
                    assert_eq!(
                        candidate_request(action, first, second, seed),
                        expected,
                        "action {action}, atoms {first}/{second}, seed {seed:#x}"
                    );
                }
            }
        }
    }

    let mut effects = Vec::new();
    apply_state_request(
        1,
        STATE.sticky,
        STATE.maximized_vert,
        STATE,
        |request, phase, axes| {
            effects.push((request as u32, phase as u32, axes));
            RequestFacts {
                live: c_int::from(!matches!(phase, RequestPhase::Raise)),
                allowed: 1,
                raise: 1,
                ..RequestFacts::default()
            }
        },
    );
    assert_eq!(
        effects,
        [
            (StateRequest::Maximize as u32, RequestPhase::Read as u32, 0),
            (StateRequest::Maximize as u32, RequestPhase::Raise as u32, 0),
        ]
    );
    println!("13,520 ordered X11 state requests match Mutter 51.1; retirement checked");
}

#[derive(Default)]
struct Dispatch {
    after_publish: u32,
    current: u32,
    effects: Vec<u32>,
}

unsafe extern "C" fn apply(
    context: *mut c_void,
    effect: StateEffect,
    atoms: *const c_ulong,
    count: c_int,
) -> c_uint {
    // SAFETY: The caller passes a uniquely owned fixture for the whole call.
    let dispatch = unsafe { &mut *context.cast::<Dispatch>() };
    dispatch.effects.push(effect as u32);
    if matches!(effect, StateEffect::Publish) {
        assert!(!atoms.is_null());
        assert_eq!(count, 1);
        // SAFETY: The Rust port supplied one readable selected atom.
        assert_eq!(unsafe { *atoms }, STATE.hidden);
        dispatch.current = dispatch.after_publish;
    } else {
        assert!(atoms.is_null());
        assert_eq!(count, 0);
    }
    dispatch.current
}

fn main() {
    let path = fixture();
    // SAFETY: The fixture defines the symbols with these exact C ABIs.
    unsafe {
        let library = dlopen(path.as_ptr(), 2);
        assert!(!library.is_null());
        let symbol = |name: &std::ffi::CStr| {
            let address = dlsym(library, name.as_ptr());
            assert!(!address.is_null(), "missing {name:?}");
            address
        };
        let reference_state: unsafe extern "C" fn(c_uint, *mut c_ulong) -> c_int =
            mem::transmute(symbol(c"archived_state"));
        let reference_actions: unsafe extern "C" fn(c_uint, *mut c_ulong) -> c_int =
            mem::transmute(symbol(c"archived_actions"));
        let reference_wm_state: unsafe extern "C" fn(c_int, c_int) -> c_int =
            mem::transmute(symbol(c"archived_wm_state"));
        let reference_request: ArchivedRequest = mem::transmute(symbol(c"archived_request"));

        for bits in 0..(1 << 12) {
            let mut reference = [0; 12];
            let count = reference_state(bits, reference.as_mut_ptr());
            let (selected, selected_count) = state_atoms(bits, &STATE);
            assert_eq!(selected_count, count, "{bits:#x}");
            assert_eq!(selected, reference, "{bits:#x}");
        }
        for bits in 0..(1 << 6) {
            let mut reference = [0; 10];
            let mut selected = [0; 10];
            let count = reference_actions(bits, reference.as_mut_ptr());
            let selected_count = gr8_x11_allowed_action_atoms(bits, &ACTION, &mut selected);
            assert_eq!(selected_count, count, "{bits:#x}");
            assert_eq!(selected, reference, "{bits:#x}");
        }
        for withdrawn in [0, 1] {
            for iconic in [0, 1] {
                assert_eq!(
                    gr8_x11_wm_state_value(withdrawn, iconic),
                    reference_wm_state(withdrawn, iconic)
                );
            }
        }
        for (after_publish, expected) in
            [(0, &[0, 1, 4][..]), (1, &[0, 1, 3, 4]), (3, &[0, 1, 2, 4])]
        {
            let mut dispatch = Dispatch {
                after_publish,
                ..Dispatch::default()
            };
            let context = std::ptr::from_mut(&mut dispatch).cast();
            gr8_x11_publish_net_wm_state(context, 0, &STATE, apply);
            assert_eq!(dispatch.effects.as_slice(), expected);
        }
        compare_requests(reference_request);
        assert_eq!(dlclose(library), 0);
    }
    println!("4,164 X11 property payloads match Mutter 51.1; fullscreen dispatch verified");
}
