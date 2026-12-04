// SPDX-License-Identifier: LGPL-2.0-or-later
// Copyright (C) 2023 Red Hat
//
// Port of the geometry operations in mtk-rectangle.c from Mutter 51.1
// (9134e3a5869ce232bf95b77519005865747ba603).
// The original license notice remains in mtk-rectangle.c.

use crate::geometry::Rectangle;
use core::ffi::{CStr, c_char, c_double, c_float, c_int, c_uint};

// Layout and enum discriminants are checked by Meson against the C headers.
#[repr(C)]
#[derive(Clone, Copy)]
struct GrapheneRectangle {
    x: c_float,
    y: c_float,
    width: c_float,
    height: c_float,
}

// SAFETY: Signatures and layouts match the pinned Graphene and GLib headers.
#[cfg_attr(test, link(name = "graphene-1.0"))]
unsafe extern "C" {
    fn graphene_rect_round_extents(rect: *const GrapheneRectangle, out: *mut GrapheneRectangle);
    fn graphene_rect_scale(
        rect: *const GrapheneRectangle,
        x: c_float,
        y: c_float,
        out: *mut GrapheneRectangle,
    );
    fn graphene_rect_offset(
        rect: *mut GrapheneRectangle,
        x: c_float,
        y: c_float,
    ) -> *mut GrapheneRectangle;
}

// SAFETY: GLib reads these NUL-terminated strings for the duration of the call.
#[cfg_attr(test, link(name = "glib-2.0"))]
unsafe extern "C" {
    fn g_return_if_fail_warning(
        log_domain: *const c_char,
        function: *const c_char,
        expression: *const c_char,
    );
}

// SAFETY: The libm rounding functions take and return C floats without
// additional caller requirements.
#[cfg_attr(test, link(name = "m"))]
unsafe extern "C" {
    safe fn floorf(value: c_float) -> c_float;
    safe fn ceilf(value: c_float) -> c_float;
    safe fn roundf(value: c_float) -> c_float;
}

fn failed_precondition(function: &'static CStr, expression: &'static CStr) {
    // SAFETY: Each argument is a static, immutable NUL-terminated string.
    unsafe { g_return_if_fail_warning(c"Mtk".as_ptr(), function.as_ptr(), expression.as_ptr()) };
}

fn narrow(value: i64) -> c_int {
    value.clamp(i64::from(c_int::MIN), i64::from(c_int::MAX)) as c_int
}

impl From<Rectangle> for GrapheneRectangle {
    fn from(rect: Rectangle) -> Self {
        Self {
            x: rect.x as c_float,
            y: rect.y as c_float,
            width: rect.width as c_float,
            height: rect.height as c_float,
        }
    }
}

impl GrapheneRectangle {
    fn rounded(mut self, strategy: c_uint) -> Option<Rectangle> {
        // Graphene handles normalization and rounding to extents in Grow.
        match strategy {
            0 => {
                self.x = ceilf(self.x);
                self.y = ceilf(self.y);
                self.width = floorf(self.width);
                self.height = floorf(self.height);
            }
            1 => {
                let rect = &raw mut self;
                // SAFETY: Graphene accepts one initialized rectangle as input
                // and output, matching the original use of round_extents.
                unsafe { graphene_rect_round_extents(rect, rect) };
            }
            2 => {
                self.x = roundf(self.x);
                self.y = roundf(self.y);
                self.width = roundf(self.width);
                self.height = roundf(self.height);
            }
            _ => return None,
        }
        Some(Rectangle {
            x: self.x as c_int,
            y: self.y as c_int,
            width: self.width as c_int,
            height: self.height as c_int,
        })
    }

    fn scale(&mut self, x: c_float, y: c_float) {
        let rect = self as *mut Self;
        // SAFETY: Graphene supports aliased input and output and retains
        // neither pointer. The rectangle stays alive and initialized.
        unsafe { graphene_rect_scale(rect, x, y, rect) };
    }
}

// The following exports replace the C definitions in mtk-rectangle.c. C input
// pointers must address readable and initialized rectangles, and output
// pointers must address writable aligned storage. Inputs are copied before
// writing so a caller can reuse an input as the output.

// SAFETY: Sole definition of the original C ABI symbol.
#[unsafe(no_mangle)]
unsafe extern "C" fn mtk_rectangle_area(rect: *const Rectangle) -> c_int {
    if rect.is_null() {
        failed_precondition(c"mtk_rectangle_area", c"rect != NULL");
        return 0;
    }
    // SAFETY: The caller supplies initialized, readable rectangle storage.
    let rect = unsafe { rect.read() };
    rect.width.saturating_mul(rect.height)
}

// SAFETY: Sole definition of the original C ABI symbol.
#[unsafe(no_mangle)]
unsafe extern "C" fn mtk_rectangle_equal(a: *const Rectangle, b: *const Rectangle) -> c_int {
    // SAFETY: Both inputs are initialized, readable rectangles.
    c_int::from(unsafe { a.read() == b.read() })
}

// SAFETY: Sole definition of the original C ABI symbol.
#[unsafe(no_mangle)]
unsafe extern "C" fn mtk_rectangle_union(
    a: *const Rectangle,
    b: *const Rectangle,
    dest: *mut Rectangle,
) {
    // SAFETY: Inputs are initialized and readable. Copy before any write.
    let (a, b) = unsafe { (a.read(), b.read()) };
    let x = a.x.min(b.x);
    let y = a.y.min(b.y);
    let width = narrow(a.right().max(b.right()) - i64::from(x));
    let height = narrow(a.bottom().max(b.bottom()) - i64::from(y));
    // SAFETY: The destination is writable. It may alias either input.
    unsafe {
        dest.write(Rectangle {
            x,
            y,
            width,
            height,
        })
    };
}

// SAFETY: Sole definition of the original C ABI symbol.
#[unsafe(no_mangle)]
unsafe extern "C" fn mtk_rectangle_intersect(
    a: *const Rectangle,
    b: *const Rectangle,
    dest: *mut Rectangle,
) -> c_int {
    if let Some((_, expression)) = [
        (a.is_null(), c"src1 != NULL"),
        (b.is_null(), c"src2 != NULL"),
        (dest.is_null(), c"dest != NULL"),
    ]
    .into_iter()
    .find(|(is_null, _)| *is_null)
    {
        failed_precondition(c"mtk_rectangle_intersect", expression);
        return 0;
    }
    // SAFETY: Inputs are initialized and readable. Copy before any write.
    let (a, b) = unsafe { (a.read(), b.read()) };
    let x = a.x.max(b.x);
    let y = a.y.max(b.y);
    let width = narrow(a.right().min(b.right()) - i64::from(x));
    let height = narrow(a.bottom().min(b.bottom()) - i64::from(y));
    if width > 0 && height > 0 {
        // SAFETY: The destination is writable. It may alias either input.
        unsafe {
            dest.write(Rectangle {
                x,
                y,
                width,
                height,
            })
        };
        1
    } else {
        // SAFETY: Write only the extents. On failure the C API preserves even
        // an uninitialized origin, so do not read or overwrite those fields.
        unsafe {
            (&raw mut (*dest).width).write(0);
            (&raw mut (*dest).height).write(0);
        }
        0
    }
}

// SAFETY: Sole definition of the original C ABI symbol.
#[unsafe(no_mangle)]
unsafe extern "C" fn mtk_rectangle_overlap(a: *const Rectangle, b: *const Rectangle) -> c_int {
    if a.is_null() {
        failed_precondition(c"mtk_rectangle_overlap", c"rect1 != NULL");
        return 0;
    }
    if b.is_null() {
        failed_precondition(c"mtk_rectangle_overlap", c"rect2 != NULL");
        return 0;
    }
    // SAFETY: Both inputs are initialized, readable rectangles.
    c_int::from(unsafe { a.read().overlaps(b.read()) })
}

// SAFETY: Sole definition of the original C ABI symbol.
#[unsafe(no_mangle)]
unsafe extern "C" fn mtk_rectangle_vert_overlap(a: *const Rectangle, b: *const Rectangle) -> c_int {
    // SAFETY: Both inputs are initialized, readable rectangles.
    c_int::from(unsafe { a.read().overlaps_vertically(b.read()) })
}

// SAFETY: Sole definition of the original C ABI symbol.
#[unsafe(no_mangle)]
unsafe extern "C" fn mtk_rectangle_horiz_overlap(
    a: *const Rectangle,
    b: *const Rectangle,
) -> c_int {
    // SAFETY: Both inputs are initialized, readable rectangles.
    c_int::from(unsafe { a.read().overlaps_horizontally(b.read()) })
}

// SAFETY: Sole definition of the original C ABI symbol.
#[unsafe(no_mangle)]
unsafe extern "C" fn mtk_rectangle_could_fit_rect(
    outer: *const Rectangle,
    inner: *const Rectangle,
) -> c_int {
    // SAFETY: Both inputs are initialized, readable rectangles.
    let (outer, inner) = unsafe { (outer.read(), inner.read()) };
    c_int::from(outer.width >= inner.width && outer.height >= inner.height)
}

// SAFETY: Sole definition of the original C ABI symbol.
#[unsafe(no_mangle)]
unsafe extern "C" fn mtk_rectangle_contains_rect(
    outer: *const Rectangle,
    inner: *const Rectangle,
) -> c_int {
    // SAFETY: Both inputs are initialized, readable rectangles.
    c_int::from(unsafe { outer.read().contains(inner.read()) })
}

// SAFETY: Sole definition of the original C ABI symbol.
#[unsafe(no_mangle)]
unsafe extern "C" fn mtk_rectangle_contains_point(
    rect: *const Rectangle,
    x: c_int,
    y: c_int,
) -> c_int {
    // SAFETY: The caller supplies an initialized, readable rectangle.
    // Mutter's integer entry point performs the same f32 comparison.
    unsafe { mtk_rectangle_contains_pointf(rect, x as c_float, y as c_float) }
}

// SAFETY: Sole definition of the original C ABI symbol.
#[unsafe(no_mangle)]
unsafe extern "C" fn mtk_rectangle_contains_pointf(
    rect: *const Rectangle,
    x: c_float,
    y: c_float,
) -> c_int {
    // SAFETY: The caller supplies an initialized, readable rectangle.
    let rect = unsafe { rect.read() };
    c_int::from(
        x >= rect.x as c_float
            && x < rect.right() as c_float
            && y >= rect.y as c_float
            && y < rect.bottom() as c_float,
    )
}

// SAFETY: Sole definition of the original C ABI symbol.
#[unsafe(no_mangle)]
unsafe extern "C" fn mtk_rectangle_to_graphene_rect(rect: *const Rectangle) -> GrapheneRectangle {
    // SAFETY: The caller supplies an initialized, readable rectangle.
    unsafe { rect.read() }.into()
}

// SAFETY: Sole definition of the original C ABI symbol.
#[unsafe(no_mangle)]
unsafe extern "C" fn mtk_rectangle_from_graphene_rect(
    rect: *const GrapheneRectangle,
    strategy: c_uint,
    dest: *mut Rectangle,
) {
    if strategy > 2 {
        return;
    }
    // SAFETY: The caller supplies an initialized, readable Graphene rectangle.
    let rect = unsafe { rect.read() };
    if let Some(result) = rect.rounded(strategy) {
        // SAFETY: The destination is writable. The source has been copied.
        unsafe { dest.write(result) };
    }
}

// SAFETY: Sole definition of the original C ABI symbol.
#[unsafe(no_mangle)]
unsafe extern "C" fn mtk_rectangle_crop_and_scale(
    rect: *const Rectangle,
    src_rect: *const GrapheneRectangle,
    dst_width: c_int,
    dst_height: c_int,
    dest: *mut Rectangle,
) {
    // SAFETY: Both inputs are initialized and readable.
    let (rect, src_rect) = unsafe { (rect.read(), src_rect.read()) };
    let mut mapped = GrapheneRectangle::from(rect);
    mapped.scale(
        src_rect.width / dst_width as c_float,
        src_rect.height / dst_height as c_float,
    );
    // SAFETY: Graphene mutates the initialized local rectangle only.
    unsafe { graphene_rect_offset(&mut mapped, src_rect.x, src_rect.y) };
    // SAFETY: The destination is writable and the mapped input is initialized.
    unsafe { mtk_rectangle_from_graphene_rect(&mapped, 1, dest) };
}

// SAFETY: Sole definition of the original C ABI symbol.
#[unsafe(no_mangle)]
unsafe extern "C" fn mtk_rectangle_scale_double(
    rect: *const Rectangle,
    scale: c_double,
    strategy: c_uint,
    dest: *mut Rectangle,
) {
    // SAFETY: The caller supplies an initialized, readable rectangle.
    let mut scaled = GrapheneRectangle::from(unsafe { rect.read() });
    scaled.scale(scale as c_float, scale as c_float);
    // SAFETY: The destination is writable and the scaled input is initialized.
    unsafe { mtk_rectangle_from_graphene_rect(&scaled, strategy, dest) };
}

// SAFETY: Sole definition of the original C ABI symbol.
#[unsafe(no_mangle)]
unsafe extern "C" fn mtk_rectangle_is_adjacent_to(
    a: *const Rectangle,
    b: *const Rectangle,
) -> c_int {
    // SAFETY: Both inputs are initialized, readable rectangles.
    let (a, b) = unsafe { (a.read(), b.read()) };
    let horizontal_contact = i64::from(a.x) == b.right() || i64::from(b.x) == a.right();
    let vertical_contact = i64::from(a.y) == b.bottom() || i64::from(b.y) == a.bottom();
    c_int::from(
        (horizontal_contact && a.overlaps_vertically(b))
            || (vertical_contact && a.overlaps_horizontally(b)),
    )
}

// SAFETY: Sole definition of the original C ABI symbol.
#[unsafe(no_mangle)]
unsafe extern "C" fn mtk_rectangle_is_empty(rect: *const Rectangle) -> c_int {
    // SAFETY: The caller supplies an initialized, readable rectangle.
    let rect = unsafe { rect.read() };
    c_int::from(rect.width == 0 || rect.height == 0)
}

// SAFETY: Sole definition of the original C ABI symbol.
#[unsafe(no_mangle)]
unsafe extern "C" fn mtk_rectangle_transform(
    rect: *const Rectangle,
    transform: c_uint,
    width: c_int,
    height: c_int,
    dest: *mut Rectangle,
) {
    if transform > 7 {
        return;
    }
    // SAFETY: The caller supplies an initialized, readable rectangle.
    let rect = unsafe { rect.read() };
    let width = i64::from(width);
    let height = i64::from(height);
    let (x, y) = match transform {
        0 => (rect.x, rect.y),
        1 => (rect.y, narrow(height - rect.right())),
        2 => (narrow(width - rect.right()), narrow(height - rect.bottom())),
        3 => (narrow(width - rect.bottom()), rect.x),
        4 => (narrow(width - rect.right()), rect.y),
        5 => (rect.y, rect.x),
        6 => (rect.x, narrow(height - rect.bottom())),
        7 => (narrow(width - rect.bottom()), narrow(height - rect.right())),
        _ => return,
    };
    let (width, height) = if transform % 2 == 1 {
        (rect.height, rect.width)
    } else {
        (rect.width, rect.height)
    };
    // SAFETY: The destination is writable. It may alias the copied input.
    unsafe {
        dest.write(Rectangle {
            x,
            y,
            width,
            height,
        })
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: i32, y: i32, width: i32, height: i32) -> Rectangle {
        Rectangle {
            x,
            y,
            width,
            height,
        }
    }

    #[test]
    fn intersection_updates_an_aliased_input_and_keeps_origin_on_empty_result() {
        let mut a = rect(-40, -30, 70, 50);
        let b = rect(-10, -5, 25, 30);
        let out = &raw mut a;
        // SAFETY: Both structs are initialized. The ABI permits aliasing.
        unsafe {
            assert_eq!(mtk_rectangle_intersect(out, &b, out), 1);
            assert_eq!(a, rect(-10, -5, 25, 25));
            let touches = rect(15, -5, 25, 25);
            assert_eq!(mtk_rectangle_intersect(out, &touches, out), 0);
            assert_eq!(a, rect(-10, -5, 0, 0));
        }
    }

    #[test]
    fn coordinate_limit_has_defined_bounds_and_area() {
        let left = rect(i32::MIN, 0, 1, 4);
        let right = rect(i32::MAX, 0, 10, 4);
        assert!(right.contains(rect(i32::MAX, 1, 5, 2)));
        assert!(!right.overlaps(left));
        let mut bounds = Rectangle::default();
        // SAFETY: Both inputs and the output are valid structs.
        unsafe {
            mtk_rectangle_union(&left, &right, &mut bounds);
            assert_eq!(mtk_rectangle_area(&rect(0, 0, 100000, 100000)), i32::MAX);
        }
        assert_eq!(bounds, rect(i32::MIN, 0, i32::MAX, 4));
    }

    #[test]
    fn contains_point_preserves_float_conversion_and_half_open_edges() {
        let r = rect(-12, -6, 8, 8);
        let precise_limit = rect(16_777_216, -10, 1, 50);
        // SAFETY: The pointers address live rectangles.
        unsafe {
            assert_eq!(mtk_rectangle_contains_pointf(&r, -4.01, 1.99), 1);
            assert_eq!(mtk_rectangle_contains_pointf(&r, -4.0, 0.0), 0);
            assert_eq!(mtk_rectangle_contains_pointf(&r, f32::NAN, 0.0), 0);
            assert_eq!(
                mtk_rectangle_contains_point(&precise_limit, 16_777_216, 0),
                0
            );
        }
    }

    #[test]
    fn fractional_scale_preserves_all_rounding_modes_in_place() {
        let expected = [rect(-3, 4, 6, 8), rect(-4, 3, 7, 10), rect(-4, 4, 6, 9)];
        for (strategy, expected) in expected.into_iter().enumerate() {
            let mut r = rect(-3, 3, 5, 7);
            let ptr = &raw mut r;
            // SAFETY: The output aliases an initialized input rectangle.
            unsafe { mtk_rectangle_scale_double(ptr, 1.25, strategy as u32, ptr) };
            assert_eq!(r, expected);
        }
    }
}
