// SPDX-License-Identifier: GPL-2.0-or-later
// Port of Mutter 51.1 sticky mouse focus from display.c.
// Original copyright and license notices are retained in that file.

use crate::observed_window::ObservedWindow;
use core::cell::Cell;
use core::ffi::{c_char, c_int, c_uint, c_void};
use core::mem::{align_of, size_of};
use core::ptr;

const UNSTICK_DISTANCE: f32 = 50.0;

#[derive(Clone, Copy, Default)]
#[repr(C)]
struct Point {
    x: f32,
    y: f32,
}

#[repr(C)]
struct StickyStatus {
    has_target: c_int,
    distance: f32,
}

type Dispatch = unsafe extern "C" fn(*mut c_void) -> c_int;
type Destroy = unsafe extern "C" fn(*mut c_void);
type Distance = unsafe extern "C" fn(*const Point, *const Point, *mut f32, *mut f32) -> f32;

// SAFETY: These signatures match the GLib main-context and source APIs.
unsafe extern "C" {
    fn g_idle_source_new() -> *mut c_void;
    fn g_source_set_name(source: *mut c_void, name: *const c_char);
    fn g_source_set_callback(
        source: *mut c_void,
        callback: Dispatch,
        data: *mut c_void,
        notify: Option<Destroy>,
    );
    fn g_source_attach(source: *mut c_void, context: *mut c_void) -> c_uint;
    fn g_source_destroy(source: *mut c_void);
    fn g_source_unref(source: *mut c_void);
    fn g_main_context_get_thread_default() -> *mut c_void;
    fn g_main_current_source() -> *mut c_void;
}

/// One display's compositor-thread state. The idle slot owns one source
/// reference, independent of the context's reference while it is attached.
struct StickyMouseFocus {
    target: ObservedWindow,
    position: Cell<Point>,
    distance: Cell<f32>,
    idle: Cell<*mut c_void>,
    retired: Cell<bool>,
}

const _: () = {
    assert!(size_of::<StickyMouseFocus>() <= size_of::<[usize; 5]>());
    assert!(align_of::<StickyMouseFocus>() <= align_of::<[usize; 5]>());
};

impl StickyMouseFocus {
    fn new() -> Self {
        Self {
            target: ObservedWindow::new(),
            position: Cell::new(Point::default()),
            distance: Cell::new(0.0),
            idle: Cell::new(ptr::null_mut()),
            retired: Cell::new(false),
        }
    }

    fn start(&self, position: Point) {
        self.position.set(position);
        self.distance.set(0.0);
    }

    fn record_motion(&self, position: Point, moved: f32) -> bool {
        let distance = self.distance.get() + moved;
        self.distance.set(distance);
        self.position.set(position);
        distance > UNSTICK_DISTANCE
    }
}

/// # Safety
/// Display initialization provides exclusively writable, aligned inline storage.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_sticky_mouse_focus_init(state: *mut StickyMouseFocus) {
    // SAFETY: The provided memory has no initialized owner yet.
    unsafe { state.write(StickyMouseFocus::new()) };
}

/// # Safety
/// GObject finalization exclusively owns the initialized storage after unmanage.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_sticky_mouse_focus_finalize(state: *mut StickyMouseFocus) {
    // SAFETY: The display is still live while removing the pending source.
    unsafe {
        gr8_sticky_mouse_focus_shutdown(state);
        state.drop_in_place();
    }
}

/// # Safety
/// This view is used on the compositor thread while the display owner is live.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_sticky_mouse_focus_target(
    state: *mut StickyMouseFocus,
) -> *mut ObservedWindow {
    // SAFETY: Return the stable address of the embedded observer without borrowing it.
    unsafe { &raw mut (*state).target }
}

/// # Safety
/// A live display supplies initialized compositor-thread storage.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_sticky_mouse_focus_status(state: *const StickyMouseFocus) -> StickyStatus {
    // SAFETY: Copy both values before returning to native code.
    let state = unsafe { &*state };
    StickyStatus {
        has_target: c_int::from(!state.target.window().is_null()),
        distance: state.distance.get(),
    }
}

/// # Safety
/// The display just established its sticky observer on this compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_sticky_mouse_focus_start(state: *const StickyMouseFocus, position: Point) {
    // SAFETY: Resetting the sample does not invoke native effects.
    unsafe { &*state }.start(position);
}

/// # Safety
/// The state is live. The distance function is Graphene's callback-free point
/// calculation and accepts optional null per-axis result pointers.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_sticky_mouse_focus_motion(
    state: *const StickyMouseFocus,
    position: Point,
    distance: Distance,
) -> c_int {
    // SAFETY: The caller pins initialized compositor-thread storage.
    let previous = unsafe { &*state }.position.get();
    // SAFETY: Both points remain live for the callback-free native calculation.
    let moved = unsafe { distance(&position, &previous, ptr::null_mut(), ptr::null_mut()) };
    // SAFETY: The caller still owns the initialized state.
    c_int::from(unsafe { &*state }.record_motion(position, moved))
}

/// # Safety
/// The display owns the state and callback data until dispatch or retirement.
/// Only the compositor thread schedules and dispatches its idle.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_sticky_mouse_focus_queue_idle(
    state: *const StickyMouseFocus,
    callback: Dispatch,
    display: *mut c_void,
) {
    // SAFETY: The caller pins the owner across all native source calls.
    let should_queue = unsafe {
        let state = &*state;
        !state.retired.get() && state.idle.get().is_null() && !state.target.window().is_null()
    };
    if !should_queue {
        return;
    }

    // SAFETY: The new source starts with a caller-owned reference. GLib attach
    // keeps its own reference and does not synchronously dispatch the callback.
    unsafe {
        let source = g_idle_source_new();
        g_source_set_callback(source, callback, display, None);
        g_source_set_name(source, c"[mutter] invalidate_mouse_focus_cb".as_ptr());
        (*state).idle.set(source);
        g_source_attach(source, g_main_context_get_thread_default());
    }
}

/// # Safety
/// The caller pins the owner through native removal on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_sticky_mouse_focus_cancel_idle(state: *const StickyMouseFocus) {
    // SAFETY: Detach the owned reference before any native destruction.
    let source = unsafe { &*state }.idle.replace(ptr::null_mut());
    if !source.is_null() {
        // SAFETY: The slot held one live reference to this exact GSource.
        unsafe {
            g_source_destroy(source);
            g_source_unref(source);
        }
    }
}

/// # Safety
/// Called at the end of the synchronous idle callback, with its display pinned.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_sticky_mouse_focus_finish_idle(state: *const StickyMouseFocus) {
    // SAFETY: GLib keeps the current source live throughout this callback.
    let current = unsafe { g_main_current_source() };
    // SAFETY: Detach only the matching source before dropping its reference.
    let completed = unsafe {
        let slot = &(*state).idle;
        if !current.is_null() && slot.get() == current {
            slot.set(ptr::null_mut());
            true
        } else {
            false
        }
    };
    if completed {
        // SAFETY: Drop only the owner's reference. Callback return removes the source.
        unsafe { g_source_unref(current) };
    }
}

/// # Safety
/// The live owner remains pinned throughout source removal. Only the compositor
/// thread retires it, before native display teardown.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_sticky_mouse_focus_shutdown(state: *const StickyMouseFocus) {
    // SAFETY: Forbid further scheduling before destroying the current source.
    unsafe { &*state }.retired.set(true);
    // SAFETY: The owner remains live across source destruction.
    unsafe { gr8_sticky_mouse_focus_cancel_idle(state) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unstick_threshold_is_strict_and_new_sample_resets_the_distance() {
        let focus = StickyMouseFocus::new();
        focus.start(Point { x: 10.0, y: 30.0 });
        assert!(!focus.record_motion(Point { x: 40.0, y: 30.0 }, 30.0));
        assert!(!focus.record_motion(Point { x: 60.0, y: 30.0 }, 20.0));
        assert!(focus.record_motion(Point { x: 60.0, y: 30.5 }, 0.5));

        focus.start(Point { x: 0.0, y: 0.0 });
        assert_eq!(focus.distance.get(), 0.0);
        assert!(!focus.record_motion(Point { x: 0.0, y: 1.0 }, 1.0));
    }
}
