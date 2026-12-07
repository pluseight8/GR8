// SPDX-License-Identifier: LGPL-2.0-or-later
// Port of Mutter 51.1's Wayland popup grab.
// Copyright (C) 2013 Intel Corporation
// Copyright (C) 2015 Red Hat, Inc.
// Copyright © 2008 Kristian Høgsberg
// Original LGPL and permissive notices remain in meta-wayland-popup.c.

use core::ffi::{c_int, c_uint, c_void};
use core::ptr::null_mut;

type Handle = *mut c_void;

#[repr(C)]
struct PopupCallbacks {
    get_surface: unsafe extern "C" fn(Handle) -> Handle,
    surface_client: unsafe extern "C" fn(Handle) -> Handle,
    surface_has_resource: unsafe extern "C" fn(Handle) -> c_int,
    get_input: unsafe extern "C" fn(Handle) -> Handle,
    attach: unsafe extern "C" fn(Handle, *mut PopupGrab) -> Handle,
    detach: unsafe extern "C" fn(Handle, Handle),
    chain_focus: unsafe extern "C" fn(Handle, Handle) -> Handle,
    is_current_handler: unsafe extern "C" fn(Handle, Handle) -> c_int,
    current_surface: unsafe extern "C" fn(Handle, Handle) -> Handle,
    repick_focus: unsafe extern "C" fn(Handle),
    done: unsafe extern "C" fn(Handle),
    dismiss: unsafe extern "C" fn(Handle),
    finish: unsafe extern "C" fn(Handle) -> c_int,
}

struct PopupGrab {
    native: *const PopupCallbacks,
    seat: Handle,
    handler: Handle,
    client: Handle,
    top: *mut Popup,
}

impl PopupGrab {
    fn empty(seat: Handle, native: *const PopupCallbacks) -> Self {
        Self {
            native,
            seat,
            handler: null_mut(),
            client: null_mut(),
            top: null_mut(),
        }
    }
}

struct Popup {
    grab: *mut PopupGrab,
    surface: Handle,
    above: *mut Popup,
    below: *mut Popup,
}

impl Popup {
    fn new(grab: *mut PopupGrab, surface: Handle) -> Self {
        Self {
            grab,
            surface,
            above: null_mut(),
            below: null_mut(),
        }
    }
}

// SAFETY: These signatures match the GLib allocator and GObject refcounting APIs.
#[link(name = "glib-2.0")]
#[link(name = "gobject-2.0")]
unsafe extern "C" {
    fn g_malloc(size: usize) -> Handle;
    fn g_free(memory: Handle);
    fn g_object_ref(object: Handle) -> Handle;
    fn g_object_unref(object: Handle);
}

// SAFETY: The grab and all linked nodes live on the compositor thread.
unsafe fn callbacks(grab: *const PopupGrab) -> &'static PopupCallbacks {
    // SAFETY: The native adapter table is immutable static storage.
    unsafe { &*(*grab).native }
}

// SAFETY: Both allocations are live and the new node is unlinked.
unsafe fn insert_top(grab: *mut PopupGrab, popup: *mut Popup) {
    // SAFETY: All links are read and written in one operation without native effects.
    unsafe {
        let below = (*grab).top;
        (*popup).below = below;
        if !below.is_null() {
            (*below).above = popup;
        }
        (*grab).top = popup;
    }
}

// SAFETY: The node and its grab are live, and the node is linked exactly once.
unsafe fn unlink(popup: *mut Popup) {
    // SAFETY: Read the current links, which may have changed during dismissal.
    unsafe {
        let above = (*popup).above;
        let below = (*popup).below;
        if above.is_null() {
            (*(*popup).grab).top = below;
        } else {
            (*above).below = below;
        }
        if !below.is_null() {
            (*below).above = above;
        }
    }
}

/// # Safety
/// The seat and popup role are live on the compositor thread. `native` is the
/// immutable static adapter table supplied by the native entry point.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_popup_grab_create(
    seat: Handle,
    role: Handle,
    native: *const PopupCallbacks,
) -> *mut PopupGrab {
    // SAFETY: Initialize the owned allocation before exposing it to the native handler.
    unsafe {
        let adapter = &*native;
        let surface = (adapter.get_surface)(role);
        let input = (adapter.get_input)(seat);
        let grab = g_malloc(core::mem::size_of::<PopupGrab>()).cast::<PopupGrab>();
        grab.write(PopupGrab::empty(seat, native));
        let client = (adapter.surface_client)(surface);
        if !client.is_null() {
            (*grab).client = g_object_ref(client);
        }
        (*grab).handler = (adapter.attach)(input, grab);
        grab
    }
}

/// # Safety
/// The compositor thread owns the live and empty grab. The native detach
/// callback may inspect the grab until it returns.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_popup_grab_destroy(grab: *mut PopupGrab) {
    // SAFETY: Preserve detach, client unref and allocation release order.
    unsafe {
        let handler = (*grab).handler;
        if !handler.is_null() {
            let native = callbacks(grab);
            (native.detach)((native.get_input)((*grab).seat), handler);
            (*grab).handler = null_mut();
        }
        let client = core::ptr::replace(&raw mut (*grab).client, null_mut());
        if !client.is_null() {
            g_object_unref(client);
        }
        g_free(grab.cast());
    }
}

/// # Safety
/// The compositor thread owns the live grab.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_popup_grab_has_popups(grab: *const PopupGrab) -> c_int {
    // SAFETY: The live grab provides a synchronous top-of-stack observation.
    c_int::from(!unsafe { (*grab).top }.is_null())
}

/// # Safety
/// The compositor thread owns the live, nonempty grab.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_popup_grab_get_top(grab: *const PopupGrab) -> Handle {
    // SAFETY: The native role lives until its linked popup is dismissed.
    unsafe { (callbacks(grab).get_surface)((*(*grab).top).surface) }
}

/// # Safety
/// The compositor thread owns the live grab and popup role.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_popup_create(role: Handle, grab: *mut PopupGrab) -> *mut Popup {
    // SAFETY: Link the owned popup before repicking focus, with no Rust borrow across effects.
    unsafe {
        let native = callbacks(grab);
        let surface = (native.get_surface)(role);
        if (*grab).client != (native.surface_client)(surface) {
            return null_mut();
        }
        let popup = g_malloc(core::mem::size_of::<Popup>()).cast::<Popup>();
        popup.write(Popup::new(grab, role));
        insert_top(grab, popup);
        (native.repick_focus)((*grab).seat);
        popup
    }
}

/// # Safety
/// The compositor thread owns the linked popup. Its native dismissal callback
/// can inspect the top popup and dismiss other nodes before this node is removed.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_popup_destroy(popup: *mut Popup) {
    // SAFETY: The native role callback sees this node linked; unlink reads the live neighbors after it returns.
    unsafe {
        let native = callbacks((*popup).grab);
        (native.dismiss)((*popup).surface);
        unlink(popup);
        g_free(popup.cast());
    }
}

/// # Safety
/// The compositor thread owns the live, linked popup and its native surface role.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_popup_dismiss(popup: *mut Popup) {
    // SAFETY: Preserve the role across destruction of the node. A successful native finish consumes the grab.
    unsafe {
        let grab = (*popup).grab;
        let surface = (*popup).surface;
        let native = callbacks(grab);
        gr8_wayland_popup_destroy(popup);
        if (native.finish)(surface) == 0 {
            (native.repick_focus)((*grab).seat);
        }
    }
}

/// # Safety
/// The compositor thread owns the live, linked popup and its nonempty grab.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_popup_get_top(popup: *const Popup) -> Handle {
    // SAFETY: A linked node belongs to a nonempty live grab.
    unsafe { gr8_wayland_popup_grab_get_top((*popup).grab) }
}

/// # Safety
/// The live handler, focus and grab are on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_popup_focus_surface(
    grab: *mut PopupGrab,
    handler: Handle,
    focus: Handle,
    keyboard: c_int,
) -> Handle {
    // SAFETY: Chain through native focus handlers without holding a borrow of the grab.
    unsafe {
        if keyboard != 0 && !(*grab).top.is_null() {
            return gr8_wayland_popup_grab_get_top(grab);
        }
        let native = callbacks(grab);
        let input = (native.get_input)((*grab).seat);
        let surface = (native.chain_focus)(handler, focus);
        if (native.is_current_handler)(input, handler) == 0
            || (!surface.is_null()
                && (native.surface_has_resource)(surface) != 0
                && (native.surface_client)(surface) == (*grab).client)
        {
            surface
        } else {
            null_mut()
        }
    }
}

/// # Safety
/// The live event and grab are on the compositor thread. The adapter can retire
/// the grab when its final popup is dismissed.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_popup_release(
    grab: *mut PopupGrab,
    event: Handle,
    buttons: c_uint,
) -> c_int {
    if buttons.count_ones() > 1 {
        return 0;
    }
    // SAFETY: Only a release outside the owning client dismisses the stack. Stop before accessing a retired grab.
    unsafe {
        let native = callbacks(grab);
        let surface = (native.current_surface)((*grab).seat, event);
        if !surface.is_null() && (native.surface_client)(surface) == (*grab).client {
            return 0;
        }
        while !(*grab).top.is_null() {
            let popup = (*grab).top;
            let surface = (*popup).surface;
            (native.done)(surface);
            gr8_wayland_popup_destroy(popup);
            if (native.finish)(surface) != 0 {
                break;
            }
        }
    }
    1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closing_a_lower_popup_does_not_replace_the_top() {
        let mut grab = PopupGrab::empty(null_mut(), core::ptr::null());
        let mut parent = Popup::new(&raw mut grab, null_mut());
        let mut child = Popup::new(&raw mut grab, null_mut());
        // SAFETY: Both stack nodes and the grab remain live until they are unlinked.
        unsafe {
            insert_top(&raw mut grab, &raw mut parent);
            insert_top(&raw mut grab, &raw mut child);
            assert_eq!(grab.top, &raw mut child);
            unlink(&raw mut parent);
            assert_eq!(grab.top, &raw mut child);
            unlink(&raw mut child);
            assert!(grab.top.is_null());
        }
    }

    #[test]
    fn top_tracks_every_removal_order_for_three_nested_popups() {
        for first in 0..3 {
            for second in 0..3 {
                if first == second {
                    continue;
                }
                let mut grab = PopupGrab::empty(null_mut(), core::ptr::null());
                let mut nodes: [Popup; 3] =
                    core::array::from_fn(|_| Popup::new(&raw mut grab, null_mut()));
                let mut linked = [true; 3];
                let base = nodes.as_mut_ptr();
                // SAFETY: The grab and all three nodes stay live through every removal.
                unsafe {
                    for index in 0..3 {
                        insert_top(&raw mut grab, base.add(index));
                    }
                    for index in [first, second, 3 - first - second] {
                        unlink(base.add(index));
                        linked[index] = false;
                        let top = linked.iter().rposition(|present| *present);
                        assert_eq!(grab.top, top.map_or(null_mut(), |top| base.add(top)));
                    }
                }
            }
        }
    }
}
