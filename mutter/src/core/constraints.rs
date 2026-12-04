// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2002, 2003 Red Hat, Inc.
// Copyright (C) 2003, 2004 Rob Adams
// Copyright (C) 2005, 2006 Elijah Newren
//
// Port of constraint solving and scalar geometry in Mutter 51.1.

use crate::geometry::Rectangle;
use crate::window_mode::is_tiled_side_by_side;
use core::{
    ffi::{c_char, c_int, c_uint, c_void},
    slice,
};

type ConstraintFn = unsafe extern "C" fn(*mut c_void, *mut c_void, c_uint, c_int) -> c_int;
type ValidateConstraint = unsafe extern "C" fn(*mut c_void, *mut c_void) -> c_int;
type ConstraintLog = unsafe extern "C" fn(*mut c_void, *mut c_void, *const c_char, c_int);

#[repr(C)]
struct Constraint {
    apply: ConstraintFn,
    name: *const c_char,
}

/// # Safety
///
/// The immutable table contains `count` valid constraints with live names.
/// The caller keeps the window and constraint info alive throughout this
/// synchronous call, including callbacks. Each function accepts the live
/// objects and the given priority range. Rust does not borrow their fields.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_solve_constraints(
    window: *mut c_void,
    info: *mut c_void,
    table: *const Constraint,
    count: usize,
    minimum: c_uint,
    maximum: c_uint,
    log: ConstraintLog,
    validate: Option<ValidateConstraint>,
) -> c_int {
    // SAFETY: The caller provides a non-null, aligned immutable table
    // whose count fits a slice. It is separate from the mutable C objects.
    let constraints = unsafe { slice::from_raw_parts(table, count) };
    let pass = |priority, check_only: bool| {
        let mut satisfied = true;
        for constraint in constraints {
            if satisfied {
                // SAFETY: The table accepts the live opaque objects.
                satisfied =
                    unsafe { (constraint.apply)(window, info, priority, check_only.into()) != 0 };
                // SAFETY: If provided, this validator reads the same live
                // objects and stops the pass before any stale state is used.
                if validate.is_some_and(|check| unsafe { check(window, info) == 0 }) {
                    return None;
                }
            }
            if !check_only || !satisfied {
                // SAFETY: The caller provides a matching logger and live
                // names. The apply pass logs even constraints it skipped.
                unsafe { log(window, info, constraint.name, check_only.into()) };
            }
            if check_only && !satisfied {
                return Some(false);
            }
        }
        Some(true)
    };

    for priority in minimum..=maximum {
        if pass(priority, false).is_none() {
            return 0;
        }
        match pass(priority, true) {
            Some(true) => break,
            Some(false) => continue,
            None => return 0,
        }
    }
    1
}

#[repr(C)]
#[derive(Clone, Copy)]
struct ModeConstraint {
    kind: c_uint,
    priority: c_uint,
    threshold: c_uint,
    max_flags: c_uint,
    tile_mode: c_uint,
    fullscreen: c_int,
    x11: c_int,
}

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
enum TargetSource {
    Tile = 0,
    WorkArea = 1,
    HorizontalStruts = 2,
    VerticalStruts = 3,
    Monitor = 4,
    BoundedMonitor = 5,
}

#[repr(C)]
#[derive(Default)]
struct ModeTarget {
    rect: Rectangle,
    min: Rectangle,
    max: Rectangle,
}

type ResolveTarget = unsafe extern "C" fn(*mut c_void, *mut c_void, c_uint, *mut ModeTarget);

/// # Safety
///
/// The request is initialized and readable. The current rectangle is
/// readable and writable through the call. The resolver accepts the live
/// window and constraint info, and writes the requested target and bounds
/// without retaining any pointer. Rust borrows none of the C objects.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_constrain_window_mode(
    window: *mut c_void,
    info: *mut c_void,
    current: *mut Rectangle,
    request: *const ModeConstraint,
    check_only: c_int,
    resolve: ResolveTarget,
) -> c_int {
    const MAXIMIZE: c_uint = 0;
    const TILE: c_uint = 1;
    const FULLSCREEN: c_uint = 2;
    const BOTH_AXES: c_uint = 3;
    const TILE_MAXIMIZED: c_uint = 3;

    // SAFETY: The caller guarantees a complete readable request. It can
    // be copied before interacting with live window state.
    let rule = unsafe { request.read() };
    if rule.priority > rule.threshold {
        return 1;
    }
    let tiled = is_tiled_side_by_side(rule.max_flags, rule.tile_mode);
    let (source, axes) = match rule.kind {
        MAXIMIZE if rule.max_flags != 0 && !tiled => {
            let source = if rule.max_flags == BOTH_AXES {
                if rule.tile_mode == TILE_MAXIMIZED {
                    TargetSource::Tile
                } else {
                    TargetSource::WorkArea
                }
            } else if rule.max_flags & 1 != 0 {
                TargetSource::HorizontalStruts
            } else {
                TargetSource::VerticalStruts
            };
            (source, rule.max_flags)
        }
        TILE if tiled => (TargetSource::Tile, BOTH_AXES),
        FULLSCREEN if rule.fullscreen != 0 => {
            let source = if rule.x11 != 0 {
                TargetSource::BoundedMonitor
            } else {
                TargetSource::Monitor
            };
            (source, BOTH_AXES)
        }
        _ => return 1,
    };

    let mut target = ModeTarget::default();
    // SAFETY: The caller supplies live C objects and a resolver that writes
    // the requested target through the local output.
    unsafe { resolve(window, info, source as c_uint, &mut target) };

    let [horizontal, vertical] = maximized_axes(axes);
    if source != TargetSource::Monitor
        && ((horizontal && target.rect.width < target.min.width)
            || (vertical && target.rect.height < target.min.height))
    {
        return 1;
    }
    if source == TargetSource::BoundedMonitor
        && (target.rect.width > target.max.width || target.rect.height > target.max.height)
    {
        return 1;
    }

    // SAFETY: Read the current geometry after the target is resolved.
    let before = unsafe { current.read() };
    let mut after = before;
    if horizontal {
        after.x = target.rect.x;
        after.width = target.rect.width;
    }
    if vertical {
        after.y = target.rect.y;
        after.height = target.rect.height;
    }
    if check_only != 0 {
        return c_int::from(before == after);
    }
    if before != after {
        // SAFETY: The caller grants writable current geometry during this call.
        unsafe { current.write(after) };
    }
    1
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
struct Size {
    width: c_int,
    height: c_int,
}

impl Size {
    const fn new(width: c_int, height: c_int) -> Self {
        Self { width, height }
    }
}

#[derive(Clone, Copy)]
struct IncrementHints {
    base: Size,
    step: Size,
    min: Size,
    maximized: [bool; 2],
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ResizeAxis {
    Horizontal,
    Vertical,
    Both,
}

// GLib tests the upper bound first. This also preserves its behavior for
// inconsistent bounds and avoids the preconditions of Rust's float clamp.
fn clamp_like_glib<T: Copy + PartialOrd>(value: T, low: T, high: T) -> T {
    if value > high {
        high
    } else if value < low {
        low
    } else {
        value
    }
}

fn size_limits(current: Size, min: Size, mut max: Size, maximized: [bool; 2]) -> Option<Size> {
    if maximized[0] {
        max.width = max.width.max(current.width);
    }
    if maximized[1] {
        max.height = max.height.max(current.height);
    }
    if current.width >= min.width
        && current.height >= min.height
        && current.width <= max.width
        && current.height <= max.height
    {
        return None;
    }
    Some(Size::new(
        clamp_like_glib(current.width, min.width, max.width),
        clamp_like_glib(current.height, min.height, max.height),
    ))
}

fn size_increments(current: Size, hints: IncrementHints) -> Option<Size> {
    let extra = |size, base, step, maximized: bool| {
        if maximized {
            0
        } else {
            (i64::from(size) - i64::from(base))
                .checked_rem(i64::from(step))
                .unwrap_or(0)
        }
    };
    let extra_width = extra(
        current.width,
        hints.base.width,
        hints.step.width,
        hints.maximized[0],
    );
    let extra_height = extra(
        current.height,
        hints.base.height,
        hints.step.height,
        hints.maximized[1],
    );
    if extra_width == 0 && extra_height == 0 {
        return None;
    }
    let fit = |size, extra, min, step| {
        let adjusted: i64 = i64::from(size) - extra;
        if adjusted >= i64::from(min) || step == 0 {
            return c_int::try_from(adjusted).ok();
        }
        let step = i64::from(step);
        c_int::try_from(adjusted + ((i64::from(min) - adjusted) / step + 1) * step).ok()
    };
    Some(Size::new(
        fit(
            current.width,
            extra_width,
            hints.min.width,
            hints.step.width,
        )?,
        fit(
            current.height,
            extra_height,
            hints.min.height,
            hints.step.height,
        )?,
    ))
}

fn aspect_ratio(current: Size, min: f64, max: f64, axis: ResizeAxis) -> Option<Size> {
    let (width, height) = (f64::from(current.width), f64::from(current.height));
    let fudge = if axis == ResizeAxis::Both { 1.0 } else { 2.0 };
    if min > max || (width - height * min > -min * fudge && width - height * max < max * fudge) {
        return None;
    }

    let alt_width = || clamp_like_glib(width, height * min, height * max);
    let alt_height = || clamp_like_glib(height, width / max, width / min);
    let (new_width, new_height) = match axis {
        ResizeAxis::Horizontal => (width, alt_height()),
        ResizeAxis::Vertical => (alt_width(), height),
        ResizeAxis::Both => {
            // Same operation order as meta_rectangle_find_linepoint_closest_to_point.
            let (x1, y1) = (alt_width(), height);
            let (x2, y2) = (width, alt_height());
            let (dx, dy) = (x2 - x1, y2 - y1);
            let den = dx * dx + dy * dy;
            if den == 0.0 {
                return None;
            }
            (
                (height * dx * dy + width * dx * dx + y2 * x1 * dy - y1 * x2 * dy) / den,
                (width * dx * dy + height * dy * dy + x2 * y1 * dx - x1 * y2 * dx) / den,
            )
        }
    };
    if !new_width.is_finite() || !new_height.is_finite() {
        return None;
    }
    Some(Size::new(new_width as c_int, new_height as c_int))
}

fn visibility_margin(size: c_int) -> (c_int, c_int) {
    let visible = (size / 4).clamp(10, 75);
    (visible, size.saturating_sub(visible).max(0))
}

// Bit positions match the C resize snapshot.
fn maximized_axes(mask: c_uint) -> [bool; 2] {
    [mask & 1 != 0, mask & 2 != 0]
}

// Each size wrapper returns GLib TRUE when it proposes a replacement size.
// The caller can discard that size for a constraint satisfaction check.
//
// SAFETY: The caller must pass an aligned, writable output Size.
unsafe fn write_adjustment(next: Option<Size>, output: *mut Size) -> c_int {
    let Some(next) = next else {
        return 0;
    };
    // SAFETY: Each C wrapper receives an aligned, writable output Size.
    unsafe { output.write(next) };
    1
}

/// # Safety
///
/// The output pointer must be aligned and writable for one Size.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_constrain_size_limits(
    current: Size,
    min: Size,
    max: Size,
    maximized: c_uint,
    output: *mut Size,
) -> c_int {
    let next = size_limits(current, min, max, maximized_axes(maximized));
    // SAFETY: The caller guarantees the output allocation.
    unsafe { write_adjustment(next, output) }
}

/// # Safety
///
/// The output pointer must be aligned and writable for one Size.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_constrain_size_increments(
    current: Size,
    base: Size,
    step: Size,
    min: Size,
    maximized: c_uint,
    output: *mut Size,
) -> c_int {
    let hints = IncrementHints {
        base,
        step,
        min,
        maximized: maximized_axes(maximized),
    };
    let next = size_increments(current, hints);
    // SAFETY: The caller guarantees the output allocation.
    unsafe { write_adjustment(next, output) }
}

/// # Safety
///
/// The output pointer must be aligned and writable for one Size.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_constrain_aspect_ratio(
    current: Size,
    min: f64,
    max: f64,
    gravity: c_uint,
    output: *mut Size,
) -> c_int {
    let axis = match gravity {
        4 | 6 => ResizeAxis::Horizontal,
        2 | 8 => ResizeAxis::Vertical,
        _ => ResizeAxis::Both,
    };
    let next = aspect_ratio(current, min, max, axis);
    // SAFETY: The caller guarantees the output allocation.
    unsafe { write_adjustment(next, output) }
}

/// # Safety
///
/// Both output pointers must be aligned and writable for one C int.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_constraint_visibility_margin(
    size: c_int,
    onscreen: *mut c_int,
    offscreen: *mut c_int,
) {
    let (visible, hidden) = visibility_margin(size);
    // SAFETY: The caller provides writable storage for both outputs.
    unsafe {
        onscreen.write(visible);
        offscreen.write(hidden);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limits_keep_the_maximized_axis_and_clamp_the_other() {
        assert_eq!(
            size_limits(
                Size::new(220, 16),
                Size::new(20, 32),
                Size::new(200, 80),
                [true, false]
            ),
            Some(Size::new(220, 32))
        );
        assert_eq!(
            size_limits(
                Size::new(33, 75),
                Size::new(20, 32),
                Size::new(200, 80),
                [false, false]
            ),
            None
        );
    }

    #[test]
    fn limits_match_glib_high_bound_priority_for_inverted_limits() {
        assert_eq!(
            size_limits(
                Size::new(70, 50),
                Size::new(100, 25),
                Size::new(60, 120),
                [false, false]
            ),
            Some(Size::new(60, 50))
        );
    }

    #[test]
    fn increments_match_signed_remainder_and_minimum_correction() {
        let hints = IncrementHints {
            base: Size::new(11, 0),
            step: Size::new(4, 10),
            min: Size::new(3, 25),
            maximized: [false, false],
        };
        assert_eq!(
            size_increments(Size::new(8, 24), hints),
            Some(Size::new(11, 30))
        );
        assert_eq!(
            size_increments(
                Size::new(10, 30),
                IncrementHints {
                    maximized: [true, false],
                    ..hints
                }
            ),
            None
        );
    }

    #[test]
    fn aspect_ratio_keeps_the_dragged_axis_and_uses_strict_fudge() {
        let wide = Size::new(150, 43);
        assert_eq!(
            aspect_ratio(wide, 2.0, 3.0, ResizeAxis::Horizontal),
            Some(Size::new(150, 50))
        );
        assert_eq!(
            aspect_ratio(wide, 2.0, 3.0, ResizeAxis::Vertical),
            Some(Size::new(129, 43))
        );
        assert_eq!(
            aspect_ratio(Size::new(31, 10), 3.0, 3.0, ResizeAxis::Both),
            None
        );
        assert_eq!(
            aspect_ratio(Size::new(33, 10), 3.0, 3.0, ResizeAxis::Both),
            Some(Size::new(32, 10))
        );
    }

    #[test]
    fn aspect_ratio_projects_a_corner_resize() {
        assert_eq!(
            aspect_ratio(Size::new(40, 100), 0.5, 2.0, ResizeAxis::Both),
            Some(Size::new(48, 96))
        );
    }

    #[test]
    fn size_and_titlebar_visibility_margins_keep_the_upstream_clamps() {
        assert_eq!(visibility_margin(3), (10, 0));
        assert_eq!(visibility_margin(43), (10, 33));
        assert_eq!(visibility_margin(300), (75, 225));
        assert_eq!(visibility_margin(800), (75, 725));
    }
}
