// SPDX-License-Identifier: GPL-2.0-or-later
// Mutter 51.1 window teardown order. Upstream notices remain in window.c.

use core::ffi::{c_uint, c_void};

const HAS_FOCUS: c_uint = 1 << 0;
const APPEARS_FOCUSED: c_uint = 1 << 1;

#[derive(Clone, Copy)]
#[repr(u32)]
pub(crate) enum Step {
    Claim,
    Announce,
    RetirePresentation,
    DetachDialogs,
    PrepareFocus,
    ClearFocusAppearance,
    TransferFocus,
    ReportNoFocus,
    RetirePlacement,
    RetireBackend,
    Complete,
    Release,
}

pub(crate) fn unmanage(mut apply: impl FnMut(Step) -> c_uint) {
    if apply(Step::Claim) == 0 {
        return;
    }

    apply(Step::Announce);
    if apply(Step::RetirePresentation) != 0 {
        apply(Step::DetachDialogs);
    }

    let before_focus = apply(Step::PrepareFocus);
    let focus = if before_focus & APPEARS_FOCUSED != 0 {
        // Clearing appearance can synchronously hand focus to another window.
        apply(Step::ClearFocusAppearance)
    } else {
        before_focus
    };
    if focus & HAS_FOCUS != 0 {
        apply(Step::TransferFocus);
    } else {
        apply(Step::ReportNoFocus);
    }

    apply(Step::RetirePlacement);
    apply(Step::RetireBackend);
    apply(Step::Complete);
    apply(Step::Release);
}

/// SAFETY: Native code keeps the synchronous dispatch context live. A
/// successful Claim transfers the responsibility to release the existing
/// managed-window reference. Release may finalize the window.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn gr8_window_unmanage(
    context: *mut c_void,
    apply: unsafe extern "C" fn(*mut c_void, Step) -> c_uint,
) {
    unmanage(|step| {
        // SAFETY: The caller owns the context through every native phase.
        unsafe { apply(context, step) }
    });
}
