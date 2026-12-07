// SPDX-License-Identifier: GPL-2.0-or-later

use core::cell::Cell;
use core::ffi::{c_ulong, c_void};
use core::mem::{align_of, size_of};
use core::ptr;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(C)]
struct ObservedTarget {
    window: *mut c_void,
    handler: c_ulong,
}

impl ObservedTarget {
    const EMPTY: Self = Self {
        window: ptr::null_mut(),
        handler: 0,
    };
}

/// An observed managed window and the signal that clears it on unmanage.
/// The synchronous native caller owns all window references and signal effects.
pub(crate) struct ObservedWindow {
    pending: Cell<ObservedTarget>,
}

const _: () = {
    assert!(size_of::<ObservedWindow>() == size_of::<[usize; 2]>());
    assert!(align_of::<ObservedWindow>() == align_of::<[usize; 2]>());
};

impl ObservedWindow {
    pub(crate) fn new() -> Self {
        Self {
            pending: Cell::new(ObservedTarget::EMPTY),
        }
    }

    pub(crate) fn window(&self) -> *mut c_void {
        self.pending.get().window
    }

    fn set(&self, target: ObservedTarget) {
        self.pending.set(target);
    }

    fn take(&self) -> ObservedTarget {
        self.pending.replace(ObservedTarget::EMPTY)
    }
}

/// SAFETY: GObject initialization provides uniquely writable aligned storage.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_observed_window_init(state: *mut ObservedWindow) {
    // SAFETY: The caller provides uninitialized storage for this object.
    unsafe { state.write(ObservedWindow::new()) };
}

/// SAFETY: The display finalizes once, after its native window observers are gone.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_observed_window_finalize(state: *mut ObservedWindow) {
    // SAFETY: Display finalization owns the initialized storage exclusively.
    unsafe { state.drop_in_place() };
}

/// SAFETY: The initialized state is used only on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_observed_window_get(state: *const ObservedWindow) -> *mut c_void {
    // SAFETY: The short borrow ends before returning the observed identity.
    unsafe { &*state }.window()
}

/// SAFETY: The initialized state is used only on the compositor thread.
/// The native caller has installed the handler on the live managed window.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_observed_window_set(
    state: *const ObservedWindow,
    window: *mut c_void,
    handler: c_ulong,
) {
    // SAFETY: The managed window identity stays observed until native cleanup.
    unsafe { &*state }.set(ObservedTarget { window, handler });
}

/// SAFETY: The initialized state is used only on the compositor thread.
/// The native caller disconnects the returned handler from its window.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_observed_window_take(state: *const ObservedWindow) -> ObservedTarget {
    // SAFETY: Only a copied pair is returned to the native caller.
    unsafe { &*state }.take()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clearing_the_pointer_observer_keeps_the_deferred_observer() {
        let pointer = ObservedWindow::new();
        let deferred = ObservedWindow::new();
        let mut window = 0u8;
        let window = core::ptr::from_mut(&mut window).cast();

        pointer.set(ObservedTarget {
            window,
            handler: 29,
        });
        deferred.set(ObservedTarget {
            window,
            handler: 47,
        });

        assert_eq!(pointer.take().handler, 29);
        assert_eq!(pointer.window(), ptr::null_mut());
        assert_eq!(deferred.window(), window);
        assert_eq!(deferred.take().handler, 47);
    }

    #[test]
    fn pending_window_and_handler_are_replaced_and_cleared_together() {
        let initial = ObservedWindow::new();
        let mut first = 0u8;
        let mut second = 0u8;
        let first = core::ptr::from_mut(&mut first).cast();
        let second = core::ptr::from_mut(&mut second).cast();

        assert_eq!(initial.take(), ObservedTarget::EMPTY);
        initial.set(ObservedTarget {
            window: first,
            handler: 29,
        });
        assert_eq!(initial.window(), first);
        assert_eq!(
            initial.take(),
            ObservedTarget {
                window: first,
                handler: 29
            }
        );
        initial.set(ObservedTarget {
            window: second,
            handler: 47,
        });
        assert_eq!(initial.window(), second);
        assert_eq!(
            initial.take(),
            ObservedTarget {
                window: second,
                handler: 47
            }
        );
        assert_eq!(initial.take(), ObservedTarget::EMPTY);
    }

    #[test]
    fn gobject_signal_ids_keep_their_full_native_width() {
        let initial = ObservedWindow::new();
        let mut window = 0u8;
        let window = core::ptr::from_mut(&mut window).cast();
        let target = ObservedTarget {
            window,
            handler: c_ulong::MAX,
        };
        initial.set(target);
        assert_eq!(initial.take(), target);
    }
}
