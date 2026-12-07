// SPDX-License-Identifier: GPL-2.0-or-later
// Port of the move/resize pipeline. Upstream notices remain in window.c.

#[path = "window-geometry-state.rs"]
mod window_geometry_state;

use crate::geometry::Rectangle;
use crate::window_geometry::{
    MOVE_ACTION, PUBLISH_POSITION, PUBLISH_SIZE, RESIZE_ACTION, SAVE_UNCONSTRAINED,
    SYNC_COMPOSITOR, UPDATE_UNCONSTRAINED, USER_ACTION, move_rect_between_rects,
    move_resize_monitor_flags, move_resize_placement, move_resize_publication, prepare_move_resize,
};
use core::ffi::{c_int, c_uint, c_void};

const CONFIGURE_REQUEST: c_uint = 1 << 0;
const WAYLAND_FINISH: c_uint = 1 << 4;
const CONSTRAIN: c_uint = 1 << 13;
const WAYLAND_FORCE_CONFIGURE: c_uint = 1 << 15;
const CALCULATE_PLACEMENT: c_uint = 1 << 2;

const LIVE: c_uint = 1 << 1;
const PLACED: c_uint = 1 << 2;
const HAS_MONITOR: c_uint = 1 << 3;
const TIED_TO_DRAG: c_uint = 1 << 4;
const FLOATING: c_uint = 1 << 5;
const HAS_ORIGIN_AREA: c_uint = 1 << 6;
const HAS_TARGET_AREA: c_uint = 1 << 7;

#[repr(C)]
#[derive(Default)]
struct Geometry {
    unconstrained: Rectangle,
    constrained: Rectangle,
    temporary: Rectangle,
    origin_area: Rectangle,
    target_area: Rectangle,
    gravity: c_uint,
    wayland_scale: c_int,
    rel_x: c_int,
    rel_y: c_int,
    result: c_uint,
    monitor_flags: c_uint,
    remember_monitor: c_int,
    did_placement: c_int,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
enum GeometryEffect {
    NotifyPosition = 0,
    NotifySize = 1,
    SaveUnconstrained = 2,
    SyncCompositor = 3,
    RefreshMonitor = 4,
    MoveAttached = 5,
    UpdateTileMatches = 6,
    Snapshot = 7,
    Unqueue = 8,
    Constrain = 9,
    ResolvePlacement = 10,
    ApplyBackend = 11,
    RebaseProtocol = 12,
}

fn finish_move_resize(
    result: c_uint,
    placed: bool,
    mut apply: impl FnMut(GeometryEffect) -> bool,
) -> bool {
    let effects = move_resize_publication(result, placed);
    if effects & PUBLISH_POSITION != 0 && !apply(GeometryEffect::NotifyPosition) {
        return false;
    }
    if effects & PUBLISH_SIZE != 0 && !apply(GeometryEffect::NotifySize) {
        return false;
    }
    if effects & SAVE_UNCONSTRAINED != 0 && !apply(GeometryEffect::SaveUnconstrained) {
        return false;
    }
    if effects & SYNC_COMPOSITOR != 0 && !apply(GeometryEffect::SyncCompositor) {
        return false;
    }
    apply(GeometryEffect::RefreshMonitor)
        && apply(GeometryEffect::MoveAttached)
        && apply(GeometryEffect::UpdateTileMatches)
}

fn move_resize(
    requested: Rectangle,
    flags: c_uint,
    place_flags: c_uint,
    mut apply: impl FnMut(GeometryEffect, &mut Geometry) -> c_uint,
) -> Option<Rectangle> {
    use GeometryEffect::*;

    let mut geometry = Geometry {
        monitor_flags: move_resize_monitor_flags(flags),
        remember_monitor: c_int::from(
            flags & (MOVE_ACTION | USER_ACTION) == MOVE_ACTION | USER_ACTION,
        ),
        ..Geometry::default()
    };
    let mut status = apply(Snapshot, &mut geometry);
    if status & CURRENT == 0 {
        return None;
    }
    let input_scale = geometry.wayland_scale.max(1);
    geometry.did_placement =
        c_int::from(status & PLACED == 0 && place_flags & CALCULATE_PLACEMENT != 0);
    if flags & WAYLAND_FINISH == 0 && apply(Unqueue, &mut geometry) & CURRENT == 0 {
        return None;
    }

    geometry.unconstrained =
        prepare_move_resize(geometry.temporary, requested, flags, geometry.gravity);
    geometry.constrained = geometry.unconstrained;
    if flags & CONSTRAIN != 0 && status & (HAS_MONITOR | TIED_TO_DRAG) == HAS_MONITOR {
        status = apply(Constrain, &mut geometry);
    }
    let rebased = status & CURRENT == 0;
    if rebased {
        // A superseded compositor request may be dropped. A live client
        // still needs its X11 response or Wayland commit processing. Base
        // it on the newer frame and keep the committed Wayland size.
        if status & LIVE == 0
            || flags & (CONFIGURE_REQUEST | WAYLAND_FINISH | WAYLAND_FORCE_CONFIGURE) == 0
            || apply(RebaseProtocol, &mut geometry) & CURRENT == 0
        {
            return None;
        }
        geometry.did_placement = 0;
        geometry.constrained = geometry.temporary;
        geometry.unconstrained = geometry.temporary;
        if flags & (WAYLAND_FINISH | RESIZE_ACTION) == WAYLAND_FINISH | RESIZE_ACTION {
            let rescale = |size| {
                let scaled = i64::from(size) * i64::from(geometry.wayland_scale.max(1))
                    / i64::from(input_scale);
                scaled.clamp(i64::from(c_int::MIN), i64::from(c_int::MAX)) as c_int
            };
            geometry.unconstrained.width = rescale(requested.width);
            geometry.unconstrained.height = rescale(requested.height);
        }
    } else if move_resize_placement(
        &mut geometry.unconstrained,
        geometry.constrained,
        geometry.did_placement != 0,
        status & PLACED != 0,
    ) && status & FLOATING == 0
    {
        let areas = apply(ResolvePlacement, &mut geometry);
        if areas & CURRENT == 0 {
            return None;
        }
        if areas & HAS_TARGET_AREA != 0 {
            let from = (areas & HAS_ORIGIN_AREA != 0).then_some(geometry.origin_area);
            geometry.unconstrained =
                move_rect_between_rects(geometry.unconstrained, from, geometry.target_area);
        }
    }

    if apply(ApplyBackend, &mut geometry) & CURRENT == 0 {
        return None;
    }
    let result = if rebased {
        geometry.result & !UPDATE_UNCONSTRAINED
    } else {
        geometry.result
    };
    let completed = finish_move_resize(result, geometry.did_placement != 0, |effect| {
        apply(effect, &mut geometry) & CURRENT != 0
    });
    (completed && !rebased).then_some(geometry.constrained)
}

/// # Safety
/// The caller pins the window and context throughout the synchronous call.
/// The callback can change the supplied per-call value but must not retain
/// it. A non-null output points to a writable caller-owned rectangle.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_move_resize_window(
    context: *mut c_void,
    requested: Rectangle,
    flags: c_uint,
    place_flags: c_uint,
    output: *mut Rectangle,
    apply: unsafe extern "C" fn(*mut c_void, c_uint, *mut Geometry) -> c_uint,
) -> c_int {
    let result = move_resize(requested, flags, place_flags, |effect, geometry| {
        // SAFETY: The caller and callback keep the context live and do not
        // hold on to the per-call value across effects or recursive entry.
        unsafe { apply(context, effect as c_uint, geometry) }
    });
    if let Some(result) = result {
        if !output.is_null() {
            // SAFETY: The caller supplies writable storage.
            unsafe { output.write(result) };
        }
        1
    } else {
        0
    }
}

const CURRENT: c_uint = 1 << 0;
const MAIN_CHANGED: c_uint = 1 << 1;
const HAS_OLD_MONITOR: c_uint = 1 << 2;
const HAS_NEW_MONITOR: c_uint = 1 << 3;
const ACTIVE_WORKSPACE_REQUIRED: c_uint = 1 << 4;
const HIGHEST_SCALE_CHANGED: c_uint = 1 << 5;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
enum MonitorEffect {
    SelectMain = 0,
    UpdateSticky = 1,
    JoinActiveWorkspace = 2,
    UpdateBackendScale = 3,
    LeaveOldMonitor = 4,
    EnterNewMonitor = 5,
    NotifyMain = 6,
    RecalculateFeatures = 7,
    CheckFullscreen = 8,
    SelectHighestScale = 9,
    NotifyHighestScale = 10,
}

fn update_monitor(flags: c_uint, mut apply: impl FnMut(MonitorEffect) -> c_uint) {
    use MonitorEffect::*;

    let selected = apply(SelectMain);
    if selected & CURRENT == 0 {
        return;
    }

    if selected & MAIN_CHANGED != 0 {
        let sticky = apply(UpdateSticky);
        if sticky & CURRENT == 0 {
            return;
        }
        let user_operation = flags & 1 != 0;
        if user_operation
            && sticky & ACTIVE_WORKSPACE_REQUIRED != 0
            && apply(JoinActiveWorkspace) & CURRENT == 0
        {
            return;
        }
        if apply(UpdateBackendScale) & CURRENT == 0
            || (selected & HAS_OLD_MONITOR != 0 && apply(LeaveOldMonitor) & CURRENT == 0)
            || (selected & HAS_NEW_MONITOR != 0 && apply(EnterNewMonitor) & CURRENT == 0)
            || apply(NotifyMain) & CURRENT == 0
            || apply(RecalculateFeatures) & CURRENT == 0
            || apply(CheckFullscreen) & CURRENT == 0
        {
            return;
        }
    }

    if apply(SelectHighestScale) & (CURRENT | HIGHEST_SCALE_CHANGED)
        == CURRENT | HIGHEST_SCALE_CHANGED
    {
        apply(NotifyHighestScale);
    }
}

/// # Safety
/// The synchronous callback owns the object references and reports whether
/// its monitor transition is still current after every reentrant effect.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_update_window_monitor(
    context: *mut c_void,
    flags: c_uint,
    apply: unsafe extern "C" fn(*mut c_void, c_uint) -> c_uint,
) {
    // SAFETY: The caller keeps context and its GObjects alive throughout the call.
    update_monitor(flags, |effect| unsafe { apply(context, effect as c_uint) });
}

#[cfg(test)]
mod tests {
    extern crate std;

    use super::*;
    use GeometryEffect::*;
    use std::{vec, vec::Vec};

    #[test]
    fn completion_preserves_effect_order() {
        let all_effects = [
            NotifyPosition,
            NotifySize,
            SaveUnconstrained,
            SyncCompositor,
            RefreshMonitor,
            MoveAttached,
            UpdateTileMatches,
        ];
        for result in 0..32 {
            for placed in [false, true] {
                let expected = [
                    result & 1 != 0,
                    result & 2 != 0,
                    result & 16 != 0 || placed,
                    result & 11 != 0 || placed,
                    true,
                    true,
                    true,
                ];
                let mut reference = all_effects
                    .into_iter()
                    .zip(expected)
                    .filter_map(|(effect, run)| run.then_some(effect));
                assert!(finish_move_resize(result, placed, |effect| {
                    assert_eq!(reference.next(), Some(effect));
                    true
                }));
                assert_eq!(reference.next(), None);
            }
        }
    }

    #[test]
    fn stale_operation_never_overwrites_a_nested_result() {
        for signal in [NotifyPosition, NotifySize, RefreshMonitor, MoveAttached] {
            let mut last_effect = None;
            assert!(!finish_move_resize(1 | 2 | 16, true, |effect| {
                last_effect = Some(effect);
                effect != signal
            }));
            assert_eq!(last_effect, Some(signal));
        }
    }

    #[test]
    fn normal_dispatch_preserves_backend_inputs_and_wayland_queue() {
        let frame = Rectangle {
            x: 30,
            y: 40,
            width: 300,
            height: 200,
        };
        let request = Rectangle {
            x: 110,
            y: 140,
            width: 600,
            height: 400,
        };
        let constrained = Rectangle {
            x: 120,
            y: 160,
            ..request
        };
        for wayland_finish in [false, true] {
            for has_monitor in [false, true] {
                for tied_to_drag in [false, true] {
                    let mut effects = Vec::new();
                    let flags = MOVE_ACTION
                        | RESIZE_ACTION
                        | CONSTRAIN
                        | if wayland_finish {
                            WAYLAND_FINISH
                        } else {
                            CONFIGURE_REQUEST
                        };
                    let result =
                        move_resize(request, flags, CALCULATE_PLACEMENT, |effect, value| {
                            effects.push(effect);
                            match effect {
                                Snapshot => {
                                    value.temporary = frame;
                                    value.rel_x = 18;
                                    value.rel_y = 63;
                                }
                                Constrain => {
                                    assert_eq!(value.unconstrained, request);
                                    value.constrained = constrained;
                                    value.rel_x = 21;
                                    value.rel_y = 24;
                                }
                                ApplyBackend => {
                                    assert_eq!(value.temporary, frame);
                                    assert_eq!(value.unconstrained, value.constrained);
                                    assert_eq!(value.did_placement, 1);
                                }
                                _ => {}
                            }
                            CURRENT
                                | (c_uint::from(has_monitor) * HAS_MONITOR)
                                | (c_uint::from(tied_to_drag) * TIED_TO_DRAG)
                        });
                    let use_constraints = has_monitor && !tied_to_drag;
                    let mut expected = vec![Snapshot];
                    if !wayland_finish {
                        expected.push(Unqueue);
                    }
                    if use_constraints {
                        expected.push(Constrain);
                    }
                    expected.extend([
                        ApplyBackend,
                        SaveUnconstrained,
                        SyncCompositor,
                        RefreshMonitor,
                        MoveAttached,
                        UpdateTileMatches,
                    ]);
                    assert_eq!(effects, expected);
                    assert_eq!(
                        result,
                        Some(if use_constraints {
                            constrained
                        } else {
                            request
                        })
                    );
                }
            }
        }
    }

    #[test]
    fn stale_constraint_only_dispatches_live_required_protocol_work() {
        let old = Rectangle {
            x: 30,
            y: 40,
            width: 300,
            height: 200,
        };
        let request = Rectangle {
            x: 110,
            y: 140,
            width: 600,
            height: 400,
        };
        let current = Rectangle {
            x: 410,
            y: 200,
            ..old
        };
        for request_flags in [
            0,
            CONFIGURE_REQUEST,
            WAYLAND_FINISH,
            WAYLAND_FORCE_CONFIGURE,
        ] {
            for (alive, newer_commit) in [(false, false), (true, false), (true, true)] {
                let mut effects = Vec::new();
                let result = move_resize(
                    request,
                    MOVE_ACTION | RESIZE_ACTION | CONSTRAIN | request_flags,
                    CALCULATE_PLACEMENT,
                    |effect, value| {
                        effects.push(effect);
                        match effect {
                            Snapshot => {
                                value.temporary = old;
                                value.wayland_scale = 2;
                            }
                            Constrain => {
                                value.constrained = request;
                                return if alive { LIVE } else { 0 };
                            }
                            RebaseProtocol if newer_commit => return 0,
                            RebaseProtocol => {
                                value.temporary = current;
                                value.wayland_scale = 3;
                            }
                            ApplyBackend => {
                                assert_eq!(value.constrained, current);
                                assert_eq!(value.did_placement, 0);
                                let expected = if request_flags == WAYLAND_FINISH {
                                    Rectangle {
                                        width: request.width * 3 / 2,
                                        height: request.height * 3 / 2,
                                        ..current
                                    }
                                } else {
                                    current
                                };
                                assert_eq!(value.unconstrained, expected);
                                value.result = UPDATE_UNCONSTRAINED | 2;
                            }
                            _ => {}
                        }
                        CURRENT | LIVE | HAS_MONITOR
                    },
                );
                assert_eq!(result, None);
                assert_eq!(
                    effects.contains(&RebaseProtocol),
                    alive && request_flags != 0
                );
                let send = alive && request_flags != 0 && !newer_commit;
                assert_eq!(effects.contains(&ApplyBackend), send);
                assert_eq!(effects.contains(&NotifySize), send);
                assert!(!effects.contains(&SaveUnconstrained));
            }
        }
    }

    #[test]
    fn monitor_effect_order_and_invalidation() {
        use MonitorEffect::*;

        for old in 0..3 {
            for new in 0..3 {
                for flags in 0..4 {
                    for join in [false, true] {
                        for rescale in [false, true] {
                            let mut expected = vec![SelectMain];
                            if old != new {
                                expected.push(UpdateSticky);
                                if flags & 1 != 0 && join {
                                    expected.push(JoinActiveWorkspace);
                                }
                                expected.push(UpdateBackendScale);
                                if old != 0 {
                                    expected.push(LeaveOldMonitor);
                                }
                                if new != 0 {
                                    expected.push(EnterNewMonitor);
                                }
                                expected.extend([NotifyMain, RecalculateFeatures, CheckFullscreen]);
                            }
                            expected.push(SelectHighestScale);
                            if rescale {
                                expected.push(NotifyHighestScale);
                            }
                            for stop_after in 1..=expected.len() + 1 {
                                let mut actual = Vec::new();
                                update_monitor(flags, |effect| {
                                    actual.push(effect);
                                    if actual.len() == stop_after {
                                        return 0;
                                    }
                                    CURRENT
                                        | match effect {
                                            SelectMain => {
                                                (c_uint::from(old != new) * MAIN_CHANGED)
                                                    | (c_uint::from(old != 0) * HAS_OLD_MONITOR)
                                                    | (c_uint::from(new != 0) * HAS_NEW_MONITOR)
                                            }
                                            UpdateSticky => {
                                                c_uint::from(join) * ACTIVE_WORKSPACE_REQUIRED
                                            }
                                            SelectHighestScale => {
                                                c_uint::from(rescale) * HIGHEST_SCALE_CHANGED
                                            }
                                            _ => 0,
                                        }
                                });
                                assert_eq!(actual, expected[..stop_after.min(expected.len())]);
                            }
                        }
                    }
                }
            }
        }
    }
}
