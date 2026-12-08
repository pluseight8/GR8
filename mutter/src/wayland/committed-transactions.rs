// SPDX-License-Identifier: GPL-2.0-or-later

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::ffi::{c_int, c_void};
use std::ptr::{NonNull, from_mut};

type Transaction = NonNull<c_void>;
type Retire = unsafe extern "C" fn(*mut c_void);
type Blocked = unsafe extern "C" fn(*mut c_void) -> c_int;
type Apply = unsafe extern "C" fn(*mut c_void, *mut c_void);

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Candidate {
    sequence: u64,
    transaction: Transaction,
}

struct Links {
    previous: Option<Transaction>,
    next: Option<Transaction>,
    sequence: u64,
    applying: bool,
}

#[derive(Default)]
struct Pending {
    links: HashMap<Transaction, Links>,
    first: Option<Transaction>,
    last: Option<Transaction>,
    sequence: u64,
    draining: bool,
}

impl Pending {
    fn add(&mut self, transaction: Transaction) {
        if self.links.contains_key(&transaction) {
            return;
        }

        self.sequence = self.sequence.wrapping_add(1);
        self.links.insert(
            transaction,
            Links {
                previous: self.last,
                next: None,
                sequence: self.sequence,
                applying: false,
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
        let Some(Links { previous, next, .. }) = self.links.remove(&transaction) else {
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

    fn candidate(&self, transaction: Transaction) -> Option<Candidate> {
        let link = self.links.get(&transaction)?;
        (!link.applying).then_some(Candidate {
            sequence: link.sequence,
            transaction,
        })
    }

    fn current(&self, candidate: Candidate) -> bool {
        self.links
            .get(&candidate.transaction)
            .is_some_and(|link| link.sequence == candidate.sequence)
    }

    fn begin_apply(&mut self, candidate: Candidate) -> bool {
        let Some(link) = self.links.get_mut(&candidate.transaction) else {
            return false;
        };
        if link.sequence != candidate.sequence || link.applying {
            return false;
        }
        link.applying = true;
        true
    }

    fn finish_apply(&mut self, candidate: Candidate) {
        if let Some(link) = self.links.get_mut(&candidate.transaction)
            && link.sequence == candidate.sequence
        {
            link.applying = false;
        }
    }
}

/// Main-thread registry of committed native transactions in commit order.
#[derive(Default)]
pub(crate) struct CommittedTransactions(RefCell<Pending>);

struct Candidates<'a> {
    owner: &'a CommittedTransactions,
    pending: BTreeSet<Candidate>,
}

impl Candidates<'_> {
    fn add(&mut self, transaction: Transaction) {
        if let Some(candidate) = self.owner.0.borrow().candidate(transaction) {
            self.pending.insert(candidate);
        }
    }
}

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
pub(super) unsafe extern "C" fn gr8_committed_transactions_remove(
    owner: &CommittedTransactions,
    transaction: Transaction,
) -> c_int {
    c_int::from(owner.0.borrow_mut().remove(transaction))
}

/// # Safety
/// The caller lends a live registry. This may be queried during shutdown.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_committed_transactions_can_dispatch(
    owner: &CommittedTransactions,
) -> c_int {
    c_int::from(!owner.0.borrow().draining)
}

/// # Safety
/// Only the synchronous native apply effect can borrow this candidate batch.
/// The transaction is the borrowed successor returned by a live surface queue.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_committed_transactions_add_successor(
    candidates: &mut Candidates<'_>,
    transaction: Transaction,
) {
    candidates.add(transaction);
}

/// # Safety
/// The compositor pins its registry throughout dispatch. The callbacks accept
/// live transactions and may synchronously reenter or retire registrations.
/// The apply callback may add successors until it returns.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_committed_transactions_dispatch(
    owner: &CommittedTransactions,
    transaction: Transaction,
    blocked: Blocked,
    apply: Apply,
) {
    if owner.0.borrow().draining {
        return;
    }

    let mut candidates = Candidates {
        owner,
        pending: BTreeSet::new(),
    };
    candidates.add(transaction);
    while let Some(candidate) = candidates.pending.pop_first() {
        if !owner.0.borrow_mut().begin_apply(candidate) {
            continue;
        }

        let transaction = candidate.transaction.as_ptr();
        // SAFETY: The exact registration is live and excluded from nested
        // dispatch. No registry borrow survives the readiness effect.
        let is_blocked = unsafe { blocked(transaction) } != 0;
        let is_current = owner.0.borrow().current(candidate);
        if !is_blocked && is_current {
            // SAFETY: Readiness did not retire this generation. The native
            // effect has exclusive temporary access to the candidate batch.
            unsafe { apply(transaction, from_mut(&mut candidates).cast()) };
        }
        owner.0.borrow_mut().finish_apply(candidate);
    }
}

/// # Safety
/// The owner stays live throughout shutdown. The callback retires each detached
/// transaction and may withdraw other transactions or reenter the registry.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_committed_transactions_drain(
    owner: &CommittedTransactions,
    retire: Retire,
) {
    owner.0.borrow_mut().draining = true;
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
