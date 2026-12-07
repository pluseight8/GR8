// SPDX-License-Identifier: GPL-2.0-or-later
// Window suspension from Mutter 51.1. Upstream notices remain in window.c.

use core::cell::Cell;
use core::ffi::{c_char, c_int, c_uint, c_void};
use core::mem::{align_of, size_of};
use core::ptr::NonNull;

type Dispatch = unsafe extern "C" fn(*mut c_void) -> c_int;
type Destroy = unsafe extern "C" fn(*mut c_void);
type Showable = unsafe extern "C" fn(*mut c_void) -> c_int;
type Notify = unsafe extern "C" fn(*mut c_void);

// SAFETY: These signatures match the GLib main-context and source APIs.
unsafe extern "C" {
    fn g_timeout_source_new_seconds(seconds: c_uint) -> *mut c_void;
    fn g_source_set_name(source: *mut c_void, name: *const c_char);
    fn g_source_set_callback(
        source: *mut c_void,
        callback: Dispatch,
        data: *mut c_void,
        notify: Option<Destroy>,
    );
    fn g_source_attach(source: *mut c_void, context: *mut c_void) -> c_uint;
    fn g_source_destroy(source: *mut c_void);
    fn g_source_unref(source: *mut c_void);
    fn g_main_context_get_thread_default() -> *mut c_void;
    fn g_main_current_source() -> *mut c_void;
}

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
enum State {
    Active = 1,
    Hidden = 2,
    Suspended = 3,
}

struct WindowSuspend {
    state: Cell<State>,
    inhibitors: Cell<c_int>,
    timeout: Cell<Option<NonNull<c_void>>>,
}

const _: () = {
    assert!(size_of::<WindowSuspend>() <= size_of::<[usize; 3]>());
    assert!(align_of::<WindowSuspend>() <= align_of::<[usize; 3]>());
};

impl WindowSuspend {
    fn new() -> Self {
        Self {
            state: Cell::new(State::Active),
            inhibitors: Cell::new(0),
            timeout: Cell::new(None),
        }
    }

    fn change_inhibitor(&self, acquire: bool) -> c_int {
        let current = self.inhibitors.get();
        if acquire {
            self.inhibitors.set(current.saturating_add(1));
            c_int::from(current == 0)
        } else if current == 0 {
            -1
        } else {
            self.inhibitors.set(current - 1);
            c_int::from(current == 1)
        }
    }
}

unsafe fn cancel_source(source: Option<NonNull<c_void>>) {
    if let Some(source) = source {
        // SAFETY: The caller transferred one owned source reference.
        unsafe {
            g_source_destroy(source.as_ptr());
            g_source_unref(source.as_ptr());
        }
    }
}

/// SAFETY: GObject initialization provides uniquely writable aligned storage.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_suspend_init(state: *mut WindowSuspend) {
    // SAFETY: The caller owns the uninitialized destination.
    unsafe { state.write(WindowSuspend::new()) };
}

/// SAFETY: The window owns the initialized state on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_suspend_state(state: *const WindowSuspend) -> c_int {
    // SAFETY: This synchronous read invokes no callbacks.
    unsafe { &*state }.state.get() as c_int
}

/// SAFETY: The window owns the initialized state on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_suspend_change_inhibitor(
    state: *const WindowSuspend,
    acquire: c_int,
) -> c_int {
    // SAFETY: This synchronous mutation invokes no callbacks.
    unsafe { &*state }.change_inhibitor(acquire != 0)
}

/// SAFETY: The window pins its initialized owner on the compositor thread
/// through source removal. Unmanage and finalization both retire the timer.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_suspend_cancel(state: *const WindowSuspend) {
    // SAFETY: Detach the owned reference before destruction.
    let source = unsafe { &*state }.timeout.take();
    // SAFETY: The slot held one reference to the exact source.
    unsafe { cancel_source(source) };
}

/// SAFETY: The window stays live through the synchronous query and notify,
/// both on the compositor thread. The query reads existing native state.
/// The scheduled source is cancelled before the window can be destroyed.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_suspend_update(
    state: *const WindowSuspend,
    timeout_seconds: c_uint,
    dispatch: Dispatch,
    showable: Showable,
    notify: Notify,
    window: *mut c_void,
) {
    // SAFETY: The initialized state is pinned for the whole call.
    let (inhibited, active) = unsafe {
        let state = &*state;
        (
            state.inhibitors.get() != 0,
            state.state.get() == State::Active,
        )
    };
    if inhibited {
        // SAFETY: Claim the old timeout before notifying. The new state is
        // visible immediately and a nested hide can attach its own timeout.
        let old_source = unsafe {
            let state = &*state;
            state.state.set(State::Active);
            state.timeout.take()
        };
        // SAFETY: Keep the old source attached through notification, then
        // cancel just that reference. A nested dispatch cannot claim it.
        unsafe {
            notify(window);
            cancel_source(old_source);
        }
        return;
    }

    // SAFETY: The native query reads showability of this live window.
    if !active || unsafe { showable(window) == 0 } {
        return;
    }
    // SAFETY: The new source starts with one owned reference. GLib attaches
    // another reference without synchronously invoking the callback.
    unsafe {
        let Some(source) = NonNull::new(g_timeout_source_new_seconds(timeout_seconds)) else {
            return;
        };
        g_source_set_callback(source.as_ptr(), dispatch, window, None);
        g_source_set_name(source.as_ptr(), c"[mutter] enter_suspend_state_cb".as_ptr());
        (*state).state.set(State::Hidden);
        (*state).timeout.set(Some(source));
        g_source_attach(source.as_ptr(), g_main_context_get_thread_default());
        notify(window);
    }
}

/// SAFETY: GLib invokes the callback on the window's thread while its
/// initialized state is live. The caller returns G_SOURCE_REMOVE.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_suspend_begin_timeout(state: *const WindowSuspend) -> c_int {
    // SAFETY: The current source remains live throughout its GLib dispatch.
    let current = unsafe { g_main_current_source() };
    // SAFETY: Match and detach the owned reference without invoking callbacks.
    let state = unsafe { &*state };
    let Some(source) = state.timeout.get() else {
        return 0;
    };
    if source.as_ptr() != current {
        return 0;
    }
    state.timeout.set(None);
    state.state.set(State::Suspended);
    // SAFETY: The context keeps its own reference until the callback returns.
    unsafe { g_source_unref(source.as_ptr()) };
    1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn updates_at_zero_crossing_and_rejects_unpaired_release() {
        let window = WindowSuspend::new();
        assert_eq!(window.change_inhibitor(false), -1);
        assert_eq!(window.change_inhibitor(true), 1);
        assert_eq!(window.change_inhibitor(true), 0);
        assert_eq!(window.change_inhibitor(false), 0);
        assert_eq!(window.change_inhibitor(false), 1);
        assert_eq!(window.change_inhibitor(false), -1);
    }
}
