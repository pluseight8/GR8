// SPDX-License-Identifier: GPL-2.0-or-later
// Port of Mutter 51.1's applied XDG surface geometry.
// Upstream license notices remain in meta-wayland-xdg-shell.c.

use crate::geometry::Rectangle;
use core::ffi::c_int;
use core::mem::{align_of, replace, size_of};

#[derive(Default)]
struct PendingXdgGeometry {
    rectangle: Rectangle,
    changed: bool,
}

const _: () = {
    assert!(size_of::<PendingXdgGeometry>() <= size_of::<[c_int; 5]>());
    assert!(align_of::<PendingXdgGeometry>() <= align_of::<[c_int; 5]>());
    assert!(!core::mem::needs_drop::<PendingXdgGeometry>());
};

impl PendingXdgGeometry {
    fn clear(&mut self) {
        self.changed = false;
    }

    fn store(&mut self, rectangle: Rectangle) {
        self.rectangle = rectangle;
        self.mark_changed();
    }

    fn snapshot(&self) -> Option<Rectangle> {
        self.changed.then_some(self.rectangle)
    }

    fn mark_changed(&mut self) {
        // The same flag marks a derived geometry change after applying the state.
        self.changed = true;
    }
}

/// # Safety
/// The surface-state constructor exclusively owns the aligned storage.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_pending_xdg_geometry_init(state: *mut PendingXdgGeometry) {
    // SAFETY: Construction owns the uninitialized storage.
    unsafe { state.write(PendingXdgGeometry::default()) };
}

/// # Safety
/// A live surface state supplies its initialized owner on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_pending_xdg_geometry_clear(state: *mut PendingXdgGeometry) {
    // SAFETY: This synchronous reset retains the previous rectangle bytes.
    unsafe { (*state).clear() };
}

/// # Safety
/// A live surface state supplies its initialized owner on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_pending_xdg_geometry_store(
    state: *mut PendingXdgGeometry,
    rectangle: Rectangle,
) {
    // SAFETY: This synchronous update invokes no native code.
    unsafe { (*state).store(rectangle) };
}

/// # Safety
/// Both live surface states supply their initialized owners on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_pending_xdg_geometry_merge(
    from: *const PendingXdgGeometry,
    to: *mut PendingXdgGeometry,
) {
    // SAFETY: Copy the source before mutating the destination, allowing aliasing.
    if let Some(rectangle) = unsafe { (*from).snapshot() } {
        // SAFETY: The copy holds no reference to the source during this update.
        unsafe { (*to).store(rectangle) };
    }
}

/// # Safety
/// A live surface state supplies its initialized owner on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_pending_xdg_geometry_changed(state: *const PendingXdgGeometry) -> c_int {
    // SAFETY: This synchronous read invokes no native code.
    c_int::from(unsafe { (*state).changed })
}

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
/// The XDG role and current surface state supply initialized owners on the
/// compositor thread. `requested` is writable for one rectangle and does not
/// overlap either owner.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_xdg_surface_geometry_request(
    state: *mut XdgSurfaceGeometry,
    pending: *const PendingXdgGeometry,
    requested: *mut Rectangle,
) -> c_int {
    // SAFETY: Copy the pending request before mutating the applied owner.
    let applied = unsafe { (*pending).snapshot() };
    // SAFETY: This synchronous update holds no borrow across native code.
    let Some(rectangle) = (unsafe { (*state).request(applied) }) else {
        return 0;
    };
    // SAFETY: The caller owns the output snapshot across native effects.
    unsafe { requested.write(rectangle) };
    1
}

/// # Safety
/// The XDG role and current surface state supply initialized owners on the
/// compositor thread. Their storage does not overlap.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_xdg_surface_geometry_resolve(
    state: *mut XdgSurfaceGeometry,
    pending: *mut PendingXdgGeometry,
    rectangle: Rectangle,
) {
    // SAFETY: This synchronous update compares against the live resolved geometry.
    if unsafe { (*state).resolve(rectangle) } {
        // SAFETY: The pending flag is updated before this leaf call returns.
        unsafe { (*pending).mark_changed() };
    }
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

    #[test]
    fn pending_geometry_keeps_the_payload_when_clearing_or_marking_dirty() {
        let mut pending = PendingXdgGeometry::default();
        assert_eq!(pending.snapshot(), None);
        pending.store(REQUEST);
        pending.clear();
        assert_eq!(pending.snapshot(), None);
        pending.mark_changed();
        assert_eq!(pending.snapshot(), Some(REQUEST));
    }

    #[test]
    fn merge_copies_the_latest_dirty_pending_geometry_without_consuming_it() {
        let mut queued = PendingXdgGeometry::default();
        let mut from = PendingXdgGeometry::default();
        queued.store(REQUEST);
        // SAFETY: Both owners are initialized and live for the leaf merge.
        unsafe { gr8_pending_xdg_geometry_merge(&from, &mut queued) };
        assert_eq!(queued.snapshot(), Some(REQUEST));
        let latest = Rectangle { x: 23, ..REQUEST };
        from.store(latest);
        // SAFETY: Both owners are initialized and live for the leaf merge.
        unsafe { gr8_pending_xdg_geometry_merge(&from, &mut queued) };
        assert_eq!(queued.snapshot(), Some(latest));
        assert_eq!(from.snapshot(), Some(latest));
    }
}
