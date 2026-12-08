// SPDX-License-Identifier: GPL-2.0-or-later
// Port of Mutter 51.1's xdg-foreign import ownership.
// Copyright (C) 2015 Red Hat Inc.

use std::cell::{Cell, RefCell};
use std::ffi::{c_int, c_ulong, c_void};
use std::ptr;
use std::rc::{Rc, Weak};

type Object = *mut c_void;
type ResourceEffect = unsafe extern "C" fn(Object);

#[repr(C)]
struct Services {
    observe: unsafe extern "C" fn(Object, *mut Imported) -> c_ulong,
    disconnect: unsafe extern "C" fn(Object, c_ulong),
    transient: unsafe extern "C" fn(Object, Object),
    clear_resource: ResourceEffect,
}

#[derive(Clone, Copy)]
struct Child {
    surface: Object,
    unmapped_handler: c_ulong,
}

struct Imports {
    entries: RefCell<Vec<Rc<Imported>>>,
    closing: Cell<bool>,
}

struct Imported {
    imports: Weak<Imports>,
    resource: Cell<Object>,
    send_destroyed: ResourceEffect,
    parent_surface: Object,
    child: Cell<Option<Child>>,
    retiring: Cell<bool>,
    services: *const Services,
}

impl Imported {
    fn disconnect_child(&self, child: Child) {
        // SAFETY: An observed surface is live until its unmap notification.
        // These native connections have no data destroy callbacks.
        unsafe { ((*self.services).disconnect)(child.surface, child.unmapped_handler) };
    }

    fn clear_resource(&self) {
        let resource = self.resource.replace(ptr::null_mut());
        if !resource.is_null() {
            // SAFETY: Either its destructor is active or the resource remains
            // live, as tracked by the optional resource slot.
            unsafe { ((*self.services).clear_resource)(resource) };
        }
    }

    fn retire(&self, invalidated: bool) {
        if self.retiring.replace(true) {
            if !invalidated {
                // The resource destructor can finish inside an outer
                // invalidation or transient update.
                self.clear_resource();
            }
            return;
        }

        if invalidated {
            // SAFETY: Membership holds the live resource until retirement.
            // The caller retains the import while posting its wire event.
            unsafe { (self.send_destroyed)(self.resource.get()) };
        }

        if let Some(imports) = self.imports.upgrade() {
            let mut entries = imports.entries.borrow_mut();
            if let Some(index) = entries.iter().rposition(|entry| ptr::eq(&**entry, self)) {
                entries.remove(index);
            }
        }
        if let Some(child) = self.child.take() {
            self.disconnect_child(child);
            // SAFETY: Disconnection is synchronous and non-emitting. The
            // native adapter resolves the child's live window before the
            // transient effect and does not use either surface afterwards.
            unsafe { ((*self.services).transient)(child.surface, ptr::null_mut()) };
        }
        self.clear_resource();
    }
}

// SAFETY: Native callers borrow the allocation from its owning list or from
// the outer retirement operation on the compositor thread.
unsafe fn retain<T>(handle: *const T) -> Rc<T> {
    // SAFETY: The native borrow guarantees one live reference at entry.
    unsafe {
        Rc::increment_strong_count(handle);
        Rc::from_raw(handle)
    }
}

#[unsafe(no_mangle)]
extern "C" fn gr8_wayland_xdg_imports_new() -> *mut Imports {
    Rc::into_raw(Rc::new(Imports {
        entries: RefCell::new(Vec::new()),
        closing: Cell::new(false),
    }))
    .cast_mut()
}

/// # Safety
/// The native exported resource consumes its list handle after invalidation.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_xdg_imports_free(imports: *const Imports) {
    // SAFETY: The native export transfers its one owning handle.
    unsafe { drop(Rc::from_raw(imports)) };
}

/// # Safety
/// The caller borrows its live list on the compositor thread. Each current
/// import is invalidated before the caller detaches the exported resource.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_xdg_imports_invalidate(imports: *const Imports) -> c_int {
    // SAFETY: Hold the live list through synchronous native effects.
    let imports = unsafe { retain(imports) };
    if imports.closing.replace(true) {
        return 0;
    }
    loop {
        let imported = imports.entries.borrow().last().cloned();
        let Some(imported) = imported else { return 1 };
        // Keep the row registered through the wire notification. The next
        // iteration sees any changes made while retiring the current row.
        imported.retire(true);
    }
}

/// # Safety
/// Both native objects and the immutable service table are live on this
/// compositor thread. The list owns the returned import until retirement.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_xdg_imported_new(
    imports: *const Imports,
    parent_surface: Object,
    resource: Object,
    send_destroyed: ResourceEffect,
    services: *const Services,
) -> *mut Imported {
    // SAFETY: The native export's owning list remains live during insertion.
    let imports = unsafe { retain(imports) };
    let imported = Rc::new(Imported {
        imports: Rc::downgrade(&imports),
        resource: Cell::new(resource),
        send_destroyed,
        parent_surface,
        child: Cell::new(None),
        retiring: Cell::new(false),
        services,
    });
    let raw = Rc::into_raw(Rc::clone(&imported));
    imports.entries.borrow_mut().push(imported);
    // SAFETY: Drop the extra raw count. The list retains the allocation, and
    // later callbacks can derive a scoped reference from this raw handle.
    unsafe { Rc::decrement_strong_count(raw) };
    raw.cast_mut()
}

/// # Safety
/// The import is live throughout this lookup. The result is a nullable
/// native resource borrowed until its destructor or import invalidation.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_xdg_imported_resource(imported: *const Imported) -> Object {
    // SAFETY: Read the current resource slot without keeping a borrow.
    unsafe { (*imported).resource.get() }
}

/// # Safety
/// The native resource destructor supplies its live import. It may reenter
/// retirement from a synchronous transient notification on this thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_xdg_imported_destroy(imported: *const Imported) {
    // SAFETY: Keep the import alive while its list and observers detach.
    let imported = unsafe { retain(imported) };
    imported.retire(false);
}

/// # Safety
/// The resource supplies a live import and a validated optional child. The
/// observer and borrowed surfaces are live until unmap or retirement.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_xdg_imported_set_parent(imported: *mut Imported, surface: Object) {
    // SAFETY: The current import stays live through transient notifications.
    let owner = unsafe { retain(imported) };
    if owner.retiring.get() {
        return;
    }
    if let Some(child) = owner.child.take() {
        owner.disconnect_child(child);
    }
    if surface.is_null() {
        return;
    }
    // SAFETY: Connecting this signal does not emit it or retire the import.
    let unmapped_handler = unsafe { ((*owner.services).observe)(surface, imported) };
    owner.child.set(Some(Child {
        surface,
        unmapped_handler,
    }));
    // SAFETY: The export and validated child are still live. The native
    // effect may retire either object; neither handle is used afterwards.
    unsafe { ((*owner.services).transient)(surface, owner.parent_surface) };
}

/// # Safety
/// The registered signal delivers the live observed surface and import.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_xdg_imported_unmapped(imported: *const Imported, surface: Object) {
    // SAFETY: The observer borrows its import until it is disconnected.
    let imported = unsafe { retain(imported) };
    if let Some(child) = imported
        .child
        .get()
        .filter(|child| child.surface == surface)
    {
        imported.child.set(None);
        imported.disconnect_child(child);
    }
}
