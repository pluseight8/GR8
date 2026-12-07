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

// Inline storage in MetaDisplayPrivate. The focus request clock and the
// interaction clock have independent update rules even though they start equal.
#[repr(C)]
struct DisplayTimestamps {
    last_focus: u32,
    last_user: u32,
}

const _: () = {
    assert!(size_of::<DisplayTimestamps>() == size_of::<[u32; 2]>());
    assert!(align_of::<DisplayTimestamps>() == align_of::<[u32; 2]>());
};

impl DisplayTimestamps {
    fn new(timestamp: u32) -> Self {
        Self {
            last_focus: timestamp,
            last_user: timestamp,
        }
    }

    fn note_user_time(&mut self, timestamp: u32) {
        if xserver_time_is_before(self.last_user.into(), timestamp.into()) {
            self.last_user = timestamp;
        }
    }

    fn focus_policy(&self, timestamp: &mut u32) -> FocusTimestamp {
        if *timestamp == 0 {
            FocusTimestamp::Roundtrip
        } else if xserver_time_is_before((*timestamp).into(), self.last_focus.into()) {
            if xserver_time_is_before((*timestamp).into(), self.last_user.into()) {
                FocusTimestamp::Reject
            } else {
                *timestamp = self.last_focus;
                FocusTimestamp::ClampToFocus
            }
        } else {
            FocusTimestamp::Accept
        }
    }
}

// The display provides aligned inline storage for the owning GObject's
// lifetime. Each borrowed call is a main-thread leaf, with no callbacks.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_display_timestamps_init(times: *mut DisplayTimestamps, timestamp: u32) {
    // SAFETY: The caller owns the inline storage. Reinitializing this plain
    // value after the startup roundtrip has no destructor to run.
    unsafe { times.write(DisplayTimestamps::new(timestamp)) };
}

#[unsafe(no_mangle)]
extern "C" fn gr8_display_timestamps_last_focus(times: &DisplayTimestamps) -> u32 {
    times.last_focus
}

#[unsafe(no_mangle)]
extern "C" fn gr8_display_timestamps_last_user(times: &DisplayTimestamps) -> u32 {
    times.last_user
}

#[unsafe(no_mangle)]
extern "C" fn gr8_display_timestamps_set_focus(times: &mut DisplayTimestamps, timestamp: u32) {
    times.last_focus = timestamp;
}

#[unsafe(no_mangle)]
extern "C" fn gr8_display_timestamps_set_user(times: &mut DisplayTimestamps, timestamp: u32) {
    times.last_user = timestamp;
}

#[unsafe(no_mangle)]
extern "C" fn gr8_display_timestamps_note_user(times: &mut DisplayTimestamps, timestamp: u32) {
    times.note_user_time(timestamp);
}

#[unsafe(no_mangle)]
extern "C" fn gr8_focus_timestamp_policy(times: &DisplayTimestamps, timestamp: &mut u32) -> c_uint {
    times.focus_policy(timestamp) as c_uint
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
    fn display_timestamps_keep_focus_and_interaction_independent() {
        let mut times = DisplayTimestamps::new(u32::MAX - 2);
        assert_eq!(times.last_focus, u32::MAX - 2);
        assert_eq!(times.last_user, u32::MAX - 2);

        times.note_user_time(2);
        times.note_user_time(u32::MAX);
        times.note_user_time(0);
        assert_eq!(times.last_user, 2);
        assert_eq!(times.last_focus, u32::MAX - 2);

        times.last_focus = 17;
        let mut timestamp = 2;
        assert!(matches!(
            times.focus_policy(&mut timestamp),
            FocusTimestamp::ClampToFocus
        ));
        assert_eq!(timestamp, 17);
        assert_eq!(times.last_user, 2);
    }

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
        let validate_focus = |mut timestamp, last_focus, last_user| {
            gr8_focus_timestamp_policy(
                &DisplayTimestamps {
                    last_focus,
                    last_user,
                },
                &mut timestamp,
            )
        };
        assert_eq!(
            validate_focus(0, 10, 11),
            FocusTimestamp::Roundtrip as c_uint
        );
        assert_eq!(
            validate_focus(10, 11, 10),
            FocusTimestamp::ClampToFocus as c_uint
        );
        assert_eq!(validate_focus(10, 11, 11), FocusTimestamp::Reject as c_uint);
        assert_eq!(validate_focus(10, 10, 11), FocusTimestamp::Accept as c_uint);
        assert_eq!(
            gr8_activation_timestamp_policy(10, 11),
            ActivationTimestamp::DemandAttention as c_uint
        );
    }
}
