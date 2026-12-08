// SPDX-License-Identifier: GPL-2.0-or-later
// Mutter 51.1 wp_viewport policy. Upstream notices remain in meta-wayland-viewporter.c.

use crate::surface_resource::{Resource, SurfaceResource};
use core::ffi::{c_int, c_ulong, c_void};

const _: () = {
    assert!(size_of::<SurfaceResource>() == size_of::<[usize; 2]>());
    assert!(align_of::<SurfaceResource>() == align_of::<[usize; 2]>());
};

#[repr(C)]
struct Source {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
}

#[repr(i32)]
enum Request {
    Applied,
    NoSurface,
    BadValue,
}

fn applied(result: c_int) -> Request {
    if result == 0 {
        Request::NoSurface
    } else {
        Request::Applied
    }
}

/// SAFETY: GObject initialization provides uniquely writable aligned storage.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_viewport_init(state: *mut SurfaceResource) {
    // SAFETY: No viewport has been bound to this surface yet.
    unsafe { state.write(SurfaceResource::new()) };
}

/// SAFETY: The native surface contains the live Rust binding on its compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_viewport_is_bound(state: *const SurfaceResource) -> c_int {
    // SAFETY: This read has no effects and only observes the resource identity.
    c_int::from(!unsafe { &*state }.resource().is_null())
}

/// SAFETY: The compositor thread passes this binding's newly installed native
/// resource and its destroy handler. The binding is currently empty.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_viewport_attach(
    state: *const SurfaceResource,
    resource: Resource,
    handler: c_ulong,
) {
    // SAFETY: The destructor or surface retirement will detach these identities.
    unsafe { &*state }.attach(resource, handler);
}

/// SAFETY: The resource destructor supplies the live surface owner. A nonzero
/// return transfers the matching native handler to the caller.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_viewport_detach(
    state: *const SurfaceResource,
    resource: Resource,
) -> c_ulong {
    // SAFETY: The binding stays live on the compositor thread.
    unsafe { &*state }.detach(resource)
}

/// SAFETY: The surface emits its destroy signal while its owner is still live.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_viewport_retire(state: *const SurfaceResource) -> Resource {
    // SAFETY: No foreign effect runs before the binding is detached.
    unsafe { &*state }.retire()
}

/// SAFETY: If non-null, the surface is live on the compositor thread. The
/// setter borrows the stack rectangle during its synchronous pending-state write.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_viewport_set_source(
    surface: *mut c_void,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    set_pending: unsafe extern "C" fn(*mut c_void, *const Source) -> c_int,
) -> Request {
    if surface.is_null() {
        return Request::NoSurface;
    }
    let [x, y, width, height] = [x, y, width, height].map(|fixed| fixed as f32 / 256.0);
    let valid = x >= 0.0 && y >= 0.0 && width > 0.0 && height > 0.0;
    let unset = [x, y, width, height] == [-1.0; 4];
    if !valid && !unset {
        return Request::BadValue;
    }
    let source = Source {
        x,
        y,
        width,
        height,
    };
    // SAFETY: The setter borrows a live surface and this rectangle until it returns.
    applied(unsafe { set_pending(surface, &source) })
}

/// SAFETY: If non-null, the surface is live on the compositor thread. The
/// setter synchronously updates its native pending surface state, if present.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_viewport_set_destination(
    surface: *mut c_void,
    width: c_int,
    height: c_int,
    set_pending: unsafe extern "C" fn(*mut c_void, c_int, c_int) -> c_int,
) -> Request {
    if surface.is_null() {
        return Request::NoSurface;
    }
    if !((width > 0 && height > 0) || (width == -1 && height == -1)) {
        return Request::BadValue;
    }
    // SAFETY: The setter borrows the current surface only for this call.
    applied(unsafe { set_pending(surface, width, height) })
}
