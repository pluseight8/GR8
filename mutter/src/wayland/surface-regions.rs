// SPDX-License-Identifier: GPL-2.0-or-later
// SPDX-FileCopyrightText: 2012, 2013 Intel Corporation
// SPDX-FileCopyrightText: 2013–2017 Red Hat, Inc.
// Pending region policy ported from Mutter meta-wayland-surface.c.

use core::{
    ffi::{c_int, c_uint, c_void},
    mem::{align_of, size_of},
    ptr::{self, addr_of_mut},
};

type Region = *mut c_void;
type Surface = *mut c_void;

/// Mtk operations have process lifetime. The table keeps the freestanding
/// placement object independent of the Mtk linker symbols.
#[repr(C)]
pub(super) struct RegionOps {
    create: unsafe extern "C" fn() -> Region,
    unref: unsafe extern "C" fn(Region),
    retain: unsafe extern "C" fn(Region) -> Region,
    copy: unsafe extern "C" fn(*const c_void) -> Region,
    union: unsafe extern "C" fn(Region, *const c_void),
    union_rectangle: unsafe extern "C" fn(Region, *const c_void),
    is_empty: unsafe extern "C" fn(*const c_void) -> c_int,
    downscale: unsafe extern "C" fn(Region, c_int) -> Region,
}

#[repr(C)]
struct Pending {
    surface_damage: Region,
    buffer_damage: Region,
    input: Region,
    opaque: Region,
    blur: Region,
    ops: &'static RegionOps,
    updates: c_uint,
}

const _: () = {
    assert!(size_of::<Pending>() <= size_of::<[usize; 8]>());
    assert!(align_of::<Pending>() <= align_of::<usize>());
};

const INPUT: c_uint = 0;
const OPAQUE: c_uint = 1;
const BLUR: c_uint = 2;

unsafe fn clear(slot: *mut Region, ops: &RegionOps) {
    // SAFETY: Each live slot owns one reference. Clear it before unref.
    let old = unsafe { slot.replace(ptr::null_mut()) };
    if !old.is_null() {
        unsafe { (ops.unref)(old) };
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_pending_surface_regions_init(
    storage: *mut c_void,
    ops: &'static RegionOps,
) {
    // SAFETY: C supplies aligned uninitialized or previously cleared storage
    // and a process-lifetime table matching the native Mtk API.
    unsafe {
        storage.cast::<Pending>().write(Pending {
            surface_damage: (ops.create)(),
            buffer_damage: (ops.create)(),
            input: ptr::null_mut(),
            opaque: ptr::null_mut(),
            blur: ptr::null_mut(),
            ops,
            updates: 0,
        });
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_pending_surface_regions_clear(storage: *mut c_void) {
    let state = storage.cast::<Pending>();
    // SAFETY: C owns the initialized state on the compositor thread. No Rust
    // reference to a state or an Mtk region is held across a native operation.
    unsafe {
        let ops = (*state).ops;
        clear(addr_of_mut!((*state).surface_damage), ops);
        clear(addr_of_mut!((*state).buffer_damage), ops);
        clear(addr_of_mut!((*state).input), ops);
        clear(addr_of_mut!((*state).opaque), ops);
        clear(addr_of_mut!((*state).blur), ops);
        (*state).updates = 0;
    }
}

unsafe fn merge_union(slot: *mut Region, source: Region, ops: &RegionOps) {
    // SAFETY: Both states own their native references, which may alias.
    let target = unsafe { slot.read() };
    // Mutter passes explicit null updates to Mtk here. Mtk diagnoses null and
    // leaves a finite destination unchanged or returns a null retained handle.
    if target.is_null() {
        unsafe { slot.write((ops.retain)(source)) };
    } else {
        unsafe { (ops.union)(target, source) };
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_pending_surface_regions_merge(from: *const c_void, to: *mut c_void) {
    let from = from.cast::<Pending>();
    let to = to.cast::<Pending>();
    // SAFETY: Transaction callers keep distinct initialized states live and
    // use the same Mtk table. Shared regions are handled by Mtk refcounting.
    unsafe {
        let ops = (*to).ops;
        (ops.union)((*to).surface_damage, (*from).surface_damage);
        (ops.union)((*to).buffer_damage, (*from).buffer_damage);
        if (*from).updates & (1 << INPUT) != 0 {
            merge_union(addr_of_mut!((*to).input), (*from).input, ops);
            (*to).updates |= 1 << INPUT;
        }
        if (*from).updates & (1 << OPAQUE) != 0 {
            merge_union(addr_of_mut!((*to).opaque), (*from).opaque, ops);
            (*to).updates |= 1 << OPAQUE;
        }
        if (*from).updates & (1 << BLUR) != 0 {
            clear(addr_of_mut!((*to).blur), ops);
            if !(*from).blur.is_null() {
                (*to).blur = (ops.retain)((*from).blur);
            }
            (*to).updates |= 1 << BLUR;
        }
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_pending_surface_regions_set(
    storage: *mut c_void,
    kind: c_uint,
    region: *const c_void,
) {
    let state = storage.cast::<Pending>();
    // SAFETY: C passes initialized state and a nullable region borrowed from
    // the request resource, whose ownership is independent of the state.
    unsafe {
        let (slot, update) = match kind {
            INPUT => (addr_of_mut!((*state).input), 1 << INPUT),
            OPAQUE => (addr_of_mut!((*state).opaque), 1 << OPAQUE),
            BLUR => (addr_of_mut!((*state).blur), 1 << BLUR),
            _ => return,
        };
        let ops = (*state).ops;
        clear(slot, ops);
        if !region.is_null() {
            slot.write((ops.copy)(region));
        }
        (*state).updates |= update;
    }
}

#[repr(C)]
struct Rectangle {
    x: c_int,
    y: c_int,
    width: c_int,
    height: c_int,
}

#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_pending_surface_regions_damage(
    storage: *mut c_void,
    buffer_coordinates: c_int,
    x: c_int,
    y: c_int,
    width: c_int,
    height: c_int,
) {
    let state = storage.cast::<Pending>();
    let rect = Rectangle {
        x,
        y,
        width,
        height,
    };
    // SAFETY: Initialized state owns both damage regions. Mtk borrows the
    // C-layout rectangle only for this call.
    unsafe {
        let region = if buffer_coordinates != 0 {
            (*state).buffer_damage
        } else {
            (*state).surface_damage
        };
        ((*state).ops.union_rectangle)(region, ptr::from_ref(&rect).cast());
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_pending_surface_regions_get_damage(
    storage: *const c_void,
    surface_out: *mut Region,
    buffer_out: *mut Region,
) -> c_int {
    let state = storage.cast::<Pending>();
    // SAFETY: C supplies valid optional outputs and uses the returned borrowed
    // handles synchronously while the initialized state still owns them.
    unsafe {
        let ops = (*state).ops;
        let surface = (*state).surface_damage;
        let buffer = (*state).buffer_damage;
        if !surface_out.is_null() {
            surface_out.write(surface);
        }
        if !buffer_out.is_null() {
            buffer_out.write(buffer);
        }
        ((ops.is_empty)(surface) == 0 || (ops.is_empty)(buffer) == 0).into()
    }
}

unsafe fn replace_applied(slot: *mut Region, update: Region, ops: &RegionOps) {
    // SAFETY: The pending state owns a reference independent of the applied
    // slot, including when both handles point to the same Mtk allocation.
    unsafe {
        clear(slot, ops);
        if !update.is_null() {
            slot.write((ops.retain)(update));
        }
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_pending_surface_regions_apply(
    storage: *const c_void,
    opaque: *mut Region,
    blur: *mut Region,
    input: *mut Region,
    surface: Surface,
    input_scale: unsafe extern "C" fn(Surface) -> c_int,
) {
    let state = storage.cast::<Pending>();
    // SAFETY: C keeps the pending state and surface live for the duration.
    // The applied slots are distinct, initialized, and own any old handles.
    // The scale callback reads the active surface scale synchronously.
    unsafe {
        let ops = (*state).ops;
        if (*state).updates & (1 << OPAQUE) != 0 {
            replace_applied(opaque, (*state).opaque, ops);
        }
        if (*state).updates & (1 << BLUR) != 0 {
            replace_applied(blur, (*state).blur, ops);
        }
        if (*state).updates & (1 << INPUT) != 0 {
            clear(input, ops);
            let update = (*state).input;
            if !update.is_null() {
                let scale = input_scale(surface);
                // Rootless XWayland computes its input region at scale one.
                input.write(if scale > 1 {
                    (ops.downscale)(update, scale)
                } else {
                    (ops.retain)(update)
                });
            }
        }
    }
}
