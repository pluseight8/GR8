// SPDX-License-Identifier: GPL-2.0-or-later
// Wayland output publication state. Upstream notices remain in meta-wayland-outputs.c.

use crate::geometry::Rectangle;
use core::cell::Cell;
use core::ffi::{c_int, c_uint, c_void};
use core::ptr;

type Object = *mut c_void;

// SAFETY: These signatures match the GObject reference operations.
unsafe extern "C" {
    fn g_object_ref(object: Object) -> Object;
    fn g_object_unref(object: Object);
}

#[derive(Clone, Copy)]
#[repr(C)]
struct Snapshot {
    layout: Rectangle,
    transform: c_uint,
    mode: Object,
    preferred_mode: Object,
    scale: f32,
    xwayland_scale: c_int,
    monitor: Object,
}

#[repr(transparent)]
struct OutputSnapshot(Cell<Snapshot>);

/// # Safety
/// The native constructor supplies writable aligned storage for a snapshot.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_output_snapshot_init(state: *mut OutputSnapshot) {
    // SAFETY: Initialization owns the uninitialized storage.
    unsafe {
        state.write(OutputSnapshot(Cell::new(Snapshot {
            layout: Rectangle::default(),
            transform: 0,
            mode: ptr::null_mut(),
            preferred_mode: ptr::null_mut(),
            scale: 0.0,
            xwayland_scale: 0,
            monitor: ptr::null_mut(),
        })))
    };
}

/// # Safety
/// The output remains live and the returned object pointers are borrowed
/// until the next publication or retirement.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_output_snapshot_get(state: *const OutputSnapshot) -> Snapshot {
    // SAFETY: Copy the current fields out of the initialized snapshot.
    unsafe { (*state).0.get() }
}

/// # Safety
/// The adapter retains the output and both live mode inputs throughout this
/// call. Monitor identity is borrowed from the native monitor manager.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_output_snapshot_commit(
    state: *const OutputSnapshot,
    next: Snapshot,
) {
    // SAFETY: The pinned output supplies the initialized state.
    let previous = unsafe { (*state).0.get() };
    let modes = [
        (previous.mode, next.mode),
        (previous.preferred_mode, next.preferred_mode),
    ];
    for (old, new) in modes {
        if old != new && !new.is_null() {
            // SAFETY: The native adapter retains each borrowed input.
            unsafe { g_object_ref(new) };
        }
    }

    // SAFETY: The live output publishes the coherent new snapshot before
    // releasing either old mode. No field borrow survives GObject callbacks.
    unsafe { (*state).0.set(next) };
    for (old, new) in modes {
        if old != new && !old.is_null() {
            // SAFETY: This reference was detached in the corresponding slot.
            unsafe { g_object_unref(old) };
        }
    }
}

/// # Safety
/// The hotplug adapter supplies the initialized state after output-destroyed.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_output_snapshot_clear_monitor(state: *const OutputSnapshot) {
    // SAFETY: Only the borrowed monitor identity is cleared during hotplug.
    let mut snapshot = unsafe { (*state).0.get() };
    snapshot.monitor = ptr::null_mut();
    // SAFETY: This non-emitting write does not affect the owned mode slots.
    unsafe { (*state).0.set(snapshot) };
}

/// # Safety
/// The finalizer retains the initialized output storage during mode release.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_output_snapshot_finalize(state: *const OutputSnapshot) {
    // SAFETY: The native finalizer retains this initialized state.
    let mut snapshot = unsafe { (*state).0.get() };
    snapshot.mode = ptr::null_mut();
    snapshot.preferred_mode = ptr::null_mut();
    // SAFETY: The only changes detach the current and preferred mode slots.
    unsafe { gr8_wayland_output_snapshot_commit(state, snapshot) };
}
