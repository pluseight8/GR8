// SPDX-License-Identifier: GPL-2.0-or-later
// Port of Mutter 51.1's compositor callback and presentation surface dispatch.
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
pub(super) struct ReadySurfaces {
    pending: RefCell<HashMap<Object, u64>>,
    next_id: Cell<u64>,
}

impl ReadySurfaces {
    pub(super) fn add(&self, surface: Object) {
        if let Entry::Vacant(slot) = self.pending.borrow_mut().entry(surface) {
            let identity = self.next_id.get();
            self.next_id.set(identity.wrapping_add(1));
            slot.insert(identity);
        }
    }

    pub(super) fn remove(&self, surface: Object) {
        self.pending.borrow_mut().remove(&surface);
    }

    /// # Safety
    /// Registered addresses are live GObjects on the compositor thread.
    /// Both effects receive a pinned surface and may reenter the registry.
    pub(super) unsafe fn dispatch<T>(
        &self,
        mut ready: impl FnMut(Object) -> Option<T>,
        mut consume: impl FnMut(Object, T),
    ) {
        let mut batch: Vec<_> = self
            .pending
            .borrow()
            .iter()
            .map(|(&surface, &identity)| (surface, identity))
            .collect();
        batch.sort_unstable_by_key(|&(_, identity)| Reverse(identity));
        for (surface, identity) in batch {
            if self.pending.borrow().get(&surface) != Some(&identity) {
                continue;
            }

            // SAFETY: The live registration guarantees a GObject. Keep no
            // registry borrow through a reference operation or native effect.
            let pinned = unsafe { g_object_ref(surface) };
            let current = self.pending.borrow().get(&surface) == Some(&identity);
            if let Some(value) = current.then(|| ready(pinned)).flatten() {
                let removed = {
                    let mut pending = self.pending.borrow_mut();
                    match pending.entry(surface) {
                        Entry::Occupied(entry) if *entry.get() == identity => {
                            entry.remove();
                            true
                        }
                        _ => false,
                    }
                };
                if removed {
                    consume(pinned, value);
                }
            }
            // SAFETY: Release the reference taken above with no registry borrow.
            unsafe { g_object_unref(pinned) };
        }
    }
}

#[unsafe(no_mangle)]
extern "C" fn gr8_frame_callback_surfaces_new() -> *const ReadySurfaces {
    Rc::into_raw(Rc::new(ReadySurfaces::default()))
}

/// # Safety
/// Consume the one native owner handle. The owner calls this on the compositor
/// thread after disconnecting dispatch sources.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_frame_callback_surfaces_free(surfaces: *const ReadySurfaces) {
    // SAFETY: Take the exact reference transferred to C by new.
    let owner = unsafe { Rc::from_raw(surfaces) };
    owner.pending.borrow_mut().clear();
}

/// # Safety
/// The compositor lends its live registry and a surface that unregisters on
/// disposal. All changes happen on the same thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_frame_callback_surfaces_add(
    surfaces: *const ReadySurfaces,
    surface: Object,
) {
    // SAFETY: The caller owns a live registry. Registration itself has no effects.
    unsafe { &*surfaces }.add(surface);
}

/// # Safety
/// The compositor lends its live registry. The surface address is a key and
/// need not be dereferenced.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_frame_callback_surfaces_remove(
    surfaces: *const ReadySurfaces,
    surface: Object,
) {
    // SAFETY: The caller owns a live registry. Removal itself has no effects.
    unsafe { &*surfaces }.remove(surface);
}

/// # Safety
/// The compositor lends its handle on its owning thread and retains the native
/// stage view while dispatching. Only live surfaces remain registered. The
/// native adapters accept pinned surfaces and may reenter the registry.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_frame_callback_surfaces_emit(
    surfaces: *const ReadySurfaces,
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
    // SAFETY: The dispatcher pins each surface and validates its registration
    // before native delivery. The caller pins the view for the full dispatch.
    unsafe {
        owner.dispatch(
            |surface| (is_ready(surface, stage_view) != 0).then_some(()),
            |surface, ()| emit(surface, timestamp_ms),
        );
    }
}
