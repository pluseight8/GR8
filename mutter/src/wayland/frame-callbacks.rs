// SPDX-License-Identifier: GPL-2.0-or-later
// Port of the Mutter 51.1 actor and cursor role frame callback queues.

use core::ffi::{c_int, c_void};
use core::ptr::{addr_of_mut, from_mut, null_mut};

type Resource = *mut c_void;
type Send = unsafe extern "C" fn(Resource, u32);
type Watch = unsafe extern "C" fn(Resource, *mut Listener);
type Destroy = unsafe extern "C" fn(Resource);

#[repr(C)]
struct Link {
    prev: *mut Link,
    next: *mut Link,
}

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

// SAFETY: The caller owns a stable, writable list link.
unsafe fn initialize(link: *mut Link) {
    // SAFETY: A self-linked node is either an empty list or a detached node.
    unsafe {
        link.write(Link {
            prev: link,
            next: link,
        });
    }
}

// SAFETY: The link is in a live Wayland list on the compositor thread.
unsafe fn detach(link: *mut Link) {
    // SAFETY: Both neighbours belong to this list and remain live.
    unsafe {
        (*(*link).prev).next = (*link).next;
        (*(*link).next).prev = (*link).prev;
        initialize(link);
    }
}

/// # Safety
/// GObject initializes this stable private storage once before queuing work.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_frame_callbacks_init(callbacks: *mut Link) {
    // SAFETY: The role owns its new opaque list head.
    unsafe { initialize(callbacks) };
}

/// # Safety
/// Both heads are distinct, initialized and stable on the compositor thread.
/// The native pending list transfers its callback nodes to this role.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_frame_callbacks_take(
    callbacks: *mut Link,
    pending: *mut Link,
    prepend: c_int,
) -> c_int {
    // SAFETY: Splice the complete list, keeping each callback's resource-owned
    // node available to its original destructor, and leave the source empty.
    unsafe {
        let first = (*pending).next;
        if first == pending {
            return 0;
        }
        let was_empty = (*callbacks).next == callbacks;
        let after = if prepend != 0 {
            callbacks
        } else {
            (*callbacks).prev
        };
        let successor = (*after).next;
        let last = (*pending).prev;
        (*after).next = first;
        (*first).prev = after;
        (*last).next = successor;
        (*successor).prev = last;
        initialize(pending);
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
/// The role's queue storage remains live throughout this operation. Each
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
