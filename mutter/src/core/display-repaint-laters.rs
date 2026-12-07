// SPDX-License-Identifier: GPL-2.0-or-later

use core::cell::Cell;
use core::ffi::{c_int, c_uint, c_void};
use core::mem::{align_of, size_of};
use core::num::NonZeroU32;

#[repr(C)]
#[derive(Clone, Copy)]
enum Phase {
    WorkArea,
    Fullscreen,
}

/// Owns the pre-redraw registrations of one display on the compositor thread.
/// The real MetaLaters owns scheduling and callback lifetimes.
#[derive(Default)]
struct RepaintLaters {
    pending: [Cell<Option<NonZeroU32>>; 2],
}

const _: () = {
    assert!(size_of::<RepaintLaters>() == size_of::<[c_uint; 2]>());
    assert!(align_of::<RepaintLaters>() == align_of::<[c_uint; 2]>());
};

impl RepaintLaters {
    fn take(&self, phase: Phase) -> Option<NonZeroU32> {
        self.pending[phase as usize].take()
    }

    fn is_empty(&self) -> bool {
        self.pending.iter().all(|slot| slot.get().is_none())
    }
}

// SAFETY: The caller pins the live state on the compositor thread. Scheduling
// marks the stage for redraw without dispatching callbacks synchronously.
unsafe fn queue(
    state: *const RepaintLaters,
    phase: Phase,
    schedule: impl FnOnce() -> c_uint,
) -> bool {
    let index = phase as usize;
    // SAFETY: The caller pins state. End the borrow before the native call.
    if unsafe { &*state }.pending[index].get().is_some() {
        return false;
    }
    let id = NonZeroU32::new(schedule());
    // SAFETY: The caller still pins state after registration returns.
    unsafe { &*state }.pending[index].set(id);
    true
}

// SAFETY: The caller pins the live state on the compositor thread. The two
// native registrations have no destroy notifier and removal cannot dispatch.
unsafe fn cancel(state: *const RepaintLaters, mut remove: impl FnMut(c_uint)) {
    // SAFETY: Detach both identities while state is live, before native effects.
    let pending = unsafe {
        [
            (&*state).take(Phase::WorkArea),
            (&*state).take(Phase::Fullscreen),
        ]
    };
    for id in pending.into_iter().flatten() {
        remove(id.get());
    }
}

type Schedule = unsafe extern "C" fn(*mut c_void) -> c_uint;
type Remove = unsafe extern "C" fn(*mut c_void, c_uint);

/// SAFETY: GObject initialization provides uniquely writable aligned storage.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_display_repaint_laters_init(state: *mut RepaintLaters) {
    // SAFETY: The caller provides uninitialized private storage for the display.
    unsafe { state.write(RepaintLaters::default()) };
}

/// SAFETY: GObject finalization uniquely owns state after native sources end.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_display_repaint_laters_finalize(state: *mut RepaintLaters) {
    // SAFETY: Finalization follows close or an unopened display lifetime.
    unsafe {
        debug_assert!((*state).is_empty());
        state.drop_in_place();
    }
}

/// SAFETY: C pins initialized state and its live display on the compositor
/// thread, supplies a valid phase and schedules without synchronous dispatch.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_display_repaint_laters_queue(
    state: *const RepaintLaters,
    phase: Phase,
    display: *mut c_void,
    schedule: Schedule,
) -> c_int {
    // SAFETY: The caller pins state and guarantees callback-free registration.
    c_int::from(unsafe { queue(state, phase, || schedule(display)) })
}

/// SAFETY: The native dispatcher holds initialized state for the requested
/// phase on its owning thread. Only that phase can be cleared before publication.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_display_repaint_laters_consume(state: *const RepaintLaters, phase: Phase) {
    // SAFETY: The caller pins state; no borrow crosses callback execution.
    unsafe { &*state }.take(phase);
}

/// SAFETY: C pins initialized state and the live MetaLaters object during
/// teardown, and neither registration has a native destroy notification.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_display_repaint_laters_cancel(
    state: *const RepaintLaters,
    laters: *mut c_void,
    remove: Remove,
) {
    // SAFETY: The detached IDs can be removed from this MetaLaters without reentry.
    unsafe { cancel(state, |id| remove(laters, id)) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn consumes_before_publication_and_keeps_a_reentrant_registration() {
        let state = RepaintLaters::default();
        let mut next = 11;
        let mut schedule = || {
            let id = next;
            next += 1;
            id
        };

        let mut removed = [0; 2];
        let mut count = 0;
        // SAFETY: The test pins the state and the closures only record effects.
        unsafe {
            queue(&state, Phase::WorkArea, &mut schedule);
            queue(&state, Phase::WorkArea, || {
                panic!("work-area already queued")
            });
            queue(&state, Phase::Fullscreen, &mut schedule);
            assert!(state.take(Phase::WorkArea).is_some());

            // A workareas-changed subscriber queues its own repaint before the
            // MetaLaters frame dispatcher removes the preceding registration.
            queue(&state, Phase::WorkArea, &mut schedule);
            cancel(&state, |id| {
                removed[count] = id;
                count += 1;
            });
        }
        assert_eq!(count, 2);
        assert_eq!(removed, [13, 12]);
        assert!(state.is_empty());
    }

    #[test]
    fn zero_ids_and_duplicate_shutdown_leave_no_registered_source() {
        let state = RepaintLaters::default();
        // SAFETY: The test pins the state and the closures cannot reenter.
        unsafe {
            queue(&state, Phase::Fullscreen, || 0);
            assert!(state.take(Phase::Fullscreen).is_none());
            assert!(state.take(Phase::WorkArea).is_none());
            queue(&state, Phase::Fullscreen, || 3);
            assert_eq!(state.take(Phase::Fullscreen).map(NonZeroU32::get), Some(3));
            cancel(&state, |_| panic!("already consumed"));
            cancel(&state, |_| panic!("prior shutdown left no source"));
        }
    }
}
