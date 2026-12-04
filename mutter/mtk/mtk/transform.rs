// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2013 Red Hat Inc.
// Copyright (C) 2018 Robert Mader
//
// GR8, 2026-12-04. Port of mtk-monitor-transform.c and its enum from
// Mutter 51.1 (9134e3a5869ce232bf95b77519005865747ba603).
//
// This program is free software; you can redistribute it and/or modify it
// under the terms of the GNU General Public License as published by the Free
// Software Foundation; either version 2 of the License, or (at your option)
// any later version. This program is distributed WITHOUT ANY WARRANTY,
// without even the implied warranty of MERCHANTABILITY or FITNESS FOR A
// PARTICULAR PURPOSE. See the GNU General Public License for more details.

#![no_std]
#![deny(unsafe_op_in_unsafe_fn, clippy::undocumented_unsafe_blocks)]

use core::ffi::{CStr, c_char, c_int, c_uint, c_void};
use core::mem::MaybeUninit;

// MtkMonitorTransform encodes quarter turns in bits 0–1 and reflection
// across the vertical axis before rotation in bit 2.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Transform {
    Normal,
    Rotate90,
    Rotate180,
    Rotate270,
    Flipped,
    Flipped90,
    Flipped180,
    Flipped270,
}

impl Transform {
    const ALL: [Self; 8] = [
        Self::Normal,
        Self::Rotate90,
        Self::Rotate180,
        Self::Rotate270,
        Self::Flipped,
        Self::Flipped90,
        Self::Flipped180,
        Self::Flipped270,
    ];

    fn invert(self) -> Self {
        match self {
            Self::Rotate90 => Self::Rotate270,
            Self::Rotate270 => Self::Rotate90,
            other => other,
        }
    }

    fn then(self, other: Self) -> Self {
        let a = self as usize;
        let b = other as usize;
        // A reflection in the second transform reverses the first rotation.
        let turns = if b & 4 == 0 { a + b } else { 8 + b - a };
        Self::ALL[((a ^ b) & 4) | (turns & 3)]
    }

    // Coordinates are relative to the area edges, including (width, height).
    // Compute only the required differences so extreme off-screen coordinates
    // still work whenever their transformed values fit in a C int.
    fn point(self, [w, h, x, y]: [c_int; 4]) -> Option<[c_int; 4]> {
        Some(match self {
            Self::Normal => [w, h, x, y],
            Self::Rotate90 => [h, w, y, w.checked_sub(x)?],
            Self::Rotate180 => [w, h, w.checked_sub(x)?, h.checked_sub(y)?],
            Self::Rotate270 => [h, w, h.checked_sub(y)?, x],
            Self::Flipped => [w, h, w.checked_sub(x)?, y],
            Self::Flipped90 => [h, w, y, x],
            Self::Flipped180 => [w, h, x, h.checked_sub(y)?],
            Self::Flipped270 => [h, w, h.checked_sub(y)?, w.checked_sub(x)?],
        })
    }

    fn name(self) -> &'static CStr {
        match self {
            Self::Normal => c"normal",
            Self::Rotate90 => c"90",
            Self::Rotate180 => c"180",
            Self::Rotate270 => c"270",
            Self::Flipped => c"flipped",
            Self::Flipped90 => c"flipped-90",
            Self::Flipped180 => c"flipped-180",
            Self::Flipped270 => c"flipped-270",
        }
    }
}

// SAFETY: Linux libc declares abort(void) as non-returning. Keep fatal
// contract failures at the ABI boundary without unwinding through C.
unsafe extern "C" {
    safe fn abort() -> !;
}

// Receive the C enum as an integer (Linux ABI without -fshort-enums). Invalid
// discriminants must never enter Rust as enum values.
fn decode(code: c_uint) -> Transform {
    Transform::ALL
        .get(code as usize)
        .copied()
        .unwrap_or_else(|| abort())
}

// SAFETY: The following six exported symbols replace their sole C definitions
// in libmutter-mtk. Their signatures match mtk-monitor-transform.h.
#[unsafe(no_mangle)]
pub extern "C" fn mtk_monitor_transform_invert(code: c_uint) -> c_uint {
    decode(code).invert() as c_uint
}

#[unsafe(no_mangle)]
pub extern "C" fn mtk_monitor_transform_transform(code: c_uint, other: c_uint) -> c_uint {
    decode(code).then(decode(other)) as c_uint
}

/// Transform in place. Leave all four values intact on overflow or invalid input.
///
/// # Safety
/// Each non-null pointer must address an aligned, initialized, writable C int.
/// Callers must exclude concurrent access for the duration of the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mtk_monitor_transform_transform_point(
    code: c_uint,
    width: *mut c_int,
    height: *mut c_int,
    x: *mut c_int,
    y: *mut c_int,
) {
    let Some(transform) = Transform::ALL.get(code as usize) else {
        return;
    };
    if width.is_null() || height.is_null() || x.is_null() || y.is_null() {
        return;
    }
    // SAFETY: The caller provides valid storage. Read all inputs before any
    // writes and retain Mutter's store order even if pointers alias.
    unsafe {
        if let Some([w, h, new_x, new_y]) = transform.point([*width, *height, *x, *y]) {
            *x = new_x;
            *y = new_y;
            *width = w;
            *height = h;
        }
    }
}

#[repr(C)]
struct Point3D {
    x: f32,
    y: f32,
    z: f32,
}

// Opaque stack storage. Only Graphene accesses the contents.
#[repr(C, align(16))]
struct Euler([u8; 32]);

const SYXZ: c_int = 12;

// SAFETY: Signatures follow graphene-euler.h and graphene-matrix.h.
// Meson verifies Euler and Point3D layouts and the SYXZ enum value.
unsafe extern "C" {
    fn graphene_euler_init_with_order(
        euler: *mut Euler,
        x: f32,
        y: f32,
        z: f32,
        order: c_int,
    ) -> *mut Euler;
    fn graphene_matrix_translate(matrix: *mut c_void, pos: *const Point3D);
    fn graphene_matrix_rotate_euler(matrix: *mut c_void, euler: *const Euler);
}

/// Apply rotation and reflection about the center of the unit square.
///
/// # Safety
/// A non-null pointer must refer to an initialized, aligned, exclusively
/// writable graphene_matrix_t for the duration of this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mtk_monitor_transform_transform_matrix(code: c_uint, matrix: *mut c_void) {
    let Some(transform) = Transform::ALL.get(code as usize) else {
        return;
    };
    if matrix.is_null() {
        return;
    }

    // Preserve Mutter's Euler angles, including the change of rotation
    // direction when reflecting about the Y axis.
    let (y, z) = match transform {
        Transform::Normal => return,
        Transform::Rotate90 => (0.0, 270.0),
        Transform::Rotate180 => (0.0, 180.0),
        Transform::Rotate270 => (0.0, 90.0),
        Transform::Flipped => (180.0, 0.0),
        Transform::Flipped90 => (180.0, 90.0),
        Transform::Flipped180 => (180.0, 180.0),
        Transform::Flipped270 => (180.0, 270.0),
    };
    let offset = |v| Point3D { x: v, y: v, z: 0.0 };
    let mut euler = MaybeUninit::<Euler>::uninit();
    // SAFETY: The caller provides the matrix. Graphene initializes the Euler
    // fields in aligned storage before rotating and retains no pointers.
    // Rust never reads the Euler bytes, which can include uninitialized padding.
    unsafe {
        graphene_matrix_translate(matrix, &offset(-0.5));
        graphene_euler_init_with_order(euler.as_mut_ptr(), 0.0, y, z, SYXZ);
        graphene_matrix_rotate_euler(matrix, euler.as_ptr());
        graphene_matrix_translate(matrix, &offset(0.5));
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn mtk_monitor_transform_to_string(code: c_uint) -> *const c_char {
    decode(code).name().as_ptr()
}

/// # Safety
/// A non-null name must be readable and immutable through its terminating NUL
/// in one allocation of at most isize::MAX bytes for the duration of this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mtk_monitor_transform_from_string(name: *const c_char) -> c_uint {
    if name.is_null() {
        abort();
    }
    // SAFETY: The C string satisfies the caller contract above.
    let name = unsafe { CStr::from_ptr(name) };
    for transform in Transform::ALL {
        if name == transform.name() {
            return transform as c_uint;
        }
    }
    abort()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_round_trip_in_abi_order() {
        let names = [
            c"normal",
            c"90",
            c"180",
            c"270",
            c"flipped",
            c"flipped-90",
            c"flipped-180",
            c"flipped-270",
        ];
        for (code, expected) in names.into_iter().enumerate() {
            let code = code as c_uint;
            let name = mtk_monitor_transform_to_string(code);
            // SAFETY: Each name is a static, NUL-terminated literal.
            unsafe {
                assert_eq!(CStr::from_ptr(name), expected);
                assert_eq!(mtk_monitor_transform_from_string(name), code);
            }
        }
    }

    #[test]
    fn composition_matches_sequential_point_transforms() {
        for a in Transform::ALL {
            assert_eq!(a.then(a.invert()), Transform::Normal);
            for b in Transform::ALL {
                for [x, y] in [[0, 0], [57, 29], [11, 5], [-3, 41]] {
                    let input = [57, 29, x, y];
                    let sequential = b.point(a.point(input).unwrap()).unwrap();
                    assert_eq!(a.then(b).point(input), Some(sequential));
                }
            }
        }
    }

    #[test]
    fn overflow_and_bad_arguments_leave_every_value_unchanged() {
        let original = [42, 19, c_int::MIN, 5];
        let [mut w, mut h, mut x, mut y] = original;
        for code in [1, 2, 4, 7, c_uint::MAX] {
            // SAFETY: All pointers refer to live, initialized local integers.
            unsafe { mtk_monitor_transform_transform_point(code, &mut w, &mut h, &mut x, &mut y) };
            assert_eq!([w, h, x, y], original);
        }
        // SAFETY: Null is handled explicitly. Other pointers are valid.
        unsafe {
            mtk_monitor_transform_transform_point(5, &mut w, &mut h, &mut x, core::ptr::null_mut())
        };
        assert_eq!([w, h, x, y], original);
        assert_eq!(
            Transform::Flipped90.point(original),
            Some([19, 42, 5, c_int::MIN])
        );
    }
}
