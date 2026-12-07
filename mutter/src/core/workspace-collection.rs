// SPDX-License-Identifier: GPL-2.0-or-later

use super::WorkspaceManagerState;
use core::cell::Cell;
use core::ffi::{c_int, c_void};
use core::ptr::null_mut;

// Matches GLib's GList. Nodes enter from GLib and return to it after unlink.
#[repr(C)]
pub(super) struct CollectionLink {
    pub(super) data: *mut c_void,
    pub(super) next: *mut Self,
    pub(super) prev: *mut Self,
}

/// Owns the canonical chain and its active workspace identity. Each linked
/// node carries a workspace reference transferred by the native constructor.
/// Only callback-free operations touch links. Native removal receives the
/// node back and releases its reference after the workspace has been retired.
#[derive(Default)]
pub(super) struct WorkspaceCollection {
    head: Cell<*mut CollectionLink>,
    active: Cell<*mut c_void>,
}

impl WorkspaceCollection {
    pub(super) fn is_empty(&self) -> bool {
        self.head.get().is_null() && self.active.get().is_null()
    }

    fn links(&self) -> impl Iterator<Item = *mut CollectionLink> + '_ {
        core::iter::successors(nonnull(self.head.get()), |&link| {
            // SAFETY: Each iterator step runs synchronously on the compositor
            // thread. Iterators stay private and cannot span a mutation.
            nonnull(unsafe { (*link).next })
        })
    }

    fn find(&self, workspace: *mut c_void) -> Option<*mut CollectionLink> {
        self.links().find(|&node| link_data(node) == workspace)
    }

    fn at(&self, position: c_int) -> Option<*mut CollectionLink> {
        self.links().nth(usize::try_from(position).ok()?)
    }

    fn insert_before(&self, link: *mut CollectionLink, next: *mut CollectionLink) {
        let prev = if next.is_null() {
            self.links().last().unwrap_or(null_mut())
        } else {
            // SAFETY: A non-null successor is a live link in this collection.
            unsafe { (*next).prev }
        };

        // SAFETY: `link` is uniquely owned and detached, while non-null
        // neighbors are exclusively managed by this collection.
        unsafe {
            (*link).next = next;
            (*link).prev = prev;
            if !next.is_null() {
                (*next).prev = link;
            }
            if prev.is_null() {
                self.head.set(link);
            } else {
                (*prev).next = link;
            }
        }
    }

    fn unlink(&self, link: *mut CollectionLink) {
        // SAFETY: The link and its non-null neighbors are live nodes exclusively
        // managed by this collection. No callback or iterator is in flight.
        unsafe {
            let prev = (*link).prev;
            let next = (*link).next;
            if prev.is_null() {
                self.head.set(next);
            } else {
                (*prev).next = next;
            }
            if !next.is_null() {
                (*next).prev = prev;
            }
            (*link).prev = null_mut();
            (*link).next = null_mut();
        }
    }
}

fn nonnull<T>(pointer: *mut T) -> Option<*mut T> {
    (!pointer.is_null()).then_some(pointer)
}

fn link_data(link: *mut CollectionLink) -> *mut c_void {
    // SAFETY: This private helper is called only with live native list links.
    unsafe { (*link).data }
}

/// SAFETY: Every entry point requires live initialized manager state on the
/// compositor thread. The borrowed public list is valid until a mutation and
/// callers may neither modify nor free its links or release their payloads.
#[unsafe(no_mangle)]
pub(super) unsafe extern "C" fn gr8_workspace_collection_list(
    state: *const WorkspaceManagerState,
) -> *mut CollectionLink {
    // SAFETY: The caller guarantees initialized state throughout this call.
    unsafe { &*state }.collection.head.get()
}

/// SAFETY: Same state lifetime and thread as `gr8_workspace_collection_list`.
#[unsafe(no_mangle)]
pub(super) unsafe extern "C" fn gr8_workspace_collection_count(
    state: *const WorkspaceManagerState,
) -> c_int {
    // SAFETY: The caller guarantees initialized state throughout this call.
    unsafe { &*state }.collection.links().count() as c_int
}

/// SAFETY: Same state lifetime and thread as `gr8_workspace_collection_list`.
#[unsafe(no_mangle)]
pub(super) unsafe extern "C" fn gr8_workspace_collection_at(
    state: *const WorkspaceManagerState,
    position: c_int,
) -> *mut c_void {
    // SAFETY: The caller guarantees initialized state throughout this call.
    unsafe { &*state }
        .collection
        .at(position)
        .map_or(null_mut(), link_data)
}

/// SAFETY: Same state lifetime and thread as `gr8_workspace_collection_list`.
#[unsafe(no_mangle)]
pub(super) unsafe extern "C" fn gr8_workspace_collection_index(
    state: *const WorkspaceManagerState,
    workspace: *mut c_void,
) -> c_int {
    // SAFETY: The caller guarantees initialized state throughout this call.
    unsafe { &*state }
        .collection
        .links()
        .position(|link| link_data(link) == workspace)
        .map_or(-1, |index| index as c_int)
}

/// SAFETY: Same state lifetime and thread as `gr8_workspace_collection_list`.
#[unsafe(no_mangle)]
pub(super) unsafe extern "C" fn gr8_workspace_collection_active(
    state: *const WorkspaceManagerState,
) -> *mut c_void {
    // SAFETY: The caller guarantees initialized state throughout this call.
    unsafe { &*state }.collection.active.get()
}

/// SAFETY: Same state lifetime and thread as `gr8_workspace_collection_list`.
/// Null clears the identity during teardown. A live collection only accepts
/// an active identity that already belongs to this manager.
#[unsafe(no_mangle)]
pub(super) unsafe extern "C" fn gr8_workspace_collection_set_active(
    state: *const WorkspaceManagerState,
    workspace: *mut c_void,
) -> c_int {
    // SAFETY: The caller guarantees initialized state throughout this call.
    let collection = unsafe { &(*state).collection };
    if !workspace.is_null() && collection.find(workspace).is_none() {
        return 0;
    }
    collection.active.set(workspace);
    1
}

/// SAFETY: Same state lifetime and thread as `gr8_workspace_collection_list`.
/// The caller transfers a detached GLib link and a reference to its new
/// workspace identity, leaving both to the collection until detachment.
#[unsafe(no_mangle)]
pub(super) unsafe extern "C" fn gr8_workspace_collection_append(
    state: *const WorkspaceManagerState,
    link: *mut CollectionLink,
) {
    // SAFETY: The caller guarantees initialized state throughout this call.
    let collection = unsafe { &(*state).collection };
    collection.insert_before(link, null_mut());
}

/// SAFETY: Same state lifetime and thread as `gr8_workspace_collection_list`.
/// A successful detachment hands both link and reference back to the caller.
#[unsafe(no_mangle)]
pub(super) unsafe extern "C" fn gr8_workspace_collection_detach(
    state: *const WorkspaceManagerState,
    workspace: *mut c_void,
) -> *mut CollectionLink {
    // SAFETY: The caller guarantees initialized state throughout this call.
    let collection = unsafe { &(*state).collection };
    if workspace == collection.active.get() {
        return null_mut();
    }
    let Some(link) = collection.find(workspace) else {
        return null_mut();
    };
    collection.unlink(link);
    link
}

/// SAFETY: Same state lifetime and thread as `gr8_workspace_collection_list`.
#[unsafe(no_mangle)]
pub(super) unsafe extern "C" fn gr8_workspace_collection_reorder(
    state: *const WorkspaceManagerState,
    workspace: *mut c_void,
    position: c_int,
) -> c_int {
    // SAFETY: The caller guarantees initialized state throughout this call.
    let collection = unsafe { &(*state).collection };
    let (Some(link), Some(destination)) = (collection.find(workspace), collection.at(position))
    else {
        return 0;
    };
    if destination != link {
        collection.unlink(link);
        let next = collection.at(position).unwrap_or(null_mut());
        collection.insert_before(link, next);
    }
    1
}
