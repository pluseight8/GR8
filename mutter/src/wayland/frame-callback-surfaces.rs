// SPDX-License-Identifier: GPL-2.0-or-later
// Port of Mutter 51.1's compositor frame callback surface dispatch.
// Upstream notices remain in meta-wayland.c.

use std::cell::{Cell, RefCell};
use std::cmp::Reverse;
use std::collections::{HashMap, hash_map::Entry};
use std::ffi::{c_int, c_void};
use std::rc::Rc;

type Object = *mut c_void;
type IsReady = unsafe extern "C" fn(Object, Object) -> c_int;
type Emit = unsafe extern "C" fn(Object, u32);

// SAFETY: These signatures match the two GObject reference operations.
unsafe extern "C" {
    fn g_object_ref(object: Object) -> Object;
    fn g_object_unref(object: Object);
}

#[derive(Default)]
struct FrameCallbackSurfaces {
    pending: RefCell<HashMap<Object, u64>>,
    next_id: Cell<u64>,
}

#[unsafe(no_mangle)]
extern "C" fn gr8_frame_callback_surfaces_new() -> *const FrameCallbackSurfaces {
    Rc::into_raw(Rc::new(FrameCallbackSurfaces::default()))
}

/// # Safety
/// Consume the one native owner handle. The owner calls this on the compositor
/// thread after disconnecting dispatch sources.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_frame_callback_surfaces_free(surfaces: *const FrameCallbackSurfaces) {
    // SAFETY: Take the exact reference transferred to C by new.
    let owner = unsafe { Rc::from_raw(surfaces) };
    owner.pending.borrow_mut().clear();
}

/// # Safety
/// The compositor lends its live registry and a surface that unregisters on
/// disposal. All changes happen on the same thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_frame_callback_surfaces_add(
    surfaces: *const FrameCallbackSurfaces,
    surface: Object,
) {
    // SAFETY: The caller owns a live registry. Registration itself has no effects.
    let owner = unsafe { &*surfaces };
    if let Entry::Vacant(slot) = owner.pending.borrow_mut().entry(surface) {
        let identity = owner.next_id.get();
        owner.next_id.set(identity.wrapping_add(1));
        slot.insert(identity);
    }
}

/// # Safety
/// The compositor lends its live registry. The surface address is a key and
/// need not be dereferenced.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_frame_callback_surfaces_remove(
    surfaces: *const FrameCallbackSurfaces,
    surface: Object,
) {
    // SAFETY: The caller owns a live registry. Removal itself has no effects.
    unsafe { &*surfaces }.pending.borrow_mut().remove(&surface);
}

/// # Safety
/// The compositor lends its handle on its owning thread and retains the native
/// stage view while dispatching. Only live surfaces remain registered. The
/// native adapters accept pinned surfaces and may reenter the registry.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_frame_callback_surfaces_emit(
    surfaces: *const FrameCallbackSurfaces,
    stage_view: Object,
    timestamp_ms: u32,
    is_ready: IsReady,
    emit: Emit,
) {
    // SAFETY: Take an additional reference for the effectful call scope.
    let owner = unsafe {
        Rc::increment_strong_count(surfaces);
        Rc::from_raw(surfaces)
    };
    let mut batch: Vec<_> = owner
        .pending
        .borrow()
        .iter()
        .map(|(&surface, &identity)| (surface, identity))
        .collect();
    batch.sort_unstable_by_key(|&(_, identity)| Reverse(identity));
    for (surface, identity) in batch {
        if owner.pending.borrow().get(&surface) != Some(&identity) {
            continue;
        }

        // SAFETY: The live registration guarantees a GObject on this thread.
        // Pin it before calling either native adapter. Keep no registry borrow
        // through a reference operation or a native effect.
        let pinned = unsafe { g_object_ref(surface) };
        let current = owner.pending.borrow().get(&surface) == Some(&identity);
        // SAFETY: Both objects are pinned, and current identifies this request.
        if current && unsafe { is_ready(pinned, stage_view) } != 0 {
            let removed = {
                let mut pending = owner.pending.borrow_mut();
                match pending.entry(surface) {
                    Entry::Occupied(entry) if *entry.get() == identity => {
                        entry.remove();
                        true
                    }
                    _ => false,
                }
            };
            if removed {
                // SAFETY: The current registration was detached. Reentrant
                // removal or re-registration cannot change this delivery.
                unsafe { emit(pinned, timestamp_ms) };
            }
        }
        // SAFETY: Release the reference taken above with no registry borrow.
        unsafe { g_object_unref(pinned) };
    }
}
