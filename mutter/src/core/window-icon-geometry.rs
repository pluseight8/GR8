// SPDX-License-Identifier: GPL-2.0-or-later
// Port of Mutter 51.1 icon geometry from window.c.
// Original copyright and license notices are retained in that file.

use crate::geometry::Rectangle;
use core::ffi::c_int;
use core::mem::{align_of, size_of};

struct WindowIconGeometry {
    rectangle: Option<Rectangle>,
}

const _: () = {
    assert!(size_of::<WindowIconGeometry>() <= size_of::<[c_int; 5]>());
    assert!(align_of::<WindowIconGeometry>() <= align_of::<[c_int; 5]>());
};

impl WindowIconGeometry {
    fn new() -> Self {
        Self { rectangle: None }
    }
}

/// # Safety
/// GObject init provides uniquely writable aligned storage for this owner.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_icon_geometry_init(state: *mut WindowIconGeometry) {
    // SAFETY: Window construction owns the uninitialized storage.
    unsafe { state.write(WindowIconGeometry::new()) };
}

/// # Safety
/// GObject finalize owns the initialized storage and no active caller remains.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_icon_geometry_finalize(state: *mut WindowIconGeometry) {
    // SAFETY: Finalization transfers exclusive access to the owner.
    unsafe { state.drop_in_place() };
}

/// # Safety
/// A live window supplies the initialized state on the compositor thread.
/// A non-null output is writable for exactly one rectangle.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_icon_geometry_get(
    state: *const WindowIconGeometry,
    output: *mut Rectangle,
) -> c_int {
    // SAFETY: The optional rectangle is copied out before it is returned.
    let Some(rectangle) = (unsafe { &*state }).rectangle else {
        return 0;
    };
    if !output.is_null() {
        // SAFETY: A non-null output belongs to the caller and need not be initialized.
        unsafe { output.write(rectangle) };
    }
    1
}

/// # Safety
/// A live window supplies the initialized state. A non-null input is readable
/// for one rectangle. The owner and input remain live for this leaf operation.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_icon_geometry_set(
    state: *mut WindowIconGeometry,
    rectangle: *const Rectangle,
) {
    // SAFETY: Copy a provided rectangle or interpret a null pointer as a clear.
    let rectangle = unsafe { rectangle.as_ref() }.copied();
    // SAFETY: The compositor thread exclusively updates the initialized owner.
    unsafe { (*state).rectangle = rectangle };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_and_clear_preserve_unwritten_outputs() {
        let mut state = WindowIconGeometry::new();
        let mut out = Rectangle {
            x: 5,
            y: 7,
            width: 9,
            height: 11,
        };
        let sentinel = out;
        let empty = Rectangle::default();

        // SAFETY: Each argument is live and initialized. The null pointers
        // exercise the documented query and clear forms.
        unsafe {
            assert_eq!(gr8_window_icon_geometry_get(&state, &mut out), 0);
            assert_eq!(out, sentinel);
            assert_eq!(
                gr8_window_icon_geometry_get(&state, core::ptr::null_mut()),
                0
            );
            gr8_window_icon_geometry_set(&mut state, &empty);
            assert_eq!(
                gr8_window_icon_geometry_get(&state, core::ptr::null_mut()),
                1
            );
            assert_eq!(gr8_window_icon_geometry_get(&state, &mut out), 1);
            assert_eq!(out, empty);
            gr8_window_icon_geometry_set(&mut state, core::ptr::null());
            assert_eq!(gr8_window_icon_geometry_get(&state, &mut out), 0);
            assert_eq!(out, empty);
        }
    }
}
