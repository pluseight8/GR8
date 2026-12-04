// SPDX-License-Identifier: GPL-2.0-or-later
// Port of gravity, region and anchored geometry from Mutter 51.1.
// The upstream notices remain in boxes.c and place.c.

use crate::geometry::Rectangle;
use core::ffi::{c_int, c_uint, c_void};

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
    let resized = resize_with_gravity(old, gravity, width, height);
    // SAFETY: The input copy is complete and the destination is writable.
    unsafe { result.write(resized) };
}

#[derive(Clone, Copy)]
pub(super) enum GravityAnchor {
    Leading,
    Center,
    Trailing,
}

pub(super) fn gravity_anchors(gravity: c_uint) -> (GravityAnchor, GravityAnchor) {
    use GravityAnchor::*;
    let horizontal = match gravity {
        2 | 5 | 8 => Center,
        3 | 6 | 9 => Trailing,
        _ => Leading,
    };
    let vertical = match gravity {
        4..=6 => Center,
        7..=9 => Trailing,
        _ => Leading,
    };
    (horizontal, vertical)
}

pub(super) fn resize_with_gravity(
    old: Rectangle,
    gravity: c_uint,
    width: c_int,
    height: c_int,
) -> Rectangle {
    use GravityAnchor::*;
    let (horizontal, vertical) = gravity_anchors(gravity);
    let (x, width) = match horizontal {
        Center => centered_resize(old.x, old.width, width),
        Trailing => (narrow(old.right() - i64::from(width)), width),
        Leading => (old.x, width),
    };
    let (y, height) = match vertical {
        Center => centered_resize(old.y, old.height, height),
        Trailing => (narrow(old.bottom() - i64::from(height)), height),
        Leading => (old.y, height),
    };
    Rectangle {
        x,
        y,
        width,
        height,
    }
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

#[derive(Clone, Copy)]
#[repr(C)]
pub(super) struct AnchorRule {
    anchor_rect: Rectangle,
    gravity: c_uint,
    anchor: c_uint,
    adjustments: c_uint,
    offset_x: c_int,
    offset_y: c_int,
    width: c_int,
    height: c_int,
}

impl AnchorRule {
    pub(super) fn position(self) -> (c_int, c_int) {
        (
            anchored_coordinate(
                self.anchor_rect.x,
                self.anchor_rect.width,
                self.width,
                self.offset_x,
                self.anchor,
                self.gravity,
                (LEFT, RIGHT),
            ),
            anchored_coordinate(
                self.anchor_rect.y,
                self.anchor_rect.height,
                self.height,
                self.offset_y,
                self.anchor,
                self.gravity,
                (TOP, BOTTOM),
            ),
        )
    }

    fn flipped(mut self, edges: (c_uint, c_uint)) -> Self {
        let (leading, trailing) = edges;
        let flip = |flags| {
            if flags & leading != 0 {
                (flags & !leading) | trailing
            } else if flags & trailing != 0 {
                (flags & !trailing) | leading
            } else {
                flags
            }
        };
        self.anchor = flip(self.anchor);
        self.gravity = flip(self.gravity);
        self
    }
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
    let anchor_rect = unsafe { rect.read() };
    let (rel_x, rel_y) = AnchorRule {
        anchor_rect,
        gravity,
        anchor,
        adjustments: 0,
        offset_x,
        offset_y,
        width,
        height,
    }
    .position();
    // SAFETY: Both outputs are writable and no input pointer is used here.
    unsafe {
        x.write(rel_x);
        y.write(rel_y);
    }
}

const SLIDE_X: c_uint = 1 << 0;
const SLIDE_Y: c_uint = 1 << 1;
const FLIP_X: c_uint = 1 << 2;
const FLIP_Y: c_uint = 1 << 3;
const RESIZE_X: c_uint = 1 << 4;
const RESIZE_Y: c_uint = 1 << 5;

#[derive(Clone, Copy)]
#[repr(C)]
struct AnchoredFrame {
    rect: Rectangle,
    rel_x: c_int,
    rel_y: c_int,
}

impl AnchoredFrame {
    fn move_x(&mut self, x: c_int) {
        self.rel_x = narrow(i64::from(self.rel_x) + i64::from(x) - i64::from(self.rect.x));
        self.rect.x = x;
    }

    fn move_y(&mut self, y: c_int) {
        self.rel_y = narrow(i64::from(self.rel_y) + i64::from(y) - i64::from(self.rect.y));
        self.rect.y = y;
    }
}

#[derive(Default)]
struct VisibleFrame {
    origin: Option<(c_int, c_int)>,
    width: c_int,
    height: c_int,
}

impl VisibleFrame {
    fn intersect(&mut self, rect: Rectangle, area: Rectangle) {
        let x = rect.x.max(area.x);
        let y = rect.y.max(area.y);
        let width = rect.right().min(area.right()) - i64::from(x);
        let height = rect.bottom().min(area.bottom()) - i64::from(y);
        if width > 0 && height > 0 {
            self.origin = Some((x, y));
            self.width = narrow(width);
            self.height = narrow(height);
        } else {
            // Mtk zeroes the dimensions while preserving a prior origin.
            self.width = 0;
            self.height = 0;
        }
    }

    fn satisfies(&self, rect: Rectangle, adjustments: c_uint) -> bool {
        (adjustments & (FLIP_X | SLIDE_X | RESIZE_X) == 0 || rect.width == self.width)
            && (adjustments & (FLIP_Y | SLIDE_Y | RESIZE_Y) == 0 || rect.height == self.height)
    }
}

fn slide(origin: c_int, size: c_int, start: c_int, end: i64) -> c_int {
    if i64::from(origin) + i64::from(size) > end {
        narrow(i64::from(start).max(end - i64::from(size)))
    } else {
        origin.max(start)
    }
}

fn adjust_anchor(
    mut rule: AnchorRule,
    parent: (c_int, c_int),
    area: Rectangle,
    mut frame: AnchoredFrame,
    mut visible: VisibleFrame,
) -> AnchoredFrame {
    for (flag, edges, vertical) in [
        (FLIP_X, (LEFT, RIGHT), false),
        (FLIP_Y, (TOP, BOTTOM), true),
    ] {
        let extent = |width, height| if vertical { height } else { width };
        let available = extent(visible.width, visible.height);
        let requested = extent(frame.rect.width, frame.rect.height);
        if rule.adjustments & flag == 0 || requested == available {
            continue;
        }

        let flipped_rule = rule.flipped(edges);
        let (rel_x, rel_y) = flipped_rule.position();
        let flipped = AnchoredFrame {
            rect: Rectangle {
                x: narrow(i64::from(parent.0) + i64::from(rel_x)),
                y: narrow(i64::from(parent.1) + i64::from(rel_y)),
                ..frame.rect
            },
            rel_x,
            rel_y,
        };
        let mut flipped_visible = VisibleFrame::default();
        flipped_visible.intersect(flipped.rect, area);
        let flipped_available = extent(flipped_visible.width, flipped_visible.height);
        if flipped_available == requested || flipped_available > available {
            rule = flipped_rule;
            frame = flipped;
            visible = flipped_visible;
        }
    }

    visible.intersect(frame.rect, area);
    if visible.satisfies(frame.rect, rule.adjustments) {
        return frame;
    }

    if rule.adjustments & SLIDE_X != 0 {
        frame.move_x(slide(frame.rect.x, frame.rect.width, area.x, area.right()));
    }
    if rule.adjustments & SLIDE_Y != 0 {
        frame.move_y(slide(
            frame.rect.y,
            frame.rect.height,
            area.y,
            area.bottom(),
        ));
    }

    visible.intersect(frame.rect, area);
    if visible.satisfies(frame.rect, rule.adjustments) {
        return frame;
    }

    // An empty intersection without a previous hit has no defined origin.
    // Keep the frame position if a resize still requests a zero extent.
    let (x, y) = visible.origin.unwrap_or((frame.rect.x, frame.rect.y));
    if rule.adjustments & RESIZE_X != 0 {
        frame.rect.width = visible.width;
        frame.move_x(x);
    }
    if rule.adjustments & RESIZE_Y != 0 {
        frame.rect.height = visible.height;
        frame.move_y(y);
    }
    frame
}

fn constrain_anchor(
    rule: AnchorRule,
    parent: (c_int, c_int),
    area: Rectangle,
    original: Rectangle,
    candidate: &mut AnchoredFrame,
    adjust: bool,
) -> bool {
    let mut visible = VisibleFrame::default();
    visible.intersect(candidate.rect, area);
    let satisfied =
        original == candidate.rect && visible.satisfies(candidate.rect, rule.adjustments);
    if adjust && !satisfied {
        *candidate = adjust_anchor(rule, parent, area, *candidate, visible);
        return true;
    }
    satisfied
}

// The native differential probe links this helper from the Rust object.
// The shared Mutter library keeps it private.
core::arch::global_asm!(".hidden gr8_constrain_anchored_position");

/// # Safety
///
/// The caller supplies a readable placement rule prefix, area and original
/// rectangle, and a readable and writable candidate. The call borrows no
/// GObjects and invokes no callbacks. The candidate may overlap inputs.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_constrain_anchored_position(
    rule: *const AnchorRule,
    area: *const Rectangle,
    parent_x: c_int,
    parent_y: c_int,
    original: *const Rectangle,
    candidate: *mut AnchoredFrame,
    adjust: c_int,
) -> c_int {
    // SAFETY: Copy the initialized geometry and rule prefix before any write.
    let (rule, area, original, mut frame) =
        unsafe { (rule.read(), area.read(), original.read(), candidate.read()) };
    let satisfied = constrain_anchor(
        rule,
        (parent_x, parent_y),
        area,
        original,
        &mut frame,
        adjust != 0,
    );
    if adjust != 0 {
        // SAFETY: The inputs have all been copied and the destination is writable.
        unsafe { candidate.write(frame) };
    }
    c_int::from(satisfied)
}

#[repr(C)]
#[derive(Clone, Copy)]
struct PopupRule {
    anchor: AnchorRule,
    reactive: c_int,
    parent: Rectangle,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct PopupPosition {
    x: c_int,
    y: c_int,
    rel_x: c_int,
    rel_y: c_int,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct PopupConstraint {
    frame: AnchoredFrame,
    temporary: Rectangle,
    parent: Rectangle,
    area: Rectangle,
    pending: PopupPosition,
    rel_x: c_int,
    rel_y: c_int,
    state: c_uint,
}

fn constrain_popup(rule: &mut PopupRule, popup: &mut PopupConstraint, check_only: bool) -> bool {
    const UNCONSTRAINED: c_uint = 0;
    const PENDING: c_uint = 1;
    const FINISHED: c_uint = 3;
    const INVALIDATED: c_uint = 4;

    if popup.state == FINISHED {
        rule.parent.x = popup.parent.x;
        rule.parent.y = popup.parent.y;
    }
    let translate = |origin, offset| narrow(i64::from(origin) + i64::from(offset));
    let original = popup.frame.rect;
    let mut temporary = original;
    if popup.state != UNCONSTRAINED {
        temporary.x = translate(popup.parent.x, popup.rel_x);
        temporary.y = translate(popup.parent.y, popup.rel_y);
    }

    let calculate = matches!(popup.state, UNCONSTRAINED | INVALIDATED)
        || popup.state == FINISHED && rule.reactive != 0;
    let mut candidate = AnchoredFrame {
        rect: temporary,
        rel_x: popup.rel_x,
        rel_y: popup.rel_y,
    };
    if calculate {
        (candidate.rel_x, candidate.rel_y) = rule.anchor.position();
        candidate.rect.x = translate(rule.parent.x, candidate.rel_x);
        candidate.rect.y = translate(rule.parent.y, candidate.rel_y);
    } else if popup.state == PENDING {
        candidate.rect.x = popup.pending.x;
        candidate.rect.y = popup.pending.y;
        candidate.rel_x = popup.pending.rel_x;
        candidate.rel_y = popup.pending.rel_y;
    }

    if check_only {
        return constrain_anchor(
            rule.anchor,
            (rule.parent.x, rule.parent.y),
            popup.area,
            original,
            &mut candidate,
            false,
        );
    }
    if calculate {
        constrain_anchor(
            rule.anchor,
            (rule.parent.x, rule.parent.y),
            popup.area,
            original,
            &mut candidate,
            true,
        );
        popup.state = PENDING;
        popup.pending = PopupPosition {
            x: candidate.rect.x,
            y: candidate.rect.y,
            rel_x: candidate.rel_x,
            rel_y: candidate.rel_y,
        };
    }
    popup.frame = candidate;
    popup.temporary = temporary;
    true
}

/// # Safety
/// The rule and geometry are initialized, readable and writable. The caller
/// provides nonoverlapping storage and invokes this synchronously with a
/// snapshot of the popup and parent. This call does not retain any pointer.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_constrain_popup(
    rule: *mut PopupRule,
    popup: *mut PopupConstraint,
    check_only: c_int,
) -> c_int {
    // SAFETY: Both objects are exclusively available for this call and
    // the solver neither calls other code nor retains either reference.
    unsafe { constrain_popup(&mut *rule, &mut *popup, check_only != 0).into() }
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

const DESKTOP: c_uint = 1;
const DOCK: c_uint = 2;
const UPDATE_REQUIREMENTS: c_uint = 1;
const REQUIRE_FULLY_ONSCREEN: c_uint = 1 << 1;
const REQUIRE_SINGLE_MONITOR: c_uint = 1 << 2;
const HAS_TITLEBAR: c_uint = 1 << 3;
const REQUIRE_TITLEBAR_VISIBLE: c_uint = 1 << 4;

/// # Safety
/// Both regions are stable GLists of rectangles. The optional titlebar is
/// readable. The calculation does not call back into the compositor.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_onscreen_requirements(
    window_type: c_uint,
    fullscreen: c_int,
    current: Rectangle,
    screen: *const RegionNode,
    monitor: *const RegionNode,
    titlebar: *const Rectangle,
) -> c_uint {
    if matches!(window_type, DESKTOP | DOCK) || fullscreen != 0 {
        return 0;
    }
    // SAFETY: All region nodes and the optional titlebar are readable
    // throughout the calculation.
    let (screen_contains, monitor_contains, titlebar) = unsafe {
        (
            region_rectangles(screen).any(|span| span.contains(current)),
            region_rectangles(monitor).any(|span| span.contains(current)),
            titlebar.as_ref().copied(),
        )
    };
    let mut requirements = UPDATE_REQUIREMENTS
        | (c_uint::from(screen_contains) * REQUIRE_FULLY_ONSCREEN)
        | (c_uint::from(monitor_contains) * REQUIRE_SINGLE_MONITOR);
    if let Some(titlebar) = titlebar {
        // SAFETY: The screen region remains readable for the second pass.
        let visible = unsafe { region_rectangles(screen).any(|span| span.overlaps(titlebar)) };
        requirements |= HAS_TITLEBAR | (c_uint::from(visible) * REQUIRE_TITLEBAR_VISIBLE);
    }
    requirements
}

#[repr(C)]
#[derive(Clone, Copy)]
struct VisibilityMargin {
    horizontal: c_int,
    top: c_int,
    bottom: c_int,
    min_width: c_int,
    min_height: c_int,
}

/// # Safety
///
/// The GList links are readable and their rectangle payloads are exclusive
/// writable storage on the compositor thread.
unsafe fn expand_visibility(
    mut region: *const RegionNode,
    margin: VisibilityMargin,
    direction: i64,
) {
    let horizontal = i64::from(margin.horizontal) * direction;
    let top = i64::from(margin.top) * direction;
    let bottom = i64::from(margin.bottom) * direction;
    // SAFETY: The caller guarantees that each visited node and rectangle
    // remain live. Traversal copies fields and does not call into C.
    unsafe {
        while let Some(node) = region.as_ref() {
            let data = node.rectangle.cast_mut();
            let mut rect = data.read();
            if rect.width >= margin.min_width {
                rect.x = narrow(i64::from(rect.x) - horizontal);
                rect.width = narrow(i64::from(rect.width) + 2 * horizontal);
            }
            if rect.height >= margin.min_height {
                rect.y = narrow(i64::from(rect.y) - top);
                rect.height = narrow(i64::from(rect.height) + top + bottom);
            }
            data.write(rect);
            region = node.next;
        }
    }
}

type VisibilitySolver =
    unsafe extern "C" fn(*mut c_void, *const RegionNode, *mut c_void, c_int) -> c_int;

/// # Safety
///
/// The margin is initialized and readable. The region may be empty; its
/// nodes and writable rectangles remain valid across the synchronous
/// solver, which borrows the live window and constraint info without
/// retaining pointers. Rust borrows none of the C objects across the call.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_constrain_visibility(
    window: *mut c_void,
    region: *const RegionNode,
    info: *mut c_void,
    check_only: c_int,
    margin: *const VisibilityMargin,
    solve: VisibilitySolver,
) -> c_int {
    // SAFETY: The margin is readable and the region is stable and mutable.
    let margin = unsafe { margin.read() };
    // SAFETY: The caller supplies live region nodes and writable rectangles.
    unsafe { expand_visibility(region, margin, 1) };
    // SAFETY: The C solver accepts the same live window, list and info.
    let result = unsafe { solve(window, region, info, check_only) };
    // Re-evaluate the thresholds on the expanded region as in Mutter.
    // SAFETY: The caller keeps all region storage live through the callback.
    unsafe { expand_visibility(region, margin, -1) };
    result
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
