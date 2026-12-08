// SPDX-License-Identifier: GPL-2.0-or-later
// Pending explicit synchronization ownership, ported from Mutter's
// meta-wayland-surface.c and meta-wayland-linux-drm-syncobj.c.

use core::cell::Cell;
use core::ffi::{c_int, c_void};
use core::ptr;

type Point = *mut c_void;
type CreatePoint = unsafe extern "C" fn() -> Point;

#[repr(C)]
struct PendingSyncPoints {
    acquire: Cell<Point>,
    release: Cell<Point>,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct SyncPointSnapshot {
    acquire: Point,
    release: Point,
}

const _: () = {
    assert!(size_of::<PendingSyncPoints>() == size_of::<[Point; 2]>());
    assert!(align_of::<PendingSyncPoints>() == align_of::<[Point; 2]>());
};

unsafe extern "C" {
    fn g_object_unref(object: Point);
}

impl PendingSyncPoints {
    fn snapshot(&self) -> SyncPointSnapshot {
        SyncPointSnapshot {
            acquire: self.acquire.get(),
            release: self.release.get(),
        }
    }

    fn replace(&self, points: SyncPointSnapshot) -> SyncPointSnapshot {
        SyncPointSnapshot {
            acquire: self.acquire.replace(points.acquire),
            release: self.release.replace(points.release),
        }
    }

    fn take(&self) -> SyncPointSnapshot {
        self.replace(SyncPointSnapshot {
            acquire: ptr::null_mut(),
            release: ptr::null_mut(),
        })
    }
}

impl SyncPointSnapshot {
    // SAFETY: Each populated slot in this detached pair carries one owned
    // GObject reference. The pair is no longer visible to native callbacks.
    unsafe fn unref(self) {
        for point in [self.acquire, self.release] {
            if !point.is_null() {
                unsafe { g_object_unref(point) };
            }
        }
    }
}

// SAFETY: C supplies writable, aligned storage in a surface state's
// constructor, before any use of its slots.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_pending_sync_points_init(owner: *mut PendingSyncPoints) {
    unsafe {
        owner.write(PendingSyncPoints {
            acquire: Cell::new(ptr::null_mut()),
            release: Cell::new(ptr::null_mut()),
        })
    };
}

// SAFETY: C supplies a live initialized owner on the compositor thread.
// The returned pointers borrow the objects from that owner.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_pending_sync_points_snapshot(
    owner: *const PendingSyncPoints,
) -> SyncPointSnapshot {
    unsafe { &*owner }.snapshot()
}

// SAFETY: C supplies a live initialized owner on the compositor thread.
// The constructor returns a new GObject reference and does not access this
// owner. A non-null returned point is borrowed from the owner.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_pending_sync_points_ensure(
    owner: *const PendingSyncPoints,
    release: c_int,
    create: CreatePoint,
) -> Point {
    let owner = unsafe { &*owner };
    let slot = if release != 0 {
        &owner.release
    } else {
        &owner.acquire
    };
    let point = slot.get();
    if point.is_null() {
        let point = unsafe { create() };
        slot.set(point);
        return point;
    }
    point
}

// SAFETY: The live initialized owner is used only on the compositor
// thread. Detach both fields before releasing any reference.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_pending_sync_points_clear(owner: *const PendingSyncPoints) {
    let points = unsafe { &*owner }.take();
    unsafe { points.unref() };
}

// SAFETY: Both owners are distinct, initialized, and used only on the
// compositor thread. Publish the entire pair before native finalizers run;
// no Rust references into either owner are used across an unref.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_pending_sync_points_merge(
    from: *const PendingSyncPoints,
    to: *const PendingSyncPoints,
) {
    let points = unsafe { &*from }.take();
    let previous = unsafe { &*to }.replace(points);
    unsafe { previous.unref() };
}
