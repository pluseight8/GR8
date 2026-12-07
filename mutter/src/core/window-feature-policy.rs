// SPDX-License-Identifier: GPL-2.0-or-later
// Mutter 51.1 window feature policy. Upstream notices remain in window.c.

use core::ffi::{c_int, c_uint, c_void};

const DECORATED: c_uint = 1 << 0;
const BORDER_ONLY: c_uint = 1 << 1;
const CLOSE: c_uint = 1 << 2;
const MINIMIZE: c_uint = 1 << 3;
const MAXIMIZE: c_uint = 1 << 4;
const MOVE: c_uint = 1 << 5;
const RESIZE: c_uint = 1 << 6;
const FULLSCREEN: c_uint = 1 << 7;
const ALWAYS_STICKY: c_uint = 1 << 8;
const SKIP_TASKBAR: c_uint = 1 << 9;
const SKIP_PAGER: c_uint = 1 << 10;

const CLIENT_X11: c_uint = 1 << 0;
const OVERRIDE_REDIRECT: c_uint = 1 << 1;
const FRAMELESS_TYPE: c_uint = 1 << 2;
const FULLSCREEN_STATE: c_uint = 1 << 3;
const HAS_MONITOR: c_uint = 1 << 4;
const HAS_TRANSIENT: c_uint = 1 << 5;
const HIDDEN_FROM_LIST: c_uint = 1 << 6;
const CONSTRUCTING: c_uint = 1 << 7;
const UNMANAGING: c_uint = 1 << 8;

const NORMAL: c_int = 0;
const DESKTOP: c_int = 1;
const DOCK: c_int = 2;
const DIALOG: c_int = 3;
const MODAL_DIALOG: c_int = 4;
const TOOLBAR: c_int = 5;
const OVERRIDE_OTHER: c_int = 15;

#[derive(Clone, Copy, Default)]
#[repr(C)]
pub(crate) struct Facts {
    pub(crate) flags: c_uint,
    pub(crate) motif: c_uint,
    pub(crate) input: c_uint,
    pub(crate) kind: c_int,
    pub(crate) min: [c_int; 2],
    pub(crate) max: [c_int; 2],
    pub(crate) available: [c_int; 2],
    pub(crate) skip_hints: c_uint,
}

#[repr(u32)]
#[derive(Clone, Copy)]
pub(crate) enum Step {
    Read,
    ReportResizeHint,
    QueryScreen,
    QueryWorkArea,
    ReadSkipInputs,
    ReadBackendSkipHints,
    Publish,
    NotifySkipTaskbar,
    UpdateSticky,
    SetAllowedActions,
    NotifyResizable,
    InvalidateFrame,
}

fn skip_flags(state: Facts) -> c_uint {
    let hidden = state.input & HIDDEN_FROM_LIST != 0;
    match state.kind {
        NORMAL => state.skip_hints | if hidden { SKIP_TASKBAR | SKIP_PAGER } else { 0 },
        DIALOG | MODAL_DIALOG => {
            let skip_taskbar = if hidden || state.input & HAS_TRANSIENT != 0 {
                SKIP_TASKBAR
            } else {
                0
            };
            (state.flags & SKIP_PAGER) | skip_taskbar
        }
        DESKTOP..=OVERRIDE_OTHER => SKIP_TASKBAR | SKIP_PAGER,
        _ => state.flags & (SKIP_TASKBAR | SKIP_PAGER),
    }
}

pub(crate) fn recalculate(mut apply: impl FnMut(Step, c_uint) -> Facts) {
    let mut state = apply(Step::Read, 0);
    if state.input & UNMANAGING != 0 {
        return;
    }
    let old = state.flags;
    let mut flags = (old & (ALWAYS_STICKY | FULLSCREEN | SKIP_TASKBAR | SKIP_PAGER))
        | (state.motif & (BORDER_ONLY | CLOSE | MINIMIZE | MAXIMIZE | MOVE));
    if state.input & CLIENT_X11 != 0 {
        flags |= state.motif & DECORATED;
    }

    if state.min != state.max {
        flags |= RESIZE;
        if state.motif & RESIZE == 0 {
            // Normal hints decide whether an X11 client can resize. Preserve
            // Mutter's diagnostic for contradictory Motif hints.
            state = apply(Step::ReportResizeHint, flags);
            if state.input & UNMANAGING != 0 {
                return;
            }
            flags = state.flags;
        }
    }

    flags = (flags | FULLSCREEN) & !ALWAYS_STICKY;
    if state.kind == TOOLBAR {
        flags &= !DECORATED;
    }
    if matches!(state.kind, DESKTOP | DOCK) || state.input & OVERRIDE_REDIRECT != 0 {
        flags |= ALWAYS_STICKY;
    }
    if state.input & (OVERRIDE_REDIRECT | FRAMELESS_TYPE) != 0 {
        flags &= !(DECORATED | CLOSE | MOVE | RESIZE);
    }
    if state.kind != NORMAL {
        flags &= !(MINIMIZE | MAXIMIZE | FULLSCREEN);
    }

    if flags & RESIZE == 0 {
        // The fixed-size exception compares against the whole display.
        state = apply(Step::QueryScreen, flags & !MAXIMIZE);
        flags = state.flags;
        if state.min != state.available {
            flags &= !FULLSCREEN;
        }
    }
    // Fullscreen itself never invalidates the ability to fullscreen.
    if state.input & FULLSCREEN_STATE != 0 {
        flags &= !(MOVE | RESIZE | MAXIMIZE);
    }

    if flags & MAXIMIZE != 0 && state.input & HAS_MONITOR != 0 {
        state = apply(Step::QueryWorkArea, flags);
        if state.input & UNMANAGING != 0 {
            return;
        }
        flags = state.flags;
        let [width, height] = state.available;
        if state.min[0] > width || state.min[1] > height {
            flags &= !MAXIMIZE;
        }
    }

    state = apply(Step::ReadSkipInputs, flags);
    if state.input & UNMANAGING != 0 {
        return;
    }
    if state.kind == NORMAL {
        state = apply(Step::ReadBackendSkipHints, state.flags);
    }
    let skip = skip_flags(state);
    flags = (state.flags & !(SKIP_TASKBAR | SKIP_PAGER)) | skip;
    if skip & SKIP_TASKBAR != 0 {
        // A minimized window needs a taskbar entry to be recoverable.
        flags &= !MINIMIZE;
    }

    state = apply(Step::Publish, flags);
    for (flag, step) in [
        (SKIP_TASKBAR, Step::NotifySkipTaskbar),
        (ALWAYS_STICKY, Step::UpdateSticky),
    ] {
        if state.input & UNMANAGING != 0 {
            return;
        }
        if (old ^ state.flags) & flag != 0 {
            state = apply(step, 0);
        }
    }
    if state.input & UNMANAGING != 0 {
        return;
    }
    let allowed_changes = CLOSE | MINIMIZE | MOVE | RESIZE | ALWAYS_STICKY;
    if state.input & CONSTRUCTING != 0 || (old ^ state.flags) & allowed_changes != 0 {
        state = apply(Step::SetAllowedActions, 0);
    }
    if state.input & UNMANAGING != 0 {
        return;
    }
    if (old ^ state.flags) & RESIZE != 0 {
        state = apply(Step::NotifyResizable, 0);
    }
    if state.input & UNMANAGING == 0 {
        apply(Step::InvalidateFrame, 0);
    }
}

/// SAFETY: The caller pins the window and provides a synchronous compositor
/// adapter. All returned facts are copied; no Rust reference crosses a hook.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn gr8_window_recalculate_features(
    window: *mut c_void,
    apply: unsafe extern "C" fn(*mut c_void, Step, c_uint) -> Facts,
) {
    recalculate(|step, flags| {
        // SAFETY: The window and adapter are live for this native effect.
        unsafe { apply(window, step, flags) }
    });
}
