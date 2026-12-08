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
type Transaction = *mut c_void;
type Timeline = *mut c_void;
type Dispatch = unsafe extern "C" fn(Buffer, Transaction);
type Reconsider = unsafe extern "C" fn(Transaction);

#[derive(Clone, Copy)]
#[repr(C)]
struct AcquireFence {
    timeline: Timeline,
    point: u64,
}

#[repr(C)]
struct BufferSourceOps {
    explicit: unsafe extern "C" fn(Buffer, Timeline, u64, Dispatch, Transaction) -> Source,
    implicit: unsafe extern "C" fn(Buffer, Dispatch, Transaction) -> Source,
    dispatch: Dispatch,
}

// SAFETY: These signatures match the GLib main context and source APIs.
unsafe extern "C" {
    fn g_main_current_source() -> Source;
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

// SAFETY: The slot is live on the compositor thread. A non-null source
// transfers one fresh reference and retains its buffer key.
unsafe fn insert_source(slot: *mut *mut BufferSources, buffer: Buffer, source: Source) -> bool {
    if source.is_null() {
        return false;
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
        return false;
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
    true
}

/// # Safety
/// The transaction lends a live slot, native buffer, and any supplied
/// acquire fence on the compositor thread. Constructors return owned
/// GSources or null and must not retire the transaction.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_transaction_buffer_sources_admit(
    slot: *mut *mut BufferSources,
    buffer: Buffer,
    acquire: *const AcquireFence,
    transaction: Transaction,
    ops: &BufferSourceOps,
) -> c_int {
    // SAFETY: The slot remains live across admission effects. A duplicate
    // is already represented by the existing source.
    if unsafe { gr8_transaction_buffer_sources_contains(*slot, buffer) } != 0 {
        return 0;
    }

    // SAFETY: An optional acquire view is live and copied before construction.
    if let Some(acquire) = unsafe { acquire.as_ref().copied() } {
        // SAFETY: Native code lends the inputs for the duration of construction.
        let source = unsafe {
            (ops.explicit)(
                buffer,
                acquire.timeline,
                acquire.point,
                ops.dispatch,
                transaction,
            )
        };
        // SAFETY: The returned source is null or transfers an owned reference.
        if unsafe { insert_source(slot, buffer, source) } {
            return 1;
        }
        // SAFETY: An explicit failure can publish a source during native callbacks.
        if unsafe { gr8_transaction_buffer_sources_contains(*slot, buffer) } != 0 {
            return 0;
        }
    }

    if buffer.is_null() {
        return 0;
    }
    // SAFETY: The buffer is live and the constructor transfers its source.
    let source = unsafe { (ops.implicit)(buffer, ops.dispatch, transaction) };
    // SAFETY: Recheck ownership after the foreign call before attaching.
    c_int::from(unsafe { insert_source(slot, buffer, source) })
}

/// # Safety
/// The transaction lends its owner on the compositor thread. Reconsideration
/// may destroy the transaction and its source registry.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_transaction_buffer_sources_dispatch(
    sources: *mut BufferSources,
    buffer: Buffer,
    transaction: Transaction,
    reconsider: Reconsider,
) {
    // SAFETY: GLib returns the borrowed active source identity.
    let expected = unsafe { g_main_current_source() };
    // SAFETY: Any mutable registry reference ends before a native effect.
    let entry = unsafe { sources.as_mut() }.map(|sources| sources.pending.entry(buffer));
    let source = match entry {
        Some(Entry::Occupied(entry)) if *entry.get() == expected => entry.remove(),
        _ => return,
    };
    // SAFETY: The exact source is no longer visible in the registry. Release
    // it with no Rust borrow before the native transaction is reconsidered.
    unsafe { retire(source) };
    // SAFETY: The native caller lends the live transaction until reconsidered.
    unsafe { reconsider(transaction) };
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
pub(super) unsafe extern "C" fn gr8_transaction_buffer_sources_free(sources: *mut BufferSources) {
    // SAFETY: The original Box has been detached from the native slot.
    let sources = unsafe { Box::from_raw(sources) };
    for source in sources.pending.into_values() {
        // SAFETY: Each detached source still owns one registry reference.
        unsafe { retire(source) };
    }
}
