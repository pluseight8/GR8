// SPDX-License-Identifier: GPL-2.0-or-later
// Mutter 51.1 wl_surface buffer scale and transform ownership.

use core::ffi::c_int;

const NORMAL_TRANSFORM: c_int = 0;
const UNSET_TRANSFORM: c_int = -1;

#[repr(C)]
#[derive(Clone, Copy)]
struct Pending {
    scale: c_int,
    transform: c_int,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Snapshot {
    scale: c_int,
    transform: c_int,
}

#[repr(C)]
struct SurfaceMapping {
    applied: Snapshot,
    committed_scale: c_int,
}

const _: () = {
    assert!(size_of::<Pending>() == size_of::<[c_int; 2]>());
    assert!(align_of::<Pending>() == align_of::<c_int>());
    assert!(size_of::<SurfaceMapping>() == size_of::<[c_int; 3]>());
    assert!(align_of::<SurfaceMapping>() == align_of::<c_int>());
};

/// SAFETY: The native state provides uniquely writable aligned storage.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_pending_buffer_mapping_reset(pending: *mut Pending) {
    // SAFETY: Both fields are plain values, so reset also initializes the slot.
    unsafe {
        pending.write(Pending {
            scale: 0,
            transform: UNSET_TRANSFORM,
        })
    };
}

/// SAFETY: The native handler passes its live pending slot and validated scale.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_pending_buffer_mapping_set_scale(pending: *mut Pending, scale: c_int) {
    // SAFETY: The native caller owns the pending slot on the compositor thread.
    unsafe { (*pending).scale = scale };
}

/// SAFETY: The native handler passes its live pending slot and validated transform.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_pending_buffer_mapping_set_transform(
    pending: *mut Pending,
    transform: c_int,
) {
    // SAFETY: The native caller owns the pending slot on the compositor thread.
    unsafe { (*pending).transform = transform };
}

/// SAFETY: The compositor provides readable source and writable target slots.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_pending_buffer_mapping_merge(from: *const Pending, to: *mut Pending) {
    // SAFETY: Copy the source before opening the writable target slot.
    let from = unsafe { *from };
    // SAFETY: The copy creates no live borrow into the source slot.
    let to = unsafe { &mut *to };
    if from.scale > 0 {
        to.scale = from.scale;
    }
    if from.transform != UNSET_TRANSFORM {
        to.transform = from.transform;
    }
}

/// SAFETY: Surface creation supplies uniquely writable aligned storage.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_surface_buffer_mapping_init(state: *mut SurfaceMapping) {
    // SAFETY: The initialized mapping belongs to the new Wayland resource.
    unsafe {
        state.write(SurfaceMapping {
            applied: Snapshot {
                scale: 1,
                transform: NORMAL_TRANSFORM,
            },
            committed_scale: 1,
        })
    };
}

/// SAFETY: The compositor supplies live surface and pending slots at commit entry.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_surface_buffer_mapping_commit(
    state: *mut SurfaceMapping,
    pending: *const Pending,
) {
    // SAFETY: These initialized slots are independent and no effects run here.
    unsafe {
        if (*pending).scale > 0 {
            (*state).committed_scale = (*pending).scale;
        }
    }
}

/// SAFETY: The native size validator reads its live surface slot.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_surface_buffer_mapping_committed_scale(
    state: *const SurfaceMapping,
) -> c_int {
    // SAFETY: Return the current committed scale by value.
    unsafe { (*state).committed_scale }
}

/// SAFETY: The compositor supplies live slots before effective scale is selected.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_surface_buffer_mapping_apply_transform(
    state: *mut SurfaceMapping,
    pending: *const Pending,
) {
    // SAFETY: These initialized slots are independent and no effects run here.
    unsafe {
        if (*pending).transform != UNSET_TRANSFORM {
            (*state).applied.transform = (*pending).transform;
        }
    }
}

/// SAFETY: The compositor supplies live slots while applying a native Wayland commit.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_surface_buffer_mapping_apply_client_scale(
    state: *mut SurfaceMapping,
    pending: *const Pending,
) {
    // SAFETY: These initialized slots are independent and no effects run here.
    unsafe {
        if (*pending).scale > 0 {
            (*state).applied.scale = (*pending).scale;
        }
    }
}

/// SAFETY: The owner remains live after obtaining the effective XWayland scale.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_surface_buffer_mapping_refresh_xwayland_scale(
    state: *mut SurfaceMapping,
    scale: c_int,
) {
    // SAFETY: Only the effective scale changes, leaving the client commit intact.
    unsafe { (*state).applied.scale = scale };
}

/// SAFETY: The compositor passes live applied state on the owning thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_surface_buffer_mapping_snapshot(state: *const SurfaceMapping) -> Snapshot {
    // SAFETY: Return a copy with no reference to native surface storage.
    unsafe { (*state).applied }
}
