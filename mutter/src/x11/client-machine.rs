// SPDX-License-Identifier: GPL-2.0-or-later
// Mutter's X11 client-machine metadata. See window-props.c for upstream notices.

use core::cell::Cell;
use core::ffi::{CStr, c_char, c_int, c_long};
use core::slice;

use super::window_metadata::MetadataString;

#[repr(C)]
struct ClientMachine {
    name: MetadataString,
    remote: Cell<bool>,
}

const _: () = {
    assert!(size_of::<ClientMachine>() == 2 * size_of::<usize>());
    assert!(align_of::<ClientMachine>() == align_of::<usize>());
};

// SAFETY: This is GLib's byte-bounded UTF-8 length function.
unsafe extern "C" {
    fn g_utf8_strlen(text: *const c_char, max_bytes: isize) -> c_long;
}

/// # Safety
/// The X11 window constructor supplies writable aligned storage.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_x11_client_machine_init(state: *mut ClientMachine) {
    // SAFETY: GObject initialization owns the uninitialized storage.
    unsafe {
        state.write(ClientMachine {
            name: MetadataString::new(),
            remote: Cell::new(false),
        })
    };
}

/// # Safety
/// The caller retains the live X11 window while borrowing its current name.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_x11_client_machine_name(state: *const ClientMachine) -> *const c_char {
    // SAFETY: Copy the borrowed name out of the initialized owner.
    unsafe { (*state).name.get() }
}

/// # Safety
/// The caller supplies the initialized owner on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_x11_client_machine_remote(state: *const ClientMachine) -> c_int {
    // SAFETY: Read the classification from the initialized owner.
    c_int::from(unsafe { (*state).remote.get() })
}

/// # Safety
/// The caller pins the window during the synchronous diagnostic, supplies a
/// readable name or null, and provides a zeroed HOST_NAME_MAX + 1 byte buffer.
/// The diagnostic reads its name before it can dispatch any nested effects.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_x11_client_machine_reload(
    state: *const ClientMachine,
    name: *const c_char,
    report: unsafe extern "C" fn(*const c_char),
    local: *mut c_char,
    capacity: usize,
    gethostname: unsafe extern "C" fn(*mut c_char, usize) -> c_int,
) {
    // SAFETY: The native property provides a readable name or null.
    unsafe { (*state).name.replace(name) };
    // SAFETY: The name remains live until the diagnostic can dispatch effects.
    unsafe { report(gr8_x11_client_machine_name(state)) };

    // SAFETY: The pinned owner is live after reentry. Reread the name so
    // the classification follows any nested property reload.
    let name = unsafe { gr8_x11_client_machine_name(state) };
    let remote = if name.is_null() {
        false
    } else {
        // SAFETY: The caller provided a writable, zeroed hostname buffer and
        // the OS lookup never dispatches compositor effects.
        unsafe { gethostname(local, capacity) };
        // SAFETY: The live owner retains name through the comparison and the
        // native buffer contains capacity initialized bytes.
        let (name, hostname) = unsafe {
            (
                CStr::from_ptr(name).to_bytes(),
                slice::from_raw_parts(local.cast::<u8>(), capacity),
            )
        };
        let end = hostname
            .iter()
            .position(|byte| *byte == 0)
            .unwrap_or(capacity);
        name != &hostname[..end]
    };
    // SAFETY: The native adapter retains the initialized owner for this write.
    unsafe { (*state).remote.set(remote) };
}

#[repr(C)]
enum TitleKind {
    Plain,
    Truncated,
    Remote,
}

/// # Safety
/// The caller supplies the live owner and a readable title or null. The title
/// limit must fit in both gssize and glong, with room for one additional byte.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_x11_client_machine_title_kind(
    state: *const ClientMachine,
    title: *const c_char,
    limit: usize,
) -> TitleKind {
    if title.is_null() {
        return TitleKind::Plain;
    }
    // SAFETY: The native reader supplies the NUL-terminated title and limit.
    if unsafe { g_utf8_strlen(title, limit as isize + 1) } > limit as c_long {
        return TitleKind::Truncated;
    }
    // SAFETY: The X11 window retains the initialized classification.
    if unsafe { (*state).remote.get() } {
        TitleKind::Remote
    } else {
        TitleKind::Plain
    }
}

/// # Safety
/// Native finalization retains the initialized storage during retirement.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_x11_client_machine_finalize(state: *const ClientMachine) {
    // SAFETY: Finalization transfers ownership of the remaining allocation.
    unsafe { (*state).name.clear() };
}
