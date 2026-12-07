// SPDX-License-Identifier: GPL-2.0-or-later
// Mutter 51.1 pending xdg_surface acknowledgment. Upstream notices remain
// in the native callers.

use core::ffi::c_int;
use core::mem::{align_of, size_of};

#[derive(Clone, Copy)]
struct PendingConfigureAck(Option<u32>);

const _: () = {
    assert!(size_of::<PendingConfigureAck>() <= size_of::<[u32; 2]>());
    assert!(align_of::<PendingConfigureAck>() <= align_of::<[u32; 2]>());
    assert!(!core::mem::needs_drop::<PendingConfigureAck>());
};

impl PendingConfigureAck {
    fn merge(&mut self, incoming: Self) {
        self.0 = incoming.0.or(self.0);
    }
}

/// # Safety
/// The surface state exclusively owns the aligned storage during initialization
/// or reset. This owner contains only a serial and has no destructor.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_pending_configure_ack_reset(state: *mut PendingConfigureAck) {
    // SAFETY: Initialization and reset own the inline storage exclusively.
    unsafe { state.write(PendingConfigureAck(None)) };
}

/// # Safety
/// The caller supplies live pending state on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_pending_configure_ack_store(state: *mut PendingConfigureAck, serial: u32) {
    // SAFETY: The request update calls no foreign code.
    unsafe { (*state).0 = Some(serial) };
}

/// # Safety
/// Both surface states own live storage on the compositor thread. The two
/// pointers may identify the same owner.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_pending_configure_ack_merge(
    from: *const PendingConfigureAck,
    to: *mut PendingConfigureAck,
) {
    // SAFETY: Read the source before taking exclusive access to the target.
    let incoming = unsafe { *from };
    // SAFETY: The merge only updates live storage and calls no foreign code.
    unsafe { (*to).merge(incoming) };
}

/// # Safety
/// The caller supplies live pending state on the compositor thread. A non-null
/// output is aligned, writable, and disjoint from the state.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_pending_configure_ack_get(
    state: *const PendingConfigureAck,
    serial: *mut u32,
) -> c_int {
    // SAFETY: Copy the live acknowledgment during this synchronous call.
    let Some(value) = (unsafe { (*state).0 }) else {
        return 0;
    };
    if !serial.is_null() {
        // SAFETY: A non-null output is writable under the caller's contract.
        unsafe { serial.write(value) };
    }
    1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn batch_merges_replace_only_present_serials_without_reordering_them() {
        let mut queued = PendingConfigureAck(None);
        let first = PendingConfigureAck(Some(u32::MAX));
        let missing = PendingConfigureAck(None);
        let last = PendingConfigureAck(Some(0));
        queued.merge(first);
        queued.merge(missing);
        assert_eq!(queued.0, Some(u32::MAX));
        queued.merge(last);
        assert_eq!(queued.0, Some(0));
        assert_eq!(first.0, Some(u32::MAX));
    }
}
