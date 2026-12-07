// SPDX-License-Identifier: GPL-2.0-or-later
// Mutter window metadata. The upstream copyright notices remain in window.c.

use core::cell::Cell;
use core::ffi::{CStr, c_char, c_int, c_void};
use core::ptr;

// SAFETY: These are the GLib allocation and release functions. A duplicate
// may preserve bytes that are not UTF-8.
unsafe extern "C" {
    fn g_strdup(value: *const c_char) -> *mut c_char;
    fn g_free(memory: *mut c_void);
}

#[repr(transparent)]
pub(crate) struct MetadataString(Cell<*mut c_char>);

impl MetadataString {
    pub(crate) const fn new() -> Self {
        Self(Cell::new(ptr::null_mut()))
    }

    pub(crate) fn get(&self) -> *const c_char {
        self.0.get().cast_const()
    }

    /// # Safety
    /// The caller provides a readable, NUL-terminated string or null. The
    /// input may point into the previous value.
    pub(crate) unsafe fn replace(&self, value: *const c_char) {
        // SAFETY: Copy the input while the previous allocation is still live.
        let owned = unsafe { g_strdup(value) };
        // SAFETY: GLib transferred its new allocation to this owner.
        unsafe { self.replace_owned(owned) };
    }

    /// # Safety
    /// The caller provides a readable, NUL-terminated string or null.
    pub(super) unsafe fn set(&self, value: *const c_char) -> bool {
        let previous = self.get();
        if previous == value {
            return false;
        }
        let equal = if previous.is_null() || value.is_null() {
            false
        } else {
            // SAFETY: The owner retains the previous C string for this comparison.
            unsafe { CStr::from_ptr(previous) == CStr::from_ptr(value) }
        };
        if equal {
            return false;
        }
        // SAFETY: The caller guarantees that value is readable during the copy.
        unsafe { self.replace(value) };
        true
    }

    /// # Safety
    /// The caller transfers a distinct GLib allocation or null.
    pub(super) unsafe fn replace_owned(&self, value: *mut c_char) {
        let previous = self.0.replace(value);
        // SAFETY: The old allocation is now detached from the owner.
        unsafe { g_free(previous.cast()) };
    }

    /// # Safety
    /// Called by the owner at retirement on the compositor thread.
    pub(crate) unsafe fn clear(&self) {
        // SAFETY: Null removes the previous allocation from the owner.
        unsafe { self.replace_owned(ptr::null_mut()) };
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
enum Annotation {
    Role,
    Tag,
    A11yBusName,
    A11yObjectPath,
    MutterHints,
}

#[repr(C)]
struct WindowAnnotations {
    role: MetadataString,
    tag: MetadataString,
    a11y_bus_name: MetadataString,
    a11y_object_path: MetadataString,
    mutter_hints: MetadataString,
}

impl WindowAnnotations {
    fn field(&self, field: Annotation) -> &MetadataString {
        match field {
            Annotation::Role => &self.role,
            Annotation::Tag => &self.tag,
            Annotation::A11yBusName => &self.a11y_bus_name,
            Annotation::A11yObjectPath => &self.a11y_object_path,
            Annotation::MutterHints => &self.mutter_hints,
        }
    }
}

const _: () = {
    assert!(core::mem::size_of::<WindowAnnotations>() == 5 * core::mem::size_of::<*mut c_void>());
    assert!(core::mem::align_of::<WindowAnnotations>() == core::mem::align_of::<*mut c_void>());
};

/// # Safety
/// The constructor supplies writable pointer-aligned storage for five strings.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_annotations_init(state: *mut WindowAnnotations) {
    // SAFETY: GObject initialization owns the uninitialized storage.
    unsafe {
        state.write(WindowAnnotations {
            role: MetadataString::new(),
            tag: MetadataString::new(),
            a11y_bus_name: MetadataString::new(),
            a11y_object_path: MetadataString::new(),
            mutter_hints: MetadataString::new(),
        })
    };
}

/// # Safety
/// The native window remains live while borrowing the current string.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_annotations_get(
    state: *const WindowAnnotations,
    field: Annotation,
) -> *const c_char {
    // SAFETY: Only copy a borrowed pointer out of the initialized owner.
    unsafe { (*state).field(field).get() }
}

/// # Safety
/// The native window is live and role is readable or null.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_annotations_set_role(
    state: *const WindowAnnotations,
    role: *const c_char,
) {
    // SAFETY: No foreign notification is dispatched while copying the role.
    unsafe { (*state).field(Annotation::Role).replace(role) };
}

/// # Safety
/// The native window is live and value is readable or null.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_annotations_set(
    state: *const WindowAnnotations,
    field: Annotation,
    value: *const c_char,
) -> c_int {
    // SAFETY: The owning window provides initialized storage for the update.
    c_int::from(unsafe { (*state).field(field).set(value) })
}

/// # Safety
/// The adapter retains the native window and readable inputs for the call.
/// Notify may reenter with another update.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_annotations_set_a11y(
    state: *const WindowAnnotations,
    window: *mut c_void,
    bus_name: *const c_char,
    object_path: *const c_char,
    notify: unsafe extern "C" fn(*mut c_void, Annotation),
) {
    for (field, value) in [
        (Annotation::A11yBusName, bus_name),
        (Annotation::A11yObjectPath, object_path),
    ] {
        // SAFETY: Compare against the live field after any preceding
        // notification without holding a borrow across that notification.
        if unsafe { (*state).field(field).set(value) } {
            // SAFETY: The native adapter retains the signal's window.
            unsafe { notify(window, field) };
        }
    }
}

/// # Safety
/// Native finalization retains the initialized string storage during retirement.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_annotations_retire(state: *const WindowAnnotations) {
    // SAFETY: Finalization transfers ownership of these five GLib allocations.
    unsafe {
        (*state).role.clear();
        (*state).a11y_bus_name.clear();
        (*state).a11y_object_path.clear();
        (*state).field(Annotation::Tag).clear();
        (*state).field(Annotation::MutterHints).clear();
    }
}
