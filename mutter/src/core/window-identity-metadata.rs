// SPDX-License-Identifier: GPL-2.0-or-later
// Mutter window metadata. Upstream copyright notices remain in window.c.

use super::window_metadata::MetadataString;
use core::ffi::{c_char, c_int, c_uint, c_void};
use core::mem::{align_of, size_of};
use core::ptr;

struct IdentityMetadata {
    title: MetadataString,
    class: MetadataString,
    instance: MetadataString,
    startup_id: MetadataString,
}

const TITLE: c_uint = 0;
const CLASS: c_uint = 1;
const INSTANCE: c_uint = 2;
const STARTUP_ID: c_uint = 3;

const _: () = {
    assert!(size_of::<IdentityMetadata>() <= size_of::<[*mut c_void; 4]>());
    assert!(align_of::<IdentityMetadata>() <= align_of::<[*mut c_void; 4]>());
};

/// # Safety
/// GObject init provides uniquely writable aligned storage for the owner.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_identity_metadata_init(state: *mut IdentityMetadata) {
    // SAFETY: Initialization owns the uninitialized storage.
    unsafe {
        state.write(IdentityMetadata {
            title: MetadataString::new(),
            class: MetadataString::new(),
            instance: MetadataString::new(),
            startup_id: MetadataString::new(),
        })
    };
}

/// # Safety
/// GObject finalize owns the initialized storage on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_identity_metadata_finalize(state: *mut IdentityMetadata) {
    // SAFETY: There are no remaining users during retirement.
    let owner = unsafe { &*state };
    // SAFETY: Each field owns a separate GLib allocation or null.
    unsafe {
        owner.startup_id.clear();
        owner.class.clear();
        owner.instance.clear();
        owner.title.clear();
    }
}

/// # Safety
/// The caller supplies live state. The returned pointer is borrowed until
/// the same field changes or the window finalizes.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_identity_metadata_get(
    state: *const IdentityMetadata,
    field: c_uint,
) -> *const c_char {
    // SAFETY: The caller guarantees initialized state for this query.
    let owner = unsafe { &*state };
    match field {
        TITLE => owner.title.get(),
        CLASS => owner.class.get(),
        INSTANCE => owner.instance.get(),
        STARTUP_ID => owner.startup_id.get(),
        _ => ptr::null(),
    }
}

/// # Safety
/// The owner is live on the compositor thread and title is readable or null.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_identity_metadata_set_title(
    state: *const IdentityMetadata,
    title: *const c_char,
) -> c_int {
    // SAFETY: A non-null title is readable through the callback-free copy.
    c_int::from(unsafe { (&*state).title.set(title) })
}

/// # Safety
/// The owner is live and metadata inputs are readable C strings or null.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_identity_metadata_set_wm_class(
    state: *const IdentityMetadata,
    class: *const c_char,
    instance: *const c_char,
) -> c_int {
    // SAFETY: The owner remains live through the synchronous update.
    let owner = unsafe { &*state };
    // SAFETY: Both borrowed inputs are readable. Mutter 51.1 updates the
    // instance only when the class is unchanged.
    c_int::from(unsafe { owner.class.set(class) || owner.instance.set(instance) })
}

/// # Safety
/// The live owner and any non-null ID remain readable during the copy.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_identity_metadata_set_startup_id(
    state: *const IdentityMetadata,
    id: *const c_char,
) {
    // SAFETY: Replacement copies the readable string without native effects.
    unsafe { (&*state).startup_id.replace(id) };
}

/// # Safety
/// The native caller retains the window and initialized metadata. The
/// optional X11 group callback supplies a borrowed nullable string.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_identity_metadata_resolve_startup_id(
    state: *const IdentityMetadata,
    window: *mut c_void,
    group_id: Option<unsafe extern "C" fn(*mut c_void) -> *const c_char>,
) -> *const c_char {
    // SAFETY: Read the stored ID with no borrow across the group lookup.
    let id = unsafe { (&*state).startup_id.get() };
    if let Some(group_id) = group_id.filter(|_| id.is_null()) {
        // SAFETY: The callback is only supplied for a live X11 window.
        return unsafe { group_id(window) };
    }
    id
}
