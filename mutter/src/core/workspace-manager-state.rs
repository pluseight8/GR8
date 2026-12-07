// SPDX-License-Identifier: GPL-2.0-or-later

use core::cell::Cell;
use core::ffi::{c_int, c_uint};
use core::mem::{align_of, size_of};

#[repr(C)]
#[derive(Clone, Copy, Default)]
#[cfg_attr(test, derive(Debug, PartialEq, Eq))]
struct Generations {
    activation: u64,
    lifecycle: u64,
    work_area: u64,
}

#[repr(C)]
#[derive(Clone, Copy)]
#[cfg_attr(test, derive(Debug, PartialEq, Eq))]
pub(crate) struct LayoutParameters {
    pub(crate) rows: c_int,
    pub(crate) columns: c_int,
    pub(crate) corner: c_uint,
    pub(crate) vertical: c_int,
}

#[derive(Clone, Copy)]
struct Layout {
    rows: c_int,
    columns: c_int,
    corner: c_uint,
    vertical: bool,
    overridden: bool,
}

// Inline storage in the native object is opaque and stays at the same address
// between GObject init and finalize. Mutter accesses it on the compositor thread.
pub(crate) struct WorkspaceManagerState {
    layout: Cell<Layout>,
    generations: Cell<Generations>,
}

const _: () = {
    assert!(size_of::<WorkspaceManagerState>() <= size_of::<[u64; 5]>());
    assert!(align_of::<WorkspaceManagerState>() <= align_of::<[u64; 5]>());
};

impl WorkspaceManagerState {
    fn new() -> Self {
        Self {
            layout: Cell::new(Layout {
                rows: 1,
                columns: -1,
                corner: 0,
                vertical: false,
                overridden: false,
            }),
            generations: Cell::new(Generations::default()),
        }
    }

    pub(crate) fn layout(&self) -> LayoutParameters {
        let layout = self.layout.get();
        LayoutParameters {
            rows: layout.rows,
            columns: layout.columns,
            corner: layout.corner,
            vertical: c_int::from(layout.vertical),
        }
    }

    fn advance(&self, generation: impl FnOnce(&mut Generations) -> &mut u64) -> u64 {
        let mut generations = self.generations.get();
        let counter = generation(&mut generations);
        *counter = counter.wrapping_add(1);
        let next = *counter;
        self.generations.set(generations);
        next
    }
}

/// SAFETY: The caller provides unique uninitialized, aligned inline storage.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_workspace_manager_state_init(state: *mut WorkspaceManagerState) {
    // SAFETY: GObject initialization provides the storage described above.
    unsafe { state.write(WorkspaceManagerState::new()) };
}

/// SAFETY: The caller provides the initialized storage for its only finalization.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_workspace_manager_state_finalize(state: *mut WorkspaceManagerState) {
    // SAFETY: No remaining calls or borrows can outlive GObject finalization.
    unsafe { state.drop_in_place() };
}

/// SAFETY: The state is initialized and live on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_workspace_manager_get_layout(
    state: *const WorkspaceManagerState,
) -> LayoutParameters {
    // SAFETY: The shared borrow ends before returning the by-value snapshot.
    unsafe { &*state }.layout()
}

/// SAFETY: The state is initialized and live on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_workspace_manager_update_layout(
    state: *const WorkspaceManagerState,
    update: LayoutParameters,
) -> c_int {
    // SAFETY: This borrow does not cross the GObject notification boundary.
    let state = unsafe { &*state };
    if state.layout.get().overridden {
        return 0;
    }
    state.layout.set(Layout {
        rows: update.rows,
        columns: update.columns,
        corner: update.corner,
        vertical: update.vertical != 0,
        overridden: false,
    });
    1
}

/// SAFETY: The state is initialized and live on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_workspace_manager_layout_overridden(
    state: *const WorkspaceManagerState,
) -> c_int {
    // SAFETY: The shared borrow is limited to this synchronous read.
    c_int::from(unsafe { &*state }.layout.get().overridden)
}

/// SAFETY: The state is initialized and live on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_workspace_manager_set_layout_overridden(
    state: *const WorkspaceManagerState,
    overridden: c_int,
) {
    // SAFETY: Cell mutation is confined to this callback-free operation.
    let state = unsafe { &*state };
    let mut layout = state.layout.get();
    layout.overridden = overridden != 0;
    state.layout.set(layout);
}

/// SAFETY: The state is initialized and live on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_workspace_manager_get_generations(
    state: *const WorkspaceManagerState,
) -> Generations {
    // SAFETY: C receives a copy with no borrow of the owner.
    unsafe { &*state }.generations.get()
}

/// SAFETY: The state is initialized and live on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_workspace_manager_advance_activation(
    state: *const WorkspaceManagerState,
) -> u64 {
    // SAFETY: Cell mutation is confined to this callback-free operation.
    unsafe { &*state }.advance(|generations| &mut generations.activation)
}

/// SAFETY: The state is initialized and live on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_workspace_manager_advance_lifecycle(
    state: *const WorkspaceManagerState,
) -> u64 {
    // SAFETY: Cell mutation is confined to this callback-free operation.
    unsafe { &*state }.advance(|generations| &mut generations.lifecycle)
}

/// SAFETY: The state is initialized and live on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_workspace_manager_invalidate_work_area(
    state: *const WorkspaceManagerState,
) {
    // SAFETY: Cell mutation is confined to this callback-free operation.
    unsafe { &*state }.advance(|generations| &mut generations.work_area);
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::mem::MaybeUninit;

    #[test]
    fn generates_independent_operations_across_manager_lifetimes() {
        let mut seed = 0x37a5_f413_aa51_9e13u64;
        let mut storage = MaybeUninit::<WorkspaceManagerState>::uninit();
        for _ in 0..256 {
            let owner = storage.as_mut_ptr();
            // SAFETY: Each loop starts a fresh lifetime at this aligned address.
            unsafe { gr8_workspace_manager_state_init(owner) };
            let mut expected = Generations::default();
            let mut layout = LayoutParameters {
                rows: 1,
                columns: -1,
                corner: 0,
                vertical: 0,
            };
            let mut overridden = false;
            // SAFETY: This block uses a live, freshly initialized state and
            // finishes all accesses before its matching finalization.
            unsafe {
                for _ in 0..64 {
                    assert_eq!(gr8_workspace_manager_get_generations(owner), expected);
                    assert_eq!(gr8_workspace_manager_get_layout(owner), layout);
                    assert_eq!(
                        gr8_workspace_manager_layout_overridden(owner),
                        i32::from(overridden)
                    );
                    seed ^= seed << 13;
                    seed ^= seed >> 7;
                    seed ^= seed << 17;
                    match seed % 5 {
                        0 => {
                            expected.activation += 1;
                            assert_eq!(
                                gr8_workspace_manager_advance_activation(owner),
                                expected.activation
                            );
                        }
                        1 => {
                            expected.lifecycle += 1;
                            assert_eq!(
                                gr8_workspace_manager_advance_lifecycle(owner),
                                expected.lifecycle
                            );
                        }
                        2 => {
                            expected.work_area += 1;
                            gr8_workspace_manager_invalidate_work_area(owner);
                        }
                        3 => {
                            overridden = !overridden;
                            gr8_workspace_manager_set_layout_overridden(
                                owner,
                                i32::from(overridden),
                            );
                        }
                        _ => {
                            let update = LayoutParameters {
                                rows: 1 + ((seed >> 16) % 8) as i32,
                                columns: -1,
                                corner: ((seed >> 8) % 4) as u32,
                                vertical: ((seed >> 4) % 2) as i32,
                            };
                            assert_eq!(
                                gr8_workspace_manager_update_layout(owner, update),
                                i32::from(!overridden)
                            );
                            if !overridden {
                                layout = update;
                            }
                        }
                    }
                }
                gr8_workspace_manager_state_finalize(owner);
            }
        }
    }
}
