// SPDX-License-Identifier: GPL-2.0-or-later
// Transaction buffer readiness from Mutter 51.1. Upstream notices remain in
// meta-wayland-transaction.c.

use std::{
    collections::{HashMap, hash_map::Entry},
    ffi::{c_int, c_uint, c_void},
};

type Buffer = *mut c_void;
type Source = *mut c_void;
type MainContext = *mut c_void;

// SAFETY: These signatures match the GLib main context and source APIs.
unsafe extern "C" {
    fn g_main_context_ref_thread_default() -> MainContext;
    fn g_main_context_unref(context: MainContext);
    fn g_source_attach(source: Source, context: MainContext) -> c_uint;
    fn g_source_destroy(source: Source);
    fn g_source_unref(source: Source);
}

#[derive(Default)]
pub(super) struct BufferSources {
    // Each native source retains its buffer and lends the address as a key.
    pending: HashMap<Buffer, Source>,
}

// SAFETY: The caller owns the source reference and has withdrawn its entry.
unsafe fn retire(source: Source) {
    // SAFETY: Disconnect before consuming our reference. GLib retains any
    // reference currently dispatching the source.
    unsafe {
        g_source_destroy(source);
        g_source_unref(source);
    }
}

/// # Safety
/// The owner is null or live on the compositor thread. Buffer addresses are
/// used as identities only.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_transaction_buffer_sources_contains(
    sources: *const BufferSources,
    buffer: Buffer,
) -> c_int {
    // SAFETY: The compositor lends this optional owner on the main thread.
    c_int::from(
        unsafe { sources.as_ref() }.is_some_and(|sources| sources.pending.contains_key(&buffer)),
    )
}

/// # Safety
/// The transaction lends its owner slot on the compositor thread. A non-null
/// source transfers one fresh native reference and retains its buffer key.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_transaction_buffer_sources_add(
    slot: *mut *mut BufferSources,
    buffer: Buffer,
    source: Source,
) -> c_int {
    if source.is_null() {
        return 0;
    }

    // SAFETY: Source registration holds no native callback or Rust borrow.
    let inserted = unsafe {
        if (*slot).is_null() {
            *slot = Box::into_raw(Box::new(BufferSources::default()));
        }
        match (*(*slot)).pending.entry(buffer) {
            Entry::Vacant(entry) => {
                entry.insert(source);
                true
            }
            Entry::Occupied(_) => false,
        }
    };
    if !inserted {
        // SAFETY: This new source was never registered or attached.
        unsafe { retire(source) };
        return 0;
    }

    // SAFETY: The attached source dispatches on the owning main thread.
    // Attachment does not run the main loop in this call.
    unsafe {
        let context = g_main_context_ref_thread_default();
        // Keep a created fence registered even if GLib reports an attachment
        // failure. It has not signalled and teardown owns its cancellation.
        g_source_attach(source, context);
        g_main_context_unref(context);
    }
    1
}

/// # Safety
/// The transaction lends its owner on the compositor thread. The expected
/// source is borrowed from its active GLib dispatch and used as an identity.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_transaction_buffer_sources_ready(
    sources: *mut BufferSources,
    buffer: Buffer,
    expected: Source,
) -> c_int {
    // SAFETY: Any mutable registry reference ends before a native effect.
    let entry = unsafe { sources.as_mut() }.map(|sources| sources.pending.entry(buffer));
    let source = match entry {
        Some(Entry::Occupied(entry)) if *entry.get() == expected => entry.remove(),
        _ => return 0,
    };
    // SAFETY: The exact source is no longer visible in the registry. Release
    // it with no Rust borrow before the native transaction is reconsidered.
    unsafe { retire(source) };
    1
}

/// # Safety
/// The compositor lends a null or live owner on the main thread.
#[unsafe(no_mangle)]
pub(super) unsafe extern "C" fn gr8_transaction_buffer_sources_pending(
    sources: *const BufferSources,
) -> c_int {
    // SAFETY: The compositor lends this optional owner on the main thread.
    c_int::from(unsafe { sources.as_ref() }.is_some_and(|sources| !sources.pending.is_empty()))
}

/// # Safety
/// The caller clears the slot and transfers the sole owner before freeing the
/// transaction that its native source callbacks borrow.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_transaction_buffer_sources_free(sources: *mut BufferSources) {
    // SAFETY: The original Box has been detached from the native slot.
    let sources = unsafe { Box::from_raw(sources) };
    for source in sources.pending.into_values() {
        // SAFETY: Each detached source still owns one registry reference.
        unsafe { retire(source) };
    }
}
