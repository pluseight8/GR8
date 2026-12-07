// SPDX-License-Identifier: GPL-2.0-or-later
// Port of Mutter 51.1's applied XDG surface geometry.
// Upstream license notices remain in meta-wayland-xdg-shell.c.

use crate::geometry::Rectangle;
use core::ffi::c_int;
use core::mem::{align_of, replace, size_of};

#[derive(Default)]
struct XdgSurfaceGeometry {
    requested: Option<Rectangle>,
    resolved: Rectangle,
}

const _: () = {
    assert!(size_of::<XdgSurfaceGeometry>() <= size_of::<[c_int; 9]>());
    assert!(align_of::<XdgSurfaceGeometry>() <= align_of::<[c_int; 9]>());
    assert!(!core::mem::needs_drop::<XdgSurfaceGeometry>());
};

impl XdgSurfaceGeometry {
    fn request(&mut self, applied: Option<Rectangle>) -> Option<Rectangle> {
        if let Some(rectangle) = applied {
            self.requested = Some(rectangle);
        }
        self.requested
    }

    fn resolve(&mut self, rectangle: Rectangle) -> bool {
        replace(&mut self.resolved, rectangle) != rectangle
    }
}

/// # Safety
/// The role's constructor or reset exclusively owns the aligned storage.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_xdg_surface_geometry_reset(state: *mut XdgSurfaceGeometry) {
    // SAFETY: Initialization and reset can both write the trivially dropped owner.
    unsafe { state.write(XdgSurfaceGeometry::default()) };
}

/// # Safety
/// A live XDG role supplies its initialized state on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_xdg_surface_geometry_get(state: *const XdgSurfaceGeometry) -> Rectangle {
    // SAFETY: A snapshot is returned by value and no native code is invoked.
    unsafe { (*state).resolved }
}

/// # Safety
/// A live XDG role supplies its initialized state on the compositor thread.
/// A non-null `applied` is a readable rectangle. `requested` is writable
/// for one rectangle and does not overlap the owner.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_xdg_surface_geometry_request(
    state: *mut XdgSurfaceGeometry,
    applied: *const Rectangle,
    requested: *mut Rectangle,
) -> c_int {
    // SAFETY: A present input is copied before mutating the owner.
    let applied = unsafe { applied.as_ref() }.copied();
    // SAFETY: This synchronous update holds no borrow across native code.
    let Some(rectangle) = (unsafe { (*state).request(applied) }) else {
        return 0;
    };
    // SAFETY: The caller owns the output snapshot across native effects.
    unsafe { requested.write(rectangle) };
    1
}

/// # Safety
/// A live XDG role supplies its initialized state on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_xdg_surface_geometry_resolve(
    state: *mut XdgSurfaceGeometry,
    rectangle: Rectangle,
) -> c_int {
    // SAFETY: This synchronous update compares against the live resolved geometry.
    c_int::from(unsafe { (*state).resolve(rectangle) })
}

#[cfg(test)]
mod tests {
    use super::*;

    const REQUEST: Rectangle = Rectangle {
        x: 7,
        y: -3,
        width: 120,
        height: 90,
    };

    #[test]
    fn a_commit_without_a_request_uses_the_most_recent_applied_request() {
        let mut state = XdgSurfaceGeometry::default();
        assert_eq!(state.request(None), None);
        assert_eq!(state.request(Some(REQUEST)), Some(REQUEST));
        assert_eq!(state.request(None), Some(REQUEST));
        let new_request = Rectangle::default();
        assert_eq!(state.request(Some(new_request)), Some(new_request));
        assert_eq!(state.request(None), Some(new_request));
    }

    #[test]
    fn publishes_only_a_different_resolved_rectangle() {
        let mut state = XdgSurfaceGeometry::default();
        let empty = Rectangle::default();
        assert!(!state.resolve(empty));
        assert_eq!(state.request(Some(REQUEST)), Some(REQUEST));
        assert_eq!(state.resolved, empty);
        assert!(state.resolve(REQUEST));
        assert_eq!(state.resolved, REQUEST);
        assert!(!state.resolve(REQUEST));
        assert!(state.resolve(empty));
        assert_eq!(state.request(None), Some(REQUEST));
        state = XdgSurfaceGeometry::default();
        assert_eq!(state.request(None), None);
        assert_eq!(state.resolved, empty);
    }
}
