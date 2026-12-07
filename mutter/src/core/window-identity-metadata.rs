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
}

const TITLE: c_uint = 0;
const CLASS: c_uint = 1;
const INSTANCE: c_uint = 2;

const _: () = {
    assert!(size_of::<IdentityMetadata>() <= size_of::<[*mut c_void; 3]>());
    assert!(align_of::<IdentityMetadata>() <= align_of::<[*mut c_void; 3]>());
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
