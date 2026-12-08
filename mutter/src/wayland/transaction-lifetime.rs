// SPDX-License-Identifier: GPL-2.0-or-later
// Allocation and retirement of Mutter Wayland transactions.

use crate::{
    committed_transactions::{CommittedTransactions, gr8_committed_transactions_remove},
    transaction_buffer_sources::{BufferSources, gr8_transaction_buffer_sources_free},
    transaction_entries::{SurfaceKeys, gr8_transaction_entries_free, gr8_transaction_entries_new},
};
use core::{
    ffi::{c_int, c_void},
    ptr::{self, NonNull},
};

type Handle = *mut c_void;

#[repr(C)]
struct Transaction {
    compositor: Handle,
    committed_owner: *mut CommittedTransactions,
    entries: Handle,
    buf_sources: *mut BufferSources,
    retiring: c_int,
}

#[repr(C)]
struct RetireOps {
    unlink: unsafe extern "C" fn(*mut Transaction, Handle),
    remove_time_constraint: unsafe extern "C" fn(*mut Transaction),
}

/// # Safety
/// The compositor owner outlives the transaction. The entry retire callback
/// consumes one detached entry for each surface and never unwinds.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_transaction_new(
    compositor: Handle,
    retire_entry: unsafe extern "C" fn(Handle),
) -> *mut Transaction {
    // SAFETY: Transfer the newly initialized table into the transaction.
    let entries = unsafe { gr8_transaction_entries_new(retire_entry) };
    Box::into_raw(Box::new(Transaction {
        compositor,
        committed_owner: ptr::null_mut(),
        entries,
        buf_sources: ptr::null_mut(),
        retiring: 0,
    }))
}

/// # Safety
/// The caller lends a transaction from the Rust allocator on the compositor
/// thread. The outer call consumes it. Native effects may reenter retirement
/// while the object is live. A drained transaction has already left the
/// registry and still carries its borrowed registry pointer.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_transaction_retire(
    transaction: *mut Transaction,
    withdraw_surface_links: c_int,
    drained: c_int,
    ops: &RetireOps,
) {
    // SAFETY: Publish the guard before foreign effects can reenter.
    if unsafe { ptr::replace(&raw mut (*transaction).retiring, 1) } != 0 {
        return;
    }

    // SAFETY: The object remains live through all native retirement effects.
    let owner = unsafe { ptr::replace(&raw mut (*transaction).committed_owner, ptr::null_mut()) };
    if !owner.is_null() {
        if drained == 0 {
            // SAFETY: Retirement receives a live non-null transaction. No
            // foreign effect runs during the exact registry withdrawal.
            unsafe {
                gr8_committed_transactions_remove(
                    &*owner,
                    NonNull::new_unchecked(transaction.cast()),
                )
            };
        }
        if withdraw_surface_links != 0 {
            // SAFETY: The table pins its surfaces until the unlink pass ends.
            let keys = unsafe { SurfaceKeys::new((*transaction).entries) };
            for &surface in keys.as_slice() {
                // SAFETY: The borrowed surface and transaction are live.
                unsafe { (ops.unlink)(transaction, surface) };
            }
        }
        // SAFETY: Timing withdraws after the surface chains and before disposal.
        unsafe { (ops.remove_time_constraint)(transaction) };
    }

    // SAFETY: Detach native source ownership before releasing any source.
    let sources = unsafe { ptr::replace(&raw mut (*transaction).buf_sources, ptr::null_mut()) };
    if !sources.is_null() {
        // SAFETY: This call consumes the detached owner and cancels its callbacks.
        unsafe { gr8_transaction_buffer_sources_free(sources) };
    }

    // SAFETY: Release the entry table after sources stop borrowing the transaction.
    let entries = unsafe { ptr::replace(&raw mut (*transaction).entries, ptr::null_mut()) };
    // SAFETY: The outer retirement owns this detached entry table.
    unsafe { gr8_transaction_entries_free(entries) };
    // SAFETY: This is the outer retirement of the allocation from new().
    drop(unsafe { Box::from_raw(transaction) });
}
