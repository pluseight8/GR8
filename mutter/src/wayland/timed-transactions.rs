// SPDX-License-Identifier: GPL-2.0-or-later
// Port of Mutter 51.1's timed transaction queue. Upstream notices remain in meta-wayland.c.

use std::cell::RefCell;
use std::collections::HashSet;
use std::ffi::{c_int, c_void};

type Transaction = *mut c_void;
type Release = unsafe extern "C" fn(Transaction);

struct Entry {
    transaction: Transaction,
    deadline: i64,
}

#[derive(Default)]
struct Pending {
    // Keep the earliest deadline at the tail for constant-time release.
    by_deadline: Vec<Entry>,
    members: HashSet<Transaction>,
}

impl Pending {
    fn add(&mut self, transaction: Transaction, deadline: i64) {
        if self.members.insert(transaction) {
            // GLib inserts before the first equal key in ascending order.
            let position = self
                .by_deadline
                .partition_point(|entry| entry.deadline >= deadline);
            self.by_deadline.insert(
                position,
                Entry {
                    transaction,
                    deadline,
                },
            );
        }
    }

    fn remove(&mut self, transaction: Transaction) {
        if self.members.remove(&transaction) {
            self.by_deadline
                .retain(|entry| entry.transaction != transaction);
        }
    }

    fn pop_due(&mut self, target: i64) -> Option<Transaction> {
        if self.by_deadline.last()?.deadline > target {
            return None;
        }
        let transaction = self.by_deadline.pop()?.transaction;
        self.members.remove(&transaction);
        Some(transaction)
    }
}

#[derive(Default)]
struct TimedTransactions(RefCell<Pending>);

#[unsafe(no_mangle)]
extern "C" fn gr8_timed_transactions_new() -> *mut TimedTransactions {
    Box::into_raw(Box::new(TimedTransactions::default()))
}

/// # Safety
/// Consume the one owner after disconnecting dispatch and retiring transactions.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_timed_transactions_free(queue: *mut TimedTransactions) {
    // SAFETY: The compositor transfers the unique allocation created by new.
    drop(unsafe { Box::from_raw(queue) });
}

/// # Safety
/// The compositor lends its live registry on its owning thread. The transaction
/// stays alive until it is withdrawn or enters the native release effect.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_timed_transactions_add(
    queue: &TimedTransactions,
    transaction: Transaction,
    deadline: i64,
) {
    queue.0.borrow_mut().add(transaction, deadline);
}

/// # Safety
/// The compositor lends its live registry. Withdrawal compares only identities.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_timed_transactions_remove(
    queue: &TimedTransactions,
    transaction: Transaction,
) {
    queue.0.borrow_mut().remove(transaction);
}

/// # Safety
/// The compositor lends its live registry. The transaction is an identity key.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_timed_transactions_contains(
    queue: &TimedTransactions,
    transaction: Transaction,
) -> c_int {
    c_int::from(queue.0.borrow().members.contains(&transaction))
}

/// # Safety
/// The caller pins the compositor throughout dispatch. The release effect
/// accepts a detached transaction and can destroy it or reenter the registry.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_timed_transactions_release(
    queue: &TimedTransactions,
    target: i64,
    release: Release,
) -> c_int {
    let mut released = false;
    loop {
        let transaction = queue.0.borrow_mut().pop_due(target);
        let Some(transaction) = transaction else {
            return c_int::from(released);
        };
        // SAFETY: Withdrawal guarantees a live transaction until this call.
        // No registry borrow or transaction dereference survives the effect.
        unsafe { release(transaction) };
        released = true;
    }
}
