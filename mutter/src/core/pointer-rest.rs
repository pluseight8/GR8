// SPDX-License-Identifier: GPL-2.0-or-later
// Port of Mutter 51.1 pointer-rest scheduling from display.c.
// Original copyright and license notices are retained in that file.

use super::{PointerAction, PointerPosition, focus_pointer_rest};
use core::cell::Cell;
use core::ffi::{c_int, c_uint, c_void};
use core::ptr::{NonNull, null_mut};

type Dispatch = unsafe extern "C" fn(*mut c_void) -> c_int;
type Destroy = unsafe extern "C" fn(*mut c_void);
type Remove = unsafe extern "C" fn(c_uint) -> c_int;

#[repr(C)]
struct Services {
    attach: unsafe extern "C" fn(Dispatch, *mut c_void, Destroy) -> c_uint,
    remove: Remove,
    mode: unsafe extern "C" fn() -> c_int,
    unmanaging: unsafe extern "C" fn(*mut c_void) -> c_int,
    position: unsafe extern "C" fn(*mut c_void) -> PointerPosition,
    has_pointer: unsafe extern "C" fn(*mut c_void) -> c_int,
    focus: unsafe extern "C" fn(*mut c_void, *mut c_void),
}

// Inline, compositor-thread state. GSource owns the dispatch payload. Its
// dispatch, replacement and shutdown use the same thread-default context that
// Mtk used to attach it. The display retires the timer before context teardown.
struct PointerRest {
    pending: Cell<*mut Payload>,
    services: &'static Services,
    closed: Cell<bool>,
}

const _: () = {
    assert!(size_of::<PointerRest>() <= size_of::<[usize; 3]>());
    assert!(align_of::<PointerRest>() <= align_of::<[usize; 3]>());
};

// SAFETY: These signatures match the GLib allocator and GObject refcounting APIs.
unsafe extern "C" {
    fn g_malloc(size: usize) -> *mut c_void;
    fn g_free(data: *mut c_void);
    fn g_object_ref(object: *mut c_void) -> *mut c_void;
    fn g_object_unref(object: *mut c_void);
}

struct ObjectRef(NonNull<c_void>);

impl ObjectRef {
    unsafe fn acquire(object: NonNull<c_void>) -> Self {
        // SAFETY: The caller lets us acquire a reference to a live GObject.
        unsafe { g_object_ref(object.as_ptr()) };
        Self(object)
    }
}

impl Drop for ObjectRef {
    #[inline]
    fn drop(&mut self) {
        // SAFETY: This guard owns exactly one GObject reference.
        unsafe { g_object_unref(self.0.as_ptr()) };
    }
}

struct Payload {
    timer: *const PointerRest,
    source_id: Cell<c_uint>,
    display: NonNull<c_void>,
    window: Option<ObjectRef>,
    position: Cell<PointerPosition>,
}

/// SAFETY: The display provides writable, aligned inline storage. The C
/// service table is static and the scheduler uses the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_pointer_rest_init(timer: *mut PointerRest, services: &'static Services) {
    // SAFETY: The caller owns the uninitialized storage.
    unsafe {
        timer.write(PointerRest {
            pending: Cell::new(null_mut()),
            services,
            closed: Cell::new(false),
        });
    }
}

unsafe fn remove_pending(payload: *mut Payload, remove: Remove) {
    // SAFETY: The caller detached this live payload from the timer. A queue
    // call still owns the allocation if it hasn't attached the source yet.
    let id = unsafe { payload.as_ref() }.map_or(0, |payload| payload.source_id.get());
    if id != 0 {
        // SAFETY: The ID belongs to this display's thread-default context.
        unsafe { remove(id) };
    }
}

/// SAFETY: The display pins the initialized timer through source removal,
/// which can invoke the source's destroy notification synchronously.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_pointer_rest_shutdown(timer: *const PointerRest) {
    // SAFETY: Retire the timer before native removal. A destroy notification
    // may reenter while the caller still owns the display.
    let (pending, remove) = unsafe {
        let timer = &*timer;
        timer.closed.set(true);
        (timer.pending.replace(null_mut()), timer.services.remove)
    };
    // SAFETY: The timer no longer names this pending payload.
    unsafe { remove_pending(pending, remove) };
}

/// SAFETY: The display owns the timer and cancels it before tearing down the
/// backend or dropping the owner. The optional target is live on entry.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_pointer_rest_queue(
    timer: *const PointerRest,
    display: NonNull<c_void>,
    window: *mut c_void,
    x: c_int,
    y: c_int,
) {
    // SAFETY: GLib returns writable, suitably aligned storage or aborts.
    let payload = unsafe { g_malloc(size_of::<Payload>()) }.cast::<Payload>();
    // SAFETY: The caller pins a non-null window until we acquire its reference.
    let window = NonNull::new(window).map(|object| unsafe { ObjectRef::acquire(object) });
    // SAFETY: This is unshared, freshly allocated storage.
    unsafe {
        payload.write(Payload {
            timer,
            source_id: Cell::new(0),
            display,
            window,
            position: Cell::new(PointerPosition { x, y }),
        });
    }

    // SAFETY: The caller pins the timer throughout native removal. Claim this
    // allocation first so removal can synchronously queue its replacement.
    let reservation = unsafe {
        let timer = &*timer;
        (!timer.closed.get()).then(|| (timer.pending.replace(payload), timer.services))
    };
    let Some((previous, services)) = reservation else {
        // SAFETY: A closed timer never transfers this allocation to a source.
        unsafe { destroy(payload.cast()) };
        return;
    };
    // SAFETY: The timer no longer names this previous payload.
    unsafe { remove_pending(previous, services.remove) };

    // SAFETY: The caller still owns the live timer, which native removal may
    // have canceled or replaced. Keep no inline borrow across attachment.
    let current = unsafe { &*timer }.pending.get();
    if current == payload {
        // SAFETY: Transfer ownership to the GSource. The compositor thread
        // cannot dispatch it until attachment returns and its ID is written.
        unsafe {
            let id = (services.attach)(dispatch, payload.cast(), destroy);
            (*payload).source_id.set(id);
        }
    } else {
        // SAFETY: This superseded allocation was never attached to a GSource.
        unsafe { destroy(payload.cast()) };
    }
}

unsafe extern "C" fn destroy(data: *mut c_void) {
    // SAFETY: GSource transfers its allocated payload exactly once.
    unsafe {
        data.cast::<Payload>().drop_in_place();
        g_free(data);
    }
}

unsafe extern "C" fn dispatch(data: *mut c_void) -> c_int {
    let payload = data.cast::<Payload>();
    // SAFETY: GSource keeps callback data alive throughout dispatch, even if
    // the callback destroys the source. Copy fields before native effects.
    let (timer, display, window, previous) = unsafe {
        let payload = &*payload;
        (
            payload.timer,
            payload.display,
            payload
                .window
                .as_ref()
                .map_or(core::ptr::null_mut(), |window| window.0.as_ptr()),
            payload.position.get(),
        )
    };
    // SAFETY: The display cancels the source before finalizing. Hold it
    // through all native queries and focus, which may close the display.
    let _display = unsafe { ObjectRef::acquire(display) };
    // SAFETY: The guard pins the initialized storage. The table is static.
    let services = unsafe { &*timer }.services;

    // SAFETY: The payload pins the optional window and the guard pins the
    // display. No Rust borrow of either storage crosses a callback.
    let decision = unsafe {
        focus_pointer_rest(
            (services.mode)(),
            !window.is_null() && (services.unmanaging)(window) != 0,
            previous,
            || (services.position)(display.as_ptr()),
            || window.is_null() || (services.has_pointer)(window) != 0,
        )
    };
    match decision.action {
        PointerAction::WaitForRest => {
            // SAFETY: GSource still owns the callback data until return.
            unsafe { &*payload }.position.set(decision.position);
            return 1;
        }
        // SAFETY: Both the display and optional target remain pinned.
        PointerAction::Focus => unsafe { (services.focus)(display.as_ptr(), window) },
        PointerAction::None => (),
        _ => unreachable!(),
    }

    // SAFETY: The display is still pinned. Do not clear a source installed by
    // a nested focus effect or touch another source's callback data.
    let timer = unsafe { &*timer };
    if timer.pending.get() == payload {
        timer.pending.set(null_mut());
    }
    0
}
