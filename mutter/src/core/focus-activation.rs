// SPDX-License-Identifier: GPL-2.0-or-later
// Port of Mutter 51.1 display-private.h, display.c and window.c focus policy.
// Original copyright and license notices are retained in those files.

use core::ffi::{c_int, c_uint};

/// Compare X server timestamps using the original cutoff and CurrentTime rule.
/// The X11 bell caller can supply a widened Xlib Time subtraction.
fn xserver_time_is_before(first: u64, second: u64) -> bool {
    let cutoff = u64::from(u32::MAX / 2);
    first == 0
        || (second != 0
            && ((first < second && second - first < cutoff)
                || (first > second && first - second > cutoff)))
}

#[unsafe(no_mangle)]
extern "C" fn gr8_xserver_time_is_before(first: u64, second: u64) -> c_int {
    xserver_time_is_before(first, second).into()
}

#[repr(u32)]
enum FocusTimestamp {
    Accept,
    Roundtrip,
    ClampToFocus,
    Reject,
}

#[unsafe(no_mangle)]
extern "C" fn gr8_focus_timestamp_policy(
    timestamp: u32,
    last_focus_time: u32,
    last_user_time: u32,
) -> c_uint {
    let decision = if timestamp == 0 {
        FocusTimestamp::Roundtrip
    } else if xserver_time_is_before(timestamp.into(), last_focus_time.into()) {
        if xserver_time_is_before(timestamp.into(), last_user_time.into()) {
            FocusTimestamp::Reject
        } else {
            FocusTimestamp::ClampToFocus
        }
    } else {
        FocusTimestamp::Accept
    };
    decision as c_uint
}

#[repr(u32)]
enum ActivationTimestamp {
    AllowSwitch,
    Roundtrip,
    DemandAttention,
}

#[unsafe(no_mangle)]
extern "C" fn gr8_activation_timestamp_policy(timestamp: u32, last_user_time: u32) -> c_uint {
    let decision = if timestamp == 0 {
        ActivationTimestamp::Roundtrip
    } else if xserver_time_is_before(timestamp.into(), last_user_time.into()) {
        ActivationTimestamp::DemandAttention
    } else {
        ActivationTimestamp::AllowSwitch
    };
    decision as c_uint
}

#[repr(u32)]
enum ActivationWorkspace {
    Keep,
    MoveTransient,
    DemandAttention,
}

#[unsafe(no_mangle)]
extern "C" fn gr8_activation_workspace_policy(
    allow_workspace_switch: c_int,
    is_transient: c_int,
    on_all_workspaces: c_int,
    on_requested_workspace: c_int,
) -> c_uint {
    let decision = if is_transient != 0 && on_all_workspaces == 0 {
        // Preference dialogs should appear on the source window's workspace.
        ActivationWorkspace::MoveTransient
    } else if is_transient == 0 && allow_workspace_switch == 0 && on_requested_workspace == 0 {
        // An untimestamped request from a non-transient cannot switch workspaces.
        ActivationWorkspace::DemandAttention
    } else {
        ActivationWorkspace::Keep
    };
    decision as c_uint
}

#[unsafe(no_mangle)]
extern "C" fn gr8_activation_should_raise(raise_on_click: c_int, source_is_pager: c_int) -> c_int {
    (raise_on_click != 0 || source_is_pager != 0).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xserver_time_handles_current_time_and_the_exact_cutoff() {
        for (first, second, before) in [
            (0, 0, true),
            (0, 1, true),
            (1, 0, false),
            (3, 3, false),
            (1, 0x7fff_ffff, true),
            (1, 0x8000_0000, false),
            (0x8000_0000, 1, false),
            (1, 0x8000_0001, false),
            (0x8000_0001, 1, true),
            (0xffff_ffff, 1, true),
        ] {
            assert_eq!(xserver_time_is_before(first, second), before);
        }
    }

    #[test]
    fn focus_and_activation_keep_distinct_timestamp_rules() {
        assert_eq!(
            gr8_focus_timestamp_policy(0, 10, 11),
            FocusTimestamp::Roundtrip as c_uint
        );
        assert_eq!(
            gr8_focus_timestamp_policy(10, 11, 10),
            FocusTimestamp::ClampToFocus as c_uint
        );
        assert_eq!(
            gr8_focus_timestamp_policy(10, 11, 11),
            FocusTimestamp::Reject as c_uint
        );
        assert_eq!(
            gr8_focus_timestamp_policy(10, 10, 11),
            FocusTimestamp::Accept as c_uint
        );
        assert_eq!(
            gr8_activation_timestamp_policy(10, 11),
            ActivationTimestamp::DemandAttention as c_uint
        );
    }
}
