// SPDX-License-Identifier: GPL-2.0-or-later
// Window frame transitions from Mutter 51.1. Upstream notices remain in the
// X11 frame and event handlers.

use core::cell::Cell;
use core::ffi::{c_int, c_uint};
use core::mem::{align_of, size_of};

const EXPECT_UNMAP: c_uint = 0;
const REQUEST_REPARENT: c_uint = 1;
const REMEMBER_FOCUS: c_uint = 2;
const CLEAR_FOCUS: c_uint = 3;
const UNMAP_NOTIFY: c_uint = 4;
const REPARENT_NOTIFY: c_uint = 5;
const MAP_NOTIFY: c_uint = 6;
const UNMAP_PENDING: c_uint = 7;
const REPARENT_PENDING: c_uint = 8;

#[derive(Clone, Copy, Default)]
struct FrameTransitions {
    unmaps: c_int,
    reparents: c_int,
    restore_focus: bool,
}

const _: () = {
    assert!(size_of::<Cell<FrameTransitions>>() <= size_of::<[c_uint; 3]>());
    assert!(align_of::<Cell<FrameTransitions>>() <= align_of::<[c_uint; 3]>());
};

impl FrameTransitions {
    fn update(&mut self, action: c_uint) -> c_int {
        match action {
            EXPECT_UNMAP => self.unmaps = self.unmaps.saturating_add(1),
            REQUEST_REPARENT => self.reparents = self.reparents.saturating_add(1),
            REMEMBER_FOCUS => self.restore_focus = true,
            CLEAR_FOCUS => self.restore_focus = false,
            UNMAP_NOTIFY if self.unmaps == 0 => return -1,
            UNMAP_NOTIFY => {
                self.unmaps -= 1;
                return self.unmaps;
            }
            REPARENT_NOTIFY if self.reparents == 0 => return 0,
            REPARENT_NOTIFY => {
                self.reparents -= 1;
                return c_int::from(self.reparents == 0);
            }
            MAP_NOTIFY => return c_int::from(self.restore_focus && self.reparents == 0),
            UNMAP_PENDING => return c_int::from(self.unmaps != 0),
            REPARENT_PENDING => return c_int::from(self.reparents != 0),
            _ => return 0,
        }
        0
    }
}

/// SAFETY: GObject initialization provides uniquely writable aligned storage.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_frame_transitions_init(state: *mut Cell<FrameTransitions>) {
    // SAFETY: The caller owns the uninitialized destination.
    unsafe { state.write(Cell::new(FrameTransitions::default())) };
}

/// SAFETY: A live window supplies the initialized owner on the compositor
/// thread, with an action from MetaWindowFrameTransition.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_frame_transition(
    state: *const Cell<FrameTransitions>,
    action: c_uint,
) -> c_int {
    // SAFETY: Reading and applying this transition invokes no callbacks.
    let owner = unsafe { &*state };
    let mut transition = owner.get();
    let result = transition.update(action);
    owner.set(transition);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn last_reparent_unlocks_focus_without_consuming_the_map_request() {
        let mut frame = FrameTransitions::default();
        frame.update(REQUEST_REPARENT);
        frame.update(REQUEST_REPARENT);
        frame.update(REMEMBER_FOCUS);
        assert_eq!(frame.update(MAP_NOTIFY), 0);
        assert_eq!(frame.update(REPARENT_NOTIFY), 0);
        assert_eq!(frame.update(MAP_NOTIFY), 0);
        assert_eq!(frame.update(REPARENT_NOTIFY), 1);
        assert_eq!(frame.update(REPARENT_NOTIFY), 0);
        assert_eq!(frame.update(MAP_NOTIFY), 1);
        assert_eq!(frame.update(MAP_NOTIFY), 1);
        frame.update(CLEAR_FOCUS);
        assert_eq!(frame.update(MAP_NOTIFY), 0);
    }

    #[test]
    fn withdrawal_requires_all_expected_unmaps_to_retire() {
        let mut frame = FrameTransitions::default();
        frame.update(EXPECT_UNMAP);
        frame.update(EXPECT_UNMAP);
        assert_eq!(frame.update(UNMAP_NOTIFY), 1);
        assert_eq!(frame.update(UNMAP_NOTIFY), 0);
        assert_eq!(frame.update(UNMAP_NOTIFY), -1);
    }
}
