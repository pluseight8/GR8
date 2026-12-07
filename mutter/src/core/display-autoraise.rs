// SPDX-License-Identifier: GPL-2.0-or-later
// Port of the pending autoraise state in Mutter display.c.

use core::cell::Cell;
use core::ffi::{c_int, c_uint, c_void};
use core::mem::{align_of, size_of};
use core::num::NonZeroU32;
use core::ptr::{self, NonNull};

#[derive(Clone, Copy)]
struct Pending {
    id: NonZeroU32,
    target: NonNull<c_void>,
}

/// A timer registration and observed window identity on the compositor thread.
struct AutoraiseState {
    pending: Cell<Option<Pending>>,
}

const _: () = {
    assert!(size_of::<AutoraiseState>() <= size_of::<[usize; 2]>());
    assert!(align_of::<AutoraiseState>() <= align_of::<[usize; 2]>());
};

impl AutoraiseState {
    fn new() -> Self {
        Self {
            pending: Cell::new(None),
        }
    }

    fn matches(&self, target: *mut c_void) -> bool {
        self.pending
            .get()
            .map_or(ptr::null_mut(), |pending| pending.target.as_ptr())
            == target
    }

    fn detach(&self) -> Option<NonZeroU32> {
        self.pending.take().map(|pending| pending.id)
    }

    fn consume(&self, id: c_uint, target: *mut c_void) -> bool {
        if self
            .pending
            .get()
            .is_some_and(|pending| pending.id.get() == id && pending.target.as_ptr() == target)
        {
            self.pending.set(None);
            return true;
        }

        false
    }
}

// SAFETY: The caller pins initialized state on the compositor thread.
// The native source has no destroy notification and removal cannot dispatch it.
unsafe fn cancel(state: *const AutoraiseState, remove: impl FnOnce(c_uint)) {
    // SAFETY: The caller pins state. End the borrow before removing the source.
    let previous = unsafe { &*state }.detach();
    if let Some(id) = previous {
        remove(id.get());
    }
}

// SAFETY: The live target can be observed until unmanage cancels its source.
// Registration attaches to the same compositor context without dispatching it.
unsafe fn replace(
    state: *const AutoraiseState,
    target: NonNull<c_void>,
    schedule: impl FnOnce(NonNull<c_void>) -> c_uint,
    remove: impl FnOnce(c_uint),
) {
    // SAFETY: The state is pinned and native removal does not dispatch callbacks.
    unsafe { cancel(state, remove) };
    let id = NonZeroU32::new(schedule(target));
    // SAFETY: The caller still pins state after both native effects have returned.
    unsafe { &*state }
        .pending
        .set(id.map(|id| Pending { id, target }));
}

type Schedule = unsafe extern "C" fn(NonNull<c_void>) -> c_uint;
type Remove = unsafe extern "C" fn(c_uint) -> c_int;

/// SAFETY: GObject initialization provides uniquely writable aligned storage.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_display_autoraise_init(state: *mut AutoraiseState) {
    // SAFETY: The caller supplies uninitialized storage for this object.
    unsafe { state.write(AutoraiseState::new()) };
}

/// SAFETY: GObject finalization uniquely owns the state and has cancelled the source.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_display_autoraise_finalize(state: *mut AutoraiseState) {
    // SAFETY: No remaining source or native observer can access the storage.
    unsafe { state.drop_in_place() };
}

/// SAFETY: C pins state and the live target throughout synchronous registration.
/// The existing and new sources use the compositor context and no destroy notifier.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_display_autoraise_replace(
    state: *const AutoraiseState,
    target: NonNull<c_void>,
    schedule: Schedule,
    remove: Remove,
) {
    // SAFETY: Scheduling and cancelling are the synchronous native effects described above.
    unsafe {
        replace(
            state,
            target,
            |window| schedule(window),
            |id| {
                remove(id);
            },
        )
    };
}

/// SAFETY: C pins state on the compositor thread and supplies native source removal.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_display_autoraise_cancel(state: *const AutoraiseState, remove: Remove) {
    // SAFETY: The detached ID identified a live registration in the compositor context.
    unsafe {
        cancel(state, |id| {
            remove(id);
        })
    };
}

/// SAFETY: C supplies live state on the compositor thread. The window is an identity only.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_display_autoraise_matches(
    state: *const AutoraiseState,
    target: *mut c_void,
) -> c_int {
    // SAFETY: The Rust borrow ends before returning, without dereferencing the target.
    c_int::from(unsafe { &*state }.matches(target))
}

/// SAFETY: C supplies live state and the currently dispatched source and window identities.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_display_autoraise_consume(
    state: *const AutoraiseState,
    id: c_uint,
    target: *mut c_void,
) -> c_int {
    // SAFETY: Only this source is detached. Its native callback will remove it.
    c_int::from(unsafe { &*state }.consume(id, target))
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::cell::RefCell;

    #[test]
    fn replacement_detaches_before_removing_then_schedules_the_new_target() {
        let state = AutoraiseState::new();
        let mut a = 1u8;
        let mut b = 2u8;
        let a = NonNull::from(&mut a).cast();
        let b = NonNull::from(&mut b).cast();
        let observed = RefCell::new([0; 2]);

        // SAFETY: Both targets and the state live through the synchronous effects.
        unsafe {
            replace(&state, a, |_| 11, |_| panic!("empty state has no source"));
            replace(
                &state,
                b,
                |target| {
                    assert_eq!(target, b);
                    assert!(state.matches(core::ptr::null_mut()));
                    assert_eq!(observed.borrow()[0], 11);
                    observed.borrow_mut()[1] = 12;
                    12
                },
                |old_source| {
                    assert!(state.matches(core::ptr::null_mut()));
                    observed.borrow_mut()[0] = old_source;
                },
            );
        }

        assert_eq!(*observed.borrow(), [11, 12]);
        assert!(!state.matches(a.as_ptr()));
        assert!(state.matches(b.as_ptr()));
        assert!(!state.consume(11, a.as_ptr()));
        assert!(!state.consume(12, a.as_ptr()));
        assert!(state.consume(12, b.as_ptr()));
        assert!(state.matches(core::ptr::null_mut()));
        assert_eq!(state.detach(), None);
    }

    #[test]
    fn consuming_old_source_does_not_cancel_or_clear_its_replacement() {
        let state = AutoraiseState::new();
        let mut target = 1u8;
        let target = NonNull::from(&mut target).cast();

        // SAFETY: The target and state live through these synchronous effects.
        unsafe {
            replace(
                &state,
                target,
                |_| 21,
                |_| panic!("empty state has no source"),
            );
            replace(&state, target, |_| 22, |source| assert_eq!(source, 21));
        }

        assert!(!state.consume(21, target.as_ptr()));
        assert!(state.matches(target.as_ptr()));
        assert_eq!(state.detach().map(NonZeroU32::get), Some(22));
        assert_eq!(state.detach(), None);
    }
}
