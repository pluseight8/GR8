// SPDX-License-Identifier: GPL-2.0-or-later
// GTK identity from Mutter 51.1. Upstream notices remain in window.c and window-props.c.

use super::window_metadata::MetadataString;
use core::{
    ffi::{c_char, c_void},
    mem::{align_of, size_of},
};

const COUNT: usize = 6;

#[derive(Clone, Copy)]
#[repr(u32)]
pub(crate) enum Field {
    ApplicationId,
    UniqueBusName,
    AppMenuPath,
    MenubarPath,
    ApplicationObjectPath,
    WindowObjectPath,
}

use Field::{
    AppMenuPath, ApplicationId, ApplicationObjectPath, MenubarPath, UniqueBusName, WindowObjectPath,
};

const UPDATE_ORDER: [Field; COUNT] = [
    ApplicationId,
    UniqueBusName,
    AppMenuPath,
    MenubarPath,
    ApplicationObjectPath,
    WindowObjectPath,
];

pub(crate) struct GtkIdentity {
    strings: [MetadataString; COUNT],
}

const _: () = {
    assert!(size_of::<GtkIdentity>() <= size_of::<[usize; COUNT]>());
    assert!(align_of::<GtkIdentity>() <= align_of::<[usize; COUNT]>());
};

/// SAFETY: GObject initialization provides uniquely writable aligned storage.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn gr8_window_gtk_identity_init(state: *mut GtkIdentity) {
    // SAFETY: This is uninitialized instance storage.
    unsafe {
        state.write(GtkIdentity {
            strings: [const { MetadataString::new() }; COUNT],
        });
    }
}

/// SAFETY: The window owner is live on the compositor thread. The returned
/// nullable pointer is borrowed until this field changes or the window finalizes.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn gr8_window_gtk_identity_get(
    state: *const GtkIdentity,
    field: Field,
) -> *const c_char {
    // SAFETY: This synchronous getter borrows only the selected live string.
    unsafe { &*state }.strings[field as usize].get()
}

/// SAFETY: The owner is live. A non-null input is a valid borrowed C string.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn gr8_window_gtk_identity_replace(
    state: *const GtkIdentity,
    field: Field,
    value: *const c_char,
) {
    // SAFETY: X11 replaces this field even when the new bytes are unchanged.
    unsafe { (*state).strings[field as usize].replace(value) };
}

/// SAFETY: All inputs remain readable for this synchronous update. The caller
/// holds the window and has frozen GObject notifications before entering.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn gr8_window_gtk_identity_update(
    state: *const GtkIdentity,
    inputs: *const [*const c_char; COUNT],
    window: *mut c_void,
    notify: unsafe extern "C" fn(*mut c_void, Field),
) {
    // SAFETY: The caller provides one complete input array.
    let inputs = unsafe { inputs.read() };
    for field in UPDATE_ORDER {
        let index = field as usize;
        // SAFETY: Each input is nullable or a valid string. This borrow ends
        // before passing control to the native notification queue.
        if unsafe { (*state).strings[index].set(inputs[index]) } {
            // SAFETY: The held window receives this frozen notification.
            unsafe { notify(window, field) };
        }
    }
}

/// SAFETY: The window finalizer retires its initialized instance storage.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn gr8_window_gtk_identity_clear(state: *const GtkIdentity) {
    // Preserve the inherited retirement order, which differs from notification.
    for field in [
        ApplicationId,
        UniqueBusName,
        ApplicationObjectPath,
        WindowObjectPath,
        AppMenuPath,
        MenubarPath,
    ] {
        // SAFETY: Each of these slots owns its allocation, if present.
        unsafe { (*state).strings[field as usize].clear() };
    }
}
