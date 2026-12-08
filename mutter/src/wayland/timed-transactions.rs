// SPDX-License-Identifier: GPL-2.0-or-later
// Mutter 51.1's timed queue and the gnome-51 fallback from 180f4ede0e.
// Upstream notices remain in meta-wayland.c.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::ffi::{c_char, c_int, c_uint, c_void};
use std::ptr;

type Transaction = *mut c_void;
type Release = unsafe extern "C" fn(Transaction);
type Object = *mut c_void;
type Source = *mut c_void;
type Dispatch = unsafe extern "C" fn(Object) -> c_int;
type Notify = unsafe extern "C" fn(Object);

const PRIORITY_DEFAULT_IDLE: c_int = 200;

// SAFETY: These signatures match the GLib main context, source and GObject APIs.
unsafe extern "C" {
    fn g_get_monotonic_time() -> i64;
    fn g_object_ref(object: Object) -> Object;
    fn g_object_unref(object: Object);
    fn g_source_set_callback(source: Source, dispatch: Dispatch, data: Object, destroy: Notify);
    fn g_source_set_priority(source: Source, priority: c_int);
    fn g_source_set_static_name(source: Source, name: *const c_char);
    fn g_source_set_ready_time(source: Source, ready_time: i64);
    fn g_source_attach(source: Source, context: Object) -> c_uint;
    fn g_source_destroy(source: Source);
    fn g_source_unref(source: Source);
}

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
struct TimedTransactions {
    pending: RefCell<Pending>,
    timer: Cell<Source>,
}

impl TimedTransactions {
    fn rearm(&self) {
        let timer = self.timer.get();
        if !timer.is_null() {
            let ready = self
                .pending
                .borrow()
                .by_deadline
                .last()
                .map_or(-1, |entry| entry.deadline);
            // SAFETY: This registry retains the attached source on its owning
            // thread. No queue borrow crosses the GLib call.
            unsafe { g_source_set_ready_time(timer, ready) };
        }
    }

    fn detach(&self) {
        let timer = self.timer.replace(ptr::null_mut());
        if !timer.is_null() {
            // SAFETY: The source is no longer visible to queue dispatch. Destroy
            // disconnects it from the context before consuming our reference.
            unsafe {
                g_source_destroy(timer);
                g_source_unref(timer);
            }
        }
    }

    /// # Safety
    /// The caller pins the compositor throughout dispatch. The release effect
    /// accepts a detached transaction and can destroy it or reenter the registry.
    unsafe fn release_due(&self, target: i64, release: Release) -> bool {
        let mut released = false;
        loop {
            let transaction = self.pending.borrow_mut().pop_due(target);
            let Some(transaction) = transaction else {
                self.rearm();
                return released;
            };
            // SAFETY: Withdrawal guarantees a live transaction until this call.
            // No registry borrow or transaction dereference survives the effect.
            unsafe { release(transaction) };
            released = true;
        }
    }
}

#[derive(Clone, Copy)]
struct TimerData {
    queue: *const TimedTransactions,
    compositor: Object,
    release: Release,
}

unsafe extern "C" fn destroy_timer_data(data: Object) {
    // SAFETY: GLib returns the one payload transferred to its callback.
    drop(unsafe { Box::from_raw(data.cast::<TimerData>()) });
}

unsafe extern "C" fn dispatch_timer(data: Object) -> c_int {
    // SAFETY: GLib keeps the payload live during dispatch. A live source belongs
    // to the compositor, which disconnects it before draining transactions.
    unsafe {
        let TimerData {
            queue,
            compositor,
            release,
        } = *data.cast::<TimerData>();
        let compositor = g_object_ref(compositor);
        (&*queue).release_due(g_get_monotonic_time(), release);
        g_object_unref(compositor);
    }
    1
}

/// # Safety
/// GLib dispatches this private source with the callback configured in attach.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_timed_transactions_dispatch(
    _source: Source,
    callback: Option<Dispatch>,
    data: Object,
) -> c_int {
    // SAFETY: GLib pins the callback data for this invocation.
    callback.map_or(0, |dispatch| unsafe { dispatch(data) })
}

#[unsafe(no_mangle)]
extern "C" fn gr8_timed_transactions_new() -> *mut TimedTransactions {
    Box::into_raw(Box::new(TimedTransactions::default()))
}

/// # Safety
/// The compositor transfers one fresh source on its owning thread. The context
/// is live and the compositor will detach the source before finalizing its queue.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_timed_transactions_attach(
    queue: &TimedTransactions,
    source: Source,
    context: Object,
    compositor: Object,
    release: Release,
) {
    let data = Box::new(TimerData {
        queue,
        compositor,
        release,
    });
    debug_assert!(queue.timer.get().is_null());
    // SAFETY: The transferred source is unattached and stores the owned payload
    // until disconnection. The compositor pins itself inside the callback.
    unsafe {
        g_source_set_callback(
            source,
            dispatch_timer,
            Box::into_raw(data).cast(),
            destroy_timer_data,
        );
        g_source_set_static_name(source, c"[mutter] Wayland commit-timing protocol".as_ptr());
        g_source_set_priority(source, PRIORITY_DEFAULT_IDLE);
        queue.timer.set(source);
        queue.rearm();
        g_source_attach(source, context);
    }
}

/// # Safety
/// The compositor lends its live registry on its owning thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_timed_transactions_detach(queue: &TimedTransactions) {
    queue.detach();
}

/// # Safety
/// Consume the one owner after disconnecting dispatch and retiring transactions.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_timed_transactions_free(queue: *mut TimedTransactions) {
    // SAFETY: The compositor transfers the unique allocation created by new.
    let queue = unsafe { Box::from_raw(queue) };
    queue.detach();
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
    queue.pending.borrow_mut().add(transaction, deadline);
    queue.rearm();
}

/// # Safety
/// The compositor lends its live registry. Withdrawal compares only identities.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_timed_transactions_remove(
    queue: &TimedTransactions,
    transaction: Transaction,
) {
    queue.pending.borrow_mut().remove(transaction);
    queue.rearm();
}

/// # Safety
/// The compositor lends its live registry. The transaction is an identity key.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_timed_transactions_contains(
    queue: &TimedTransactions,
    transaction: Transaction,
) -> c_int {
    c_int::from(queue.pending.borrow().members.contains(&transaction))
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
    // SAFETY: The compositor pins its registry through the release effects.
    c_int::from(unsafe { queue.release_due(target, release) })
}
