// SPDX-License-Identifier: GPL-2.0-or-later

extern crate alloc;

use self::alloc::{boxed::Box, collections::BTreeMap, collections::btree_map::Entry};
use core::cell::RefCell;
use core::ffi::{c_int, c_ulong, c_void};
use core::ptr::{NonNull, null_mut};

/// Owns the association from XSync resource IDs to borrowed counters. Xlib
/// owns the native alarm, and Mutter owns each counter until unregistering it.
#[derive(Default)]
struct SyncAlarms {
    counters: RefCell<BTreeMap<c_ulong, NonNull<c_void>>>,
}

impl SyncAlarms {
    fn register(&self, alarm: c_ulong, counter: NonNull<c_void>) -> bool {
        let mut counters = self.counters.borrow_mut();
        let Entry::Vacant(entry) = counters.entry(alarm) else {
            return false;
        };
        entry.insert(counter);
        true
    }

    fn lookup(&self, alarm: c_ulong) -> *mut c_void {
        self.counters
            .borrow()
            .get(&alarm)
            .map_or(null_mut(), |counter| counter.as_ptr())
    }

    fn unregister(&self, alarm: c_ulong) -> bool {
        self.counters.borrow_mut().remove(&alarm).is_some()
    }
}

#[unsafe(no_mangle)]
extern "C" fn gr8_x11_sync_alarms_new() -> *mut SyncAlarms {
    Box::into_raw(Box::default())
}

/// SAFETY: The X11 display exclusively owns a handle returned by `new` and has
/// completed window unmanage. No callback can access the handle after free.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_x11_sync_alarms_free(alarms: *mut SyncAlarms) {
    // SAFETY: X11 display disposal consumes the single registry allocation.
    drop(unsafe { Box::from_raw(alarms) });
}

/// The caller pins a live registry on the compositor thread or passes null
/// during teardown. The returned counter is borrowed and never outlives removal.
#[unsafe(no_mangle)]
extern "C" fn gr8_x11_sync_alarms_lookup(
    alarms: Option<&SyncAlarms>,
    alarm: c_ulong,
) -> *mut c_void {
    alarms.map_or(null_mut(), |alarms| alarms.lookup(alarm))
}

/// The caller pins initialized state and its counter on the compositor thread.
#[unsafe(no_mangle)]
extern "C" fn gr8_x11_sync_alarms_register(
    alarms: &SyncAlarms,
    alarm: c_ulong,
    counter: NonNull<c_void>,
) -> c_int {
    c_int::from(alarms.register(alarm, counter))
}

/// The caller pins initialized state until the native alarm is retired.
#[unsafe(no_mangle)]
extern "C" fn gr8_x11_sync_alarms_unregister(alarms: &SyncAlarms, alarm: c_ulong) -> c_int {
    c_int::from(alarms.unregister(alarm))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replacing_an_alarm_preserves_independent_counter_routes() {
        let alarms = SyncAlarms::default();
        let mut a = 0u8;
        let mut b = 0u8;
        let a = NonNull::from(&mut a).cast();
        let b = NonNull::from(&mut b).cast();
        let original = 7;
        let replacement = c_ulong::MAX;

        assert!(alarms.register(original, a));
        assert!(!alarms.register(original, b));
        assert!(alarms.register(replacement, b));
        assert_eq!(alarms.lookup(original), a.as_ptr());
        assert!(alarms.unregister(original));
        assert!(alarms.lookup(original).is_null());
        assert!(!alarms.unregister(original));
        assert_eq!(alarms.lookup(replacement), b.as_ptr());
    }
}
