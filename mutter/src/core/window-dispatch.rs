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
    Superseded = 7,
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

const FULL_REQUEST: c_uint = 0;
const CONTINUE_FULLSCREEN: c_uint = 1;
const CONTINUE_MAXIMIZE: c_uint = 2;

fn dispatch<T>(
    context: &mut T,
    phase: c_uint,
    mut query: impl FnMut(&mut T, Query) -> bool,
    mut apply: impl FnMut(&mut T, Action),
) {
    if query(context, Query::Unmanaging) || query(context, Query::Superseded) {
        return;
    }
    if query(context, Query::Defer) {
        apply(context, Action::Queue);
        return;
    }

    if phase == CONTINUE_FULLSCREEN {
        if query(context, Query::FullscreenChanged) {
            apply(context, Action::Fullscreen);
        }
        return;
    }

    let applied = if phase == FULL_REQUEST && query(context, Query::TileChanged) {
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
    if applied && (query(context, Query::Unmanaging) || query(context, Query::Superseded)) {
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
    } else if !applied && phase != CONTINUE_MAXIMIZE && query(context, Query::FloatingGeometry) {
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
    phase: c_uint,
    probe: unsafe extern "C" fn(*mut c_void, c_uint) -> c_int,
    apply: unsafe extern "C" fn(*mut c_void, c_uint),
) {
    dispatch(
        &mut context,
        phase,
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

#[derive(Clone, Copy)]
#[repr(C)]
struct MaximizeTransition {
    current: c_uint,
    requested: c_uint,
    blocked: c_int,
    defer: c_int,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
enum MaximizeAction {
    RemoveAxes = 0,
    AddAxes = 1,
    Defer = 2,
}

fn maximize_transition<T>(
    context: &mut T,
    mut read: impl FnMut(&mut T) -> MaximizeTransition,
    mut apply: impl FnMut(&mut T, MaximizeAction),
) {
    let mut state = read(context);
    if state.blocked != 0 || state.defer != 0 {
        return;
    }

    if state.current & !state.requested != 0 {
        apply(context, MaximizeAction::RemoveAxes);
        // The unmaximize effect can synchronously reenter Mutter. Layout
        // changes, teardown and a nested request all affect the next step.
        state = read(context);
    }

    if state.blocked == 0 && state.requested & !state.current != 0 {
        let action = if state.defer != 0 {
            MaximizeAction::Defer
        } else {
            MaximizeAction::AddAxes
        };
        apply(context, action);
    }
}

/// # Safety
///
/// The caller pins the window and request. Callbacks read the current state
/// or apply the indicated effect on the owning thread and may reenter with an
/// independent context.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_apply_maximize_transition(
    mut context: *mut c_void,
    read: unsafe extern "C" fn(*mut c_void) -> MaximizeTransition,
    apply: unsafe extern "C" fn(*mut c_void, c_uint),
) {
    maximize_transition(
        &mut context,
        // SAFETY: The caller provides a synchronous snapshot of live fields.
        |context| unsafe { read(*context) },
        // SAFETY: No GObject field is borrowed across an effect or reentry.
        |context, action| unsafe { apply(*context, action as c_uint) },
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
                Query::Superseded => false,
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
        dispatch(&mut unchanged, FULL_REQUEST, Fixture::query, Fixture::apply);
        assert!(matches!(
            unchanged.actions,
            [Some(Action::Tile), None, None]
        ));
        let mut newly_changed = fixture();
        newly_changed.fullscreen_differs = false;
        dispatch(
            &mut newly_changed,
            FULL_REQUEST,
            Fixture::query,
            Fixture::apply,
        );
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
        dispatch(
            &mut disconnected,
            FULL_REQUEST,
            Fixture::query,
            Fixture::apply,
        );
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
        dispatch(&mut closed, FULL_REQUEST, Fixture::query, Fixture::apply);
        assert!(matches!(closed.actions, [Some(Action::Tile), None, None]));
    }

    #[test]
    fn resumed_request_only_applies_outstanding_fullscreen() {
        let mut outstanding = fixture();
        dispatch(
            &mut outstanding,
            CONTINUE_FULLSCREEN,
            Fixture::query,
            Fixture::apply,
        );
        assert!(matches!(
            outstanding.actions,
            [Some(Action::Fullscreen), None, None]
        ));

        let mut satisfied = fixture();
        satisfied.fullscreen_differs = false;
        dispatch(
            &mut satisfied,
            CONTINUE_FULLSCREEN,
            Fixture::query,
            Fixture::apply,
        );
        assert!(matches!(satisfied.actions, [None, None, None]));
    }

    #[test]
    fn axis_change_rechecks_after_removing_the_old_axis() {
        use MaximizeAction::*;

        for (blocked, defer, axes, expected) in [
            (0, 0, 0, Some(AddAxes)),
            (1, 0, 0, None),
            (0, 1, 0, Some(Defer)),
            (0, 0, 2, None),
        ] {
            let mut context = (
                MaximizeTransition {
                    current: 1,
                    requested: 2,
                    blocked: 0,
                    defer: 0,
                },
                [None; 2],
            );
            maximize_transition(
                &mut context,
                |(window, _)| *window,
                |(window, actions), effect| {
                    if effect == RemoveAxes {
                        actions[0] = Some(effect);
                        window.current = axes;
                        window.blocked = blocked;
                        window.defer = defer;
                    } else {
                        actions[1] = Some(effect);
                    }
                },
            );
            assert_eq!(context.1, [Some(RemoveAxes), expected]);
        }
    }
}
