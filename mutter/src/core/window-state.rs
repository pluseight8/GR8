// SPDX-License-Identifier: GPL-2.0-or-later
// Port of window state decisions from Mutter 51.1. Upstream copyright
// notices are retained in window.c and meta-window-config.c.

use crate::geometry::Rectangle;
use core::ffi::{c_int, c_uint};

#[path = "window-feature-policy.rs"]
mod window_feature_policy;

#[path = "window-identity-metadata.rs"]
mod window_identity_metadata;

#[path = "window-startup.rs"]
mod window_startup;

#[path = "window-gtk-identity.rs"]
mod window_gtk_identity;
#[path = "window-sandboxed-id.rs"]
mod window_sandboxed_id;

#[path = "window-first-show.rs"]
mod window_first_show;

#[path = "window-frame-transitions.rs"]
mod window_frame_transitions;

#[path = "window-transient.rs"]
mod window_transient;

#[path = "window-auto-maximize.rs"]
mod window_auto_maximize;

#[path = "window-close-dialog.rs"]
mod window_close_dialog;

#[path = "window-external-constraints.rs"]
mod window_external_constraints;

#[path = "window-mapped-inhibition.rs"]
mod window_mapped_inhibition;

#[path = "window-metadata.rs"]
pub(super) mod window_metadata;

// Meson enables the private owner only when its XWayland adapter is built.
#[cfg(any(test, gr8_xwayland))]
#[path = "../x11/client-machine.rs"]
mod x11_client_machine;

#[cfg(any(test, gr8_xwayland))]
#[path = "../x11/group-owner.rs"]
mod x11_group_owner;
#[cfg(any(test, gr8_xwayland))]
#[path = "../x11/session-hints.rs"]
mod x11_session_hints;

#[path = "window-presentation.rs"]
mod window_presentation;

#[path = "window-queue.rs"]
mod window_queue;

#[path = "window-restore-geometry.rs"]
pub(super) mod window_restore_geometry;

#[path = "window-suspend-state.rs"]
mod window_suspend_state;

#[path = "window-unmanage.rs"]
mod window_unmanage;

const HORIZONTAL: c_uint = 1;
const VERTICAL: c_uint = 2;
const BOTH: c_uint = HORIZONTAL | VERTICAL;
const TILE_NONE: c_uint = 0;
const TILE_LEFT: c_uint = 1;
const TILE_RIGHT: c_uint = 2;
const TILE_MAXIMIZED: c_uint = 3;
const MAX_UNMAXIMIZED_WINDOW_AREA: f64 = 0.8;

// SAFETY: Linux libm provides these scalar C signatures for all f64 values.
#[link(name = "m")]
unsafe extern "C" {
    safe fn sqrt(value: f64) -> f64;
    safe fn round(value: f64) -> f64;
}

fn restore_maximized_frame(
    mut frame: Rectangle,
    mut saved: Rectangle,
    work: Rectangle,
    min_width: c_int,
    min_height: c_int,
    axes: c_uint,
) -> Rectangle {
    let area = |rect: Rectangle| i64::from(rect.width) * i64::from(rect.height);
    if axes & BOTH == BOTH && area(saved) as f64 > area(work) as f64 * MAX_UNMAXIMIZED_WINDOW_AREA {
        let scale = sqrt(MAX_UNMAXIMIZED_WINDOW_AREA);
        // Mutter rounds the aspect and the dependent dimension in f32.
        if saved.width > saved.height {
            let aspect = saved.height as f32 / saved.width as f32;
            saved.width = (f64::from(work.width) * scale).max(f64::from(min_width)) as c_int;
            saved.height = (saved.width as f32 * aspect).max(min_height as f32) as c_int;
        } else {
            let aspect = saved.width as f32 / saved.height as f32;
            saved.height = (f64::from(work.height) * scale).max(f64::from(min_height)) as c_int;
            saved.width = (saved.height as f32 * aspect).max(min_width as f32) as c_int;
        }
    }

    if axes & HORIZONTAL != 0 {
        frame.x = saved.x;
        frame.width = saved.width;
    }
    if axes & VERTICAL != 0 {
        frame.y = saved.y;
        frame.height = saved.height;
    }
    frame
}

fn tile_window_area(mut work: Rectangle, fraction: f64, mode: c_uint) -> Rectangle {
    let width = round(f64::from(work.width) * fraction) as c_int;
    if mode == TILE_RIGHT {
        let right = work.right() - i64::from(width);
        work.x = right.clamp(i64::from(c_int::MIN), i64::from(c_int::MAX)) as c_int;
    }
    work.width = width;
    work
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct WindowEdgeConstraints {
    top: c_uint,
    right: c_uint,
    bottom: c_uint,
    left: c_uint,
}

const _: () = {
    assert!(core::mem::size_of::<WindowEdgeConstraints>() == core::mem::size_of::<[c_uint; 4]>());
    assert!(core::mem::align_of::<WindowEdgeConstraints>() == core::mem::align_of::<[c_uint; 4]>());
};

/// # Safety
/// The window constructor exclusively owns the aligned storage.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_edge_constraints_init(edges: *mut WindowEdgeConstraints) {
    // SAFETY: Construction owns the uninitialized storage.
    unsafe { edges.write(WindowEdgeConstraints::default()) };
}

/// # Safety
/// The caller supplies live state on the window's compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_edge_constraints_read(
    edges: *const WindowEdgeConstraints,
) -> WindowEdgeConstraints {
    // SAFETY: The owner remains live through this synchronous copy.
    unsafe { *edges }
}

/// # Safety
/// The caller owns the live edge storage on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_edge_constraints_update(
    edges: *mut WindowEdgeConstraints,
    tile_mode: c_uint,
    maximize: c_uint,
    has_match: c_int,
) {
    const NONE: c_uint = 0;
    const WINDOW: c_uint = 1;
    const MONITOR: c_uint = 2;
    let shared = if has_match != 0 { WINDOW } else { NONE };
    let [mut top, mut right, mut bottom, mut left] = match tile_mode {
        TILE_NONE => [NONE; 4],
        TILE_MAXIMIZED => [MONITOR; 4],
        TILE_LEFT => [MONITOR, shared, MONITOR, MONITOR],
        TILE_RIGHT => [MONITOR, MONITOR, MONITOR, shared],
        _ => {
            // SAFETY: Unknown modes preserve the live owner's prior values.
            let current = unsafe { *edges };
            [current.top, current.right, current.bottom, current.left]
        }
    };

    if maximize & VERTICAL != 0 {
        top = MONITOR;
        bottom = MONITOR;
    }
    if maximize & HORIZONTAL != 0 {
        left = MONITOR;
        right = MONITOR;
    }
    // SAFETY: The caller guarantees writable aligned storage for all edges.
    unsafe {
        edges.write(WindowEdgeConstraints {
            top,
            right,
            bottom,
            left,
        })
    };
}

#[derive(Clone, Copy)]
#[repr(C)]
struct RestoreGeometry {
    frame: Rectangle,
    saved: Rectangle,
    work_area: Rectangle,
    unconstrained: Rectangle,
    min_width: c_int,
    min_height: c_int,
    axes: c_uint,
    placed: c_int,
    unconstrained_valid: c_int,
    restore_fullscreen: c_int,
}

/// # Safety
///
/// The caller provides an initialized, aligned snapshot and an aligned
/// writable rectangle. The output may alias a rectangle in the snapshot.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_plan_restore_geometry(
    input: *const RestoreGeometry,
    output: *mut Rectangle,
) -> c_uint {
    const PLACE: c_uint = 1;
    const RECT_INVALID: c_uint = 2;
    const HAS_SIZE: c_uint = 4;

    // SAFETY: Copy the snapshot before writing potentially aliased storage.
    let input = unsafe { input.read() };
    let use_unconstrained =
        input.placed == 0 && input.unconstrained.width != 0 && input.unconstrained.height != 0;
    let mut flags = 0;
    let target = if use_unconstrained {
        flags |= PLACE;
        if input.unconstrained_valid == 0 {
            flags |= RECT_INVALID;
        }
        input.unconstrained
    } else if input.restore_fullscreen != 0 {
        input.saved
    } else {
        restore_maximized_frame(
            input.frame,
            input.saved,
            input.work_area,
            input.min_width,
            input.min_height,
            input.axes,
        )
    };
    if target.width > 0 && target.height > 0 {
        flags |= HAS_SIZE;
    }

    // SAFETY: The caller provides writable aligned rectangle storage.
    unsafe { output.write(target) };
    flags
}

/// # Safety
///
/// The work area is readable and the output is writable. Both point to
/// aligned rectangles. The output may alias the work area.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_tile_window_area(
    work: *const Rectangle,
    fraction: f64,
    mode: c_uint,
    output: *mut Rectangle,
) {
    // SAFETY: The caller provides both locations. Read before writing.
    let area = tile_window_area(unsafe { work.read() }, fraction, mode);
    // SAFETY: No borrowed input is used after the write.
    unsafe { output.write(area) };
}

#[unsafe(no_mangle)]
extern "C" fn gr8_tile_fraction(
    mode: c_uint,
    old_mode: c_uint,
    fraction: f64,
    has_match: c_int,
    match_fraction: f64,
    was_tiled: c_int,
) -> f64 {
    if mode == TILE_NONE {
        -1.0
    } else if mode == TILE_MAXIMIZED {
        1.0
    } else if has_match != 0 {
        1.0 - match_fraction
    } else if was_tiled != 0 {
        if mode == old_mode {
            fraction
        } else {
            1.0 - fraction
        }
    } else {
        0.5
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn publishes_edges_for_each_transition() {
        let mut edges = core::mem::MaybeUninit::uninit();
        // SAFETY: This test exclusively owns the uninitialized storage.
        unsafe { gr8_window_edge_constraints_init(edges.as_mut_ptr()) };
        let mut observed = |tile, maximize, matched| {
            // SAFETY: The owner is initialized before the first update and is
            // live for all subsequent, callback-free calls.
            unsafe {
                gr8_window_edge_constraints_update(edges.as_mut_ptr(), tile, maximize, matched);
                gr8_window_edge_constraints_read(edges.as_ptr())
            }
        };
        assert_eq!(observed(TILE_LEFT, VERTICAL, 1).right, 1);
        assert_eq!(observed(TILE_LEFT, VERTICAL, 0).right, 0);
        assert_eq!(observed(TILE_RIGHT, VERTICAL, 1).left, 1);
        assert_eq!(observed(TILE_RIGHT, HORIZONTAL, 1).left, 2);
        assert_eq!(observed(c_uint::MAX, VERTICAL, 0).left, 2);
        assert_eq!(observed(TILE_NONE, 0, 0), WindowEdgeConstraints::default());
    }

    fn rect(x: i32, y: i32, width: i32, height: i32) -> Rectangle {
        Rectangle {
            x,
            y,
            width,
            height,
        }
    }

    #[test]
    fn restoring_one_axis_keeps_the_other_axis() {
        let frame = rect(-800, 30, 800, 970);
        let saved = rect(-610, 85, 460, 310);
        assert_eq!(
            restore_maximized_frame(frame, saved, frame, 40, 40, HORIZONTAL),
            rect(-610, 30, 460, 970)
        );
        assert_eq!(
            restore_maximized_frame(frame, saved, frame, 40, 40, VERTICAL),
            rect(-800, 85, 800, 310)
        );
    }

    #[test]
    fn odd_tile_width_rounds_up_and_right_tile_keeps_its_edge() {
        let work = rect(-1025, 37, 1025, 605);
        assert_eq!(
            tile_window_area(work, 0.5, TILE_RIGHT),
            rect(-513, 37, 513, 605)
        );
    }
}
