// SPDX-License-Identifier: GPL-2.0-or-later
// Mapping inhibition from Mutter 51.1. Upstream notices remain in window.c.

use core::cell::Cell;
use core::ffi::{c_int, c_uint};

#[repr(transparent)]
struct MappedInhibition(Cell<c_uint>);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i32)]
enum Release {
    Invalid = -1,
    Unchanged = 0,
    Queue = 1,
}

impl MappedInhibition {
    fn acquire(&self) -> bool {
        let next = self.0.get().wrapping_add(1);
        self.0.set(next);
        next == 1
    }

    fn release(&self) -> Release {
        let Some(next) = self.0.get().checked_sub(1) else {
            return Release::Invalid;
        };
        self.0.set(next);
        if next == 0 {
            Release::Queue
        } else {
            Release::Unchanged
        }
    }

    fn blocked(&self) -> bool {
        self.0.get() != 0
    }
}

/// SAFETY: GObject initialization provides uniquely writable aligned storage
/// for one mapping inhibit counter.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_mapped_inhibition_init(state: *mut MappedInhibition) {
    // SAFETY: The counter is uninitialized until we construct it here.
    unsafe { state.write(MappedInhibition(Cell::new(0))) };
}

/// SAFETY: A live window supplies the initialized counter on the compositor
/// thread. The caller schedules visibility after this operation returns.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_mapped_inhibition_acquire(state: *const MappedInhibition) -> c_int {
    // SAFETY: This synchronous mutation of the counter runs no callbacks.
    c_int::from(unsafe { &*state }.acquire())
}

/// SAFETY: A live window supplies the initialized counter on the compositor
/// thread. The caller schedules visibility or diagnoses an unmatched release
/// after this operation returns.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_mapped_inhibition_release(state: *const MappedInhibition) -> c_int {
    // SAFETY: This synchronous mutation of the counter runs no callbacks.
    unsafe { &*state }.release() as c_int
}

/// SAFETY: A live window supplies the initialized counter on the compositor
/// thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_mapped_inhibition_blocked(state: *const MappedInhibition) -> c_int {
    // SAFETY: The caller keeps the counter live until this read completes.
    c_int::from(unsafe { &*state }.blocked())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn visibility_updates_on_first_acquire_and_last_release() {
        let state = MappedInhibition(Cell::new(0));
        assert_eq!(state.release(), Release::Invalid);
        assert!(!state.blocked());
        assert!(state.acquire());
        assert!(state.blocked());
        assert!(!state.acquire());
        assert_eq!(state.release(), Release::Unchanged);
        assert!(state.blocked());
        assert_eq!(state.release(), Release::Queue);
        assert!(!state.blocked());
    }

    #[test]
    fn acquire_retains_the_original_unsigned_counter_wrap() {
        let state = MappedInhibition(Cell::new(c_uint::MAX));
        assert!(!state.acquire());
        assert!(!state.blocked());
        assert!(state.acquire());
    }
}
