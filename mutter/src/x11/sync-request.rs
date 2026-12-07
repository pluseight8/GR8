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

#[derive(Clone, Copy, Default)]
struct ResizeState {
    serial: i64,
    wait_serial: i64,
    extended: bool,
    disabled: bool,
}

#[repr(C)]
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct WireRequest {
    pub(crate) low: u32,
    pub(crate) high: i32,
    pub(crate) extended: c_int,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FrameFeedback {
    None,
    Draw,
    DrawImmediately,
}

fn serial_from_words(high: i32, low: u32) -> i64 {
    (i64::from(high) << 32) | i64::from(low)
}

/// One native MetaSyncCounter's lifetime and resize timeout. The counter
/// owns one Rc and synchronous actor callbacks can hold a detached ref.
/// Retirement invalidates these refs even if a replacement counter reuses
/// the same native address or XID.
#[derive(Default)]
pub(crate) struct PendingRequest {
    source: Cell<Source>,
    resize: Cell<ResizeState>,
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

/// SAFETY: The caller owns a live reference on the compositor thread.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn gr8_x11_sync_request_set_extended(
    request: *const PendingRequest,
    extended: c_int,
) {
    // SAFETY: The initialized owner remains live through the field update.
    let resize = &unsafe { &*request }.resize;
    let mut state = resize.get();
    state.extended = extended != 0;
    resize.set(state);
}

/// SAFETY: The caller owns a live reference on the compositor thread.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn gr8_x11_sync_request_seed(
    request: *const PendingRequest,
    high: i32,
    low: u32,
) {
    // SAFETY: The initialized owner remains live through the field update.
    let resize = &unsafe { &*request }.resize;
    let mut state = resize.get();
    state.serial = serial_from_words(high, low);
    resize.set(state);
}

/// SAFETY: The caller supplies null or a live reference on the compositor thread.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn gr8_x11_sync_request_is_extended(
    request: *const PendingRequest,
) -> c_int {
    // SAFETY: Null represents a not-yet-initialized native counter.
    unsafe { request.as_ref() }
        .is_some_and(|request| request.resize.get().extended)
        .into()
}

/// SAFETY: The caller owns a live reference on the compositor thread.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn gr8_x11_sync_request_serial(request: *const PendingRequest) -> i64 {
    // SAFETY: The owner remains live through snapshotting for frame feedback.
    unsafe { &*request }.resize.get().serial
}

/// SAFETY: The caller supplies null or a live reference on the compositor thread.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn gr8_x11_sync_request_is_waiting(
    request: *const PendingRequest,
) -> c_int {
    // SAFETY: Null keeps the default behavior before native initialization.
    unsafe { request.as_ref() }
        .is_some_and(|request| {
            let state = request.resize.get();
            // The original signed remainder does not flag negative odd values.
            (state.extended && state.serial % 2 == 1) || state.serial < state.wait_serial
        })
        .into()
}

/// SAFETY: The caller owns a live reference and writable wire storage on the
/// compositor thread. Native counter/alarm resources must be available.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn gr8_x11_sync_request_prepare(
    request: *const PendingRequest,
    wire: *mut WireRequest,
) -> c_int {
    // SAFETY: The caller pins the initialized request.
    let request = unsafe { &*request };
    let mut state = request.resize.get();
    if state.disabled || !matches!(request.source.get(), Source::Idle) {
        return 0;
    }
    // XSync serials have a signed view of 64 wire bits. Retain the protocol's
    // 240-step advance even when the previous serial is near the signed edge.
    state.wait_serial = state.serial.wrapping_add(240);
    request.resize.set(state);
    // SAFETY: The caller supplied uniquely writable output storage.
    unsafe {
        wire.write(WireRequest {
            low: state.wait_serial as u32,
            high: (state.wait_serial >> 32) as i32,
            extended: state.extended.into(),
        })
    };
    1
}

/// SAFETY: The caller owns a live reference and writable observed serial slot.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn gr8_x11_sync_request_begin_update(
    request: *const PendingRequest,
    high: i32,
    low: u32,
    serial: *mut i64,
) -> FrameFeedback {
    let observed = serial_from_words(high, low);
    // SAFETY: The caller pins the owner for the initial publication.
    let resize = &unsafe { &*request }.resize;
    let mut state = resize.get();
    let feedback = if !state.extended || observed % 2 != 0 {
        FrameFeedback::None
    } else if observed == state.serial.wrapping_add(1) {
        FrameFeedback::DrawImmediately
    } else {
        FrameFeedback::Draw
    };
    state.serial = observed;
    resize.set(state);
    // SAFETY: The caller supplies a writable slot for the callback's serial.
    unsafe { serial.write(observed) };
    feedback
}

/// SAFETY: The caller holds a live request across native thaw and supplies
/// the callback-free source remover used by acknowledgment.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn gr8_x11_sync_request_end_update(
    request: *const PendingRequest,
    serial: i64,
    remove: Remove,
) {
    // SAFETY: Reload the current negotiation after thaw. Do not retain a
    // Rust borrow across a possible source removal.
    let state = unsafe { &*request }.resize.get();
    if serial >= state.wait_serial && (!state.extended || serial % 2 == 0) {
        // SAFETY: This live request owns any matching pending source.
        unsafe { gr8_x11_sync_request_finish(request, Completion::Acknowledged, remove) };
    }
    // SAFETY: The caller pins the request across removal.
    let resize = &unsafe { &*request }.resize;
    let mut state = resize.get();
    state.disabled = false;
    resize.set(state);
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
    if matches!(completion, Completion::TimedOut) {
        let mut state = owner.resize.get();
        state.disabled = true;
        state.wait_serial = 0;
        owner.resize.set(state);
    } else {
        // SAFETY: We just detached the one outstanding source ID.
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
    fn signed_serials_preserve_wire_words_and_remainder() {
        let request = PendingRequest::default();
        let mut wire = WireRequest::default();
        let mut observed = 0;
        // SAFETY: The fixture owns the live request and all writable outputs.
        unsafe {
            assert_eq!(gr8_x11_sync_request_is_extended(ptr::null()), 0);
            assert_eq!(gr8_x11_sync_request_is_waiting(ptr::null()), 0);
            gr8_x11_sync_request_set_extended(&request, 1);
            gr8_x11_sync_request_seed(&request, i32::MAX, u32::MAX);
            assert_eq!(gr8_x11_sync_request_prepare(&request, &mut wire), 1);
            assert_eq!(
                wire,
                WireRequest {
                    low: 239,
                    high: i32::MIN,
                    extended: 1
                }
            );
            assert_eq!(
                gr8_x11_sync_request_begin_update(&request, i32::MIN, 0, &mut observed),
                FrameFeedback::DrawImmediately
            );
            assert_eq!(observed, i64::MIN);

            gr8_x11_sync_request_seed(&request, -1, (-1024_i32) as u32);
            assert_eq!(gr8_x11_sync_request_prepare(&request, &mut wire), 1);
            assert_eq!(
                gr8_x11_sync_request_begin_update(&request, -1, (-783_i32) as u32, &mut observed),
                FrameFeedback::None
            );
            assert_eq!(observed, -783);
            assert_eq!(gr8_x11_sync_request_is_waiting(&request), 0);
        }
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
