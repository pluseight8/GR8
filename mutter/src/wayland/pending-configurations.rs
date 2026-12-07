// SPDX-License-Identifier: GPL-2.0-or-later
// Port of Mutter 51.1's per-window configure queue. Upstream notices remain
// in meta-window-wayland.c.

extern crate alloc;

use self::alloc::collections::VecDeque;
use core::ffi::{c_int, c_void};
use core::mem::{align_of, size_of, take};
use core::ptr;

type Configuration = *mut c_void;
type Release = unsafe extern "C" fn(Configuration);

struct Entry {
    configuration: Configuration,
    serial: *const u32,
    resizing: *const c_int,
}

impl Entry {
    fn serial(&self) -> u32 {
        // SAFETY: The queue owns one native reference. The serial is a field
        // of that live configuration and its address cannot change.
        unsafe { *self.serial }
    }

    fn is_resizing(&self) -> bool {
        // SAFETY: The retained native reference keeps this field live.
        unsafe { *self.resizing != 0 }
    }
}

#[derive(Default)]
struct PendingConfigurations(VecDeque<Entry>);

const _: () = {
    assert!(size_of::<PendingConfigurations>() <= size_of::<[usize; 4]>());
    assert!(align_of::<PendingConfigurations>() <= align_of::<[usize; 4]>());
};

impl PendingConfigurations {
    fn detach_acknowledged(&mut self, serial: u32) -> Option<(Option<Entry>, VecDeque<Entry>)> {
        // The native queue compares unsigned serials in newest-first order.
        // Preserve that rule also when a client spans the wrapping boundary.
        let index = self.0.iter().position(|entry| entry.serial() <= serial)?;
        let exact = self.0[index].serial() == serial;
        let mut retired = if index == 0 {
            take(&mut self.0)
        } else {
            self.0.split_off(index)
        };
        let matching = if exact { retired.pop_front() } else { None };
        Some((matching, retired))
    }
}

/// # Safety
/// The Wayland window constructor owns the aligned storage exclusively.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_configures_init(state: *mut PendingConfigurations) {
    // SAFETY: Construction owns the uninitialized storage.
    unsafe { state.write(PendingConfigurations::default()) };
}

/// # Safety
/// Finalization owns the initialized queue and no subsequent request may add
/// configurations. `release` consumes one reference to its argument.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_configures_finish(
    state: *mut PendingConfigurations,
    release: Release,
) {
    // SAFETY: Finalization detaches the entries before calling any destructor.
    let retired = unsafe { take(&mut (*state).0) };
    for entry in retired {
        // SAFETY: Each detached entry owns exactly one native reference.
        unsafe { release(entry.configuration) };
    }
    // SAFETY: This finalizer exclusively owns the now-empty storage.
    unsafe { state.drop_in_place() };
}

/// # Safety
/// The caller supplies live state on the compositor thread and transfers one
/// reference to a non-null configuration. Both metadata pointers are fields
/// of that configuration and remain readable while its reference is live.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_configures_push(
    state: *mut PendingConfigurations,
    configuration: Configuration,
    serial: *const u32,
    resizing: *const c_int,
) {
    // SAFETY: No foreign call runs during the exclusive queue update.
    unsafe {
        (*state).0.push_front(Entry {
            configuration,
            serial,
            resizing,
        })
    };
}

/// # Safety
/// The compositor thread supplies live state. Any returned configuration is
/// borrowed until the next queue mutation and may only be read synchronously.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_configures_at(
    state: *const PendingConfigurations,
    index: usize,
) -> Configuration {
    // SAFETY: Copy the raw pointer without keeping a reference to the queue.
    unsafe {
        (*state)
            .0
            .get(index)
            .map_or(ptr::null_mut(), |entry| entry.configuration)
    }
}

/// # Safety
/// The compositor thread supplies live state. A non-null returned configuration
/// is borrowed until the next queue mutation.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_configures_find(
    state: *const PendingConfigurations,
    serial: u32,
) -> Configuration {
    // SAFETY: The synchronous scan only reads live queue references.
    unsafe {
        (*state)
            .0
            .iter()
            .find(|entry| entry.serial() == serial)
            .map_or(ptr::null_mut(), |entry| entry.configuration)
    }
}

/// # Safety
/// The compositor thread supplies live state. A non-null output serial is
/// aligned and writable. Null requests only the presence of a configuration.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_configures_get_serial(
    state: *const PendingConfigurations,
    newest: c_int,
    serial: *mut u32,
) -> c_int {
    // SAFETY: The queue and its retained native references stay live.
    let entries = unsafe { &(*state).0 };
    let entry = if newest != 0 {
        entries.front()
    } else {
        entries.back()
    };
    let Some(entry) = entry else {
        return 0;
    };
    if !serial.is_null() {
        // SAFETY: A non-null output is writable under the contract above.
        unsafe { serial.write(entry.serial()) };
    }
    1
}

/// # Safety
/// The compositor thread supplies live state and its queued native references.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_configures_is_resizing(
    state: *const PendingConfigurations,
) -> c_int {
    // SAFETY: This synchronous scan only reads retained configurations.
    c_int::from(unsafe { (*state).0.iter().any(Entry::is_resizing) })
}

/// # Safety
/// The compositor thread supplies live state. `release` consumes one reference
/// and may call effects that reenter the queue. The caller owns a returned
/// reference and retains the window until this call returns.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_configures_ack(
    state: *mut PendingConfigurations,
    serial: u32,
    release: Release,
) -> Configuration {
    // SAFETY: The short exclusive borrow ends before any native release.
    let Some((matching, retired)) = (unsafe { (*state).detach_acknowledged(serial) }) else {
        return ptr::null_mut();
    };
    for entry in retired {
        // SAFETY: Only detached entries reach the native destructor.
        unsafe { release(entry.configuration) };
    }
    matching.map_or(ptr::null_mut(), |entry| entry.configuration)
}

#[cfg(test)]
mod tests {
    use super::alloc::vec::Vec;
    use super::*;

    #[test]
    fn wrapped_serials_keep_upstream_unsigned_comparison() {
        let serial = [u32::MAX - 1, u32::MAX, 0, 1];
        let resizing = [0, 0, 1, 0];
        let mut queue = PendingConfigurations::default();
        for (number, flag) in serial.iter().zip(&resizing) {
            queue.0.push_front(Entry {
                configuration: ptr::null_mut(),
                serial: number,
                resizing: flag,
            });
        }

        let (matched, retired) = queue.detach_acknowledged(0).unwrap();
        assert_eq!(matched.unwrap().serial(), 0);
        assert_eq!(
            retired.iter().map(Entry::serial).collect::<Vec<_>>(),
            [u32::MAX, u32::MAX - 1]
        );
        assert_eq!(queue.0.front().unwrap().serial(), 1);
        assert!(queue.detach_acknowledged(0).is_none());
    }
}
