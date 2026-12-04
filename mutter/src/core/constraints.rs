// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2002, 2003 Red Hat, Inc.
// Copyright (C) 2003, 2004 Rob Adams
// Copyright (C) 2005, 2006 Elijah Newren
//
// Port of constraint solving and scalar geometry in Mutter 51.1.

use crate::constraint_geometry::AnchorRule;
use crate::geometry::Rectangle;
use crate::window_geometry::{MOVE_ACTION, RESIZE_ACTION, USER_ACTION};
use crate::window_mode::is_tiled_side_by_side;
use core::{
    ffi::{c_char, c_int, c_uint, c_void},
    slice,
};

const RECT_INVALID: c_uint = 1 << 14;
const CALCULATE_PLACEMENT: c_uint = 1 << 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
enum Action {
    Move,
    Resize,
    MoveAndResize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
enum ConstraintMonitor {
    Anchor,
    Parent,
    Proposed,
    Target,
    Primary,
}

#[derive(Default)]
#[repr(C)]
struct ConstraintSetup {
    original: Rectangle,
    requested: Rectangle,
    current: Rectangle,
    anchor: Rectangle,
    parent: Rectangle,
    flags: c_uint,
    x11: c_int,
    has_rule: c_int,
    action: c_uint,
    user_action: c_int,
    fixed_axes: c_uint,
}

impl ConstraintSetup {
    fn prepare(&mut self) {
        let moving = self.flags & MOVE_ACTION != 0;
        let resizing = self.flags & RESIZE_ACTION != 0;
        self.action = match (moving, resizing) {
            (true, true) => Action::MoveAndResize,
            (false, true) => Action::Resize,
            (_, false) => Action::Move,
        } as c_uint;
        self.current = self.requested;
        if self.x11 != 0 {
            self.current.width = self.requested.width.max(1);
            self.current.height = self.requested.height.max(1);
        }

        self.user_action = (self.flags & USER_ACTION) as c_int;
        // Compare the unmodified request, even when the X11 extent was clamped.
        let fixed_x =
            self.original.x == self.requested.x && self.original.right() == self.requested.right();
        let fixed_y = self.original.y == self.requested.y
            && self.original.bottom() == self.requested.bottom();
        self.fixed_axes = match (self.user_action != 0, fixed_x, fixed_y) {
            (true, true, false) => 1,
            (true, false, true) => 2,
            _ => 0,
        };
    }

    fn monitor<T>(
        &self,
        mut lookup: impl FnMut(ConstraintMonitor, Rectangle) -> Option<T>,
    ) -> Option<T> {
        use ConstraintMonitor::*;

        let selected = if self.has_rule != 0 {
            let anchor = Rectangle {
                x: self.anchor.x.saturating_add(self.parent.x),
                y: self.anchor.y.saturating_add(self.parent.y),
                ..self.anchor
            };
            lookup(Anchor, anchor).or_else(|| lookup(Parent, self.parent))
        } else {
            let selected = if self.flags & RECT_INVALID == 0 {
                lookup(Proposed, self.current)
            } else {
                None
            };
            selected.or_else(|| lookup(Target, Rectangle::default()))
        };
        selected.or_else(|| lookup(Primary, Rectangle::default()))
    }
}

/// # Safety
/// The caller supplies initialized, writable setup storage and a synchronous
/// monitor lookup. The callback may use its context and the supplied rectangle
/// during the call. It must not depend on the setup output until Rust returns.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_prepare_constraint_geometry(
    setup: *mut ConstraintSetup,
    context: *mut c_void,
    lookup: unsafe extern "C" fn(*mut c_void, c_uint, *const Rectangle) -> *mut c_void,
) -> *mut c_void {
    // SAFETY: The setup is initialized and independent of callback storage.
    let mut value = unsafe { setup.read() };
    value.prepare();
    let selected = value.monitor(|source, rect| {
        // SAFETY: The caller keeps context live and the lookup borrows rect.
        let result = unsafe { lookup(context, source as c_uint, &rect) };
        (!result.is_null()).then_some(result)
    });
    // SAFETY: The caller provides writable setup storage.
    unsafe { setup.write(value) };
    selected.unwrap_or(core::ptr::null_mut())
}

/// # Safety
/// The span is null or points to four initialized monitor rectangles.
/// The selected rectangle is passed by value and the output is writable.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_constraint_monitor_bounds(
    selected: Rectangle,
    span: *const [Rectangle; 4],
    selected_only: c_int,
    fullscreen: c_int,
    output: *mut Rectangle,
) -> c_int {
    // SAFETY: Copy the optional span before writing the output.
    let span = unsafe { span.as_ref().copied() };
    let rect = span
        .and_then(|rects| rects.into_iter().reduce(Rectangle::union))
        .unwrap_or(selected);
    // SAFETY: All inputs have been copied and output is writable.
    unsafe { output.write(rect) };
    c_int::from(fullscreen != 0 && (span.is_none() || selected_only != 0))
}

const PLACED: c_uint = 1 << 0;
const MAXIMIZED: c_uint = 1 << 1;
const FULLSCREEN: c_uint = 1 << 2;
const MINIMIZED: c_uint = 1 << 3;
const REPARENT_PENDING: c_uint = 1 << 4;
const MINIMIZE_AFTER_PLACEMENT: c_uint = 1 << 5;

const TILED: c_uint = 1 << 6;
const MOVE_ONLY: c_uint = 1 << 7;
const WAYLAND: c_uint = 1 << 8;
const COMMIT: c_uint = 1 << 9;
const REQUIRED: c_uint = 1 << 10;
const USER: c_uint = 1 << 11;
const CLIENT_MOVE: c_uint = 1 << 12;
const ONE_MONITOR: c_uint = 1 << 13;
const RULE: c_uint = 1 << 14;
const UNCONSTRAINED_DRAG: c_uint = 1 << 15;
const SAME_TOP_RESIZE: c_uint = 1 << 16;

const INCREMENT_OR_ASPECT: c_uint = 0;
const SIZE_LIMITS: c_uint = 1;
const SINGLE_MONITOR: c_uint = 2;
const FULLY_ONSCREEN: c_uint = 3;
const TITLEBAR_VISIBLE: c_uint = 4;
const PARTIALLY_ONSCREEN: c_uint = 5;

fn constraint_applicable(
    kind: c_uint,
    state: c_uint,
    window_type: c_uint,
    rect: Rectangle,
) -> bool {
    let empty = rect.width == 0 || rect.height == 0;
    match kind {
        INCREMENT_OR_ASPECT => state & (MAXIMIZED | FULLSCREEN | TILED | MOVE_ONLY) == 0,
        SIZE_LIMITS => {
            !empty
                && state & (MOVE_ONLY | COMMIT) == 0
                && state & (WAYLAND | FULLSCREEN) != WAYLAND | FULLSCREEN
        }
        SINGLE_MONITOR..=PARTIALLY_ONSCREEN => {
            if empty || matches!(window_type, 1 | 2) || state & RULE != 0 {
                return false;
            }
            match kind {
                SINGLE_MONITOR => state & (REQUIRED | USER | CLIENT_MOVE | ONE_MONITOR) == REQUIRED,
                FULLY_ONSCREEN => state & (REQUIRED | USER | FULLSCREEN) == REQUIRED,
                TITLEBAR_VISIBLE => {
                    if state & USER != 0 && state & (UNCONSTRAINED_DRAG | SAME_TOP_RESIZE) != 0 {
                        return false;
                    }
                    state & (REQUIRED | FULLSCREEN) == REQUIRED
                }
                _ => true,
            }
        }
        _ => false,
    }
}

#[unsafe(no_mangle)]
extern "C" fn gr8_constraint_applicable(
    kind: c_uint,
    state: c_uint,
    window_type: c_uint,
    rect: Rectangle,
) -> c_int {
    constraint_applicable(kind, state, window_type, rect).into()
}

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
enum PlacementEffect {
    PlaceOnMonitor,
    PublishPosition,
    Minimize,
}

#[repr(C)]
struct ConstraintPlacement {
    rect: Rectangle,
    parent: Rectangle,
    rel_x: c_int,
    rel_y: c_int,
}

fn place_if_needed(
    mut state: c_uint,
    flags: c_uint,
    anchor: Option<AnchorRule>,
    position: &mut ConstraintPlacement,
    mut apply: impl FnMut(PlacementEffect, &mut ConstraintPlacement) -> Option<c_uint>,
) {
    let placed_now = state & (PLACED | MAXIMIZED | FULLSCREEN | MINIMIZED) == 0
        && flags & CALCULATE_PLACEMENT != 0
        && position.rect.width != 0
        && position.rect.height != 0;
    if placed_now {
        if let Some(anchor) = anchor {
            (position.rel_x, position.rel_y) = anchor.position();
            position.rect.x = position.parent.x.saturating_add(position.rel_x);
            position.rect.y = position.parent.y.saturating_add(position.rel_y);
        } else if apply(PlacementEffect::PlaceOnMonitor, position).is_none() {
            return;
        }
        let Some(live) = apply(PlacementEffect::PublishPosition, position) else {
            return;
        };
        state = live;
    }

    if (placed_now || state & PLACED != 0)
        && state & (REPARENT_PENDING | MINIMIZE_AFTER_PLACEMENT) == MINIMIZE_AFTER_PLACEMENT
    {
        apply(PlacementEffect::Minimize, position);
    }
}

/// # Safety
/// The caller supplies live mutable position storage, an optional readable
/// rule prefix and a synchronous callback. The callback may use its context
/// and the passed position during the call. Rust retains no GObject borrow.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_place_window_for_constraints(
    state: c_uint,
    flags: c_uint,
    anchor: *const AnchorRule,
    position: *mut ConstraintPlacement,
    context: *mut c_void,
    apply: unsafe extern "C" fn(*mut c_void, c_uint, *mut ConstraintPlacement) -> c_int,
) {
    // SAFETY: The optional rule is copied before invoking any callback.
    let anchor = unsafe { anchor.as_ref().copied() };
    // SAFETY: The position storage belongs to this synchronous invocation.
    place_if_needed(
        state,
        flags,
        anchor,
        unsafe { &mut *position },
        |effect, position| {
            // SAFETY: The callback can use the live context and borrow position.
            let state = unsafe { apply(context, effect as c_uint, position) };
            c_uint::try_from(state).ok()
        },
    );
}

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
    fn placement_uses_live_reparent_state_before_minimizing() {
        for (initial, live, monitor, expected) in [
            (0, MINIMIZE_AFTER_PLACEMENT, true, [true, true, true]),
            (
                MINIMIZE_AFTER_PLACEMENT,
                REPARENT_PENDING | MINIMIZE_AFTER_PLACEMENT,
                true,
                [true, true, false],
            ),
            (MINIMIZE_AFTER_PLACEMENT, 0, false, [true, false, false]),
            (
                PLACED | MINIMIZE_AFTER_PLACEMENT,
                0,
                false,
                [false, false, true],
            ),
        ] {
            let mut observed = [false; 3];
            let mut position = ConstraintPlacement {
                rect: Rectangle {
                    x: 10,
                    y: 40,
                    width: 100,
                    height: 80,
                },
                parent: Rectangle::default(),
                rel_x: 0,
                rel_y: 0,
            };
            place_if_needed(
                initial,
                CALCULATE_PLACEMENT,
                None,
                &mut position,
                |effect, position| {
                    observed[effect as usize] = true;
                    match effect {
                        PlacementEffect::PlaceOnMonitor => {
                            position.rect.x = 53;
                            monitor.then_some(0)
                        }
                        PlacementEffect::PublishPosition => {
                            assert_eq!(position.rect.x, 53);
                            Some(live)
                        }
                        PlacementEffect::Minimize => Some(0),
                    }
                },
            );
            assert_eq!(observed, expected);
        }
    }

    #[test]
    fn visibility_and_resize_exclusions_preserve_distinct_protocol_roles() {
        let frame = Rectangle {
            width: 300,
            height: 180,
            ..Rectangle::default()
        };
        assert!(constraint_applicable(SIZE_LIMITS, FULLSCREEN, 0, frame));
        assert!(!constraint_applicable(
            SIZE_LIMITS,
            FULLSCREEN | WAYLAND,
            0,
            frame
        ));
        assert!(!constraint_applicable(
            SIZE_LIMITS,
            COMMIT | WAYLAND,
            0,
            frame
        ));
        assert!(!constraint_applicable(INCREMENT_OR_ASPECT, TILED, 0, frame));
        assert!(constraint_applicable(
            TITLEBAR_VISIBLE,
            REQUIRED | USER,
            0,
            frame
        ));
        for exception in [UNCONSTRAINED_DRAG, SAME_TOP_RESIZE] {
            assert!(constraint_applicable(
                TITLEBAR_VISIBLE,
                REQUIRED | exception,
                0,
                frame
            ));
            assert!(!constraint_applicable(
                TITLEBAR_VISIBLE,
                REQUIRED | USER | exception,
                0,
                frame
            ));
        }
        assert!(constraint_applicable(FULLY_ONSCREEN, REQUIRED, 0, frame));
        assert!(!constraint_applicable(
            FULLY_ONSCREEN,
            REQUIRED | USER,
            0,
            frame
        ));
        assert!(constraint_applicable(
            PARTIALLY_ONSCREEN,
            USER | FULLSCREEN,
            0,
            frame
        ));
        assert!(!constraint_applicable(PARTIALLY_ONSCREEN, 0, 2, frame));
        assert!(!constraint_applicable(
            SINGLE_MONITOR,
            REQUIRED | CLIENT_MOVE,
            0,
            frame
        ));
        assert!(!constraint_applicable(
            SINGLE_MONITOR,
            REQUIRED | ONE_MONITOR,
            0,
            frame
        ));
    }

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
