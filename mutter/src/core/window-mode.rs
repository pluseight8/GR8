// SPDX-License-Identifier: GPL-2.0-or-later
// Port of mode updates from Mutter 51.1. The original copyright and license
// notices are retained in meta-window-config.c and window.c.

use core::ffi::{c_int, c_uint};

const HORIZONTAL: c_uint = 1;
const VERTICAL: c_uint = 2;
const BOTH: c_uint = HORIZONTAL | VERTICAL;
const MAXIMIZED: c_uint = 1;
const FLOATING: c_uint = 2;
const TILED_SIDE_BY_SIDE: c_uint = 4;

pub(super) fn is_tiled_side_by_side(maximized: c_uint, tile: c_uint) -> bool {
    tile != 0 && maximized & BOTH == VERTICAL
}

#[path = "window-config.rs"]
mod config;
pub(super) use config::Config;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct WindowMode {
    fullscreen: c_int,
    maximized: c_uint,
    tile: c_uint,
}

impl WindowMode {
    fn update_axes(&mut self, set: c_uint, clear: c_uint) {
        self.maximized = (self.maximized & !clear) | set;
    }

    fn status(self) -> c_uint {
        let mut status = 0;
        if self.maximized == BOTH {
            status |= MAXIMIZED;
        } else if self.fullscreen == 0 && self.tile == 0 {
            status |= FLOATING;
        }
        if is_tiled_side_by_side(self.maximized, self.tile) {
            status |= TILED_SIDE_BY_SIDE;
        }
        status
    }
}

/// Change the window's existing slot, returning false for repeated requests.
///
/// # Safety
///
/// The slot points to an initialized C unsigned int in a live window and is
/// exclusively writable for this synchronous call.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_set_minimized(slot: *mut c_uint, minimized: c_int) -> c_int {
    // SAFETY: C grants exclusive access to the existing state slot.
    let current = unsafe { &mut *slot };
    let value = c_uint::from(minimized != 0);
    if *current == value {
        return 0;
    }
    *current = value;
    1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_maximize_is_floating_until_tiled_or_fullscreen() {
        let mut mode = WindowMode::default();
        mode.update_axes(VERTICAL, 0);
        assert_eq!(mode.status(), FLOATING);
        mode.tile = 2;
        assert_eq!(mode.status(), TILED_SIDE_BY_SIDE);
        mode.fullscreen = 1;
        assert_eq!(mode.status(), TILED_SIDE_BY_SIDE);
        mode.update_axes(HORIZONTAL, 0);
        assert_eq!(mode.status(), MAXIMIZED);
        mode.update_axes(0, BOTH);
        mode.tile = 0;
        assert_eq!(mode.status(), 0);
        mode.fullscreen = 0;
        assert_eq!(mode.status(), FLOATING);
    }

    #[test]
    fn requests_keep_unrelated_axes_and_preserve_raw_bits() {
        let mut mode = WindowMode {
            maximized: HORIZONTAL | 0x80000000,
            ..Default::default()
        };
        mode.update_axes(VERTICAL, 0);
        assert_eq!(mode.maximized, 0x80000000 | BOTH);
        assert_eq!(mode.status(), FLOATING);
        mode.update_axes(0, HORIZONTAL);
        assert_eq!(mode.maximized, 0x80000000 | VERTICAL);
        mode.update_axes(HORIZONTAL, c_uint::MAX);
        assert_eq!(mode.maximized, HORIZONTAL);
    }

    #[test]
    fn minimizing_and_restoring_mutates_one_slot_once_per_transition() {
        let mut slot = 0;
        for (requested, changed, state) in [(0, 0, 0), (1, 1, 1), (-1, 0, 1), (0, 1, 0)] {
            // SAFETY: The test supplies an initialized, exclusively
            // borrowed local slot.
            let result = unsafe { gr8_window_set_minimized(&mut slot, requested) };
            assert_eq!(result, changed);
            assert_eq!(slot, state);
        }
    }
}
