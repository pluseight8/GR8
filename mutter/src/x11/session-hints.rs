// SPDX-License-Identifier: GPL-2.0-or-later
// Port of Mutter 51.1's X11 session hints from window-x11.c.

use super::window_metadata::MetadataString;
use core::cell::Cell;
use core::ffi::{c_char, c_int, c_ulong, c_void};
use core::mem::{align_of, size_of};

type Window = *mut c_void;
type Xid = c_ulong;

struct SessionHints {
    leader: Cell<Xid>,
    id: MetadataString,
}

const _: () = {
    assert!(size_of::<SessionHints>() <= size_of::<[usize; 2]>());
    assert!(align_of::<SessionHints>() <= align_of::<usize>());
};

#[repr(C)]
struct Snapshot {
    leader: Xid,
    id: *const c_char,
}

#[repr(C)]
struct Services {
    read_leader: unsafe extern "C" fn(Window, Xid) -> Xid,
    ancestor_leader: unsafe extern "C" fn(Window) -> Xid,
    allow_fallback: unsafe extern "C" fn(Window) -> c_int,
    read_id: unsafe extern "C" fn(Window, Xid) -> *mut c_char,
    log_fallback: unsafe extern "C" fn(Window),
}

/// # Safety
/// The constructor supplies a writable, aligned private GObject slot.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_x11_session_hints_init(state: *mut SessionHints) {
    // SAFETY: GObject initialization exclusively owns the slot.
    unsafe {
        state.write(SessionHints {
            leader: Cell::new(0),
            id: MetadataString::new(),
        })
    };
}

/// # Safety
/// The owner is initialized and finalization runs after its last use.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_x11_session_hints_finalize(state: *mut SessionHints) {
    // SAFETY: The ID is null or a unique GLib allocation.
    unsafe { (*state).id.clear() };
}

/// # Safety
/// The window, private state and native callbacks remain live for this
/// synchronous call. The native property reader transfers its allocation.
/// The caller may immediately read the returned borrowed ID for diagnostics.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_x11_session_hints_update(
    state: *const SessionHints,
    window: Window,
    xid: Xid,
    services: &Services,
) -> Snapshot {
    // SAFETY: Reset the initialized owner before consulting native state.
    unsafe {
        (*state).leader.set(0);
        (*state).id.clear();
    }
    // SAFETY: The adapter provides the live window and synchronous readers.
    let mut leader = unsafe { (services.read_leader)(window, xid) };
    if leader == 0 {
        // SAFETY: The native walk visits the window's current transients.
        leader = unsafe { (services.ancestor_leader)(window) };
    }

    let target = if leader != 0 {
        // SAFETY: Publish the leader before querying its session ID.
        unsafe { (*state).leader.set(leader) };
        Some(leader)
    } else {
        // SAFETY: The native adapter logs the missing leader and reads preferences.
        (unsafe { (services.allow_fallback)(window) } != 0).then_some(xid)
    };
    if let Some(target) = target {
        // SAFETY: The synchronous property reader transfers the returned string.
        let id = unsafe { (services.read_id)(window, target) };
        // SAFETY: The returned allocation is distinct from the current allocation.
        unsafe { (*state).id.replace_owned(id) };
        if leader == 0 && !id.is_null() {
            // SAFETY: Publish the workaround value before the native diagnostic.
            unsafe { (services.log_fallback)(window) };
        }
    }

    // SAFETY: The native adapter borrows the current value for its next diagnostic.
    let state = unsafe { &*state };
    Snapshot {
        leader: state.leader.get(),
        id: state.id.get(),
    }
}
