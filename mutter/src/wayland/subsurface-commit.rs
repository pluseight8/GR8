// SPDX-License-Identifier: GPL-2.0-or-later
// Synchronized wl_subsurface mode and cached transaction ownership.

use core::{
    ffi::{c_int, c_void},
    ptr,
};

type Handle = *mut c_void;

#[derive(Default)]
#[repr(C)]
struct SubsurfaceCommit {
    cached: Handle,
    synchronized: c_int,
}

const _: () = {
    assert!(size_of::<SubsurfaceCommit>() == size_of::<[Handle; 2]>());
    assert!(align_of::<SubsurfaceCommit>() == align_of::<Handle>());
};

/// # Safety
/// The caller lends a new aligned slot from a live surface.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_subsurface_commit_init(state: *mut SubsurfaceCommit) {
    // SAFETY: Initialization happens before the slot is published.
    unsafe { state.write(SubsurfaceCommit::default()) };
}

/// # Safety
/// The caller exclusively lends an initialized slot on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_subsurface_commit_set_sync(
    state: &mut SubsurfaceCommit,
    synchronized: c_int,
) -> c_int {
    let updated = c_int::from(synchronized != 0);
    c_int::from(core::mem::replace(&mut state.synchronized, updated) != updated)
}

/// # Safety
/// The slot and any immediate parent are live on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_subsurface_commit_is_synchronized(
    state: *const SubsurfaceCommit,
    parent: Handle,
    parent_is_synchronized: unsafe extern "C" fn(Handle) -> c_int,
) -> c_int {
    // SAFETY: Copy the mode before calling into role dispatch.
    let synchronized = unsafe { (*state).synchronized != 0 };
    // SAFETY: A non-null parent is live for this native query.
    c_int::from(synchronized || parent.is_null() || unsafe { parent_is_synchronized(parent) != 0 })
}

/// # Safety
/// The slot and compositor are live. The native allocator creates one
/// caller-owned pending transaction and does not enter protocol callbacks.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_subsurface_commit_ensure(
    state: *mut SubsurfaceCommit,
    compositor: Handle,
    create: unsafe extern "C" fn(Handle) -> Handle,
) -> Handle {
    // SAFETY: Access is confined to the compositor thread. No Rust borrow of
    // the slot spans the native allocation.
    unsafe {
        if (*state).cached.is_null() {
            (*state).cached = create(compositor);
        }
        (*state).cached
    }
}

/// # Safety
/// The compositor exclusively lends the initialized slot. The caller takes
/// ownership of the detached transaction, if present.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_subsurface_commit_take(state: &mut SubsurfaceCommit) -> Handle {
    core::mem::replace(&mut state.cached, ptr::null_mut())
}

/// # Safety
/// The slot is live on the compositor thread. The effect consumes a
/// detached transaction when provided with a non-null one.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_subsurface_commit_flush(
    state: *mut SubsurfaceCommit,
    commit: unsafe extern "C" fn(Handle),
) -> c_int {
    // SAFETY: A synchronized descendant stops this desync traversal.
    if unsafe { (*state).synchronized } != 0 {
        return 0;
    }
    // SAFETY: Detach before native commit, which can publish new work.
    let cached = unsafe { gr8_subsurface_commit_take(&mut *state) };
    if !cached.is_null() {
        // SAFETY: The native commit consumes the detached owner.
        unsafe { commit(cached) };
    }
    1
}
