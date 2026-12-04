// SPDX-License-Identifier: GPL-2.0-or-later
// Port of default focus candidate selection from Mutter 51.1 workspace.c.
// The original copyright and license notices are retained in workspace.c.

use core::ffi::{c_int, c_void};

#[repr(C)]
struct ListNode {
    data: *mut c_void,
    next: *const ListNode,
    previous: *const ListNode,
}

fn select_candidate<T>(candidates: impl IntoIterator<Item = (T, c_int)>) -> Option<T> {
    let mut fallback = None;
    for (candidate, priority) in candidates {
        match priority {
            1 => return Some(candidate),
            2 if fallback.is_none() => fallback = Some(candidate),
            _ => {}
        }
    }
    fallback
}

/// # Safety
///
/// The caller owns an acyclic, readable GList of live candidates and supplies
/// a synchronous classification callback. The callback and any functions it
/// invokes must preserve the list, candidates and context through this call.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_choose_focus(
    mut entry: *const ListNode,
    classify: unsafe extern "C" fn(*mut c_void, *mut c_void) -> c_int,
    context: *mut c_void,
) -> *mut c_void {
    let candidates = core::iter::from_fn(|| {
        if entry.is_null() {
            return None;
        }
        // SAFETY: C provides a live GLib list. Read both fields before calling
        // the classifier. Keep no Rust references across the callback.
        let (candidate, next) = unsafe { ((*entry).data, (*entry).next) };
        entry = next;
        // SAFETY: The callback reads a live window and call-local C context.
        Some((candidate, unsafe { classify(candidate, context) }))
    });
    select_candidate(candidates).unwrap_or(core::ptr::null_mut())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn primary_precedes_all_fallbacks_and_older_primaries() {
        let candidates = [(0, 0), (1, 2), (2, 1), (3, 1), (4, 2)];
        assert_eq!(select_candidate(candidates), Some(2));
    }

    #[test]
    fn earliest_fallback_wins_if_no_primary_is_eligible() {
        assert_eq!(select_candidate([(0, 0), (1, 2), (2, 2)]), Some(1));
        assert_eq!(select_candidate([(0, 0)]), None);
        assert_eq!(select_candidate::<u32>([]), None);
    }
}
