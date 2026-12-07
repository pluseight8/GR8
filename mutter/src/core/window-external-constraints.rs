// SPDX-License-Identifier: GPL-2.0-or-later
// Port of Mutter's per-window external constraint registry. The original
// copyright and license notices remain in window.c.

use core::cell::Cell;
use core::ffi::{c_int, c_uint, c_void};
use core::ptr;

#[repr(C)]
struct PtrArray {
    data: *mut *mut c_void,
    len: c_uint,
}

type Destroy = unsafe extern "C" fn(*mut c_void);
type Hash = unsafe extern "C" fn(*const c_void) -> c_uint;
type Equal = unsafe extern "C" fn(*const c_void, *const c_void) -> c_int;
type Current = unsafe extern "C" fn(*const c_void) -> c_int;
type ActiveWorkspace = unsafe extern "C" fn(*const c_void) -> *mut c_void;
type Constrain = unsafe extern "C" fn(*const c_void, *mut c_void) -> c_int;

// SAFETY: These are the GLib and GObject signatures for the native table,
// its detached key array and their references.
unsafe extern "C" {
    fn g_hash_table_new_full(
        hash: Option<Hash>,
        equal: Option<Equal>,
        key_destroy: Option<Destroy>,
        value_destroy: Option<Destroy>,
    ) -> *mut c_void;
    fn g_hash_table_destroy(table: *mut c_void);
    fn g_hash_table_size(table: *mut c_void) -> c_uint;
    fn g_hash_table_contains(table: *mut c_void, key: *const c_void) -> c_int;
    fn g_hash_table_add(table: *mut c_void, key: *mut c_void) -> c_int;
    fn g_hash_table_remove(table: *mut c_void, key: *const c_void) -> c_int;
    fn g_hash_table_get_keys_as_ptr_array(table: *mut c_void) -> *mut PtrArray;
    fn g_ptr_array_set_free_func(array: *mut PtrArray, release: Option<Destroy>);
    fn g_ptr_array_unref(array: *mut c_void);
    fn g_object_ref(object: *mut c_void) -> *mut c_void;
    fn g_object_unref(object: *mut c_void);
}

#[repr(transparent)]
struct ExternalConstraints(Cell<*mut c_void>);

struct WorkspaceRef(*mut c_void);

impl Drop for WorkspaceRef {
    #[inline(always)]
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: This pin owns one reference to the native workspace.
            unsafe { g_object_unref(self.0) };
        }
    }
}

struct Snapshot(*mut PtrArray);

impl Drop for Snapshot {
    #[inline(always)]
    fn drop(&mut self) {
        // SAFETY: The detached array owns one reference to every entry.
        unsafe { g_ptr_array_unref(self.0.cast()) };
    }
}

/// # Safety
/// The caller supplies pointer-aligned storage during window initialization.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_external_constraints_init(state: *mut ExternalConstraints) {
    // SAFETY: The new table owns its keys through the native object destructor.
    unsafe {
        state.write(ExternalConstraints(Cell::new(g_hash_table_new_full(
            None,
            None,
            Some(g_object_unref),
            None,
        ))));
    }
}

/// # Safety
/// The caller retains the window and constraint on the compositor thread.
/// A zero result means the constraint was already present.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_external_constraints_add(
    state: *const ExternalConstraints,
    constraint: *mut c_void,
) -> c_int {
    // SAFETY: The storage remains initialized for the retained window.
    let table = unsafe { (*state).0.get() };
    if table.is_null() {
        return 1;
    }
    // SAFETY: The live table uses direct pointer comparison.
    if unsafe { g_hash_table_contains(table, constraint) } != 0 {
        return 0;
    }
    // SAFETY: Native callers provide a live object. Re-read the table after
    // acquiring the reference because a native toggle notification may reenter.
    let owned = unsafe { g_object_ref(constraint) };
    // SAFETY: The caller still retains the storage after reference acquisition.
    let table = unsafe { (*state).0.get() };
    if table.is_null() {
        // SAFETY: The retired table cannot accept the new reference.
        unsafe { g_object_unref(owned) };
    } else {
        // SAFETY: The current table takes ownership of this reference.
        unsafe { g_hash_table_add(table, owned) };
    }
    1
}

/// # Safety
/// The caller supplies live window storage and a valid borrowed constraint.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_external_constraints_remove(
    state: *const ExternalConstraints,
    constraint: *const c_void,
) {
    // SAFETY: The native caller keeps the initialized owner live.
    let table = unsafe { (*state).0.get() };
    if !table.is_null() {
        // SAFETY: The native table removes the key before releasing its reference.
        unsafe { g_hash_table_remove(table, constraint) };
    }
}

/// # Safety
/// Finalization owns the initialized storage on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_external_constraints_retire(state: *const ExternalConstraints) {
    // SAFETY: Detach the table before the last references dispatch native effects.
    let table = unsafe { (*state).0.replace(ptr::null_mut()) };
    if !table.is_null() {
        // SAFETY: The owner transferred the only table reference.
        unsafe { g_hash_table_destroy(table) };
    }
}

/// # Safety
/// The native caller retains the window, operation and rectangle through all
/// callbacks. The workspace query returns a live borrowed workspace or null.
/// Constrain receives a retained native constraint only for the callback.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_external_constraints_apply(
    state: *const ExternalConstraints,
    context: *const c_void,
    operation: *const c_void,
    current: Current,
    active_workspace: ActiveWorkspace,
    constrain: Constrain,
) -> c_int {
    // SAFETY: The retained native window owns this initialized storage.
    let table = unsafe { (*state).0.get() };
    // SAFETY: A non-null table belongs to the live owner on the compositor thread.
    if table.is_null() || unsafe { g_hash_table_size(table) } == 0 {
        return 1;
    }
    // SAFETY: The callback supplies a live workspace, borrowed until it is pinned.
    let workspace = unsafe { active_workspace(context) };
    let workspace = WorkspaceRef(if workspace.is_null() {
        workspace
    } else {
        // SAFETY: Take one reference for the entire snapshot.
        unsafe { g_object_ref(workspace) }
    });

    // SAFETY: Re-read the owner after callbacks without holding a Rust reference.
    let table = unsafe { (*state).0.get() };
    if table.is_null() {
        return 1;
    }
    // SAFETY: Snapshot the native iteration order. Each key already has a
    // strong table reference, so taking an additional ref cannot trigger a
    // toggle transition.
    let snapshot = Snapshot(unsafe { g_hash_table_get_keys_as_ptr_array(table) });
    // SAFETY: The native result is an initialized, detached array.
    let len = unsafe { (*snapshot.0).len } as usize;
    for index in 0..len {
        // SAFETY: The detached array has len valid handles. Its storage is
        // private until the snapshot is destroyed.
        unsafe { g_object_ref(*(*snapshot.0).data.add(index)) };
    }
    // SAFETY: Transfer ownership of the retained key references to the array.
    unsafe { g_ptr_array_set_free_func(snapshot.0, Some(g_object_unref)) };

    let mut satisfied = 1;
    for index in 0..len {
        // SAFETY: Effect callbacks use live native handles and keep no Rust
        // borrow of their mutable fields.
        if unsafe { current(operation) == 0 || active_workspace(context) != workspace.0 } {
            break;
        }
        // SAFETY: The native caller still retains the storage.
        let table = unsafe { (*state).0.get() };
        if table.is_null() {
            break;
        }
        // SAFETY: The snapshot retains this constraint even after removal.
        let constraint = unsafe { *(*snapshot.0).data.add(index) };
        // SAFETY: Check the live table before invoking the retained constraint.
        if unsafe { g_hash_table_contains(table, constraint) } != 0 {
            // SAFETY: Only a still-registered, retained constraint is called.
            satisfied |= unsafe { constrain(context, constraint) };
        }
    }

    drop(workspace);
    drop(snapshot);
    satisfied
}
