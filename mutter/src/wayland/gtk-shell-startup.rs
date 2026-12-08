// SPDX-License-Identifier: GPL-2.0-or-later
// Port of Mutter's GTK shell startup policy. See meta-wayland-gtk-shell.c for upstream notices.

use core::ffi::{c_char, c_int, c_void};

type Object = *mut c_void;

// SAFETY: These signatures match the GObject reference operations.
unsafe extern "C" {
    fn g_object_ref(object: Object) -> Object;
    fn g_object_unref(object: Object);
}

#[repr(C)]
struct Services {
    lookup: unsafe extern "C" fn(Object, *const c_char) -> Object,
    workspace: unsafe extern "C" fn(Object) -> c_int,
    timestamp: unsafe extern "C" fn(Object) -> u64,
    complete: unsafe extern "C" fn(Object),
    remove: unsafe extern "C" fn(Object, Object),
    can_activate: unsafe extern "C" fn(Object) -> c_int,
    change_workspace: unsafe extern "C" fn(Object, c_int, c_int),
    activate: unsafe extern "C" fn(Object, u32),
    demand_attention: unsafe extern "C" fn(Object),
    warn_duplicate: unsafe extern "C" fn(*const c_char),
    roundtrip: unsafe extern "C" fn(Object) -> u32,
    create: unsafe extern "C" fn(Object, *const c_char, u64) -> Object,
    add: unsafe extern "C" fn(Object, Object),
}

/// # Safety
/// The synchronous native caller pins the display and window, supplies an
/// immutable service table and keeps the optional startup ID readable.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_gtk_shell_request_focus(
    display: Object,
    window: Object,
    id: *const c_char,
    services: &Services,
) {
    // SAFETY: Initial lookup and sequence reads do not emit signals.
    // The pinned references remain live throughout each subsequent effect.
    unsafe {
        if (services.can_activate)(window) == 0 {
            return;
        }
        let sequence = if id.is_null() {
            core::ptr::null_mut()
        } else {
            (services.lookup)(display, id)
        };
        if sequence.is_null() {
            (services.demand_attention)(window);
            return;
        }

        let workspace = (services.workspace)(sequence);
        let timestamp = (services.timestamp)(sequence) as u32;
        g_object_ref(sequence);
        (services.complete)(sequence);
        (services.remove)(display, sequence);
        g_object_unref(sequence);
        if (services.can_activate)(window) == 0 {
            return;
        }
        if workspace >= 0 {
            (services.change_workspace)(window, workspace, 1);
            if (services.can_activate)(window) == 0 {
                return;
            }
        }
        (services.activate)(window, timestamp);
    }
}

/// # Safety
/// The caller pins the display, retains the readable optional ID for lookup
/// and supplies an immutable service table.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_gtk_shell_set_startup_id(
    display: Object,
    id: *const c_char,
    services: &Services,
) {
    // SAFETY: The lookup borrows the sequence. Retain it until any
    // synchronous completion signal has returned.
    unsafe {
        let sequence = (services.lookup)(display, id);
        if !sequence.is_null() {
            g_object_ref(sequence);
            (services.complete)(sequence);
            g_object_unref(sequence);
        }
    }
}

/// # Safety
/// The caller pins the display and the ID across the timestamp round trip,
/// and supplies an immutable service table. Creation transfers one reference
/// or returns null when the display has closed.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_gtk_shell_notify_launch(
    display: Object,
    id: *const c_char,
    services: &Services,
) {
    // SAFETY: The native adapter retains every input across the round trip
    // and checks the live registry before creating and adding the sequence.
    unsafe {
        if !(services.lookup)(display, id).is_null() {
            (services.warn_duplicate)(id);
            return;
        }
        let timestamp = u64::from((services.roundtrip)(display));
        let sequence = (services.create)(display, id, timestamp);
        if !sequence.is_null() {
            (services.add)(display, sequence);
            g_object_unref(sequence);
        }
    }
}
