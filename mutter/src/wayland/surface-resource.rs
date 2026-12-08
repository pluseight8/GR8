// SPDX-License-Identifier: GPL-2.0-or-later

use core::{
    cell::Cell,
    ffi::{c_ulong, c_void},
    ptr,
};

pub(super) type Resource = *mut c_void;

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
