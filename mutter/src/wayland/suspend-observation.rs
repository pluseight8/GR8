// SPDX-License-Identifier: GPL-2.0-or-later
// Port of Mutter 51.1's Wayland suspension observation.
// Upstream license notices remain in meta-window-wayland.c.

use core::ffi::c_int;
use core::mem::{align_of, replace, size_of};

#[derive(Default)]
struct SuspensionObservation(bool);

const _: () = {
    assert!(size_of::<SuspensionObservation>() <= size_of::<c_int>());
    assert!(align_of::<SuspensionObservation>() <= align_of::<c_int>());
    assert!(!core::mem::needs_drop::<SuspensionObservation>());
};

impl SuspensionObservation {
    fn is_suspended(&self) -> bool {
        self.0
    }

    fn observe(&mut self, suspended: bool) -> bool {
        replace(&mut self.0, suspended) != suspended
    }
}

/// # Safety
/// The Wayland window constructor exclusively owns the aligned storage.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_suspend_observation_init(state: *mut SuspensionObservation) {
    // SAFETY: Construction owns the uninitialized storage.
    unsafe { state.write(SuspensionObservation::default()) };
}

/// # Safety
/// `state` belongs to a live Wayland window on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_suspend_observation_read(
    state: *const SuspensionObservation,
) -> c_int {
    // SAFETY: This synchronous read invokes no native code.
    c_int::from(unsafe { (*state).is_suspended() })
}

/// # Safety
/// `state` belongs to a live Wayland window on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_suspend_observation_record(
    state: *mut SuspensionObservation,
    suspended: c_int,
) -> c_int {
    // SAFETY: This synchronous update ends before the caller can resend a configure.
    c_int::from(unsafe { (*state).observe(suspended != 0) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_changed_observation_requests_a_configure() {
        let mut state = SuspensionObservation::default();
        assert!(!state.is_suspended());
        assert!(!state.observe(false));
        assert!(state.observe(true));
        assert!(state.is_suspended());
        assert!(!state.observe(true));
        assert!(state.observe(false));
        assert!(!state.is_suspended());
        assert!(!state.observe(false));
    }
}
