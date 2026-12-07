// SPDX-License-Identifier: GPL-2.0-or-later
// First-show maximization from Mutter 51.1. Upstream notices remain in window.c.

use core::cell::Cell;
use core::ffi::{c_char, c_int, c_uint, c_void};
use core::mem::{align_of, size_of};
use core::ptr::NonNull;

type Dispatch = unsafe extern "C" fn(*mut c_void) -> c_int;
type Destroy = unsafe extern "C" fn(*mut c_void);

// SAFETY: These signatures match the GLib main-context and source APIs.
unsafe extern "C" {
    fn g_idle_source_new() -> *mut c_void;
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
enum Pending {
    None,
    Reparent,
    // The slot owns one source reference in addition to the context's reference.
    Idle(NonNull<c_void>),
}

struct AutoMaximize {
    pending: Cell<Pending>,
}

const _: () = {
    assert!(size_of::<AutoMaximize>() <= size_of::<[usize; 2]>());
    assert!(align_of::<AutoMaximize>() <= align_of::<[usize; 2]>());
};

impl AutoMaximize {
    fn new() -> Self {
        Self {
            pending: Cell::new(Pending::None),
        }
    }

    fn request_idle(&self, reparents: c_int) -> bool {
        if self.pending.get() != Pending::None {
            return false;
        }
        if reparents > 0 {
            self.pending.set(Pending::Reparent);
            return false;
        }
        true
    }

    fn postpones_showing(&self, reparents: c_int) -> bool {
        match self.pending.get() {
            Pending::Idle(_) => true,
            Pending::Reparent => reparents > 0,
            Pending::None => false,
        }
    }
}

/// SAFETY: GObject initialization provides uniquely writable aligned storage.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_auto_maximize_init(state: *mut AutoMaximize) {
    // SAFETY: The caller owns the uninitialized destination.
    unsafe { state.write(AutoMaximize::new()) };
}

/// SAFETY: The window lives through source removal on the compositor thread.
/// The finalizer also resets the pending state before releasing the storage.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_auto_maximize_reset(state: *const AutoMaximize) {
    // SAFETY: Remove the exact registered source after clearing the slot.
    let pending = unsafe { &*state }.pending.replace(Pending::None);
    if let Pending::Idle(source) = pending {
        // SAFETY: The previous slot owns a live reference to this source.
        unsafe {
            g_source_destroy(source.as_ptr());
            g_source_unref(source.as_ptr());
        }
    }
}

/// SAFETY: The live window supplies the initialized owner on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_auto_maximize_postpones_showing(
    state: *const AutoMaximize,
    reparents: c_int,
) -> c_int {
    // SAFETY: This synchronous read invokes no callbacks.
    c_int::from(unsafe { &*state }.postpones_showing(reparents))
}

/// SAFETY: The live window supplies the initialized owner on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_auto_maximize_waits_for_reparent(
    state: *const AutoMaximize,
) -> c_int {
    // SAFETY: This synchronous read invokes no callbacks.
    c_int::from(unsafe { &*state }.pending.get() == Pending::Reparent)
}

/// SAFETY: The caller owns this window until unmanage or finalization
/// cancels the source. Its callback runs once on the same thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_auto_maximize_request(
    state: *const AutoMaximize,
    reparents: c_int,
    callback: Dispatch,
    window: *mut c_void,
) {
    // SAFETY: The caller keeps the initialized owner alive.
    if !unsafe { &*state }.request_idle(reparents) {
        return;
    }
    // SAFETY: The new source starts with one owned reference. GLib attaches
    // another reference without synchronously invoking the callback.
    unsafe {
        let Some(source) = NonNull::new(g_idle_source_new()) else {
            return;
        };
        g_source_set_callback(source.as_ptr(), callback, window, None);
        g_source_set_name(source.as_ptr(), c"[mutter] idle_auto_maximize_cb".as_ptr());
        (*state).pending.set(Pending::Idle(source));
        g_source_attach(source.as_ptr(), g_main_context_get_thread_default());
    }
}

/// SAFETY: GLib invokes the callback on the window's thread while its
/// initialized state is live. A successful caller returns G_SOURCE_REMOVE.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_auto_maximize_begin_idle(state: *const AutoMaximize) -> c_int {
    // SAFETY: The current source remains live throughout its GLib dispatch.
    let current = unsafe { g_main_current_source() };
    // SAFETY: No foreign effect runs while matching and removing the slot.
    let slot = unsafe { &*state };
    let Pending::Idle(source) = slot.pending.get() else {
        return 0;
    };
    if source.as_ptr() != current {
        return 0;
    }
    slot.pending.set(Pending::None);
    // SAFETY: Release the owner's reference. GLib still owns the source until
    // the callback returns.
    unsafe { g_source_unref(source.as_ptr()) };
    1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reparent_wait_survives_visibility_becoming_eligible() {
        let state = AutoMaximize::new();
        assert!(!state.request_idle(1));
        assert!(state.postpones_showing(1));
        assert!(!state.postpones_showing(0));
        assert!(!state.request_idle(0));
        assert!(state.pending.replace(Pending::None) == Pending::Reparent);
        assert!(state.request_idle(0));
    }
}
