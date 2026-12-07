// SPDX-License-Identifier: GPL-2.0-or-later

extern crate alloc;

use self::alloc::{boxed::Box, collections::VecDeque};
use core::ffi::{c_int, c_uint, c_ulong, c_void};
use core::slice;

type Object = *mut c_void;
type Timer = unsafe extern "C" fn(Object);

#[repr(C)]
enum Signal {
    CandidateUnmanaged,
    ActiveUnmanaged,
    FocusChanged,
}

#[repr(C)]
struct Services {
    watch: unsafe extern "C" fn(Object, Signal, *const c_void, Object) -> c_ulong,
    disconnect: unsafe extern "C" fn(Object, c_ulong),
    schedule: unsafe extern "C" fn(Timer, Object) -> c_uint,
    remove: unsafe extern "C" fn(c_uint) -> c_int,
    retain: unsafe extern "C" fn(Object) -> Object,
    release: unsafe extern "C" fn(Object),
    focus: unsafe extern "C" fn(Object, u32),
}

#[repr(C)]
struct Candidate {
    window: Object,
    x11: c_int,
    input: c_int,
}

struct Pending {
    window: Object,
    unmanaged: c_ulong,
}

struct Active {
    window: Object,
    unmanaged: c_ulong,
    focus_changed: c_ulong,
    timeout: c_uint,
}

/// The registrations collectively own the allocation until cancelled or
/// exhausted. Windows and display are borrowed from the compositor through
/// their synchronous unmanage/focus notifications.
struct Chain {
    services: &'static Services,
    display: Object,
    timestamp: u32,
    pending: VecDeque<Pending>,
    active: Option<Active>,
}

// SAFETY: The live native watcher has no destroy callback. Disconnecting it
// cannot reenter the chain, including when disconnecting inside its own signal.
unsafe fn disconnect(services: &Services, object: Object, handler: c_ulong) {
    if handler != 0 {
        // SAFETY: The watcher belongs to this live object.
        unsafe { (services.disconnect)(object, handler) };
    }
}

// SAFETY: The caller owns the source on the compositor context. It has no
// destroy callback and removal cannot dispatch the source.
unsafe fn remove(services: &Services, source: c_uint) {
    if source != 0 {
        // SAFETY: This source has been detached from the active attempt.
        unsafe { (services.remove)(source) };
    }
}

// SAFETY: `chain` is live on the owning thread. Connections and source
// registration do not synchronously dispatch their callbacks.
unsafe fn arm_next(chain: *mut Chain) -> bool {
    // SAFETY: The short borrow ends before native hooks can run.
    let Some(next) = (unsafe { &mut *chain }).pending.pop_front() else {
        return false;
    };
    // SAFETY: Only copy native identities and the static service table.
    let (services, display) = unsafe { ((*chain).services, (*chain).display) };
    let data = chain.cast();
    // SAFETY: The native callbacks use the swapped signal ABI, stay on this
    // thread, and access the chain only while their registrations are live.
    let active = unsafe {
        disconnect(services, next.window, next.unmanaged);
        Active {
            window: next.window,
            unmanaged: (services.watch)(
                next.window,
                Signal::ActiveUnmanaged,
                current_unmanaged as *const c_void,
                data,
            ),
            focus_changed: (services.watch)(
                display,
                Signal::FocusChanged,
                focus_changed as *const c_void,
                data,
            ),
            timeout: (services.schedule)(timeout, data),
        }
    };
    // SAFETY: Installing these services did not dispatch any callbacks.
    unsafe { (*chain).active = Some(active) };
    true
}

unsafe extern "C" fn candidate_unmanaged(data: Object, window: Object) {
    // SAFETY: The corresponding registered unmanaged handler owns this chain's
    // lifetime. Remove only the candidate and end the borrow before disarming.
    let chain = unsafe { &mut *data.cast::<Chain>() };
    let Some(index) = chain
        .pending
        .iter()
        .position(|entry| entry.window == window)
    else {
        return;
    };
    let candidate = chain.pending.remove(index).expect("located candidate");
    let services = chain.services;
    // SAFETY: The unmanaged signal keeps its window live during disconnection.
    unsafe { disconnect(services, window, candidate.unmanaged) };
}

unsafe extern "C" fn current_unmanaged(data: Object, _window: Object) {
    // SAFETY: Only the current unmanaged registration can advance the chain.
    unsafe { finish_attempt(data.cast(), false) };
}

unsafe extern "C" fn timeout(data: Object) {
    // SAFETY: This once-source is the active timer and removes itself on return.
    unsafe { finish_attempt(data.cast(), true) };
}

// SAFETY: The active attempt has triggered on the compositor thread. A fired
// timeout's window is still managed and holds an ordinary GObject reference.
unsafe fn finish_attempt(chain: *mut Chain, timed_out: bool) {
    // Move the previous attempt and copy scalars across native effects.
    let (services, display, timestamp, previous) = {
        // SAFETY: The installed callback owns a live chain on this thread.
        let state = unsafe { &mut *chain };
        (
            state.services,
            state.display,
            state.timestamp,
            state.active.take(),
        )
    };
    let Some(previous) = previous else { return };

    // SAFETY: Arm the next attempt while the old two signal handlers remain
    // live. The active timeout, if dispatched, is owned by the native source.
    unsafe {
        if timed_out {
            (services.retain)(previous.window);
        }
        let has_next = arm_next(chain);
        disconnect(services, previous.window, previous.unmanaged);
        disconnect(services, display, previous.focus_changed);
        if !timed_out {
            remove(services, previous.timeout);
        }
        if !has_next {
            drop(Box::from_raw(chain));
        }
        if timed_out {
            // Native focus can synchronously publish a new target and free the
            // replacement chain. Do not access it after this call.
            (services.focus)(previous.window, timestamp);
            (services.release)(previous.window);
        }
    }
}

unsafe extern "C" fn focus_changed(data: Object, _property: Object, _display: Object) {
    // SAFETY: The live display notification consumes the chain. Disconnecting
    // the closure and timer has no destroy notifier that could reenter it.
    let mut chain = unsafe { Box::from_raw(data.cast::<Chain>()) };
    let services = chain.services;
    let active = chain.active.take().expect("focus notification is armed");
    // SAFETY: Objects are live until these connections end. Take the remaining
    // entries before removal so no closure retains a pointer after this call.
    unsafe {
        disconnect(services, active.window, active.unmanaged);
        disconnect(services, chain.display, active.focus_changed);
        for candidate in chain.pending.drain(..) {
            disconnect(services, candidate.window, candidate.unmanaged);
        }
        remove(services, active.timeout);
    }
}

/// SAFETY: The display and candidate windows are live on their compositor
/// thread. The candidate array is borrowed for this call. The native services
/// are static, and their registrations do not dispatch synchronously.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_x11_delayed_focus_start(
    display: Object,
    excluded: Object,
    candidates: *const Candidate,
    count: usize,
    timestamp: u32,
    services: &'static Services,
) {
    if count == 0 {
        return;
    }
    let chain = Box::into_raw(Box::new(Chain {
        services,
        display,
        timestamp,
        pending: VecDeque::new(),
        active: None,
    }));

    // SAFETY: C supplies stable reads of initialized candidates in preference
    // order, and all windows remain live as their unmanaged hooks are installed.
    for candidate in unsafe { slice::from_raw_parts(candidates, count) } {
        if candidate.window == excluded {
            continue;
        }
        // SAFETY: Native registration cannot call back before adding this entry.
        let unmanaged = unsafe {
            (services.watch)(
                candidate.window,
                Signal::CandidateUnmanaged,
                candidate_unmanaged as *const c_void,
                chain.cast(),
            )
        };
        // SAFETY: The registration holds the raw pointer without borrowing it.
        (unsafe { &mut *chain }).pending.push_back(Pending {
            window: candidate.window,
            unmanaged,
        });
        if candidate.x11 == 0 || candidate.input != 0 {
            break;
        }
    }

    // SAFETY: If no first candidate was installed, no native hook retains it.
    unsafe {
        if !arm_next(chain) {
            drop(Box::from_raw(chain));
        }
    }
}

#[cfg(test)]
mod tests {
    extern crate std;

    use self::std::vec::Vec;
    use super::*;
    use core::{
        cell::{Cell, RefCell},
        ptr,
    };

    #[derive(Debug, PartialEq, Eq)]
    enum Event {
        Watch(usize, c_ulong),
        Disconnect(usize, c_ulong),
        Schedule(u32),
        Remove(u32),
        Focus(usize, u32),
    }

    std::thread_local! {
        static EVENTS: RefCell<Vec<Event>> = const { RefCell::new(Vec::new()) };
        static NEXT: Cell<c_ulong> = const { Cell::new(0) };
        static CHAIN: Cell<*mut Chain> = const { Cell::new(ptr::null_mut()) };
        static PUBLISH_FOCUS: Cell<bool> = const { Cell::new(false) };
    }

    fn account(event: Event) {
        EVENTS.with_borrow_mut(|events| events.push(event));
    }

    fn next() -> c_ulong {
        let id = NEXT.get() + 1;
        NEXT.set(id);
        id
    }

    fn object(id: usize) -> Object {
        ptr::without_provenance_mut(id)
    }

    unsafe extern "C" fn watch(
        object: Object,
        _: Signal,
        _: *const c_void,
        data: Object,
    ) -> c_ulong {
        CHAIN.set(data.cast());
        let id = next();
        account(Event::Watch(object.addr(), id));
        id
    }

    unsafe extern "C" fn disconnect(object: Object, id: c_ulong) {
        account(Event::Disconnect(object.addr(), id));
    }

    unsafe extern "C" fn schedule(_: Timer, _: Object) -> c_uint {
        let id = next() as c_uint;
        account(Event::Schedule(id));
        id
    }

    unsafe extern "C" fn remove(id: c_uint) -> c_int {
        account(Event::Remove(id));
        1
    }

    unsafe extern "C" fn retain(object: Object) -> Object {
        object
    }

    unsafe extern "C" fn release(_: Object) {}

    unsafe extern "C" fn focus(window: Object, timestamp: u32) {
        account(Event::Focus(window.addr(), timestamp));
        if PUBLISH_FOCUS.replace(false) {
            // SAFETY: In this case timeout has installed a replacement with a
            // live display notification handler before sending native focus.
            unsafe { focus_changed(CHAIN.get().cast(), ptr::null_mut(), object(1)) };
        }
    }

    static OPS: Services = Services {
        watch,
        disconnect,
        schedule,
        remove,
        retain,
        release,
        focus,
    };

    fn start() -> *mut Chain {
        let candidates = [7, 8, 9].map(|id| Candidate {
            window: object(id),
            x11: 1,
            input: c_int::from(id == 9),
        });
        // SAFETY: The callbacks treat all window/display pointers as opaque
        // identities and the candidate array is borrowed for this call only.
        unsafe {
            gr8_x11_delayed_focus_start(
                object(1),
                ptr::null_mut(),
                candidates.as_ptr(),
                candidates.len(),
                91,
                &OPS,
            );
        }
        CHAIN.get()
    }

    #[test]
    fn timeout_arms_successor_before_disarm_and_nested_focus_cancels_the_chain() {
        let chain = start();
        PUBLISH_FOCUS.set(true);
        // SAFETY: The active timer is installed in start(). Its native focus
        // effect invokes the replacement's live notification callback.
        unsafe { timeout(chain.cast()) };

        let events = EVENTS.take();
        assert_eq!(
            events[7..],
            [
                Event::Disconnect(8, 2),
                Event::Watch(8, 7),
                Event::Watch(1, 8),
                Event::Schedule(9),
                Event::Disconnect(7, 4),
                Event::Disconnect(1, 5),
                Event::Focus(7, 91),
                Event::Disconnect(8, 7),
                Event::Disconnect(1, 8),
                Event::Disconnect(9, 3),
                Event::Remove(9),
            ]
        );
    }

    #[test]
    fn unmanage_advances_past_removed_candidates_without_focusing_destroyed_window() {
        let chain = start();
        // SAFETY: Each callback represents a matching installed registration.
        // The last timer consumes the only remaining active attempt.
        unsafe {
            candidate_unmanaged(chain.cast(), object(8));
            current_unmanaged(chain.cast(), object(7));
            timeout(chain.cast());
        }

        let events = EVENTS.take();
        assert_eq!(
            events[7..],
            [
                Event::Disconnect(8, 2),
                Event::Disconnect(9, 3),
                Event::Watch(9, 7),
                Event::Watch(1, 8),
                Event::Schedule(9),
                Event::Disconnect(7, 4),
                Event::Disconnect(1, 5),
                Event::Remove(6),
                Event::Disconnect(9, 7),
                Event::Disconnect(1, 8),
                Event::Focus(9, 91),
            ]
        );
    }
}
