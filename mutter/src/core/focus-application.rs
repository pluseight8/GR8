// SPDX-License-Identifier: GPL-2.0-or-later
// Port of the focus application sequences. Upstream notices remain in display.c and window.c.

use core::ffi::{c_int, c_uint, c_void};

#[path = "display-focus-state.rs"]
mod display_focus_state;
use display_focus_state::{DisplayFocusState, with_emission};

const CURRENT: c_uint = 1 << 0;
const AVAILABLE: c_uint = 1 << 1;
const SAME_TARGET: c_uint = 1 << 2;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
enum DisplayEffect {
    Begin,
    RequestBackend,
    Blur,
    Install,
    Publish,
    Complete,
    Recover,
}

fn display_focus(mut effect: impl FnMut(DisplayEffect) -> c_uint) {
    use DisplayEffect::*;

    if effect(Begin) & (CURRENT | AVAILABLE) != CURRENT | AVAILABLE {
        return;
    }

    let requested = effect(RequestBackend);
    if requested & CURRENT == 0 {
        return;
    }
    if requested & AVAILABLE == 0 {
        effect(Recover);
        return;
    }
    if requested & SAME_TARGET == 0 {
        let blurred = effect(Blur);
        if blurred & CURRENT == 0 {
            return;
        }
        if blurred & AVAILABLE == 0 {
            effect(Recover);
            return;
        }
        let installed = effect(Install);
        if installed & CURRENT == 0 {
            return;
        }
        if installed & AVAILABLE == 0 {
            effect(Recover);
            return;
        }
    }

    let published = effect(Publish);
    if published & CURRENT != 0 {
        if published & AVAILABLE != 0 {
            effect(Complete);
        } else {
            effect(Recover);
        }
    }
}

type DisplayCallback = unsafe extern "C" fn(*mut c_void, DisplayEffect) -> c_uint;

/// SAFETY: C pins the initialized display state, the initialized stack
/// generation slot and the native operation context throughout dispatch.
/// The generation slot belongs to that same context and is separate from the owner.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_apply_display_focus(
    context: *mut c_void,
    state: *const DisplayFocusState,
    generation: *mut u64,
    callback: DisplayCallback,
) {
    // SAFETY: Snapshot the generation into the native operation before calling out.
    unsafe { generation.write((&*state).generation()) };
    display_focus(|effect| {
        // SAFETY: The adapter and its operation context live through this synchronous call.
        let run = || unsafe { callback(context, effect) };
        let facts = if effect == DisplayEffect::RequestBackend {
            // SAFETY: C retains the display while the native signal is delivered.
            unsafe { with_emission(state, run) }
        } else {
            run()
        };
        // SAFETY: Read the live owner and the operation slot only after reentry ends.
        if unsafe { generation.read() == (&*state).generation() } {
            facts
        } else {
            facts & !CURRENT
        }
    });
}

const CHANGING_WORKSPACE: c_uint = 1 << 1;
const OTHER_WINDOW_HAS_DRAG: c_uint = 1 << 2;
const HAS_MODAL: c_uint = 1 << 3;
const SHOWING: c_uint = 1 << 4;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
enum WindowEffect {
    Begin,
    ResolveModal,
    UseModal,
    FlushShowing,
    FocusBackend,
    UpdateMru,
    ClearStageFocus,
    FocusCloseDialog,
    ClearAttention,
}

fn window_focus(mut effect: impl FnMut(WindowEffect) -> c_uint) {
    use WindowEffect::*;

    let initial = effect(Begin);
    if initial & (CURRENT | CHANGING_WORKSPACE | OTHER_WINDOW_HAS_DRAG) != CURRENT {
        return;
    }
    let modal = effect(ResolveModal);
    if modal & CURRENT == 0 || modal & HAS_MODAL != 0 && effect(UseModal) & CURRENT == 0 {
        return;
    }
    let shown = effect(FlushShowing);
    if shown & (CURRENT | SHOWING) != CURRENT | SHOWING {
        return;
    }
    for next in [
        FocusBackend,
        UpdateMru,
        ClearStageFocus,
        FocusCloseDialog,
        ClearAttention,
    ] {
        if effect(next) & CURRENT == 0 {
            return;
        }
    }
}

type WindowCallback = unsafe extern "C" fn(*mut c_void, WindowEffect) -> c_uint;

#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_apply_window_focus(context: *mut c_void, callback: WindowCallback) {
    window_focus(|effect| {
        // SAFETY: The adapter owns the window references for the synchronous operation.
        unsafe { callback(context, effect) }
    });
}

#[repr(C)]
struct ModalListNode {
    data: *mut c_void,
    next: *const ModalListNode,
}

/// # Safety
///
/// C owns the readable GSList and its live windows, including the non-null
/// root. The modal-parent relation is acyclic. The synchronous callback only
/// reads a candidate and must preserve the list and windows.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_modal_transient(
    window: *mut c_void,
    list: *const ModalListNode,
    modal_parent: unsafe extern "C" fn(*mut c_void) -> *mut c_void,
) -> *mut c_void {
    let mut target = window;
    let mut cursor = list;
    while !cursor.is_null() {
        // SAFETY: C owns the live list. Copy both fields before calling C.
        let (candidate, next) = unsafe { ((*cursor).data, (*cursor).next) };
        // SAFETY: C keeps the candidate alive through this read-only query.
        if unsafe { modal_parent(candidate) } == target {
            target = candidate;
            // Select the first matching child of each newly chosen window.
            cursor = list;
        } else {
            cursor = next;
        }
    }

    if target == window {
        core::ptr::null_mut()
    } else {
        target
    }
}

#[unsafe(no_mangle)]
extern "C" fn gr8_focus_mru_position(
    on_target_workspace: c_uint,
    explicitly_sticky: c_uint,
    sticky: c_uint,
) -> c_uint {
    if on_target_workspace != 0 || explicitly_sticky != 0 {
        1 // front
    } else if sticky != 0 {
        2 // ahead of other sticky windows
    } else {
        0 // keep position
    }
}

#[unsafe(no_mangle)]
extern "C" fn gr8_focus_request_owns_effects(
    before: u64,
    after: u64,
    committed_expected_target: c_int,
) -> c_int {
    c_int::from(
        after == before || (after == before.wrapping_add(1) && committed_expected_target != 0),
    )
}

#[cfg(test)]
mod tests {
    extern crate std;

    use super::*;

    #[test]
    fn modal_selection_follows_the_first_branch_and_restarts_at_the_list_head() {
        struct Candidate {
            modal_parent: *mut c_void,
        }

        unsafe extern "C" fn modal_parent(window: *mut c_void) -> *mut c_void {
            // SAFETY: Each node contains a live test candidate.
            unsafe { (*window.cast::<Candidate>()).modal_parent }
        }

        let parent = [0, 0, 1, 2, 3, 0, 5, 0];
        let mut candidates = parent.map(|_| Candidate {
            modal_parent: core::ptr::null_mut(),
        });
        let base = candidates.as_mut_ptr();
        for (index, parent) in parent.into_iter().enumerate().skip(1).take(6) {
            // Non-modal candidate 7 retains its null modal parent.
            candidates[index].modal_parent = base.wrapping_add(parent).cast();
        }
        let order = [7, 3, 1, 4, 2, 5, 6];
        let mut nodes = order.map(|index| ModalListNode {
            data: base.wrapping_add(index).cast(),
            next: core::ptr::null(),
        });
        let list = nodes.as_mut_ptr();
        for index in 0..order.len() - 1 {
            // SAFETY: The pointers address distinct nodes in this array.
            unsafe { (*list.add(index)).next = list.add(index + 1) };
        }

        // SAFETY: All nodes and candidates remain live throughout the call.
        unsafe {
            assert_eq!(
                gr8_modal_transient(base.cast(), list, modal_parent),
                base.add(4).cast()
            );
            assert_eq!(
                gr8_modal_transient(base.add(5).cast(), list, modal_parent),
                base.add(6).cast()
            );
            assert!(gr8_modal_transient(base.add(6).cast(), list, modal_parent).is_null());
            assert!(gr8_modal_transient(base.cast(), core::ptr::null(), modal_parent).is_null());
        }
    }

    #[test]
    fn display_side_effects_end_at_the_superseded_boundary() {
        use DisplayEffect::*;
        let regular = [Begin, RequestBackend, Blur, Install, Publish, Complete];
        for (index, stop) in regular.iter().enumerate() {
            let mut observed = std::vec::Vec::new();
            display_focus(|effect| {
                observed.push(effect);
                if effect == *stop {
                    0
                } else {
                    CURRENT | AVAILABLE
                }
            });
            assert_eq!(observed, regular[..=index]);
        }
    }

    #[test]
    fn an_unavailable_target_requires_a_backend_correction() {
        use DisplayEffect::*;
        for (unavailable, expected) in [
            (RequestBackend, &[Begin, RequestBackend, Recover][..]),
            (Blur, &[Begin, RequestBackend, Blur, Recover][..]),
            (
                Install,
                &[Begin, RequestBackend, Blur, Install, Recover][..],
            ),
            (
                Publish,
                &[Begin, RequestBackend, Blur, Install, Publish, Recover][..],
            ),
        ] {
            let mut observed = std::vec::Vec::new();
            display_focus(|effect| {
                observed.push(effect);
                if effect == unavailable {
                    CURRENT
                } else {
                    CURRENT | AVAILABLE
                }
            });
            assert_eq!(observed, expected);
        }
    }

    #[test]
    fn window_post_effects_end_at_the_superseded_boundary() {
        use WindowEffect::*;
        let effects = [
            Begin,
            ResolveModal,
            UseModal,
            FlushShowing,
            FocusBackend,
            UpdateMru,
            ClearStageFocus,
            FocusCloseDialog,
            ClearAttention,
        ];
        for (index, stop) in effects.iter().enumerate() {
            let mut observed = std::vec::Vec::new();
            window_focus(|effect| {
                observed.push(effect);
                if effect == *stop {
                    0
                } else {
                    match effect {
                        ResolveModal => CURRENT | HAS_MODAL,
                        FlushShowing => CURRENT | SHOWING,
                        _ => CURRENT,
                    }
                }
            });
            assert_eq!(observed, effects[..=index]);
        }
    }

    #[test]
    fn only_a_single_expected_commit_can_keep_pending_window_effects() {
        assert_eq!(gr8_focus_request_owns_effects(4, 4, 0), 1);
        assert_eq!(gr8_focus_request_owns_effects(4, 5, 0), 0);
        assert_eq!(gr8_focus_request_owns_effects(4, 5, 1), 1);
        assert_eq!(gr8_focus_request_owns_effects(4, 6, 1), 0);
        assert_eq!(gr8_focus_request_owns_effects(u64::MAX, 0, 1), 1);
    }

    #[test]
    fn a_repeated_target_can_publish_an_unfinished_notification() {
        use DisplayEffect::*;

        let mut observed = std::vec::Vec::new();
        display_focus(|effect| {
            observed.push(effect);
            CURRENT | AVAILABLE | SAME_TARGET
        });
        assert_eq!(observed, [Begin, RequestBackend, Publish, Complete]);
    }
}
