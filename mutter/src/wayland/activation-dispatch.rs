// SPDX-License-Identifier: GPL-2.0-or-later
// Port of Mutter 51.1's Wayland activation dispatch.
// The upstream notices remain in meta-wayland-activation.c.

use core::ffi::{c_char, c_int, c_void};

type Object = *mut c_void;

// SAFETY: These signatures match the GObject reference operations.
unsafe extern "C" {
    fn g_object_ref(object: Object) -> Object;
    fn g_object_unref(object: Object);
}

struct ObjectRef(Object);

impl Drop for ObjectRef {
    #[inline(always)]
    fn drop(&mut self) {
        // SAFETY: This scope holds one native reference.
        unsafe { g_object_unref(self.0) };
    }
}

#[repr(C)]
struct ProtocolToken {
    token: Object,
    sequence: Object,
}

#[repr(C)]
struct Services {
    lookup_token: unsafe extern "C" fn(Object, *const c_char) -> ProtocolToken,
    lookup_startup: unsafe extern "C" fn(Object, *const c_char) -> Object,
    authorize: unsafe extern "C" fn(Object) -> c_int,
    timestamp: unsafe extern "C" fn(Object) -> u64,
    last_user_time: unsafe extern "C" fn(Object) -> u32,
    workspace: unsafe extern "C" fn(Object) -> c_int,
    change_workspace: unsafe extern "C" fn(Object, c_int, c_int),
    activate: unsafe extern "C" fn(Object, u32),
    demand_attention: unsafe extern "C" fn(Object),
    complete: unsafe extern "C" fn(Object),
}

/// # Safety
/// The synchronous native caller supplies the target's current mapping state,
/// a live display and activation owner, a readable protocol key and the
/// immutable service table. Lookup, authorization and property reads borrow
/// live objects on the compositor thread and do not emit signals.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_maybe_activate(
    activation: Object,
    display: Object,
    window: Object,
    token_key: *const c_char,
    unmanaging: c_int,
    mapped: c_int,
    services: *const Services,
) -> c_int {
    if window.is_null() || unmanaging != 0 {
        return 1;
    }
    if mapped == 0 {
        return 0;
    }

    // SAFETY: Only the immutable adapter table is borrowed across effects.
    // Native inputs stay live until a signal-emitting window call. The
    // protocol token and lookup key are used only during the read phase.
    unsafe {
        let services = &*services;
        let token = (services.lookup_token)(activation, token_key);
        let sequence = if token.token.is_null() {
            (services.lookup_startup)(display, token_key)
        } else {
            token.sequence
        };
        if sequence.is_null() {
            return 1;
        }

        let authorized = if token.token.is_null() {
            // Wayland compares the low 32 bits as unsigned values.
            (services.timestamp)(sequence) as u32 >= (services.last_user_time)(display)
        } else {
            (services.authorize)(token.token) != 0
        };
        let target = authorized.then(|| {
            let workspace = (services.workspace)(sequence);
            let timestamp = (services.timestamp)(sequence) as u32;
            (workspace, timestamp)
        });

        // Window effects can release the selected startup sequence or
        // unmanage the target. Each reference keeps its object live until
        // completion finishes, which can also retire the protocol token.
        let sequence = ObjectRef(g_object_ref(sequence));
        let window = ObjectRef(g_object_ref(window));
        if let Some((workspace, timestamp)) = target {
            if workspace >= 0 {
                (services.change_workspace)(window.0, workspace, 1);
            }
            (services.activate)(window.0, timestamp);
        } else {
            (services.demand_attention)(window.0);
        }
        (services.complete)(sequence.0);
    }

    1
}
