// SPDX-License-Identifier: GPL-2.0-or-later
// Port of the activation sequence. Upstream notices remain in workspace.c.

use core::ffi::{c_uint, c_void};

const CURRENT: c_uint = 1 << 0;
const SAME: c_uint = 1 << 1;
const HAS_PREVIOUS: c_uint = 1 << 2;
const EXPLICIT_FOCUS: c_uint = 1 << 3;
const DRAGGED_WINDOW: c_uint = 1 << 4;
const NEWER_LOCAL_FOCUS: c_uint = 1 << 5;
const DEFERRED: c_uint = 1 << 6;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
enum Effect {
    Snapshot,
    SameWorkspaceFocus,
    Prepare,
    SetActive,
    NotifyManager,
    NotifyNew,
    Accessibility,
    NotifyPrevious,
    ShowDesktop,
    MoveDraggedWindow,
    QueueVisibility,
    Animate,
    ChooseFocus,
    ActivateWindow,
    RefreshFocusAppearance,
    RaiseDraggedWindow,
    FocusDefault,
    Complete,
    Recover,
}

fn switch_workspace(mut apply: impl FnMut(Effect) -> c_uint) {
    use Effect::*;

    let initial = apply(Snapshot);
    if initial & CURRENT == 0 {
        return;
    }
    if initial & SAME != 0 {
        apply(SameWorkspaceFocus);
        return;
    }

    if apply(Prepare) & CURRENT == 0 {
        return;
    }
    for effect in [SetActive, NotifyManager, NotifyNew, Accessibility] {
        if apply(effect) & CURRENT == 0 {
            apply(Recover);
            return;
        }
    }
    if initial & HAS_PREVIOUS == 0 {
        return;
    }
    for effect in [
        NotifyPrevious,
        ShowDesktop,
        MoveDraggedWindow,
        QueueVisibility,
    ] {
        if apply(effect) & CURRENT == 0 {
            apply(Recover);
            return;
        }
    }

    finish_switch(apply);
}

fn finish_switch(mut apply: impl FnMut(Effect) -> c_uint) {
    use Effect::*;

    match apply(Animate) & (CURRENT | DEFERRED) {
        CURRENT => {}
        status if status & DEFERRED != 0 => return,
        _ => {
            apply(Recover);
            return;
        }
    }

    let focus = apply(ChooseFocus);
    if focus & CURRENT == 0 {
        apply(Recover);
        return;
    }
    if focus & NEWER_LOCAL_FOCUS == 0 {
        let applied = if focus & EXPLICIT_FOCUS != 0 {
            apply(ActivateWindow) & CURRENT != 0 && apply(RefreshFocusAppearance) & CURRENT != 0
        } else if focus & DRAGGED_WINDOW != 0 {
            apply(RaiseDraggedWindow) & CURRENT != 0
        } else {
            apply(FocusDefault) & CURRENT != 0
        };
        if !applied {
            apply(Recover);
            return;
        }
    }
    apply(Complete);
}

type Callback = unsafe extern "C" fn(*mut c_void, Effect) -> c_uint;

#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_activate_workspace(context: *mut c_void, callback: Callback) {
    switch_workspace(|effect| {
        // SAFETY: C pins the operation's objects and owns the synchronous context.
        // No Rust reference to a GObject or to its mutable state crosses the callback.
        unsafe { callback(context, effect) }
    });
}

#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_resume_workspace_switch(context: *mut c_void, callback: Callback) {
    finish_switch(|effect| {
        // SAFETY: C owns the deferred operation and keeps its objects alive for this call.
        unsafe { callback(context, effect) }
    });
}

#[cfg(test)]
mod tests {
    extern crate std;

    use super::*;
    use std::vec::Vec;

    const NORMAL: &[Effect] = &[
        Effect::Snapshot,
        Effect::Prepare,
        Effect::SetActive,
        Effect::NotifyManager,
        Effect::NotifyNew,
        Effect::Accessibility,
        Effect::NotifyPrevious,
        Effect::ShowDesktop,
        Effect::MoveDraggedWindow,
        Effect::QueueVisibility,
        Effect::Animate,
        Effect::ChooseFocus,
        Effect::ActivateWindow,
        Effect::RefreshFocusAppearance,
        Effect::Complete,
    ];

    #[test]
    fn normal_activation_publishes_the_workspace_before_moving_and_focusing() {
        let mut observed = Vec::new();
        switch_workspace(|effect| {
            observed.push(effect);
            CURRENT | HAS_PREVIOUS | EXPLICIT_FOCUS
        });
        assert_eq!(observed, NORMAL);
    }

    #[test]
    fn a_superseded_activation_runs_reconciliation_at_every_callback_boundary() {
        for boundary in 2..NORMAL.len() - 1 {
            let mut observed = Vec::new();
            switch_workspace(|effect| {
                observed.push(effect);
                if effect == NORMAL[boundary] {
                    0
                } else {
                    CURRENT | HAS_PREVIOUS | EXPLICIT_FOCUS
                }
            });
            let mut expected = NORMAL[..=boundary].to_vec();
            expected.push(Effect::Recover);
            assert_eq!(observed, expected);
        }
    }

    #[test]
    fn focus_choice_is_read_after_compositor_callbacks() {
        for (flags, effect) in [
            (EXPLICIT_FOCUS, Some(Effect::ActivateWindow)),
            (DRAGGED_WINDOW, Some(Effect::RaiseDraggedWindow)),
            (0, Some(Effect::FocusDefault)),
            (NEWER_LOCAL_FOCUS | EXPLICIT_FOCUS, None),
        ] {
            let mut observed = Vec::new();
            switch_workspace(|step| {
                observed.push(step);
                CURRENT
                    | HAS_PREVIOUS
                    | if step == Effect::ChooseFocus {
                        flags
                    } else {
                        0
                    }
            });
            assert_eq!(observed.get(12).copied(), effect.or(Some(Effect::Complete)));
        }
    }

    #[test]
    fn a_plugin_reentry_waits_until_its_animation_can_be_submitted() {
        let mut observed = Vec::new();
        switch_workspace(|effect| {
            observed.push(effect);
            if effect == Effect::Animate {
                CURRENT | DEFERRED
            } else {
                CURRENT | HAS_PREVIOUS
            }
        });
        assert_eq!(observed, NORMAL[..=10]);

        observed.clear();
        finish_switch(|effect| {
            observed.push(effect);
            CURRENT
        });
        assert_eq!(
            observed,
            [
                Effect::Animate,
                Effect::ChooseFocus,
                Effect::FocusDefault,
                Effect::Complete
            ]
        );
    }
}
