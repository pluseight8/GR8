// SPDX-License-Identifier: GPL-2.0-or-later
// Port of Mutter 51.1's X11 group ownership.
// Original copyright notices remain in meta-x11-group.c and group-props.c.

use super::window_metadata::MetadataString;
use core::cell::Cell;
use core::ffi::{c_char, c_int, c_ulong, c_void};
use core::mem::size_of;
use core::ptr::null_mut;

type Handle = *mut c_void;

// SAFETY: These signatures match the GLib allocator and GSList APIs.
unsafe extern "C" {
    fn g_malloc(size: usize) -> Handle;
    fn g_free(memory: Handle);
    fn g_slist_prepend(list: Handle, data: Handle) -> Handle;
    fn g_slist_remove(list: Handle, data: Handle) -> Handle;
    fn g_slist_copy(list: Handle) -> Handle;
    fn g_slist_free(list: Handle);
}

struct Group {
    display: Handle,
    leader: c_ulong,
    references: Cell<c_int>,
    members: Cell<Handle>,
    startup_id: MetadataString,
    client_machine: MetadataString,
}

impl Group {
    fn new(display: Handle, leader: c_ulong) -> Self {
        Self {
            display,
            leader,
            references: Cell::new(1),
            members: Cell::new(null_mut()),
            startup_id: MetadataString::new(),
            client_machine: MetadataString::new(),
        }
    }

    fn retain(&self) {
        self.references.set(self.references.get().wrapping_add(1));
    }

    fn release(&self) -> c_int {
        let count = self.references.get();
        if count <= 0 {
            return -1;
        }
        self.references.set(count - 1);
        c_int::from(count == 1)
    }
}

/// # Safety
/// The X11 display remains live while its native windows own group references.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_x11_group_new(display: Handle, leader: c_ulong) -> *mut Group {
    // SAFETY: GLib supplies uniquely owned, suitably aligned storage or aborts.
    unsafe {
        let group = g_malloc(size_of::<Group>()).cast::<Group>();
        group.write(Group::new(display, leader));
        group
    }
}

/// # Safety
/// The compositor thread exclusively owns an unpublished group or a group
/// whose final reference and weak display registration have been retired.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_x11_group_free(group: *mut Group) {
    // SAFETY: Member nodes and strings are owned by this allocation. Window
    // and display handles are borrowed, and member nodes own no window refs.
    unsafe {
        g_slist_free((*group).members.get());
        (*group).client_machine.clear();
        (*group).startup_id.clear();
        g_free(group.cast());
    }
}

/// # Safety
/// The caller has a live group on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_x11_group_ref(group: *const Group) {
    // SAFETY: Retaining has no foreign effects.
    unsafe { (*group).retain() };
}

/// # Safety
/// The caller's native reference keeps the group live. A return value of one
/// requires unregistering the weak entry before freeing the allocation.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_x11_group_release(group: *const Group) -> c_int {
    // SAFETY: The native adapter executes final effects after this leaf update.
    unsafe { (*group).release() }
}

/// # Safety
/// The group and its borrowed native display are live on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_x11_group_display(group: *const Group) -> Handle {
    // SAFETY: Copy the native handle without holding a borrow across effects.
    unsafe { (*group).display }
}

/// # Safety
/// The group is live on the compositor thread. The X11 Window ABI is `c_ulong`.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_x11_group_leader(group: *const Group) -> c_ulong {
    // SAFETY: The leader is immutable after construction.
    unsafe { (*group).leader }
}

/// # Safety
/// The group and window are live on the compositor thread. The window leaves
/// this group before its owning reference to the group is released.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_x11_group_add_window(group: *const Group, window: Handle) {
    // SAFETY: The group solely owns the list nodes. GLib prepends one node.
    unsafe {
        (*group)
            .members
            .set(g_slist_prepend((*group).members.get(), window))
    };
}

/// # Safety
/// The group and window are live on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_x11_group_remove_window(group: *const Group, window: Handle) {
    // SAFETY: GLib removes the first matching node without releasing the window.
    unsafe {
        (*group)
            .members
            .set(g_slist_remove((*group).members.get(), window))
    };
}

/// # Safety
/// The group is live and its members remain unchanged during native traversal.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_x11_group_peek_windows(group: *const Group) -> Handle {
    // SAFETY: The native layer pass observes the original list while frozen.
    unsafe { (*group).members.get() }
}

/// # Safety
/// The group is live on the compositor thread. The caller owns the returned
/// GLib list container and borrows its window elements.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_x11_group_list_windows(group: *const Group) -> Handle {
    // SAFETY: GLib copies the live container without touching window refs.
    unsafe { g_slist_copy((*group).members.get()) }
}

/// # Safety
/// The group remains live while borrowing its current startup ID.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_x11_group_startup_id(group: *const Group) -> *const c_char {
    // SAFETY: The returned pointer expires when the property changes or the group retires.
    unsafe { (*group).startup_id.get() }
}

// SAFETY: `value` is null or a readable X11 property string independent of `slot`.
unsafe fn reload_property(slot: &MetadataString, value: *const c_char) -> *const c_char {
    // SAFETY: Detach the previous group-owned string before copying the property.
    unsafe { slot.clear() };
    if !value.is_null() {
        // SAFETY: The X11 property buffer remains readable during duplication.
        unsafe { slot.replace(value) };
    }
    slot.get()
}

/// # Safety
/// The live group is on the compositor thread and `value` is null or a
/// readable property buffer independent of its stored startup ID.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_x11_group_set_startup_id(
    group: *const Group,
    value: *const c_char,
) -> *const c_char {
    // SAFETY: The protocol caller retains the property buffer until this call returns.
    unsafe { reload_property(&(*group).startup_id, value) }
}

/// # Safety
/// The live group is on the compositor thread and `value` is null or a
/// readable property buffer independent of its stored client-machine string.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_x11_group_set_client_machine(
    group: *const Group,
    value: *const c_char,
) -> *const c_char {
    // SAFETY: The protocol caller retains the property buffer until this call returns.
    unsafe { reload_property(&(*group).client_machine, value) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_last_reference_requests_retirement() {
        let group = Group::new(null_mut(), 1);
        group.retain();
        assert_eq!(group.release(), 0);
        assert_eq!(group.release(), 1);
        assert_eq!(group.release(), -1);
    }
}
