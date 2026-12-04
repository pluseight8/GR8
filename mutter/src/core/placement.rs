// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2001 Havoc Pennington
// Copyright (C) 2002, 2003 Red Hat, Inc.
// Copyright (C) 2003 Rob Adams
// Copyright (C) 2005 Elijah Newren
//
// Geometry port from Mutter 51.1 src/core/place.c.

use crate::geometry::Rectangle;
use core::ffi::{c_int, c_void};

#[derive(Clone, Copy)]
#[repr(C)]
pub(crate) struct PlacementWindow {
    frame: Rectangle,
    blocks: c_int,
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
                window.blocks != 0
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

/// # Safety
///
/// The caller passes readable work-area, focus and window rectangles and
/// writable output integers, all aligned and valid for the duration.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn gr8_mtk_find_most_free_space(
    area: *const Rectangle,
    focus: *const Rectangle,
    window: *const Rectangle,
    x: *mut c_int,
    y: *mut c_int,
) {
    // SAFETY: The caller provides three readable rectangles. Copy them
    // before writing the outputs.
    let (area, focus, window) = unsafe { (*area, *focus, *window) };
    if let Some((new_x, new_y)) = most_free_space(area, focus, window) {
        // SAFETY: The caller provides writable storage for both outputs.
        unsafe {
            x.write(new_x);
            y.write(new_y);
        }
    }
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
    // live CascadeOrder passed by gr8_mtk_find_next_cascade. None are mutated.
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

/// # Safety
///
/// The work area and output integers must be aligned, non-null and valid
/// throughout the call. If count is nonzero, windows must point to count
/// initialized, writable records in a single allocation. The work area,
/// windows and outputs must occupy disjoint storage.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn gr8_mtk_find_next_cascade(
    area: *const Rectangle,
    width: c_int,
    height: c_int,
    windows: *mut PlacementWindow,
    count: usize,
    centered: c_int,
    ltr: c_int,
    titlebar_height: c_int,
    x: *mut c_int,
    y: *mut c_int,
) {
    let Ok(sort_count) = c_int::try_from(count) else {
        return;
    };
    // SAFETY: The caller provides a readable work area.
    let area = unsafe { *area };
    let (centered, ltr) = (centered != 0, ltr != 0);
    let mut order = CascadeOrder {
        area,
        width,
        height,
        centered,
        ltr,
    };
    if count > 1 {
        // SAFETY: GLib receives the valid mutable array from C. The comparator
        // borrows its elements and the call-local order only while sorting.
        unsafe {
            g_qsort_with_data(
                windows.cast(),
                sort_count,
                core::mem::size_of::<PlacementWindow>(),
                compare_cascade_windows,
                (&mut order as *mut CascadeOrder).cast(),
            );
        }
    }

    // The empty case accepts null and never constructs a slice from it.
    let sorted = if count == 0 {
        &[]
    } else {
        // SAFETY: The caller provides initialized storage for count elements.
        unsafe { core::slice::from_raw_parts(windows, count) }
    };
    if let Some((new_x, new_y)) = cascade_position(
        area,
        (width, height),
        sorted,
        centered,
        ltr,
        titlebar_height,
    ) {
        // SAFETY: The caller provides valid writable output integers.
        unsafe {
            x.write(new_x);
            y.write(new_y);
        }
    }
}

/// # Safety
///
/// The caller passes a non-null work area, `count` initialized window records
/// in a single allocation when count is nonzero, and writable output integers.
/// All non-null addresses must be aligned for their type and valid during the
/// call. Input records and output integers must occupy disjoint storage.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn gr8_mtk_find_first_fit(
    area: *const Rectangle,
    width: c_int,
    height: c_int,
    windows: *const PlacementWindow,
    count: usize,
    ltr: c_int,
    x: *mut c_int,
    y: *mut c_int,
) -> c_int {
    // SAFETY: The caller provides the required allocations. An empty slice
    // does not access the window pointer, which can be null in that case.
    let (area, windows) = unsafe {
        let windows = if count == 0 {
            &[]
        } else {
            core::slice::from_raw_parts(windows, count)
        };
        (*area, windows)
    };
    if let Some((new_x, new_y)) = first_fit(area, (width, height), windows, ltr != 0) {
        // SAFETY: The caller provides writable x and y integers. No reference
        // to the input storage can alias either output.
        unsafe {
            x.write(new_x);
            y.write(new_y);
        }
        1
    } else {
        0
    }
}

/// # Safety
///
/// The caller passes a readable parent rectangle and writable output
/// integers, aligned for their types and valid throughout the call.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn gr8_mtk_place_transient(
    parent: *const Rectangle,
    width: c_int,
    height: c_int,
    x: *mut c_int,
    y: *mut c_int,
) -> c_int {
    // SAFETY: The caller provides a readable parent rectangle. Copy it
    // before writing the outputs.
    let parent = unsafe { *parent };
    if let Some((new_x, new_y)) = transient_position(parent, (width, height)) {
        // SAFETY: The caller provides writable storage for both outputs.
        unsafe {
            x.write(new_x);
            y.write(new_y);
        }
        1
    } else {
        0
    }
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
            blocks: c_int::from(blocks),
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
