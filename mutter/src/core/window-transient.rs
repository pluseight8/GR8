// SPDX-License-Identifier: GPL-2.0-or-later
// Window transiency from Mutter 51.1. Upstream notices remain in window.c.

use core::cell::Cell;
use core::ffi::{c_int, c_void};
use core::mem::{align_of, size_of};
use core::ptr;

type Window = *mut c_void;
type FamilyOf = unsafe extern "C" fn(Window) -> *const TransientFamily;

// SAFETY: These signatures match the GLib array and GObject reference APIs.
unsafe extern "C" {
    fn g_ptr_array_new() -> *mut c_void;
    fn g_ptr_array_add(array: *mut c_void, data: *mut c_void);
    fn g_ptr_array_remove(array: *mut c_void, data: *mut c_void) -> c_int;
    fn g_ptr_array_unref(array: *mut c_void);
    fn g_object_ref(object: *mut c_void) -> *mut c_void;
    fn g_object_unref(object: *mut c_void);
}

struct TransientFamily {
    // The parent reference keeps the registered reverse edge valid.
    parent: Cell<Window>,
    // The lazy GLib array holds borrowed child identities in insertion order.
    children: Cell<*mut c_void>,
}

const _: () = {
    assert!(size_of::<TransientFamily>() <= size_of::<[usize; 2]>());
    assert!(align_of::<TransientFamily>() <= align_of::<[usize; 2]>());
};

impl TransientFamily {
    fn new() -> Self {
        Self {
            parent: Cell::new(ptr::null_mut()),
            children: Cell::new(ptr::null_mut()),
        }
    }

    unsafe fn add_child(&self, child: Window) {
        let mut children = self.children.get();
        if children.is_null() {
            // SAFETY: Create and retain the array's initial reference. No
            // element destructors are installed on this array.
            children = unsafe { g_ptr_array_new() };
            self.children.set(children);
        }
        // SAFETY: The installed array and the supplied child are live.
        unsafe { g_ptr_array_add(children, child) };
    }

    unsafe fn remove_child(&self, child: Window) {
        let children = self.children.get();
        if !children.is_null() {
            // SAFETY: The live array has no element destructors or callbacks.
            unsafe { g_ptr_array_remove(children, child) };
        }
    }
}

/// SAFETY: GObject initialization provides uniquely writable aligned storage.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_transient_init(state: *mut TransientFamily) {
    // SAFETY: The caller owns the uninitialized destination.
    unsafe { state.write(TransientFamily::new()) };
}

/// SAFETY: The caller supplies live initialized state on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_transient_parent(state: *const TransientFamily) -> Window {
    // SAFETY: The resulting parent is borrowed by the caller.
    unsafe { &*state }.parent.get()
}

/// SAFETY: The caller supplies live initialized state on the compositor thread.
/// The returned optional array is borrowed and must not be modified.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_transient_children(state: *const TransientFamily) -> *mut c_void {
    // SAFETY: The array is owned by this live window.
    unsafe { &*state }.children.get()
}

/// SAFETY: The caller keeps the child and proposed parent live. The native
/// accessor returns initialized storage; it runs synchronously, without effects.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_transient_would_loop(
    child: Window,
    mut parent: Window,
    family_of: FamilyOf,
) -> c_int {
    while !parent.is_null() {
        if parent == child {
            return 1;
        }
        // SAFETY: Each successive ancestor is kept live by its child. No
        // foreign borrow is held through the next accessor call.
        parent = unsafe { (*family_of(parent)).parent.get() };
    }
    0
}

/// SAFETY: The child and any new parent stay live throughout this operation.
/// The new parent has a native strong pin and this change has passed cycle
/// validation. The accessor returns initialized storage without effects.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_transient_replace(
    state: *const TransientFamily,
    child: Window,
    parent: Window,
    family_of: FamilyOf,
) {
    // SAFETY: Read the old identity without borrowing the slot across FFI.
    let old = unsafe { &*state }.parent.get();
    if old != parent && !parent.is_null() {
        // SAFETY: The caller holds the new parent independently of this slot.
        unsafe { g_object_ref(parent) };
    }
    if !old.is_null() {
        // SAFETY: The slot still owns old. Removing the borrowed edge invokes
        // no callback and preserves the order of the remaining children.
        unsafe { (*family_of(old)).remove_child(child) };
    }
    // SAFETY: The child remains pinned. Both edges are updated before release.
    unsafe { &*state }.parent.set(parent);
    if !parent.is_null() {
        // SAFETY: The new parent is pinned and its reverse array has no hooks.
        unsafe { (*family_of(parent)).add_child(child) };
    }
    if old != parent && !old.is_null() {
        // SAFETY: Release the displaced reference with both edges published
        // and without retaining any Rust references across GObject disposal.
        unsafe { g_object_unref(old) };
    }
}

/// SAFETY: Called once during native finalization, after clearing the forward
/// edge and checking that all borrowed child identities have retired.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_transient_finalize(state: *const TransientFamily) {
    // SAFETY: The finalizer still owns the initialized storage.
    let children = unsafe { &*state }.children.replace(ptr::null_mut());
    if !children.is_null() {
        // SAFETY: The slot held one live reference which is now transferred.
        unsafe { g_ptr_array_unref(children) };
    }
}
