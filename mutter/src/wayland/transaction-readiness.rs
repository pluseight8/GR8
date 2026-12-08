// SPDX-License-Identifier: GPL-2.0-or-later
// Wayland transaction readiness from Mutter 51.1.
// Upstream copyright and license notices remain in meta-wayland-transaction.c.

use core::{
    ffi::{c_int, c_void},
    ptr,
};

use crate::{
    surface_transactions::{SurfaceTransactions, gr8_surface_transactions_front},
    transaction_buffer_sources::{BufferSources, gr8_transaction_buffer_sources_pending},
    transaction_entries::search_entries,
    transaction_entry::{TransactionEntry, gr8_transaction_entry_get_state},
};

type Handle = *mut c_void;

#[repr(C)]
struct ReadinessQueries {
    queue: unsafe extern "C" fn(Handle) -> *mut SurfaceTransactions,
    actor: unsafe extern "C" fn(Handle) -> Handle,
    obscured: unsafe extern "C" fn(Handle) -> c_int,
    mapped: unsafe extern "C" fn(Handle) -> c_int,
    waits_for_fifo: unsafe extern "C" fn(Handle) -> c_int,
    has_fifo_barrier: unsafe extern "C" fn(Handle) -> c_int,
}

struct Readiness<'a> {
    transaction: Handle,
    queries: &'a ReadinessQueries,
    blocked: bool,
}

impl Readiness<'_> {
    // SAFETY: The pinned table lends the surface and optional entry. The
    // native queries only read their live inputs on the compositor thread.
    unsafe fn entry_is_blocked(&self, surface: Handle, entry: *const TransactionEntry) -> bool {
        // SAFETY: The surface owns the returned queue for this lookup.
        let head = unsafe { gr8_surface_transactions_front((self.queries.queue)(surface)) };
        if head != self.transaction {
            return true;
        }

        // SAFETY: A non-null entry owns its state while the table is pinned.
        let state = unsafe { gr8_transaction_entry_get_state(entry) };
        if state.is_null() {
            return false;
        }

        // SAFETY: The surface lends a live actor or returns null.
        let actor = unsafe { (self.queries.actor)(surface) };
        // SAFETY: A non-null actor stays live for both read-only queries.
        let eligible = !actor.is_null()
            && unsafe { (self.queries.obscured)(actor) == 0 && (self.queries.mapped)(actor) != 0 };
        if !eligible {
            return false;
        }

        // SAFETY: These two queries borrow the live entry state and surface.
        unsafe {
            (self.queries.waits_for_fifo)(state) != 0
                && (self.queries.has_fifo_barrier)(surface) != 0
        }
    }
}

unsafe extern "C" fn check_entry(surface: Handle, entry: Handle, data: Handle) -> c_int {
    // SAFETY: GLib lends a key and value from the live table and invokes the
    // callback synchronously with the same private stack context.
    let check = unsafe { &mut *data.cast::<Readiness<'_>>() };
    // SAFETY: The live entry is pinned by the table for this query.
    check.blocked = unsafe { check.entry_is_blocked(surface, entry.cast()) };
    c_int::from(check.blocked)
}

/// # Safety
/// The transaction, its entry table and optional source registry stay live on
/// the compositor thread. The synchronous native queries borrow only and
/// cannot dispatch work or change registrations during the lookup.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_transaction_has_dependencies(
    transaction: Handle,
    entries: Handle,
    sources: *const BufferSources,
    timed: c_int,
    queries: &ReadinessQueries,
) -> c_int {
    // SAFETY: No foreign query runs while the source registry is borrowed.
    if timed != 0 || unsafe { gr8_transaction_buffer_sources_pending(sources) } != 0 {
        return 1;
    }
    let mut check = Readiness {
        transaction,
        queries,
        blocked: false,
    };
    // SAFETY: The table owns the visited entries and the stack context stays
    // live. The callback never alters the table or retains its inputs.
    unsafe { search_entries(entries, check_entry, ptr::from_mut(&mut check).cast()) };
    c_int::from(check.blocked)
}
