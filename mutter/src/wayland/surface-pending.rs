// SPDX-License-Identifier: GPL-2.0-or-later
// The strong pending-state reference of a Mutter Wayland surface.

use core::{ffi::c_void, ptr};

type State = *mut c_void;

#[repr(transparent)]
pub(super) struct SurfacePending(State);

// SAFETY: This signature matches the GLib GObject ABI.
unsafe extern "C" {
    fn g_object_unref(object: State);
}

/// # Safety
/// The surface lends uninitialized writable storage and gives this owner
/// one strong reference to its initial pending GObject.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_surface_pending_init(owner: *mut SurfacePending, state: State) {
    // SAFETY: The slot is initialized once before publication.
    unsafe { owner.write(SurfacePending(state)) };
}

/// # Safety
/// The surface lends a live slot on the compositor thread. The result is
/// borrowed until the next transfer or retirement of the pending state.
#[unsafe(no_mangle)]
pub(super) unsafe extern "C" fn gr8_surface_pending_get(owner: &SurfacePending) -> State {
    owner.0
}

/// # Safety
/// The surface lends its live pending owner and transfers a fresh reference.
/// The returned reference belongs to the caller.
pub(super) unsafe fn replace_pending(owner: *mut SurfacePending, state: State) -> State {
    // SAFETY: The call exchanges ownership without invoking native effects.
    unsafe { ptr::replace(&raw mut (*owner).0, state) }
}

/// # Safety
/// The surface and slot remain live across retirement of the detached state.
#[unsafe(no_mangle)]
pub(super) unsafe extern "C" fn gr8_surface_pending_clear(owner: *mut SurfacePending) {
    // SAFETY: Expose the empty slot before GObject retirement can reenter.
    let state = unsafe { replace_pending(owner, ptr::null_mut()) };
    if !state.is_null() {
        // SAFETY: The detached pointer carries one strong reference.
        unsafe { g_object_unref(state) };
    }
}
