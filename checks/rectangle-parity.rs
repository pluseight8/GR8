//! Compare the original and the port through the Mtk C ABI.
use std::ffi::{c_float, c_int, c_uint};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
struct Rect {
    x: c_int,
    y: c_int,
    width: c_int,
    height: c_int,
}

#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
struct FloatRect {
    x: c_float,
    y: c_float,
    width: c_float,
    height: c_float,
}

#[link(name = "mutter-mtk-51")]
unsafe extern "C" {
    fn mtk_rectangle_area(rect: *const Rect) -> c_int;
    fn mtk_rectangle_equal(a: *const Rect, b: *const Rect) -> c_int;
    fn mtk_rectangle_union(a: *const Rect, b: *const Rect, out: *mut Rect);
    fn mtk_rectangle_intersect(a: *const Rect, b: *const Rect, out: *mut Rect) -> c_int;
    fn mtk_rectangle_overlap(a: *const Rect, b: *const Rect) -> c_int;
    fn mtk_rectangle_horiz_overlap(a: *const Rect, b: *const Rect) -> c_int;
    fn mtk_rectangle_vert_overlap(a: *const Rect, b: *const Rect) -> c_int;
    fn mtk_rectangle_could_fit_rect(a: *const Rect, b: *const Rect) -> c_int;
    fn mtk_rectangle_contains_rect(a: *const Rect, b: *const Rect) -> c_int;
    fn mtk_rectangle_contains_point(rect: *const Rect, x: c_int, y: c_int) -> c_int;
    fn mtk_rectangle_contains_pointf(rect: *const Rect, x: c_float, y: c_float) -> c_int;
    fn mtk_rectangle_is_adjacent_to(a: *const Rect, b: *const Rect) -> c_int;
    fn mtk_rectangle_is_empty(rect: *const Rect) -> c_int;
    fn mtk_rectangle_transform(a: *const Rect, t: c_uint, w: c_int, h: c_int, out: *mut Rect);
    fn mtk_rectangle_scale_double(a: *const Rect, scale: f64, mode: c_uint, out: *mut Rect);
    fn mtk_rectangle_to_graphene_rect(a: *const Rect) -> FloatRect;
    fn mtk_rectangle_from_graphene_rect(a: *const FloatRect, mode: c_uint, out: *mut Rect);
    fn mtk_rectangle_crop_and_scale(
        a: *const Rect,
        crop: *const FloatRect,
        width: c_int,
        height: c_int,
        out: *mut Rect,
    );
}

fn main() {
    let rectangles: Vec<_> = [-1200, -17, -1, 0, 1, 17, 1199]
        .into_iter()
        .flat_map(|x| {
            [-31, 0, 19].into_iter().flat_map(move |y| {
                [
                    (-4, 6),
                    (0, 0),
                    (0, 12),
                    (1, 1),
                    (17, -2),
                    (17, 31),
                    (413, 307),
                ]
                .into_iter()
                .map(move |(width, height)| Rect {
                    x,
                    y,
                    width,
                    height,
                })
            })
        })
        .collect();

    // SAFETY: All inputs and outputs are aligned initialized rectangles, and
    // the C signatures use the pinned header's layout. Coordinates and scale
    // factors avoid arithmetic overflow and out-of-range C casts.
    unsafe {
        for a in &rectangles {
            println!("{} {}", mtk_rectangle_area(a), mtk_rectangle_is_empty(a));
            for b in &rectangles {
                let mut union = Rect::default();
                mtk_rectangle_union(a, b, &mut union);
                let mut intersection = *a;
                let intersects = mtk_rectangle_intersect(a, b, &mut intersection);
                let mut alias_a = *a;
                let same = &raw mut alias_a;
                mtk_rectangle_union(same, b, same);
                assert_eq!(alias_a, union);
                let mut alias_b = *b;
                let same = &raw mut alias_b;
                let mut independent = *b;
                assert_eq!(
                    mtk_rectangle_intersect(a, same, same),
                    mtk_rectangle_intersect(a, b, &mut independent)
                );
                assert_eq!(alias_b, independent);
                println!(
                    "{union:?} {intersects} {intersection:?} {:?}",
                    [
                        mtk_rectangle_equal(a, b),
                        mtk_rectangle_overlap(a, b),
                        mtk_rectangle_horiz_overlap(a, b),
                        mtk_rectangle_vert_overlap(a, b),
                        mtk_rectangle_could_fit_rect(a, b),
                        mtk_rectangle_contains_rect(a, b),
                        mtk_rectangle_is_adjacent_to(a, b),
                    ]
                );
            }
            for x in [a.x - 1, a.x, a.x + a.width - 1, a.x + a.width] {
                for y in [a.y - 1, a.y, a.y + a.height - 1, a.y + a.height] {
                    println!(
                        "{} {}",
                        mtk_rectangle_contains_point(a, x, y),
                        mtk_rectangle_contains_pointf(a, x as f32 + 0.75, y as f32 + 0.25)
                    );
                }
            }
            let mut out = Rect::default();
            let float_rect = mtk_rectangle_to_graphene_rect(a);
            println!("{float_rect:?}");
            for dx in [-0.5, 0.125, 0.5] {
                let fractional = FloatRect {
                    x: float_rect.x + dx,
                    y: float_rect.y - dx,
                    width: float_rect.width + 0.5,
                    height: float_rect.height - 0.5,
                };
                for mode in 0..3 {
                    mtk_rectangle_from_graphene_rect(&fractional, mode, &mut out);
                    println!("{out:?}");
                }
                mtk_rectangle_crop_and_scale(a, &fractional, 413, 307, &mut out);
                println!("{out:?}");
            }
            for t in 0..8 {
                mtk_rectangle_transform(a, t, 1537, 919, &mut out);
                let mut aliased = *a;
                let same = &raw mut aliased;
                mtk_rectangle_transform(same, t, 1537, 919, same);
                assert_eq!(aliased, out);
                println!("{out:?}");
            }
            for scale in [0.5, 0.8, 1.0, 1.25, 1.5, 1.75, 2.0] {
                for mode in 0..3 {
                    mtk_rectangle_scale_double(a, scale, mode, &mut out);
                    println!("{out:?}");
                }
            }
        }
        // Integer containment casts the input to f32 in the original API.
        // This exercises rounding at the first unrepresentable f32 integer.
        let large = Rect {
            x: 16_777_216,
            y: -16_777_217,
            width: 7,
            height: 7,
        };
        for offset in -2..=10 {
            println!(
                "{}",
                mtk_rectangle_contains_point(&large, large.x + offset, large.y)
            );
        }
    }
}
