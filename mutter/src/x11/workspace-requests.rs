// SPDX-License-Identifier: GPL-2.0-or-later
// Port of the X11 workspace requests from events.c and window-x11.c.
// The original copyright and license notices remain in those files.

use core::ffi::{c_int, c_uint, c_void};

const MOVE: c_uint = 0;
const ACTIVATE: c_uint = 1;
const SET_COUNT: c_uint = 2;
const ALL_WORKSPACES: c_int = -1;

#[repr(C)]
enum Effect {
    Request,
    Lookup,
    Move,
    Stick,
    Roundtrip,
    Activate,
    SetCount,
    Missing,
    WindowState,
}

/// # Safety
/// The request is a Gr8X11WorkspaceRequest. The synchronous adapter retains
/// the requested window, workspace manager and any resolved workspace.
/// During Lookup it returns whether it resolved a workspace. During
/// Roundtrip it returns the server timestamp.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_x11_dispatch_workspace_request(
    context: *mut c_void,
    request: c_uint,
    index: c_int,
    timestamp: u32,
    apply: unsafe extern "C" fn(*mut c_void, Effect, u32) -> u32,
) {
    let apply = |effect, time| {
        // SAFETY: The caller keeps all adapter state live for each effect.
        unsafe { apply(context, effect, time) }
    };

    apply(Effect::Request, timestamp);
    if request == SET_COUNT {
        apply(Effect::SetCount, 0);
        return;
    }

    let found = apply(Effect::Lookup, 0) != 0;
    match (request, found) {
        (MOVE, true) => {
            apply(Effect::Move, 0);
        }
        (MOVE, false) if index == ALL_WORKSPACES => {
            apply(Effect::Stick, 0);
        }
        (ACTIVATE, true) => {
            // Legacy _NET_CURRENT_DESKTOP clients omit the timestamp.
            let time = if timestamp == 0 {
                apply(Effect::Roundtrip, 0)
            } else {
                timestamp
            };
            apply(Effect::Activate, time);
        }
        _ => {
            apply(Effect::Missing, 0);
        }
    }
    if request == MOVE {
        apply(Effect::WindowState, 0);
    }
}
