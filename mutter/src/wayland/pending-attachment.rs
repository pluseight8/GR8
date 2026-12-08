// SPDX-License-Identifier: GPL-2.0-or-later
// Mutter 51.1 pending wl_surface attachment. The protocol resource and
// backend buffer use counts still belong to their native implementations.

use core::{
    ffi::{c_char, c_int, c_uint, c_ulong, c_void},
    mem::{align_of, size_of},
    ptr,
};

type Object = *mut c_void;
type ReleaseBuffer = unsafe extern "C" fn(*mut c_void);

// SAFETY: These signatures match the GLib ABI. The signal has no parameters
// beyond its instance and callback data.
unsafe extern "C" {
    fn g_object_ref(object: *mut c_void) -> *mut c_void;
    fn g_object_unref(object: *mut c_void);
    fn g_signal_connect_data(
        instance: *mut c_void,
        signal: *const c_char,
        callback: unsafe extern "C" fn(Object, Object),
        data: Object,
        destroy_data: unsafe extern "C" fn(Object, Object),
        flags: c_uint,
    ) -> c_ulong;
    fn g_signal_handler_disconnect(instance: *mut c_void, handler: c_ulong);
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct PendingOffset {
    dx: i32,
    dy: i32,
}

#[repr(C)]
struct PendingAttachment {
    buffer: *mut c_void,
    texture: *mut c_void,
    destroy_handler: c_ulong,
    attached: bool,
    offset: PendingOffset,
}

const _: () = {
    assert!(size_of::<PendingAttachment>() <= size_of::<[usize; 6]>());
    assert!(align_of::<PendingAttachment>() <= align_of::<[usize; 6]>());
};

/// # Safety
/// The caller owns the aligned storage and has cleared any previous refs and
/// observer. The storage remains at a stable address until cleared.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_pending_attachment_reset(state: *mut PendingAttachment) {
    // SAFETY: The caller has exclusive access to empty or uninitialized storage.
    unsafe {
        state.write(PendingAttachment {
            buffer: ptr::null_mut(),
            texture: ptr::null_mut(),
            destroy_handler: 0,
            attached: false,
            offset: PendingOffset::default(),
        })
    };
}

/// # Safety
/// The caller supplies live pending state on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_pending_attachment_attached(state: *const PendingAttachment) -> c_int {
    // SAFETY: Copy the flag without retaining a reference to the state.
    c_int::from(unsafe { (*state).attached })
}

/// # Safety
/// The caller supplies live pending state on the compositor thread. The result
/// is borrowed until this attachment changes or is destroyed.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_pending_attachment_buffer(state: *const PendingAttachment) -> *mut c_void {
    // SAFETY: Copy the pointer while the state owns the reference.
    unsafe { (*state).buffer }
}

/// # Safety
/// The caller supplies live pending state on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_pending_attachment_offset(
    state: *const PendingAttachment,
) -> PendingOffset {
    // SAFETY: The offset is copied from live state.
    unsafe { (*state).offset }
}

/// # Safety
/// The caller supplies live pending state on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_pending_attachment_set_offset(
    state: *mut PendingAttachment,
    dx: i32,
    dy: i32,
) {
    // SAFETY: The caller owns the state for this update.
    unsafe { (*state).offset = PendingOffset { dx, dy } };
}

/// # Safety
/// The caller supplies live pending state on the compositor thread. A nonzero
/// handler belongs to the buffer reference owned by this state.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_pending_attachment_unobserve(state: *mut PendingAttachment) {
    // SAFETY: Retire the handler ID before disconnecting. No Rust borrow of the
    // state crosses the foreign call.
    let handler = unsafe { ptr::replace(&raw mut (*state).destroy_handler, 0) };
    if handler != 0 {
        // SAFETY: A registered handler always has its owned instance.
        unsafe { g_signal_handler_disconnect((*state).buffer, handler) };
    }
}

/// # Safety
/// The caller supplies live pending state on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_pending_attachment_clear_buffer(state: *mut PendingAttachment) {
    // SAFETY: Cancel the observer before extracting its strong reference.
    unsafe { gr8_pending_attachment_unobserve(state) };
    // SAFETY: The removed pointer represents one reference if present.
    let buffer = unsafe { ptr::replace(&raw mut (*state).buffer, ptr::null_mut()) };
    if !buffer.is_null() {
        // SAFETY: No state borrow crosses release of the extracted reference.
        unsafe { g_object_unref(buffer) };
    }
}

unsafe extern "C" fn buffer_resource_destroyed(buffer: Object, data: Object) {
    let state = data.cast::<PendingAttachment>();
    // SAFETY: Only a live state with an observer on this instance can receive
    // this signal. The state disconnects before reset or destruction.
    if unsafe { (*state).buffer == buffer } {
        // SAFETY: This observer is synchronous on the compositor thread.
        unsafe { gr8_pending_attachment_clear_buffer(state) };
    }
}

// The state owns the observer, so disconnecting releases no callback data.
unsafe extern "C" fn forget_observer(_: Object, _: Object) {}

/// # Safety
/// The caller holds the state live on the compositor thread. A non-null buffer
/// is a live MetaWaylandBuffer borrowed from the Wayland resource. The attach
/// adapter disconnected the previous observer before validating the request.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_pending_attachment_attach(
    state: *mut PendingAttachment,
    buffer: *mut c_void,
    has_legacy_offset: c_int,
    dx: i32,
    dy: i32,
) {
    // SAFETY: These fields are live and the buffer argument is borrowed.
    let old_buffer = unsafe { (*state).buffer };
    if old_buffer != buffer && !buffer.is_null() {
        // SAFETY: Acquire the state's new strong reference.
        unsafe { g_object_ref(buffer) };
    }
    // SAFETY: Publish the new attachment before retiring the old reference.
    unsafe {
        (*state).attached = true;
        (*state).buffer = buffer;
        if has_legacy_offset != 0 {
            (*state).offset = PendingOffset { dx, dy };
        }
    };
    if !buffer.is_null() {
        // SAFETY: The state now owns a reference to the signal instance. GLib
        // establishes the connection without invoking the signal handler.
        let handler = unsafe {
            g_signal_connect_data(
                buffer,
                c"resource-destroyed".as_ptr(),
                buffer_resource_destroyed,
                state.cast(),
                forget_observer,
                0,
            )
        };
        // SAFETY: Nothing changed the state during signal connection.
        unsafe { (*state).destroy_handler = handler };
    }
    if old_buffer != buffer && !old_buffer.is_null() {
        // SAFETY: The old reference moved out of the state above.
        unsafe { g_object_unref(old_buffer) };
    }
}

/// # Safety
/// The caller holds the state live on the compositor thread. A non-null
/// texture is a live borrowed MetaMultiTexture.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_pending_attachment_set_texture(
    state: *mut PendingAttachment,
    texture: *mut c_void,
) {
    // SAFETY: Read the current pointer while the state owns it.
    let old_texture = unsafe { (*state).texture };
    if old_texture == texture {
        return;
    }
    if !texture.is_null() {
        // SAFETY: Acquire the state's new strong reference.
        unsafe { g_object_ref(texture) };
    }
    // SAFETY: Publish the new reference before releasing the old one.
    unsafe { (*state).texture = texture };
    if !old_texture.is_null() {
        // SAFETY: This releases the reference taken from state above.
        unsafe { g_object_unref(old_texture) };
    }
}

/// # Safety
/// The caller holds live state on the compositor thread and takes ownership
/// of the returned texture reference if present.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_pending_attachment_take_texture(
    state: *mut PendingAttachment,
) -> *mut c_void {
    // SAFETY: Move the texture reference out before returning it.
    unsafe { ptr::replace(&raw mut (*state).texture, ptr::null_mut()) }
}

/// # Safety
/// The two arguments are distinct live pending states on the compositor
/// thread. Queued buffers have been disarmed, and each owns one protocol use
/// count released by the backend callback when superseded.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_pending_attachment_merge(
    from: *mut PendingAttachment,
    to: *mut PendingAttachment,
    release_buffer: ReleaseBuffer,
) {
    // SAFETY: The committed states are live and distinct. Capture the flag
    // before inspecting the destination.
    let attached = unsafe { (*from).attached };
    // SAFETY: Preserve the inherited 32-bit offset sum, with defined wrapping
    // when client-provided offsets exceed the signed range.
    unsafe {
        (*to).offset.dx = (*to).offset.dx.wrapping_add((*from).offset.dx);
        (*to).offset.dy = (*to).offset.dy.wrapping_add((*from).offset.dy);
    }
    if !attached {
        return;
    }
    // SAFETY: These should already be disarmed by commit. Do not move an
    // observer whose callback data would still point to the source state.
    unsafe {
        gr8_pending_attachment_unobserve(from);
        gr8_pending_attachment_unobserve(to);
    }
    // SAFETY: Transfer ownership before calling backend release or unref,
    // which must not hold any Rust borrow of either state.
    let (old_buffer, old_texture) = unsafe {
        (*to).attached = true;
        let buffer = ptr::replace(&raw mut (*from).buffer, ptr::null_mut());
        let texture = gr8_pending_attachment_take_texture(from);
        (
            ptr::replace(&raw mut (*to).buffer, buffer),
            ptr::replace(&raw mut (*to).texture, texture),
        )
    };
    if !old_buffer.is_null() {
        // SAFETY: The replaced committed use and strong reference belong to
        // this operation, in the same release-before-unref order as Mutter.
        unsafe {
            release_buffer(old_buffer);
            g_object_unref(old_buffer);
        }
    }
    if !old_texture.is_null() {
        // SAFETY: The replaced texture reference belongs to this operation.
        unsafe { g_object_unref(old_texture) };
    }
}
