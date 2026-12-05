// SPDX-License-Identifier: GPL-2.0-or-later
// Derived from the workspace manager in Mutter 51.1.
// The original copyright and license notices remain in meta-workspace-manager.c.

use core::ffi::{c_int, c_uint, c_void};

#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(test, derive(Debug))]
#[repr(C)]
enum ReorderEffect {
    Commit,
    ActiveChanged,
    IndexChanged,
    QueueWorkarea,
    Reordered,
}

#[repr(C)]
struct ReorderState {
    live: c_int,
    active_index: c_int,
    affected: c_int,
}

fn reorder_workspaces(
    index: c_int,
    new_index: c_int,
    active_index: c_int,
    mut apply: impl FnMut(ReorderEffect, c_int) -> ReorderState,
) {
    use ReorderEffect::*;

    if index == new_index {
        return;
    }

    let order = apply(Commit, new_index);
    if order.live == 0 {
        return;
    }
    if active_index != order.active_index && apply(ActiveChanged, 0).live == 0 {
        return;
    }
    for affected in 0..order.affected {
        if apply(IndexChanged, affected).live == 0 {
            return;
        }
    }
    if apply(QueueWorkarea, 0).live != 0 {
        apply(Reordered, 0);
    }
}

/// # Safety
///
/// The synchronous adapter owns a live manager and keeps all captured
/// workspace identities alive through recursive GObject signal delivery.
/// It checks membership before notifying a captured object.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_reorder_workspaces(
    context: *mut c_void,
    index: c_int,
    new_index: c_int,
    active_index: c_int,
    apply: unsafe extern "C" fn(*mut c_void, ReorderEffect, c_int) -> ReorderState,
) {
    reorder_workspaces(index, new_index, active_index, |step, index| {
        // SAFETY: C owns this context until all synchronous effects return.
        unsafe { apply(context, step, index) }
    });
}

#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(test, derive(Debug))]
#[repr(C)]
enum LifecycleEffect {
    Inspect,
    Create,
    ActivateSubject,
    SelectNeighbor,
    Relocate,
    ActivateReplacement,
    Detach,
    SyncPreferences,
    ActiveChanged,
    IndexChanged,
    QueueWorkarea,
    Added,
    Removed,
    CountChanged,
    CaptureTail,
    SelectTailWorkspace,
    InspectActiveTail,
    SelectCreatedWorkspace,
}

const LIVE: c_uint = 1 << 0;
const CURRENT: c_uint = 1 << 1;
const MEMBER: c_uint = 1 << 2;
const ACTIVE: c_uint = 1 << 3;
const EMPTY: c_uint = 1 << 4;
const REPLACEMENT_MEMBER: c_uint = 1 << 5;
const STATIC_WORKSPACES: c_uint = 1 << 6;
const ACTIVE_INDEX_CHANGED: c_uint = 1 << 7;
const DETACHED: c_uint = 1 << 8;
const NEWER_ACTIVATION: c_uint = 1 << 9;
const ACTIVE_IN_TAIL: c_uint = 1 << 10;

#[repr(C)]
struct LifecycleState {
    flags: c_uint,
    index: c_int,
    count: c_int,
    affected: c_int,
    created: c_int,
}

impl LifecycleState {
    fn has(&self, flags: c_uint) -> bool {
        self.flags & flags == flags
    }
}

fn append_workspace(
    activate: bool,
    mut apply: impl FnMut(LifecycleEffect, c_int) -> LifecycleState,
) -> bool {
    use LifecycleEffect::*;

    let mut created = apply(Create, 0);
    if !created.has(LIVE | MEMBER) {
        return false;
    }
    if activate && !created.has(NEWER_ACTIVATION) {
        created = apply(ActivateSubject, 0);
        if !created.has(LIVE | MEMBER) {
            return false;
        }
    }
    if created.has(STATIC_WORKSPACES) && !apply(SyncPreferences, 0).has(LIVE | MEMBER) {
        return false;
    }
    if !apply(QueueWorkarea, 0).has(LIVE | MEMBER) || !apply(Added, 0).has(LIVE) {
        return false;
    }
    apply(CountChanged, 0).has(LIVE | MEMBER)
}

fn neighbor_index(index: c_int) -> c_int {
    if index == 0 { 1 } else { index - 1 }
}

fn remove_workspace(mut apply: impl FnMut(LifecycleEffect, c_int) -> LifecycleState) {
    use LifecycleEffect::*;

    let initial = apply(Inspect, 0);
    if !initial.has(LIVE | MEMBER) || initial.count <= 1 {
        return;
    }
    if !apply(SelectNeighbor, neighbor_index(initial.index)).has(LIVE | MEMBER | REPLACEMENT_MEMBER)
    {
        return;
    }

    let mut state = apply(Relocate, 0);
    // A handler may remove the chosen destination. Continue with a live
    // neighbor only if each such retry reduces the remaining list.
    let mut previous_count = initial.count;
    while state.has(LIVE | MEMBER)
        && (!state.has(EMPTY) || state.has(ACTIVE))
        && !state.has(REPLACEMENT_MEMBER)
        && state.count > 1
        && state.count < previous_count
    {
        previous_count = state.count;
        if !apply(SelectNeighbor, neighbor_index(state.index))
            .has(LIVE | MEMBER | REPLACEMENT_MEMBER)
        {
            return;
        }
        state = apply(Relocate, 0);
    }

    if !state.has(LIVE | MEMBER | EMPTY) {
        return;
    }
    if state.has(ACTIVE) {
        if !state.has(REPLACEMENT_MEMBER) || state.has(NEWER_ACTIVATION) {
            return;
        }
        state = apply(ActivateReplacement, 0);
        if !state.has(LIVE | MEMBER) || state.has(ACTIVE) {
            return;
        }
        // A nested removal can use the still-listed source as a
        // destination. Move those windows before attempting the detach.
        if !state.has(EMPTY) {
            if !state.has(REPLACEMENT_MEMBER)
                && (state.count <= 1
                    || !apply(SelectNeighbor, neighbor_index(state.index))
                        .has(LIVE | MEMBER | REPLACEMENT_MEMBER))
            {
                return;
            }
            state = apply(Relocate, 0);
            if !state.has(LIVE | MEMBER | EMPTY) || state.has(ACTIVE) {
                return;
            }
        }
    }

    let detached = apply(Detach, 0);
    if !detached.has(LIVE | DETACHED) {
        return;
    }
    if detached.has(STATIC_WORKSPACES) && !apply(SyncPreferences, 0).has(LIVE) {
        return;
    }
    if detached.has(ACTIVE_INDEX_CHANGED) && !apply(ActiveChanged, 0).has(LIVE) {
        return;
    }
    for affected in 0..detached.affected {
        if !apply(IndexChanged, affected).has(LIVE) {
            return;
        }
    }
    if apply(QueueWorkarea, 0).has(LIVE) && apply(Removed, 0).has(LIVE) {
        apply(CountChanged, 0);
    }
}

fn resize_workspaces(
    requested: c_int,
    mut apply: impl FnMut(LifecycleEffect, c_int) -> LifecycleState,
) {
    use LifecycleEffect::*;

    let mut state = apply(Inspect, 0);
    if requested <= 0 || !state.has(LIVE | CURRENT) || requested == state.count {
        return;
    }

    let mut changed = false;
    if requested > state.count {
        for _ in state.count..requested {
            let previous_count = state.count;
            state = apply(Create, 0);
            if !state.has(LIVE) {
                return;
            }
            changed |= state.created > 0;
            if !state.has(CURRENT) || state.count <= previous_count || state.count >= requested {
                break;
            }
        }
    } else {
        let captured = apply(CaptureTail, requested - 1);
        if !captured.has(LIVE | CURRENT | REPLACEMENT_MEMBER) {
            return;
        }
        for index in 0..captured.affected {
            let subject = apply(SelectTailWorkspace, index);
            if !subject.has(LIVE | CURRENT | MEMBER | REPLACEMENT_MEMBER)
                || !apply(Relocate, 0).has(LIVE | CURRENT | MEMBER | REPLACEMENT_MEMBER | EMPTY)
            {
                return;
            }
        }
        let active = apply(InspectActiveTail, 0);
        if active.has(ACTIVE_IN_TAIL)
            && (active.has(NEWER_ACTIVATION) || !apply(ActivateReplacement, 0).has(LIVE | CURRENT))
        {
            return;
        }
        for index in 0..captured.affected {
            let subject = apply(SelectTailWorkspace, index);
            if !subject.has(LIVE | CURRENT | MEMBER | EMPTY) || subject.has(ACTIVE) {
                break;
            }
            let detached = apply(Detach, 0);
            changed |= detached.has(DETACHED);
            if !detached.has(LIVE | CURRENT | DETACHED) {
                break;
            }
        }
    }

    if !changed {
        return;
    }
    let final_state = apply(QueueWorkarea, 0);
    if !final_state.has(LIVE) {
        return;
    }
    for index in 0..final_state.created {
        let created = apply(SelectCreatedWorkspace, index);
        if !created.has(LIVE) {
            return;
        }
        if created.has(MEMBER) && !apply(Added, 0).has(LIVE) {
            return;
        }
    }
    apply(CountChanged, 0);
}

enum LifecycleAction {
    Append,
    Remove,
    Resize,
}

/// # Safety
///
/// The synchronous adapter owns a live manager and every captured workspace.
/// It validates live membership before using any identity after an effect.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_workspace_lifecycle(
    context: *mut c_void,
    action: c_int,
    argument: c_int,
    apply: unsafe extern "C" fn(*mut c_void, LifecycleEffect, c_int) -> LifecycleState,
) -> c_int {
    let apply = |step, index| {
        // SAFETY: C owns this context until all synchronous effects return.
        unsafe { apply(context, step, index) }
    };
    let action = match action {
        0 => LifecycleAction::Append,
        1 => LifecycleAction::Remove,
        2 => LifecycleAction::Resize,
        _ => return 0,
    };
    match action {
        LifecycleAction::Append => c_int::from(append_workspace(argument != 0, apply)),
        LifecycleAction::Remove => {
            remove_workspace(apply);
            0
        }
        LifecycleAction::Resize => {
            resize_workspaces(argument, apply);
            0
        }
    }
}

#[cfg(test)]
mod tests {
    extern crate std;

    use super::*;

    #[test]
    fn reorder_publishes_active_then_indices_then_completed_order() {
        let mut events = std::vec::Vec::new();
        reorder_workspaces(0, 2, 0, |step, index| {
            events.push((step, index));
            ReorderState {
                live: 1,
                active_index: 2,
                affected: 3,
            }
        });
        assert_eq!(
            events,
            [
                (ReorderEffect::Commit, 2),
                (ReorderEffect::ActiveChanged, 0),
                (ReorderEffect::IndexChanged, 0),
                (ReorderEffect::IndexChanged, 1),
                (ReorderEffect::IndexChanged, 2),
                (ReorderEffect::QueueWorkarea, 0),
                (ReorderEffect::Reordered, 0),
            ]
        );
    }

    #[test]
    fn reorder_noop_and_close_do_not_emit_stale_effects() {
        reorder_workspaces(2, 2, 2, |_, _| unreachable!());
        let mut events = std::vec::Vec::new();
        reorder_workspaces(0, 2, 0, |step, _| {
            events.push(step);
            ReorderState {
                live: i32::from(step != ReorderEffect::ActiveChanged),
                active_index: 2,
                affected: 3,
            }
        });
        assert_eq!(
            events,
            [ReorderEffect::Commit, ReorderEffect::ActiveChanged]
        );
    }
}
