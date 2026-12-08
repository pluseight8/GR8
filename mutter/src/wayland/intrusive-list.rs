// SPDX-License-Identifier: GPL-2.0-or-later
// Intrusive list operations for the retained libwayland node layout.

#[repr(C)]
pub(super) struct Link {
    pub(super) prev: *mut Link,
    pub(super) next: *mut Link,
}

// SAFETY: The caller owns a stable, writable node.
pub(super) unsafe fn initialize(link: *mut Link) {
    // SAFETY: A self-linked node is either an empty list or a detached node.
    unsafe {
        link.write(Link {
            prev: link,
            next: link,
        });
    }
}

// SAFETY: The link is in a live Wayland list on the compositor thread.
pub(super) unsafe fn detach(link: *mut Link) {
    // SAFETY: Both neighbours belong to the same live list.
    unsafe {
        (*(*link).prev).next = (*link).next;
        (*(*link).next).prev = (*link).prev;
        initialize(link);
    }
}

// SAFETY: The two lists are distinct and pending is nonempty.
pub(super) unsafe fn splice_after(after: *mut Link, pending: *mut Link) {
    // SAFETY: Both heads and the surrounding nodes are stable during transfer.
    unsafe {
        let successor = (*after).next;
        let first = (*pending).next;
        let last = (*pending).prev;
        (*after).next = first;
        (*first).prev = after;
        (*last).next = successor;
        (*successor).prev = last;
        initialize(pending);
    }
}
