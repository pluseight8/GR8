// SPDX-License-Identifier: GPL-2.0-or-later
// Port of Mutter 51.1 membership sequences. Original notices are retained
// in window.c and workspace.c. GObjects and GLib own the persistent lists.

use core::ffi::{c_int, c_uint, c_void};
use core::ptr;

type Object = *mut c_void;

#[repr(C)]
struct Entry {
    workspace: Object,
    present: c_int,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
enum Effect {
    Install,
    Unlink,
    Prepend,
    Invalidate,
    UpdateFocus,
    Removed,
    Added,
    Count,
    Appearance,
    Queue,
    Backend,
    StickyProperty,
    Changed,
}

#[derive(Clone, Copy)]
enum Destination {
    Single(Object),
    All,
    Unmanage,
}

impl Destination {
    fn includes(self, workspace: Object) -> bool {
        match self {
            Self::Single(id) => id == workspace,
            Self::All => true,
            Self::Unmanage => false,
        }
    }
}

fn transfer(
    rows: &[Entry],
    destination: Destination,
    mut apply: impl FnMut(Effect, Object) -> bool,
) -> bool {
    use Effect::*;
    let none = ptr::null_mut();
    if !apply(Install, none) {
        return false;
    }

    // No callbacks into observers until every list and the owning window
    // agree. Reinsert shared entries at the head, as on a Mutter sticky flip.
    for e in rows {
        if e.present != 0 {
            apply(Unlink, e.workspace);
        }
        if destination.includes(e.workspace) {
            apply(Prepend, e.workspace);
        }
    }
    for e in rows {
        if e.present != 0 || destination.includes(e.workspace) {
            apply(Invalidate, e.workspace);
        }
    }
    // Preserve remove-before-add and the per-workspace notification order.
    // Each effect checks that the workspace still belongs to the manager.
    let mut current = true;
    for event in [Removed, Added] {
        for e in rows {
            let needed = if event == Removed {
                e.present != 0
            } else {
                destination.includes(e.workspace)
            };
            if needed {
                if current {
                    current = apply(UpdateFocus, e.workspace);
                }
                if current {
                    current = apply(event, e.workspace);
                }
                // The count is a live property. Even a superseded transfer
                // owes its original source a change notification.
                current &= apply(Count, e.workspace);
            }
        }
    }
    if !current {
        return false;
    }
    for effect in [Appearance, Queue, Backend, StickyProperty, Changed] {
        if !apply(effect, none) {
            return false;
        }
    }
    true
}

type Apply = unsafe extern "C" fn(Object, Effect, Object) -> c_int;

#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_workspace_transfer(
    context: Object,
    rows: *const Entry,
    len: c_uint,
    target: Object,
    all: c_int,
    apply: Apply,
) -> c_int {
    let destination = if all != 0 {
        Destination::All
    } else if target.is_null() {
        Destination::Unmanage
    } else {
        Destination::Single(target)
    };
    let rows = if len == 0 {
        &[]
    } else {
        // SAFETY: The native scope owns an immutable Gr8MembershipEntry
        // array and holds its objects through this synchronous call.
        unsafe { core::slice::from_raw_parts(rows, len as usize) }
    };
    transfer(rows, destination, |effect, workspace| {
        // SAFETY: The supplied function and context remain live. Workspace
        // identities come only from the held snapshot, never a live GList.
        unsafe { apply(context, effect, workspace) != 0 }
    }) as c_int
}

type Populate = unsafe extern "C" fn(Object, Effect, c_uint) -> c_int;

#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_workspace_populate(context: Object, len: c_uint, apply: Populate) {
    let publish = |effect, i| {
        // SAFETY: The caller pins the new workspace and owns an immutable
        // array of len referenced sticky windows through this call.
        unsafe { apply(context, effect, i) != 0 }
    };
    // Install every sticky window before the first observer can inspect the
    // new workspace. A nested move of one window does not supersede others.
    for i in 0..len {
        publish(Effect::Prepend, i);
    }
    for i in 0..len {
        if publish(Effect::Invalidate, i) && publish(Effect::UpdateFocus, i) {
            publish(Effect::Added, i);
        }
        publish(Effect::Count, i);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
enum Sticky {
    Single,
    All,
    Monitor,
}

#[unsafe(no_mangle)]
extern "C" fn gr8_workspace_sticky(
    always: c_int,
    requested: c_int,
    override_redirect: c_int,
    primary_only: c_int,
    secondary: c_int,
    unmanaging: c_int,
) -> Sticky {
    if primary_only != 0 && secondary != 0 && unmanaging == 0 {
        Sticky::Monitor
    } else if always != 0 || requested != 0 || override_redirect != 0 {
        Sticky::All
    } else {
        Sticky::Single
    }
}

#[derive(Clone, Copy)]
#[repr(C)]
struct InitialWorkspace {
    index: c_int,
    present: c_int,
}

/// # Safety
/// The caller supplies live, initialized window storage on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_workspace_initial_read(
    state: *const InitialWorkspace,
) -> InitialWorkspace {
    // SAFETY: The native window remains live through this copy.
    unsafe { state.read() }
}

/// # Safety
/// The caller supplies live, writable window storage on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_workspace_initial_store(
    state: *mut InitialWorkspace,
    index: c_int,
    present: c_int,
) {
    // SAFETY: No foreign effects are dispatched while borrowing this storage.
    let state = unsafe { &mut *state };
    if present != 0 {
        state.index = index;
    }
    state.present = present;
}

#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(test, derive(Debug))]
#[repr(C)]
enum InitialEffect {
    Prepare,
    HintAll,
    HintIndex,
    Inherit,
    PlaceAll,
    PlaceActive,
    UpdateStruts,
}

const INITIAL_STICKY: c_uint = 1 << 0;
const INITIAL_FALLBACK: c_uint = 1 << 1;
const INITIAL_INHERITED: c_uint = 1 << 2;
const ALL_WORKSPACES: c_int = -1;

#[repr(C)]
struct InitialState {
    hint: InitialWorkspace,
    flags: c_uint,
}

fn assign_initial_workspace(
    default_sticky: bool,
    mut apply: impl FnMut(InitialEffect, c_int) -> InitialState,
) {
    use InitialEffect::*;
    let mut state = apply(Prepare, default_sticky.into());
    if state.hint.present != 0 {
        if state.hint.index == ALL_WORKSPACES {
            state = apply(HintAll, 0);
        } else if state.flags & INITIAL_STICKY == 0 {
            state = apply(HintIndex, state.hint.index);
        } else {
            state = apply(PlaceAll, 0);
        }
    }

    // Sticky windows have no single workspace. The original constructor
    // still reaches fallback and can inherit a transient parent's placement.
    if state.flags & INITIAL_FALLBACK == 0 {
        return;
    }
    state = apply(Inherit, 0);
    if state.flags & INITIAL_INHERITED == 0 {
        let fallback = if state.flags & INITIAL_STICKY != 0 {
            PlaceAll
        } else {
            PlaceActive
        };
        apply(fallback, 1);
    }
    apply(UpdateStruts, 0);
}

/// # Safety
/// C retains the constructed window and its workspace manager during effects.
/// The callback reads live workspace membership on every call.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_workspace_assign_initial(
    context: Object,
    default_sticky: c_int,
    apply: unsafe extern "C" fn(Object, InitialEffect, c_int) -> InitialState,
) {
    assign_initial_workspace(default_sticky != 0, |effect, value| {
        // SAFETY: The native constructor retains the objects for this call.
        unsafe { apply(context, effect, value) }
    });
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
enum FamilyAction {
    Move,
    Stick,
    Unstick,
    Inspect,
    UnstickFamily,
}

const LIVE: c_uint = 1 << 0;
const RELATED: c_uint = 1 << 1;
const MODAL: c_uint = 1 << 2;
const REQUESTED: c_uint = 1 << 3;
const STICKY: c_uint = 1 << 4;
const AT_TARGET: c_uint = 1 << 5;

fn family(
    action: FamilyAction,
    ancestors: c_uint,
    len: c_uint,
    mut apply: impl FnMut(FamilyAction, c_uint) -> c_uint,
) -> bool {
    use FamilyAction::*;
    let mut follow_parent = true;
    for i in 0..len {
        let ancestor = i >= ancestors;
        if ancestor && !follow_parent {
            break;
        }
        let mut state = apply(Inspect, i);
        if state & LIVE == 0 {
            return false;
        }
        if state & RELATED == 0 {
            continue;
        }
        if i == 0 || ancestor {
            // Workspace changes follow every ancestor. Sticky changes climb
            // only through modal dialogs, including their first normal parent.
            follow_parent = action == Move || state & MODAL != 0;
        }
        if action == Move {
            if state & REQUESTED != 0 {
                state = apply(UnstickFamily, i);
                if state & LIVE == 0 {
                    return false;
                }
            }
            if state & (STICKY | AT_TARGET | RELATED) != RELATED {
                continue;
            }
        } else if (state & REQUESTED != 0) == (action == Stick) {
            continue;
        }
        if apply(action, i) & LIVE == 0 {
            return false;
        }
    }
    true
}

type Visit = unsafe extern "C" fn(Object, FamilyAction, c_uint) -> c_uint;

#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_workspace_family(
    context: Object,
    action: c_uint,
    ancestors: c_uint,
    len: c_uint,
    visit: Visit,
) -> c_int {
    let action = match action {
        0 => FamilyAction::Move,
        1 => FamilyAction::Stick,
        2 => FamilyAction::Unstick,
        _ => return 0,
    };
    family(action, ancestors, len, |step, index| {
        // SAFETY: C passes a private array of referenced windows. The index
        // is in 0..len and the context outlives the call.
        unsafe { visit(context, step, index) }
    }) as c_int
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn monitor_stickiness_ends_when_unmanaging() {
        assert_eq!(gr8_workspace_sticky(0, 0, 0, 1, 1, 0), Sticky::Monitor);
        assert_eq!(gr8_workspace_sticky(0, 0, 0, 1, 1, 1), Sticky::Single);
        assert_eq!(gr8_workspace_sticky(0, 1, 0, 1, 1, 1), Sticky::All);
        assert_eq!(gr8_workspace_sticky(0, 0, 0, 0, 1, 0), Sticky::Single);
        assert_eq!(gr8_workspace_sticky(1, 0, 0, 0, 0, 0), Sticky::All);
        assert_eq!(gr8_workspace_sticky(0, 0, 1, 0, 0, 0), Sticky::All);
    }

    #[test]
    fn only_moves_propagate_above_the_first_nonmodal_parent() {
        for (action, expected) in [
            (FamilyAction::Move, 0b11111),
            (FamilyAction::Stick, 0b01111),
        ] {
            let mut visited = 0;
            // Modal root, transient child, modal parent, normal grandparent
            // and another ancestor. A non-modal child cannot break the chain.
            assert!(family(action, 2, 5, |effect, i| {
                if effect == action {
                    visited |= 1 << i;
                }
                LIVE | RELATED | if i == 0 || i == 2 { MODAL } else { 0 }
            }));
            assert_eq!(visited, expected);
        }
    }

    #[test]
    fn explicit_unstick_does_not_override_monitor_policy() {
        let mut unstuck = false;
        assert!(family(FamilyAction::Move, 1, 1, |effect, _| {
            match effect {
                FamilyAction::Inspect => LIVE | RELATED | REQUESTED | STICKY,
                FamilyAction::UnstickFamily => {
                    unstuck = true;
                    LIVE | RELATED | STICKY
                }
                other => panic!("unexpected {other:?}"),
            }
        }));
        assert!(unstuck);
    }

    #[test]
    fn supersession_does_not_move_remaining_family() {
        assert!(!family(FamilyAction::Move, 1, 4, |effect, i| {
            assert_eq!(i, 0);
            if effect == FamilyAction::Move {
                0
            } else {
                LIVE | RELATED
            }
        }));
    }

    #[test]
    fn superseded_transfer_cannot_publish_stale_window_state() {
        use Effect::*;
        let a = ptr::without_provenance_mut(1);
        let b = ptr::without_provenance_mut(2);
        let rows = [
            Entry {
                workspace: a,
                present: 1,
            },
            Entry {
                workspace: b,
                present: 0,
            },
        ];
        let mut removed = false;
        let mut counts = 0;
        assert!(!transfer(&rows, Destination::Single(b), |effect, _| {
            if removed {
                assert_eq!(effect, Count);
                counts += 1;
            }
            removed |= effect == Removed;
            !removed
        }));
        assert_eq!(counts, 2);
    }

    #[test]
    fn every_callback_sees_completed_single_and_sticky_transfers() {
        use Effect::*;
        let ids = [1, 2, 3].map(ptr::without_provenance_mut);
        let mut entries = [false; 3];
        for destination in [
            Destination::Single(ids[1]),
            Destination::Single(ids[0]),
            Destination::All,
            Destination::Single(ids[2]),
            Destination::Unmanage,
        ] {
            let old = entries;
            let rows = core::array::from_fn::<_, 3, _>(|i| Entry {
                workspace: ids[i],
                present: entries[i] as c_int,
            });
            let expected = ids.map(|w| destination.includes(w));
            let mut removed = [false; 3];
            let mut added = [false; 3];
            assert!(transfer(&rows, destination, |effect, workspace| {
                let idx = ids.iter().position(|id| *id == workspace);
                match effect {
                    Install => (),
                    Unlink => assert!(core::mem::replace(&mut entries[idx.unwrap()], false)),
                    Prepend => assert!(!core::mem::replace(&mut entries[idx.unwrap()], true)),
                    _ => assert_eq!(entries, expected),
                }
                match effect {
                    Removed => removed[idx.unwrap()] = true,
                    Added => {
                        assert_eq!(removed, old);
                        added[idx.unwrap()] = true;
                    }
                    Changed => assert_eq!(added, expected),
                    _ => (),
                }
                true
            }));
            assert_eq!(entries, expected);
        }
    }
}
