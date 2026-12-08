// SPDX-License-Identifier: GPL-2.0-or-later
// Mutter 51.1 wp_viewport policy. Upstream notices remain in meta-wayland-viewporter.c.

use crate::surface_resource::{Resource, SurfaceResource};
use core::ffi::{c_int, c_ulong, c_void};

const _: () = {
    assert!(size_of::<SurfaceResource>() == size_of::<[usize; 2]>());
    assert!(align_of::<SurfaceResource>() == align_of::<[usize; 2]>());
};

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Source {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Snapshot {
    has_src_rect: c_int,
    src_rect: Source,
    has_dst_size: c_int,
    dst_width: c_int,
    dst_height: c_int,
}

#[repr(transparent)]
struct Pending(Snapshot);

#[repr(transparent)]
struct Applied(Snapshot);

const _: () = {
    assert!(size_of::<Snapshot>() == size_of::<[u32; 8]>());
    assert!(align_of::<Snapshot>() == align_of::<[u32; 8]>());
};

type GetPending = unsafe extern "C" fn(*mut c_void) -> *mut Pending;

#[repr(i32)]
enum Request {
    Applied,
    NoSurface,
    BadValue,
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

/// SAFETY: A non-null surface and its pending state are live on the compositor
/// thread. The native getter returns the current uniquely writable slot or null.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_viewport_set_source(
    surface: *mut c_void,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    get_pending: GetPending,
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
    // SAFETY: Validation precedes the native read. No foreign effect runs after it.
    let Some(pending) = (unsafe { get_pending(surface).as_mut() }) else {
        return Request::NoSurface;
    };
    pending.0.src_rect = Source {
        x,
        y,
        width,
        height,
    };
    pending.0.has_src_rect = 1;
    Request::Applied
}

/// SAFETY: A non-null surface and its pending state are live on the compositor
/// thread. The native getter returns the current uniquely writable slot or null.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_viewport_set_destination(
    surface: *mut c_void,
    width: c_int,
    height: c_int,
    get_pending: GetPending,
) -> Request {
    if surface.is_null() {
        return Request::NoSurface;
    }
    if !((width > 0 && height > 0) || (width == -1 && height == -1)) {
        return Request::BadValue;
    }
    // SAFETY: Validation precedes the native read. No foreign effect runs after it.
    let Some(pending) = (unsafe { get_pending(surface).as_mut() }) else {
        return Request::NoSurface;
    };
    pending.0.dst_width = width;
    pending.0.dst_height = height;
    pending.0.has_dst_size = 1;
    Request::Applied
}

/// SAFETY: GObject initialization provides uniquely writable aligned storage.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_pending_viewport_init(state: *mut Pending) {
    // SAFETY: This constructor initializes the slot before its first reset.
    unsafe { state.write(Pending(Snapshot::default())) };
}

/// SAFETY: The compositor thread owns initialized pending state.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_pending_viewport_reset(state: *mut Pending) {
    // SAFETY: The initialized storage is writable. Preserve the raw payloads.
    let pending = unsafe { &mut (*state).0 };
    pending.has_src_rect = 0;
    pending.has_dst_size = 0;
}

/// SAFETY: The resource destructor supplies its live writable pending state.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_pending_viewport_unset(state: *mut Pending) {
    // SAFETY: The initialized slot stays live during this callback-free write.
    let pending = unsafe { &mut (*state).0 };
    pending.src_rect.width = -1.0;
    pending.dst_width = -1;
    pending.has_src_rect = 1;
    pending.has_dst_size = 1;
}

/// SAFETY: The compositor provides readable source and writable target slots.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_pending_viewport_merge(from: *const Pending, to: *mut Pending) {
    // SAFETY: Copy the source before opening the writable target slot.
    let from = unsafe { (*from).0 };
    // SAFETY: The copy creates no live borrow into the source slot.
    let to = unsafe { &mut (*to).0 };
    if from.has_src_rect != 0 {
        to.src_rect = from.src_rect;
        to.has_src_rect = 1;
    }
    if from.has_dst_size != 0 {
        to.dst_width = from.dst_width;
        to.dst_height = from.dst_height;
        to.has_dst_size = 1;
    }
}

/// SAFETY: The compositor supplies live pending state for this query.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_pending_viewport_has_updates(state: *const Pending) -> c_int {
    // SAFETY: Only copy the two update flags from the initialized slot.
    let pending = unsafe { &(*state).0 };
    c_int::from(pending.has_src_rect != 0 || pending.has_dst_size != 0)
}

/// SAFETY: GObject initialization provides uniquely writable aligned storage.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_applied_viewport_init(state: *mut Applied) {
    // SAFETY: The surface does not expose its applied slot before initialization.
    unsafe { state.write(Applied(Snapshot::default())) };
}

/// SAFETY: The compositor passes live applied state on the owning thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_applied_viewport_snapshot(state: *const Applied) -> Snapshot {
    // SAFETY: Return a copy with no references to surface storage.
    unsafe { (*state).0 }
}

/// SAFETY: The compositor owns both initialized states and supplies a
/// positive integer effective XWayland buffer scale.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_viewport_normalize_xwayland(
    state: *mut Pending,
    applied: *const Applied,
    scale: c_int,
) -> c_int {
    // SAFETY: Neither state crosses a foreign effect while normalizing.
    let pending = unsafe { &mut (*state).0 };
    // SAFETY: The applied state is separate from pending state.
    let applied = unsafe { &(*applied).0 };
    let (Some(dst_width), Some(dst_height)) = (
        pending.dst_width.checked_div(scale),
        pending.dst_height.checked_div(scale),
    ) else {
        return 0;
    };
    // Mutter compares pre-normalization width presence, including stale payload.
    let has_dst_size = pending.dst_width > 0;
    let src_scale = scale as f32;
    pending.src_rect.x /= src_scale;
    pending.src_rect.y /= src_scale;
    pending.src_rect.width /= src_scale;
    pending.src_rect.height /= src_scale;
    pending.dst_width = dst_width;
    pending.dst_height = dst_height;
    c_int::from(
        has_dst_size != (applied.has_dst_size != 0)
            || (has_dst_size
                && (pending.dst_width != applied.dst_width
                    || pending.dst_height != applied.dst_height)),
    )
}

/// SAFETY: The native commit supplies initialized pending and applied states
/// at the publication phase, after any old-coordinate native reads.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_viewport_apply(pending: *const Pending, applied: *mut Applied) {
    // SAFETY: Copy pending facts without retaining a native-state borrow.
    let pending = unsafe { (*pending).0 };
    // SAFETY: Publish only selected fields while the surface slot is writable.
    let applied = unsafe { &mut (*applied).0 };
    if pending.has_src_rect != 0 {
        applied.src_rect = pending.src_rect;
        applied.has_src_rect = c_int::from(pending.src_rect.width > 0.0);
    }
    if pending.has_dst_size != 0 {
        applied.dst_width = pending.dst_width;
        applied.dst_height = pending.dst_height;
        applied.has_dst_size = c_int::from(pending.dst_width > 0);
    }
}
