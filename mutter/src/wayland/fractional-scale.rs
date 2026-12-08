// SPDX-License-Identifier: GPL-2.0-or-later
// Mutter 51.1 fractional-scale binding. Upstream notices remain in meta-wayland-fractional-scale.c.

use core::{
    cell::Cell,
    ffi::{c_int, c_uint, c_ulong, c_void},
    ptr,
};

type Resource = *mut c_void;

// SAFETY: Linux libm provides this signature for all double values.
#[link(name = "m")]
unsafe extern "C" {
    safe fn round(value: f64) -> f64;
}

#[repr(C)]
struct FractionalScale {
    resource: Cell<Resource>,
    destroy_handler: Cell<c_ulong>,
    last_scale: Cell<f64>,
}

const _: () = {
    assert!(size_of::<FractionalScale>() <= size_of::<[f64; 3]>());
    assert!(align_of::<FractionalScale>() <= align_of::<[f64; 3]>());
};

/// SAFETY: Surface initialization provides uniquely writable aligned storage.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_fractional_scale_init(state: *mut FractionalScale) {
    // SAFETY: This surface has not registered a fractional-scale resource yet.
    unsafe {
        state.write(FractionalScale {
            resource: Cell::new(ptr::null_mut()),
            destroy_handler: Cell::new(0),
            last_scale: Cell::new(0.0),
        });
    }
}

/// SAFETY: The native surface contains the live Rust owner on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_fractional_scale_is_bound(state: *const FractionalScale) -> c_int {
    // SAFETY: The resource identity remains owned by this binding.
    c_int::from(!unsafe { &*state }.resource.get().is_null())
}

/// SAFETY: The native binding provides a new resource and its destroy handler.
/// The live owner has no bound resource and the compositor thread owns the pair.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_fractional_scale_attach(
    state: *const FractionalScale,
    resource: Resource,
    handler: c_ulong,
) {
    // SAFETY: The registered resource remains live until a detach or retire call.
    let owner = unsafe { &*state };
    owner.last_scale.set(0.0);
    owner.destroy_handler.set(handler);
    owner.resource.set(resource);
}

/// SAFETY: The native destructor provides the live surface owner and resource
/// being destroyed. A returned handler transfers to the native caller.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_fractional_scale_detach(
    state: *const FractionalScale,
    resource: Resource,
) -> c_ulong {
    // SAFETY: The compositor thread exclusively sequences these transitions.
    let owner = unsafe { &*state };
    if owner.resource.get() != resource {
        return 0;
    }
    owner.resource.set(ptr::null_mut());
    owner.destroy_handler.replace(0)
}

/// SAFETY: The native surface is emitting its destroy signal. Its live
/// resource, if any, is returned so the adapter can clear the user data.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_fractional_scale_retire(state: *const FractionalScale) -> Resource {
    // SAFETY: No foreign effect runs before the binding is detached.
    let owner = unsafe { &*state };
    owner.destroy_handler.set(0);
    owner.resource.replace(ptr::null_mut())
}

/// SAFETY: The live surface remains on its compositor thread. The scale is a
/// finite monitor scale representable in protocol units. The emitter consumes
/// the current resource synchronously, with no later use of the owner here.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_fractional_scale_publish(
    state: *const FractionalScale,
    scale: f64,
    send: unsafe extern "C" fn(Resource, c_uint),
) {
    let resource = {
        // SAFETY: This calculation and publication do not run native effects.
        let owner = unsafe { &*state };
        let resource = owner.resource.get();
        let epsilon = f64::from(f32::EPSILON);
        if resource.is_null()
            || scale.abs() < epsilon
            || (scale - owner.last_scale.get()).abs() < epsilon
        {
            return;
        }
        owner.last_scale.set(scale);
        resource
    };
    // SAFETY: The binding hasn't changed since it was read. The send may
    // reenter, so the current publication is recorded before calling it.
    unsafe { send(resource, round(scale * 120.0) as c_int as c_uint) };
}
