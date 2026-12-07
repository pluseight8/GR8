// SPDX-License-Identifier: GPL-2.0-or-later

//! Compare X11 property payload selection with the pinned Mutter sources.

#[path = "../mutter/src/x11/window-property-publication.rs"]
mod publication;

use publication::{ActionAtoms, StateAtoms, StateEffect};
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
    let state = excerpt(&archive, state_start, "  meta_topic");
    let action = excerpt(&archive, action_start, "  g_assert");
    let wm_state = excerpt(&archive, wm_start, "  set_wm_state_on_xwindow");
    fs::write(
        &source,
        format!(
            "{HEADER}{STATE_FIXTURE}{state_start}{state}  return i;\n}}\n\
             {ACTION_FIXTURE}{action_start}{action}  return i;\n}}\n\
             {WM_FIXTURE}{wm_state}  return state;\n}}\n"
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
    // SAFETY: The fixture defines all three symbols with these exact C ABIs.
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
        assert_eq!(dlclose(library), 0);
    }
    println!("4,164 X11 property payloads match Mutter 51.1; fullscreen dispatch verified");
}
