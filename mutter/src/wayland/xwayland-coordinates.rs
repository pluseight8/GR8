// SPDX-License-Identifier: GPL-2.0-or-later
// Mutter 51.1 XWayland coordinate conversion. Upstream notices remain in meta-window-xwayland.c.

use core::ffi::{c_float, c_int};

// SAFETY: Linux libm provides these scalar C signatures for all floats.
#[link(name = "m")]
unsafe extern "C" {
    safe fn floorf(value: c_float) -> c_float;
    safe fn ceilf(value: c_float) -> c_float;
    safe fn roundf(value: c_float) -> c_float;
}

#[repr(C)]
struct Viewport {
    source: [f32; 2],
    destination: [c_int; 2],
    buffer: [c_int; 2],
    surface_scale: c_int,
    has_source: c_int,
    rotated: c_int,
}

impl Viewport {
    fn scale(&self, axis: usize) -> f32 {
        let source_axis = if self.rotated == 0 { axis } else { 1 - axis };
        let pixels = self.destination[axis] as f32;
        if self.has_source != 0 {
            pixels / self.source[source_axis]
        } else {
            pixels * self.surface_scale as f32 / self.buffer[source_axis] as f32
        }
    }
}

fn base_scale(xwayland_scale: c_int, to_stage: c_int) -> f32 {
    if to_stage != 0 {
        1.0 / xwayland_scale as f32
    } else {
        xwayland_scale as f32
    }
}

/// SAFETY: Non-null outputs may be written on the compositor thread. The
/// rounding value uses the native Mtk strategy enumeration.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_xwayland_convert_point(
    x: c_int,
    y: c_int,
    xwayland_scale: c_int,
    rounding: c_int,
    to_stage: c_int,
    out_x: *mut c_int,
    out_y: *mut c_int,
) -> c_int {
    if out_x.is_null() && out_y.is_null() {
        return 1;
    }
    let round: extern "C" fn(c_float) -> c_float = match rounding {
        0 => floorf,
        1 => ceilf,
        2 => roundf,
        _ => return 0,
    };
    let scale = base_scale(xwayland_scale, to_stage);
    for (input, output) in [(x, out_x), (y, out_y)] {
        if !output.is_null() {
            // SAFETY: The caller provides writable storage for this requested axis.
            unsafe { output.write(round(input as f32 * scale) as c_int) };
        }
    }
    1
}

/// SAFETY: A non-null viewport is an initialized snapshot. Non-null outputs
/// may be written on the compositor thread and remain live until return.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_xwayland_convert_size(
    width: c_int,
    height: c_int,
    xwayland_scale: c_int,
    to_stage: c_int,
    viewport: *const Viewport,
    out_width: *mut c_int,
    out_height: *mut c_int,
) {
    // SAFETY: The native bridge provides an optional immutable snapshot.
    let viewport = unsafe { viewport.as_ref() };
    let base = base_scale(xwayland_scale, to_stage);
    for (axis, (input, output)) in [(width, out_width), (height, out_height)]
        .into_iter()
        .enumerate()
    {
        if output.is_null() {
            continue;
        }
        let scale = match viewport {
            Some(viewport) if to_stage != 0 => base * viewport.scale(axis),
            Some(viewport) => base / viewport.scale(axis),
            None => base,
        };
        // SAFETY: The caller provides writable storage for this requested axis.
        // Rust saturates overflow and defines zero for a zero-size NaN product.
        unsafe { output.write(ceilf(input as f32 * scale) as c_int) };
    }
}
