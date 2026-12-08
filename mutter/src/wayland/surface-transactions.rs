// SPDX-License-Identifier: GPL-2.0-or-later
// Per-surface committed transaction order from Mutter 51.1.
// Upstream notices remain in meta-wayland-transaction.c.

use std::collections::VecDeque;
use std::ffi::{c_int, c_void};
use std::ptr;

type Transaction = *mut c_void;

#[derive(Default)]
pub(super) struct SurfaceTransactions {
    queue: VecDeque<Transaction>,
}

/// # Safety
/// The compositor lends a writable surface slot on its owning thread.
/// Each committed transaction has a single entry for this surface and pins it
/// until it retires. The slot is initially null.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_surface_transactions_append(
    slot: *mut *mut SurfaceTransactions,
    transaction: Transaction,
) -> c_int {
    // SAFETY: The native surface owns the allocation for this stable slot.
    let slot = unsafe { &mut *slot };
    if slot.is_null() {
        *slot = Box::into_raw(Box::default());
    }

    // SAFETY: The allocation stays live and no effects run through this borrow.
    let queue = unsafe { &mut (**slot).queue };
    let was_empty = queue.is_empty();
    queue.push_back(transaction);
    c_int::from(was_empty)
}

/// # Safety
/// The surface lends its live queue, or null until the first registration.
#[unsafe(no_mangle)]
pub(super) unsafe extern "C" fn gr8_surface_transactions_front(
    owner: *const SurfaceTransactions,
) -> Transaction {
    // SAFETY: The returned value is a copied identity of an owned registration.
    unsafe { owner.as_ref() }
        .and_then(|owner| owner.queue.front().copied())
        .unwrap_or(ptr::null_mut())
}

/// # Safety
/// The surface lends its live queue. Native application has completed for the
/// expected head on this surface.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_surface_transactions_advance(
    owner: *mut SurfaceTransactions,
    expected: Transaction,
) -> Transaction {
    // SAFETY: The caller holds the surface and nothing reenters during removal.
    let queue = unsafe { &mut (*owner).queue };
    if queue.front() != Some(&expected) {
        return ptr::null_mut();
    }

    queue.pop_front();
    queue.front().copied().unwrap_or(ptr::null_mut())
}

/// # Safety
/// The surface lends its live queue or null during early teardown. The
/// transaction is compared as an identity until its native allocation is freed.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_surface_transactions_withdraw(
    owner: *mut SurfaceTransactions,
    transaction: Transaction,
) {
    // SAFETY: The caller holds the surface and there are no native effects.
    if let Some(owner) = unsafe { owner.as_mut() }
        && let Some(position) = owner.queue.iter().position(|&entry| entry == transaction)
    {
        owner.queue.remove(position);
    }
}

/// # Safety
/// The finalized surface transfers its unique, now empty owner allocation.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_surface_transactions_free(owner: *mut SurfaceTransactions) {
    // SAFETY: Native finalize transfers the pointer once and only when non-null.
    let owner = unsafe { Box::from_raw(owner) };
    debug_assert!(owner.queue.is_empty());
}
