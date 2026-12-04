// SPDX-License-Identifier: GPL-2.0-or-later
// See src/backends/meta-monitor-manager.c for the upstream copyright notices.
// Port of the rectangle-based logical monitor selection in Mutter 51.1.

use crate::geometry::Rectangle;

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
