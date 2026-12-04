// SPDX-License-Identifier: GPL-2.0-or-later
// Port of the move/resize frame geometry from Mutter 51.1.
// The upstream notices remain in window.c.

use crate::constraint_geometry::resize_with_gravity;
use crate::geometry::Rectangle;
use core::ffi::{c_int, c_uint};

pub(super) const USER_ACTION: c_uint = 1 << 1;
pub(super) const MOVE_ACTION: c_uint = 1 << 2;
pub(super) const RESIZE_ACTION: c_uint = 1 << 3;
const FORCE_UPDATE_MONITOR: c_uint = 1 << 10;

const MOVED: c_uint = 1 << 0;
const RESIZED: c_uint = 1 << 1;
const STATE_CHANGED: c_uint = 1 << 3;
pub(super) const UPDATE_UNCONSTRAINED: c_uint = 1 << 4;

pub(super) const PUBLISH_POSITION: c_uint = 1 << 0;
pub(super) const PUBLISH_SIZE: c_uint = 1 << 1;
pub(super) const SAVE_UNCONSTRAINED: c_uint = 1 << 2;
pub(super) const SYNC_COMPOSITOR: c_uint = 1 << 3;

// The caller validates that the protocol request has an action. With no
// move/resize flags, the Wayland buffer ack keeps the existing geometry.
pub(super) fn prepare_move_resize(
    existing: Rectangle,
    requested: Rectangle,
    flags: c_uint,
    gravity: c_uint,
) -> Rectangle {
    let moving = flags & MOVE_ACTION != 0;
    let resizing = flags & RESIZE_ACTION != 0;
    match (moving, resizing) {
        (true, true) => requested,
        (false, true) => resize_with_gravity(existing, gravity, requested.width, requested.height),
        (true, false) => Rectangle {
            x: requested.x,
            y: requested.y,
            ..existing
        },
        (false, false) => existing,
    }
}

// Preserve the placement position before the idle resize. An unplaced frame
// with nonempty geometry may otherwise need to move to the monitor selected by
// the constraints. The caller checks the current floating state first.
pub(super) fn move_resize_placement(
    unconstrained: &mut Rectangle,
    constrained: Rectangle,
    did_placement: bool,
    placed: bool,
) -> bool {
    if did_placement {
        unconstrained.x = constrained.x;
        unconstrained.y = constrained.y;
        false
    } else {
        !placed && unconstrained.width != 0 && unconstrained.height != 0
    }
}

// Derive the effects from a protocol response. Position is emitted before size.
// The caller checks whether the window is still managed before each effect and
// whether it is known to the compositor before synchronizing its geometry.
pub(super) fn move_resize_publication(result: c_uint, did_placement: bool) -> c_uint {
    let mut effects = 0;
    if result & MOVED != 0 {
        effects |= PUBLISH_POSITION;
    }
    if result & RESIZED != 0 {
        effects |= PUBLISH_SIZE;
    }
    if did_placement || result & UPDATE_UNCONSTRAINED != 0 {
        effects |= SAVE_UNCONSTRAINED;
    }
    if did_placement || result & (MOVED | RESIZED | STATE_CHANGED) != 0 {
        effects |= SYNC_COMPOSITOR;
    }
    effects
}

pub(super) fn move_resize_monitor_flags(flags: c_uint) -> c_uint {
    const USER_OP: c_uint = 1 << 0;
    const FORCE: c_uint = 1 << 1;
    let mut monitor_flags = 0;
    if flags & USER_ACTION != 0 {
        monitor_flags |= USER_OP;
    }
    if flags & FORCE_UPDATE_MONITOR != 0 {
        monitor_flags |= FORCE;
    }
    monitor_flags
}

fn move_contained_axis(
    origin: c_int,
    size: c_int,
    old: (c_int, c_int),
    new: (c_int, c_int),
) -> c_int {
    let numerator = i64::from(origin) - i64::from(old.0);
    let denominator = i64::from(old.1) - i64::from(size);
    let relative = numerator as f32 / denominator as f32;
    (new.0 as f32 + relative * (i64::from(new.1) - i64::from(size)) as f32) as c_int
}

fn move_center_axis(origin: c_int, size: c_int, old: (c_int, c_int), new: (c_int, c_int)) -> c_int {
    let numerator = i64::from(origin) - i64::from(old.0) + i64::from(size / 2);
    let relative = if numerator == 0 && old.1 == 0 {
        // A center on a zero-length axis has no relative position. Align it
        // to the center of the destination instead of converting NaN to int.
        0.5
    } else {
        (numerator as f32 / old.1 as f32).clamp(f32::EPSILON, 1.0 - f32::EPSILON)
    };
    let start = i64::from(new.0) - i64::from(size / 2);
    (start as f32 + relative * new.1 as f32) as c_int
}

pub(super) fn move_rect_between_rects(
    rect: Rectangle,
    old_area: Option<Rectangle>,
    new_area: Rectangle,
) -> Rectangle {
    let Some(old_area) = old_area else {
        return Rectangle {
            x: new_area.x,
            y: new_area.y,
            ..rect
        };
    };

    // Use float precision for the original proportional placement. The
    // contained case preserves the top-left offset in the available space.
    let move_axis = if old_area.contains(rect)
        && old_area.width > rect.width
        && old_area.height > rect.height
        && new_area.width >= rect.width
        && new_area.height >= rect.height
    {
        move_contained_axis
    } else {
        move_center_axis
    };
    Rectangle {
        x: move_axis(
            rect.x,
            rect.width,
            (old_area.x, old_area.width),
            (new_area.x, new_area.width),
        ),
        y: move_axis(
            rect.y,
            rect.height,
            (old_area.y, old_area.height),
            (new_area.y, new_area.height),
        ),
        ..rect
    }
}

/// # Safety
///
/// The caller supplies live rectangles for the move. The old area may be
/// null. All inputs are copied before writing the candidate.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_move_rect_between_rects(
    rect: *mut Rectangle,
    old_area: *const Rectangle,
    new_area: *const Rectangle,
) {
    // SAFETY: The live pointers are readable. The old area is optional.
    let (frame, from, to) = unsafe { (rect.read(), old_area.as_ref().copied(), new_area.read()) };
    let moved = move_rect_between_rects(frame, from, to);
    // SAFETY: The input copies are complete and rect is writable.
    unsafe { rect.write(moved) };
}
