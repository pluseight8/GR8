// SPDX-License-Identifier: GPL-2.0-or-later
// Port of Mutter 51.1 xdg_toplevel size hints. The upstream copyright and
// license notices remain in meta-wayland-xdg-shell.c.

use core::ffi::{c_int, c_uint, c_void};
use core::mem::{align_of, size_of};

const MINIMUM: c_uint = 1;
const MAXIMUM: c_uint = 2;
const INVALID: c_uint = 4;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct ClientSize {
    width: c_int,
    height: c_int,
}

#[derive(Clone, Copy, Default)]
struct ToplevelSizeHints {
    minimum: Option<ClientSize>,
    maximum: Option<ClientSize>,
}

#[repr(C)]
struct PendingSizeHintsSnapshot {
    minimum: ClientSize,
    maximum: ClientSize,
    present: c_uint,
}

const _: () = {
    assert!(size_of::<ToplevelSizeHints>() <= size_of::<[c_int; 6]>());
    assert!(align_of::<ToplevelSizeHints>() <= align_of::<[c_int; 6]>());
};

impl ToplevelSizeHints {
    fn set(&mut self, bound: c_uint, size: ClientSize) {
        match bound {
            MINIMUM => self.minimum = Some(size),
            MAXIMUM => self.maximum = Some(size),
            _ => {}
        }
    }

    fn merge(&mut self, incoming: Self) {
        self.minimum = incoming.minimum.or(self.minimum);
        self.maximum = incoming.maximum.or(self.maximum);
    }

    fn present(&self) -> c_uint {
        (c_uint::from(self.minimum.is_some()) * MINIMUM)
            | (c_uint::from(self.maximum.is_some()) * MAXIMUM)
    }

    fn accept(&mut self, changed: c_uint, minimum: ClientSize, maximum: ClientSize) -> c_uint {
        // Zero means unlimited on that axis.
        if (maximum.width != 0 && minimum.width > maximum.width)
            || (maximum.height != 0 && minimum.height > maximum.height)
        {
            return INVALID;
        }
        if changed & MINIMUM != 0 {
            self.minimum = Some(minimum);
        }
        if changed & MAXIMUM != 0 {
            self.maximum = Some(maximum);
        }
        changed
    }

    fn updates(&self, accepted: c_uint, has_new_geometry: bool) -> c_uint {
        let accepted = accepted & (MINIMUM | MAXIMUM);
        if !has_new_geometry {
            return accepted;
        }
        accepted | self.present()
    }
}

/// # Safety
/// The surface state owns aligned storage for this callback-free reset or
/// initial write. The size pairs are plain values and have no destructor.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_pending_size_hints_reset(state: *mut ToplevelSizeHints) {
    // SAFETY: Initialization and reset own the inline storage exclusively.
    unsafe { state.write(ToplevelSizeHints::default()) };
}

/// # Safety
/// The surface state owns live storage on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_pending_size_hints_set(
    state: *mut ToplevelSizeHints,
    bound: c_uint,
    size: ClientSize,
) {
    // SAFETY: The synchronous request update calls no foreign code.
    unsafe { (*state).set(bound, size) };
}

/// # Safety
/// Both surface states own live storage on the compositor thread. The two
/// pointers may identify the same owner.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_pending_size_hints_merge(
    from: *const ToplevelSizeHints,
    to: *mut ToplevelSizeHints,
) {
    // SAFETY: Copy the source before taking exclusive access to the target.
    let incoming = unsafe { *from };
    // SAFETY: The merge updates only live storage and calls no foreign code.
    unsafe { (*to).merge(incoming) };
}

/// # Safety
/// The caller supplies live pending state on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_pending_size_hints_snapshot(
    state: *const ToplevelSizeHints,
) -> PendingSizeHintsSnapshot {
    // SAFETY: Copy the pending pairs during a synchronous call.
    let hints = unsafe { *state };
    PendingSizeHintsSnapshot {
        minimum: hints.minimum.unwrap_or_default(),
        maximum: hints.maximum.unwrap_or_default(),
        present: hints.present(),
    }
}

/// # Safety
/// The role's constructor provides exclusively writable aligned storage.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_xdg_toplevel_size_hints_init(state: *mut ToplevelSizeHints) {
    // SAFETY: Construction owns the uninitialized storage.
    unsafe { state.write(ToplevelSizeHints::default()) };
}

/// # Safety
/// The role's finalizer owns the initialized storage after callbacks have ended.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_xdg_toplevel_size_hints_finalize(state: *mut ToplevelSizeHints) {
    // SAFETY: Finalization transfers exclusive access to the owner.
    unsafe { state.drop_in_place() };
}

/// # Safety
/// The caller supplies live state for a callback-free compositor-thread update.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_xdg_toplevel_size_hints_accept(
    state: *mut ToplevelSizeHints,
    changed: c_uint,
    minimum: ClientSize,
    maximum: ClientSize,
) -> c_uint {
    // SAFETY: This synchronous update only touches the role's own storage.
    unsafe { (*state).accept(changed, minimum, maximum) }
}

type ApplySize = unsafe extern "C" fn(*mut c_void, c_int, c_int);

/// # Safety
/// The surface transaction keeps the role live and the caller keeps the window
/// live throughout both callbacks. The compositor thread owns this state.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_xdg_toplevel_size_hints_apply(
    state: *const ToplevelSizeHints,
    accepted: c_uint,
    has_new_geometry: c_int,
    window: *mut c_void,
    apply_minimum: ApplySize,
    apply_maximum: ApplySize,
) -> c_int {
    // SAFETY: Read the requested effects before the first callback. No Rust
    // borrow survives the call, and later values are read live.
    let updates = unsafe { (*state).updates(accepted, has_new_geometry != 0) };
    if updates & MINIMUM != 0 {
        // SAFETY: Copy the bound from the live role before the callback.
        let minimum = unsafe { (*state).minimum };
        if let Some(size) = minimum {
            // SAFETY: Both callback and window remain live as specified above.
            unsafe { apply_minimum(window, size.width, size.height) };
        }
    }
    if updates & MAXIMUM != 0 {
        // SAFETY: Copy the bound from the live role after applying the minimum.
        let maximum = unsafe { (*state).maximum };
        if let Some(size) = maximum {
            // SAFETY: Both callback and window remain live as specified above.
            unsafe { apply_maximum(window, size.width, size.height) };
        }
    }
    c_int::from(updates != 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn size(width: i32, height: i32) -> ClientSize {
        ClientSize { width, height }
    }

    #[test]
    fn a_partial_commit_uses_the_effective_other_bound() {
        let mut hints = ToplevelSizeHints::default();
        assert_eq!(
            hints.accept(MINIMUM | MAXIMUM, size(50, 30), size(0, 100)),
            MINIMUM | MAXIMUM
        );
        assert_eq!(hints.accept(MINIMUM, size(90, 50), size(80, 100)), INVALID);
        assert_eq!(hints.minimum, Some(size(50, 30)));
        assert_eq!(hints.maximum, Some(size(0, 100)));
        assert_eq!(hints.accept(MAXIMUM, size(60, 60), size(0, 70)), MAXIMUM);
        assert_eq!(hints.maximum, Some(size(0, 70)));
    }

    #[test]
    fn geometry_reapplies_the_last_accepted_pairs_including_explicit_zero() {
        let mut hints = ToplevelSizeHints::default();
        let unlimited = size(0, 0);
        assert_eq!(hints.updates(0, true), 0);
        assert_eq!(hints.accept(MAXIMUM, size(10, 10), unlimited), MAXIMUM);
        assert_eq!(hints.updates(0, false), 0);
        assert_eq!(hints.updates(0, true), MAXIMUM);
        assert_eq!(hints.maximum, Some(unlimited));
        assert_eq!(hints.updates(MINIMUM, true), MINIMUM | MAXIMUM);
    }

    #[test]
    fn pending_merge_preserves_distinct_bounds_and_explicit_zero() {
        let mut queued = ToplevelSizeHints::default();
        let mut incoming = ToplevelSizeHints::default();
        queued.set(MINIMUM, size(50, 30));
        incoming.set(MAXIMUM, size(500, 300));
        queued.merge(incoming);
        assert_eq!(queued.minimum, Some(size(50, 30)));
        assert_eq!(queued.maximum, Some(size(500, 300)));
        assert_eq!(incoming.present(), MAXIMUM);

        incoming.set(MINIMUM, size(0, 0));
        queued.merge(incoming);
        assert_eq!(queued.minimum, Some(size(0, 0)));
        assert_eq!(queued.present(), MINIMUM | MAXIMUM);

        // SAFETY: This test exclusively owns the inline state being reset.
        unsafe { gr8_pending_size_hints_reset(&mut incoming) };
        queued.merge(incoming);
        assert_eq!(queued.minimum, Some(size(0, 0)));
        assert_eq!(incoming.present(), 0);
    }

    #[test]
    fn maximum_is_read_after_the_minimum_callback() {
        struct Call {
            state: *mut ToplevelSizeHints,
            minimum: Option<ClientSize>,
            maximum: Option<ClientSize>,
        }

        unsafe extern "C" fn minimum(window: *mut c_void, width: c_int, height: c_int) {
            // SAFETY: The caller supplied the live test context and owns it.
            let call = unsafe { &mut *window.cast::<Call>() };
            call.minimum = Some(size(width, height));
            // SAFETY: The callback can accept a new bound on the same thread.
            unsafe {
                gr8_xdg_toplevel_size_hints_accept(
                    call.state,
                    MAXIMUM,
                    size(width, height),
                    size(400, 0),
                )
            };
        }

        unsafe extern "C" fn maximum(window: *mut c_void, width: c_int, height: c_int) {
            // SAFETY: The caller supplied the live test context and owns it.
            let call = unsafe { &mut *window.cast::<Call>() };
            call.maximum = Some(size(width, height));
        }

        let mut hints = ToplevelSizeHints::default();
        let accepted = hints.accept(MINIMUM | MAXIMUM, size(50, 30), size(500, 300));
        let mut call = Call {
            state: &raw mut hints,
            minimum: None,
            maximum: None,
        };
        // SAFETY: The context and its owner remain live throughout both callbacks.
        let changed = unsafe {
            gr8_xdg_toplevel_size_hints_apply(
                call.state,
                accepted,
                0,
                (&raw mut call).cast(),
                minimum,
                maximum,
            )
        };
        assert_eq!(changed, 1);
        assert_eq!(call.minimum, Some(size(50, 30)));
        assert_eq!(call.maximum, Some(size(400, 0)));
    }
}
