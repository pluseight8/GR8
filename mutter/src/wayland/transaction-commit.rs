// SPDX-License-Identifier: GPL-2.0-or-later
// Commit preparation and publication for Mutter Wayland transactions.

use crate::transaction_entries::gr8_transaction_entries_keys;
use core::{
    ffi::{c_int, c_void},
    ptr, slice,
};

type Handle = *mut c_void;

#[repr(C)]
struct CommitEntry {
    placement_state: Handle,
    target_time_us: i64,
    buffer_source_pending: c_int,
}

#[repr(C)]
struct CommitOps {
    inspect: unsafe extern "C" fn(Handle, Handle) -> CommitEntry,
    add_placement_surfaces: unsafe extern "C" fn(Handle, Handle),
    now: unsafe extern "C" fn() -> i64,
    frame_clock: unsafe extern "C" fn(Handle) -> Handle,
    publish: unsafe extern "C" fn(Handle),
    link: unsafe extern "C" fn(Handle, Handle) -> c_int,
    add_timed: unsafe extern "C" fn(Handle, i64),
    schedule_frame_clock: unsafe extern "C" fn(Handle, i64),
    maybe_apply: unsafe extern "C" fn(Handle),
}

struct SurfaceKeys {
    data: *mut Handle,
    len: usize,
}

// SAFETY: This declaration matches the GLib allocator ABI.
unsafe extern "C" {
    fn g_free(memory: Handle);
}

impl SurfaceKeys {
    /// # Safety
    /// The table and its pinned surface keys remain live for use of the snapshot.
    unsafe fn new(entries: Handle) -> Self {
        let mut len = 0;
        // SAFETY: GLib returns a private array preserving table traversal order.
        let data = unsafe { gr8_transaction_entries_keys(entries, &mut len) };
        Self {
            data,
            len: len as usize,
        }
    }

    fn as_slice(&self) -> &[Handle] {
        if self.len == 0 {
            return &[];
        }
        // SAFETY: The non-empty snapshot owns its immutable initialized array.
        unsafe { slice::from_raw_parts(self.data, self.len) }
    }
}

impl Drop for SurfaceKeys {
    fn drop(&mut self) {
        // SAFETY: GLib allocated the pointer array. Its elements are borrowed.
        unsafe { g_free(self.data.cast()) };
    }
}

/// # Safety
/// The transaction is the live, unpublished owner of the entry table.
/// Its entries pin all used surfaces and states through the preparation
/// effects. Only the final reconsideration may consume this transaction.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_transaction_commit(
    transaction: Handle,
    entries: Handle,
    ops: &CommitOps,
) {
    let mut maybe_apply = true;
    let mut placements = Vec::new();
    let mut max_time_us = 0;
    let mut max_time_surface = ptr::null_mut();

    {
        // SAFETY: The unpublished transaction owns all prepared surfaces.
        let surfaces = unsafe { SurfaceKeys::new(entries) };
        for &surface in surfaces.as_slice() {
            // SAFETY: The surface and entry are live throughout inspection.
            let entry = unsafe { (ops.inspect)(transaction, surface) };
            maybe_apply &= entry.buffer_source_pending == 0;
            if !entry.placement_state.is_null() {
                placements.push(entry.placement_state);
            }
            if entry.target_time_us > max_time_us {
                max_time_us = entry.target_time_us;
                max_time_surface = surface;
            }
        }
    }
    for state in placements {
        // SAFETY: Placement expansion only adds entries to this transaction.
        unsafe { (ops.add_placement_surfaces)(transaction, state) };
    }

    // SAFETY: Read the clock after registering every placement dependency.
    let timed = max_time_us > unsafe { (ops.now)() };
    let frame_clock = if timed {
        // SAFETY: A future target belongs to a surface pinned in the table.
        unsafe { (ops.frame_clock)(max_time_surface) }
    } else {
        ptr::null_mut()
    };
    // SAFETY: Publish the owner before attaching any of its per-surface links.
    unsafe { (ops.publish)(transaction) };
    {
        // SAFETY: The linked surface set includes the placement dependencies.
        let surfaces = unsafe { SurfaceKeys::new(entries) };
        for &surface in surfaces.as_slice() {
            // SAFETY: Both the transaction and the surface are live for linking.
            maybe_apply &= unsafe { (ops.link)(transaction, surface) != 0 };
        }
    }
    if timed {
        // SAFETY: All committed links exist before waking either timing path.
        unsafe { (ops.add_timed)(transaction, max_time_us) };
        if !frame_clock.is_null() {
            // SAFETY: The native stage supplied this live clock for the target.
            unsafe { (ops.schedule_frame_clock)(frame_clock, max_time_us) };
        }
    } else if maybe_apply {
        // SAFETY: The caller lends a complete commit. It may now be retired.
        unsafe { (ops.maybe_apply)(transaction) };
    }
}
