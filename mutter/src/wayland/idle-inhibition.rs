// SPDX-License-Identifier: LGPL-2.0-or-later
// Port of Mutter 51.1's Wayland idle inhibition.
// Copyright (C) 2021 SUSE Software Solutions Germany GmbH

use core::cell::Cell;
use core::ffi::{c_int, c_void};
use core::mem::{align_of, needs_drop, size_of};
use core::ptr::null_mut;

type Object = *mut c_void;

#[derive(Clone, Copy)]
#[repr(C)]
struct Services {
    visible: unsafe extern "C" fn(Object) -> c_int,
    call: unsafe extern "C" fn(Object, Object, c_int, u32),
    unexpected_reply: unsafe extern "C" fn(c_int),
    retire: unsafe extern "C" fn(Object, Object),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Initializing,
    Uninhibited,
    Inhibiting,
    Inhibited,
    Uninhibiting,
}

struct Session {
    owner: Object,
    services: *const Services,
    proxy: Cell<Object>,
    cookie: Cell<u32>,
    phase: Cell<Phase>,
    resource_alive: Cell<bool>,
}

const _: () = {
    assert!(size_of::<Session>() <= size_of::<[usize; 5]>());
    assert!(align_of::<Session>() <= align_of::<[usize; 5]>());
    assert!(!needs_drop::<Session>());
};

// SAFETY: Retirement is possible only when the resource is gone and there is
// no unsettled reply. The native adapter disconnects observers, releases the
// adopted proxy and consumes the enclosing allocation.
unsafe fn retire(session: *const Session) {
    // SAFETY: Take the proxy and copy the native effect before freeing storage.
    let (owner, service, proxy) = unsafe {
        let session = &*session;
        (
            session.owner,
            (*session.services).retire,
            session.proxy.replace(null_mut()),
        )
    };
    // SAFETY: The native adapter consumes the owner and the proxy reference.
    unsafe { service(owner, proxy) };
}

/// # Safety
/// Construction supplies aligned private storage, the enclosing inhibitor and
/// its static native service table. Wayland and GIO use the same main thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_idle_inhibition_init(
    session: *mut Session,
    owner: Object,
    resource_alive: c_int,
    services: *const Services,
) {
    // SAFETY: The native constructor exclusively owns uninitialized storage.
    unsafe {
        session.write(Session {
            owner,
            services,
            proxy: Cell::new(null_mut()),
            cookie: Cell::new(0),
            phase: Cell::new(Phase::Initializing),
            resource_alive: Cell::new(resource_alive != 0),
        });
    }
}

/// # Safety
/// The session and its native inhibitor are live on their main thread.
/// Visibility reads are non-emitting, and D-Bus calls only schedule replies.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_idle_inhibition_update(session: *const Session) {
    // SAFETY: Copy the observation inputs and callbacks from the live session.
    let (owner, services, proxy, resource_alive) = unsafe {
        let session = &*session;
        (
            session.owner,
            *session.services,
            session.proxy.get(),
            session.resource_alive.get(),
        )
    };
    if proxy.is_null() {
        return;
    }
    // SAFETY: The read can query only the inhibitor's live surface and actor.
    let should_inhibit = resource_alive && unsafe { (services.visible)(owner) } != 0;
    // SAFETY: The visibility getter cannot retire the session or change phase.
    let (phase, cookie) = unsafe { ((*session).phase.get(), (*session).cookie.get()) };
    let next = match phase {
        Phase::Initializing | Phase::Uninhibited if !resource_alive => {
            // SAFETY: The native resource is gone and no reply owns the owner.
            unsafe { retire(session) };
            return;
        }
        Phase::Initializing | Phase::Uninhibited if should_inhibit => Phase::Inhibiting,
        Phase::Inhibited if !should_inhibit => Phase::Uninhibiting,
        _ => return,
    };
    // SAFETY: The proxy is owned by this live session. GIO schedules the reply
    // on the main context, so it cannot run or retire the owner before the
    // original call-then-phase order is published.
    unsafe {
        (services.call)(owner, proxy, c_int::from(should_inhibit), cookie);
        (*session).phase.set(next);
    }
}

/// # Safety
/// The unique successful proxy reply transfers a full reference and keeps
/// the session storage live even if the Wayland resource has been destroyed.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_idle_inhibition_proxy_ready(session: *const Session, proxy: Object) {
    // SAFETY: No D-Bus call can run until this owned proxy has been installed.
    unsafe {
        (*session).proxy.set(proxy);
        (*session).phase.set(Phase::Uninhibited);
        gr8_idle_inhibition_update(session);
    }
}

/// # Safety
/// The native GIO callback supplies the live session and any transferred
/// inhibition cookie. Its pending phase kept the allocation alive.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_idle_inhibition_completed(
    session: *const Session,
    inhibited: c_int,
    cookie: u32,
) {
    let (expected, next) = if inhibited != 0 {
        (Phase::Inhibiting, Phase::Inhibited)
    } else {
        (Phase::Uninhibiting, Phase::Uninhibited)
    };
    // SAFETY: Only one GIO call is pending. Keep diagnostics outside the
    // owner's subsequent effects if a native adapter supplies a stale reply.
    unsafe {
        if (*session).phase.get() != expected {
            ((*(*session).services).unexpected_reply)(inhibited);
            return;
        }
        if inhibited != 0 {
            (*session).cookie.set(cookie);
        }
        (*session).phase.set(next);
        gr8_idle_inhibition_update(session);
    }
}

/// # Safety
/// The one Wayland resource destructor supplies its live session.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_idle_inhibition_resource_destroyed(session: *const Session) {
    // SAFETY: Drop resource liveness before updating policy. A settled owner
    // can retire immediately; outstanding calls keep their callback data.
    unsafe {
        (*session).resource_alive.set(false);
        if (*session).phase.get() == Phase::Uninhibited {
            retire(session);
        } else {
            gr8_idle_inhibition_update(session);
        }
    }
}
