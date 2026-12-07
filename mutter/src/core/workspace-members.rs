// SPDX-License-Identifier: GPL-2.0-or-later
// Window membership and MRU order from Mutter 51.1.

extern crate alloc;

#[cfg(not(test))]
use super::{List, g_list_prepend, g_object_ref};
use alloc::{boxed::Box, vec::Vec};
use core::cell::RefCell;
use core::ffi::{c_int, c_uint, c_void};

type Window = *mut c_void;
type Owner = RefCell<WorkspaceMembers>;
type IsSticky = unsafe extern "C" fn(Window) -> c_int;

// Membership and focus order are separate indexes of the same observed
// windows. Mutter unlinks both before the window can be destroyed.
struct WorkspaceMembers {
    windows: Vec<Window>,
    mru: Vec<Window>,
}

impl WorkspaceMembers {
    fn new() -> Self {
        Self {
            windows: Vec::new(),
            mru: Vec::new(),
        }
    }

    fn prepend(&mut self, window: Window) {
        debug_assert!(!self.windows.contains(&window) && !self.mru.contains(&window));
        self.windows.insert(0, window);
        self.mru.insert(0, window);
    }

    fn unlink(&mut self, window: Window) {
        self.windows.retain(|&member| member != window);
        self.mru.retain(|&member| member != window);
    }

    fn clear(&mut self) {
        *self = Self::new();
    }

    fn front(&mut self, window: Window) -> bool {
        let Some(index) = self.mru.iter().position(|&member| member == window) else {
            return false;
        };
        self.mru[..=index].rotate_right(1);
        true
    }

    fn before(&mut self, window: Window, anchor: Option<Window>) -> bool {
        let Some(index) = self.mru.iter().position(|&member| member == window) else {
            return false;
        };
        self.mru.remove(index);
        let destination = anchor
            .and_then(|anchor| self.mru.iter().position(|&member| member == anchor))
            .unwrap_or(self.mru.len());
        self.mru.insert(destination, window);
        true
    }

    fn after_if_before(&mut self, window: Window, anchor: Window) {
        let first = self.mru.iter().position(|&member| member == window);
        let last = self.mru.iter().position(|&member| member == anchor);
        if let (Some(first), Some(last)) = (first, last)
            && first < last
        {
            self.mru[first..=last].rotate_left(1);
        }
    }
}

fn promote(
    owner: &Owner,
    window: Window,
    on_target: bool,
    explicitly_sticky: bool,
    sticky: bool,
    mut is_sticky: impl FnMut(Window) -> bool,
) {
    if on_target || explicitly_sticky {
        owner.borrow_mut().front(window);
    } else if sticky {
        let snapshot = {
            let state = owner.borrow();
            if !state.mru.contains(&window) {
                return;
            }
            state.mru.clone()
        };
        let before = snapshot
            .into_iter()
            .find(|&member| member != window && is_sticky(member));
        owner.borrow_mut().before(window, before);
    }
}

#[unsafe(no_mangle)]
extern "C" fn gr8_workspace_members_new() -> *mut Owner {
    Box::into_raw(Box::new(RefCell::new(WorkspaceMembers::new())))
}

/// SAFETY: GObject finalization transfers the unique initialized owner.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_workspace_members_free(owner: *mut Owner) {
    // SAFETY: No foreign call remains active on a finalized workspace.
    unsafe { drop(Box::from_raw(owner)) };
}

#[unsafe(no_mangle)]
extern "C" fn gr8_workspace_members_clear(owner: &Owner) {
    owner.borrow_mut().clear();
}

#[unsafe(no_mangle)]
extern "C" fn gr8_workspace_members_contains(owner: &Owner, window: Window) -> c_int {
    let state = owner.borrow();
    let member = state.windows.contains(&window);
    debug_assert_eq!(member, state.mru.contains(&window));
    c_int::from(member)
}

#[unsafe(no_mangle)]
extern "C" fn gr8_workspace_members_count(owner: &Owner) -> c_uint {
    owner.borrow().windows.len() as c_uint
}

#[unsafe(no_mangle)]
extern "C" fn gr8_workspace_members_prepend(owner: &Owner, window: Window) {
    owner.borrow_mut().prepend(window);
}

#[unsafe(no_mangle)]
extern "C" fn gr8_workspace_members_unlink(owner: &Owner, window: Window) {
    owner.borrow_mut().unlink(window);
}

/// SAFETY: The caller pins the workspace and the managed windows. The native
/// predicate only reads the window's exclusive workspace identity.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_workspace_members_promote(
    owner: &Owner,
    window: Window,
    on_target: c_int,
    explicitly_sticky: c_int,
    sticky: c_int,
    is_sticky: IsSticky,
) {
    promote(
        owner,
        window,
        on_target != 0,
        explicitly_sticky != 0,
        sticky != 0,
        // SAFETY: The managed window remains live, with no Rust state borrow.
        |member| unsafe { is_sticky(member) != 0 },
    );
}

#[unsafe(no_mangle)]
extern "C" fn gr8_workspace_members_demote(owner: &Owner, window: Window) -> c_int {
    c_int::from(owner.borrow_mut().before(window, None))
}

#[unsafe(no_mangle)]
extern "C" fn gr8_workspace_members_after(owner: &Owner, window: Window, anchor: Window) {
    owner.borrow_mut().after_if_before(window, anchor);
}

/// SAFETY: The caller pins the workspace on the compositor thread. Every
/// indexed window is still managed and holds an ordinary GObject reference.
/// The caller receives a new GLib list with an owned reference to every window.
#[cfg(not(test))]
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_workspace_members_snapshot(owner: &Owner, mru: c_int) -> *mut List {
    let snapshot = {
        let state = owner.borrow();
        if mru != 0 {
            state.mru.clone()
        } else {
            state.windows.clone()
        }
    };
    let mut list = core::ptr::null_mut();
    for window in snapshot.into_iter().rev() {
        // SAFETY: Managed windows still have non-toggle references so taking
        // a reference cannot invoke callbacks during construction.
        list = unsafe { g_list_prepend(list, g_object_ref(window)) };
    }
    list
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn membership_and_mru_change_together_but_preserve_their_own_order() {
        let windows = [0u8, 1, 2];
        let [a, b, c] = each(&windows);
        let mut members = WorkspaceMembers::new();
        for window in [a, b, c] {
            members.prepend(window);
        }
        assert_eq!(members.windows, [c, b, a]);
        assert_eq!(members.mru, [c, b, a]);
        assert!(members.front(a));
        assert_eq!(members.windows, [c, b, a]);
        assert_eq!(members.mru, [a, c, b]);

        members.unlink(c);
        assert_eq!(members.windows, [b, a]);
        assert_eq!(members.mru, [a, b]);
        members.prepend(c);
        assert_eq!(members.windows, [c, b, a]);
        assert_eq!(members.mru, [c, a, b]);
        members.clear();
        assert!(members.windows.is_empty());
        assert!(members.mru.is_empty());
    }

    #[test]
    fn sticky_promotion_leaves_other_workspaces_recency_intact() {
        let windows = [0u8, 1, 2, 3];
        let [a, b, c, d] = each(&windows);
        let members = RefCell::new(WorkspaceMembers::new());
        for window in [d, c, b, a] {
            members.borrow_mut().prepend(window);
        }
        promote(&members, c, false, false, true, |window| window == d);
        assert_eq!(members.borrow().mru, [a, b, c, d]);
        promote(&members, d, false, false, true, |window| {
            assert!(members.try_borrow_mut().is_ok());
            window == b || window == d
        });
        assert_eq!(members.borrow().mru, [a, d, b, c]);
        promote(&members, c, false, true, true, |_| {
            panic!("explicit sticky goes to front")
        });
        assert_eq!(members.borrow().mru, [c, a, d, b]);
        assert_eq!(members.borrow().windows, [a, b, c, d]);
    }

    #[test]
    fn lower_and_focus_denial_change_only_mru_order() {
        let windows = [0u8, 1, 2, 3];
        let [a, b, c, d] = each(&windows);
        let mut members = WorkspaceMembers::new();
        for window in [d, c, b, a] {
            members.prepend(window);
        }

        members.after_if_before(a, c);
        assert_eq!(members.mru, [b, c, a, d]);
        members.after_if_before(d, c);
        assert_eq!(members.mru, [b, c, a, d]);
        assert!(members.before(b, None));
        assert_eq!(members.mru, [c, a, d, b]);
        assert_eq!(members.windows, [a, b, c, d]);
    }

    fn each<const N: usize>(windows: &[u8; N]) -> [Window; N] {
        core::array::from_fn(|i| core::ptr::from_ref(&windows[i]).cast_mut().cast())
    }
}
