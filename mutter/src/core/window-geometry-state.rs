// SPDX-License-Identifier: GPL-2.0-or-later

use core::ffi::c_int;
use core::mem::{align_of, size_of};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
struct WindowGeometryGenerations {
    geometry: u64,
    commit: u64,
    layout: u64,
    monitor: u64,
}

/// Separate operation domains on the compositor thread. The Wayland commit
/// generation tracks accepted client commits, not xdg_surface wire serials.
struct WindowGeometryState {
    generations: WindowGeometryGenerations,
}

const _: () = {
    assert!(size_of::<WindowGeometryState>() <= size_of::<[u64; 4]>());
    assert!(align_of::<WindowGeometryState>() <= align_of::<[u64; 4]>());
};

impl WindowGeometryState {
    fn new() -> Self {
        Self {
            generations: WindowGeometryGenerations::default(),
        }
    }

    fn begin_move_resize(&mut self, committing: bool) -> WindowGeometryGenerations {
        if committing {
            self.generations.commit = self.generations.commit.wrapping_add(1);
        }
        self.generations.geometry = self.generations.geometry.wrapping_add(1);
        self.generations
    }

    fn rebase_protocol_response(&mut self, captured: &mut WindowGeometryGenerations) -> bool {
        if captured.commit != self.generations.commit {
            return false;
        }
        *captured = self.begin_move_resize(false);
        true
    }

    fn geometry_is_current(&self, captured: WindowGeometryGenerations) -> bool {
        self.generations.geometry == captured.geometry && self.generations.layout == captured.layout
    }

    fn monitor_is_current(&self, layout: u64, monitor: u64) -> bool {
        self.generations.layout == layout && self.generations.monitor == monitor
    }

    fn update_layout(&mut self) -> u64 {
        self.generations.layout = self.generations.layout.wrapping_add(1);
        self.generations.layout
    }

    fn select_monitor(&mut self) -> u64 {
        self.generations.monitor = self.generations.monitor.wrapping_add(1);
        self.generations.monitor
    }
}

/// # Safety
/// GObject init provides uniquely writable aligned storage for this owner.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_geometry_init(state: *mut WindowGeometryState) {
    // SAFETY: The inline storage is valid and uninitialized.
    unsafe { state.write(WindowGeometryState::new()) };
}

/// # Safety
/// GObject finalize owns the initialized storage and no active caller remains.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_geometry_finalize(state: *mut WindowGeometryState) {
    // SAFETY: Finalization transfers exclusive access to the owner.
    unsafe { state.drop_in_place() };
}

/// # Safety
/// A pinned MetaWindow supplies initialized state on the main thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_geometry_generations(
    state: *const WindowGeometryState,
) -> WindowGeometryGenerations {
    // SAFETY: Values are copied without calling C or retaining a borrow.
    unsafe { (*state).generations }
}

/// # Safety
/// A pinned MetaWindow and its operation supply live, readable inputs on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_geometry_is_current(
    state: *const WindowGeometryState,
    captured: *const WindowGeometryGenerations,
) -> c_int {
    // SAFETY: The caller holds both values for this callback-free check.
    c_int::from(unsafe { (&*state).geometry_is_current(*captured) })
}

/// # Safety
/// A pinned MetaWindow supplies live state on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_monitor_is_current(
    state: *const WindowGeometryState,
    layout: u64,
    monitor: u64,
) -> c_int {
    // SAFETY: The short borrow ends before returning the comparison result.
    c_int::from(unsafe { &*state }.monitor_is_current(layout, monitor))
}

/// # Safety
/// A pinned MetaWindow supplies exclusive access for this callback-free update.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_geometry_begin(
    state: *mut WindowGeometryState,
    committing: c_int,
) -> WindowGeometryGenerations {
    // SAFETY: Only this call accesses the initialized owner for mutation.
    unsafe { &mut *state }.begin_move_resize(committing != 0)
}

/// # Safety
/// The initialized owner and the operation snapshot are live, distinct and
/// uniquely writable on the compositor thread during this leaf call.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_geometry_rebase(
    state: *mut WindowGeometryState,
    captured: *mut WindowGeometryGenerations,
) -> c_int {
    // SAFETY: Neither borrow survives this callback-free call.
    c_int::from(unsafe { (&mut *state).rebase_protocol_response(&mut *captured) })
}

/// # Safety
/// A pinned MetaWindow supplies exclusive access to the initialized owner.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_geometry_update_layout(state: *mut WindowGeometryState) -> u64 {
    // SAFETY: A callback-free mutation of the owner on the compositor thread.
    unsafe { &mut *state }.update_layout()
}

/// # Safety
/// A pinned MetaWindow supplies exclusive access to the initialized owner.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_geometry_select_monitor(state: *mut WindowGeometryState) -> u64 {
    // SAFETY: A callback-free mutation of the owner on the compositor thread.
    unsafe { &mut *state }.select_monitor()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn direct_moves_preserve_a_pending_wayland_commit() {
        let mut state = WindowGeometryState::new();
        let mut commit = state.begin_move_resize(true);
        let direct_move = state.begin_move_resize(false);
        assert_eq!(commit.commit, direct_move.commit);
        assert_ne!(commit.geometry, direct_move.geometry);

        assert!(state.geometry_is_current(direct_move));
        assert!(!state.geometry_is_current(commit));
        assert!(state.monitor_is_current(commit.layout, commit.monitor));

        let layout = state.update_layout();
        let monitor = state.select_monitor();
        assert!(!state.geometry_is_current(direct_move));
        assert!(!state.monitor_is_current(commit.layout, commit.monitor));
        assert!(state.monitor_is_current(layout, monitor));
        assert!(state.rebase_protocol_response(&mut commit));
        assert_eq!(commit.layout, layout);
        assert_eq!(commit.monitor, monitor);
        assert_ne!(commit.geometry, direct_move.geometry);

        state.begin_move_resize(true);
        let current = state.generations;
        assert!(!state.rebase_protocol_response(&mut commit));
        assert_eq!(state.generations, current);
    }

    #[test]
    fn generation_updates_match_the_former_independent_c_counters() {
        let mut random = 0x7d35_853d_38fb_d3b6u64;
        for start in [0, u64::MAX - 2] {
            for _ in 0..1024 {
                let mut expected = [start; 4];
                let mut state = WindowGeometryState {
                    generations: WindowGeometryGenerations {
                        geometry: start,
                        commit: start,
                        layout: start,
                        monitor: start,
                    },
                };
                let mut captured = state.generations;
                for _ in 0..64 {
                    random ^= random << 13;
                    random ^= random >> 7;
                    random ^= random << 17;
                    match random % 6 {
                        0 | 1 => {
                            let committing = random % 6 == 1;
                            expected[0] = expected[0].wrapping_add(1);
                            if committing {
                                expected[1] = expected[1].wrapping_add(1);
                            }
                            assert_eq!(state.begin_move_resize(committing).geometry, expected[0]);
                        }
                        2 => {
                            expected[2] = expected[2].wrapping_add(1);
                            assert_eq!(state.update_layout(), expected[2]);
                        }
                        3 => {
                            expected[3] = expected[3].wrapping_add(1);
                            assert_eq!(state.select_monitor(), expected[3]);
                        }
                        4 => captured = state.generations,
                        _ => {
                            let same_commit = captured.commit == expected[1];
                            assert_eq!(state.rebase_protocol_response(&mut captured), same_commit);
                            if same_commit {
                                expected[0] = expected[0].wrapping_add(1);
                                assert_eq!(captured, state.generations);
                            }
                        }
                    }
                    let g = state.generations;
                    assert_eq!([g.geometry, g.commit, g.layout, g.monitor], expected);
                }
            }
        }
    }
}
