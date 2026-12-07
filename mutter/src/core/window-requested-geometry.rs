// SPDX-License-Identifier: GPL-2.0-or-later
// Port of Mutter 51.1 ConfigureRequest storage from window.c and window-x11.c.
// The upstream notices remain in those files.

use crate::geometry::Rectangle;
use core::ffi::c_int;
use core::mem::{align_of, size_of};

struct WindowRequestedGeometry {
    rectangle: Rectangle,
}

const _: () = {
    assert!(size_of::<WindowRequestedGeometry>() <= size_of::<[c_int; 4]>());
    assert!(align_of::<WindowRequestedGeometry>() <= align_of::<[c_int; 4]>());
};

impl WindowRequestedGeometry {
    fn new() -> Self {
        Self {
            rectangle: Rectangle::default(),
        }
    }
}

/// # Safety
/// GObject init provides uniquely writable aligned storage for this owner.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_requested_geometry_init(state: *mut WindowRequestedGeometry) {
    // SAFETY: Window construction owns the uninitialized storage.
    unsafe { state.write(WindowRequestedGeometry::new()) };
}

/// # Safety
/// GObject finalize owns the initialized storage and no active caller remains.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_requested_geometry_finalize(state: *mut WindowRequestedGeometry) {
    // SAFETY: Finalization transfers exclusive access to the owner.
    unsafe { state.drop_in_place() };
}

/// # Safety
/// The caller supplies live state on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_requested_geometry_read(
    state: *const WindowRequestedGeometry,
) -> Rectangle {
    // SAFETY: The owner remains live through this synchronous copy.
    unsafe { (*state).rectangle }
}

/// # Safety
/// The caller supplies live state for a callback-free compositor-thread update.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_requested_geometry_store(
    state: *mut WindowRequestedGeometry,
    rectangle: Rectangle,
) {
    // SAFETY: The caller owns the initialized state exclusively during the write.
    unsafe { (*state).rectangle = rectangle };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_latest_request_keeps_all_four_coordinates() {
        let mut state = WindowRequestedGeometry::new();
        let request = Rectangle {
            x: -45,
            y: 7,
            width: 900,
            height: 640,
        };
        let replacement = Rectangle {
            width: 510,
            ..request
        };

        // SAFETY: Each leaf call has access to initialized, live storage.
        unsafe {
            assert_eq!(
                gr8_window_requested_geometry_read(&state),
                Rectangle::default()
            );
            gr8_window_requested_geometry_store(&mut state, request);
            assert_eq!(gr8_window_requested_geometry_read(&state), request);
            gr8_window_requested_geometry_store(&mut state, replacement);
            assert_eq!(gr8_window_requested_geometry_read(&state), replacement);
        }
    }
}
