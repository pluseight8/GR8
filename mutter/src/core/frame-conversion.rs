// SPDX-License-Identifier: GPL-2.0-or-later
// See src/core/window.c for the upstream copyright notices.

use crate::constraint_geometry::{GravityAnchor, gravity_anchors};
use crate::geometry::Rectangle;
use core::ffi::{c_int, c_uint};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub(super) struct FrameBorder {
    pub(super) left: i16,
    pub(super) right: i16,
    pub(super) top: i16,
    pub(super) bottom: i16,
}

fn apply_extents(
    source: Rectangle,
    border: FrameBorder,
    inset: bool,
    preserve_unbounded_size: bool,
) -> Rectangle {
    let sign = if inset { 1 } else { -1 };
    let left = i32::from(border.left) * sign;
    let top = i32::from(border.top) * sign;
    let right = i32::from(border.right) * sign;
    let bottom = i32::from(border.bottom) * sign;
    let size = |length: i32, offset| {
        if preserve_unbounded_size && length == i32::MAX {
            length
        } else {
            length.saturating_sub(offset)
        }
    };
    Rectangle {
        x: source.x.saturating_add(left),
        y: source.y.saturating_add(top),
        width: size(source.width, left + right),
        height: size(source.height, top + bottom),
    }
}

/// # Safety
///
/// With a non-null output, both inputs are aligned and readable for this
/// synchronous call, and output is aligned and writable. The source rectangle
/// may alias output. The border values use Mutter's MetaFrameBorder layout.
#[unsafe(no_mangle)]
pub(super) unsafe extern "C" fn gr8_convert_frame_geometry(
    source: *const Rectangle,
    border: *const FrameBorder,
    operation: c_int,
    server_decorated: c_int,
    output: *mut Rectangle,
) {
    const CLIENT_TO_FRAME: c_int = 0;
    const FRAME_TO_CLIENT: c_int = 1;
    const FRAME_TO_BUFFER: c_int = 2;
    const BUFFER_TO_CLIENT_AREA: c_int = 3;
    const BUFFER_INSET: c_int = 4;

    if output.is_null() {
        return;
    }
    // SAFETY: Copy both inputs before writing so that an aliased source
    // rectangle is safe for in-place conversion.
    let (source, border) = unsafe { (source.read(), border.read()) };
    let converted = match operation {
        // Only client-to-frame preserves the infinity sentinel used by
        // geometry constraints when converting maximum size hints.
        CLIENT_TO_FRAME => apply_extents(source, border, server_decorated == 0, true),
        FRAME_TO_CLIENT => apply_extents(source, border, server_decorated != 0, false),
        FRAME_TO_BUFFER => apply_extents(source, border, false, false),
        BUFFER_TO_CLIENT_AREA => apply_extents(
            Rectangle {
                x: 0,
                y: 0,
                ..source
            },
            border,
            true,
            false,
        ),
        BUFFER_INSET => apply_extents(source, border, true, false),
        _ => return,
    };
    // SAFETY: Non-null output is writable under the caller's contract.
    unsafe { output.write(converted) };
}

fn x11_gravity_position(
    origin: c_int,
    client_length: c_int,
    leading: i16,
    trailing: i16,
    border_width: c_int,
    anchor: GravityAnchor,
) -> c_int {
    let client_length = i64::from(client_length);
    let border_width = i64::from(border_width);
    let leading = i64::from(leading);
    let frame_length = client_length + leading + i64::from(trailing);
    // Apply the ICCCM reference point measured from the client's outer
    // rectangle, then translate from the frame origin to the client origin.
    let offset = match anchor {
        GravityAnchor::Leading => 0,
        GravityAnchor::Center => client_length / 2 + border_width - frame_length / 2,
        GravityAnchor::Trailing => client_length + border_width * 2 - frame_length,
    };
    (i64::from(origin) + offset + leading).clamp(i64::from(c_int::MIN), i64::from(c_int::MAX))
        as c_int
}

/// # Safety
///
/// The rectangle is aligned, initialized and writable. The visible borders
/// are aligned and readable for this synchronous call.
#[unsafe(no_mangle)]
pub(super) unsafe extern "C" fn gr8_adjust_x11_gravity(
    rect: *mut Rectangle,
    visible: *const FrameBorder,
    border_width: c_int,
    assume_border: c_int,
    gravity: c_uint,
) {
    const STATIC_GRAVITY: c_uint = 10;

    if gravity == STATIC_GRAVITY {
        return;
    }

    // SAFETY: Both inputs are live and copied before updating the rectangle.
    let (mut client, visible) = unsafe { (rect.read(), visible.read()) };
    let border_width = if assume_border != 0 { border_width } else { 0 };
    let (horizontal, vertical) = gravity_anchors(gravity);
    client.x = x11_gravity_position(
        client.x,
        client.width,
        visible.left,
        visible.right,
        border_width,
        horizontal,
    );
    client.y = x11_gravity_position(
        client.y,
        client.height,
        visible.top,
        visible.bottom,
        border_width,
        vertical,
    );
    // SAFETY: The caller provided a writable rectangle.
    unsafe { rect.write(client) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outsets_clamp_coordinates_and_sizes_outside_c_int() {
        let frame = Rectangle {
            x: i32::MIN,
            y: i32::MAX,
            width: i32::MAX,
            height: i32::MAX,
        };
        let border = FrameBorder {
            left: 16,
            right: 4,
            top: -5,
            bottom: 9,
        };
        assert_eq!(apply_extents(frame, border, false, false), frame);
    }
}
