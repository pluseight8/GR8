// SPDX-License-Identifier: GPL-2.0-or-later
// Port of Mutter 51.1 custom frame extents. Upstream license notices remain
// in the native callers.

use crate::frame_conversion::{FrameBorder, gr8_convert_frame_geometry};
use crate::geometry::Rectangle;
use core::ffi::{c_float, c_int};
use core::mem::{align_of, size_of};

enum WindowFrameExtents {
    Unset,
    Wayland(FrameBorder),
    X11(FrameBorder),
}

const _: () = {
    assert!(size_of::<WindowFrameExtents>() <= size_of::<[i16; 5]>());
    assert!(align_of::<WindowFrameExtents>() <= align_of::<[i16; 5]>());
    assert!(!core::mem::needs_drop::<WindowFrameExtents>());
};

impl WindowFrameExtents {
    fn border(&self) -> FrameBorder {
        match self {
            Self::Unset => FrameBorder::default(),
            Self::Wayland(border) | Self::X11(border) => *border,
        }
    }

    fn has_x11_property(&self) -> bool {
        matches!(self, Self::X11(_))
    }

    fn update_x11(&mut self, incoming: Option<FrameBorder>) -> bool {
        match (&*self, incoming) {
            (Self::X11(previous), Some(border)) if *previous == border => false,
            (_, Some(border)) => {
                *self = Self::X11(border);
                true
            }
            (Self::X11(_), None) => {
                *self = Self::Unset;
                true
            }
            (_, None) => false,
        }
    }

    fn scale_wayland(&mut self, factor: c_float) -> FrameBorder {
        if let Self::Wayland(border) = self {
            // Mutter truncates through an int before narrowing to int16_t.
            let scaled = |value: i16| (factor * c_float::from(value)) as c_int as i16;
            *border = FrameBorder {
                left: scaled(border.left),
                right: scaled(border.right),
                top: scaled(border.top),
                bottom: scaled(border.bottom),
            };
        }
        self.border()
    }
}

/// # Safety
/// The window constructor exclusively owns the aligned storage.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_frame_extents_init(state: *mut WindowFrameExtents) {
    // SAFETY: Construction owns the uninitialized storage.
    unsafe { state.write(WindowFrameExtents::Unset) };
}

/// # Safety
/// The window stays live on the compositor thread while the border is copied.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_frame_extents_read(
    state: *const WindowFrameExtents,
) -> FrameBorder {
    // SAFETY: Reading the live state calls no foreign code.
    unsafe { (*state).border() }
}

/// # Safety
/// The window stays live on the compositor thread during this query.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_frame_extents_has_x11(state: *const WindowFrameExtents) -> c_int {
    // SAFETY: The live owner remains accessible through this synchronous call.
    c_int::from(unsafe { (*state).has_x11_property() })
}

/// # Safety
/// The compositor thread owns live state. A non-null input points to an
/// aligned and readable border. Null represents a removed X11 property.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_frame_extents_update_x11(
    state: *mut WindowFrameExtents,
    extents: *const FrameBorder,
) -> c_int {
    // SAFETY: Copy the optional input before mutating the owner.
    let incoming = unsafe { extents.as_ref().copied() };
    // SAFETY: Neither updating the owner nor comparing the border enters C.
    c_int::from(unsafe { (*state).update_x11(incoming) })
}

/// # Safety
/// The compositor thread owns live state and supplies a stage-coordinate border.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_frame_extents_set_wayland(
    state: *mut WindowFrameExtents,
    extents: FrameBorder,
) {
    // SAFETY: This synchronous write calls no foreign code.
    unsafe { *state = WindowFrameExtents::Wayland(extents) };
}

/// # Safety
/// The compositor thread owns live state while its Wayland border is scaled.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_frame_extents_scale_wayland(
    state: *mut WindowFrameExtents,
    factor: c_float,
) -> FrameBorder {
    // SAFETY: The live owner remains exclusively accessible during scaling.
    unsafe { (*state).scale_wayland(factor) }
}

/// # Safety
/// The window stays live on the compositor thread. With non-null output, the
/// source and output are aligned, readable and writable respectively. They
/// may name the same rectangle and must be disjoint from the window state.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_frame_extents_convert(
    state: *const WindowFrameExtents,
    source: *const Rectangle,
    operation: c_int,
    output: *mut Rectangle,
) {
    // SAFETY: Copy the live border before passing it to the conversion.
    let border = unsafe { (*state).border() };
    // SAFETY: The caller guarantees the rectangles and the copied border is live.
    unsafe { gr8_convert_frame_geometry(source, &border, operation, 0, output) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn x11_keeps_explicit_zero_distinct_from_an_absent_property() {
        let mut state = WindowFrameExtents::Unset;
        let zero = FrameBorder::default();
        assert!(!state.update_x11(None));
        assert!(state.update_x11(Some(zero)));
        assert!(state.has_x11_property());
        assert!(!state.update_x11(Some(zero)));
        assert!(state.update_x11(None));
        assert_eq!(state.border(), zero);
        assert!(!state.has_x11_property());
    }

    #[test]
    fn scales_the_wayland_border_without_marking_an_x11_property() {
        let mut state = WindowFrameExtents::Wayland(FrameBorder {
            left: -7,
            right: 12,
            top: 3,
            bottom: 10,
        });
        assert_eq!(
            state.scale_wayland(1.5),
            FrameBorder {
                left: -10,
                right: 18,
                top: 4,
                bottom: 15
            }
        );
        assert!(!state.has_x11_property());
    }
}
