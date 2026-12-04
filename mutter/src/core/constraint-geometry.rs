// SPDX-License-Identifier: GPL-2.0-or-later
// Port of gravity, region and anchored geometry from Mutter 51.1.
// The upstream notices remain in boxes.c and place.c.

use crate::geometry::Rectangle;
use core::ffi::{c_int, c_uint};

const FIXED_X: c_uint = 1 << 0;
const FIXED_Y: c_uint = 1 << 1;
const TOP: c_uint = 1 << 0;
const BOTTOM: c_uint = 1 << 1;
const LEFT: c_uint = 1 << 2;
const RIGHT: c_uint = 1 << 3;

fn narrow(value: i64) -> c_int {
    value.clamp(i64::from(c_int::MIN), i64::from(c_int::MAX)) as c_int
}

fn centered_resize(origin: c_int, old_size: c_int, new_size: c_int) -> (c_int, c_int) {
    let old_size = i64::from(old_size);
    let new_size = i64::from(new_size);
    // Keep the old parity to prevent repeated resizes from drifting.
    let new_size = new_size - (old_size - new_size) % 2;
    (
        narrow(i64::from(origin) + (old_size - new_size) / 2),
        narrow(new_size),
    )
}

/// # Safety
///
/// The caller provides a readable rectangle and a writable result. They may
/// be the same rectangle.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_rectangle_resize_with_gravity(
    old: *const Rectangle,
    result: *mut Rectangle,
    gravity: c_uint,
    width: c_int,
    height: c_int,
) {
    // SAFETY: The caller guarantees the complete rectangle is readable.
    let old = unsafe { old.read() };
    let (x, width) = match gravity {
        2 | 5 | 8 => centered_resize(old.x, old.width, width),
        3 | 6 | 9 => (narrow(old.right() - i64::from(width)), width),
        _ => (old.x, width),
    };
    let (y, height) = match gravity {
        4..=6 => centered_resize(old.y, old.height, height),
        7..=9 => (narrow(old.bottom() - i64::from(height)), height),
        _ => (old.y, height),
    };
    // SAFETY: The input copy is complete and the destination is writable.
    unsafe {
        result.write(Rectangle {
            x,
            y,
            width,
            height,
        })
    };
}

fn anchored_coordinate(
    position: c_int,
    anchor_size: c_int,
    window_size: c_int,
    offset: c_int,
    anchor: c_uint,
    gravity: c_uint,
    edges: (c_uint, c_uint),
) -> c_int {
    let (leading, trailing) = edges;
    let anchor_offset = if anchor & leading != 0 {
        0
    } else if anchor & trailing != 0 {
        anchor_size
    } else {
        anchor_size / 2
    };
    let gravity_offset = if gravity & leading != 0 {
        window_size
    } else if gravity & trailing != 0 {
        0
    } else {
        window_size / 2
    };
    narrow(
        i64::from(position) + i64::from(anchor_offset) - i64::from(gravity_offset)
            + i64::from(offset),
    )
}

/// # Safety
///
/// The anchor rectangle is readable. Both coordinate outputs are writable.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_anchored_position(
    rect: *const Rectangle,
    anchor: c_uint,
    gravity: c_uint,
    width: c_int,
    height: c_int,
    offset_x: c_int,
    offset_y: c_int,
    x: *mut c_int,
    y: *mut c_int,
) {
    // SAFETY: Read the anchor before any potentially aliasing write.
    let rect = unsafe { rect.read() };
    let rel_x = anchored_coordinate(
        rect.x,
        rect.width,
        width,
        offset_x,
        anchor,
        gravity,
        (LEFT, RIGHT),
    );
    let rel_y = anchored_coordinate(
        rect.y,
        rect.height,
        height,
        offset_y,
        anchor,
        gravity,
        (TOP, BOTTOM),
    );
    // SAFETY: Both outputs are writable and no input pointer is used here.
    unsafe {
        x.write(rel_x);
        y.write(rel_y);
    }
}

#[repr(C)]
struct RegionNode {
    rectangle: *const Rectangle,
    next: *const RegionNode,
    previous: *const RegionNode,
}

/// # Safety
///
/// The pointer must be null or a valid GList of rectangle pointers. The C
/// caller keeps all nodes and rectangles valid and stable for traversal. The
/// iterator copies the entries and never calls back into the compositor.
unsafe fn region_rectangles(mut node: *const RegionNode) -> impl Iterator<Item = Rectangle> {
    core::iter::from_fn(move || {
        // SAFETY: Each nonnull node and its rectangle are readable. The
        // iterator keeps only the pointer to the next node between calls.
        unsafe {
            let entry = node.as_ref()?;
            node = entry.next;
            Some(entry.rectangle.read())
        }
    })
}

fn fits_dimensions(span: Rectangle, rect: Rectangle) -> bool {
    span.width >= rect.width && span.height >= rect.height
}

fn fits_on_fixed_axes(span: Rectangle, rect: Rectangle, fixed: c_uint) -> bool {
    (fixed & FIXED_X == 0 || (span.x <= rect.x && span.right() >= rect.right()))
        && (fixed & FIXED_Y == 0 || (span.y <= rect.y && span.bottom() >= rect.bottom()))
}

fn potential_overlap(span: Rectangle, rect: Rectangle) -> i64 {
    i64::from(span.width.min(rect.width)) * i64::from(span.height.min(rect.height))
}

fn boundary_distance(span: Rectangle, rect: Rectangle) -> i64 {
    (i64::from(span.x) - i64::from(rect.x)).max(0)
        + (rect.right() - span.right()).max(0)
        + (i64::from(span.y) - i64::from(rect.y)).max(0)
        + (rect.bottom() - span.bottom()).max(0)
}

fn intersection_area(span: Rectangle, rect: Rectangle) -> i64 {
    let width = span.right().min(rect.right()) - i64::from(span.x.max(rect.x));
    let height = span.bottom().min(rect.bottom()) - i64::from(span.y.max(rect.y));
    width.max(0) * height.max(0)
}

/// # Safety
///
/// The GList and the candidate rectangle are readable throughout the call.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_region_could_fit(
    region: *const RegionNode,
    rect: *const Rectangle,
) -> c_int {
    // SAFETY: Both the list and the candidate follow the function contract.
    let (mut spans, rect) = unsafe { (region_rectangles(region), rect.read()) };
    c_int::from(spans.any(|span| fits_dimensions(span, rect)))
}

/// # Safety
///
/// The GList and the candidate rectangle are readable throughout the call.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_region_contains(
    region: *const RegionNode,
    rect: *const Rectangle,
) -> c_int {
    // SAFETY: Both the list and the candidate follow the function contract.
    let (mut spans, rect) = unsafe { (region_rectangles(region), rect.read()) };
    c_int::from(spans.any(|span| span.contains(rect)))
}

/// # Safety
///
/// The GList and the candidate rectangle are readable throughout the call.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_region_overlaps(
    region: *const RegionNode,
    rect: *const Rectangle,
) -> c_int {
    // SAFETY: Both the list and the candidate follow the function contract.
    let (mut spans, rect) = unsafe { (region_rectangles(region), rect.read()) };
    c_int::from(spans.any(|span| span.overlaps(rect)))
}

/// # Safety
///
/// The GList, candidate and minimum rectangles are readable through
/// traversal. The result is writable. It may alias a rectangle read earlier.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_region_clamp(
    region: *const RegionNode,
    fixed: c_uint,
    rect: *const Rectangle,
    minimum: *const Rectangle,
    result: *mut Rectangle,
) -> c_int {
    // SAFETY: Both rectangles are initialized and the list is stable.
    let (spans, mut rect, minimum) =
        unsafe { (region_rectangles(region), rect.read(), minimum.read()) };
    let mut best = None;
    let mut best_overlap = 0;
    for span in spans {
        if !fits_on_fixed_axes(span, rect, fixed) || !fits_dimensions(span, minimum) {
            continue;
        }
        let overlap = potential_overlap(span, rect);
        // Keep the first span when their scores match.
        if overlap > best_overlap {
            best = Some(span);
            best_overlap = overlap;
        }
    }
    if let Some(span) = best {
        rect.width = rect.width.min(span.width);
        rect.height = rect.height.min(span.height);
    } else {
        if fixed & FIXED_X == 0 {
            rect.width = minimum.width;
        }
        if fixed & FIXED_Y == 0 {
            rect.height = minimum.height;
        }
    }
    // SAFETY: Traversal and input copies are complete. Write the result.
    unsafe { result.write(rect) };
    c_int::from(best.is_some())
}

/// # Safety
///
/// The GList and rectangle are readable through traversal. The candidate
/// rectangle is writable and may alias one of the list elements.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_region_clip(
    region: *const RegionNode,
    fixed: c_uint,
    rect: *mut Rectangle,
) -> c_int {
    // SAFETY: Copy the candidate before visiting the stable list.
    let (spans, mut clipped) = unsafe { (region_rectangles(region), rect.read()) };
    let mut best = None;
    let mut best_overlap = 0;
    for span in spans {
        if !fits_on_fixed_axes(span, clipped, fixed) {
            continue;
        }
        let overlap = intersection_area(span, clipped);
        if overlap > best_overlap {
            best = Some(span);
            best_overlap = overlap;
        }
    }
    let Some(span) = best else {
        return 0;
    };
    if fixed & FIXED_X == 0 {
        let x = clipped.x.max(span.x);
        clipped.width = narrow(clipped.right().min(span.right()) - i64::from(x));
        clipped.x = x;
    }
    if fixed & FIXED_Y == 0 {
        let y = clipped.y.max(span.y);
        clipped.height = narrow(clipped.bottom().min(span.bottom()) - i64::from(y));
        clipped.y = y;
    }
    // SAFETY: Span reads are complete and the candidate is writable.
    unsafe { rect.write(clipped) };
    1
}

/// # Safety
///
/// The GList and rectangle are readable through traversal. The candidate
/// rectangle is writable and may alias one of the list elements.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_region_shove(
    region: *const RegionNode,
    fixed: c_uint,
    rect: *mut Rectangle,
) -> c_int {
    // SAFETY: Copy the candidate before visiting the stable list.
    let (spans, mut moved) = unsafe { (region_rectangles(region), rect.read()) };
    let mut best = None;
    let mut best_overlap = 0;
    let mut shortest_distance = i64::from(c_int::MAX);
    for span in spans {
        if !fits_on_fixed_axes(span, moved, fixed) {
            continue;
        }
        let overlap = potential_overlap(span, moved);
        let distance = boundary_distance(span, moved);
        if overlap > best_overlap || (overlap == best_overlap && distance < shortest_distance) {
            best = Some(span);
            best_overlap = overlap;
            shortest_distance = distance;
        }
    }
    let Some(span) = best else {
        return 0;
    };
    // Apply the leading and then the trailing edge, also for an oversized
    // window whose trailing edge must win when both cannot be satisfied.
    if fixed & FIXED_X == 0 {
        moved.x = moved.x.max(span.x);
        moved.x = narrow(i64::from(moved.x).min(span.right() - i64::from(moved.width)));
    }
    if fixed & FIXED_Y == 0 {
        moved.y = moved.y.max(span.y);
        moved.y = narrow(i64::from(moved.y).min(span.bottom() - i64::from(moved.height)));
    }
    // SAFETY: Span reads are complete and the candidate is writable.
    unsafe { rect.write(moved) };
    1
}

/// # Safety
///
/// The region, minimum rectangle and writable current rectangle stay live on
/// the compositor thread. The warning callback may log synchronously. The
/// caller keeps the region stable through those diagnostics and no Rust
/// references to the C storage cross the call.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_constrain_to_region(
    region: *const RegionNode,
    fixed: c_uint,
    action: c_uint,
    user_action: c_int,
    check_only: c_int,
    minimum: *const Rectangle,
    current: *mut Rectangle,
    warn: extern "C" fn(c_uint),
) -> c_int {
    const MOVE: c_uint = 0;
    const RESIZE: c_uint = 1;
    const CLAMP_WARNING: c_uint = 0;
    const CLIP_WARNING: c_uint = 1;
    const SHOVE_WARNING: c_uint = 2;

    // SAFETY: Both rectangles are live throughout this call.
    let mut smallest = unsafe { current.read() };
    if action != MOVE {
        // SAFETY: Copy the dimensions supplied by the existing C size hints.
        let minimum = unsafe { minimum.read() };
        if fixed & FIXED_X == 0 {
            smallest.width = minimum.width;
        }
        if fixed & FIXED_Y == 0 {
            smallest.height = minimum.height;
        }
    }

    // SAFETY: The spanning rectangles and both candidates are readable.
    let (fits, satisfied) = unsafe {
        (
            gr8_region_could_fit(region, &smallest),
            gr8_region_contains(region, current),
        )
    };
    if fits == 0 || satisfied != 0 || check_only != 0 {
        return satisfied;
    }

    if action != MOVE {
        let mut clamped = Rectangle::default();
        // SAFETY: The current rect and minimum are readable. The result is
        // local so a diagnostic runs before the live dimensions change.
        let fitted = unsafe { gr8_region_clamp(region, fixed, current, minimum, &mut clamped) };
        if fitted == 0 {
            warn(CLAMP_WARNING);
        }
        // SAFETY: The caller keeps current alive through the diagnostic. Just
        // as in C, only the affected dimensions get overwritten.
        unsafe {
            if fitted != 0 || fixed & FIXED_X == 0 {
                (&raw mut (*current).width).write(clamped.width);
            }
            if fitted != 0 || fixed & FIXED_Y == 0 {
                (&raw mut (*current).height).write(clamped.height);
            }
        }
    }

    if user_action != 0 && action == RESIZE {
        // SAFETY: The list is stable and current is still readable/writable.
        if unsafe { gr8_region_clip(region, fixed, current) } == 0 {
            warn(CLIP_WARNING);
        }
    } else {
        // SAFETY: The list is stable and current is still readable/writable.
        if unsafe { gr8_region_shove(region, fixed, current) } == 0 {
            warn(SHOVE_WARNING);
        }
    }
    1
}

/// # Safety
///
/// The caller supplies live parent geometry and readable/writable child
/// geometry. A result of -1 means the positioned child still needs the
/// screen-region constraint. Zero and one are the original check results.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_center_modal(
    parent: *const Rectangle,
    child: *mut Rectangle,
    check_only: c_int,
) -> c_int {
    // SAFETY: Both rectangles are readable and copied before a write.
    let (parent, mut positioned) = unsafe { (parent.read(), child.read()) };
    let x = narrow(i64::from(parent.x) + i64::from(parent.width / 2 - positioned.width / 2));
    let y = narrow(i64::from(parent.y) + i64::from(parent.height / 2 - positioned.height / 2));
    let satisfied = x == positioned.x && y == positioned.y;
    if check_only != 0 || satisfied {
        return c_int::from(satisfied);
    }

    positioned.x = x;
    positioned.y = y;
    // SAFETY: The child is writable and no pointers to it are retained.
    unsafe { child.write(positioned) };
    -1
}
