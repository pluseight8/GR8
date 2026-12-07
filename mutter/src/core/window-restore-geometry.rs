// SPDX-License-Identifier: GPL-2.0-or-later
// Restore geometry from Mutter 51.1. Upstream notices remain in the native callers.

use super::{HORIZONTAL, VERTICAL};
use crate::geometry::Rectangle;
use core::cell::Cell;
use core::ffi::{c_int, c_uint};
use core::mem::{align_of, size_of};

const POSITION: c_uint = 1 << 0;
const SIZE: c_uint = 1 << 1;

#[derive(Clone, Copy)]
enum Slot {
    Maximize,
    Fullscreen,
}

impl Slot {
    fn from_fullscreen(fullscreen: c_int) -> Self {
        if fullscreen != 0 {
            Self::Fullscreen
        } else {
            Self::Maximize
        }
    }
}

/// The two independent rectangles kept for restoring window state.
struct SavedGeometry {
    maximize: Cell<Rectangle>,
    fullscreen: Cell<Rectangle>,
}

const _: () = {
    assert!(size_of::<SavedGeometry>() <= size_of::<[c_int; 8]>());
    assert!(align_of::<SavedGeometry>() <= align_of::<[c_int; 8]>());
};

impl SavedGeometry {
    fn new() -> Self {
        Self {
            maximize: Cell::new(Rectangle::default()),
            fullscreen: Cell::new(Rectangle::default()),
        }
    }

    fn storage(&self, slot: Slot) -> &Cell<Rectangle> {
        match slot {
            Slot::Maximize => &self.maximize,
            Slot::Fullscreen => &self.fullscreen,
        }
    }

    fn read(&self, slot: Slot) -> Rectangle {
        self.storage(slot).get()
    }

    fn store(&self, slot: Slot, rect: Rectangle) {
        self.storage(slot).set(rect);
    }

    fn save_maximize(&self, rect: Rectangle, axes: c_uint, fields: c_uint) {
        let horizontal = axes & HORIZONTAL != 0;
        let vertical = axes & VERTICAL != 0;
        let position = fields & POSITION != 0;
        let size = fields & SIZE != 0;
        let mut saved = self.maximize.get();
        if horizontal && position {
            saved.x = rect.x;
        }
        if horizontal && size {
            saved.width = rect.width;
        }
        if vertical && position {
            saved.y = rect.y;
        }
        if vertical && size {
            saved.height = rect.height;
        }
        self.maximize.set(saved);
    }

    fn scale_maximize(&self, scale: f32) {
        let mut saved = self.maximize.get();
        saved.width = scale_dimension(saved.width, scale);
        saved.height = scale_dimension(saved.height, scale);
        self.maximize.set(saved);
    }
}

pub(crate) fn scale_dimension(size: c_int, scale: f32) -> c_int {
    if size == c_int::MAX {
        // Preserve the unbounded sentinel. Finite sizes use Mutter's float
        // precision and truncate toward zero, saturating out-of-range values.
        size
    } else {
        (size as f32 * scale) as c_int
    }
}

/// SAFETY: GObject initialization provides uniquely writable aligned storage.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_restore_geometry_init(state: *mut SavedGeometry) {
    // SAFETY: The caller provides uninitialized storage.
    unsafe { state.write(SavedGeometry::new()) };
}

/// SAFETY: GObject finalization uniquely owns the initialized storage.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_restore_geometry_finalize(state: *mut SavedGeometry) {
    // SAFETY: No foreign call or borrow can outlive the window.
    unsafe { state.drop_in_place() };
}

/// SAFETY: The caller supplies live state on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_restore_geometry_read(
    state: *const SavedGeometry,
    fullscreen: c_int,
) -> Rectangle {
    // SAFETY: The owner stays live through this synchronous value copy.
    unsafe { &*state }.read(Slot::from_fullscreen(fullscreen))
}

/// SAFETY: The caller supplies live state on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_restore_geometry_store(
    state: *const SavedGeometry,
    fullscreen: c_int,
    rect: Rectangle,
) {
    // SAFETY: This synchronous mutation cannot run native effects.
    unsafe { &*state }.store(Slot::from_fullscreen(fullscreen), rect);
}

/// SAFETY: The caller supplies live state on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_restore_geometry_update_maximize(
    state: *const SavedGeometry,
    rect: Rectangle,
    axes: c_uint,
    fields: c_uint,
) {
    // SAFETY: Both axes are updated together with no callbacks.
    unsafe { &*state }.save_maximize(rect, axes, fields);
}

/// SAFETY: The caller supplies live state on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_restore_geometry_scale_maximize(
    state: *const SavedGeometry,
    scale: f32,
) {
    // SAFETY: This synchronous mutation cannot run native effects.
    unsafe { &*state }.scale_maximize(scale);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: i32, y: i32, width: i32, height: i32) -> Rectangle {
        Rectangle {
            x,
            y,
            width,
            height,
        }
    }

    #[test]
    fn updates_only_the_available_fields_on_free_axes() {
        let start = rect(11, 12, 151, 77);
        let incoming = rect(-60, -35, 181, 85);
        let fullscreen = rect(-100, 54, 600, 300);

        for axes in 0..=3 {
            for fields in 0..=3 {
                let state = SavedGeometry::new();
                state.store(Slot::Maximize, start);
                state.store(Slot::Fullscreen, fullscreen);
                state.save_maximize(incoming, axes, fields);

                let expected = Rectangle {
                    x: if axes & HORIZONTAL != 0 && fields & POSITION != 0 {
                        incoming.x
                    } else {
                        start.x
                    },
                    y: if axes & VERTICAL != 0 && fields & POSITION != 0 {
                        incoming.y
                    } else {
                        start.y
                    },
                    width: if axes & HORIZONTAL != 0 && fields & SIZE != 0 {
                        incoming.width
                    } else {
                        start.width
                    },
                    height: if axes & VERTICAL != 0 && fields & SIZE != 0 {
                        incoming.height
                    } else {
                        start.height
                    },
                };
                assert_eq!(state.read(Slot::Maximize), expected);
                assert_eq!(state.read(Slot::Fullscreen), fullscreen);
            }
        }
    }

    #[test]
    fn scaling_changes_only_finite_maximize_dimensions() {
        let state = SavedGeometry::new();
        let fullscreen = rect(-500, -30, 600, 300);
        state.store(Slot::Maximize, rect(11, 12, 151, i32::MAX));
        state.store(Slot::Fullscreen, fullscreen);
        state.scale_maximize(1.25);
        assert_eq!(state.read(Slot::Maximize), rect(11, 12, 188, i32::MAX));
        assert_eq!(state.read(Slot::Fullscreen), fullscreen);

        state.save_maximize(rect(-380, 0, 0, 0), HORIZONTAL | VERTICAL, POSITION);
        assert_eq!(state.read(Slot::Maximize), rect(-380, 0, 188, i32::MAX));
        state.scale_maximize(0.5);
        assert_eq!(state.read(Slot::Maximize), rect(-380, 0, 94, i32::MAX));
        assert_eq!(state.read(Slot::Fullscreen), fullscreen);
    }

    #[test]
    fn scaling_a_finite_out_of_range_dimension_saturates() {
        assert_eq!(scale_dimension(i32::MAX / 2 + 4096, 2.0), i32::MAX);
    }
}
