// SPDX-License-Identifier: GPL-2.0-or-later
// Window strut ownership from Mutter 51.1. Upstream notices remain in
// window.c, workspace.c and window-x11.c.

extern crate alloc;

use self::alloc::boxed::Box;
use crate::work_area_cache::Strut;
use core::ffi::c_int;
use core::mem::{align_of, size_of};
use core::{ptr, slice};

const MAX_STRUTS: usize = 4;

#[derive(Default)]
struct WindowStruts {
    struts: Option<Box<[Strut]>>,
    revision: u64,
}

const _: () = {
    assert!(size_of::<WindowStruts>() <= size_of::<[u64; 3]>());
    assert!(align_of::<WindowStruts>() <= align_of::<[u64; 3]>());
};

impl WindowStruts {
    fn begin(&mut self) -> u64 {
        self.revision = self.revision.wrapping_add(1);
        self.revision
    }

    fn values(&self) -> &[Strut] {
        self.struts.as_deref().unwrap_or(&[])
    }

    fn finish(&mut self, ticket: u64, property_order: &[Strut]) -> bool {
        if self.revision != ticket {
            return false;
        }
        // The native decoder visits the sides in property order. Mutter
        // prepended each result to the window's ordered list.
        let reversed = property_order.iter().rev();
        if self.values().iter().eq(reversed.clone()) {
            return false;
        }
        self.struts = (!property_order.is_empty()).then(|| reversed.copied().collect());
        true
    }

    fn clear(&mut self) -> bool {
        self.begin();
        self.struts.take().is_some()
    }
}

/// SAFETY: GObject initialization provides uniquely writable aligned storage.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_struts_init(owner: *mut WindowStruts) {
    // SAFETY: The caller owns the uninitialized destination.
    unsafe { owner.write(WindowStruts::default()) };
}

/// SAFETY: The caller provides live initialized storage on the compositor
/// thread. The ticket is returned before the native property reads.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_struts_begin(owner: *mut WindowStruts) -> u64 {
    // SAFETY: Starting an update invokes no native callbacks.
    unsafe { &mut *owner }.begin()
}

/// SAFETY: The caller supplies live initialized storage on the compositor
/// thread. `struts` points to `count` initialized values in separate storage.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_struts_finish(
    owner: *mut WindowStruts,
    ticket: u64,
    struts: *const Strut,
    count: usize,
) -> c_int {
    if count > MAX_STRUTS || (count != 0 && struts.is_null()) {
        return 0;
    }
    let input = if count == 0 {
        &[]
    } else {
        // SAFETY: The native decoder supplied this bounded initialized array.
        unsafe { slice::from_raw_parts(struts, count) }
    };
    // SAFETY: Publishing a value-only replacement invokes no native callbacks.
    c_int::from(unsafe { &mut *owner }.finish(ticket, input))
}

/// SAFETY: The caller provides live initialized storage on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_struts_has(owner: *const WindowStruts) -> c_int {
    // SAFETY: The read invokes no callbacks and creates no borrowed output.
    c_int::from(unsafe { &*owner }.struts.is_some())
}

/// SAFETY: `output` points to separate writable storage for at least four
/// `Strut` values. The owner is initialized and live on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_struts_copy(
    owner: *const WindowStruts,
    output: *mut Strut,
) -> usize {
    // SAFETY: This synchronous copy is the only use of the owner's borrow.
    let values = unsafe { &*owner }.values();
    if !values.is_empty() {
        // SAFETY: The native workspace supplied space for this bounded copy.
        unsafe { ptr::copy_nonoverlapping(values.as_ptr(), output, values.len()) };
    }
    values.len()
}

/// SAFETY: The caller provides live initialized storage on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_struts_clear(owner: *mut WindowStruts) -> c_int {
    // SAFETY: Clearing the slot drops only value storage and runs no callbacks.
    c_int::from(unsafe { &mut *owner }.clear())
}

/// SAFETY: Called once during GObject finalization, with no subsequent users.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_struts_finalize(owner: *mut WindowStruts) {
    // SAFETY: The finalizer owns the initialized storage.
    unsafe { ptr::drop_in_place(owner) };
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::Rectangle;

    fn strut(side: u32) -> Strut {
        Strut {
            rect: Rectangle::default(),
            side,
        }
    }

    #[test]
    fn a_repeated_property_preserves_order_without_invalidation() {
        let mut owner = WindowStruts::default();
        let property = [strut(1), strut(4), strut(8)];
        let ticket = owner.begin();
        assert!(owner.finish(ticket, &property));
        assert!(owner.values() == [strut(8), strut(4), strut(1)]);
        let ticket = owner.begin();
        assert!(!owner.finish(ticket, &property));
    }

    #[test]
    fn newer_property_and_teardown_each_supersede_a_pending_update() {
        let mut owner = WindowStruts::default();
        let stale = owner.begin();
        let next = owner.begin();
        assert!(owner.finish(next, &[strut(1)]));
        assert!(!owner.finish(stale, &[strut(2)]));
        let closing = owner.begin();
        assert!(owner.clear());
        assert!(!owner.finish(closing, &[strut(4)]));
        assert!(owner.values().is_empty());
    }
}
