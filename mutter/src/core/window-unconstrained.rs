// SPDX-License-Identifier: GPL-2.0-or-later
// Geometry stored in Mutter 51.1 MetaWindow. The upstream notices remain in window.c.

use super::move_rect_between_rects;
use crate::geometry::Rectangle;
use core::cell::Cell;
use core::ffi::c_int;
use core::mem::{align_of, size_of};

#[derive(Clone, Copy, Default)]
struct Snapshot {
    rect: Rectangle,
    positioned: bool,
}

/// The window's requested rectangle before constraints, in stage coordinates.
struct UnconstrainedGeometry {
    snapshot: Cell<Snapshot>,
}

const _: () = {
    assert!(size_of::<UnconstrainedGeometry>() <= size_of::<[c_int; 5]>());
    assert!(align_of::<UnconstrainedGeometry>() <= align_of::<[c_int; 5]>());
};

impl UnconstrainedGeometry {
    fn new() -> Self {
        Self {
            snapshot: Cell::new(Snapshot::default()),
        }
    }

    fn current(&self) -> Snapshot {
        self.snapshot.get()
    }

    fn update(&self, rect: Rectangle) {
        self.snapshot.set(Snapshot {
            rect,
            ..self.current()
        });
    }

    fn publish(&self, rect: Rectangle) {
        self.snapshot.set(Snapshot {
            rect,
            positioned: true,
        });
    }

    fn relocate(&self, old_area: Option<Rectangle>, new_area: Rectangle) -> Rectangle {
        let rect = move_rect_between_rects(self.current().rect, old_area, new_area);
        self.update(rect);
        rect
    }
}

/// SAFETY: GObject initialization provides uniquely writable aligned storage.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_unconstrained_init(state: *mut UnconstrainedGeometry) {
    // SAFETY: The caller provides uninitialized storage for this object.
    unsafe { state.write(UnconstrainedGeometry::new()) };
}

/// SAFETY: GObject finalization uniquely owns the initialized storage.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_unconstrained_finalize(state: *mut UnconstrainedGeometry) {
    // SAFETY: No foreign call or borrow can outlive the window.
    unsafe { state.drop_in_place() };
}

/// SAFETY: The caller supplies live state on the compositor thread and a
/// writable rectangle outside that state.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_unconstrained_read(
    state: *const UnconstrainedGeometry,
    rect: *mut Rectangle,
) -> c_int {
    // SAFETY: The owner stays live through the synchronous value copy.
    let snapshot = unsafe { &*state }.current();
    // SAFETY: The copied rectangle is written into the separate result.
    unsafe { rect.write(snapshot.rect) };
    c_int::from(snapshot.positioned)
}

/// SAFETY: The caller supplies live state on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_unconstrained_update(
    state: *const UnconstrainedGeometry,
    rect: Rectangle,
) {
    // SAFETY: No native effect runs while replacing the rectangle.
    unsafe { &*state }.update(rect);
}

/// SAFETY: The caller supplies live state on the compositor thread and
/// has validated the current move/resize operation before this publication.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_unconstrained_publish(
    state: *const UnconstrainedGeometry,
    rect: Rectangle,
) {
    // SAFETY: Write the rectangle and its validity together without callbacks.
    unsafe { &*state }.publish(rect);
}

/// SAFETY: State is live on the compositor thread. The area rectangles are
/// readable for this call and the old area may be null.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_unconstrained_relocate(
    state: *const UnconstrainedGeometry,
    old_area: *const Rectangle,
    new_area: *const Rectangle,
) -> Rectangle {
    // SAFETY: Copy both areas before changing the owned rectangle.
    let (from, to) = unsafe { (old_area.as_ref().copied(), new_area.read()) };
    // SAFETY: This synchronous mutation does not run other effects.
    unsafe { &*state }.relocate(from, to)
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
    fn only_a_geometry_publication_marks_the_rectangle_positioned() {
        let state = UnconstrainedGeometry::new();
        assert_eq!(state.current().rect, Rectangle::default());
        assert!(!state.current().positioned);

        let initial = rect(11, 12, 150, 100);
        state.update(initial);
        assert_eq!(state.current().rect, initial);
        assert!(!state.current().positioned);
        let invalid = state.relocate(None, rect(700, 55, 300, 240));
        assert_eq!(invalid, rect(700, 55, 150, 100));
        assert!(!state.current().positioned);

        let placed = rect(710, 60, 200, 125);
        state.publish(placed);
        assert_eq!(state.current().rect, placed);
        assert!(state.current().positioned);

        state.update(rect(placed.x, placed.y, 250, 156));
        assert_eq!(state.current().rect, rect(710, 60, 250, 156));
        assert!(state.current().positioned);

        let valid = state.relocate(None, rect(-300, -20, 600, 480));
        assert_eq!(valid, rect(-300, -20, 250, 156));
        assert!(state.current().positioned);
    }

    #[test]
    fn prior_snapshots_are_independent_of_later_updates() {
        let state = UnconstrainedGeometry::new();
        let initial = rect(-40, 100, -1, 0);
        state.update(initial);
        let during_initial_placement = state.current();

        let placed = rect(i32::MIN, i32::MAX, i32::MAX, 1);
        state.publish(placed);
        let before_monitor_change = state.current();
        state.update(Rectangle::default());

        assert_eq!(during_initial_placement.rect, initial);
        assert!(!during_initial_placement.positioned);
        assert_eq!(before_monitor_change.rect, placed);
        assert!(before_monitor_change.positioned);
        assert!(state.current().positioned);
    }
}
