// SPDX-License-Identifier: GPL-2.0-or-later
// Port of the move/resize pipeline. Upstream notices remain in window.c.

use core::ffi::{c_int, c_uint, c_void};

const MOVED: c_uint = 1 << 0;
const RESIZED: c_uint = 1 << 1;
const STATE_CHANGED: c_uint = 1 << 3;
const UPDATE_UNCONSTRAINED: c_uint = 1 << 4;

const USER_ACTION: c_uint = 1 << 1;
const MOVE_ACTION: c_uint = 1 << 2;
const FORCE_MONITOR_UPDATE: c_uint = 1 << 10;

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
}

fn finish_move_resize(
    result: c_uint,
    placed: bool,
    mut apply: impl FnMut(GeometryEffect) -> bool,
) -> bool {
    if result & MOVED != 0 && !apply(GeometryEffect::NotifyPosition) {
        return false;
    }
    if result & RESIZED != 0 && !apply(GeometryEffect::NotifySize) {
        return false;
    }
    if (placed || result & UPDATE_UNCONSTRAINED != 0) && !apply(GeometryEffect::SaveUnconstrained) {
        return false;
    }
    if (placed || result & (MOVED | RESIZED | STATE_CHANGED) != 0)
        && !apply(GeometryEffect::SyncCompositor)
    {
        return false;
    }
    apply(GeometryEffect::RefreshMonitor)
        && apply(GeometryEffect::MoveAttached)
        && apply(GeometryEffect::UpdateTileMatches)
}

/// # Safety
///
/// The caller pins the window and its per-operation context for the
/// synchronous call. The callback applies one effect and returns whether
/// the same operation is still current. No references to GObject fields
/// are kept here when an effect reenters the window manager.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_finish_move_resize(
    context: *mut c_void,
    result: c_uint,
    flags: c_uint,
    placed: c_int,
    current: c_int,
    apply: unsafe extern "C" fn(*mut c_void, c_uint, c_uint, c_int) -> c_int,
) -> c_int {
    let monitor_flags = c_uint::from(flags & USER_ACTION != 0)
        | (c_uint::from(flags & FORCE_MONITOR_UPDATE != 0) << 1);
    let remember_monitor = flags & (MOVE_ACTION | USER_ACTION) == MOVE_ACTION | USER_ACTION;
    c_int::from(
        current != 0
            && finish_move_resize(result, placed != 0, |effect| {
                // SAFETY: The caller provides a matching synchronous
                // callback and keeps the opaque context alive.
                unsafe {
                    apply(
                        context,
                        effect as c_uint,
                        monitor_flags,
                        remember_monitor.into(),
                    ) != 0
                }
            }),
    )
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
            assert!(!finish_move_resize(
                MOVED | RESIZED | UPDATE_UNCONSTRAINED,
                true,
                |effect| {
                    last_effect = Some(effect);
                    effect != signal
                }
            ));
            assert_eq!(last_effect, Some(signal));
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
