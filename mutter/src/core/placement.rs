// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2001 Havoc Pennington
// Copyright (C) 2002, 2003 Red Hat, Inc.
// Copyright (C) 2003 Rob Adams
// Copyright (C) 2005 Elijah Newren
//
// Geometry port from Mutter 51.1 src/core/place.c.

use crate::geometry::Rectangle;
use core::ffi::{c_int, c_uint, c_void};
use core::ptr;

#[derive(Clone, Copy)]
#[repr(C)]
struct PlacementWindow {
    frame: Rectangle,
    window_type: c_uint,
}

fn first_fit(
    area: Rectangle,
    (width, height): (c_int, c_int),
    windows: &[PlacementWindow],
    ltr: bool,
) -> Option<(c_int, c_int)> {
    let try_position = |x: i64, y: i64| {
        let x = c_int::try_from(x).ok()?;
        let y = c_int::try_from(y).ok()?;
        let candidate = Rectangle {
            x,
            y,
            width,
            height,
        };
        if !area.contains(candidate) {
            return None;
        }
        let blocked = width > 0
            && height > 0
            && windows.iter().any(|window| {
                matches!(window.window_type, NORMAL | TOOLBAR | MENU | UTILITY)
                    && window.frame.width > 0
                    && window.frame.height > 0
                    && candidate.overlaps(window.frame)
            });
        (!blocked).then_some((x, y))
    };

    // Center the entire potential grid. The vertical offset preserves the
    // upstream bias toward the top of the usable work area.
    let fluff_x = i64::from(area.width).checked_rem(i64::from(width) + 1)? / 2;
    let fluff_y = i64::from(area.height).checked_rem(i64::from(height) + 1)? / 3;
    let x = if ltr {
        i64::from(area.x) + fluff_x
    } else {
        area.right() - i64::from(width) - fluff_x
    };
    if let Some(position) = try_position(x, i64::from(area.y) + fluff_y) {
        return Some(position);
    }

    // Mutter tries every position below an existing frame before positions to
    // the side. Find the first admissible candidate in the same order as the
    // original stable sorts, including input order for equal frame origins.
    for below in [true, false] {
        let mut best = None;
        for entry in windows {
            let frame = entry.frame;
            let signed_x = if ltr {
                i64::from(frame.x)
            } else {
                -i64::from(frame.x)
            };
            let y = i64::from(frame.y);
            let key = if below { (y, signed_x) } else { (signed_x, y) };
            if best.is_some_and(|(best_key, _)| best_key <= key) {
                continue;
            }

            let (x, y) = if below {
                (i64::from(frame.x), frame.bottom())
            } else {
                let x = if ltr {
                    frame.right()
                } else {
                    i64::from(frame.x) - i64::from(width)
                };
                (x, y)
            };
            if let Some(position) = try_position(x, y) {
                best = Some((key, position));
            }
        }
        if let Some((_, position)) = best {
            return Some(position);
        }
    }
    None
}

fn transient_position(
    parent: Rectangle,
    (width, height): (c_int, c_int),
) -> Option<(c_int, c_int)> {
    // Round each horizontal half separately. Vertical placement leaves
    // twice as much space below the transient as above it.
    let x = i64::from(parent.x) + i64::from(parent.width / 2) - i64::from(width / 2);
    let y = i64::from(parent.y) + (i64::from(parent.height) - i64::from(height)) / 3;
    Some((c_int::try_from(x).ok()?, c_int::try_from(y).ok()?))
}

fn centered_position(area: Rectangle, (width, height): (c_int, c_int)) -> Option<(c_int, c_int)> {
    let x = i64::from(area.x) + (i64::from(area.width) - i64::from(width)) / 2;
    let y = i64::from(area.y) + (i64::from(area.height) - i64::from(height)) / 2;
    Some((c_int::try_from(x).ok()?, c_int::try_from(y).ok()?))
}

fn cascade_position(
    area: Rectangle,
    (width, height): (c_int, c_int),
    sorted: &[PlacementWindow],
    centered: bool,
    ltr: bool,
    titlebar_height: c_int,
) -> Option<(c_int, c_int)> {
    // Keep windows near the intended diagonal after manual positioning.
    const CASCADE_FUZZ: i64 = 15;
    const CASCADE_INTERVAL: i64 = 50;

    let width = i64::from(width);
    let height = i64::from(height);
    let area_x = i64::from(area.x);
    let area_y = i64::from(area.y);
    let direction = if ltr { 1 } else { -1 };
    let titlebar_height = i64::from(titlebar_height);
    let origin_x = if centered {
        area_x + i64::from(area.width / 2) - width / 2
    } else if ltr {
        area_x.max(0)
    } else {
        area.right() - width
    };
    let origin_y = if centered {
        area_y + i64::from(area.height / 2) - height / 2
    } else {
        area_y
    }
    .max(0);
    let mut x = origin_x;
    let mut y = origin_y;
    let mut column_offset = 0;

    'column: loop {
        for entry in sorted {
            let frame = entry.frame;
            let dx = if ltr {
                i64::from(frame.x) - x
            } else {
                frame.right() - (x + width)
            };
            let dy = i64::from(frame.y) - y;
            if dx.abs() >= CASCADE_FUZZ || dy.abs() >= CASCADE_FUZZ {
                continue;
            }

            x = if ltr {
                i64::from(frame.x) + titlebar_height
            } else {
                frame.right() - titlebar_height - width
            };
            y = i64::from(frame.y) + titlebar_height;
            if x + width > area.right() || x < area_x || y + height > area.bottom() {
                column_offset += direction * CASCADE_INTERVAL;
                x = origin_x + column_offset;
                y = origin_y;
                if x + width < area.right() && x >= area_x {
                    continue 'column;
                }
                x = origin_x;
                break 'column;
            }
        }
        break;
    }

    Some((c_int::try_from(x).ok()?, c_int::try_from(y).ok()?))
}

struct CascadeOrder {
    area: Rectangle,
    width: c_int,
    height: c_int,
    centered: bool,
    ltr: bool,
}

fn most_free_space(area: Rectangle, focus: Rectangle, window: Rectangle) -> Option<(c_int, c_int)> {
    let (width, height) = (i64::from(window.width), i64::from(window.height));
    let (focus_x, focus_y) = (i64::from(focus.x), i64::from(focus.y));
    let width_in_common = i128::from(width.min(i64::from(focus.width)));
    let height_in_common = i128::from(height.min(i64::from(focus.height)));
    let (area_x, area_y) = (i64::from(area.x), i64::from(area.y));
    let left = focus_x - area_x;
    let right = area.right() - focus.right();
    let top = focus_y - area_y;
    let bottom = area.bottom() - focus.bottom();

    // Positions are adjacent when there is room. For a partial fit, keep
    // the relevant window edge against the work area instead.
    let left_x = if left > width {
        focus_x - width
    } else {
        area_x
    };
    let right_x = if right > width {
        focus.right()
    } else {
        area.right() - width
    };
    let top_y = if top > height {
        focus_y - height
    } else {
        area_y
    };
    let bottom_y = if bottom > height {
        focus.bottom()
    } else {
        area.bottom() - height
    };

    // The original strict comparison leaves the earlier side selected on a tie.
    let mut best = (
        i128::from(left.min(width)) * height_in_common,
        (left_x, focus_y),
    );
    for next in [
        (
            i128::from(right.min(width)) * height_in_common,
            (right_x, focus_y),
        ),
        (
            i128::from(top.min(height)) * width_in_common,
            (focus_x, top_y),
        ),
        (
            i128::from(bottom.min(height)) * width_in_common,
            (focus_x, bottom_y),
        ),
    ] {
        if next.0 > best.0 {
            best = next;
        }
    }

    let (visible, (x, y)) = best;
    if visible == 0 {
        return None;
    }
    Some((c_int::try_from(x).ok()?, c_int::try_from(y).ok()?))
}

impl CascadeOrder {
    fn distance(&self, frame: Rectangle) -> i128 {
        let ax = i64::from(frame.x) - i64::from(self.area.x);
        let ay = i64::from(frame.y) - i64::from(self.area.y);
        let (dx, dy) = if self.centered {
            let half_width = i64::from(self.width / 2);
            let signed_half = if self.ltr { -half_width } else { half_width };
            let corner_x = i64::from(self.area.width / 2) + signed_half;
            let corner_y = i64::from(self.area.height / 2) - i64::from(self.height / 2);
            (corner_x - ax, corner_y - ay)
        } else if self.ltr {
            (ax, ay)
        } else {
            (self.area.right() - frame.right(), ay)
        };
        let dx = i128::from(dx);
        let dy = i128::from(dy);
        dx * dx + dy * dy
    }
}

// SAFETY: This is GLib's stable sorting ABI. The callback and context are
// used synchronously. GLib does not retain the array or context pointers.
unsafe extern "C" {
    fn g_qsort_with_data(
        array: *mut c_void,
        count: c_int,
        element_size: usize,
        compare: unsafe extern "C" fn(*const c_void, *const c_void, *mut c_void) -> c_int,
        context: *mut c_void,
    );
}

unsafe extern "C" fn compare_cascade_windows(
    left: *const c_void,
    right: *const c_void,
    context: *mut c_void,
) -> c_int {
    // SAFETY: GLib supplies initialized PlacementWindow elements and the
    // live CascadeOrder passed by find_cascade. None are mutated.
    let (a, b, order) = unsafe {
        (
            (*left.cast::<PlacementWindow>()).frame,
            (*right.cast::<PlacementWindow>()).frame,
            &*context.cast::<CascadeOrder>(),
        )
    };
    match order.distance(a).cmp(&order.distance(b)) {
        core::cmp::Ordering::Less => -1,
        core::cmp::Ordering::Equal => 0,
        core::cmp::Ordering::Greater => 1,
    }
}

fn find_cascade(
    area: Rectangle,
    (width, height): (c_int, c_int),
    windows: &mut [PlacementWindow],
    centered: bool,
    ltr: bool,
    titlebar_height: c_int,
) -> Option<(c_int, c_int)> {
    let sort_count = c_int::try_from(windows.len()).ok()?;
    let mut order = CascadeOrder {
        area,
        width,
        height,
        centered,
        ltr,
    };
    if sort_count > 1 {
        // SAFETY: GLib receives the valid mutable slice's storage. The comparator
        // borrows its elements and the call-local order only while sorting.
        unsafe {
            g_qsort_with_data(
                windows.as_mut_ptr().cast(),
                sort_count,
                core::mem::size_of::<PlacementWindow>(),
                compare_cascade_windows,
                (&mut order as *mut CascadeOrder).cast(),
            );
        }
    }

    cascade_position(
        area,
        (width, height),
        windows,
        centered,
        ltr,
        titlebar_height,
    )
}

#[derive(Clone, Copy)]
#[repr(C)]
struct WindowPlacement {
    frame: Rectangle,
    window_type: c_uint,
    attributes: c_uint,
    titlebar_height: c_int,
}

const POSITION_USER: c_uint = 1 << 0;
const POSITION_PROGRAM: c_uint = 1 << 1;
const DENIED_FOCUS: c_uint = 1 << 2;
const WAYLAND: c_uint = 1 << 3;
const SHOWING_FIRST_TIME: c_uint = 1 << 4;
const CAN_MAXIMIZE: c_uint = 1 << 5;

const NORMAL: c_uint = 0;
const DIALOG: c_uint = 3;
const MODAL_DIALOG: c_uint = 4;
const TOOLBAR: c_uint = 5;
const MENU: c_uint = 6;
const UTILITY: c_uint = 7;
const SPLASHSCREEN: c_uint = 8;

const MAX_UNMAXIMIZED_WINDOW_AREA: f64 = 0.8;

#[repr(u32)]
enum PlacementEffect {
    DisableWorkarounds,
    HonorUserPosition,
    HonorPositionHints,
    WindowMonitor,
    PointerMonitor,
    PrimaryMonitor,
    ReadWorkArea,
    ReadParent,
    CenteredOverParent,
    CollectWindows,
    CenterPreference,
    CenteredOnMonitor,
    ReadDirection,
    ReadFirstFitArea,
    CheckModalApplication,
    ReadFocusFrames,
    ReadFocusWorkArea,
    MovedModal,
    AutoMaximizePreference,
    QueueAutoMaximize,
}

#[repr(C)]
struct PlacementData {
    rect: Rectangle,
    focus: PlacementWindow,
    window_frame: Rectangle,
    windows: *mut PlacementWindow,
    count: usize,
}

type PlacementCallback =
    unsafe extern "C" fn(*mut c_void, PlacementEffect, *mut PlacementData) -> c_int;

struct PlacementContext {
    context: *mut c_void,
    callback: PlacementCallback,
    data: PlacementData,
}

impl PlacementContext {
    fn apply(&mut self, effect: PlacementEffect) -> bool {
        // SAFETY: Both the callback and its context remain live throughout
        // placement, and C borrows the data only during the call.
        unsafe { (self.callback)(self.context, effect, &mut self.data) != 0 }
    }

    fn windows(&mut self) -> &mut [PlacementWindow] {
        if self.data.count == 0 {
            return &mut [];
        }
        // SAFETY: CollectWindows returned a live initialized array. C
        // cannot access it until the next callback or until placement ends.
        unsafe { core::slice::from_raw_parts_mut(self.data.windows, self.data.count) }
    }

    fn read_rect(&mut self, effect: PlacementEffect) -> Rectangle {
        self.apply(effect);
        self.data.rect
    }

    fn overlaps_focus(&mut self, (x, y): (c_int, c_int)) -> bool {
        if !self.apply(PlacementEffect::ReadFocusFrames) {
            return false;
        }
        let current = Rectangle {
            x,
            y,
            ..self.data.rect
        };
        let focus = self.data.focus.frame;
        current.width > 0
            && current.height > 0
            && focus.width > 0
            && focus.height > 0
            && current.overlaps(focus)
    }

    fn free_space(&mut self) -> Option<(c_int, c_int)> {
        if !self.apply(PlacementEffect::ReadFocusWorkArea) {
            return None;
        }
        most_free_space(
            self.data.rect,
            self.data.focus.frame,
            self.data.window_frame,
        )
    }

    fn avoid_second_modal(&mut self, position: (c_int, c_int)) -> (c_int, c_int) {
        use PlacementEffect::*;

        // Some second modal dialogs only declare themselves transient to
        // the main window, even when they are also modal to the focus window.
        if self.apply(CheckModalApplication) && self.overlaps_focus(position) {
            let position = self.free_space().unwrap_or(position);
            self.apply(MovedModal);
            position
        } else {
            position
        }
    }
}

fn place_window(state: WindowPlacement, context: &mut PlacementContext) -> (c_int, c_int) {
    use PlacementEffect::*;

    let window_type = state.window_type;
    let attributes = state.attributes;
    let mut position = (state.frame.x, state.frame.y);
    let dialog = matches!(window_type, DIALOG | MODAL_DIALOG);
    let denied_focus = attributes & DENIED_FOCUS != 0;
    let first_show = attributes & SHOWING_FIRST_TIME != 0;
    let second_modal = denied_focus && window_type == MODAL_DIALOG;

    if !matches!(window_type, NORMAL | DIALOG | MODAL_DIALOG | SPLASHSCREEN) {
        return position;
    }

    if context.apply(DisableWorkarounds) {
        if window_type == NORMAL && attributes & POSITION_USER != 0 {
            context.apply(HonorUserPosition);
            return position;
        }
    } else if attributes & (POSITION_USER | POSITION_PROGRAM) != 0 {
        context.apply(HonorPositionHints);
        if second_modal {
            position = context.avoid_second_modal(position);
        }
        return position;
    }

    let monitor = if first_show {
        PointerMonitor
    } else {
        WindowMonitor
    };
    if !context.apply(monitor) && !context.apply(PrimaryMonitor) {
        return position;
    }
    let origin = (context.data.rect.x, context.data.rect.y);
    let work_area = context.read_rect(ReadWorkArea);
    let size = (state.frame.width, state.frame.height);

    if (dialog || window_type == NORMAL && attributes & WAYLAND != 0) && context.apply(ReadParent) {
        position = transient_position(context.data.rect, size).unwrap_or(position);
        context.apply(CenteredOverParent);
        if second_modal {
            position = context.avoid_second_modal(position);
        }
    } else {
        context.apply(CollectWindows);
        let centered = dialog
            || window_type == SPLASHSCREEN
            || window_type == NORMAL && context.apply(CenterPreference);
        let fit = if centered {
            position = centered_position(work_area, size).unwrap_or(position);
            context.apply(CenteredOnMonitor);
            None
        } else {
            position = origin;
            let ltr = context.apply(ReadDirection);
            let area = context.read_rect(ReadFirstFitArea);
            first_fit(area, size, context.windows(), ltr)
        };
        position = fit
            .or_else(|| {
                let ltr = context.apply(ReadDirection);
                find_cascade(
                    work_area,
                    size,
                    context.windows(),
                    centered,
                    ltr,
                    state.titlebar_height,
                )
            })
            .unwrap_or(position);

        if denied_focus && context.overlaps_focus(position) {
            let focus = context.data.focus;
            let ltr = context.apply(ReadDirection);
            let area = context.read_rect(ReadFirstFitArea);
            position = first_fit(area, size, &[focus], ltr)
                .or_else(|| context.free_space())
                .unwrap_or(origin);
        }
    }

    if context.apply(AutoMaximizePreference) && first_show && attributes & CAN_MAXIMIZE != 0 {
        let window_area = i64::from(size.0) * i64::from(size.1);
        let area = i64::from(work_area.width) * i64::from(work_area.height);
        if window_area as f64 > area as f64 * MAX_UNMAXIMIZED_WINDOW_AREA {
            context.apply(QueueAutoMaximize);
        }
    }
    position
}

/// # Safety
///
/// The caller passes a live context and aligned, exclusive storage for the
/// placement. The callback may synchronously update the data record and
/// provide a GLib-owned array of initialized PlacementWindow values with its
/// length. The array must remain exclusively accessible to this call between
/// callbacks, fit in an allocation of at most isize::MAX bytes, and must not
/// alias the placement or the data record. The callback and any invocations
/// it makes must not retain or reenter with the same placement or data.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_place_window(
    context: *mut c_void,
    state: *mut WindowPlacement,
    callback: PlacementCallback,
) {
    let mut context = PlacementContext {
        context,
        callback,
        data: PlacementData {
            rect: Rectangle::default(),
            focus: PlacementWindow {
                frame: Rectangle::default(),
                window_type: NORMAL,
            },
            window_frame: Rectangle::default(),
            windows: ptr::null_mut(),
            count: 0,
        },
    };
    // SAFETY: The caller guarantees that state is initialized and exclusive.
    let state = unsafe { &mut *state };
    (state.frame.x, state.frame.y) = place_window(*state, &mut context);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: c_int, y: c_int, width: c_int, height: c_int) -> Rectangle {
        Rectangle {
            x,
            y,
            width,
            height,
        }
    }

    fn window(frame: Rectangle, blocks: bool) -> PlacementWindow {
        PlacementWindow {
            frame,
            window_type: if blocks { NORMAL } else { DIALOG },
        }
    }

    #[test]
    fn centers_a_grid_within_a_work_area_with_a_negative_origin() {
        let area = rect(-101, -30, 101, 80);
        assert_eq!(first_fit(area, (20, 20), &[], true), Some((-93, -25)));
        assert_eq!(first_fit(area, (20, 20), &[], false), Some((-28, -25)));
    }

    #[test]
    fn places_below_a_window_before_trying_its_side() {
        let area = rect(0, 0, 100, 100);
        let windows = [window(rect(0, 0, 40, 40), true)];
        assert_eq!(first_fit(area, (40, 40), &windows, true), Some((0, 40)));
    }

    #[test]
    fn a_non_overlapping_window_type_can_still_supply_a_candidate() {
        let area = rect(0, 0, 100, 100);
        let windows = [
            window(rect(0, 0, 100, 100), false),
            window(rect(0, 0, 70, 100), true),
            window(rect(70, 34, 30, 22), false),
        ];
        assert_eq!(first_fit(area, (30, 30), &windows, true), Some((70, 56)));
    }

    #[test]
    fn equal_frame_origins_keep_input_order() {
        let area = rect(0, 0, 100, 100);
        let windows = [
            window(rect(0, 0, 20, 40), false),
            window(rect(0, 0, 20, 75), true),
        ];
        assert_eq!(first_fit(area, (30, 20), &windows, true), Some((0, 75)));

        let windows = [
            window(rect(0, 0, 20, 40), true),
            window(rect(0, 0, 20, 75), false),
        ];
        assert_eq!(first_fit(area, (30, 20), &windows, true), Some((0, 40)));
        assert_eq!(first_fit(area, (30, 20), &windows, false), Some((67, 5)));
    }

    #[test]
    fn returns_no_fit_when_the_work_area_is_full() {
        let area = rect(0, 0, 64, 64);
        let windows = [window(area, true)];
        assert_eq!(first_fit(area, (32, 32), &windows, true), None);
        assert_eq!(first_fit(area, (32, 32), &windows, false), None);
    }

    #[test]
    fn transient_position_keeps_upstream_odd_pixel_rounding() {
        let parent = rect(-100, 20, 201, 111);
        assert_eq!(transient_position(parent, (100, 50)), Some((-50, 40)));
        assert_eq!(transient_position(parent, (202, 115)), Some((-101, 19)));
    }

    #[test]
    fn cascade_starts_a_new_column_when_the_diagonal_runs_out_of_space() {
        let area = rect(0, 0, 180, 180);
        let sorted = [
            window(rect(0, 0, 100, 100), true),
            window(rect(50, 50, 100, 100), true),
        ];
        assert_eq!(
            cascade_position(area, (100, 100), &sorted, false, true, 50),
            Some((50, 0))
        );

        let area = rect(-110, 20, 200, 180);
        let sorted = [
            window(rect(-10, 20, 100, 100), true),
            window(rect(-60, 70, 100, 100), true),
        ];
        assert_eq!(
            cascade_position(area, (100, 100), &sorted, false, false, 50),
            Some((-60, 20))
        );
    }

    #[test]
    fn cascade_uses_a_strict_fuzz_threshold() {
        let area = rect(0, 0, 300, 180);
        let sorted = [window(rect(15, 0, 100, 100), true)];
        assert_eq!(
            cascade_position(area, (100, 100), &sorted, false, true, 50),
            Some((0, 0))
        );
        let sorted = [window(rect(14, 0, 100, 100), true)];
        assert_eq!(
            cascade_position(area, (100, 100), &sorted, false, true, 50),
            Some((64, 50))
        );
    }

    #[test]
    fn centered_cascade_retains_the_original_vertical_origin_clamp() {
        let area = rect(200, -100, 201, 201);
        assert_eq!(
            cascade_position(area, (100, 100), &[], true, true, 50),
            Some((250, 0))
        );
    }

    #[test]
    fn a_zero_width_frame_does_not_obstruct_first_fit() {
        let area = rect(0, 0, 100, 100);
        let windows = [window(rect(15, 0, 0, 100), true)];
        assert_eq!(first_fit(area, (40, 40), &windows, true), Some((9, 6)));
    }

    #[test]
    fn free_space_prefers_the_left_side_when_equal_areas_are_visible() {
        let area = rect(0, 0, 240, 240);
        let focus = rect(90, 90, 60, 60);
        let window = rect(0, 0, 40, 40);
        assert_eq!(most_free_space(area, focus, window), Some((50, 90)));
    }

    #[test]
    fn free_space_keeps_a_partial_fit_inside_the_chosen_monitor_edge() {
        let area = rect(-20, -30, 100, 100);
        let focus = rect(-50, -40, 95, 160);
        let window = rect(0, 0, 40, 20);
        assert_eq!(most_free_space(area, focus, window), Some((40, -40)));
    }

    #[test]
    fn free_space_leaves_position_unchanged_around_a_maximized_window() {
        let area = rect(0, 0, 240, 240);
        let window = rect(0, 0, 40, 40);
        assert_eq!(most_free_space(area, area, window), None);
    }
}
