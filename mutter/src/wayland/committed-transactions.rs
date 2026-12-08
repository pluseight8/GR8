// SPDX-License-Identifier: GPL-2.0-or-later

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::{c_int, c_void};
use std::ptr::NonNull;

type Transaction = NonNull<c_void>;
type Retire = unsafe extern "C" fn(*mut c_void);

struct Links {
    previous: Option<Transaction>,
    next: Option<Transaction>,
}

#[derive(Default)]
struct Pending {
    links: HashMap<Transaction, Links>,
    first: Option<Transaction>,
    last: Option<Transaction>,
}

impl Pending {
    fn add(&mut self, transaction: Transaction) {
        if self.links.contains_key(&transaction) {
            return;
        }

        self.links.insert(
            transaction,
            Links {
                previous: self.last,
                next: None,
            },
        );
        if let Some(last) = self.last {
            self.links.get_mut(&last).expect("registered tail").next = Some(transaction);
        } else {
            self.first = Some(transaction);
        }
        self.last = Some(transaction);
    }

    fn remove(&mut self, transaction: Transaction) -> bool {
        let Some(Links { previous, next }) = self.links.remove(&transaction) else {
            return false;
        };
        if let Some(previous) = previous {
            self.links
                .get_mut(&previous)
                .expect("registered predecessor")
                .next = next;
        } else {
            self.first = next;
        }
        if let Some(next) = next {
            self.links
                .get_mut(&next)
                .expect("registered successor")
                .previous = previous;
        } else {
            self.last = previous;
        }
        true
    }

    fn take_first(&mut self) -> Option<Transaction> {
        let first = self.first?;
        self.remove(first);
        Some(first)
    }
}

/// Main-thread registry of committed native transactions in commit order.
#[derive(Default)]
pub(crate) struct CommittedTransactions(RefCell<Pending>);

#[unsafe(no_mangle)]
extern "C" fn gr8_committed_transactions_new() -> *mut CommittedTransactions {
    Box::into_raw(Box::new(CommittedTransactions::default()))
}

/// # Safety
/// The live owner and non-null transaction belong to the same compositor.
/// The transaction stays allocated until its native retirement withdraws it.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_committed_transactions_add(
    owner: &CommittedTransactions,
    transaction: Transaction,
) {
    owner.0.borrow_mut().add(transaction);
}

/// # Safety
/// The caller lends a live owner on the compositor thread. The transaction
/// address is used only as an identity key.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_committed_transactions_remove(
    owner: &CommittedTransactions,
    transaction: Transaction,
) -> c_int {
    c_int::from(owner.0.borrow_mut().remove(transaction))
}

/// # Safety
/// The owner stays live throughout shutdown. The callback retires each detached
/// transaction and may withdraw other transactions or reenter the registry.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_committed_transactions_drain(
    owner: &CommittedTransactions,
    retire: Retire,
) {
    loop {
        let transaction = owner.0.borrow_mut().take_first();
        let Some(transaction) = transaction else {
            return;
        };
        // SAFETY: Detachment consumed the exact live registration and released
        // the registry borrow. The callback owns native retirement.
        unsafe { retire(transaction.as_ptr()) };
    }
}

/// # Safety
/// The compositor transfers the unique owner after draining all registrations.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_committed_transactions_free(owner: *mut CommittedTransactions) {
    // SAFETY: This is the box allocated by new and released once by the owner.
    let owner = unsafe { Box::from_raw(owner) };
    debug_assert!(owner.0.borrow().links.is_empty());
}
