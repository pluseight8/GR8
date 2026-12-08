// SPDX-License-Identifier: GPL-2.0-or-later
// Ordered placement ownership from Mutter's subsurface and transaction code.

use std::ffi::{c_int, c_uint, c_void};
use std::ptr;

#[repr(C)]
struct Placement {
    direction: c_uint,
    surface: *mut c_void,
    sibling: *mut c_void,
}

// The C state provides aligned storage for the vector's pointer, length and
// capacity. Rust initializes and reads those fields.
#[repr(transparent)]
struct PendingPlacements(Vec<Placement>);

const _: () = {
    assert!(size_of::<PendingPlacements>() == size_of::<[usize; 3]>());
    assert!(align_of::<PendingPlacements>() == align_of::<usize>());
};

unsafe extern "C" {
    fn g_object_unref(object: *mut c_void);
}

impl Drop for Placement {
    fn drop(&mut self) {
        // SAFETY: Each operation owns one child reference and, when set,
        // one sibling reference, even if they refer to the same GObject.
        unsafe {
            g_object_unref(self.surface);
            if !self.sibling.is_null() {
                g_object_unref(self.sibling);
            }
        }
    }
}

/// # Safety
/// The constructor supplies writable aligned storage before any queue use.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_pending_subsurface_placements_init(queue: *mut PendingPlacements) {
    // SAFETY: This is the uninitialized slot in the new surface state.
    unsafe { queue.write(PendingPlacements(Vec::new())) };
}

/// # Safety
/// The compositor lends this initialized queue exclusively on its main thread
/// and transfers the child and optional sibling references in the operation.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_pending_subsurface_placements_push(
    queue: &mut PendingPlacements,
    placement: Placement,
) {
    queue.0.push(placement);
}

/// # Safety
/// The compositor lends two distinct initialized queues exclusively.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_pending_subsurface_placements_merge(
    from: &mut PendingPlacements,
    to: &mut PendingPlacements,
) {
    if to.0.is_empty() {
        std::mem::swap(&mut from.0, &mut to.0);
    } else {
        to.0.append(&mut from.0);
    }
}

/// # Safety
/// The compositor lends an initialized queue on its main thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_pending_subsurface_placements_has_pending(
    queue: &PendingPlacements,
) -> c_int {
    c_int::from(!queue.0.is_empty())
}

/// # Safety
/// The transaction owns this immutable queue through the whole visit. A
/// callback may not mutate or retire this state and must borrow the operation
/// only for the call. The native caller keeps the visitor context live.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_pending_subsurface_placements_visit(
    queue: *const PendingPlacements,
    context: *mut c_void,
    visit: unsafe extern "C" fn(*mut c_void, *const Placement),
) {
    // SAFETY: Copy the address and length of the transaction's immutable batch.
    // No borrow of the GObject slot crosses into the native visitor.
    let (ptr, len) = unsafe {
        let placements = &(*queue).0;
        (placements.as_ptr(), placements.len())
    };
    // SAFETY: The transaction keeps the allocation live and stable.
    for placement in unsafe { std::slice::from_raw_parts(ptr, len) } {
        // SAFETY: Both borrowed inputs remain live for this visit.
        unsafe { visit(context, placement) };
    }
}

/// # Safety
/// The compositor supplies the live initialized slot on its owning thread.
/// It keeps the slot valid through detachment and may reenter during unrefs.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_pending_subsurface_placements_clear(queue: *mut PendingPlacements) {
    // SAFETY: Detach the owning batch before releasing any GObject reference.
    let detached = unsafe { ptr::replace(queue, PendingPlacements(Vec::new())).0 };
    for placement in detached {
        drop(placement);
    }
}
