// SPDX-License-Identifier: GPL-2.0-or-later

use core::cell::Cell;
use core::ffi::{c_int, c_void};
use core::mem::{align_of, size_of};

/// Inline state owned by the display on the compositor thread.
pub(crate) struct DisplayFocusState {
    generation: Cell<u64>,
    emitting: Cell<bool>,
    pending_notification: Cell<bool>,
}

const _: () = {
    assert!(size_of::<DisplayFocusState>() <= size_of::<[u64; 2]>());
    assert!(align_of::<DisplayFocusState>() <= align_of::<[u64; 2]>());
};

impl DisplayFocusState {
    fn new() -> Self {
        Self {
            generation: Cell::new(0),
            emitting: Cell::new(false),
            pending_notification: Cell::new(false),
        }
    }

    pub(crate) fn generation(&self) -> u64 {
        self.generation.get()
    }

    fn advance(&self) -> u64 {
        let next = self.generation().wrapping_add(1);
        self.generation.set(next);
        next
    }
}

type FocusSignal = unsafe extern "C" fn(*mut c_void);

/// SAFETY: GObject initialization provides uniquely writable aligned storage.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_display_focus_state_init(state: *mut DisplayFocusState) {
    // SAFETY: The caller provides uninitialized storage for this object.
    unsafe { state.write(DisplayFocusState::new()) };
}

/// SAFETY: The display finalizes its initialized state exactly once, after all calls.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_display_focus_state_finalize(state: *mut DisplayFocusState) {
    // SAFETY: The caller exclusively owns the storage at this point.
    unsafe { state.drop_in_place() };
}

/// SAFETY: The state is initialized and live on the calling compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_display_focus_state_generation(state: *const DisplayFocusState) -> u64 {
    // SAFETY: The short borrow ends before returning the generation value.
    unsafe { &*state }.generation()
}

/// SAFETY: The caller pins the initialized state and its own generation slot
/// through the synchronous callback. The writable slot is separate from the owner.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_display_focus_state_begin(
    state: *const DisplayFocusState,
    generation: *mut u64,
    context: *mut c_void,
    stop: FocusSignal,
) -> c_int {
    // SAFETY: The writable generation slot is initialized by the dispatcher.
    let expected = unsafe { generation.read() };
    // SAFETY: The state is pinned for the whole focus operation.
    let current = unsafe { &*state }.generation();
    if current != expected {
        return 0;
    }

    // SAFETY: Copy the emission flag before invoking code which can reenter.
    let emitting = unsafe { &*state }.emitting.get();
    if emitting {
        // SAFETY: No borrow of native storage or the Rust state crosses this effect.
        unsafe { stop(context) };
    }

    // SAFETY: The caller still pins the owner after the stop effect. Increment
    // the live generation, matching the original order of the native adapter.
    let next = unsafe { &*state }.advance();
    // SAFETY: The operation owns the initialized slot, separate from the state.
    unsafe { generation.write(next) };
    1
}

/// SAFETY: The caller pins the initialized state until the synchronous emission
/// returns. Nested calls use the same compositor thread.
pub(crate) unsafe fn with_emission<T>(
    state: *const DisplayFocusState,
    emit: impl FnOnce() -> T,
) -> T {
    // SAFETY: The scope saves a value. The borrow ends before signal handlers run.
    let was_emitting = unsafe { &*state }.emitting.replace(true);
    let result = emit();
    // SAFETY: The caller still pins the owner after every nested emission unwinds.
    unsafe { &*state }.emitting.set(was_emitting);
    result
}

/// SAFETY: The state is initialized and live on the calling compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_display_focus_state_changed(state: *const DisplayFocusState) {
    // SAFETY: The mutation is confined to this callback-free operation.
    unsafe { &*state }.pending_notification.set(true);
}

/// SAFETY: The state is initialized and live on the calling compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_display_focus_state_take_notification(
    state: *const DisplayFocusState,
) -> c_int {
    // SAFETY: Clear the flag before returning so a notification can safely reenter.
    c_int::from(unsafe { &*state }.pending_notification.replace(false))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Emission {
        state: *const DisplayFocusState,
        stops: u8,
    }

    unsafe extern "C" fn stop(context: *mut c_void) {
        // SAFETY: The caller supplies the live test context for this callback.
        unsafe { (*context.cast::<Emission>()).stops += 1 };
    }

    unsafe extern "C" fn request_replacement(context: *mut c_void) {
        // SAFETY: The synchronous call owns the context and initializes the generation slot.
        let state = unsafe { (*context.cast::<Emission>()).state };
        let mut operation = 0;
        // SAFETY: The context and owner remain live across both synchronous operations.
        unsafe {
            assert_eq!(
                gr8_display_focus_state_begin(state, &mut operation, context, stop),
                1
            );
            assert_eq!(operation, 1);
            with_emission(state, || request_nested_replacement(context));
            assert_eq!(
                gr8_display_focus_state_begin(state, &mut operation, context, stop),
                0
            );
            assert_eq!(operation, 1);
            gr8_display_focus_state_changed(state);
        }
    }

    unsafe extern "C" fn request_nested_replacement(context: *mut c_void) {
        // SAFETY: The synchronous call owns the context and initializes the generation slot.
        let state = unsafe { (*context.cast::<Emission>()).state };
        let mut operation = 1;
        // SAFETY: The context and owner remain live across the synchronous operation.
        unsafe {
            assert_eq!(
                gr8_display_focus_state_begin(state, &mut operation, context, stop),
                1
            );
            assert_eq!(operation, 2);
            gr8_display_focus_state_changed(state);
        }
    }

    #[test]
    fn nested_emissions_keep_newest_generation_and_coalesce_publication() {
        let state = DisplayFocusState::new();
        let mut emission = Emission {
            state: &state,
            stops: 0,
        };
        let context = core::ptr::from_mut(&mut emission).cast();
        // SAFETY: Both stack values live through the synchronous calls. The callback
        // accesses the context through its raw pointer and owns no reference across reentry.
        unsafe {
            with_emission(&state, || request_replacement(context));
            assert_eq!(emission.stops, 2);
            let mut operation = 2;
            assert_eq!(
                gr8_display_focus_state_begin(&state, &mut operation, context, stop),
                1
            );
            assert_eq!(operation, 3);
            assert_eq!(emission.stops, 2);
            assert_eq!(gr8_display_focus_state_take_notification(&state), 1);
            assert_eq!(gr8_display_focus_state_take_notification(&state), 0);
        }
    }

    #[test]
    fn generation_wraps_without_a_sentinel() {
        let state = DisplayFocusState::new();
        state.generation.set(u64::MAX);
        assert_eq!(state.advance(), 0);
        assert_eq!(state.generation(), 0);
        let mut stale = u64::MAX;
        // SAFETY: The state and generation slot are live. The stale request
        // returns before invoking the callback, which may therefore have no data.
        unsafe {
            assert_eq!(
                gr8_display_focus_state_begin(&state, &mut stale, core::ptr::null_mut(), stop),
                0
            );
        }
        assert_eq!(stale, u64::MAX);
    }
}
