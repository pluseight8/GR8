// SPDX-License-Identifier: GPL-2.0-or-later
// Port of the configuration dispatcher and pending config slot handling.
// Upstream copyright and license notices are retained in window.c.

use crate::window_mode::Config;
use core::{
    ffi::{c_int, c_uint, c_void},
    mem::{align_of, size_of},
    ptr::{self, NonNull},
};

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

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
enum Phase {
    Request,
    Fullscreen,
    Maximize,
}

impl Phase {
    fn from_raw(value: c_uint) -> Option<Self> {
        match value {
            0 => Some(Self::Request),
            1 => Some(Self::Fullscreen),
            2 => Some(Self::Maximize),
            _ => None,
        }
    }
}

fn dispatch<T>(
    context: &mut T,
    phase: Phase,
    mut is_current: impl FnMut() -> bool,
    mut query: impl FnMut(&mut T, Query) -> bool,
    mut apply: impl FnMut(&mut T, Action),
) {
    if query(context, Query::Unmanaging) || !is_current() {
        return;
    }
    if query(context, Query::Defer) {
        apply(context, Action::Queue);
        return;
    }

    if phase == Phase::Fullscreen {
        if query(context, Query::FullscreenChanged) {
            apply(context, Action::Fullscreen);
        }
        return;
    }

    let applied = if phase == Phase::Request && query(context, Query::TileChanged) {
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
    if applied && (query(context, Query::Unmanaging) || !is_current()) {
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
    } else if !applied && phase != Phase::Maximize && query(context, Query::FloatingGeometry) {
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
/// The caller keeps the opaque context, initialized slot, window and request
/// alive on the compositor thread for the synchronous call. The callbacks
/// handle the Query and Action values above and may reenter with an
/// independent call context.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_process_window_config(
    mut context: *mut c_void,
    phase: c_uint,
    slot: *const ConfigSlot,
    generation: u64,
    probe: unsafe extern "C" fn(*mut c_void, c_uint) -> c_int,
    apply: unsafe extern "C" fn(*mut c_void, c_uint),
) {
    let Some(phase) = Phase::from_raw(phase) else {
        return;
    };
    dispatch(
        &mut context,
        phase,
        // SAFETY: The pinned slot is readable on this thread. No borrow
        // survives a callback, so each check sees any nested generation.
        || unsafe { (*slot).generation == generation },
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
    AnimateAxes = 3,
    ResizeAxes = 4,
    NotifyRemovedAxes = 5,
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
        if read(context).blocked != 0 {
            return;
        }
        apply(context, MaximizeAction::NotifyRemovedAxes);
        // The unmaximize effect can synchronously reenter Mutter. Layout
        // changes, teardown and a nested request all affect the next step.
        state = read(context);
    }

    if state.blocked == 0 && state.requested & !state.current != 0 {
        if state.defer != 0 {
            apply(context, MaximizeAction::Defer);
            return;
        }
        let can_resize = |view: MaximizeTransition| {
            let axes = view.requested & 3;
            view.blocked == 0 && view.defer == 0 && axes != 0 && view.current & axes == axes
        };
        apply(context, MaximizeAction::AddAxes);
        if can_resize(read(context)) {
            apply(context, MaximizeAction::AnimateAxes);
            if can_resize(read(context)) {
                apply(context, MaximizeAction::ResizeAxes);
            }
        }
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

// The first two flags represent the native window's backend readiness.
const CURRENT: c_uint = 1 << 0;
const HAS_OUTPUT: c_uint = 1 << 1;
const WANTS_TILE: c_uint = 1 << 2;
const TILE_MATCHES: c_uint = 1 << 3;
const WANTS_FULLSCREEN: c_uint = 1 << 4;
const IS_FULLSCREEN: c_uint = 1 << 5;

#[derive(Clone, Copy)]
#[repr(C)]
struct ConfigView {
    slot: *const ConfigSlot,
    generation: u64,
    current: *const Config,
    requested: *const Config,
}

impl ConfigView {
    /// The caller pins the slot and both configurations on this thread.
    unsafe fn read_mode(self, read_backend: impl FnOnce() -> c_uint) -> c_uint {
        // SAFETY: The slot is initialized and remains live across effects.
        if unsafe { (*self.slot).generation } != self.generation {
            return 0;
        }
        let backend = read_backend();
        if backend & CURRENT == 0 {
            return 0;
        }
        // SAFETY: Both owners are pinned. The copied values outlive this
        // query, and no Rust borrow crosses a native call or effect.
        let ((tile, fullscreen), (requested_tile, requested_fullscreen)) = unsafe {
            (
                (*self.current).tile_and_fullscreen(),
                (*self.requested).tile_and_fullscreen(),
            )
        };
        backend
            | (c_uint::from(requested_tile != 0) * WANTS_TILE)
            | (c_uint::from(tile == requested_tile) * TILE_MATCHES)
            | (c_uint::from(requested_fullscreen) * WANTS_FULLSCREEN)
            | (c_uint::from(fullscreen) * IS_FULLSCREEN)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
enum ModeEffect {
    ClearTile = 0,
    ApplyMaximize = 1,
    PrepareTile = 2,
    AnimateTile = 3,
    ResizeTile = 4,
    AnimateFullscreen = 5,
    SetFullscreen = 6,
    RaiseFullscreen = 7,
    PublishFullscreen = 8,
    ResizeFullscreen = 9,
    RestoreFullscreen = 10,
    NotifyUnfullscreen = 11,
    DeferFullscreen = 12,
}

fn mode_transition<T>(
    context: &mut T,
    fullscreen: bool,
    mut read: impl FnMut(&mut T) -> c_uint,
    mut apply: impl FnMut(&mut T, ModeEffect) -> bool,
) {
    let active = CURRENT | HAS_OUTPUT;
    let before = read(context);
    if before & active != active {
        return;
    }

    if !fullscreen {
        if before & WANTS_TILE == 0 {
            apply(context, ModeEffect::ClearTile);
            apply(context, ModeEffect::ApplyMaximize);
        } else if apply(context, ModeEffect::PrepareTile)
            && read(context) & (active | TILE_MATCHES) == active | TILE_MATCHES
        {
            apply(context, ModeEffect::AnimateTile);
            if read(context) & (active | TILE_MATCHES) == active | TILE_MATCHES {
                apply(context, ModeEffect::ResizeTile);
            }
        }
        return;
    }

    let wants_fullscreen = before & WANTS_FULLSCREEN != 0;
    if wants_fullscreen == (before & IS_FULLSCREEN != 0) {
        return;
    }
    if wants_fullscreen {
        apply(context, ModeEffect::AnimateFullscreen);
        let state = read(context);
        if state & (CURRENT | WANTS_FULLSCREEN | IS_FULLSCREEN) != CURRENT | WANTS_FULLSCREEN {
            return;
        }
        if state & HAS_OUTPUT == 0 {
            apply(context, ModeEffect::DeferFullscreen);
            return;
        }
        apply(context, ModeEffect::SetFullscreen);
        apply(context, ModeEffect::RaiseFullscreen);
        let fullscreen_live = CURRENT | WANTS_FULLSCREEN | IS_FULLSCREEN;
        if read(context) & fullscreen_live != fullscreen_live {
            return;
        }
        apply(context, ModeEffect::PublishFullscreen);
        let ready_fullscreen = fullscreen_live | HAS_OUTPUT;
        if read(context) & ready_fullscreen == ready_fullscreen {
            apply(context, ModeEffect::ResizeFullscreen);
        }
    } else {
        apply(context, ModeEffect::RestoreFullscreen);
        if read(context) & (CURRENT | IS_FULLSCREEN | WANTS_FULLSCREEN) == CURRENT {
            apply(context, ModeEffect::NotifyUnfullscreen);
        }
    }
}

/// # Safety
///
/// The caller pins the view's slot and configurations for this call. The
/// backend callback reads readiness without reentry. The effect callback
/// may reenter with an independent context.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_apply_window_mode_transition(
    mut context: *mut c_void,
    fullscreen: c_int,
    view: *const ConfigView,
    read_backend: unsafe extern "C" fn(*mut c_void) -> c_uint,
    apply: unsafe extern "C" fn(*mut c_void, c_uint) -> c_int,
) {
    // SAFETY: The caller provides an initialized view for this call.
    let view = unsafe { view.read() };
    mode_transition(
        &mut context,
        fullscreen != 0,
        // SAFETY: The callbacks and owners follow the pinned view contract.
        |context| unsafe { view.read_mode(|| read_backend(*context)) },
        // SAFETY: Rust holds no GObject field references across the effect.
        |context, effect| unsafe { apply(*context, effect as c_uint) != 0 },
    );
}

// SAFETY: These signatures match the GObject refcounting functions.
#[link(name = "gobject-2.0")]
unsafe extern "C" {
    fn g_object_ref(object: *mut c_void) -> *mut c_void;
    fn g_object_unref(object: *mut c_void);
}

struct ConfigRef(NonNull<c_void>);

impl Drop for ConfigRef {
    #[inline]
    fn drop(&mut self) {
        // SAFETY: Each ConfigRef holds exactly one owned GObject reference.
        unsafe { g_object_unref(self.0.as_ptr()) };
    }
}

struct PendingConfig {
    config: ConfigRef,
    phase: Phase,
    generation: u64,
}

#[derive(Default)]
struct ConfigSlot {
    generation: u64,
    pending: Option<PendingConfig>,
    closed: bool,
}

// MetaWindowPrivate reserves this capacity and alignment. The GObject and
// the Rust slot both stay at the same address once initialized.
const _: () = {
    assert!(size_of::<ConfigSlot>() <= size_of::<[u64; 5]>());
    assert!(align_of::<ConfigSlot>() <= align_of::<u64>());
};

#[repr(C)]
struct TakenConfig {
    config: *mut c_void,
    phase: c_uint,
    current: c_int,
}

/// # Safety
///
/// The live window provides uninitialized inline storage of the size and
/// alignment above and calls this once, on its owning thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_init_window_config_slot(slot: *mut ConfigSlot) {
    // SAFETY: The caller owns the uninitialized storage.
    unsafe { slot.write(ConfigSlot::default()) };
}

/// # Safety
///
/// The window slot is initialized, live and on its owning thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_config_generation(slot: *const ConfigSlot) -> u64 {
    // SAFETY: The caller guarantees that the slot can be read.
    unsafe { (*slot).generation }
}

/// # Safety
///
/// The window slot is initialized, live and on its owning thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_next_window_config_generation(slot: *mut ConfigSlot) -> u64 {
    // SAFETY: No foreign call or reference to slot fields outlives this call.
    let slot = unsafe { &mut *slot };
    slot.generation = slot.generation.wrapping_add(1);
    slot.generation
}

/// Publish the entire deferred request before releasing the older one.
///
/// # Safety
///
/// The slot is initialized and stays live on the owning thread. The caller
/// holds an ordinary strong reference to config through this call. Finalizers
/// can reenter this slot when a replaced reference is released.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_queue_window_config(
    slot: *mut ConfigSlot,
    config: *mut c_void,
    phase: c_uint,
    generation: u64,
    keep_current: c_int,
) -> c_int {
    let (Some(config), Some(phase)) = (NonNull::new(config), Phase::from_raw(phase)) else {
        return 0;
    };
    {
        // SAFETY: The slot is live and confined to this thread.
        let slot = unsafe { &mut *slot };
        if slot.closed || slot.generation != generation {
            return 0;
        }
        if let Some(pending) = &mut slot.pending {
            if keep_current != 0 && pending.generation == generation {
                return 0;
            }
            if pending.config.0 == config {
                pending.phase = phase;
                pending.generation = generation;
                return 1;
            }
        }
    }
    // SAFETY: Because config has an ordinary strong reference, taking
    // another does not toggle GObject's last reference or run callbacks.
    // The slot remains live and no borrow crosses either foreign call.
    let old = unsafe {
        g_object_ref(config.as_ptr());
        (*slot).pending.replace(PendingConfig {
            config: ConfigRef(config),
            phase,
            generation,
        })
    };
    drop(old);
    1
}

/// Transfer the pending request without dropping its reference.
///
/// # Safety
///
/// The caller owns a live initialized slot on the window's thread and takes
/// responsibility for releasing the returned reference, including when stale.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_take_window_config(slot: *mut ConfigSlot) -> TakenConfig {
    // SAFETY: There are no callbacks in this transfer. Empty the slot before
    // handing its owned reference to the caller.
    let slot = unsafe { &mut *slot };
    if let Some(pending) = slot.pending.take() {
        let config = core::mem::ManuallyDrop::new(pending.config);
        TakenConfig {
            config: config.0.as_ptr(),
            phase: pending.phase as c_uint,
            current: (pending.generation == slot.generation).into(),
        }
    } else {
        TakenConfig {
            config: ptr::null_mut(),
            phase: Phase::Request as c_uint,
            current: 0,
        }
    }
}

/// # Safety
///
/// Call once on the finalizing window's owning thread. The slot stays live
/// through any callbacks triggered by releasing the pending reference.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_finalize_window_config_slot(slot: *mut ConfigSlot) {
    // SAFETY: Mark the live slot closed before dropping the owned reference
    // so a nested queue cannot put another reference into finalizing storage.
    let pending = unsafe {
        (*slot).closed = true;
        (*slot).pending.take()
    };
    drop(pending);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_current_mode_after_an_effect_and_drops_superseded_reads() {
        let current = Config::test_mode(0, 0);
        let requested = Config::test_mode(1, 2);
        let mut slot = ConfigSlot::default();
        let view = ConfigView {
            slot: &raw const slot,
            generation: 0,
            current: &raw const current,
            requested: &raw const requested,
        };
        // SAFETY: Both owners and the initialized slot are pinned on this
        // thread. The closure returns the native backend readiness.
        unsafe {
            assert_eq!(
                view.read_mode(|| CURRENT | HAS_OUTPUT),
                CURRENT | HAS_OUTPUT | WANTS_TILE | WANTS_FULLSCREEN
            );
            current.replace_test_mode(1, 2);
            assert_eq!(
                view.read_mode(|| CURRENT),
                CURRENT | WANTS_TILE | TILE_MATCHES | WANTS_FULLSCREEN | IS_FULLSCREEN
            );
            slot.generation = 1;
            assert_eq!(
                view.read_mode(|| panic!("superseded read called the backend")),
                0
            );
        }
    }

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
        dispatch(
            &mut unchanged,
            Phase::Request,
            || true,
            Fixture::query,
            Fixture::apply,
        );
        assert!(matches!(
            unchanged.actions,
            [Some(Action::Tile), None, None]
        ));
        let mut newly_changed = fixture();
        newly_changed.fullscreen_differs = false;
        dispatch(
            &mut newly_changed,
            Phase::Request,
            || true,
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
            Phase::Request,
            || true,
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
        dispatch(
            &mut closed,
            Phase::Request,
            || true,
            Fixture::query,
            Fixture::apply,
        );
        assert!(matches!(closed.actions, [Some(Action::Tile), None, None]));
    }

    #[test]
    fn resumed_request_only_applies_outstanding_fullscreen() {
        let mut outstanding = fixture();
        dispatch(
            &mut outstanding,
            Phase::Fullscreen,
            || true,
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
            Phase::Fullscreen,
            || true,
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
                    } else if matches!(effect, AddAxes | Defer) {
                        actions[1] = Some(effect);
                    }
                },
            );
            assert_eq!(context.1, [Some(RemoveAxes), expected]);
        }
    }

    #[test]
    fn fullscreen_order_rechecks_after_effects() {
        use ModeEffect::*;

        let sequence = |change: Option<(ModeEffect, c_uint)>| {
            let mut context = (CURRENT | HAS_OUTPUT | WANTS_FULLSCREEN, [None; 5], 0);
            mode_transition(
                &mut context,
                true,
                |(state, _, _)| *state,
                |(state, effects, count), effect| {
                    effects[*count] = Some(effect);
                    *count += 1;
                    if effect == SetFullscreen {
                        *state |= IS_FULLSCREEN;
                    }
                    if let Some((after, clear)) = change
                        && effect == after
                    {
                        *state &= !clear;
                    }
                    true
                },
            );
            context.1
        };
        assert_eq!(
            sequence(None),
            [
                Some(AnimateFullscreen),
                Some(SetFullscreen),
                Some(RaiseFullscreen),
                Some(PublishFullscreen),
                Some(ResizeFullscreen)
            ]
        );
        assert_eq!(
            sequence(Some((AnimateFullscreen, HAS_OUTPUT))),
            [
                Some(AnimateFullscreen),
                Some(DeferFullscreen),
                None,
                None,
                None
            ]
        );
        assert_eq!(
            sequence(Some((PublishFullscreen, CURRENT))),
            [
                Some(AnimateFullscreen),
                Some(SetFullscreen),
                Some(RaiseFullscreen),
                Some(PublishFullscreen),
                None
            ]
        );
    }

    #[test]
    fn tiling_does_not_resize_after_animation_supersedes_it() {
        use ModeEffect::*;

        let mut context = (CURRENT | HAS_OUTPUT | WANTS_TILE | TILE_MATCHES, [None; 3]);
        mode_transition(
            &mut context,
            false,
            |(state, _)| *state,
            |(state, effects), effect| {
                match effect {
                    PrepareTile => effects[0] = Some(effect),
                    AnimateTile => {
                        effects[1] = Some(effect);
                        *state &= !CURRENT;
                    }
                    _ => effects[2] = Some(effect),
                }
                true
            },
        );
        assert_eq!(context.1, [Some(PrepareTile), Some(AnimateTile), None]);
    }
}
