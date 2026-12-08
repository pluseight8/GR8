// SPDX-License-Identifier: GPL-2.0-or-later
// Port of Mutter 51.1's deferred XWayland surface associations.
// Upstream notices remain in meta-wayland.c.

use std::cell::{Cell, RefCell, UnsafeCell};
use std::collections::{HashMap, hash_map::Entry};
use std::ffi::{c_char, c_int, c_uint, c_ulong, c_void};
use std::mem::MaybeUninit;
use std::ptr;
use std::rc::{Rc, Weak};

type Object = *mut c_void;
// GWeakRef's private storage is checked in the native adapter.
type WeakSlot = MaybeUninit<Object>;
type Associate = unsafe extern "C" fn(Object, Object);

// SAFETY: These signatures match the GLib weak-reference and no-argument
// MetaWindow signal APIs.
unsafe extern "C" {
    fn g_weak_ref_init(slot: *mut WeakSlot, window: Object);
    fn g_weak_ref_get(slot: *mut WeakSlot) -> Object;
    fn g_weak_ref_clear(slot: *mut WeakSlot);
    fn g_object_unref(object: Object);
    fn g_signal_connect_data(
        window: Object,
        signal: *const c_char,
        callback: unsafe extern "C" fn(Object, Object),
        data: Object,
        destroy: unsafe extern "C" fn(Object, Object),
        flags: c_uint,
    ) -> c_ulong;
    fn g_signal_handler_is_connected(window: Object, handler: c_ulong) -> c_int;
    fn g_signal_handler_disconnect(window: Object, handler: c_ulong);
}

struct WindowRef(Object);

impl Drop for WindowRef {
    fn drop(&mut self) {
        // SAFETY: This scope owns the reference returned by g_weak_ref_get.
        unsafe { g_object_unref(self.0) };
    }
}

struct Association {
    owner: Weak<Associations>,
    id: c_int,
    window: UnsafeCell<WeakSlot>,
    handler: Cell<c_ulong>,
    dispatching: Cell<bool>,
}

impl Association {
    fn ref_window(&self) -> Option<WindowRef> {
        // SAFETY: The slot is initialized at its permanent address. No
        // collection borrow spans this reference acquisition.
        let window = unsafe { g_weak_ref_get(self.window.get()) };
        if window.is_null() {
            None
        } else {
            Some(WindowRef(window))
        }
    }

    // SAFETY: The caller holds a reference or is the window's signal handler.
    unsafe fn disconnect_window(&self, window: Object) {
        let handler = self.handler.replace(0);
        // SAFETY: This handler belongs to this registration. The window stays
        // live during disconnection and its closure notifier.
        unsafe {
            if handler != 0 && g_signal_handler_is_connected(window, handler) != 0 {
                g_signal_handler_disconnect(window, handler);
            }
        }
    }

    fn disconnect(&self) {
        if self.handler.get() != 0 {
            if let Some(window) = self.ref_window() {
                // SAFETY: The scoped reference pins this window.
                unsafe { self.disconnect_window(window.0) };
            }
        }
    }
}

impl Drop for Association {
    fn drop(&mut self) {
        // SAFETY: Each stationary weak slot is cleared once.
        unsafe { g_weak_ref_clear(self.window.get()) };
    }
}

#[derive(Default)]
struct Associations {
    pending: RefCell<HashMap<c_int, Rc<Association>>>,
    closed: Cell<bool>,
}

impl Associations {
    fn detach(&self, association: &Association) -> Option<Rc<Association>> {
        match self.pending.borrow_mut().entry(association.id) {
            Entry::Occupied(entry) if ptr::eq(entry.get().as_ref(), association) => {
                Some(entry.remove())
            }
            _ => None,
        }
    }

    fn is_current(&self, association: &Rc<Association>) -> bool {
        self.pending
            .borrow()
            .get(&association.id)
            .is_some_and(|entry| Rc::ptr_eq(entry, association))
    }
}

unsafe extern "C" fn unmanaged(window: Object, data: Object) {
    // SAFETY: The signal closure retains this registration through the call.
    let association = unsafe { &*data.cast::<Association>() };
    if let Some(owner) = association.owner.upgrade() {
        if let Some(removed) = owner.detach(association) {
            // SAFETY: The native signal retains the emitter through this call.
            unsafe { removed.disconnect_window(window) };
        }
    }
}

unsafe extern "C" fn release_watch(data: Object, _closure: Object) {
    // SAFETY: The destroy notifier reclaims the signal closure's reference once.
    let association = unsafe { Rc::from_raw(data.cast::<Association>()) };
    association.handler.set(0);
    if let Some(owner) = association.owner.upgrade() {
        drop(owner.detach(&association));
    }
}

// SAFETY: A surviving compositor owns a live, thread-local Rc handle on entry.
unsafe fn retain(owner: *const Associations) -> Rc<Associations> {
    // SAFETY: The added reference belongs to this scope.
    unsafe {
        Rc::increment_strong_count(owner);
        Rc::from_raw(owner)
    }
}

#[unsafe(no_mangle)]
extern "C" fn gr8_xwayland_associations_new() -> *const Associations {
    Rc::into_raw(Rc::new(Associations::default()))
}

/// # Safety
/// Consume the compositor's owner handle once, after clearing its native field.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_xwayland_associations_free(owner: *const Associations) {
    // SAFETY: The compositor transfers its reference to this call.
    let owner = unsafe { Rc::from_raw(owner) };
    owner.closed.set(true);
    for association in owner.pending.take().into_values() {
        association.disconnect();
    }
}

/// # Safety
/// The compositor and window are live on their owning thread. The observer
/// subscribes to MetaWindow::unmanaged.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_xwayland_associations_schedule(
    owner: *const Associations,
    id: c_int,
    window: Object,
) {
    // SAFETY: Hold the registry while any former handler is disconnected.
    let owner = unsafe { retain(owner) };
    if owner.closed.get() {
        return;
    }
    let association = Rc::new(Association {
        owner: Rc::downgrade(&owner),
        id,
        window: UnsafeCell::new(MaybeUninit::uninit()),
        handler: Cell::new(0),
        dispatching: Cell::new(false),
    });

    // SAFETY: The weak slot is initialized at its final address. The known
    // signal connects without emission and takes one closure-owned reference.
    let handler = unsafe {
        g_weak_ref_init(association.window.get(), window);
        g_signal_connect_data(
            window,
            c"unmanaged".as_ptr(),
            unmanaged,
            Rc::into_raw(Rc::clone(&association)).cast_mut().cast(),
            release_watch,
            0,
        )
    };
    association.handler.set(handler);
    let previous = owner.pending.borrow_mut().insert(id, association);
    if let Some(previous) = previous {
        previous.disconnect();
    }
}

/// # Safety
/// The compositor and newly created surface stay live until the native
/// association effect returns. The effect accepts a pinned managed window.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_xwayland_associations_notify(
    owner: *const Associations,
    id: c_int,
    surface: Object,
    associate: Associate,
) {
    // SAFETY: Keep the registry live through native association and teardown.
    let owner = unsafe { retain(owner) };
    let pending = owner.pending.borrow().get(&id).cloned();
    if let Some(association) = pending {
        if association.dispatching.replace(true) {
            return;
        }
        let window = association.ref_window();
        if let Some(window) = &window {
            if owner.is_current(&association) {
                // SAFETY: The current window and native surface are pinned.
                unsafe { associate(window.0, surface) };
            }
        }
        if let Some(completed) = owner.detach(&association) {
            if let Some(window) = &window {
                // SAFETY: The association effect has completed with the scoped
                // reference still live and the pending entry detached.
                unsafe { completed.disconnect_window(window.0) };
            }
        }
    }
}
