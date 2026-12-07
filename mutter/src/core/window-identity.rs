// SPDX-License-Identifier: GPL-2.0-or-later

extern crate std;

use self::std::sync::Mutex;
use core::cell::Cell;
use core::mem::{align_of, size_of};

const FIRST_STAMP: u64 = 0x1_0000_0000;

/// Each display starts a separate sequence for stable public window ordering.
#[repr(C)]
#[derive(Default)]
struct DisplaySequence {
    last: Cell<u32>,
}

const _: () = {
    assert!(size_of::<DisplaySequence>() == size_of::<u32>());
    assert!(align_of::<DisplaySequence>() == align_of::<u32>());
};

impl DisplaySequence {
    fn allocate(&self) -> u32 {
        let next = self.last.get().wrapping_add(1);
        self.last.set(next);
        next
    }
}

/// Stack stamps and screen-cast IDs have independent process-wide sequences.
/// Neither depends on the creation or destruction of a display.
struct ProcessIdentities {
    next_stamp: u64,
    capture_base: u64,
    next_capture_ordinal: u64,
}

impl ProcessIdentities {
    const fn new() -> Self {
        Self {
            next_stamp: FIRST_STAMP,
            capture_base: 0,
            next_capture_ordinal: 0,
        }
    }

    fn allocate_stamp(&mut self) -> u64 {
        let stamp = self.next_stamp;
        self.next_stamp = stamp.wrapping_add(1);
        stamp
    }

    fn allocate_capture(&mut self, random: impl FnOnce() -> u32) -> u64 {
        if self.capture_base == 0 {
            // C adds 1 at guint32 width before promoting to uint64_t.
            self.capture_base = u64::from(random().wrapping_add(1));
        }
        let ordinal = self.next_capture_ordinal;
        self.next_capture_ordinal = ordinal.wrapping_add(1);
        self.capture_base.wrapping_add(ordinal)
    }
}

static PROCESS_IDENTITIES: Mutex<ProcessIdentities> = Mutex::new(ProcessIdentities::new());

/// SAFETY: Native GObject initialization provides the unique aligned storage.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_display_window_sequence_init(sequence: *mut DisplaySequence) {
    // SAFETY: The caller has not yet initialized this display's sequence.
    unsafe { sequence.write(DisplaySequence::default()) };
}

/// The caller pins initialized display storage on the compositor thread.
#[unsafe(no_mangle)]
extern "C" fn gr8_display_window_sequence_allocate(sequence: &DisplaySequence) -> u32 {
    sequence.allocate()
}

#[unsafe(no_mangle)]
extern "C" fn gr8_window_stamp_allocate() -> u64 {
    PROCESS_IDENTITIES
        .lock()
        .expect("window identity allocator")
        .allocate_stamp()
}

/// SAFETY: The caller supplies GLib's native random number generator. It is
/// synchronous and cannot reenter the allocator.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_capture_window_id_allocate(random: unsafe extern "C" fn() -> u32) -> u64 {
    // SAFETY: GLib supplies a guint32 without dispatching callbacks.
    PROCESS_IDENTITIES
        .lock()
        .expect("window identity allocator")
        .allocate_capture(|| unsafe { random() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_sequences_are_independent_and_preserve_unsigned_wrap() {
        let a = DisplaySequence {
            last: Cell::new(u32::MAX - 1),
        };
        let b = DisplaySequence::default();
        assert_eq!(a.allocate(), u32::MAX);
        assert_eq!(b.allocate(), 1);
        assert_eq!(a.allocate(), 0);
        assert_eq!(b.allocate(), 2);
        assert_eq!(a.allocate(), 1);
    }

    #[test]
    fn capture_seed_is_widened_after_wrapping_and_retried_at_zero() {
        let mut ids = ProcessIdentities::new();
        assert_eq!(ids.allocate_stamp(), FIRST_STAMP);
        assert_eq!(ids.allocate_capture(|| u32::MAX), 0);
        assert_eq!(ids.allocate_capture(|| u32::MAX), 1);
        assert_eq!(ids.allocate_capture(|| 0), 3);
        assert_eq!(ids.allocate_stamp(), FIRST_STAMP + 1);
        assert_eq!(ids.allocate_capture(|| panic!("capture base retained")), 4);
    }

    #[test]
    fn process_stamp_and_capture_ordinal_wrap_independently() {
        let mut ids = ProcessIdentities {
            next_stamp: u64::MAX,
            capture_base: u64::from(u32::MAX),
            next_capture_ordinal: u64::MAX,
        };
        assert_eq!(ids.allocate_stamp(), u64::MAX);
        assert_eq!(
            ids.allocate_capture(|| panic!("capture base retained")),
            u64::from(u32::MAX) - 1
        );
        assert_eq!(ids.allocate_stamp(), 0);
        assert_eq!(
            ids.allocate_capture(|| panic!("capture ordinal wrapped")),
            u64::from(u32::MAX)
        );
    }
}
