// SPDX-License-Identifier: GPL-2.0-or-later
// Transaction application order from Mutter 51.1.
// Upstream copyright and license notices remain in meta-wayland-transaction.c.

use std::ffi::{c_int, c_uint, c_void};
use std::mem::size_of;
use std::{ptr, slice};

type Surface = *mut c_void;
type Transaction = *mut c_void;
type Candidates = *mut c_void;
type Prepare = unsafe extern "C" fn(Transaction, Surface);
type Apply = unsafe extern "C" fn(Transaction, Candidates, Surface) -> c_int;
type Synchronize = unsafe extern "C" fn(Surface);
type Relation = unsafe extern "C" fn(Surface) -> Surface;

#[repr(C)]
struct SurfaceTree {
    parent: Relation,
    toplevel: Relation,
}

// SAFETY: Linux libc's qsort_r shares the qsort engine and adds a context
// argument. The context points to an immutable SurfaceTree for this call.
unsafe extern "C" {
    fn qsort_r(
        items: *mut c_void,
        count: usize,
        width: usize,
        compare: unsafe extern "C" fn(*const c_void, *const c_void, *mut c_void) -> c_int,
        context: *mut c_void,
    );
}

/// # Safety
/// The transaction pins each live surface through dispatch, and its applied
/// ancestor chain is acyclic and valid until the comparison returns.
unsafe fn is_ancestor(candidate: Surface, reference: Surface, parent: Relation) -> bool {
    // SAFETY: The queried surface and each non-null parent are live.
    let mut ancestor = unsafe { parent(reference) };
    while !ancestor.is_null() {
        if ancestor == candidate {
            return true;
        }
        // SAFETY: The preceding parent lookup returned this live surface.
        ancestor = unsafe { parent(ancestor) };
    }
    false
}

unsafe extern "C" fn compare(
    left: *const c_void,
    right: *const c_void,
    context: *mut c_void,
) -> c_int {
    // SAFETY: qsort_r supplies initialized elements and the same live tree
    // context. Native entries pin all surfaces throughout sorting.
    let (left, right) = unsafe { (*left.cast::<Surface>(), *right.cast::<Surface>()) };
    // SAFETY: The sort call lends this initialized pair of native queries.
    let tree = unsafe { &*context.cast::<SurfaceTree>() };
    // SAFETY: Both of these surfaces are live for the comparison.
    if unsafe { (tree.parent)(left) == (tree.parent)(right) } {
        return 0;
    }
    // SAFETY: The live surfaces have valid applied ancestor chains.
    if unsafe { is_ancestor(left, right, tree.parent) } {
        return 1;
    }
    // SAFETY: The live surfaces have valid applied ancestor chains.
    if unsafe { is_ancestor(right, left, tree.parent) } {
        return -1;
    }
    // SAFETY: These calls read the toplevel identities of the pinned surfaces.
    let (left, right) = unsafe { ((tree.toplevel)(left), (tree.toplevel)(right)) };
    if left.addr() < right.addr() { -1 } else { 1 }
}

/// # Safety
/// Native dispatch lends an exclusive initialized array of non-null surface
/// pointers. The transaction pins each surface and its entry until dispatch
/// returns. Effects may reenter via other transactions but cannot access the
/// local array, retire this transaction, or reuse its candidate batch.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_transaction_apply(
    transaction: Transaction,
    candidates: Candidates,
    surfaces: *mut Surface,
    count: c_uint,
    tree: &SurfaceTree,
    prepare: Prepare,
    apply: Apply,
    synchronize: Synchronize,
) {
    if count == 0 {
        return;
    }
    // SAFETY: Native dispatch supplies the private array of live surfaces.
    let surfaces = unsafe { slice::from_raw_parts_mut(surfaces, count as usize) };
    for &surface in surfaces.iter() {
        // SAFETY: The live entry is available to the native placement effect.
        unsafe { prepare(transaction, surface) };
    }

    // Keep libc's comparison order and pointer-sized elements for inherited
    // ties and incomparable keys.
    // SAFETY: The private array is writable and its pinned elements stay live
    // for the synchronous comparator.
    unsafe {
        qsort_r(
            surfaces.as_mut_ptr().cast(),
            surfaces.len(),
            size_of::<Surface>(),
            compare,
            ptr::from_ref(tree).cast_mut().cast(),
        )
    };

    let mut synchronize_after = Vec::with_capacity(surfaces.len());
    for &surface in surfaces.iter() {
        // SAFETY: The current transaction, entry and candidate batch are live.
        if unsafe { apply(transaction, candidates, surface) } != 0 {
            synchronize_after.push(surface);
        }
    }
    for surface in synchronize_after.into_iter().rev() {
        // SAFETY: Transaction entries still pin the prepared surfaces.
        unsafe { synchronize(surface) };
    }
}
