// SPDX-License-Identifier: GPL-2.0-or-later

use core::{
    cell::Cell,
    ffi::{c_int, c_ulong, c_void},
    mem::{align_of, size_of},
};

type Object = *mut c_void;
type Reserve = unsafe extern "C" fn(Object, c_ulong, u32) -> c_ulong;
type Apply = unsafe extern "C" fn(Object, Object);

#[derive(Clone, Copy, Default)]
struct FocusState {
    requested_window: c_ulong,
    requested_serial: c_ulong,
    observed_window: c_ulong,
    observed_serial: c_ulong,
    requested_by_us: bool,
    dispatching_observation: bool,
}

/// X11 focus handshake for one backend display. All window identities here
/// are native XIDs, with the C Xlib width and unsigned sequence comparisons.
#[derive(Default)]
pub(crate) struct X11Focus {
    state: Cell<FocusState>,
}

const _: () = {
    assert!(size_of::<X11Focus>() == 5 * size_of::<c_ulong>());
    assert!(align_of::<X11Focus>() == align_of::<c_ulong>());
};

/// SAFETY: Display construction supplies uniquely writable aligned storage.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn gr8_x11_focus_init(focus: *mut X11Focus) {
    // SAFETY: The caller owns uninitialized instance storage.
    unsafe { focus.write(X11Focus::default()) };
}

/// SAFETY: The caller pins the live backend and state on its compositor
/// thread. The reservation callback issues Xlib requests for that backend.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn gr8_x11_focus_request(
    focus: *const X11Focus,
    display: Object,
    window: c_ulong,
    timestamp: u32,
    reserve: Reserve,
) -> c_ulong {
    // SAFETY: The caller pins the backend. Copy the chosen source fields;
    // no borrow of the owner crosses the native request.
    let before = unsafe { &*focus }.state.get();
    let serial = if before.dispatching_observation {
        before.observed_serial
    } else {
        // SAFETY: The callback receives the live native backend and XID.
        unsafe { reserve(display, window, timestamp) }
    };

    // SAFETY: The caller still pins the backend after native reservation.
    let focus = unsafe { &*focus };
    let mut current = focus.state.get();
    let previous_window = current.requested_window;
    current.requested_window = window;
    current.requested_serial = serial;
    current.requested_by_us = !current.dispatching_observation;
    focus.state.set(current);
    previous_window
}

/// SAFETY: The caller pins initialized backend state on its compositor thread.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn gr8_x11_focus_window(focus: *const X11Focus) -> c_ulong {
    // SAFETY: The live backend owns the initialized storage.
    unsafe { &*focus }.state.get().requested_window
}

/// SAFETY: The caller pins initialized backend state on its compositor thread.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn gr8_x11_focus_observe(
    focus: *const X11Focus,
    window: c_ulong,
    serial: c_ulong,
) -> c_int {
    // SAFETY: The state is live and no reference escapes this transaction.
    let focus = unsafe { &*focus };
    let mut current = focus.state.get();
    current.observed_window = window;
    current.observed_serial = serial;
    focus.state.set(current);

    // Events with Mutter's request serial have already been accounted for.
    // Other clients can cause several events with an identical serial.
    (serial > current.requested_serial
        || (!current.requested_by_us && serial == current.requested_serial))
        .into()
}

/// SAFETY: The caller pins initialized backend state and provides a writable
/// XID output for the conditional recovery candidate.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn gr8_x11_focus_try_recovery(
    focus: *const X11Focus,
    serial: c_ulong,
    window: *mut c_ulong,
) -> c_int {
    // SAFETY: The initialized storage remains readable through this call.
    let current = unsafe { &*focus }.state.get();
    if !current.requested_by_us || serial <= current.requested_serial {
        return 0;
    }
    // SAFETY: The caller provides a writable Window slot.
    unsafe { window.write(current.observed_window) };
    1
}

/// SAFETY: The caller pins the live backend and state across native focus
/// publication. The callback receives a live or null focus target.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn gr8_x11_focus_apply_observed(
    focus: *const X11Focus,
    display: Object,
    window: Object,
    apply: Apply,
) {
    // SAFETY: The backend is live. Publish only the dispatch flag before
    // issuing the callback, with no Rust borrow spanning native effects.
    let mut current = unsafe { &*focus }.state.get();
    current.dispatching_observation = true;
    // SAFETY: The caller pins the owner on the compositor thread.
    unsafe { &*focus }.state.set(current);
    // SAFETY: Native focus publication accepts the supplied display and target.
    unsafe { apply(display, window) };
    // SAFETY: The backend still pins the owner. Reload all other state after
    // possible reentry. Like Mutter, even a nested dispatch ends with false.
    let focus = unsafe { &*focus };
    let mut current = focus.state.get();
    current.dispatching_observation = false;
    focus.state.set(current);
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::ptr;

    unsafe extern "C" fn unexpected(_: Object, _: c_ulong, _: u32) -> c_ulong {
        unreachable!("an observed focus change must not send a native request");
    }

    #[test]
    fn observing_an_older_serial_updates_server_identity_without_accepting() {
        let focus = X11Focus::default();
        unsafe extern "C" fn reserve(_: Object, _: c_ulong, _: u32) -> c_ulong {
            160
        }
        let mut candidate = 0;
        // SAFETY: The state and XID slot are live. The callback only supplies
        // a native sequence number. It does not dereference the fake display.
        unsafe {
            assert_eq!(
                gr8_x11_focus_request(&focus, ptr::null_mut(), 4, 0, reserve),
                0
            );
            assert_eq!(gr8_x11_focus_observe(&focus, 7, 159), 0);
            assert_eq!(gr8_x11_focus_observe(&focus, 8, 160), 0);
            assert_eq!(gr8_x11_focus_try_recovery(&focus, 160, &mut candidate), 0);
            assert_eq!(gr8_x11_focus_try_recovery(&focus, 161, &mut candidate), 1);
            assert_eq!(candidate, 8);
        }
    }

    #[test]
    fn equivalent_server_sequences_remain_eligible_for_external_focus() {
        let focus = X11Focus::default();
        unsafe extern "C" fn apply(display: Object, window: Object) {
            // SAFETY: The probe passes the initialized owner as its display.
            unsafe {
                gr8_x11_focus_request(
                    display.cast(),
                    display,
                    window.addr() as c_ulong,
                    0,
                    unexpected,
                )
            };
        }
        // SAFETY: The synchronous callback borrows the live fixture state.
        unsafe {
            assert_eq!(gr8_x11_focus_observe(&focus, 7, 3), 1);
            gr8_x11_focus_apply_observed(
                &focus,
                ptr::from_ref(&focus).cast_mut().cast(),
                7_usize as Object,
                apply,
            );
            assert_eq!(gr8_x11_focus_observe(&focus, 10, 3), 1);
        }
        assert!(!focus.state.get().dispatching_observation);
    }
}
