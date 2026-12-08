// SPDX-License-Identifier: GPL-2.0-or-later
// Port of the Mutter 51.1 pending, unassigned, actor and cursor frame callback queues.

use core::ffi::{c_int, c_void};
use core::ptr::{addr_of_mut, from_mut, null_mut};
#[path = "intrusive-list.rs"]
mod intrusive_list;
use intrusive_list::{Link, detach, initialize, splice_after};

type Resource = *mut c_void;
type Send = unsafe extern "C" fn(Resource, u32);
type Watch = unsafe extern "C" fn(Resource, *mut Listener);
type Destroy = unsafe extern "C" fn(Resource);

// The C build checks the layout of this prefix. The remaining fields in
// MetaWaylandFrameCallback belong to the native resource adapter.
#[repr(C)]
struct Callback {
    link: Link,
    resource: Resource,
}

#[repr(C)]
struct Listener {
    link: Link,
    notify: unsafe extern "C" fn(*mut Listener, Resource),
}

#[repr(C)]
struct ResourceWatch {
    listener: Listener,
    resource: Resource,
}

/// # Safety
/// The owner provides stable writable storage with no queued nodes.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_frame_callbacks_init(callbacks: *mut Link) {
    // SAFETY: The owner has an empty list after initialization.
    unsafe { initialize(callbacks) };
}

/// # Safety
/// The queue is initialized and stable on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_frame_callbacks_is_empty(callbacks: *const Link) -> c_int {
    // SAFETY: A self-linked head has no pending nodes.
    c_int::from(unsafe { (*callbacks).next.cast_const() } == callbacks)
}

/// # Safety
/// The queue is initialized and stable on the compositor thread. The fresh
/// node belongs to a Wayland resource and has never been queued.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_frame_callbacks_push(callbacks: *mut Link, link: *mut Link) {
    // SAFETY: Append the fresh node before the live queue head.
    unsafe {
        let before = (*callbacks).prev;
        link.write(Link {
            prev: before,
            next: callbacks,
        });
        (*before).next = link;
        (*callbacks).prev = link;
    }
}

/// # Safety
/// The resource destructor owns the node, which is linked in a live queue
/// or self-linked by a drain on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_frame_callbacks_remove(link: *mut Link) {
    // SAFETY: Detaching also accepts a self-linked node.
    unsafe { detach(link) };
}

/// # Safety
/// Both heads are distinct, initialized and stable on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_frame_callbacks_take(
    callbacks: *mut Link,
    pending: *mut Link,
    prepend: c_int,
) -> c_int {
    // SAFETY: Splice the complete list, keeping each callback's resource-owned
    // node available to its original destructor, and leave the source empty.
    unsafe {
        if (*pending).next == pending {
            return 0;
        }
        let was_empty = (*callbacks).next == callbacks;
        let after = if prepend != 0 {
            callbacks
        } else {
            (*callbacks).prev
        };
        splice_after(after, pending);
        1 + c_int::from(was_empty)
    }
}

// SAFETY: Wayland is notifying the synchronous watch of its resource's destruction.
unsafe extern "C" fn on_resource_destroyed(listener: *mut Listener, _resource: Resource) {
    // SAFETY: The listener is the first field of the live stack watch.
    unsafe {
        let watch = listener.cast::<ResourceWatch>();
        (*watch).resource = null_mut();
        detach(addr_of_mut!((*listener).link));
    }
}

/// # Safety
/// The owner's queue storage remains live throughout this operation. Each
/// native callback node owns a live Wayland resource. The native watch
/// attaches a listener and the transport may destroy resources synchronously.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_frame_callbacks_drain(
    callbacks: *mut Link,
    timestamp: u32,
    send: Option<Send>,
    watch_destroy: Watch,
    destroy: Destroy,
) {
    loop {
        // SAFETY: Inspect the live head, then detach the next resource-owned
        // node before running any effects. Its native destructor can still
        // remove that self-linked node and free its own allocation.
        let resource = unsafe {
            let front = (*callbacks).next;
            if front == callbacks {
                return;
            }
            let resource = (*front.cast::<Callback>()).resource;
            detach(front);
            resource
        };
        if let Some(send) = send {
            let mut observed = ResourceWatch {
                listener: Listener {
                    link: Link {
                        prev: null_mut(),
                        next: null_mut(),
                    },
                    notify: on_resource_destroyed,
                },
                resource,
            };
            let observed = from_mut(&mut observed);
            // SAFETY: The listener is stack-resident until send returns. A
            // destruction callback clears the resource and removes the watch;
            // otherwise this scope removes it before retiring the resource.
            unsafe {
                watch_destroy(resource, addr_of_mut!((*observed).listener));
                send(resource, timestamp);
                let remaining = (*observed).resource;
                if !remaining.is_null() {
                    detach(addr_of_mut!((*observed).listener.link));
                    destroy(remaining);
                }
            }
        } else {
            // SAFETY: No transport effect preceded disposal of this resource.
            unsafe { destroy(resource) };
        }
    }
}
