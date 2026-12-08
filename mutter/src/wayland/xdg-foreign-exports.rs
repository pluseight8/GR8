// SPDX-License-Identifier: GPL-2.0-or-later
// Port of Mutter 51.1's xdg-foreign export registry and handle generation.
// Copyright (C) 2015 Red Hat Inc.
// The former ID generator's upstream notices remain in core/util.c.

use std::ffi::{c_char, c_int, c_uint, c_void};

type Object = *mut c_void;
type Hash = unsafe extern "C" fn(*const c_void) -> c_uint;
type Equal = unsafe extern "C" fn(*const c_void, *const c_void) -> c_int;
type Destroy = unsafe extern "C" fn(Object);

const HANDLE_LEN: usize = 32;

// SAFETY: These signatures match the GLib random, allocation, and table APIs.
unsafe extern "C" {
    fn g_rand_new() -> Object;
    fn g_rand_free(random: Object);
    fn g_rand_int_range(random: Object, begin: i32, end: i32) -> i32;
    fn g_malloc(size: usize) -> Object;
    fn g_free(memory: Object);
    fn g_str_hash(value: *const c_void) -> c_uint;
    fn g_str_equal(a: *const c_void, b: *const c_void) -> c_int;
    fn g_hash_table_new_full(
        hash: Hash,
        equal: Equal,
        destroy_key: Option<Destroy>,
        destroy_value: Option<Destroy>,
    ) -> Object;
    fn g_hash_table_unref(table: Object);
    fn g_hash_table_contains(table: Object, key: *const c_void) -> c_int;
    fn g_hash_table_insert(table: Object, key: Object, value: Object) -> c_int;
    fn g_hash_table_lookup(table: Object, key: *const c_void) -> Object;
    fn g_hash_table_remove(table: Object, key: *const c_void) -> c_int;
}

struct Exports {
    random: Object,
    table: Object,
}

impl Drop for Exports {
    fn drop(&mut self) {
        // SAFETY: Each handle owns one GLib allocation. The table owns its
        // keys and borrows the exported resources, which are already closed.
        unsafe {
            g_rand_free(self.random);
            g_hash_table_unref(self.table);
        }
    }
}

// SAFETY: This compositor thread owns a live random generator.
unsafe fn generate_handle(random: Object) -> Object {
    // SAFETY: The allocation holds all generated printable bytes and their
    // terminator. The inherited range guarantees one non-NUL byte per draw.
    unsafe {
        let handle = g_malloc(HANDLE_LEN + 1).cast::<u8>();
        for offset in 0..HANDLE_LEN {
            handle
                .add(offset)
                .write(g_rand_int_range(random, 32, 127) as u8);
        }
        handle.add(HANDLE_LEN).write(0);
        handle.cast()
    }
}

#[unsafe(no_mangle)]
extern "C" fn gr8_wayland_xdg_foreign_new() -> *mut Exports {
    // SAFETY: The new table takes ownership of GLib key allocations and uses
    // the same string hash and equality as the native registry.
    unsafe {
        Box::into_raw(Box::new(Exports {
            random: g_rand_new(),
            table: g_hash_table_new_full(g_str_hash, g_str_equal, Some(g_free), None),
        }))
    }
}

/// # Safety
/// The compositor retires this handle once, after its clients and exported
/// resources have been destroyed.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_xdg_foreign_free(exports: *mut Exports) {
    // SAFETY: The native owner transfers the allocation back to Rust.
    unsafe { drop(Box::from_raw(exports)) };
}

/// # Safety
/// The compositor thread supplies its live registry and a new export whose
/// lifetime will end with removal from the registry. The returned key
/// remains live until removal, and the registry owns its allocation.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_xdg_foreign_register(
    exports: *const Exports,
    exported: Object,
) -> *const c_char {
    // SAFETY: The GLib hash/equality and failed-key cleanup are non-emitting.
    // A fresh string either becomes the table's key or is released at once.
    unsafe {
        let (random, table) = ((*exports).random, (*exports).table);
        loop {
            let handle = generate_handle(random);
            if g_hash_table_contains(table, handle) == 0 {
                g_hash_table_insert(table, handle, exported);
                return handle.cast();
            }
            g_free(handle);
        }
    }
}

/// # Safety
/// The live compositor registry and a NUL-terminated key are borrowed during
/// this lookup. The result remains borrowed until the export is retired.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_xdg_foreign_lookup(
    exports: *const Exports,
    handle: *const c_char,
) -> Object {
    // SAFETY: GLib reads the borrowed key without changing the table.
    unsafe { g_hash_table_lookup((*exports).table, handle.cast()) }
}

/// # Safety
/// The caller supplies the published key from this live registry, after
/// notifying imported resources and detaching the native export.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_xdg_foreign_unregister(
    exports: *const Exports,
    handle: *const c_char,
) {
    // SAFETY: GLib matches the key before freeing it. The caller does not
    // read the key again, and the table owns no native export reference.
    unsafe { g_hash_table_remove((*exports).table, handle.cast()) };
}
