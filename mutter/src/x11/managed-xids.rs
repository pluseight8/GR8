// SPDX-License-Identifier: GPL-2.0-or-later
// Mutter's X11 window registry. Upstream notices remain in meta-x11-display.c.

extern crate alloc;

use self::alloc::boxed::Box;
use core::ffi::{c_int, c_uint, c_ulong, c_void};
use core::ptr;

type Handle = *mut c_void;
type Hash = unsafe extern "C" fn(*const c_void) -> c_uint;
type Equal = unsafe extern "C" fn(*const c_void, *const c_void) -> c_int;
type Destroy = unsafe extern "C" fn(Handle);
type Visit = unsafe extern "C" fn(Handle, Handle, Handle);

// SAFETY: These signatures match the GLib hash table API.
unsafe extern "C" {
    fn g_hash_table_new_full(
        hash: Hash,
        equal: Equal,
        destroy_key: Option<Destroy>,
        destroy_value: Option<Destroy>,
    ) -> Handle;
    fn g_hash_table_destroy(table: Handle);
    fn g_hash_table_lookup(table: Handle, key: *const c_void) -> Handle;
    fn g_hash_table_insert(table: Handle, key: Handle, value: Handle) -> c_int;
    fn g_hash_table_remove(table: Handle, key: *const c_void) -> c_int;
    fn g_hash_table_get_values(table: Handle) -> Handle;
    fn g_hash_table_foreach(table: Handle, visit: Visit, data: Handle);
}

unsafe extern "C" fn free_key(key: Handle) {
    // SAFETY: Every inserted key is an owned Box<c_ulong>.
    drop(unsafe { Box::from_raw(key.cast::<c_ulong>()) });
}

/// # Safety
/// Hash and equality read one aligned unsigned long and do not mutate the table.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_x11_xids_new(hash: Hash, equal: Equal) -> Handle {
    // SAFETY: Keep GLib's traversal order and let GLib retire each owned key.
    unsafe { g_hash_table_new_full(hash, equal, Some(free_key), None) }
}

/// # Safety
/// The caller retires the live table once on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_x11_xids_free(table: Handle) {
    // SAFETY: The caller transfers the table's owning reference.
    unsafe { g_hash_table_destroy(table) };
}

/// # Safety
/// The table is live on the compositor thread. The returned window is borrowed.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_x11_xids_lookup(table: Handle, xid: c_ulong) -> Handle {
    // SAFETY: GLib reads this key only during the call.
    unsafe { g_hash_table_lookup(table, ptr::from_ref(&xid).cast()) }
}

/// # Safety
/// The table is live. The caller keeps each non-null window valid until its
/// alias is removed.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_x11_xids_register(table: Handle, xid: c_ulong, window: Handle) -> c_int {
    // SAFETY: Look up a live table without changing an existing registration.
    if !unsafe { gr8_x11_xids_lookup(table, xid) }.is_null() {
        return 0;
    }
    let key = Box::into_raw(Box::new(xid)).cast();
    // SAFETY: The table owns the boxed key and borrows the window.
    unsafe { g_hash_table_insert(table, key, window) }
}

/// # Safety
/// The table is live on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_x11_xids_unregister(table: Handle, xid: c_ulong) -> c_int {
    // SAFETY: The temporary key is read synchronously; removal releases the stored key.
    unsafe { g_hash_table_remove(table, ptr::from_ref(&xid).cast()) }
}

/// # Safety
/// A non-null table is live. The caller frees the returned GLib list and
/// must retain its borrowed windows before issuing reentrant effects.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_x11_xids_values(table: Handle) -> Handle {
    if table.is_null() {
        return ptr::null_mut();
    }
    // SAFETY: GLib builds an independent list in its original bucket order.
    unsafe { g_hash_table_get_values(table) }
}

/// # Safety
/// The table is live. The synchronous visitor may read the keys and windows,
/// and it must not change registrations or retain the key pointers.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_x11_xids_foreach(table: Handle, visit: Visit, data: Handle) {
    // SAFETY: The callback respects the unchanged GLib traversal contract.
    unsafe { g_hash_table_foreach(table, visit, data) };
}
