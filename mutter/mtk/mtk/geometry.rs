// SPDX-License-Identifier: LGPL-2.0-or-later
// Copyright (C) 2023 Red Hat
//
// Derived from mtk-rectangle.h and mtk-rectangle.c in Mutter 51.1.
// The original license notices remain in those files.

use core::ffi::c_int;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Rectangle {
    pub(crate) x: c_int,
    pub(crate) y: c_int,
    pub(crate) width: c_int,
    pub(crate) height: c_int,
}

impl Rectangle {
    // Intermediate edges can extend beyond the range of a C int.
    pub(crate) fn right(self) -> i64 {
        i64::from(self.x) + i64::from(self.width)
    }

    pub(crate) fn bottom(self) -> i64 {
        i64::from(self.y) + i64::from(self.height)
    }

    pub(crate) fn overlaps_horizontally(self, other: Self) -> bool {
        i64::from(self.x) < other.right() && i64::from(other.x) < self.right()
    }

    pub(crate) fn overlaps_vertically(self, other: Self) -> bool {
        i64::from(self.y) < other.bottom() && i64::from(other.y) < self.bottom()
    }

    pub(crate) fn overlaps(self, other: Self) -> bool {
        self.overlaps_horizontally(other) && self.overlaps_vertically(other)
    }

    pub(crate) fn contains(self, inner: Self) -> bool {
        inner.x >= self.x
            && inner.y >= self.y
            && inner.right() <= self.right()
            && inner.bottom() <= self.bottom()
    }

    pub(crate) fn contains_point(self, x: f32, y: f32) -> bool {
        x >= self.x as f32
            && x < self.right() as f32
            && y >= self.y as f32
            && y < self.bottom() as f32
    }

    pub(crate) fn union(self, other: Self) -> Self {
        let x = self.x.min(other.x);
        let y = self.y.min(other.y);
        let extent =
            |value: i64| value.clamp(i64::from(c_int::MIN), i64::from(c_int::MAX)) as c_int;
        Self {
            x,
            y,
            width: extent(self.right().max(other.right()) - i64::from(x)),
            height: extent(self.bottom().max(other.bottom()) - i64::from(y)),
        }
    }
}
