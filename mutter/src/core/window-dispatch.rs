// SPDX-License-Identifier: GPL-2.0-or-later
// Port of the configuration dispatcher and pending config slot handling.
// Upstream copyright and license notices are retained in window.c.

use core::ffi::{c_int, c_uint, c_void};

#[derive(Clone, Copy)]
#[repr(u32)]
enum Query {
    Unmanaging = 0,
    Defer = 1,
    TileChanged = 2,
    MaximizeChanged = 3,
    FullscreenChanged = 4,
    FloatingGeometry = 5,
    HasPosition = 6,
}

#[derive(Clone, Copy)]
#[repr(u32)]
enum Action {
    Queue = 0,
    Tile = 1,
    Maximize = 2,
    Fullscreen = 3,
    MoveResize = 4,
    Resize = 5,
    QueueFullscreenIfEmpty = 6,
}

fn dispatch<T>(
    context: &mut T,
    fullscreen_only: bool,
    mut query: impl FnMut(&mut T, Query) -> bool,
    mut apply: impl FnMut(&mut T, Action),
) {
    if query(context, Query::Unmanaging) {
        return;
    }
    if query(context, Query::Defer) {
        apply(context, Action::Queue);
        return;
    }

    if fullscreen_only {
        if query(context, Query::FullscreenChanged) {
            apply(context, Action::Fullscreen);
        }
        return;
    }

    let applied = if query(context, Query::TileChanged) {
        apply(context, Action::Tile);
        true
    } else if query(context, Query::MaximizeChanged) {
        apply(context, Action::Maximize);
        true
    } else {
        false
    };

    // Applying a change can emit GObject signals. Stop on teardown and
    // check whether the live state still needs the fullscreen operation.
    if applied && query(context, Query::Unmanaging) {
        return;
    }
    if query(context, Query::FullscreenChanged) {
        if applied && query(context, Query::Defer) {
            // Only queue unfinished work. Replaying a completed restore
            // could use the floating geometry from before the transition.
            apply(context, Action::QueueFullscreenIfEmpty);
        } else {
            apply(context, Action::Fullscreen);
        }
    } else if !applied && query(context, Query::FloatingGeometry) {
        let action = if query(context, Query::HasPosition) {
            Action::MoveResize
        } else {
            Action::Resize
        };
        apply(context, action);
    }
}

/// # Safety
///
/// The caller keeps the opaque context, window and request alive for the
/// synchronous call. The callbacks handle the Query and Action values above
/// and may reenter with an independent call context.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_process_window_config(
    mut context: *mut c_void,
    fullscreen_only: c_int,
    probe: unsafe extern "C" fn(*mut c_void, c_uint) -> c_int,
    apply: unsafe extern "C" fn(*mut c_void, c_uint),
) {
    dispatch(
        &mut context,
        fullscreen_only != 0,
        |context, query| {
            // SAFETY: C owns the live context and implements every Query.
            unsafe { probe(*context, query as c_uint) != 0 }
        },
        |context, action| {
            // SAFETY: Rust borrows no GObject fields across this call,
            // including if the C action reenters the dispatcher.
            unsafe { apply(*context, action as c_uint) };
        },
    );
}

// SAFETY: These signatures match the GObject refcounting functions.
#[link(name = "gobject-2.0")]
unsafe extern "C" {
    fn g_object_ref(object: *mut c_void) -> *mut c_void;
    fn g_object_unref(object: *mut c_void);
}

/// Update the existing pending slot with a strong reference to the request.
///
/// # Safety
///
/// The slot is initialized, aligned and in a live window on its owning
/// thread. It owns a reference to any non-null object stored in it. The
/// caller provides a borrowed live config or null.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_queue_window_config(slot: *mut *mut c_void, config: *mut c_void) {
    // SAFETY: The caller guarantees that the slot can be read.
    let previous = unsafe { slot.read() };
    if previous == config {
        return;
    }
    if !config.is_null() {
        // SAFETY: The config is a borrowed live object.
        unsafe { g_object_ref(config) };
    }
    // SAFETY: The caller guarantees that the slot is writable. Store before
    // releasing the old reference because finalization may reenter the queue.
    unsafe { slot.write(config) };
    if !previous.is_null() {
        // SAFETY: The overwritten slot's reference belongs to this call.
        unsafe { g_object_unref(previous) };
    }
}

/// Transfer the pending request without dropping its reference.
///
/// # Safety
///
/// The caller owns a valid writable slot on the window's thread and takes
/// responsibility for releasing the returned reference, when non-null.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_take_window_config(slot: *mut *mut c_void) -> *mut c_void {
    // SAFETY: There are no callbacks in this transfer. Clear the slot before
    // the caller starts processing the returned request.
    unsafe { slot.replace(core::ptr::null_mut()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixture {
        actions: [Option<Action>; 3],
        count: usize,
        fullscreen_differs: bool,
        headless_after_tile: bool,
        unmanages_after_tile: bool,
    }

    impl Fixture {
        fn query(&mut self, query: Query) -> bool {
            match query {
                Query::Unmanaging => self.count > 0 && self.unmanages_after_tile,
                Query::Defer => self.count > 0 && self.headless_after_tile,
                Query::TileChanged | Query::MaximizeChanged => true,
                Query::FullscreenChanged => self.fullscreen_differs,
                Query::FloatingGeometry | Query::HasPosition => true,
            }
        }

        fn apply(&mut self, action: Action) {
            self.actions[self.count] = Some(action);
            self.count += 1;
            if matches!(action, Action::Tile) {
                self.fullscreen_differs = !self.fullscreen_differs;
            }
        }
    }

    fn fixture() -> Fixture {
        Fixture {
            actions: [None; 3],
            count: 0,
            fullscreen_differs: true,
            headless_after_tile: false,
            unmanages_after_tile: false,
        }
    }

    #[test]
    fn tile_precedence_and_live_fullscreen_query() {
        let mut unchanged = fixture();
        dispatch(&mut unchanged, false, Fixture::query, Fixture::apply);
        assert!(matches!(
            unchanged.actions,
            [Some(Action::Tile), None, None]
        ));
        let mut newly_changed = fixture();
        newly_changed.fullscreen_differs = false;
        dispatch(&mut newly_changed, false, Fixture::query, Fixture::apply);
        assert!(matches!(
            newly_changed.actions,
            [Some(Action::Tile), Some(Action::Fullscreen), None]
        ));
    }

    #[test]
    fn output_loss_defers_but_unmanaging_stops() {
        let mut disconnected = fixture();
        disconnected.headless_after_tile = true;
        disconnected.fullscreen_differs = false;
        dispatch(&mut disconnected, false, Fixture::query, Fixture::apply);
        assert!(matches!(
            disconnected.actions,
            [
                Some(Action::Tile),
                Some(Action::QueueFullscreenIfEmpty),
                None
            ]
        ));
        let mut closed = fixture();
        closed.headless_after_tile = true;
        closed.unmanages_after_tile = true;
        dispatch(&mut closed, false, Fixture::query, Fixture::apply);
        assert!(matches!(closed.actions, [Some(Action::Tile), None, None]));
    }

    #[test]
    fn resumed_request_only_applies_outstanding_fullscreen() {
        let mut outstanding = fixture();
        dispatch(&mut outstanding, true, Fixture::query, Fixture::apply);
        assert!(matches!(
            outstanding.actions,
            [Some(Action::Fullscreen), None, None]
        ));

        let mut satisfied = fixture();
        satisfied.fullscreen_differs = false;
        dispatch(&mut satisfied, true, Fixture::query, Fixture::apply);
        assert!(matches!(satisfied.actions, [None, None, None]));
    }
}
