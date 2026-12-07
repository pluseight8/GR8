// SPDX-License-Identifier: GPL-2.0-or-later
// Per-window scheduling from Mutter 51.1. Upstream notices remain in window.c.

use core::cell::Cell;
use core::ffi::{c_uint, c_void};

const CALC_SHOWING: c_uint = 1;
type Effect = unsafe extern "C" fn(*mut c_void, *mut c_void, c_uint);

/// A pending or executing operation keeps its bit set. The display's
/// separate queue lists contain pending operations only.
#[repr(transparent)]
struct WindowQueue(Cell<c_uint>);

impl WindowQueue {
    fn enqueue(&self, requested: c_uint) -> c_uint {
        let current = self.0.get();
        self.0.set(current | requested);
        requested & !current
    }

    fn intersects(&self, requested: c_uint) -> c_uint {
        self.0.get() & requested
    }

    fn clear(&self, completed: c_uint) {
        self.0.set(self.0.get() & !completed);
    }
}

/// SAFETY: GObject initialization provides uniquely writable aligned storage
/// for one queue mask.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_queue_init(state: *mut WindowQueue) {
    // SAFETY: The caller owns the uninitialized destination.
    unsafe { state.write(WindowQueue(Cell::new(0))) };
}

/// SAFETY: The window and its display are live on their compositor thread.
/// The caller checks unmanage and override-redirect before scheduling.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_queue_enqueue(
    state: *const WindowQueue,
    display: *mut c_void,
    window: *mut c_void,
    requested: c_uint,
    enqueue: Effect,
) {
    // SAFETY: Publish the marker before handing work to the display.
    let accepted = unsafe { &*state }.enqueue(requested);
    if accepted != 0 {
        // SAFETY: The native adapter queues only these newly marked effects.
        unsafe { enqueue(display, window, accepted) };
    }
}

/// SAFETY: The window and its display stay live through the native removal.
/// Removal only changes the display lists and releases the later's own data.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_queue_remove(
    state: *const WindowQueue,
    display: *mut c_void,
    window: *mut c_void,
    requested: c_uint,
    remove: Effect,
) {
    // SAFETY: Read the current mask without keeping a borrow across removal.
    let pending = unsafe { &*state }.intersects(requested);
    if pending == 0 {
        return;
    }
    // SAFETY: This adapter does not publish window effects or retire this owner.
    unsafe { remove(display, window, pending) };
    // SAFETY: The owner stays live through the synchronous removal.
    unsafe { &*state }.clear(pending);
}

/// SAFETY: The window and its display are live when flushing begins. The
/// native adapter holds the window through its synchronous effects.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_queue_flush_showing(
    state: *const WindowQueue,
    display: *mut c_void,
    window: *mut c_void,
    flush: Effect,
) {
    // SAFETY: The active marker is read before crossing the callback.
    let showing = unsafe { &*state }.intersects(CALC_SHOWING);
    if showing != 0 {
        // SAFETY: Native completion clears the marker before notification.
        // The notification may enqueue a successor. Leave that marker intact.
        unsafe { flush(display, window, showing) };
    }
}

/// SAFETY: The display calls this on the live window before publishing
/// visibility completion on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_queue_complete_showing(state: *const WindowQueue) {
    // SAFETY: This synchronous mutation invokes no callbacks.
    unsafe { &*state }.clear(CALC_SHOWING);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn visibility_completion_preserves_pending_resize() {
        let queue = WindowQueue(Cell::new(0));
        let resize = 1 << 1;
        assert_eq!(queue.enqueue(CALC_SHOWING), CALC_SHOWING);
        assert_eq!(queue.enqueue(CALC_SHOWING | resize), resize);
        assert_eq!(queue.enqueue(CALC_SHOWING | resize), 0);
        queue.clear(CALC_SHOWING);
        assert_eq!(queue.intersects(CALC_SHOWING | resize), resize);
        assert_eq!(queue.enqueue(CALC_SHOWING), CALC_SHOWING);
    }
}
