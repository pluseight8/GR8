// SPDX-License-Identifier: GPL-2.0-or-later
// Port of Mutter 51.1's deferred Wayland window state change.
// Upstream license notices remain in meta-window-wayland.c.

use core::ffi::{c_int, c_uint};
use core::mem::{align_of, size_of, take};

const STATE_CHANGED: c_uint = 1 << 5;
const WAYLAND_STATE_CHANGED: c_uint = 1 << 9;

#[derive(Default)]
struct DeferredStateChange(bool);

const _: () = {
    assert!(size_of::<DeferredStateChange>() <= size_of::<c_int>());
    assert!(align_of::<DeferredStateChange>() <= align_of::<c_int>());
    assert!(!core::mem::needs_drop::<DeferredStateChange>());
};

impl DeferredStateChange {
    fn defer(&mut self, flags: c_uint) {
        self.0 |= flags & STATE_CHANGED != 0;
    }

    fn apply(&mut self, flags: c_uint) -> c_uint {
        if take(&mut self.0) {
            flags | WAYLAND_STATE_CHANGED
        } else {
            flags
        }
    }
}

/// # Safety
/// The Wayland window constructor exclusively owns the aligned storage.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_deferred_state_change_init(state: *mut DeferredStateChange) {
    // SAFETY: Construction owns the uninitialized storage.
    unsafe { state.write(DeferredStateChange::default()) };
}

/// # Safety
/// The live window is on its compositor thread. The caller has deferred the
/// requested move/resize and passes that operation's original flags.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_deferred_state_change_record(
    state: *mut DeferredStateChange,
    flags: c_uint,
) {
    // SAFETY: The synchronous update never calls into native code.
    unsafe { (*state).defer(flags) };
}

/// # Safety
/// The live window is on its compositor thread. The caller has acquired an
/// actual configure for this commit and provides the current move/resize flags.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_deferred_state_change_apply(
    state: *mut DeferredStateChange,
    flags: c_uint,
) -> c_uint {
    // SAFETY: This synchronous update consumes the holder's deferred change.
    unsafe { (*state).apply(flags) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_matching_configuration_consumes_the_deferred_change_once() {
        let mut state = DeferredStateChange::default();
        let resize = 1 << 2;
        assert_eq!(state.apply(resize), resize);
        state.defer(STATE_CHANGED);
        state.defer(resize);
        assert_eq!(state.apply(resize), resize | WAYLAND_STATE_CHANGED);
        assert_eq!(state.apply(resize), resize);
    }
}
