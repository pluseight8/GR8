// SPDX-License-Identifier: GPL-2.0-or-later

use core::{
    cell::Cell,
    ffi::{c_ulong, c_void},
    ptr,
};

pub(super) type Resource = *mut c_void;

/// The primary wl_surface binding. Its destructor is the native lifetime
/// boundary, so this slot does not own a second Wayland or GObject reference.
#[repr(transparent)]
struct WlSurfaceResource(Cell<Resource>);

type Destroy = unsafe extern "C" fn(Resource);
type Install = unsafe extern "C" fn(Resource, *const c_void, *mut c_void, Destroy);
type SetUserData = unsafe extern "C" fn(Resource, *mut c_void);

/// # Safety
/// The caller lends a correctly aligned new slot in a live Wayland surface.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wl_surface_resource_init(binding: *mut WlSurfaceResource) {
    // SAFETY: The GObject constructor owns this unpublished slot.
    unsafe { binding.write(WlSurfaceResource(Cell::new(ptr::null_mut()))) };
}

/// # Safety
/// The binding is live on the compositor thread. The caller borrows the
/// returned resource only while its native association remains live.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wl_surface_resource_get(binding: &WlSurfaceResource) -> Resource {
    binding.0.get()
}

/// # Safety
/// The slot is initialized and empty. The native resource, implementation and
/// surface are live, and the callback installs the matching destroy handler.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wl_surface_resource_attach(
    binding: *mut WlSurfaceResource,
    resource: Resource,
    implementation: *const c_void,
    surface: *mut c_void,
    destroy: Destroy,
    install: Install,
) {
    // SAFETY: Publish the resource before invoking native code. No reference
    // into the slot survives the callback.
    unsafe { (*binding).0.set(resource) };
    // SAFETY: The caller lends the live native values for installation.
    unsafe { install(resource, implementation, surface, destroy) };
}

/// # Safety
/// The initialized binding is live on the compositor thread. Clearing native
/// data borrows the detached resource while its destructor is running.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wl_surface_resource_detach(
    binding: *mut WlSurfaceResource,
    set_user_data: SetUserData,
) {
    // SAFETY: Retire the resource before the effect, with no lasting borrow.
    let resource = unsafe { (*binding).0.replace(ptr::null_mut()) };
    if !resource.is_null() {
        // SAFETY: The resource remains allocated until the native destructor returns.
        unsafe { set_user_data(resource, ptr::null_mut()) };
    }
}

/// A surface's one protocol resource and its matching destroy handler.
/// The native Wayland resource stays live until its destructor detaches it.
#[repr(C)]
pub(super) struct SurfaceResource {
    resource: Cell<Resource>,
    destroy_handler: Cell<c_ulong>,
}

impl SurfaceResource {
    pub(super) const fn new() -> Self {
        Self {
            resource: Cell::new(ptr::null_mut()),
            destroy_handler: Cell::new(0),
        }
    }

    pub(super) fn resource(&self) -> Resource {
        self.resource.get()
    }

    pub(super) fn attach(&self, resource: Resource, handler: c_ulong) {
        self.destroy_handler.set(handler);
        self.resource.set(resource);
    }

    pub(super) fn detach(&self, resource: Resource) -> c_ulong {
        if self.resource.get() != resource {
            return 0;
        }
        self.resource.set(ptr::null_mut());
        self.destroy_handler.replace(0)
    }

    pub(super) fn retire(&self) -> Resource {
        self.destroy_handler.set(0);
        self.resource.replace(ptr::null_mut())
    }
}
