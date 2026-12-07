// SPDX-License-Identifier: GPL-2.0-or-later

extern crate alloc;

use self::alloc::{boxed::Box, collections::BTreeSet, vec::Vec};
use core::cell::RefCell;
use core::ffi::{c_uint, c_void};
use core::ptr::NonNull;

/// Owns the display's Wayland membership on the compositor thread. Native
/// windows remain owned by Mutter from manage until unmanage.
#[derive(Default)]
struct WaylandWindows {
    windows: RefCell<BTreeSet<NonNull<c_void>>>,
}

impl WaylandWindows {
    fn register(&self, window: NonNull<c_void>) {
        self.windows.borrow_mut().insert(window);
    }

    fn unregister(&self, window: NonNull<c_void>) {
        self.windows.borrow_mut().remove(&window);
    }

    fn snapshot(&self) -> Vec<NonNull<c_void>> {
        self.windows.borrow().iter().copied().collect()
    }
}

type Prepend = unsafe extern "C" fn(*const *mut c_void, usize, *mut c_void, c_uint) -> *mut c_void;

#[unsafe(no_mangle)]
extern "C" fn gr8_display_wayland_windows_new() -> *mut WaylandWindows {
    Box::into_raw(Box::default())
}

/// SAFETY: The display exclusively owns a handle returned by `new` and has
/// finished the last possible native registration, fetch or unregistration.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_display_wayland_windows_free(members: *mut WaylandWindows) {
    // SAFETY: Teardown consumes the unique allocation without touching windows.
    drop(unsafe { Box::from_raw(members) });
}

/// The caller pins a live registry and managed window on the compositor thread.
#[unsafe(no_mangle)]
extern "C" fn gr8_display_wayland_windows_register(
    members: &WaylandWindows,
    window: NonNull<c_void>,
) {
    members.register(window);
}

/// The caller still holds a live registry and window during unmanage.
#[unsafe(no_mangle)]
extern "C" fn gr8_display_wayland_windows_unregister(
    members: &WaylandWindows,
    window: NonNull<c_void>,
) {
    members.unregister(window);
}

/// SAFETY: C pins initialized state on the compositor thread. The callback
/// takes only a scoped snapshot of borrowed window identities. It reads window
/// type/flags and allocates native list links without dispatching callbacks.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_display_wayland_windows_prepend(
    members: Option<&WaylandWindows>,
    list: *mut c_void,
    flags: c_uint,
    prepend: Prepend,
) -> *mut c_void {
    let Some(members) = members else { return list };
    let windows = members.snapshot();
    if windows.is_empty() {
        return list;
    }
    // SAFETY: `NonNull<c_void>` has the layout of a thin pointer. The vector
    // keeps the array readable until the callback returns, with no set borrow.
    unsafe { prepend(windows.as_ptr().cast(), windows.len(), list, flags) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duplicate_registration_and_missing_removal_are_idempotent() {
        let members = WaylandWindows::default();
        let mut a = 0u8;
        let mut b = 0u8;
        let a = NonNull::from(&mut a).cast();
        let b = NonNull::from(&mut b).cast();

        members.register(a);
        members.register(a);
        members.unregister(b);
        assert_eq!(members.snapshot(), [a]);

        members.unregister(a);
        members.unregister(a);
        assert!(members.snapshot().is_empty());
        members.register(b);
        assert_eq!(members.snapshot(), [b]);
    }

    #[test]
    fn snapshot_values_do_not_borrow_the_registry() {
        let members = WaylandWindows::default();
        let mut a = 0u8;
        let mut b = 0u8;
        let a = NonNull::from(&mut a).cast();
        let b = NonNull::from(&mut b).cast();

        members.register(a);
        let old = members.snapshot();
        members.unregister(a);
        members.register(b);
        assert_eq!(old, [a]);
        assert_eq!(members.snapshot(), [b]);
    }
}
