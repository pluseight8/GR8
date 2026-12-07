// SPDX-License-Identifier: GPL-2.0-or-later
// First-show state and startup timestamps from Mutter 51.1.
// The upstream notices remain in window.c.

use core::cell::Cell;
use core::ffi::{c_int, c_uint, c_void};
use core::mem::{align_of, size_of};

const ROUNDTRIP: c_uint = 0;
const TARGET_STATUS: c_uint = 1;
const FOCUS: c_uint = 2;
const QUEUE_FOCUS: c_uint = 3;
const LIVE: c_uint = 1;
const INTERACTABLE: c_uint = 2;

type Effect = unsafe extern "C" fn(*mut c_void, c_uint, c_uint) -> c_uint;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
struct StartupTime {
    value: c_uint,
    present: c_int,
}

struct FirstShow {
    pending: Cell<bool>,
    startup: Cell<StartupTime>,
}

const _: () = {
    assert!(size_of::<FirstShow>() <= size_of::<[c_uint; 3]>());
    assert!(align_of::<FirstShow>() <= align_of::<[c_uint; 3]>());
};

impl FirstShow {
    fn new() -> Self {
        Self {
            pending: Cell::new(false),
            startup: Cell::new(StartupTime::default()),
        }
    }

    fn clear_startup(&self) {
        self.startup.set(StartupTime {
            present: 0,
            ..self.startup.get()
        });
    }
}

/// SAFETY: Initialization provides uniquely writable aligned GObject storage.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_first_show_init(state: *mut FirstShow) {
    // SAFETY: The caller owns the uninitialized destination.
    unsafe { state.write(FirstShow::new()) };
}

/// SAFETY: The owner is initialized and construction runs on the compositor
/// thread, before processing startup hints or showing the window.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_first_show_prepare(state: *const FirstShow, mapped: c_int) {
    // SAFETY: This synchronous write invokes no callbacks.
    unsafe { &*state }.pending.set(mapped == 0);
}

/// SAFETY: A live window supplies the initialized owner on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_first_show_pending(state: *const FirstShow) -> c_int {
    // SAFETY: This synchronous read invokes no callbacks.
    c_int::from(unsafe { &*state }.pending.get())
}

/// SAFETY: A live window supplies the initialized owner on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_first_show_startup_time(state: *const FirstShow) -> StartupTime {
    // SAFETY: The time and its validity are copied together.
    unsafe { &*state }.startup.get()
}

/// SAFETY: A live window supplies the initialized owner on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_first_show_set_startup(state: *const FirstShow, value: c_uint) {
    // SAFETY: The native startup clock value is copied with its validity.
    unsafe { &*state }
        .startup
        .set(StartupTime { value, present: 1 });
}

/// SAFETY: A live window supplies the initialized owner on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_first_show_clear_startup(state: *const FirstShow) {
    // SAFETY: The synchronous write preserves the previous raw value for logging.
    unsafe { &*state }.clear_startup();
}

/// SAFETY: The window and initialized owner remain pinned throughout the
/// synchronous native effects. The effects run on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_first_show_complete(
    state: *const FirstShow,
    window: *mut c_void,
    request_focus: c_int,
    apply: Effect,
) {
    // SAFETY: Claim this show before the clock request, which can reenter.
    let first = unsafe { &*state }.pending.replace(false);
    if !first || request_focus == 0 {
        return;
    }
    // SAFETY: The adapter returns the native backend timestamp, then checks
    // the current window and grab state after the roundtrip.
    let timestamp = unsafe { apply(window, ROUNDTRIP, 0) };
    // SAFETY: The native adapter probes a live GObject and its compositor.
    let status = unsafe { apply(window, TARGET_STATUS, 0) };
    if status & LIVE == 0 {
        return;
    }
    let effect = if status & INTERACTABLE != 0 {
        FOCUS
    } else {
        QUEUE_FOCUS
    };
    // SAFETY: No foreign state borrow crosses native focus publication.
    unsafe { apply(window, effect, timestamp) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_zero_and_an_absent_time_remain_distinct() {
        let owner = FirstShow::new();
        owner.startup.set(StartupTime {
            value: 0,
            present: 1,
        });
        assert_eq!(owner.startup.get().present, 1);
        owner.clear_startup();
        assert_eq!(owner.startup.get(), StartupTime::default());
        owner.startup.set(StartupTime {
            value: c_uint::MAX,
            present: 1,
        });
        owner.clear_startup();
        assert_eq!(
            owner.startup.get(),
            StartupTime {
                value: c_uint::MAX,
                present: 0,
            }
        );
    }
}
