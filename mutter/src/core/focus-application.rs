// SPDX-License-Identifier: GPL-2.0-or-later
// Port of the focus application sequences. Upstream notices remain in display.c and window.c.

use core::ffi::{c_int, c_uint, c_void};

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

#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_apply_display_focus(context: *mut c_void, callback: DisplayCallback) {
    display_focus(|effect| {
        // SAFETY: The adapter and its operation context live through this synchronous call.
        unsafe { callback(context, effect) }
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
