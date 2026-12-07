// SPDX-License-Identifier: GPL-2.0-or-later

#[cfg(test)]
extern crate std;

use core::{
    cell::{Cell, RefCell},
    ffi::{c_int, c_uint, c_void},
};
use std::{boxed::Box, rc::Rc, vec::Vec};

type Object = *mut c_void;
type Timeout = unsafe extern "C" fn(Object) -> c_int;

#[repr(C)]
pub(crate) struct PingServices {
    pub(crate) schedule: unsafe extern "C" fn(c_uint, Timeout, Object) -> c_uint,
    pub(crate) remove: unsafe extern "C" fn(c_uint) -> c_int,
    pub(crate) retain: unsafe extern "C" fn(Object) -> Object,
    pub(crate) release: unsafe extern "C" fn(Object),
    pub(crate) finish: unsafe extern "C" fn(Object, c_uint, c_int),
}

#[repr(C)]
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct PingConflict {
    window: Object,
    serial: c_uint,
}

struct Ping {
    owner: *const PendingPings,
    window: Object,
    serial: c_uint,
    source: Cell<c_uint>,
}

/// Registry and timer ownership for a single display on the compositor
/// thread. A pending timer borrows its record. Removal destroys the timer
/// before dropping that borrow, and unmanage removes it before releasing
/// the window. A dispatch holds an independent record reference through
/// notifications so nested removal cannot invalidate its identity.
pub(crate) struct PendingPings {
    display: Object,
    services: &'static PingServices,
    entries: RefCell<Vec<Rc<Ping>>>,
}

impl PendingPings {
    fn conflict(&self, window: Object, serial: c_uint) -> PingConflict {
        self.entries
            .borrow()
            .iter()
            .rev()
            .find(|pending| pending.window == window || pending.serial == serial)
            .map_or_else(PingConflict::default, |pending| PingConflict {
                window: pending.window,
                serial: pending.serial,
            })
    }

    fn take(&self, matches: impl FnMut(&Rc<Ping>) -> bool) -> Option<Rc<Ping>> {
        let mut entries = self.entries.borrow_mut();
        let index = entries.iter().position(matches)?;
        Some(entries.remove(index))
    }
}

impl Ping {
    // SAFETY: The record still owns this source on the compositor thread.
    // Removal cannot invoke the callback and has no destroy notification.
    unsafe fn cancel(&self, services: &PingServices) {
        let source = self.source.replace(0);
        if source != 0 {
            // SAFETY: Its sole active source identity was cleared above.
            unsafe { (services.remove)(source) };
        }
    }
}

/// SAFETY: A registered callback has a live timer and its owner on the
/// compositor thread. The window stays managed until native unmanage cancels
/// its timer. Native retain/release are GObject reference operations.
unsafe extern "C" fn ping_timeout(data: Object) -> c_int {
    // SAFETY: The source borrows this record until it is canceled or returns.
    let pending = unsafe { &*data.cast::<Ping>() };
    let owner = pending.owner;
    let window = pending.window;
    let serial = pending.serial;
    // SAFETY: The registered source's display is still live.
    let (display, services) = unsafe { ((*owner).display, (*owner).services) };
    // SAFETY: The source points to the exact record held in the live owner.
    let Some(dispatch) = (unsafe { &*owner })
        .entries
        .borrow()
        .iter()
        .find(|entry| core::ptr::eq(Rc::as_ptr(entry), data.cast()))
        .cloned()
    else {
        return 0;
    };

    // SAFETY: The current display/window are both live. Retain them across
    // synchronous notifications, which may unmanage the window or close the
    // display. No reference into an entries borrow crosses native code.
    unsafe {
        (services.retain)(display);
        (services.retain)(window);
        (services.finish)(window, serial, 0);
    }

    // The pinned implementation keeps the pending entry visible to nested
    // calls until notifications and the close-dialog action return. If reentry
    // removed it, a subsequent ping for the same window is a different record.
    dispatch.source.set(0);
    // SAFETY: The local display reference still pins the owner.
    unsafe { &*owner }.take(|entry| Rc::ptr_eq(entry, &dispatch));

    // SAFETY: No later operation uses the window, display, or owner.
    unsafe {
        (services.release)(window);
        (services.release)(display);
    }
    0
}

/// SAFETY: GObject initialization provides the live display, and services has
/// static lifetime and uses the compositor thread for all operations.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn gr8_display_pings_new(
    display: Object,
    services: &'static PingServices,
) -> *mut PendingPings {
    Box::into_raw(Box::new(PendingPings {
        display,
        services,
        entries: RefCell::default(),
    }))
}

/// SAFETY: Display finalization owns the allocation; no callbacks can dispatch
/// while the remaining sources are destroyed on the compositor thread.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn gr8_display_pings_free(owner: *mut PendingPings) {
    // SAFETY: The display uniquely frees its owner once.
    let owner = unsafe { Box::from_raw(owner) };
    for pending in owner.entries.into_inner() {
        // SAFETY: Each record still owns its timer. Cancel before dropping it.
        unsafe { pending.cancel(owner.services) };
    }
}

/// SAFETY: The display pins the owner and window on the compositor thread.
/// Scheduling attaches a new source without synchronously running it.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn gr8_display_pings_begin(
    owner: *const PendingPings,
    window: Object,
    serial: c_uint,
    interval: c_uint,
) -> PingConflict {
    // SAFETY: The caller owns a live display. No collection borrow crosses FFI.
    let conflict = unsafe { &*owner }.conflict(window, serial);
    if !conflict.window.is_null() {
        return conflict;
    }

    let pending = Rc::new(Ping {
        owner,
        window,
        serial,
        source: Cell::new(0),
    });
    let data = Rc::as_ptr(&pending).cast_mut().cast();
    // SAFETY: The record remains live until scheduling completes and the
    // source cannot run before the owner has taken the record.
    let source = unsafe { ((*owner).services.schedule)(interval, ping_timeout, data) };
    pending.source.set(source);
    // SAFETY: The display remains pinned after callback-free scheduling.
    unsafe { &*owner }.entries.borrow_mut().push(pending);
    conflict
}

/// SAFETY: The caller pins a live display on the compositor thread. Pending
/// windows are still managed until their registration is removed by unmanage.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn gr8_display_pings_pong(owner: *const PendingPings, serial: c_uint) {
    // SAFETY: The caller pins owner; detach the record before native effects.
    let Some(pending) = (unsafe { &*owner }).take(|entry| entry.serial == serial) else {
        return;
    };
    // SAFETY: The owner and matching window are both live here.
    let services = unsafe { (*owner).services };
    let window = pending.window;
    // SAFETY: This record owns the native source. Pin the window through
    // notifications. No subsequent operation dereferences the owner.
    unsafe {
        (services.retain)(window);
        pending.cancel(services);
        (services.finish)(window, serial, 1);
        (services.release)(window);
    }
}

/// SAFETY: The display pins the owner during unmanage on its compositor
/// thread. Destroying a pending native source cannot dispatch callbacks.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn gr8_display_pings_remove_window(
    owner: *const PendingPings,
    window: Object,
) {
    // SAFETY: The caller pins the owner. Each window has at most one entry.
    if let Some(pending) = unsafe { &*owner }.take(|entry| entry.window == window) {
        // SAFETY: The caller pins the owner, and this record owns its timer.
        unsafe { pending.cancel((*owner).services) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{collections::BTreeMap, ptr};

    #[derive(Default)]
    struct Native {
        next: c_uint,
        timers: BTreeMap<c_uint, (Timeout, Object)>,
        canceled: Vec<c_uint>,
        finished: Vec<(c_uint, c_int)>,
        reenter: Option<*const PendingPings>,
    }

    std::thread_local! {
        static NATIVE: RefCell<Native> = RefCell::new(Native::default());
    }

    unsafe extern "C" fn schedule(_: c_uint, callback: Timeout, data: Object) -> c_uint {
        NATIVE.with_borrow_mut(|native| {
            native.next += 1;
            native.timers.insert(native.next, (callback, data));
            native.next
        })
    }

    unsafe extern "C" fn remove(id: c_uint) -> c_int {
        NATIVE.with_borrow_mut(|native| {
            assert!(native.timers.remove(&id).is_some());
            native.canceled.push(id);
        });
        1
    }

    unsafe extern "C" fn retain(object: Object) -> Object {
        object
    }

    unsafe extern "C" fn release(_: Object) {}

    unsafe extern "C" fn finish(window: Object, serial: c_uint, alive: c_int) {
        let reenter = NATIVE.with_borrow_mut(|native| {
            native.finished.push((serial, alive));
            native.reenter.take()
        });
        if let Some(owner) = reenter {
            // SAFETY: The timed-out native test object and its owner are pinned
            // and the fixture callbacks do not release them.
            unsafe {
                // Publication can still observe the expiring ping.
                let conflict = gr8_display_pings_begin(owner, window, serial + 1, 200);
                assert_eq!(conflict.serial, serial);
                // A nested removal followed by a new registration is also
                // valid. The outer expiry must leave the new source intact.
                gr8_display_pings_remove_window(owner, window);
                assert_eq!(
                    gr8_display_pings_begin(owner, window, serial, 200),
                    PingConflict::default()
                );
            }
        }
    }

    static SERVICES: PingServices = PingServices {
        schedule,
        remove,
        retain,
        release,
        finish,
    };

    #[test]
    fn reentrant_timeout_keeps_a_replacement_with_the_same_serial() {
        let window = ptr::dangling_mut();
        let display = ptr::dangling_mut();
        // SAFETY: The fixture never dereferences native objects. Owner and
        // source callbacks stay on this test thread for their whole lifetime.
        unsafe {
            let owner = gr8_display_pings_new(display, &SERVICES);
            assert_eq!(
                gr8_display_pings_begin(owner, window, u32::MAX - 1, 200),
                PingConflict::default()
            );
            let (timeout, data) = NATIVE.with_borrow_mut(|native| {
                native.reenter = Some(owner);
                native.timers[&1]
            });
            assert_eq!(timeout(data), 0);
            NATIVE.with_borrow(|native| {
                assert_eq!(native.finished, [(u32::MAX - 1, 0)]);
                assert_eq!(native.canceled, [1]);
                assert_eq!(native.timers.len(), 1);
                assert!(native.timers.contains_key(&2));
            });

            gr8_display_pings_pong(owner, u32::MAX - 1);
            gr8_display_pings_pong(owner, u32::MAX - 1);
            gr8_display_pings_free(owner);
            NATIVE.with_borrow(|native| {
                assert_eq!(native.finished, [(u32::MAX - 1, 0), (u32::MAX - 1, 1)]);
                assert_eq!(native.canceled, [1, 2]);
                assert!(native.timers.is_empty());
            });
        }
    }

    #[test]
    fn conflicts_follow_newest_entry_then_window_and_finalize_cancels() {
        let display = ptr::dangling_mut();
        let mut a = 0;
        let mut b = 0;
        let a = ptr::from_mut(&mut a).cast();
        let b = ptr::from_mut(&mut b).cast();
        // SAFETY: This fixture owns both simulated windows, and scheduling and
        // cancellation stay on this test's main thread.
        unsafe {
            let owner = gr8_display_pings_new(display, &SERVICES);
            assert_eq!(
                gr8_display_pings_begin(owner, a, 1, 200),
                PingConflict::default()
            );
            assert_eq!(
                gr8_display_pings_begin(owner, b, 2, 200),
                PingConflict::default()
            );
            assert_eq!(
                gr8_display_pings_begin(owner, a, 2, 200),
                PingConflict {
                    window: b,
                    serial: 2
                }
            );
            assert_eq!(
                gr8_display_pings_begin(owner, b, 1, 200),
                PingConflict {
                    window: b,
                    serial: 2
                }
            );
            gr8_display_pings_free(owner);
            NATIVE.with_borrow(|native| {
                assert_eq!(native.canceled, [1, 2]);
                assert!(native.timers.is_empty());
                assert!(native.finished.is_empty());
            });
        }
    }
}
