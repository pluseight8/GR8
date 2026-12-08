// SPDX-License-Identifier: GPL-2.0-or-later
// Wayland output bindings and publication. See meta-wayland-outputs.c for upstream notices.

use core::cell::Cell;
use core::ffi::{c_int, c_void};
use core::ptr::{self, NonNull};

type Object = *mut c_void;

#[derive(Clone, Copy)]
#[repr(C)]
enum Kind {
    Output,
    Xdg,
}

const KINDS: [Kind; 2] = [Kind::Output, Kind::Xdg];
const WL_OUTPUT_DONE: c_int = 2;
const NO_XDG_OUTPUT_DONE: c_int = 3;

// The first three fields are the borrowed GList view used by native readers.
// Only this Rust owner links, unlinks and frees the nodes.
#[repr(C)]
struct Binding {
    resource: Object,
    next: *mut Binding,
    previous: *mut Binding,
    identity: u64,
}

struct OutputBindings {
    lists: [Cell<*mut Binding>; 2],
    next_identity: Cell<u64>,
    publication: Cell<u64>,
    retired: Cell<bool>,
}

impl OutputBindings {
    fn list(&self, kind: Kind) -> &Cell<*mut Binding> {
        &self.lists[kind as usize]
    }

    fn entries(&self, kind: Kind) -> impl Iterator<Item = NonNull<Binding>> {
        let mut current = self.list(kind).get();
        core::iter::from_fn(move || {
            let link = NonNull::new(current)?;
            // SAFETY: These synchronous traversals hold no foreign callbacks.
            current = unsafe { (*link.as_ptr()).next };
            Some(link)
        })
    }

    // SAFETY: The node belongs to this list and is not borrowed across removal.
    unsafe fn unlink(&self, kind: Kind, link: NonNull<Binding>) -> Object {
        // SAFETY: Detach the owned node and update its live neighbors before freeing it.
        unsafe {
            let entry = Box::from_raw(link.as_ptr());
            if entry.previous.is_null() {
                self.list(kind).set(entry.next);
            } else {
                (*entry.previous).next = entry.next;
            }
            if !entry.next.is_null() {
                (*entry.next).previous = entry.previous;
            }
            entry.resource
        }
    }

    fn is_current(&self, publication: u64) -> bool {
        !self.retired.get() && self.publication.get() == publication
    }

    fn send_each(&self, kind: Kind, publication: u64, mut send: impl FnMut(Object)) {
        let batch: Vec<_> = self
            .entries(kind)
            .map(|link| {
                // SAFETY: No foreign effect occurs while copying these values.
                let entry = unsafe { link.as_ref() };
                (entry.identity, entry.resource)
            })
            .collect();
        for (identity, resource) in batch {
            if !self.is_current(publication) {
                return;
            }
            if self.entries(kind).any(|link| {
                // SAFETY: Read a live identity while traversal is synchronous.
                unsafe { link.as_ref() }.identity == identity
            }) {
                send(resource);
            }
        }
    }
}

#[unsafe(no_mangle)]
extern "C" fn gr8_wayland_output_bindings_new() -> *mut OutputBindings {
    Box::into_raw(Box::new(OutputBindings {
        lists: [Cell::new(ptr::null_mut()), Cell::new(ptr::null_mut())],
        next_identity: Cell::new(0),
        publication: Cell::new(0),
        retired: Cell::new(false),
    }))
}

/// # Safety
/// The native finalizer consumes its owning pointer after bindings are retired.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_output_bindings_free(state: *mut OutputBindings) {
    // SAFETY: The consuming owner releases the Box after all links are detached.
    drop(unsafe { Box::from_raw(state) });
}

/// # Safety
/// Native callers borrow the GList view until the next binding mutation.
/// The borrowed links may only be traversed.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_output_bindings_list(
    state: *const OutputBindings,
    kind: Kind,
) -> *const Binding {
    // SAFETY: Native callers retain the output and use the borrowed view synchronously.
    unsafe { (*state).list(kind).get() }
}

/// # Safety
/// A live output and the resource's native owner are retained for registration.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_output_bindings_add(
    state: *const OutputBindings,
    kind: Kind,
    resource: Object,
) -> c_int {
    // SAFETY: The output owns the initialized registry on the compositor thread.
    let state = unsafe { &*state };
    if state.retired.get() {
        return 0;
    }
    let identity = state.next_identity.get().wrapping_add(1);
    state.next_identity.set(identity);
    let list = state.list(kind);
    let next = list.get();
    let link = Box::into_raw(Box::new(Binding {
        resource,
        next,
        previous: ptr::null_mut(),
        identity,
    }));
    if !next.is_null() {
        // SAFETY: The current head is still owned and no effect is dispatched.
        unsafe { (*next).previous = link };
    }
    list.set(link);
    1
}

/// # Safety
/// The Wayland destructor supplies its live output and the retiring resource.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_output_bindings_remove(
    state: *const OutputBindings,
    kind: Kind,
    resource: Object,
) {
    // SAFETY: Native destruction retains the registry through the unlink.
    let state = unsafe { &*state };
    if let Some(link) = state.entries(kind).find(|link| {
        // SAFETY: This synchronous lookup only reads a live node.
        unsafe { link.as_ref() }.resource == resource
    }) {
        // SAFETY: The lookup found the live node in its owning list.
        unsafe { state.unlink(kind, link) };
    }
}

type SendUpdate = unsafe extern "C" fn(Object, Object, Object, c_int, *mut c_int);
type SendDone = unsafe extern "C" fn(Object);

#[repr(C)]
struct Services {
    output_update: SendUpdate,
    xdg_update: SendUpdate,
    version: unsafe extern "C" fn(Object) -> c_int,
    output_done: SendDone,
    xdg_done: SendDone,
    commit: unsafe extern "C" fn(Object, Object),
}

/// # Safety
/// The native adapter pins the output and monitor across publication. Services
/// are immutable and may synchronously remove a resource or replace a publication.
/// Update callbacks must not retain the pointer to the pending done flag.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_output_bindings_publish(
    state: *const OutputBindings,
    output: Object,
    monitor: Object,
    services: &Services,
) {
    // SAFETY: The output pin retains the Rust registry through native effects.
    let state = unsafe { &*state };
    let publication = state.publication.get().wrapping_add(1);
    state.publication.set(publication);
    let mut pending_done = 0;
    for (kind, update) in [
        (Kind::Output, services.output_update),
        (Kind::Xdg, services.xdg_update),
    ] {
        state.send_each(kind, publication, |resource| {
            // SAFETY: Each dispatch resolves a current binding before its effect.
            unsafe { update(resource, output, monitor, 0, &mut pending_done) };
        });
    }
    if pending_done != 0 {
        state.send_each(Kind::Output, publication, |resource| {
            // SAFETY: Version is a non-emitting read of the live resource.
            unsafe {
                if (services.version)(resource) >= WL_OUTPUT_DONE {
                    (services.output_done)(resource);
                }
            }
        });
        state.send_each(Kind::Xdg, publication, |resource| {
            // SAFETY: Version is a non-emitting read of the live resource.
            unsafe {
                if (services.version)(resource) < NO_XDG_OUTPUT_DONE {
                    (services.xdg_done)(resource);
                }
            }
        });
    }
    if state.is_current(publication) {
        // SAFETY: The native adapter retains both objects through the final snapshot write.
        unsafe { (services.commit)(output, monitor) };
    }
}

/// # Safety
/// The owning output stays live while native user data is detached.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_output_bindings_retire(
    state: *const OutputBindings,
    detach: unsafe extern "C" fn(Object),
) {
    // SAFETY: The hotplug or finalization adapter retains the registry.
    let state = unsafe { &*state };
    if state.retired.replace(true) {
        return;
    }
    for kind in KINDS {
        while let Some(link) = NonNull::new(state.list(kind).get()) {
            // SAFETY: Unlink the current head before any foreign callbacks.
            let resource = unsafe { state.unlink(kind, link) };
            // SAFETY: The native adapter clears user data without destroying the resource.
            unsafe { detach(resource) };
        }
    }
}
