// SPDX-License-Identifier: GPL-2.0-or-later
// Pending display window operations from Mutter 51.1. Notices remain in display.c.

use core::cell::Cell;
use core::ffi::{c_uint, c_void};
use core::mem::{align_of, size_of};
use core::ptr;

const QUEUE_TYPES: usize = 2;
type Register = unsafe extern "C" fn(*mut c_void, *mut c_void, c_uint) -> c_uint;
type Cancel = unsafe extern "C" fn(*mut c_void, c_uint);

#[repr(C)]
struct List {
    data: *mut c_void,
    next: *mut List,
    previous: *mut List,
}

// SAFETY: These signatures match the GLib list and GObject APIs.
unsafe extern "C" {
    fn g_list_prepend(list: *mut List, data: *mut c_void) -> *mut List;
    fn g_list_remove(list: *mut List, data: *const c_void) -> *mut List;
    fn g_list_free(list: *mut List);
    fn g_object_ref(object: *mut c_void) -> *mut c_void;
}

struct Queue {
    pending: Cell<*mut List>,
    later: Cell<c_uint>,
}

impl Queue {
    fn new() -> Self {
        Self {
            pending: Cell::new(ptr::null_mut()),
            later: Cell::new(0),
        }
    }

    fn take(&self) -> (*mut List, c_uint) {
        (self.pending.replace(ptr::null_mut()), self.later.replace(0))
    }
}

struct WindowQueues {
    queues: [Queue; QUEUE_TYPES],
}

const _: () = {
    assert!(size_of::<WindowQueues>() <= size_of::<[usize; 4]>());
    assert!(align_of::<WindowQueues>() <= align_of::<[usize; 4]>());
};

/// SAFETY: Display construction provides uniquely writable aligned storage.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_display_window_queues_init(state: *mut WindowQueues) {
    // SAFETY: The caller owns the uninitialized destination.
    unsafe {
        state.write(WindowQueues {
            queues: [Queue::new(), Queue::new()],
        })
    };
}

/// SAFETY: The display finalizes on its own thread after retiring its laters.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_display_window_queues_finalize(state: *const WindowQueues) {
    // SAFETY: The display's pending links are uniquely owned. Window pointers
    // are borrowed here, so no window destructor runs during cleanup.
    for queue in &unsafe { &*state }.queues {
        let (pending, _) = queue.take();
        // SAFETY: Only detached links are released here.
        unsafe { g_list_free(pending) };
    }
}

/// SAFETY: The window remains managed until unqueue. The display lives on
/// this thread and the registration adapter does not dispatch laters inline.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_display_window_queue_prepend(
    state: *const WindowQueues,
    index: c_uint,
    display: *mut c_void,
    laters: *mut c_void,
    window: *mut c_void,
    register: Register,
) {
    // SAFETY: Prepend a borrowed managed window to the uniquely owned links.
    let needs_later = unsafe {
        let Some(queue) = (&*state).queues.get(index as usize) else {
            return;
        };
        queue
            .pending
            .set(g_list_prepend(queue.pending.get(), window));
        queue.later.get() == 0
    };
    if needs_later {
        // SAFETY: The native adapter registers one source for this queue.
        let id = unsafe { register(display, laters, index) };
        // SAFETY: The display stays live and no source can enter during registration.
        if let Some(queue) = unsafe { (&*state).queues.get(index as usize) } {
            queue.later.set(id);
        }
    }
}

/// SAFETY: The display and its MetaLaters both stay live on this thread
/// through removal. The native adapter releases only its registration data.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_display_window_queue_remove(
    state: *const WindowQueues,
    index: c_uint,
    laters: *mut c_void,
    window: *mut c_void,
    cancel: Cancel,
) {
    // SAFETY: Remove the first matching link without touching window ownership.
    let retired = unsafe {
        let Some(queue) = (&*state).queues.get(index as usize) else {
            return;
        };
        let pending = g_list_remove(queue.pending.get(), window);
        queue.pending.set(pending);
        if pending.is_null() {
            queue.later.replace(0)
        } else {
            0
        }
    };
    if retired != 0 {
        // SAFETY: This ID belonged to the window queue that just became empty.
        unsafe { cancel(laters, retired) };
    }
}

/// SAFETY: The live display steals a batch on its thread before running
/// effects. Pending windows remain managed until this call pins the batch.
/// The returned GLib list transfers one reference to each window.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_display_window_queue_take(
    state: *const WindowQueues,
    index: c_uint,
) -> *mut List {
    // SAFETY: Detach links and reset the registration before calling out.
    let Some(queue) = (unsafe { (&*state).queues.get(index as usize) }) else {
        return ptr::null_mut();
    };
    let (pending, _) = queue.take();

    let mut link = pending;
    // SAFETY: The detached list owns these readable links. Managed windows
    // hold ordinary GObject references, so pinning them cannot trigger toggles.
    unsafe {
        while let Some(node) = link.as_ref() {
            g_object_ref(node.data);
            link = node.next;
        }
    }
    pending
}

/// SAFETY: The display closes on its thread before its MetaLaters are
/// destroyed. Windows have been unmanaged by this point.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_display_window_queues_cancel(
    state: *const WindowQueues,
    laters: *mut c_void,
    cancel: Cancel,
) {
    for index in 0..QUEUE_TYPES {
        // SAFETY: Retire any remaining queue before releasing its source.
        let (pending, retired) = unsafe { (*state).queues[index].take() };
        // SAFETY: The retired links contain only borrowed window pointers.
        unsafe { g_list_free(pending) };
        if retired != 0 {
            // SAFETY: This live scheduler owns the detached registration.
            unsafe { cancel(laters, retired) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn taking_a_batch_resets_its_registration_immediately() {
        let queue = Queue::new();
        queue.later.set(42);
        let (pending, retired) = queue.take();
        assert!(pending.is_null());
        assert_eq!(retired, 42);
        assert_eq!(queue.later.get(), 0);
    }
}
