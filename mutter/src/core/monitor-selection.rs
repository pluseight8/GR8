// SPDX-License-Identifier: GPL-2.0-or-later
// See src/backends/meta-monitor-manager.c for the upstream copyright notices.
// Port of the rectangle-based logical monitor selection in Mutter 51.1.

use crate::geometry::Rectangle;
use core::ffi::c_void;

#[derive(Clone, Copy)]
#[repr(C)]
struct MonitorGeometry {
    bounds: Rectangle,
    scale: f32,
}

fn select_monitor(rect: Rectangle, monitors: &[MonitorGeometry]) -> Option<usize> {
    let center_x = (i64::from(rect.x) + i64::from(rect.width / 2)) as f32;
    let center_y = (i64::from(rect.y) + i64::from(rect.height / 2)) as f32;
    let mut best = None;
    let mut best_area = 0;
    for (index, monitor) in monitors.iter().enumerate() {
        let bounds = monitor.bounds;
        // The original integer containment call compares in f32.
        if center_x >= bounds.x as f32
            && center_y >= bounds.y as f32
            && center_x < bounds.right() as f32
            && center_y < bounds.bottom() as f32
        {
            return Some(index);
        }
        if let Some((width, height)) = intersection_extents(bounds, rect) {
            // Mtk's rectangle area clamps unrepresentable C int products.
            let area = (width * height).min(i64::from(i32::MAX));
            if area > best_area {
                best = Some(index);
                best_area = area;
            }
        }
    }
    best
}

fn select_highest_scale(rect: Rectangle, monitors: &[MonitorGeometry]) -> Option<usize> {
    let mut best = None;
    let mut best_scale = 0.0;
    for (index, monitor) in monitors.iter().enumerate() {
        if monitor.scale > best_scale && intersection_extents(monitor.bounds, rect).is_some() {
            best = Some(index);
            best_scale = monitor.scale;
        }
    }
    best
}

#[derive(Clone, Copy)]
enum Direction {
    Up,
    Down,
    Left,
    Right,
}

fn select_neighbor(
    origin: Rectangle,
    monitors: &[MonitorGeometry],
    direction: Direction,
) -> Option<usize> {
    monitors.iter().position(|monitor| {
        let candidate = monitor.bounds;
        // A corner touch alone is insufficient. A shared edge also needs
        // overlap on the perpendicular axis.
        match direction {
            Direction::Up => {
                candidate.bottom() == i64::from(origin.y) && origin.overlaps_horizontally(candidate)
            }
            Direction::Down => {
                origin.bottom() == i64::from(candidate.y) && origin.overlaps_horizontally(candidate)
            }
            Direction::Left => {
                candidate.right() == i64::from(origin.x) && origin.overlaps_vertically(candidate)
            }
            Direction::Right => {
                origin.right() == i64::from(candidate.x) && origin.overlaps_vertically(candidate)
            }
        }
    })
}

fn intersection_extents(a: Rectangle, b: Rectangle) -> Option<(i64, i64)> {
    let width = a.right().min(b.right()) - i64::from(a.x.max(b.x));
    let height = a.bottom().min(b.bottom()) - i64::from(a.y.max(b.y));
    (width > 0 && height > 0).then_some((width, height))
}

// GLib's public GList layout. The monitor manager owns the list and its data.
#[repr(C)]
struct MonitorList {
    monitor: *mut c_void,
    next: *const Self,
    _prev: *const Self,
}

/// # Safety
///
/// The list must be null or a valid GList of live logical monitors. The
/// compositor thread keeps it immutable for this call. Current and target
/// are used only for pointer comparison and may refer to retired monitors.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_choose_work_area_monitor(
    mut list: *const MonitorList,
    current: *mut c_void,
    target: *mut c_void,
) -> *mut c_void {
    let mut live_target = core::ptr::null_mut();
    // SAFETY: Each node belongs to the borrowed list. No callback can change it.
    while let Some(node) = unsafe { list.as_ref() } {
        if node.monitor == current {
            return current;
        }
        if node.monitor == target {
            live_target = target;
        }
        list = node.next;
    }
    live_target
}

/// # Safety
///
/// The rectangle is readable and aligned. When count is nonzero, monitors
/// points to that many initialized records in one aligned allocation. C
/// keeps both inputs alive and immutable throughout the call.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_choose_monitor(
    rect: *const Rectangle,
    monitors: *const MonitorGeometry,
    count: usize,
    query: i32,
) -> usize {
    if count == 0 {
        return count;
    }
    // SAFETY: The caller provides both initialized inputs. Copy the rectangle
    // and borrow the live monitor snapshot only for the duration of this call.
    let (rect, monitors) = unsafe { (*rect, core::slice::from_raw_parts(monitors, count)) };
    match query {
        0 => select_monitor(rect, monitors),
        1 => select_highest_scale(rect, monitors),
        2 => select_neighbor(rect, monitors, Direction::Up),
        3 => select_neighbor(rect, monitors, Direction::Down),
        4 => select_neighbor(rect, monitors, Direction::Left),
        5 => select_neighbor(rect, monitors, Direction::Right),
        _ => None,
    }
    .unwrap_or(count)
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
    fn work_area_uses_live_identity_during_monitor_replacement() {
        let absent = core::ptr::null_mut();
        let mut retired = 0u8;
        let mut replacement = 0u8;
        let mut retained = 0u8;
        let retired = (&mut retired as *mut u8).cast();
        let replacement = (&mut replacement as *mut u8).cast();
        let retained = (&mut retained as *mut u8).cast();
        let tail = MonitorList {
            monitor: retained,
            next: core::ptr::null(),
            _prev: core::ptr::null(),
        };
        let head = MonitorList {
            monitor: replacement,
            next: &tail,
            _prev: core::ptr::null(),
        };

        // SAFETY: The nodes and all identities remain live for these calls.
        unsafe {
            assert_eq!(
                gr8_choose_work_area_monitor(&head, retained, replacement),
                retained
            );
            assert_eq!(
                gr8_choose_work_area_monitor(&head, retired, replacement),
                replacement
            );
            assert_eq!(
                gr8_choose_work_area_monitor(&head, retired, retired),
                absent
            );
            assert_eq!(
                gr8_choose_work_area_monitor(core::ptr::null(), retained, replacement),
                absent
            );
        }
    }

    #[test]
    fn center_wins_over_intersection_and_scale() {
        let wide = MonitorGeometry {
            bounds: rect(0, 0, 1500, 400),
            scale: 1.5,
        };
        let tall = MonitorGeometry {
            bounds: rect(500, 400, 600, 400),
            scale: 1.25,
        };
        let span = rect(0, 0, 1500, 900);
        assert_eq!(select_monitor(span, &[wide, tall]), Some(1));
        assert_eq!(select_highest_scale(span, &[wide, tall]), Some(0));
    }

    #[test]
    fn equal_intersections_keep_list_order_with_a_center_in_the_gap() {
        let left = MonitorGeometry {
            bounds: rect(-150, 0, 100, 100),
            scale: 1.25,
        };
        let right = MonitorGeometry {
            bounds: rect(50, 0, 100, 100),
            scale: 1.25,
        };
        let span = rect(-125, 10, 250, 80);
        assert_eq!(select_monitor(span, &[left, right]), Some(0));
        assert_eq!(select_highest_scale(span, &[left, right]), Some(0));
        assert_eq!(select_monitor(rect(0, 0, 1, 1), &[left, right]), None);
        assert_eq!(
            select_highest_scale(rect(49, 0, 1, 1), &[left, right]),
            None
        );
    }

    #[test]
    fn half_open_boundary_and_empty_window_keep_upstream_behavior() {
        let monitors = [
            MonitorGeometry {
                bounds: rect(0, 0, 101, 100),
                scale: 1.0,
            },
            MonitorGeometry {
                bounds: rect(101, 0, 100, 100),
                scale: 1.25,
            },
        ];
        let point = rect(101, 13, 0, 0);
        assert_eq!(select_monitor(point, &monitors), Some(1));
        assert_eq!(select_highest_scale(point, &monitors), None);
    }
}
