// SPDX-License-Identifier: GPL-2.0-or-later
// Port of startup sequence fields from Mutter 51.1 startup-notification.c.

use crate::window_state::window_metadata::MetadataString;
use core::cell::Cell;
use core::ffi::{c_char, c_int, c_uint};
use core::mem::{align_of, size_of};
use core::ptr;

struct SequenceState {
    text: [MetadataString; 5],
    timestamp: Cell<u64>,
    workspace: Cell<c_int>,
    completed: Cell<bool>,
}

const _: () = {
    assert!(size_of::<SequenceState>() <= size_of::<[u64; 7]>());
    assert!(align_of::<SequenceState>() <= align_of::<u64>());
};

/// # Safety
/// The uninitialized GObject private slot is uniquely writable and aligned.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_startup_sequence_state_init(state: *mut SequenceState) {
    // SAFETY: Initialization owns the slot before construct properties run.
    unsafe {
        state.write(SequenceState {
            text: [const { MetadataString::new() }; 5],
            timestamp: Cell::new(0),
            workspace: Cell::new(0),
            completed: Cell::new(false),
        })
    };
}

/// # Safety
/// GObject finalization exclusively owns the initialized slot.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_startup_sequence_state_finalize(state: *mut SequenceState) {
    // SAFETY: Finalization retires each GLib allocation exactly once.
    unsafe {
        for field in &(*state).text {
            field.clear();
        }
    }
}

/// # Safety
/// The owner is live on the compositor thread. The result remains borrowed
/// until that field is replaced or the GObject is finalized.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_startup_sequence_state_get_text(
    state: *const SequenceState,
    field: c_uint,
) -> *const c_char {
    // SAFETY: Read a borrowed pointer from the live owner without foreign calls.
    let state = unsafe { &*state };
    state
        .text
        .get(field as usize)
        .map_or(ptr::null(), MetadataString::get)
}

/// # Safety
/// The owner is initialized and text is a readable C string or null.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_startup_sequence_state_set_text(
    state: *const SequenceState,
    field: c_uint,
    text: *const c_char,
) {
    // SAFETY: The owner remains live throughout this callback-free copy.
    let state = unsafe { &*state };
    if let Some(field) = state.text.get(field as usize) {
        // SAFETY: The GValue remains live throughout the copy.
        unsafe { field.replace(text) };
    }
}

/// # Safety
/// The owner is live on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_startup_sequence_state_get_timestamp(state: *const SequenceState) -> u64 {
    // SAFETY: Read the current value without calling native code.
    unsafe { (*state).timestamp.get() }
}

/// # Safety
/// The owner is initialized and the property write runs on its owning thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_startup_sequence_state_set_timestamp(
    state: *const SequenceState,
    timestamp: u64,
) {
    // SAFETY: No foreign effects run during the property write.
    unsafe { (*state).timestamp.set(timestamp) };
}

/// # Safety
/// The owner is live on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_startup_sequence_state_get_workspace(
    state: *const SequenceState,
) -> c_int {
    // SAFETY: Read the current value without calling native code.
    unsafe { (*state).workspace.get() }
}

/// # Safety
/// The owner is initialized and the property write runs on its owning thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_startup_sequence_state_set_workspace(
    state: *const SequenceState,
    workspace: c_int,
) {
    // SAFETY: No foreign effects run during the property write.
    unsafe { (*state).workspace.set(workspace) };
}

/// # Safety
/// The owner is live on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_startup_sequence_state_get_completed(
    state: *const SequenceState,
) -> c_int {
    // SAFETY: No foreign effects run during the status read.
    c_int::from(unsafe { (*state).completed.get() })
}

/// # Safety
/// The owner is live on its owning thread. Emit complete only on the first
/// transition, after returning to native code without an active state borrow.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_startup_sequence_state_mark_completed(
    state: *const SequenceState,
) -> c_int {
    // SAFETY: Publish the completed flag before native handlers can reenter.
    c_int::from(!unsafe { (*state).completed.replace(true) })
}
