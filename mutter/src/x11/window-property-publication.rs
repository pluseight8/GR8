// SPDX-License-Identifier: GPL-2.0-or-later
// Mutter 51.1 ICCCM and EWMH window state. Upstream notices remain in window-x11.c.

use core::ffi::{c_int, c_uint, c_ulong, c_void};
use core::ptr;

const WITHDRAWN_STATE: c_int = 0;
const NORMAL_STATE: c_int = 1;
const ICONIC_STATE: c_int = 3;

const FULLSCREEN: c_uint = 1 << 0;
const REAL_FULLSCREEN_MONITORS: c_uint = 1 << 1;

#[derive(Clone, Copy)]
#[repr(C)]
pub(crate) struct StateAtoms {
    pub(crate) modal: c_ulong,
    pub(crate) skip_pager: c_ulong,
    pub(crate) skip_taskbar: c_ulong,
    pub(crate) maximized_horz: c_ulong,
    pub(crate) maximized_vert: c_ulong,
    pub(crate) fullscreen: c_ulong,
    pub(crate) hidden: c_ulong,
    pub(crate) above: c_ulong,
    pub(crate) below: c_ulong,
    pub(crate) demands_attention: c_ulong,
    pub(crate) sticky: c_ulong,
    pub(crate) focused: c_ulong,
}

#[repr(C)]
pub(crate) struct ActionAtoms {
    pub(crate) move_window: c_ulong,
    pub(crate) resize: c_ulong,
    pub(crate) fullscreen: c_ulong,
    pub(crate) minimize: c_ulong,
    pub(crate) maximize_horz: c_ulong,
    pub(crate) maximize_vert: c_ulong,
    pub(crate) change_desktop: c_ulong,
    pub(crate) close: c_ulong,
    pub(crate) above: c_ulong,
    pub(crate) below: c_ulong,
}

#[repr(u32)]
#[derive(Clone, Copy)]
pub(crate) enum StateEffect {
    Publish,
    ReadFullscreen,
    PublishFullscreenMonitors,
    ClearFullscreenMonitors,
    UpdateEdges,
}

fn select<const N: usize>(entries: [(bool, c_ulong); N]) -> ([c_ulong; N], c_int) {
    let mut atoms = [0; N];
    let mut count = 0;
    for (enabled, atom) in entries {
        if enabled {
            atoms[count] = atom;
            count += 1;
        }
    }
    (atoms, count as c_int)
}

pub(crate) fn state_atoms(state: c_uint, atoms: &StateAtoms) -> ([c_ulong; 12], c_int) {
    let has = |bit: u32| state & (1_u32 << bit) != 0;
    select([
        (has(0), atoms.modal),
        (has(1), atoms.skip_pager),
        (has(2), atoms.skip_taskbar),
        (has(3), atoms.maximized_horz),
        (has(4), atoms.maximized_vert),
        (has(5), atoms.fullscreen),
        (!has(6), atoms.hidden),
        (has(7), atoms.above),
        (has(8), atoms.below),
        (has(9), atoms.demands_attention),
        (has(10), atoms.sticky),
        (has(11), atoms.focused),
    ])
}

pub(crate) fn action_atoms(state: c_uint, atoms: &ActionAtoms) -> ([c_ulong; 10], c_int) {
    let has = |bit: u32| state & (1_u32 << bit) != 0;
    select([
        (has(0), atoms.move_window),
        (has(1), atoms.resize),
        (has(2), atoms.fullscreen),
        (has(3), atoms.minimize),
        (has(4), atoms.maximize_horz),
        (has(4), atoms.maximize_vert),
        (true, atoms.change_desktop),
        (has(5), atoms.close),
        (true, atoms.above),
        (true, atoms.below),
    ])
}

#[unsafe(no_mangle)]
pub(crate) extern "C" fn gr8_x11_wm_state_value(withdrawn: c_int, iconic: c_int) -> c_int {
    if withdrawn != 0 {
        WITHDRAWN_STATE
    } else if iconic != 0 {
        ICONIC_STATE
    } else {
        NORMAL_STATE
    }
}

/// SAFETY: The caller provides one initialized atom table and nonoverlapping
/// output storage for ten native unsigned longs.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn gr8_x11_allowed_action_atoms(
    state: c_uint,
    atoms: *const ActionAtoms,
    output: *mut [c_ulong; 10],
) -> c_int {
    // SAFETY: Native atom handles are copied synchronously from a complete table.
    let (selected, count) = action_atoms(state, unsafe { &*atoms });
    // SAFETY: The caller owns the writable array and receives all ten slots.
    unsafe { output.write(selected) };
    count
}

type Apply = unsafe extern "C" fn(*mut c_void, StateEffect, *const c_ulong, c_int) -> c_uint;

/// SAFETY: The native caller keeps the window and display valid. The callback
/// executes synchronously and may read atom data only during Publish.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn gr8_x11_publish_net_wm_state(
    window: *mut c_void,
    state: c_uint,
    atoms: *const StateAtoms,
    apply: Apply,
) {
    // SAFETY: Consume only the table's copied handles before calling the adapter.
    let (selected, count) = state_atoms(state, unsafe { &*atoms });
    // SAFETY: Only Publish receives an array. The later read observes the live
    // window after the client/frame property requests.
    unsafe {
        apply(window, StateEffect::Publish, selected.as_ptr(), count);
        let fullscreen = apply(window, StateEffect::ReadFullscreen, ptr::null(), 0);
        if fullscreen & FULLSCREEN != 0 {
            let effect = if fullscreen & REAL_FULLSCREEN_MONITORS != 0 {
                StateEffect::PublishFullscreenMonitors
            } else {
                StateEffect::ClearFullscreenMonitors
            };
            apply(window, effect, ptr::null(), 0);
        }
        apply(window, StateEffect::UpdateEdges, ptr::null(), 0);
    }
}

const ADD: c_ulong = 1;
const TOGGLE: c_ulong = 2;
const HORIZONTAL: c_uint = 1 << 0;
const VERTICAL: c_uint = 1 << 1;

#[derive(Clone, Copy)]
#[repr(u32)]
pub(crate) enum StateRequest {
    Fullscreen,
    Maximize,
    Modal,
    SkipPager,
    SkipTaskbar,
    Above,
    Below,
    DemandsAttention,
    Sticky,
}

#[derive(Clone, Copy)]
#[repr(u32)]
pub(crate) enum RequestPhase {
    Read,
    Disable,
    Enable,
    Raise,
}

#[derive(Clone, Copy, Default)]
#[repr(C)]
pub(crate) struct RequestFacts {
    pub(crate) live: c_int,
    pub(crate) current: c_int,
    pub(crate) allowed: c_int,
    pub(crate) raise: c_int,
}

pub(crate) fn apply_state_request(
    action: c_ulong,
    first: c_ulong,
    second: c_ulong,
    atoms: StateAtoms,
    mut apply: impl FnMut(StateRequest, RequestPhase, c_uint) -> RequestFacts,
) {
    let matches = |atom| first == atom || second == atom;
    let mut directions = 0;
    if matches(atoms.maximized_horz) {
        directions |= HORIZONTAL;
    }
    if matches(atoms.maximized_vert) {
        directions |= VERTICAL;
    }
    let requests = [
        (StateRequest::Fullscreen, matches(atoms.fullscreen)),
        (StateRequest::Maximize, directions != 0),
        (StateRequest::Modal, matches(atoms.modal)),
        (StateRequest::SkipPager, matches(atoms.skip_pager)),
        (StateRequest::SkipTaskbar, matches(atoms.skip_taskbar)),
        (StateRequest::Above, matches(atoms.above)),
        (StateRequest::Below, matches(atoms.below)),
        (
            StateRequest::DemandsAttention,
            matches(atoms.demands_attention),
        ),
        (StateRequest::Sticky, matches(atoms.sticky)),
    ];

    for (request, matched) in requests {
        if !matched {
            continue;
        }
        let facts = apply(request, RequestPhase::Read, 0);
        if facts.live == 0 {
            return;
        }
        let wants_enable = action == ADD || (action == TOGGLE && facts.current == 0);
        let phase = if facts.allowed != 0 && wants_enable {
            RequestPhase::Enable
        } else {
            RequestPhase::Disable
        };
        let axes = if matches!(request, StateRequest::Maximize) {
            if facts.raise != 0 && apply(request, RequestPhase::Raise, 0).live == 0 {
                return;
            }
            directions
        } else {
            0
        };
        if apply(request, phase, axes).live == 0 {
            return;
        }
    }
}

type ApplyRequest =
    unsafe extern "C" fn(*mut c_void, StateRequest, RequestPhase, c_uint) -> RequestFacts;

/// SAFETY: Native code keeps the atom table and dispatch context live. The
/// synchronous callback may close the window and reports whether it is still live.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn gr8_x11_apply_net_wm_state_request(
    context: *mut c_void,
    action: c_ulong,
    first: c_ulong,
    second: c_ulong,
    atoms: *const StateAtoms,
    apply: ApplyRequest,
) {
    // SAFETY: Copy the atom identities before invoking any native effect.
    let atoms = unsafe { atoms.read() };
    apply_state_request(action, first, second, atoms, |request, phase, axes| {
        // SAFETY: The caller owns the live context through every dispatch.
        unsafe { apply(context, request, phase, axes) }
    });
}
