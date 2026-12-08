// SPDX-License-Identifier: GPL-2.0-or-later
// Surface identity and entry ownership for a Mutter Wayland transaction.

use core::{
    ffi::{c_int, c_uint, c_void},
    ptr, slice,
};

type Handle = *mut c_void;
type Notify = unsafe extern "C" fn(Handle);
type Predicate = unsafe extern "C" fn(Handle, Handle, Handle) -> c_int;
type Merge = unsafe extern "C" fn(Handle, Handle);
type NewEntry = unsafe extern "C" fn() -> Handle;
type Hash = unsafe extern "C" fn(*const c_void) -> c_uint;
type Equal = unsafe extern "C" fn(*const c_void, *const c_void) -> c_int;

// SAFETY: These signatures match the GLib hash table and GObject APIs.
unsafe extern "C" {
    fn g_object_ref(object: Handle) -> Handle;
    fn g_object_unref(object: Handle);
    fn g_hash_table_new_full(
        hash: Option<Hash>,
        equal: Option<Equal>,
        destroy_key: Notify,
        destroy_value: Notify,
    ) -> Handle;
    fn g_hash_table_destroy(table: Handle);
    fn g_hash_table_lookup(table: Handle, key: Handle) -> Handle;
    fn g_hash_table_insert(table: Handle, key: Handle, value: Handle) -> c_int;
    fn g_hash_table_find(table: Handle, predicate: Predicate, data: Handle) -> Handle;
    fn g_hash_table_foreach_steal(table: Handle, predicate: Predicate, data: Handle) -> c_uint;
    fn g_hash_table_size(table: Handle) -> c_uint;
    fn g_hash_table_get_keys_as_array(table: Handle, length: *mut c_uint) -> *mut Handle;
    fn g_free(memory: Handle);
}

/// # Safety
/// The table stays live and unmodified while the synchronous callback reads
/// each entry in GLib bucket order, stopping when the callback returns true.
pub(super) unsafe fn search_entries(table: Handle, predicate: Predicate, data: Handle) {
    // SAFETY: GLib borrows all arguments for this read-only search.
    unsafe { g_hash_table_find(table, predicate, data) };
}

/// # Safety
/// The callback consumes one detached entry and does not unwind.
#[unsafe(no_mangle)]
pub(super) unsafe extern "C" fn gr8_transaction_entries_new(retire_entry: Notify) -> Handle {
    // SAFETY: GLib uses direct identity and owns both references per key.
    unsafe { g_hash_table_new_full(None, None, g_object_unref, retire_entry) }
}

/// # Safety
/// The table is live on the compositor thread. The result is borrowed.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_transaction_entries_lookup(table: Handle, surface: Handle) -> Handle {
    // SAFETY: Identity lookup does not retain the supplied key.
    unsafe { g_hash_table_lookup(table, surface) }
}

/// # Safety
/// The table and surface are live on the compositor thread. The native
/// constructor returns one owned, non-null entry and cannot reenter.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_transaction_entries_ensure(
    table: Handle,
    surface: Handle,
    create: NewEntry,
) -> Handle {
    // SAFETY: The supplied surface and any stored entry remain live.
    let existing = unsafe { g_hash_table_lookup(table, surface) };
    if !existing.is_null() {
        return existing;
    }

    // SAFETY: Retain the GObject key before publishing it.
    let surface = unsafe { g_object_ref(surface) };
    if surface.is_null() {
        return ptr::null_mut();
    }
    // SAFETY: A toggle notification during ref() may have inserted the key.
    let existing = unsafe { g_hash_table_lookup(table, surface) };
    if !existing.is_null() {
        // SAFETY: The table owns the other reference for this key.
        unsafe { g_object_unref(surface) };
        return existing;
    }
    // SAFETY: Transfer the newly allocated entry and the retained key to GLib.
    unsafe {
        let entry = create();
        g_hash_table_insert(table, surface, entry);
        entry
    }
}

/// # Safety
/// The caller lends a live table and storage for the count. The array is
/// independently allocated by GLib. Its surface pointers borrow table keys.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_transaction_entries_keys(
    table: Handle,
    length: *mut c_uint,
) -> *mut Handle {
    // SAFETY: Avoid allocation for a transaction without any surface entries.
    if unsafe { g_hash_table_size(table) } == 0 {
        // SAFETY: The ABI supplies a writable count.
        unsafe { length.write(0) };
        return ptr::null_mut();
    }
    // SAFETY: Preserve GLib bucket traversal for equivalent sort keys.
    unsafe { g_hash_table_get_keys_as_array(table, length) }
}

pub(super) struct SurfaceKeys {
    data: *mut Handle,
    len: usize,
}

impl SurfaceKeys {
    /// # Safety
    /// The table and its pinned surface keys remain live for use of the snapshot.
    pub(super) unsafe fn new(entries: Handle) -> Self {
        let mut len = 0;
        // SAFETY: GLib returns a private array preserving table traversal order.
        let data = unsafe { gr8_transaction_entries_keys(entries, &mut len) };
        Self {
            data,
            len: len as usize,
        }
    }

    pub(super) fn as_slice(&self) -> &[Handle] {
        if self.len == 0 {
            return &[];
        }
        // SAFETY: The non-empty snapshot owns its immutable initialized array.
        unsafe { slice::from_raw_parts(self.data, self.len) }
    }
}

impl Drop for SurfaceKeys {
    fn drop(&mut self) {
        // SAFETY: GLib allocated the pointer array. Its elements are borrowed.
        unsafe { g_free(self.data.cast()) };
    }
}

unsafe extern "C" fn detach_entry(key: Handle, entry: Handle, context: Handle) -> c_int {
    // SAFETY: The context is the exclusively lent batch used by this call.
    unsafe { &mut *context.cast::<Vec<(Handle, Handle)>>() }.push((key, entry));
    1
}

/// # Safety
/// The two tables are distinct and remain live on the compositor thread.
/// Merge borrows both entries. Retire consumes a detached source entry.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_transaction_entries_merge(
    from: Handle,
    to: Handle,
    merge: Merge,
    retire: Notify,
) {
    let mut batch = Vec::<(Handle, Handle)>::new();
    // SAFETY: Collect entries in GLib bucket order without running native
    // destruction while the table traversal is active.
    unsafe {
        g_hash_table_foreach_steal(from, detach_entry, ptr::from_mut(&mut batch).cast());
    }
    for (surface, entry) in batch {
        // SAFETY: Each pair owns a reference and the destination is live.
        unsafe {
            let existing = g_hash_table_lookup(to, surface);
            if existing.is_null() {
                g_hash_table_insert(to, surface, entry);
            } else {
                merge(entry, existing);
                g_object_unref(surface);
                retire(entry);
            }
        }
    }
}

/// # Safety
/// The caller transfers the live table's only owning reference and has
/// detached the handle from the transaction before invoking this function.
#[unsafe(no_mangle)]
pub(super) unsafe extern "C" fn gr8_transaction_entries_free(table: Handle) {
    // SAFETY: GLib retires each owned key and entry during table destruction.
    unsafe { g_hash_table_destroy(table) };
}
