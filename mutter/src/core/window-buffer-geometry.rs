// SPDX-License-Identifier: GPL-2.0-or-later
// Geometry stored in Mutter 51.1 MetaWindow. The upstream notices remain in window.c.

use crate::geometry::Rectangle;
use core::cell::Cell;
use core::ffi::{c_int, c_uint};
use core::mem::{align_of, size_of};

const ORIGIN: c_uint = 1 << 0;
const SIZE: c_uint = 1 << 1;

/// The current server-side buffer rectangle in stage coordinates.
struct BufferGeometry {
    rect: Cell<Rectangle>,
}

const _: () = {
    assert!(size_of::<BufferGeometry>() <= size_of::<[c_int; 4]>());
    assert!(align_of::<BufferGeometry>() <= align_of::<[c_int; 4]>());
};

impl BufferGeometry {
    fn new() -> Self {
        Self {
            rect: Cell::new(Rectangle::default()),
        }
    }

    fn current(&self) -> Rectangle {
        self.rect.get()
    }

    fn update(&self, mut rect: Rectangle, fields: c_uint) -> bool {
        let previous = self.current();
        if fields & ORIGIN == 0 {
            rect.x = previous.x;
            rect.y = previous.y;
        }
        if fields & SIZE == 0 {
            rect.width = previous.width;
            rect.height = previous.height;
        }
        if rect == previous {
            return false;
        }
        self.rect.set(rect);
        true
    }
}

/// SAFETY: GObject initialization provides uniquely writable aligned storage.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_buffer_geometry_init(state: *mut BufferGeometry) {
    // SAFETY: The caller provides uninitialized storage.
    unsafe { state.write(BufferGeometry::new()) };
}

/// SAFETY: GObject finalization uniquely owns the initialized storage.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_buffer_geometry_finalize(state: *mut BufferGeometry) {
    // SAFETY: No foreign call or borrow can outlive the window.
    unsafe { state.drop_in_place() };
}

/// SAFETY: The caller supplies live state on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_buffer_geometry_read(state: *const BufferGeometry) -> Rectangle {
    // SAFETY: The owner stays live through the synchronous value copy.
    unsafe { &*state }.current()
}

/// SAFETY: The caller supplies live state on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_buffer_geometry_update(
    state: *const BufferGeometry,
    rect: Rectangle,
    fields: c_uint,
) -> c_int {
    // SAFETY: This synchronous mutation cannot run native effects.
    c_int::from(unsafe { &*state }.update(rect, fields))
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
    fn size_and_origin_updates_keep_the_other_live_fields() {
        let state = BufferGeometry::new();
        assert_eq!(state.current(), Rectangle::default());

        let initial = rect(110, 200, 320, 220);
        assert!(state.update(initial, ORIGIN | SIZE));

        assert!(state.update(rect(-40, -60, 381, 241), SIZE));
        assert_eq!(state.current(), rect(110, 200, 381, 241));

        // A position update derived earlier preserves newly committed dimensions.
        assert!(state.update(rect(50, -20, 320, 220), ORIGIN));
        assert_eq!(state.current(), rect(50, -20, 381, 241));
        assert!(!state.update(rect(50, -20, i32::MAX, 0), ORIGIN));
        assert_eq!(state.current(), rect(50, -20, 381, 241));
    }

    #[test]
    fn backend_replacements_and_reader_snapshots_are_independent() {
        let state = BufferGeometry::new();
        state.update(rect(-141, 13, 599, 271), ORIGIN | SIZE);
        let snapshot = state.current();

        let reframed = rect(11, -244, 101, 500);
        assert!(state.update(reframed, ORIGIN | SIZE));
        assert!(!state.update(reframed, ORIGIN | SIZE));
        assert_eq!(state.current(), reframed);
        assert_eq!(snapshot, rect(-141, 13, 599, 271));
    }
}
