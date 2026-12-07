// SPDX-License-Identifier: GPL-2.0-or-later
// Port of Mutter 51.1's XDG popup role lifecycle.
// Original license notices remain in meta-wayland-xdg-shell.c.

use core::ffi::{c_int, c_void};
use core::mem::{align_of, size_of};
use core::ptr::{NonNull, null_mut};

#[cfg_attr(test, derive(Debug, PartialEq, Eq))]
struct GrabRequest {
    seat: NonNull<c_void>,
    serial: u32,
}

#[derive(Default)]
struct PopupLifecycle {
    pending_grab: Option<GrabRequest>,
    active_popup: Option<NonNull<c_void>>,
    dismissed_by_client: bool,
}

const _: () = {
    assert!(size_of::<PopupLifecycle>() <= size_of::<[usize; 4]>());
    assert!(align_of::<PopupLifecycle>() <= align_of::<[usize; 4]>());
    assert!(!core::mem::needs_drop::<PopupLifecycle>());
};

impl PopupLifecycle {
    fn stage_grab(&mut self, before_mapping: bool, seat: *mut c_void, serial: u32) -> bool {
        if before_mapping {
            self.pending_grab = NonNull::new(seat).map(|seat| GrabRequest { seat, serial });
        }
        before_mapping
    }

    fn start_setup(&mut self) -> Option<GrabRequest> {
        let grab = self.pending_grab.take();
        self.dismissed_by_client = false;
        grab
    }
}

/// # Safety
/// The popup constructor exclusively owns the uninitialized storage.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_xdg_popup_lifecycle_init(state: *mut PopupLifecycle) {
    // SAFETY: Construction owns aligned and writable storage.
    unsafe { state.write(PopupLifecycle::default()) };
}

/// # Safety
/// The live popup supplies its initialized state on the compositor thread.
/// The native seat remains borrowed until setup consumes this request.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_xdg_popup_lifecycle_stage_grab(
    state: *mut PopupLifecycle,
    before_mapping: c_int,
    seat: *mut c_void,
    serial: u32,
) -> c_int {
    // SAFETY: This synchronous update invokes no native code.
    c_int::from(unsafe { (*state).stage_grab(before_mapping != 0, seat, serial) })
}

/// # Safety
/// The live popup supplies its initialized state and a writable serial output.
/// The returned seat is still borrowed from the native protocol seat.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_xdg_popup_lifecycle_start_setup(
    state: *mut PopupLifecycle,
    serial: *mut u32,
) -> *mut c_void {
    // SAFETY: Consume the pending request without holding a borrow across effects.
    let Some(grab) = (unsafe { (*state).start_setup() }) else {
        return null_mut();
    };
    // SAFETY: The caller owns the serial output and reads it only with a seat.
    unsafe { serial.write(grab.serial) };
    grab.seat.as_ptr()
}

/// # Safety
/// The live popup supplies its initialized state on the compositor thread.
/// The native grab stack owns the returned popup and can retire it during effects.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_xdg_popup_lifecycle_get_active(
    state: *const PopupLifecycle,
) -> *mut c_void {
    // SAFETY: Copy out the observed handle synchronously.
    unsafe { (*state).active_popup }.map_or(null_mut(), NonNull::as_ptr)
}

/// # Safety
/// The live popup supplies its initialized state on the compositor thread.
/// A non-null handle is live in the native grab stack until dismissal.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_xdg_popup_lifecycle_set_active(
    state: *mut PopupLifecycle,
    popup: *mut c_void,
) {
    // SAFETY: The lifecycle retains an observed handle without taking ownership.
    unsafe { (*state).active_popup = NonNull::new(popup) };
}

/// # Safety
/// The live popup supplies its initialized state on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_xdg_popup_lifecycle_client_dismissed(
    state: *const PopupLifecycle,
) -> c_int {
    // SAFETY: The synchronous check invokes no native code.
    c_int::from(unsafe { (*state).dismissed_by_client })
}

/// # Safety
/// The live popup supplies its initialized state after native dismissal.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_xdg_popup_lifecycle_mark_client_dismissed(state: *mut PopupLifecycle) {
    // SAFETY: This synchronous update precedes the base role reset.
    unsafe { (*state).dismissed_by_client = true };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn setup_consumes_only_the_latest_valid_grab_and_clears_client_dismissal() {
        let mut lifecycle = PopupLifecycle::default();
        let mut seat = 0u8;
        let seat = NonNull::from(&mut seat).cast();
        lifecycle.dismissed_by_client = true;
        assert!(lifecycle.stage_grab(true, seat.as_ptr(), u32::MAX));
        assert!(lifecycle.stage_grab(true, seat.as_ptr(), 0));
        assert!(!lifecycle.stage_grab(false, seat.as_ptr(), 1));
        assert_eq!(
            lifecycle.start_setup(),
            Some(GrabRequest { seat, serial: 0 })
        );
        assert!(!lifecycle.dismissed_by_client);
        assert_eq!(lifecycle.start_setup(), None);
    }
}
