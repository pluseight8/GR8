// SPDX-License-Identifier: GPL-2.0-or-later
// Port of Mutter 51.1's deferred activation queue.
// The upstream notices remain in meta-wayland-activation.c.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::rc::Rc;

type Object = *mut c_void;
type Observe = unsafe extern "C" fn(Object, *mut ActivationQueue);

// SAFETY: These signatures match the GObject reference operations.
unsafe extern "C" {
    fn g_object_ref(object: Object) -> Object;
    fn g_object_unref(object: Object);
}

struct WindowRef(Object);

impl Drop for WindowRef {
    fn drop(&mut self) {
        // SAFETY: The detached batch holds one native window reference.
        unsafe { g_object_unref(self.0) };
    }
}

#[derive(Clone, Copy)]
#[repr(C)]
struct Services {
    dispatch: unsafe extern "C" fn(Object, Object, *const c_char) -> c_int,
    connect: Observe,
    disconnect: Observe,
}

struct ActivationQueue {
    activation: Object,
    services: Services,
    pending: RefCell<HashMap<Object, Vec<CString>>>,
    retired: Cell<bool>,
}

// SAFETY: The compositor thread owns a live native Rc handle on entry.
unsafe fn retain(queue: *mut ActivationQueue) -> Rc<ActivationQueue> {
    // SAFETY: Turn the extra reference into an owned scope without taking
    // the native owner's reference.
    unsafe {
        Rc::increment_strong_count(queue);
        Rc::from_raw(queue)
    }
}

/// # Safety
/// The private service table and native activation object are live. The
/// caller owns one compositor-thread handle until retirement.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_activation_queue_new(
    activation: Object,
    services: *const Services,
) -> *mut ActivationQueue {
    Rc::into_raw(Rc::new(ActivationQueue {
        activation,
        // SAFETY: Copy the immutable native callback table.
        services: unsafe { *services },
        pending: RefCell::new(HashMap::new()),
        retired: Cell::new(false),
    }))
    .cast_mut()
}

/// # Safety
/// Consume the native owner's handle once. Tracked windows are borrowed
/// until `unmanaged` begins draining their requests. Context shutdown closes
/// its managed windows before releasing the Wayland compositor.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_activation_queue_free(queue: *mut ActivationQueue) {
    // SAFETY: Reclaim the handle transferred to the native owner by new.
    let owner = unsafe { Rc::from_raw(queue) };
    owner.retired.set(true);
    let pending = owner.pending.take();
    for window in pending.into_keys() {
        // SAFETY: The tracked window is still managed and the observer was
        // registered with this handle. Disconnection has no destroy callback.
        unsafe { (owner.services.disconnect)(window, queue) };
    }
}

/// # Safety
/// Wayland supplies its live queue, optional target window and a borrowed
/// NUL-terminated key. Dispatch returns zero only for an existing managed
/// window that needs deferred mapping, before invoking any native effect.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_activation_queue_request(
    queue: *mut ActivationQueue,
    window: Object,
    key: *const c_char,
) {
    // SAFETY: Keep the queue alive if the immediate dispatch retires its owner.
    let owner = unsafe { retain(queue) };
    // SAFETY: The native activation stays available until the queue retires.
    // The target and key are live while the native dispatch reads them.
    if unsafe {
        owner.retired.get() || (owner.services.dispatch)(owner.activation, window, key) != 0
    } {
        return;
    }

    // SAFETY: Wayland owns the protocol string until this request returns.
    let key = CString::from(unsafe { CStr::from_ptr(key) });
    if let Some(batch) = owner.pending.borrow_mut().get_mut(&window) {
        batch.push(key);
        return;
    }

    // SAFETY: This managed window is live. Connecting the two handlers has
    // no emitting effect and uses the queue handle as opaque signal data.
    unsafe { (owner.services.connect)(window, queue) };
    owner.pending.borrow_mut().insert(window, vec![key]);
}

/// # Safety
/// A mapped notification or `unmanaged` signal supplies a live window and
/// its registered queue handle on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_activation_queue_drain(
    queue: *mut ActivationQueue,
    window: Object,
) {
    // SAFETY: Hold an owned queue reference through signal-emitting dispatch.
    let owner = unsafe { retain(queue) };
    if owner.retired.get() {
        return;
    }

    // SAFETY: The window is alive during its signal. Disconnection has no
    // destroy callback and leaves the pending map ready to detach its batch.
    unsafe { (owner.services.disconnect)(window, queue) };
    let batch = owner.pending.borrow_mut().remove(&window);
    let Some(batch) = batch else { return };

    // SAFETY: Pin the target past each synchronous effect in this detached
    // batch. The dispatcher reads the live mapping and unmanaging flags.
    let window = WindowRef(unsafe { g_object_ref(window) });
    for key in batch {
        if owner.retired.get() {
            break;
        }
        // SAFETY: The key is owned by this batch and the target and queue
        // are live. No map borrow crosses dispatch, which can add or drain
        // a different batch or retire the native activation object.
        unsafe { (owner.services.dispatch)(owner.activation, window.0, key.as_ptr()) };
    }
}
