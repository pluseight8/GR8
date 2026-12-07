// SPDX-License-Identifier: GPL-2.0-or-later

#[cfg(test)]
extern crate std;

use core::{
    ffi::{c_int, c_ulong, c_void},
    ptr,
};
use std::{
    boxed::Box,
    collections::{BTreeMap, btree_map::Entry},
};

/// Index for one X11 display. Window membership still owns native group
/// references. Each copied leader XID maps to one borrowed group identity.
#[derive(Default)]
pub(crate) struct Groups {
    groups: BTreeMap<c_ulong, *mut c_void>,
}

/// SAFETY: The caller provides a null or live owner on the compositor
/// thread. It may borrow the result while the matching group stays live.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn gr8_x11_groups_lookup(
    owner: *const Groups,
    leader: c_ulong,
) -> *mut c_void {
    // SAFETY: A non-null pointer belongs to the calling display.
    unsafe { owner.as_ref() }
        .and_then(|owner| owner.groups.get(&leader).copied())
        .unwrap_or(ptr::null_mut())
}

/// SAFETY: The caller pins a writable owner slot on the compositor thread.
/// The borrowed native group remains live until it is unregistered.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn gr8_x11_groups_register(
    slot: *mut *mut Groups,
    leader: c_ulong,
    group: *mut c_void,
) -> c_int {
    // SAFETY: No foreign call runs while accessing the owning display slot.
    let slot = unsafe { &mut *slot };
    if slot.is_null() {
        *slot = Box::into_raw(Box::default());
    }

    // SAFETY: The initialized registry is uniquely reachable through slot.
    let owner = unsafe { &mut **slot };
    let Entry::Vacant(entry) = owner.groups.entry(leader) else {
        return 0;
    };
    entry.insert(group);
    1
}

/// SAFETY: The caller pins the owning slot on the compositor thread and
/// removes each group prior to releasing its native allocation.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn gr8_x11_groups_unregister(
    slot: *mut *mut Groups,
    leader: c_ulong,
) -> c_int {
    // SAFETY: Only this transaction can write to the native owning slot.
    let slot = unsafe { &mut *slot };
    // SAFETY: The slot is null or points to a uniquely owned Rust map.
    let Some(owner) = (unsafe { slot.as_mut() }) else {
        return 0;
    };
    let removed = owner.groups.remove(&leader).is_some();
    if owner.groups.is_empty() {
        let retired = core::mem::replace(slot, ptr::null_mut());
        // SAFETY: The slot acquired the retired pointer with Box::into_raw
        // and no lookup borrows it beyond its call. Drop it exactly once.
        unsafe { drop(Box::from_raw(retired)) };
    }
    removed.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allocates_on_first_group_and_retires_when_last_group_leaves() {
        let mut groups = ptr::null_mut();
        let mut first = 0u32;
        let mut second = 0u32;
        let first = ptr::from_mut(&mut first).cast();
        let second = ptr::from_mut(&mut second).cast();
        // SAFETY: Both borrowed group fixtures and their owning slot
        // outlive every lookup and registration.
        unsafe {
            assert!(gr8_x11_groups_lookup(groups, 0).is_null());
            assert_eq!(gr8_x11_groups_register(&mut groups, 0, first), 1);
            assert_eq!(gr8_x11_groups_register(&mut groups, 0, second), 0);
            assert_eq!(gr8_x11_groups_lookup(groups, 0), first);
            assert_eq!(gr8_x11_groups_unregister(&mut groups, c_ulong::MAX), 0);
            assert_eq!(
                gr8_x11_groups_register(&mut groups, c_ulong::MAX, second),
                1
            );
            assert_eq!(gr8_x11_groups_unregister(&mut groups, 0), 1);
            assert_eq!(gr8_x11_groups_lookup(groups, c_ulong::MAX), second);
            assert_eq!(gr8_x11_groups_unregister(&mut groups, c_ulong::MAX), 1);
            assert!(groups.is_null());
            assert_eq!(gr8_x11_groups_register(&mut groups, 0, second), 1);
            assert_eq!(gr8_x11_groups_lookup(groups, 0), second);
            assert_eq!(gr8_x11_groups_unregister(&mut groups, 0), 1);
            assert!(groups.is_null());
        }
    }
}
