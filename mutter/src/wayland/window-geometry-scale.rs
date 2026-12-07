// SPDX-License-Identifier: GPL-2.0-or-later
// Port of Mutter 51.1's applied Wayland geometry scale. The upstream copyright
// and license notices remain in meta-window-wayland.c.

use core::ffi::{c_float, c_int};

/// Geometry scale already applied to the window and published to its actor.
/// The live monitor scale can change before those native effects finish.
#[repr(transparent)]
struct AppliedGeometryScale(c_int);

#[repr(C)]
#[derive(Debug, PartialEq)]
struct ScaleChange {
    previous: c_int,
    factor: c_float,
}

impl AppliedGeometryScale {
    const fn new() -> Self {
        Self(1)
    }

    fn change(&self, desired: c_int) -> Option<ScaleChange> {
        if self.0 == desired {
            return None;
        }
        Some(ScaleChange {
            previous: self.0,
            factor: desired as c_float / self.0 as c_float,
        })
    }
}

/// # Safety
/// The Wayland window constructor owns the aligned storage exclusively.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_geometry_scale_init(state: *mut AppliedGeometryScale) {
    // SAFETY: Construction owns the uninitialized storage.
    unsafe { state.write(AppliedGeometryScale::new()) };
}

/// # Safety
/// The caller supplies live state on the window's compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_geometry_scale_read(state: *const AppliedGeometryScale) -> c_int {
    // SAFETY: The owner remains live through this synchronous copy.
    unsafe { (*state).0 }
}

/// # Safety
/// The caller supplies live state for a callback-free compositor-thread update.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_geometry_scale_store(
    state: *mut AppliedGeometryScale,
    scale: c_int,
) {
    // SAFETY: The live owner has exclusive access during this write.
    unsafe { (*state).0 = scale };
}

/// # Safety
/// The caller supplies live state and disjoint, aligned output storage. The
/// output is initialized only if the monitor requires a different scale.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_geometry_scale_plan(
    state: *const AppliedGeometryScale,
    desired: c_int,
    output: *mut ScaleChange,
) -> c_int {
    // SAFETY: Planning reads the scale during a synchronous call.
    let Some(change) = (unsafe { (*state).change(desired) }) else {
        return 0;
    };
    // SAFETY: The caller owns the disjoint output storage.
    unsafe { output.write(change) };
    1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn monitor_changes_do_not_publish_before_native_geometry_effects() {
        let mut scale = AppliedGeometryScale::new();
        assert_eq!(scale.change(1), None);

        let up = scale.change(3).unwrap();
        assert_eq!(
            up,
            ScaleChange {
                previous: 1,
                factor: 3.0
            }
        );
        assert_eq!(scale.0, up.previous);

        scale.0 = 3;
        assert_ne!(scale.0, up.previous);
        assert_eq!(scale.change(3), None);
        assert_eq!(
            scale.change(2),
            Some(ScaleChange {
                previous: 3,
                factor: 2.0 / 3.0
            })
        );
    }
}
