// SPDX-License-Identifier: GPL-2.0-or-later
// Mutter 51.1 startup launch policy. Upstream notices remain in meta-launch-context.c.

use core::{
    cell::Cell,
    ffi::{c_char, c_int, c_void},
    ptr,
};

type Object = *mut c_void;

// SAFETY: These signatures match the GLib and GObject APIs.
unsafe extern "C" {
    fn g_free(memory: *mut c_void);
    fn g_object_ref(object: Object) -> Object;
    fn g_object_unref(object: Object);
}

struct ObjectRef(Object);

impl ObjectRef {
    // SAFETY: A non-null argument is a live GObject on the calling thread.
    unsafe fn retain(object: Object) -> Option<Self> {
        if object.is_null() {
            return None;
        }
        // SAFETY: The object is live and retaining returns another owning reference.
        Some(Self(unsafe { g_object_ref(object) }))
    }
}

impl Drop for ObjectRef {
    #[inline(always)]
    fn drop(&mut self) {
        // SAFETY: This guard owns one GObject reference.
        unsafe { g_object_unref(self.0) };
    }
}

struct LaunchContext {
    workspace: Cell<Object>,
    timestamp: Cell<u32>,
}

const _: () = {
    assert!(size_of::<LaunchContext>() == size_of::<[usize; 2]>());
    assert!(align_of::<LaunchContext>() == align_of::<[usize; 2]>());
};

#[repr(C)]
struct Services {
    workspace_index: unsafe extern "C" fn(Object) -> c_int,
    try_x11: Option<unsafe extern "C" fn(Object, Object, u32, c_int) -> *mut c_char>,
    new_id: unsafe extern "C" fn() -> *mut c_char,
    application_id: unsafe extern "C" fn(Object) -> *const c_char,
    notification: unsafe extern "C" fn(Object) -> Object,
    create_sequence:
        unsafe extern "C" fn(Object, Object, *const c_char, *const c_char, u32, c_int) -> Object,
    add_sequence: unsafe extern "C" fn(Object, Object),
    lookup_sequence: unsafe extern "C" fn(Object, *const c_char) -> Object,
    complete_sequence: unsafe extern "C" fn(Object),
    remove_sequence: unsafe extern "C" fn(Object, Object),
}

/// SAFETY: GObject initialization provides uniquely writable aligned storage.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_launch_context_init(state: *mut LaunchContext) {
    // SAFETY: Construct properties have not been set yet.
    unsafe {
        state.write(LaunchContext {
            workspace: Cell::new(ptr::null_mut()),
            timestamp: Cell::new(0),
        });
    }
}

/// SAFETY: The native context retains initialized storage until retirement finishes.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_launch_context_finalize(state: *const LaunchContext) {
    // SAFETY: The workspace is detached before releasing the owning reference.
    let workspace = unsafe { &*state }.workspace.replace(ptr::null_mut());
    if !workspace.is_null() {
        drop(ObjectRef(workspace));
    }
}

/// SAFETY: The context is live on the calling thread. The result is borrowed.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_launch_context_get_workspace(state: *const LaunchContext) -> Object {
    // SAFETY: No foreign effect runs during the property read.
    unsafe { &*state }.workspace.get()
}

/// SAFETY: The context and the validated native workspace are live on this thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_launch_context_set_workspace(
    state: *const LaunchContext,
    workspace: Object,
) {
    // SAFETY: The retained workspace is published before dropping the old reference.
    let owner = unsafe { &*state };
    if owner.workspace.get() != workspace {
        // SAFETY: This workspace is a validated live GObject.
        let previous = owner.workspace.replace(unsafe { g_object_ref(workspace) });
        if !previous.is_null() {
            drop(ObjectRef(previous));
        }
    }
}

/// SAFETY: The context is live on the calling thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_launch_context_get_timestamp(state: *const LaunchContext) -> u32 {
    // SAFETY: Reading the timestamp does not invoke native effects.
    unsafe { &*state }.timestamp.get()
}

/// SAFETY: The context is live on the calling thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_launch_context_set_timestamp(state: *const LaunchContext, timestamp: u32) {
    // SAFETY: Updating the timestamp does not invoke native effects.
    unsafe { &*state }.timestamp.set(timestamp);
}

/// SAFETY: The GAppLaunchContext remains live through the synchronous dispatch.
/// The display and optional application info are live GObjects. Returned IDs
/// use GLib allocation. The services borrow all GObjects except the new sequence's
/// full reference, which is consumed here.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_launch_context_startup_id(
    state: *const LaunchContext,
    display: Object,
    info: Object,
    services: &Services,
) -> *mut c_char {
    // SAFETY: The context owns the settings and pins the supplied display while
    // dispatching. Workspace index is a non-emitting read of the retained workspace.
    unsafe {
        let owner = &*state;
        let Some(display) = ObjectRef::retain(display) else {
            return ptr::null_mut();
        };
        let workspace = owner.workspace.get();
        let workspace_idx = if workspace.is_null() {
            -1
        } else {
            (services.workspace_index)(workspace)
        };

        if let Some(try_x11) = services.try_x11 {
            let id = try_x11(display.0, info, owner.timestamp.get(), workspace_idx);
            if !id.is_null() {
                return id;
            }
        }

        let id = (services.new_id)();
        let application_id = (services.application_id)(info);
        let Some(notification) = ObjectRef::retain((services.notification)(display.0)) else {
            g_free(id.cast());
            return ptr::null_mut();
        };
        let sequence = ObjectRef((services.create_sequence)(
            display.0,
            info,
            id,
            application_id,
            owner.timestamp.get(),
            workspace_idx,
        ));
        (services.add_sequence)(notification.0, sequence.0);
        id
    }
}

/// SAFETY: The display is live and `id` stays readable during lookup. The
/// registry and lookup results are borrowed native objects until retained.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_launch_context_failed(
    display: Object,
    id: *const c_char,
    services: &Services,
) {
    if display.is_null() {
        return;
    }
    // SAFETY: Retain the interfaces whose owners can change during completion.
    unsafe {
        let Some(notification) = ObjectRef::retain((services.notification)(display)) else {
            return;
        };
        let Some(sequence) = ObjectRef::retain((services.lookup_sequence)(notification.0, id))
        else {
            return;
        };
        (services.complete_sequence)(sequence.0);
        (services.remove_sequence)(notification.0, sequence.0);
    }
}
