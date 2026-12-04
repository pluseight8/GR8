//! Exercise the public MetaWindowConfig ABI in the original and the fork.
use std::ffi::{c_char, c_int, c_uint, c_void};

// SAFETY: The object and accessor signatures follow Mutter 51.1's
// meta-window-config.h. GObject owns the allocation and its reference count.
#[link(name = "mutter-51")]
unsafe extern "C" {
    fn meta_window_config_new() -> *mut c_void;
    fn meta_window_config_get_is_fullscreen(config: *mut c_void) -> c_int;
    fn meta_window_config_set_is_fullscreen(config: *mut c_void, fullscreen: c_int);
    fn meta_window_config_get_maximize_flags(config: *mut c_void) -> c_uint;
    fn meta_window_config_is_any_maximized(config: *mut c_void) -> c_int;
    fn meta_window_config_set_maximize_flags(config: *mut c_void, flags: c_uint);
    fn meta_window_config_unset_maximize_flags(config: *mut c_void, flags: c_uint);
}

// SAFETY: The variadic functions use GObject's property ABI. The calls below
// use the Boolean type documented by the is-fullscreen property.
#[link(name = "gobject-2.0")]
unsafe extern "C" {
    fn g_object_set(object: *mut c_void, property: *const c_char, ...);
    fn g_object_get(object: *mut c_void, property: *const c_char, ...);
    fn g_object_unref(object: *mut c_void);
}

fn main() {
    let masks = [0, 1, 2, 3, 4, 5, 0x80000000, u32::MAX];
    let end = std::ptr::null::<c_char>();
    for (initial, set, clear) in masks.into_iter().flat_map(|initial| {
        masks
            .into_iter()
            .flat_map(move |set| masks.into_iter().map(move |clear| (initial, set, clear)))
    }) {
        // SAFETY: The newly allocated config is held until the final unref.
        // The property name is static, and the getter receives an aligned
        // gboolean out pointer followed by the required NULL sentinel.
        unsafe {
            let config = meta_window_config_new();
            assert!(!config.is_null());
            assert_eq!(meta_window_config_get_is_fullscreen(config), 0);
            assert_eq!(meta_window_config_get_maximize_flags(config), 0);
            meta_window_config_set_maximize_flags(config, initial);
            g_object_set(config, c"is-fullscreen".as_ptr(), 1 as c_int, end);
            meta_window_config_set_maximize_flags(config, set);
            assert_eq!(meta_window_config_get_is_fullscreen(config), 1);
            let mut property_value: c_int = 0;
            g_object_get(
                config,
                c"is-fullscreen".as_ptr(),
                &raw mut property_value,
                end,
            );
            assert_eq!(property_value, 1);
            let before = meta_window_config_get_maximize_flags(config);
            meta_window_config_unset_maximize_flags(config, clear);
            let after = meta_window_config_get_maximize_flags(config);
            let any = meta_window_config_is_any_maximized(config);
            assert_eq!(before, initial | set);
            assert_eq!(after, before & !clear);
            assert_eq!(any, c_int::from(after != 0));
            meta_window_config_set_is_fullscreen(config, -1);
            assert_eq!(meta_window_config_get_is_fullscreen(config), -1);
            g_object_get(
                config,
                c"is-fullscreen".as_ptr(),
                &raw mut property_value,
                end,
            );
            assert_eq!(property_value, 1);
            meta_window_config_set_is_fullscreen(config, 0);
            g_object_get(
                config,
                c"is-fullscreen".as_ptr(),
                &raw mut property_value,
                end,
            );
            assert_eq!(property_value, 0);
            println!("{initial:x} {set:x} {clear:x} {before:x} {after:x} {any} {property_value}");
            g_object_unref(config);
        }
    }
}
