// SPDX-License-Identifier: GPL-2.0-or-later

use core::cell::Cell;
use core::ffi::{c_ulong, c_void};
use core::mem::{align_of, size_of};
use core::ptr;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(C)]
struct DeferredTarget {
    window: *mut c_void,
    handler: c_ulong,
}

impl DeferredTarget {
    const EMPTY: Self = Self {
        window: ptr::null_mut(),
        handler: 0,
    };
}

/// An observed managed window and the signal that clears it on unmanage.
/// The synchronous native caller owns all window references and signal effects.
struct DeferredGrabFocus {
    pending: Cell<DeferredTarget>,
}

const _: () = {
    assert!(size_of::<DeferredGrabFocus>() == size_of::<[usize; 2]>());
    assert!(align_of::<DeferredGrabFocus>() == align_of::<[usize; 2]>());
};

impl DeferredGrabFocus {
    fn new() -> Self {
        Self {
            pending: Cell::new(DeferredTarget::EMPTY),
        }
    }

    fn window(&self) -> *mut c_void {
        self.pending.get().window
    }

    fn set(&self, target: DeferredTarget) {
        self.pending.set(target);
    }

    fn take(&self) -> DeferredTarget {
        self.pending.replace(DeferredTarget::EMPTY)
    }
}

/// SAFETY: GObject initialization provides uniquely writable aligned storage.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_deferred_grab_focus_init(state: *mut DeferredGrabFocus) {
    // SAFETY: The caller provides uninitialized storage for this object.
    unsafe { state.write(DeferredGrabFocus::new()) };
}

/// SAFETY: The display finalizes once, after its native window observers are gone.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_deferred_grab_focus_finalize(state: *mut DeferredGrabFocus) {
    // SAFETY: Display finalization owns the initialized storage exclusively.
    unsafe { state.drop_in_place() };
}

/// SAFETY: The initialized state is used only on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_deferred_grab_focus_window(
    state: *const DeferredGrabFocus,
) -> *mut c_void {
    // SAFETY: The short borrow ends before returning the observed identity.
    unsafe { &*state }.window()
}

/// SAFETY: The initialized state is used only on the compositor thread.
/// The native caller has installed the handler on the live managed window.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_deferred_grab_focus_set(
    state: *const DeferredGrabFocus,
    window: *mut c_void,
    handler: c_ulong,
) {
    // SAFETY: The managed window identity stays observed until native cleanup.
    unsafe { &*state }.set(DeferredTarget { window, handler });
}

/// SAFETY: The initialized state is used only on the compositor thread.
/// The native caller disconnects the returned handler from its window.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_deferred_grab_focus_take(
    state: *const DeferredGrabFocus,
) -> DeferredTarget {
    // SAFETY: Only a copied pair is returned to the native caller.
    unsafe { &*state }.take()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pending_window_and_handler_are_replaced_and_cleared_together() {
        let initial = DeferredGrabFocus::new();
        let mut first = 0u8;
        let mut second = 0u8;
        let first = core::ptr::from_mut(&mut first).cast();
        let second = core::ptr::from_mut(&mut second).cast();

        assert_eq!(initial.take(), DeferredTarget::EMPTY);
        initial.set(DeferredTarget {
            window: first,
            handler: 29,
        });
        assert_eq!(initial.window(), first);
        assert_eq!(
            initial.take(),
            DeferredTarget {
                window: first,
                handler: 29
            }
        );
        initial.set(DeferredTarget {
            window: second,
            handler: 47,
        });
        assert_eq!(initial.window(), second);
        assert_eq!(
            initial.take(),
            DeferredTarget {
                window: second,
                handler: 47
            }
        );
        assert_eq!(initial.take(), DeferredTarget::EMPTY);
    }

    #[test]
    fn gobject_signal_ids_keep_their_full_native_width() {
        let initial = DeferredGrabFocus::new();
        let mut window = 0u8;
        let window = core::ptr::from_mut(&mut window).cast();
        let target = DeferredTarget {
            window,
            handler: c_ulong::MAX,
        };
        initial.set(target);
        assert_eq!(initial.take(), target);
    }
}
