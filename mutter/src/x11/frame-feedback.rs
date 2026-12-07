// SPDX-License-Identifier: GPL-2.0-or-later
// SPDX-FileCopyrightText: 2022 Red Hat Inc
// Based on Mutter's meta-sync-counter.c by Carlos Garnacho.

//! Extended XSync requests queue a record for each even acknowledgment.
//! Painting assigns a compositor frame counter, followed by DRAWN after
//! paint and TIMINGS after presentation. An obscured window can instead
//! send both messages from a timeout while the frame counter is still -1.

#[cfg(test)]
extern crate std;

use core::{cell::Cell, ffi::c_void};
use std::{rc::Rc, vec::Vec};

use super::{PendingRequest, Source, gr8_x11_sync_request_ref};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub(crate) struct Frame {
    serial: u64,
    counter: i64,
    drawn_time: i64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(C)]
pub(crate) enum Delivery {
    Drawn,
    Complete,
    #[allow(dead_code, reason = "The native actor selects this delivery mode")]
    Incomplete,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub(crate) enum Message {
    Drawn,
    Timings,
}

#[repr(C)]
pub(crate) struct Services {
    pub(crate) now: unsafe extern "C" fn(*mut c_void) -> i64,
    pub(crate) send: unsafe extern "C" fn(*mut c_void, Message, *const Frame),
}

#[derive(Default)]
pub(super) struct Frames {
    entries: Vec<Rc<Entry>>,
    needs_drawn: bool,
    last_drawn_time: i64,
}

struct Entry {
    frame: Cell<Frame>,
    queued: Cell<bool>,
}

impl Entry {
    fn claim(&self, delivery: Delivery, counter: i64) -> Option<Frame> {
        let frame = self.frame.get();
        let ready = match delivery {
            Delivery::Drawn => frame.drawn_time == 0,
            Delivery::Complete => frame.counter != -1 && frame.counter <= counter,
            Delivery::Incomplete => frame.counter == -1,
        };
        if !self.queued.get() || !ready {
            return None;
        }
        if delivery != Delivery::Drawn {
            // A nested delivery must not emit this consumed record again.
            self.queued.set(false);
        }
        Some(frame)
    }
}

/// SAFETY: The native counter owns a live request on the compositor thread.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn gr8_x11_frame_feedback_queue(request: *const PendingRequest) {
    // SAFETY: The caller guarantees initialized state for this publication.
    let request = unsafe { &*request };
    let mut frames = request.frames.borrow_mut();
    frames.entries.push(Rc::new(Entry {
        frame: Cell::new(Frame {
            serial: request.resize.get().serial as u64,
            counter: -1,
            drawn_time: 0,
        }),
        queued: Cell::new(true),
    }));
    frames.needs_drawn = true;
}

/// SAFETY: The native counter supplies null or a live request on its thread.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn gr8_x11_frame_feedback_assign(
    request: *const PendingRequest,
    counter: i64,
) {
    // SAFETY: A non-null native request stays live through the pure update.
    let Some(request) = (unsafe { request.as_ref() }) else {
        return;
    };
    for entry in &request.frames.borrow().entries {
        let frame = entry.frame.get();
        if entry.queued.get() && frame.counter == -1 {
            entry.frame.set(Frame { counter, ..frame });
        }
    }
}

/// SAFETY: The native counter supplies null or a live request on its thread.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn gr8_x11_frame_feedback_last_drawn(
    request: *const PendingRequest,
) -> i64 {
    // SAFETY: A non-null native request stays live through this read.
    unsafe { request.as_ref() }.map_or(0, |request| request.frames.borrow().last_drawn_time)
}

/// SAFETY: The request is null or live on the compositor thread. The caller
/// supplies a valid delivery mode and services with their context.
/// The clock samples native time without dispatching compositor callbacks.
/// The effect uses the borrowed frame copy only during the call.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn gr8_x11_frame_feedback_dispatch(
    request: *const PendingRequest,
    delivery: Delivery,
    counter: i64,
    context: *mut c_void,
    services: &Services,
) {
    if request.is_null() {
        return;
    }
    // SAFETY: Retain the native owner's lifetime through synchronous effects.
    let request = unsafe { Rc::from_raw(gr8_x11_sync_request_ref(request)) };
    let entries = {
        let mut frames = request.frames.borrow_mut();
        if delivery == Delivery::Drawn && !frames.needs_drawn {
            return;
        }
        if delivery != Delivery::Complete {
            // A nested queue can publish new work after this delivery starts.
            frames.needs_drawn = false;
        }
        // Snapshot membership in the original newest-first order.
        frames.entries.iter().rev().cloned().collect::<Vec<_>>()
    };

    for entry in entries {
        if matches!(request.source.get(), Source::Retired) {
            break;
        }
        let Some(mut frame) = entry.claim(delivery, counter) else {
            continue;
        };
        if delivery != Delivery::Complete {
            // SAFETY: The retained counter is live and clocks do not reenter.
            frame.drawn_time = unsafe { (services.now)(context) };
            entry.frame.set(frame);
            request.frames.borrow_mut().last_drawn_time = frame.drawn_time;
            // SAFETY: Only a stack snapshot crosses the native boundary.
            unsafe { (services.send)(context, Message::Drawn, &frame) };
        }
        if delivery != Delivery::Drawn && !matches!(request.source.get(), Source::Retired) {
            // SAFETY: The retained identity still owns this delivery.
            unsafe { (services.send)(context, Message::Timings, &frame) };
        }
    }
    if delivery != Delivery::Drawn {
        request
            .frames
            .borrow_mut()
            .entries
            .retain(|entry| entry.queued.get());
    }
}

#[cfg(test)]
mod tests {
    use super::super::{
        Completion, gr8_x11_sync_request_finish, gr8_x11_sync_request_new,
        gr8_x11_sync_request_seed, gr8_x11_sync_request_unref,
    };
    use super::*;
    use core::ptr;

    #[derive(Default)]
    struct Fixture {
        time: i64,
        effects: Vec<(Message, Frame)>,
        retire_on_drawn: *const PendingRequest,
        queue_on_drawn: *const PendingRequest,
    }

    unsafe extern "C" fn now(context: *mut c_void) -> i64 {
        // SAFETY: The test pins the fixture during the entire delivery.
        let fixture = unsafe { &mut *context.cast::<Fixture>() };
        fixture.time += 1;
        fixture.time
    }

    unsafe extern "C" fn remove(_: u32) -> i32 {
        unreachable!("the fixture has no watchdog")
    }

    unsafe extern "C" fn send(context: *mut c_void, message: Message, frame: *const Frame) {
        // SAFETY: Delivery pins its context and lends the payload for this call.
        let fixture = unsafe { &mut *context.cast::<Fixture>() };
        // SAFETY: The effect lends one readable snapshot for this call.
        let frame = unsafe { *frame };
        fixture.effects.push((message, frame));
        if message == Message::Drawn && !fixture.retire_on_drawn.is_null() {
            // SAFETY: The fixture owns the reference being retired.
            unsafe {
                gr8_x11_sync_request_finish(fixture.retire_on_drawn, Completion::Retired, remove);
                gr8_x11_sync_request_unref(fixture.retire_on_drawn);
                fixture.retire_on_drawn = ptr::null();
            }
        }
        if message == Message::Drawn && !fixture.queue_on_drawn.is_null() {
            // SAFETY: The fixture owns the request and neither operation calls back.
            unsafe {
                gr8_x11_sync_request_seed(fixture.queue_on_drawn, 0, 4);
                gr8_x11_frame_feedback_queue(fixture.queue_on_drawn);
            }
            fixture.queue_on_drawn = ptr::null();
        }
    }

    const SERVICES: Services = Services { now, send };

    #[test]
    fn sends_drawn_and_timings_in_newest_first_order() {
        let request = gr8_x11_sync_request_new();
        let mut fixture = Fixture::default();
        let context = ptr::from_mut(&mut fixture).cast();
        // SAFETY: The test owns the request and pinned fixture, and all
        // callbacks use only the copy passed to them during dispatch.
        unsafe {
            for serial in [2, 4] {
                gr8_x11_sync_request_seed(request, 1, serial);
                gr8_x11_frame_feedback_queue(request);
            }
            gr8_x11_frame_feedback_assign(request, 7);
            gr8_x11_frame_feedback_dispatch(request, Delivery::Drawn, 0, context, &SERVICES);
            gr8_x11_frame_feedback_dispatch(request, Delivery::Complete, 6, context, &SERVICES);
            gr8_x11_frame_feedback_dispatch(request, Delivery::Complete, 7, context, &SERVICES);
            assert_eq!(gr8_x11_frame_feedback_last_drawn(request), 2);
            gr8_x11_sync_request_unref(request);
        }
        assert_eq!(
            fixture
                .effects
                .iter()
                .map(|(message, frame)| (*message, frame.serial, frame.drawn_time))
                .collect::<Vec<_>>(),
            [
                (Message::Drawn, 0x1_0000_0004, 1),
                (Message::Drawn, 0x1_0000_0002, 2),
                (Message::Timings, 0x1_0000_0004, 1),
                (Message::Timings, 0x1_0000_0002, 2)
            ]
        );
    }

    #[test]
    fn retirement_stops_the_remaining_feedback() {
        let request = gr8_x11_sync_request_new();
        let mut fixture = Fixture {
            retire_on_drawn: request,
            ..Fixture::default()
        };
        // SAFETY: The fixture owns the native ref until the first effect retires it.
        unsafe {
            gr8_x11_frame_feedback_queue(request);
            gr8_x11_frame_feedback_queue(request);
            gr8_x11_frame_feedback_dispatch(
                request,
                Delivery::Incomplete,
                0,
                ptr::from_mut(&mut fixture).cast(),
                &SERVICES,
            );
        }
        assert_eq!(fixture.effects.len(), 1);
        assert_eq!(fixture.effects[0].0, Message::Drawn);
    }

    #[test]
    fn feedback_queued_during_delivery_stays_pending() {
        let request = gr8_x11_sync_request_new();
        let mut fixture = Fixture {
            queue_on_drawn: request,
            ..Fixture::default()
        };
        let context = ptr::from_mut(&mut fixture).cast();
        // SAFETY: The test holds the live request and mutable fixture through both calls.
        unsafe {
            gr8_x11_sync_request_seed(request, 0, 2);
            gr8_x11_frame_feedback_queue(request);
            gr8_x11_frame_feedback_dispatch(request, Delivery::Incomplete, 0, context, &SERVICES);
            assert_eq!(fixture.effects.len(), 2);
            gr8_x11_frame_feedback_dispatch(request, Delivery::Drawn, 0, context, &SERVICES);
            gr8_x11_sync_request_unref(request);
        }
        assert_eq!(fixture.effects.len(), 3);
        assert_eq!(fixture.effects[2].0, Message::Drawn);
        assert_eq!(fixture.effects[2].1.serial, 4);
    }
}
