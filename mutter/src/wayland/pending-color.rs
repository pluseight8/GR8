// SPDX-License-Identifier: GPL-2.0-or-later
// Mutter 51.1 pending color-management and color-representation state.

use core::{
    ffi::{c_uint, c_void},
    ptr,
};

type ColorState = *mut c_void;

const REPRESENTATION: u32 = 0b111;
const DESCRIPTION: u32 = 0b1000;

#[derive(Default)]
#[repr(C)]
struct PendingColor {
    description: ColorState,
    representation: [c_uint; 3],
    changed: u32,
}

const _: () = {
    assert!(size_of::<PendingColor>() == size_of::<ColorState>() + size_of::<[u32; 4]>());
    assert!(align_of::<PendingColor>() == align_of::<ColorState>());
};

// SAFETY: These signatures match the GLib GObject ABI.
unsafe extern "C" {
    fn g_object_ref(object: ColorState) -> ColorState;
    fn g_object_unref(object: ColorState);
}

impl PendingColor {
    fn updates(&self) -> impl Iterator<Item = (usize, c_uint)> {
        self.representation
            .into_iter()
            .enumerate()
            .filter(|(index, _)| self.changed & (1 << index) != 0)
    }
}

/// # Safety
/// The caller supplies correctly aligned, uninitialized storage.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_pending_color_init(state: *mut PendingColor) {
    // SAFETY: The GObject constructor lends the slot exclusively.
    unsafe { state.write(PendingColor::default()) };
}

/// # Safety
/// The initialized owner is live on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_pending_color_clear(state: *mut PendingColor) {
    // SAFETY: Replace the state before any finalizer can reenter.
    let previous = unsafe { state.replace(PendingColor::default()) };
    if !previous.description.is_null() {
        // SAFETY: The removed pointer represents one strong GObject reference.
        unsafe { g_object_unref(previous.description) };
    }
}

/// # Safety
/// The compositor lends this initialized owner exclusively and supplies a
/// representation field index declared at the C boundary.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_pending_color_set_field(
    state: &mut PendingColor,
    field: c_uint,
    value: c_uint,
) {
    state.representation[field as usize] = value;
    state.changed |= 1 << field;
}

/// # Safety
/// The compositor lends this initialized owner exclusively.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_pending_color_unset_representation(state: &mut PendingColor) {
    state.representation = [0; 3];
    state.changed |= REPRESENTATION;
}

/// # Safety
/// The compositor lends distinct initialized owners.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_pending_color_merge_representation(
    from: &PendingColor,
    to: &mut PendingColor,
) {
    for (index, value) in from.updates() {
        to.representation[index] = value;
    }
    to.changed |= from.changed & REPRESENTATION;
}

/// # Safety
/// The owner and the three distinct, initialized enum slots are live on the
/// compositor thread. Each C enum uses the checked unsigned-int storage.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_pending_color_apply_representation(
    state: &PendingColor,
    premult: &mut c_uint,
    coefficients: &mut c_uint,
    chroma: &mut c_uint,
) {
    let mut fields = [premult, coefficients, chroma];
    for (index, value) in state.updates() {
        *fields[index] = value;
    }
}

// SAFETY: The slot owns its current reference. A non-null replacement either
// comes with an independent strong reference or is kept alive by its caller.
unsafe fn set_description(slot: *mut ColorState, value: ColorState) {
    // SAFETY: The caller lends a live slot on the compositor thread.
    if unsafe { slot.read() } == value {
        return;
    }
    if !value.is_null() {
        // SAFETY: Retain the live replacement before dropping the old object.
        unsafe { g_object_ref(value) };
    }
    // SAFETY: Replace the live slot, including any update during ref().
    let previous = unsafe { slot.replace(value) };
    if !previous.is_null() {
        // SAFETY: No state borrow crosses release of the extracted reference.
        unsafe { g_object_unref(previous) };
    }
}

/// # Safety
/// The initialized owner and replacement GObject are live on the compositor
/// thread. A null replacement represents an explicit reset.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_pending_color_set_description(
    state: *mut PendingColor,
    color: ColorState,
) {
    // SAFETY: Publish the flag before an old object's retirement.
    unsafe {
        (*state).changed |= DESCRIPTION;
        set_description(&raw mut (*state).description, color);
    }
}

/// # Safety
/// Both initialized owners are distinct and live on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_pending_color_merge_description(
    from: *mut PendingColor,
    to: *mut PendingColor,
) {
    // SAFETY: Inspect the source without borrowing it across retirement.
    if unsafe { (*from).changed } & DESCRIPTION == 0 {
        return;
    }
    // SAFETY: Move the owned reference and publish its destination first.
    let previous = unsafe {
        let value = ptr::replace(&raw mut (*from).description, ptr::null_mut());
        (*to).changed |= DESCRIPTION;
        ptr::replace(&raw mut (*to).description, value)
    };
    if !previous.is_null() {
        // SAFETY: The replaced reference is no longer visible to callbacks.
        unsafe { g_object_unref(previous) };
    }
}

/// # Safety
/// The live owner and the distinct applied slot belong to the compositor
/// thread. Both keep their GObjects valid for the duration of the update.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_pending_color_apply_description(
    state: *const PendingColor,
    applied: *mut ColorState,
) {
    // SAFETY: Copy the pending value before calling into GObject.
    if unsafe { (*state).changed } & DESCRIPTION != 0 {
        // SAFETY: Both owners are live and the output owns its current reference.
        unsafe { set_description(applied, (*state).description) };
    }
}
