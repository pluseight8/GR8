// SPDX-License-Identifier: GPL-2.0-or-later
// Port of Mutter 51.1's popup reposition request and receipt ownership.
// Original license notices remain in the native files.

use core::ffi::{c_int, c_void};
use core::mem::{align_of, size_of};
use core::ptr::NonNull;

// SAFETY: This declaration matches the GLib allocator API.
#[link(name = "glib-2.0")]
unsafe extern "C" {
    fn g_free(memory: *mut c_void);
}

struct RepositionRequest {
    positioner: NonNull<c_void>,
    token: u32,
}

#[derive(Default)]
struct PendingPopupReposition(Option<RepositionRequest>);

#[derive(Default)]
struct PopupRepositionReceipt(Option<u32>);

const _: () = {
    assert!(size_of::<PendingPopupReposition>() <= size_of::<[usize; 2]>());
    assert!(align_of::<PendingPopupReposition>() <= align_of::<[usize; 2]>());
    assert!(!core::mem::needs_drop::<PendingPopupReposition>());
    assert!(size_of::<PopupRepositionReceipt>() <= size_of::<[u32; 2]>());
    assert!(align_of::<PopupRepositionReceipt>() <= align_of::<[u32; 2]>());
    assert!(!core::mem::needs_drop::<PopupRepositionReceipt>());
};

/// # Safety
/// The surface-state constructor exclusively owns the uninitialized storage.
/// The native finalizer clears the owner before releasing this storage.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_pending_popup_reposition_init(state: *mut PendingPopupReposition) {
    // SAFETY: The constructor has unique access to aligned storage.
    unsafe { state.write(PendingPopupReposition::default()) };
}

/// # Safety
/// The compositor thread owns the live and initialized surface state.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_pending_popup_reposition_clear(state: *mut PendingPopupReposition) {
    // SAFETY: Detach the positioner before freeing it.
    if let Some(retired) = unsafe { (*state).0.take() } {
        // SAFETY: The detached request uniquely owns this GLib allocation.
        unsafe { g_free(retired.positioner.as_ptr()) };
    }
}

/// # Safety
/// The compositor thread owns the live surface state. A non-null positioner
/// is a new allocation from GLib transferred to this owner.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_pending_popup_reposition_store(
    state: *mut PendingPopupReposition,
    positioner: *mut c_void,
    token: u32,
) {
    // SAFETY: This caller owns the initialized state and retires its previous request.
    unsafe { gr8_pending_popup_reposition_clear(state) };
    let request =
        NonNull::new(positioner).map(|positioner| RepositionRequest { positioner, token });
    // SAFETY: The uniquely transferred allocation is live and stored only here.
    unsafe { (*state).0 = request };
}

/// # Safety
/// The compositor thread owns both live, initialized surface states.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_pending_popup_reposition_merge(
    from: *mut PendingPopupReposition,
    to: *mut PendingPopupReposition,
) {
    // SAFETY: This check does not retain a reference across retirement.
    if unsafe { (*from).0.is_some() } {
        // SAFETY: Source and destination are live, and the destination is cleared first.
        unsafe { gr8_pending_popup_reposition_clear(to) };
        // SAFETY: Move the unique source allocation with its token.
        let request = unsafe { (*from).0.take() };
        // SAFETY: The move has ended before writing the destination.
        unsafe { (*to).0 = request };
    }
}

/// # Safety
/// The compositor thread owns the live surface state. Both outputs are writable.
/// The caller copies the returned positioner before changing the owner or calling native effects.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_pending_popup_reposition_get(
    state: *const PendingPopupReposition,
    positioner: *mut *mut c_void,
    token: *mut u32,
) -> c_int {
    // SAFETY: This read borrows the live request only for this leaf call.
    let Some(request) = (unsafe { (*state).0.as_ref() }) else {
        return 0;
    };
    // SAFETY: The caller owns both output locations.
    unsafe {
        positioner.write(request.positioner.as_ptr());
        token.write(request.token);
    }
    1
}

/// # Safety
/// The popup constructor exclusively owns the uninitialized storage.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_popup_reposition_receipt_init(state: *mut PopupRepositionReceipt) {
    // SAFETY: The constructor has unique access to aligned storage.
    unsafe { state.write(PopupRepositionReceipt::default()) };
}

/// # Safety
/// The compositor thread owns the live, initialized popup.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_popup_reposition_receipt_store(
    state: *mut PopupRepositionReceipt,
    token: u32,
) {
    // SAFETY: This leaf update invokes no native code.
    unsafe { (*state).0 = Some(token) };
}

/// # Safety
/// The compositor thread owns the live popup. A non-null output is writable.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_popup_reposition_receipt_get(
    state: *const PopupRepositionReceipt,
    output: *mut u32,
) -> c_int {
    // SAFETY: Copy the receipt before the caller can send a protocol event.
    let Some(token) = (unsafe { (*state).0 }) else {
        return 0;
    };
    if !output.is_null() {
        // SAFETY: A non-null output belongs to the caller.
        unsafe { output.write(token) };
    }
    1
}

/// # Safety
/// The compositor thread owns the live popup and has sent its reposition event.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_popup_reposition_receipt_clear(state: *mut PopupRepositionReceipt) {
    // SAFETY: Clear the receipt after its native wire send, as in the original.
    unsafe { (*state).0 = None };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zero_reposition_token_is_a_present_receipt_until_cleared() {
        let mut receipt = PopupRepositionReceipt::default();
        let mut token = u32::MAX;
        // SAFETY: The receipt and output are live for all leaf operations.
        unsafe {
            assert_eq!(gr8_popup_reposition_receipt_get(&receipt, &mut token), 0);
            gr8_popup_reposition_receipt_store(&mut receipt, 0);
            assert_eq!(gr8_popup_reposition_receipt_get(&receipt, &mut token), 1);
            assert_eq!(token, 0);
            gr8_popup_reposition_receipt_store(&mut receipt, u32::MAX);
            assert_eq!(gr8_popup_reposition_receipt_get(&receipt, &mut token), 1);
            assert_eq!(token, u32::MAX);
            gr8_popup_reposition_receipt_clear(&mut receipt);
            assert_eq!(gr8_popup_reposition_receipt_get(&receipt, &mut token), 0);
        }
    }
}
