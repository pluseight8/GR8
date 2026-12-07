// SPDX-License-Identifier: GPL-2.0-or-later

#[cfg(test)]
extern crate std;

use core::{
    cell::Cell,
    ffi::{c_int, c_uint, c_void},
    num::NonZeroU32,
};
use std::rc::Rc;

type Schedule = unsafe extern "C" fn(*mut c_void) -> c_uint;
type Remove = unsafe extern "C" fn(c_uint) -> c_int;

#[derive(Clone, Copy, Default)]
enum Source {
    #[default]
    Idle,
    Waiting(NonZeroU32),
    Retired,
}

#[repr(C)]
pub(crate) enum Completion {
    Acknowledged,
    TimedOut,
    Retired,
}

/// One native MetaSyncCounter's lifetime and resize timeout. The counter
/// owns one Rc and synchronous actor callbacks can hold a detached ref.
/// Retirement invalidates these refs even if a replacement counter reuses
/// the same native address or XID.
#[derive(Default)]
pub(crate) struct PendingRequest {
    source: Cell<Source>,
}

#[unsafe(no_mangle)]
pub(crate) extern "C" fn gr8_x11_sync_request_new() -> *const PendingRequest {
    Rc::into_raw(Rc::default())
}

/// SAFETY: The pointer has at least one live Rc on the compositor thread.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn gr8_x11_sync_request_ref(
    request: *const PendingRequest,
) -> *const PendingRequest {
    // SAFETY: The native counter or another scope holds the allocation.
    unsafe { Rc::increment_strong_count(request) };
    request
}

/// SAFETY: The caller releases one owned ref on its compositor thread.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn gr8_x11_sync_request_unref(request: *const PendingRequest) {
    // SAFETY: This ref was issued by new or ref and is released once.
    unsafe { Rc::decrement_strong_count(request) };
}

/// SAFETY: The caller owns a live reference on the compositor thread.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn gr8_x11_sync_request_has_timeout(
    request: *const PendingRequest,
) -> c_int {
    // SAFETY: The caller pins initialized request storage.
    matches!(unsafe { &*request }.source.get(), Source::Waiting(_)).into()
}

/// SAFETY: The caller owns a live reference on the compositor thread.
/// The embedded native counter is reachable again only while not retired.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn gr8_x11_sync_request_is_live(
    request: *const PendingRequest,
) -> c_int {
    // SAFETY: The caller's scope owns the allocation even after retirement.
    (!matches!(unsafe { &*request }.source.get(), Source::Retired)).into()
}

/// SAFETY: The caller pins the live request and native counter. Scheduling
/// attaches a source on the compositor thread without synchronous dispatch.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn gr8_x11_sync_request_arm(
    request: *const PendingRequest,
    counter: *mut c_void,
    schedule: Schedule,
) {
    // SAFETY: The caller pins request. No Rust borrow crosses scheduling.
    if !matches!(unsafe { &*request }.source.get(), Source::Idle) {
        return;
    }
    // SAFETY: Native registration cannot call the timeout before returning.
    let id = unsafe { schedule(counter) };
    if let Some(id) = NonZeroU32::new(id) {
        // SAFETY: The native counter and request still own this registration.
        unsafe { &*request }.source.set(Source::Waiting(id));
    }
}

/// SAFETY: The caller pins the backend allocation on its compositor thread.
/// The remover detaches a live source without issuing its callback.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn gr8_x11_sync_request_finish(
    request: *const PendingRequest,
    completion: Completion,
    remove: Remove,
) -> c_int {
    let next = match completion {
        Completion::Acknowledged | Completion::TimedOut => Source::Idle,
        Completion::Retired => Source::Retired,
    };
    // SAFETY: The caller pins the source owner. Copy and detach the old ID
    // before native removal, without holding a borrow across that call.
    let owner = unsafe { &*request };
    if matches!(owner.source.get(), Source::Retired) {
        return 0;
    }
    let Source::Waiting(id) = owner.source.replace(next) else {
        return 0;
    };
    if !matches!(completion, Completion::TimedOut) {
        // SAFETY: We just detached the one outstanding source ID from this
        // request. The timed-out source consumes itself instead.
        unsafe { remove(id.get()) };
    }
    1
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::ptr;

    unsafe extern "C" fn schedule(_: *mut c_void) -> c_uint {
        11
    }

    unsafe extern "C" fn remove(id: c_uint) -> c_int {
        assert_eq!(id, 11);
        1
    }

    unsafe extern "C" fn unexpected(_: c_uint) -> c_int {
        unreachable!("the already-consumed timeout was removed a second time")
    }

    #[test]
    fn retained_dispatch_is_retired_independently_of_replacement() {
        // SAFETY: Every fixture owns its initial reference. The scoped
        // reference remains valid while the original counter retires.
        unsafe {
            let native = gr8_x11_sync_request_new();
            let dispatch = gr8_x11_sync_request_ref(native);
            gr8_x11_sync_request_arm(native, ptr::null_mut(), schedule);
            assert_eq!(
                gr8_x11_sync_request_finish(native, Completion::Retired, remove),
                1
            );
            gr8_x11_sync_request_unref(native);
            let replacement = gr8_x11_sync_request_new();
            gr8_x11_sync_request_arm(replacement, ptr::null_mut(), schedule);
            assert_eq!(gr8_x11_sync_request_is_live(dispatch), 0);
            assert_eq!(gr8_x11_sync_request_has_timeout(dispatch), 0);
            assert_eq!(
                gr8_x11_sync_request_finish(dispatch, Completion::Acknowledged, unexpected),
                0
            );
            assert_eq!(gr8_x11_sync_request_has_timeout(replacement), 1);
            gr8_x11_sync_request_finish(replacement, Completion::Retired, remove);
            gr8_x11_sync_request_unref(replacement);
            gr8_x11_sync_request_unref(dispatch);
        }
    }

    #[test]
    fn timeout_is_consumed_before_retirement_or_another_request() {
        // SAFETY: This fixture owns the request and its callback-free
        // source services on this thread.
        unsafe {
            let request = gr8_x11_sync_request_new();
            gr8_x11_sync_request_arm(request, ptr::null_mut(), schedule);
            assert_eq!(
                gr8_x11_sync_request_finish(request, Completion::TimedOut, unexpected),
                1
            );
            assert_eq!(gr8_x11_sync_request_has_timeout(request), 0);
            assert_eq!(gr8_x11_sync_request_is_live(request), 1);
            assert_eq!(
                gr8_x11_sync_request_finish(request, Completion::Retired, unexpected),
                0
            );
            assert_eq!(gr8_x11_sync_request_is_live(request), 0);
            gr8_x11_sync_request_unref(request);
        }
    }
}
