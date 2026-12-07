// SPDX-License-Identifier: GPL-2.0-or-later

use core::{
    cell::Cell,
    ffi::{c_int, c_uint, c_void},
    mem::{align_of, size_of},
};

type Object = *mut c_void;
type Schedule = unsafe extern "C" fn(Object) -> c_uint;
type Remove = unsafe extern "C" fn(c_uint);
type Handle = unsafe extern "C" fn(Object, Object, Object) -> c_int;

const CURRENT_TIME: c_uint = 0;

/// One display's compositor-thread event timestamp and owned registration.
/// Clutter retains the dispatch callback; its filter only borrows the display.
#[derive(Default)]
pub(crate) struct DisplayEventState {
    time: Cell<c_uint>,
    filter: Cell<Option<c_uint>>,
}

const _: () = {
    assert!(size_of::<DisplayEventState>() == size_of::<[c_uint; 3]>());
    assert!(align_of::<DisplayEventState>() == align_of::<[c_uint; 3]>());
};

/// SAFETY: GObject initialization provides uniquely writable aligned storage.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn gr8_display_event_state_init(state: *mut DisplayEventState) {
    // SAFETY: The caller owns uninitialized instance storage.
    unsafe { state.write(DisplayEventState::default()) };
}

/// SAFETY: The caller pins initialized display state on the compositor thread.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn gr8_display_event_time(state: *const DisplayEventState) -> c_uint {
    // SAFETY: The initialized storage remains readable through this call.
    unsafe { &*state }.time.get()
}

/// SAFETY: The caller pins initialized display state on the compositor thread.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn gr8_display_event_time_set(
    state: *const DisplayEventState,
    time: c_uint,
) {
    // SAFETY: The initialized storage remains live through this call.
    unsafe { &*state }.time.set(time);
}

/// SAFETY: The display and event arguments remain live through dispatch on
/// the compositor thread, including synchronous nested event dispatch.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn gr8_display_event_dispatch(
    state: *const DisplayEventState,
    time: c_uint,
    display: Object,
    event: Object,
    actor: Object,
    handle: Handle,
) -> c_int {
    // SAFETY: C pins the callback inputs. No Rust borrow crosses handle.
    unsafe { &*state }.time.set(time);
    // SAFETY: The display, event and actor are valid native callback inputs.
    let result = unsafe { handle(display, event, actor) };
    // SAFETY: The caller still pins state. The original handler resets its
    // slot even on a nested return, so there is no outer timestamp to restore.
    unsafe { &*state }.time.set(CURRENT_TIME);
    result
}

/// SAFETY: The caller pins a display with no existing filter registration.
/// Native scheduling appends a filter without dispatching callbacks.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn gr8_display_event_filter_install(
    state: *const DisplayEventState,
    display: Object,
    schedule: Schedule,
) {
    // SAFETY: The display holds the initialized owner on the compositor thread.
    debug_assert!(unsafe { &*state }.filter.get().is_none());
    // SAFETY: Native registration keeps the timestamp and state live and
    // cannot call the filter synchronously.
    let id = unsafe { schedule(display) };
    // SAFETY: Ownership transfers into the still-live state. Clutter IDs
    // increment without zero being reserved after integer wrap.
    unsafe { &*state }.filter.set(Some(id));
}

/// SAFETY: The caller pins initialized state during display shutdown. The
/// Clutter context remains live while an attached filter can be removed.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn gr8_display_event_filter_clear(
    state: *const DisplayEventState,
    remove: Remove,
) {
    // SAFETY: The owner retires the identity before the native removal.
    if let Some(id) = unsafe { &*state }.filter.take() {
        // SAFETY: This display still owns the live filter ID. Its native
        // removal has no destroy notification installed by Mutter.
        unsafe { remove(id) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::mem::MaybeUninit;

    #[test]
    fn closing_twice_only_releases_the_registered_filter_once() {
        unsafe extern "C" fn schedule(_: Object) -> c_uint {
            0 // The maximum Clutter filter ID can wrap to zero.
        }
        unsafe extern "C" fn remove(id: c_uint) {
            assert_eq!(id, 0);
        }
        unsafe extern "C" fn unexpected(_: c_uint) {
            unreachable!("no registered filter");
        }

        let mut state = MaybeUninit::uninit();
        let state = state.as_mut_ptr();
        // SAFETY: The fixture owns the aligned state, and its C callbacks
        // only simulate registration and removal on the current thread.
        unsafe {
            gr8_display_event_state_init(state);
            gr8_display_event_filter_clear(state, unexpected);
            gr8_display_event_filter_install(state, core::ptr::null_mut(), schedule);
            gr8_display_event_filter_clear(state, remove);
            gr8_display_event_filter_clear(state, unexpected);
        }
    }
}
