// SPDX-License-Identifier: GPL-2.0-or-later
// Port of window startup property assignment from Mutter 51.1 display.c.
// The upstream notices remain in the native source.

use core::ffi::{c_int, c_uint, c_void};

#[repr(C)]
enum Effect {
    CaptureId,
    AdoptLegacy,
    LookupId,
    Found,
    ReadWorkspace,
    SetWorkspace,
    ReadTimestamp,
    SetTimestamp,
    Missing,
}

const HAS_ID: c_uint = 1 << 0;
const HAS_SEQUENCE: c_uint = 1 << 1;
const HAS_VALUE: c_uint = 1 << 2;

#[repr(C)]
struct Observation {
    flags: c_uint,
    value: u32,
}

/// # Safety
/// The synchronous adapter pins the window, display, selected ID and any
/// sequence it resolves. Its replies describe the live metadata after effects.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_apply_startup_properties(
    context: *mut c_void,
    apply: unsafe extern "C" fn(*mut c_void, Effect, u32) -> Observation,
) -> c_int {
    use Effect::*;
    // SAFETY: The native adapter remains live throughout all effects.
    let apply = |effect, value| unsafe { apply(context, effect, value) };
    let mut selected = apply(CaptureId, 0).flags;
    if selected & HAS_ID == 0 {
        selected = apply(AdoptLegacy, 0).flags;
    }
    if selected & HAS_ID == 0 {
        return 0;
    }
    if selected & HAS_SEQUENCE == 0 {
        selected = apply(LookupId, 0).flags;
    }
    if selected & HAS_SEQUENCE == 0 {
        apply(Missing, 0);
        return 0;
    }

    apply(Found, 0);
    let workspace = apply(ReadWorkspace, 0);
    let workspace_index = workspace.value as c_int;
    let installed_workspace = workspace.flags & HAS_VALUE != 0 && workspace_index >= 0;
    if installed_workspace {
        apply(SetWorkspace, workspace.value);
    }
    // The workspace write or its diagnostics may have installed a timestamp.
    let timestamp = apply(ReadTimestamp, 0);
    let installed_timestamp = timestamp.flags & HAS_VALUE != 0;
    if installed_timestamp {
        apply(SetTimestamp, timestamp.value);
    }
    c_int::from(installed_workspace || installed_timestamp)
}
