// SPDX-License-Identifier: GPL-2.0-or-later
// Wayland transaction entry ownership from Mutter 51.1.

use core::{
    ffi::{c_int, c_void},
    ptr,
};

type State = *mut c_void;
type CreateState = unsafe extern "C" fn() -> State;
type StateEffect = unsafe extern "C" fn(State);
type MergeState = unsafe extern "C" fn(State, State);

#[derive(Clone, Copy)]
struct Position {
    x: c_int,
    y: c_int,
}

pub(super) struct TransactionEntry {
    state: State,
    position: Option<Position>,
}

// SAFETY: This signature matches the GLib GObject ABI.
unsafe extern "C" {
    fn g_object_unref(state: State);
}

#[unsafe(no_mangle)]
extern "C" fn gr8_transaction_entry_new() -> *mut TransactionEntry {
    Box::into_raw(Box::new(TransactionEntry {
        state: ptr::null_mut(),
        position: None,
    }))
}

/// # Safety
/// The caller supplies an entry already detached from the transaction table.
/// The callback releases the state's buffer use count without unrefing the state.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_transaction_entry_free(
    entry: *mut TransactionEntry,
    release_buffer: StateEffect,
) {
    // SAFETY: The detached entry was allocated by gr8_transaction_entry_new.
    let entry = unsafe { Box::from_raw(entry) };
    if !entry.state.is_null() {
        // SAFETY: The box owns this reference during buffer retirement.
        unsafe {
            release_buffer(entry.state);
            g_object_unref(entry.state);
        }
    }
}

/// # Safety
/// A non-null entry is live on the compositor thread. The state is borrowed
/// until it is transferred or the entry is retired.
#[unsafe(no_mangle)]
pub(super) unsafe extern "C" fn gr8_transaction_entry_get_state(
    entry: *const TransactionEntry,
) -> State {
    // SAFETY: The caller guarantees that a non-null entry remains live.
    unsafe { entry.as_ref() }.map_or(ptr::null_mut(), |entry| entry.state)
}

/// # Safety
/// The entry stays live during creation. The constructor returns an owned
/// state reference and does not access the transaction.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_transaction_entry_ensure_state(
    entry: *mut TransactionEntry,
    create: CreateState,
) -> State {
    // SAFETY: The caller keeps the entry live.
    let state = unsafe { (*entry).state };
    if !state.is_null() {
        return state;
    }
    // SAFETY: This constructor returns an owned reference and leaves the entry alone.
    let state = unsafe { create() };
    // SAFETY: The entry takes the constructor's reference.
    unsafe { (*entry).state = state };
    state
}

/// # Safety
/// The compositor lends this entry exclusively while setting its position.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_transaction_entry_set_position(
    entry: &mut TransactionEntry,
    x: c_int,
    y: c_int,
) {
    entry.position = Some(Position { x, y });
}

/// # Safety
/// The entry is live and x/y are separate writable surface fields.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_transaction_entry_apply_position(
    entry: &TransactionEntry,
    x: &mut c_int,
    y: &mut c_int,
) {
    if let Some(position) = entry.position {
        *x = position.x;
        *y = position.y;
    }
}

/// # Safety
/// Both entries are distinct and live on the compositor thread. The merge
/// callback borrows the two states, transfers their payload, and keeps the
/// destination live. The source reference is released after merge.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_transaction_entry_merge(
    from: *mut TransactionEntry,
    to: *mut TransactionEntry,
    merge: MergeState,
) {
    // SAFETY: Publish the latest position before any native effects.
    if let Some(position) = unsafe { (*from).position } {
        unsafe { (*to).position = Some(position) };
    }
    // SAFETY: Take the source reference without retaining a Rust borrow.
    let source = unsafe { ptr::replace(&raw mut (*from).state, ptr::null_mut()) };
    if source.is_null() {
        return;
    }
    // SAFETY: Both entries are live and distinct.
    let destination = unsafe { (*to).state };
    if destination.is_null() {
        // SAFETY: Transfer the source reference to the empty destination.
        unsafe { (*to).state = source };
    } else {
        // SAFETY: The merge consumes payload, and the source reference stays
        // live until that operation returns. Its buffer use has been transferred.
        unsafe {
            merge(source, destination);
            g_object_unref(source);
        }
    }
}

/// # Safety
/// The entry and surface slot stay live. The slot holds an owned pending state
/// distinct from any state owned by the entry. The constructor returns an
/// owned fresh state. Merge transfers payload and reset prepares the vacated
/// source for reuse without changing its reference ownership.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_transaction_entry_merge_pending(
    entry: *mut TransactionEntry,
    pending: *mut State,
    create: CreateState,
    merge: MergeState,
    reset: StateEffect,
) {
    // SAFETY: The entry is live during the state lookup.
    let destination = unsafe { (*entry).state };
    if destination.is_null() {
        // SAFETY: The constructor leaves the entry and surface slot alone.
        let fresh = unsafe { create() };
        // SAFETY: Publish the replacement on the surface and transfer the
        // old reference in one step without crossing a native effect.
        unsafe { (*entry).state = pending.replace(fresh) };
    } else {
        // SAFETY: The surface retains the distinct source through merge and reset.
        unsafe {
            let source = pending.read();
            merge(source, destination);
            reset(source);
        }
    }
}
