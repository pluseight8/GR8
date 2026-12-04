// Run once against each libmutter-mtk-51 and compare stdout byte for byte.
// This driver uses the public C ABI. It does not include the Rust port.
use std::ffi::{CStr, c_char, c_int, c_uint, c_void};

// SAFETY: Signatures follow the pinned mtk-monitor-transform.h and Graphene
// 1.10 headers. This probe requires the same Linux ABI as the plugin.
#[link(name = "mutter-mtk-51")]
unsafe extern "C" {
    fn mtk_monitor_transform_invert(t: c_uint) -> c_uint;
    fn mtk_monitor_transform_transform(a: c_uint, b: c_uint) -> c_uint;
    fn mtk_monitor_transform_to_string(t: c_uint) -> *const c_char;
    fn mtk_monitor_transform_from_string(name: *const c_char) -> c_uint;
    fn mtk_monitor_transform_transform_point(
        t: c_uint,
        w: *mut c_int,
        h: *mut c_int,
        x: *mut c_int,
        y: *mut c_int,
    );
    fn mtk_monitor_transform_transform_matrix(t: c_uint, m: *mut c_void);
}

#[link(name = "graphene-1.0")]
unsafe extern "C" {
    fn graphene_matrix_alloc() -> *mut c_void;
    fn graphene_matrix_free(m: *mut c_void);
    fn graphene_matrix_init_from_float(m: *mut c_void, f: *const f32) -> *mut c_void;
    fn graphene_matrix_to_float(m: *const c_void, f: *mut f32);
}

fn main() {
    for t in 0..8 {
        // SAFETY: Valid enum values, static NUL-terminated names, and
        // initialized stack integers with distinct addresses.
        unsafe {
            let name = CStr::from_ptr(mtk_monitor_transform_to_string(t));
            assert_eq!(mtk_monitor_transform_from_string(name.as_ptr()), t);
            println!("{t} {name:?} {}", mtk_monitor_transform_invert(t));
            for other in 0..8 {
                println!("{}", mtk_monitor_transform_transform(t, other));
            }
            for (width, height) in [(0, 0), (1, 1), (1920, 1080), (1080, 1920), (8191, 4157)] {
                for px in [-15, 0, 1, width / 2, width - 1, width, width + 15] {
                    for py in [-8, 0, 1, height / 2, height - 1, height, height + 8] {
                        let (mut w, mut h, mut x, mut y) = (width, height, px, py);
                        mtk_monitor_transform_transform_point(t, &mut w, &mut h, &mut x, &mut y);
                        println!("{w} {h} {x} {y}");
                    }
                }
            }
        }
        for seed in 0..16 {
            let mut values: [f32; 16] = std::array::from_fn(|i| {
                if seed == 0 {
                    f32::from(i % 5 == 0)
                } else {
                    ((i * seed % 37) as f32 - 9.0) / 2.0
                }
            });
            // SAFETY: Graphene owns the aligned allocation. Both float buffers
            // span 16 initialized elements. Free once, after copying out.
            unsafe {
                let m = graphene_matrix_alloc();
                assert!(!m.is_null());
                graphene_matrix_init_from_float(m, values.as_ptr());
                mtk_monitor_transform_transform_matrix(t, m);
                graphene_matrix_to_float(m, values.as_mut_ptr());
                graphene_matrix_free(m);
            }
            println!("{:x?}", values.map(f32::to_bits));
        }
    }
}
