// SPDX-License-Identifier: GPL-2.0-or-later
// Port of Mutter 51.1's Wayland configure reference slots. Upstream notices
// remain in meta-window-wayland.c.

use core::ffi::{c_int, c_void};
use core::mem::{align_of, replace, size_of};
use core::ptr;

type Configuration = *mut c_void;
type Release = unsafe extern "C" fn(Configuration);

struct ConfigureSnapshots {
    sent: Configuration,
    acknowledged: Configuration,
}

const _: () = {
    assert!(size_of::<ConfigureSnapshots>() <= size_of::<[usize; 2]>());
    assert!(align_of::<ConfigureSnapshots>() <= align_of::<[usize; 2]>());
    assert!(!core::mem::needs_drop::<ConfigureSnapshots>());
};

impl ConfigureSnapshots {
    const fn new() -> Self {
        Self {
            sent: ptr::null_mut(),
            acknowledged: ptr::null_mut(),
        }
    }
}

/// # Safety
/// The Wayland window constructor exclusively owns the aligned storage.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_configure_snapshots_init(state: *mut ConfigureSnapshots) {
    // SAFETY: Construction owns the uninitialized storage.
    unsafe { state.write(ConfigureSnapshots::new()) };
}

/// # Safety
/// The caller supplies live state on the compositor thread. The returned
/// configuration is borrowed until the next publication of its slot.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_configure_snapshots_read(
    state: *const ConfigureSnapshots,
    acknowledged: c_int,
) -> Configuration {
    // SAFETY: Copy the raw pointer without keeping a reference to the owner.
    unsafe {
        if acknowledged != 0 {
            (*state).acknowledged
        } else {
            (*state).sent
        }
    }
}

/// # Safety
/// The caller supplies live state and pins the window through `release`.
/// `release` consumes one reference and may reenter the owner.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_configure_snapshots_clear(
    state: *mut ConfigureSnapshots,
    acknowledged: c_int,
    release: Release,
) {
    // SAFETY: Move the previous reference out before any native effect.
    let previous = unsafe {
        if acknowledged != 0 {
            replace(&mut (*state).acknowledged, ptr::null_mut())
        } else {
            replace(&mut (*state).sent, ptr::null_mut())
        }
    };
    if !previous.is_null() {
        // SAFETY: The taken slot transfers one native reference.
        unsafe { release(previous) };
    }
}

/// # Safety
/// The caller pins the window and transfers one reference to a non-null
/// configuration already sent to the client. `release` consumes the previous
/// reference and may reenter the owner.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_configure_snapshots_sent(
    state: *mut ConfigureSnapshots,
    configuration: Configuration,
    release: Release,
) {
    // Publish after the wire send and before any destructor can reenter.
    // SAFETY: The short exclusive borrow ends before releasing the previous slot.
    let previous = unsafe { replace(&mut (*state).sent, configuration) };
    if !previous.is_null() {
        // SAFETY: The previous slot transfers one native reference.
        unsafe { release(previous) };
    }
}

/// # Safety
/// The caller pins the window and transfers one reference to `configuration`.
/// `release` consumes the old native reference and may reenter. The caller owns
/// any returned reference from a nested publication.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_configure_snapshots_acknowledged(
    state: *mut ConfigureSnapshots,
    configuration: Configuration,
    release: Release,
) -> Configuration {
    // SAFETY: Move the old slot out before any native effect.
    let previous = unsafe { replace(&mut (*state).acknowledged, ptr::null_mut()) };
    if !previous.is_null() {
        // SAFETY: The detached slot transfers one native reference.
        unsafe { release(previous) };
    }
    // Let the caller apply this commit's geometry before releasing a nested ack.
    // SAFETY: The caller pins the live owner across the old release callback.
    unsafe { replace(&mut (*state).acknowledged, configuration) }
}
