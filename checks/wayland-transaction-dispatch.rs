// SPDX-License-Identifier: GPL-2.0-or-later

//! Directed checks against the actual committed transaction dispatcher.

#[path = "../mutter/src/wayland/committed-transactions.rs"]
mod committed_transactions;

use std::cell::{Cell, RefCell};
use std::ffi::{c_int, c_void};
use std::ptr;

type Handle = *mut c_void;

// SAFETY: These declarations match the private C ABI of the module above.
unsafe extern "C" {
    fn gr8_committed_transactions_new() -> Handle;
    fn gr8_committed_transactions_add(owner: Handle, transaction: Handle);
    fn gr8_committed_transactions_remove(owner: Handle, transaction: Handle) -> c_int;
    fn gr8_committed_transactions_drain(owner: Handle, retire: unsafe extern "C" fn(Handle));
    fn gr8_committed_transactions_free(owner: Handle);
    fn gr8_committed_transactions_dispatch(
        owner: Handle,
        transaction: Handle,
        blocked: unsafe extern "C" fn(Handle) -> c_int,
        apply: unsafe extern "C" fn(Handle, Handle),
    );
    fn gr8_committed_transactions_add_successor(candidates: Handle, transaction: Handle);
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Event {
    Check(u32),
    Apply(u32),
}

struct Slot {
    model: Cell<*const Model>,
    index: usize,
    identity: Cell<Option<u32>>,
    blocked: Cell<bool>,
}

type ReadyHook = fn(&Model, usize);
type ApplyHook = fn(&Model, usize, Handle);

struct Model {
    owner: Handle,
    slots: [Slot; 4],
    trace: RefCell<Vec<Event>>,
    ready_hook: Cell<Option<ReadyHook>>,
    apply_hook: Cell<Option<ApplyHook>>,
    offer_replacement: bool,
}

impl Model {
    fn new(offer_replacement: bool) -> Box<Self> {
        let model = Box::new(Self {
            // SAFETY: The model is the sole owner until Drop.
            owner: unsafe { gr8_committed_transactions_new() },
            slots: std::array::from_fn(|index| Slot {
                model: Cell::new(ptr::null()),
                index,
                identity: Cell::new(None),
                blocked: Cell::new(false),
            }),
            trace: RefCell::new(Vec::new()),
            ready_hook: Cell::new(None),
            apply_hook: Cell::new(None),
            offer_replacement,
        });
        for slot in &model.slots {
            slot.model.set(ptr::from_ref(model.as_ref()));
        }
        model
    }

    fn handle(&self, index: usize) -> Handle {
        ptr::from_ref(&self.slots[index]).cast_mut().cast()
    }

    fn register(&self, index: usize, identity: u32) {
        assert_eq!(self.slots[index].identity.replace(Some(identity)), None);
        // SAFETY: Both allocations outlive the registration.
        unsafe { gr8_committed_transactions_add(self.owner, self.handle(index)) };
    }

    fn retire(&self, index: usize) {
        assert!(self.slots[index].identity.take().is_some());
        // SAFETY: The live owner contains this exact registration.
        let removed = unsafe { gr8_committed_transactions_remove(self.owner, self.handle(index)) };
        assert_eq!(removed, 1);
    }

    fn run(&self, index: usize) {
        // SAFETY: The callbacks and the stable boxed slots stay live during dispatch.
        unsafe {
            gr8_committed_transactions_dispatch(self.owner, self.handle(index), blocked, apply);
        }
    }

    fn offer(&self, candidates: Handle, index: usize) {
        // SAFETY: This method only receives the synchronous apply callback's list.
        unsafe { gr8_committed_transactions_add_successor(candidates, self.handle(index)) };
    }

    fn check(&self, expected: &[Event]) {
        assert_eq!(self.trace.borrow().as_slice(), expected);
        self.trace.borrow_mut().clear();
    }
}

impl Drop for Model {
    fn drop(&mut self) {
        for index in 0..self.slots.len() {
            if self.slots[index].identity.get().is_some() {
                self.retire(index);
            }
        }
        // SAFETY: This is the one model-owned registration table.
        unsafe { gr8_committed_transactions_free(self.owner) };
    }
}

unsafe extern "C" fn blocked(transaction: Handle) -> c_int {
    // SAFETY: The only offered identities point to stable Slot allocations.
    let slot = unsafe { &*transaction.cast::<Slot>() };
    // SAFETY: The owning boxed model remains live through this call.
    let model = unsafe { &*slot.model.get() };
    let identity = slot.identity.get().expect("checked a retired registration");
    model.trace.borrow_mut().push(Event::Check(identity));
    if let Some(hook) = model.ready_hook.get() {
        hook(model, slot.index);
    }
    c_int::from(slot.blocked.get())
}

unsafe extern "C" fn apply(transaction: Handle, candidates: Handle) {
    // SAFETY: The only offered identities point to stable Slot allocations.
    let slot = unsafe { &*transaction.cast::<Slot>() };
    // SAFETY: The owning boxed model remains live through this call.
    let model = unsafe { &*slot.model.get() };
    let identity = slot.identity.get().expect("applied a retired registration");
    model.trace.borrow_mut().push(Event::Apply(identity));
    if let Some(hook) = model.apply_hook.get() {
        hook(model, slot.index, candidates);
    }
    if slot.identity.get() == Some(identity) {
        model.retire(slot.index);
    }
}

fn successors_in_order() {
    use Event::{Apply, Check};

    let model = Model::new(false);
    for (index, identity) in [0, 1, 2, 3].into_iter().enumerate() {
        model.register(index, identity);
    }
    model.slots[2].blocked.set(true);
    model.apply_hook.set(Some(|model, index, candidates| {
        if index == 0 {
            for successor in [3, 2, 1, 1] {
                model.offer(candidates, successor);
            }
        }
    }));
    model.run(0);
    model.check(&[
        Check(0),
        Apply(0),
        Check(1),
        Apply(1),
        Check(2),
        Check(3),
        Apply(3),
    ]);
    model.slots[2].blocked.set(false);
    model.run(2);
    model.check(&[Check(2), Apply(2)]);
}

fn reused_successor(offer_replacement: bool) {
    use Event::{Apply, Check};

    let model = Model::new(offer_replacement);
    model.register(0, 0);
    model.register(1, 1);
    model.register(2, 2);
    model
        .apply_hook
        .set(Some(|model, index, candidates| match index {
            0 => {
                model.offer(candidates, 2);
                model.offer(candidates, 1);
            }
            1 => {
                model.retire(2);
                model.register(2, 20);
                if model.offer_replacement {
                    model.offer(candidates, 2);
                }
            }
            _ => {}
        }));
    model.run(0);
    if offer_replacement {
        model.check(&[Check(0), Apply(0), Check(1), Apply(1), Check(20), Apply(20)]);
    } else {
        model.check(&[Check(0), Apply(0), Check(1), Apply(1)]);
        model.run(2);
        model.check(&[Check(20), Apply(20)]);
    }
}

fn nested_apply() {
    use Event::{Apply, Check};

    let model = Model::new(false);
    model.register(0, 0);
    model.register(1, 1);
    model.apply_hook.set(Some(|model, index, _| {
        if index == 0 {
            model.apply_hook.set(None);
            model.run(0);
            model.run(1);
            model.retire(0);
            model.register(0, 10);
        }
    }));
    model.run(0);
    model.check(&[Check(0), Apply(0), Check(1), Apply(1)]);
    model.run(0);
    model.check(&[Check(10), Apply(10)]);
}

fn replaced_during_readiness() {
    use Event::{Apply, Check};

    let model = Model::new(false);
    model.register(0, 0);
    model.ready_hook.set(Some(|model, index| {
        model.ready_hook.set(None);
        model.retire(index);
        model.register(index, 9);
    }));
    model.run(0);
    model.check(&[Check(0)]);
    model.run(0);
    model.check(&[Check(9), Apply(9)]);
}

unsafe extern "C" fn retire_during_shutdown(transaction: Handle) {
    // SAFETY: The drain only receives registered slots owned by this model.
    let slot = unsafe { &*transaction.cast::<Slot>() };
    // SAFETY: The caller keeps the model live while retiring its registrations.
    let model = unsafe { &*slot.model.get() };
    assert!(slot.identity.take().is_some());
    if slot.index == 0 {
        model.run(1);
    }
}

fn shutdown_suppresses_dispatch() {
    let model = Model::new(false);
    model.register(0, 0);
    model.register(1, 1);
    // SAFETY: The owner and slots remain live through the synchronous drain.
    unsafe { gr8_committed_transactions_drain(model.owner, retire_during_shutdown) };
    model.check(&[]);
}

fn main() {
    successors_in_order();
    reused_successor(false);
    reused_successor(true);
    nested_apply();
    replaced_during_readiness();
    shutdown_suppresses_dispatch();
    println!("Wayland dispatcher preserved successor order and exact registrations during reentry");
}
