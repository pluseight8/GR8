// SPDX-License-Identifier: GPL-2.0-or-later
// Mutter window metadata. The upstream copyright notices remain in window.c.

use core::ffi::{c_char, c_int, c_uint, c_void};
use core::{ptr, slice};

use super::window_metadata::MetadataString;

#[repr(transparent)]
pub(crate) struct SandboxedId(MetadataString);

const _: () = {
    assert!(size_of::<SandboxedId>() == size_of::<usize>());
    assert!(align_of::<SandboxedId>() == align_of::<usize>());
};

type ParseLabel = unsafe extern "C" fn(*const SandboxedId, *mut c_char, usize);

#[repr(C)]
pub(crate) struct ResolverServices {
    read_pid: unsafe extern "C" fn(*mut c_void) -> c_int,
    read_flatpak: unsafe extern "C" fn(c_uint, *mut *mut c_char) -> c_int,
    read_snap: unsafe extern "C" fn(c_uint, *const SandboxedId, ParseLabel),
}

/// # Safety
/// The constructor supplies writable pointer-aligned storage for one string.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn gr8_window_sandboxed_id_init(state: *mut SandboxedId) {
    // SAFETY: GObject initialization owns the uninitialized storage.
    unsafe { state.write(SandboxedId(MetadataString::new())) };
}

/// # Safety
/// The native window remains live while borrowing the current string.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn gr8_window_sandboxed_id_get(
    state: *const SandboxedId,
) -> *const c_char {
    // SAFETY: Copy the borrowed pointer out of the initialized owner.
    unsafe { (*state).0.get() }
}

/// # Safety
/// Native finalization retains the initialized string storage during retirement.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn gr8_window_sandboxed_id_clear(state: *const SandboxedId) {
    // SAFETY: The live owner transfers its previous allocation for release.
    unsafe { (*state).0.clear() };
}

/// # Safety
/// The native constructor retains the window and initialized state. Services
/// run synchronously. A successful Flatpak read transfers a GLib string or
/// null. The Snap reader borrows its writable NUL-terminated buffer to the parser.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn gr8_window_sandboxed_id_resolve(
    state: *const SandboxedId,
    window: *mut c_void,
    services: &ResolverServices,
) {
    // SAFETY: Clear the initialized owner before consulting the window.
    unsafe { gr8_window_sandboxed_id_clear(state) };
    // SAFETY: The native constructor keeps the window live for this call.
    let pid = unsafe { (services.read_pid)(window) };
    if pid < 1 {
        return;
    }

    let mut flatpak = ptr::null_mut();
    // SAFETY: The positive PID and writable result slot live for this call.
    if unsafe { (services.read_flatpak)(pid as c_uint, &mut flatpak) } != 0 {
        // SAFETY: The native reader transferred a GLib allocation or null.
        unsafe { (*state).0.replace_owned(flatpak) };
        // Loading the key file suppresses the fallback even without an ID.
        return;
    }

    // SAFETY: The synchronous reader keeps its label buffer live while parsing.
    unsafe { (services.read_snap)(pid as c_uint, state, parse_snap_label) };
}

/// # Safety
/// The native reader supplies length writable bytes followed by a NUL and
/// keeps state live. The label bytes need not be UTF-8.
unsafe extern "C" fn parse_snap_label(
    state: *const SandboxedId,
    label: *mut c_char,
    length: usize,
) {
    // SAFETY: GLib owns this writable buffer and its trailing NUL.
    let bytes = unsafe { slice::from_raw_parts_mut(label.cast::<u8>(), length + 1) };
    let prefix = b"snap.";
    if !bytes.starts_with(prefix) {
        return;
    }
    let suffix = &mut bytes[prefix.len()..];
    for byte in suffix.iter_mut() {
        match *byte {
            0 => break,
            b' ' => {
                *byte = 0;
                break;
            }
            b'.' => *byte = b'_',
            _ => {}
        }
    }
    // SAFETY: The suffix ends at the original or newly inserted NUL. The
    // retained ID is copied before the reader frees the temporary buffer.
    unsafe { (*state).0.replace(suffix.as_ptr().cast()) };
}
