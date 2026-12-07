// SPDX-License-Identifier: GPL-2.0-or-later

extern crate std;

use self::std::collections::{HashMap, hash_map::Entry};
use core::cell::RefCell;
use core::ffi::{c_int, c_void};
use core::ptr::{NonNull, null_mut};

/// A display's index of live stamp identities. The index borrows every target
/// until window unmanage removes it. Readers do not retain any map storage.
#[derive(Default)]
struct WindowStamps {
    windows: RefCell<HashMap<u64, NonNull<c_void>>>,
}

impl WindowStamps {
    fn register(&self, stamp: u64, window: NonNull<c_void>) -> bool {
        let mut windows = self.windows.borrow_mut();
        let Entry::Vacant(entry) = windows.entry(stamp) else {
            return false;
        };
        entry.insert(window);
        true
    }

    fn lookup(&self, stamp: u64) -> *mut c_void {
        self.windows
            .borrow()
            .get(&stamp)
            .map_or(null_mut(), |window| window.as_ptr())
    }

    fn unregister(&self, stamp: u64) -> bool {
        self.windows.borrow_mut().remove(&stamp).is_some()
    }
}

#[unsafe(no_mangle)]
extern "C" fn gr8_display_window_stamps_new() -> *mut WindowStamps {
    self::std::boxed::Box::into_raw(self::std::boxed::Box::default())
}

/// SAFETY: The caller owns this handle from `gr8_display_window_stamps_new`.
/// Compositor teardown has ended lookups and will never reuse the handle.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_display_window_stamps_free(stamps: *mut WindowStamps) {
    // SAFETY: The display clears its sole handle while freeing the registry.
    drop(unsafe { self::std::boxed::Box::from_raw(stamps) });
}

/// `stamps` refers to a live display registry on the compositor thread or is
/// absent after teardown. Any returned pointer is borrowed from managed Mutter
/// state and callers must hold their own reference across native callbacks.
#[unsafe(no_mangle)]
extern "C" fn gr8_display_window_stamps_lookup(
    stamps: Option<&WindowStamps>,
    stamp: u64,
) -> *mut c_void {
    stamps.map_or(null_mut(), |stamps| stamps.lookup(stamp))
}

/// The caller pins a live registry on the compositor thread. The window
/// remains valid through unmanage, which unregisters it before finalization.
#[unsafe(no_mangle)]
extern "C" fn gr8_display_window_stamps_register(
    stamps: &WindowStamps,
    stamp: u64,
    window: NonNull<c_void>,
) -> c_int {
    c_int::from(stamps.register(stamp, window))
}

/// The caller pins a live registry on the compositor thread until removal ends.
#[unsafe(no_mangle)]
extern "C" fn gr8_display_window_stamps_unregister(stamps: &WindowStamps, stamp: u64) -> c_int {
    c_int::from(stamps.unregister(stamp))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn observed_identity_exists_until_explicit_removal() {
        let registry = WindowStamps::default();
        let mut a = 0u8;
        let mut b = 0u8;
        let a = NonNull::from(&mut a).cast();
        let b = NonNull::from(&mut b).cast();
        let stamp = 0x1_0000_0000;
        let distant = 0x2_0000_0000;

        assert!(registry.register(stamp, a));
        assert!(registry.register(distant, b));
        assert!(!registry.register(stamp, b));
        assert_eq!(registry.lookup(stamp), a.as_ptr());
        assert_eq!(registry.lookup(distant), b.as_ptr());
        assert!(!registry.unregister(u64::MAX));
        assert!(registry.unregister(stamp));
        assert!(registry.lookup(stamp).is_null());
        assert_eq!(registry.lookup(distant), b.as_ptr());
        assert!(!registry.unregister(stamp));
    }

    #[test]
    fn displays_keep_independent_maps_for_identical_keys() {
        let a = WindowStamps::default();
        let b = WindowStamps::default();
        let mut target = 0u8;
        let target = NonNull::from(&mut target).cast();

        assert!(a.register(u64::MAX, target));
        assert!(b.register(u64::MAX, target));
        assert!(a.unregister(u64::MAX));
        assert!(a.lookup(u64::MAX).is_null());
        assert_eq!(b.lookup(u64::MAX), target.as_ptr());
    }
}
