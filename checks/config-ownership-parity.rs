// SPDX-License-Identifier: GPL-2.0-or-later

//! Link this probe to the native MetaWindowConfig object file of each build.
//! This exercises private APIs without changing libmutter's symbol visibility.
#![deny(unsafe_op_in_unsafe_fn, clippy::undocumented_unsafe_blocks)]

use std::cell::Cell;
use std::ffi::{c_char, c_int, c_uint, c_ulong, c_void};
use std::ptr;

type Object = *mut c_void;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Rect {
    x: c_int,
    y: c_int,
    width: c_int,
    height: c_int,
}

const FIRST: Rect = Rect {
    x: -100,
    y: 20,
    width: 610,
    height: 430,
};
const SECOND: Rect = Rect {
    x: 13,
    y: -31,
    width: 333,
    height: 222,
};

// SAFETY: Declarations match the two MetaWindowConfig headers in Mutter 51.1.
// The C rectangle consists of four int fields in this order.
unsafe extern "C" {
    fn meta_window_config_get_type() -> usize;
    fn meta_window_config_new() -> Object;
    fn meta_window_config_new_from(config: Object) -> Object;
    fn meta_window_config_set_from(config: Object, other: Object);
    fn meta_window_config_is_equivalent(config: Object, other: Object) -> c_int;
    fn meta_window_config_get_rect(config: Object) -> Rect;
    fn meta_window_config_set_rect(config: Object, rect: Rect);
    fn meta_window_config_update_rect(config: Object, rect: Rect);
    fn meta_window_config_get_position(config: Object, x: *mut c_int, y: *mut c_int);
    fn meta_window_config_set_position(config: Object, x: c_int, y: c_int);
    fn meta_window_config_get_size(config: Object, width: *mut c_int, height: *mut c_int);
    fn meta_window_config_set_size(config: Object, width: c_int, height: c_int);
    fn meta_window_config_has_position(config: Object) -> c_int;
    fn meta_window_config_set_has_position(config: Object);
    fn meta_window_config_get_is_initial(config: Object) -> c_int;
    fn meta_window_config_set_initial(config: Object);
    fn meta_window_config_get_is_fullscreen(config: Object) -> c_int;
    fn meta_window_config_set_is_fullscreen(config: Object, value: c_int);
    fn meta_window_config_get_maximize_flags(config: Object) -> c_uint;
    fn meta_window_config_set_maximize_flags(config: Object, flags: c_uint);
    fn meta_window_config_unset_maximize_flags(config: Object, flags: c_uint);
    fn meta_window_config_set_maximized_directions(config: Object, h: c_int, v: c_int);
    fn meta_window_config_is_maximized(config: Object) -> c_int;
    fn meta_window_config_is_any_maximized(config: Object) -> c_int;
    fn meta_window_config_is_maximized_horizontally(config: Object) -> c_int;
    fn meta_window_config_is_maximized_vertically(config: Object) -> c_int;
    fn meta_window_config_is_floating(config: Object) -> c_int;
    fn meta_window_config_is_tiled_side_by_side(config: Object) -> c_int;
    fn meta_window_config_get_tile_mode(config: Object) -> c_uint;
    fn meta_window_config_set_tile_mode(config: Object, mode: c_uint);
    fn meta_window_config_get_tile_monitor_number(config: Object) -> c_int;
    fn meta_window_config_set_tile_monitor_number(config: Object, index: c_int);
    fn meta_window_config_get_tile_hfraction(config: Object) -> f64;
    fn meta_window_config_set_tile_hfraction(config: Object, fraction: f64);
    fn meta_window_config_get_tile_match(config: Object) -> Object;
    fn meta_window_config_set_tile_match(config: Object, window: Object);
    fn meta_window_config_get_saved_rect(config: Object) -> *const Rect;
    fn meta_window_config_set_saved_rect(config: Object, rect: Rect);
    fn mtk_rectangle_free(rect: *mut Rect);
}

// SAFETY: GObject uses gsize for GType, gulong for handler IDs and a
// null-terminated list of property/value pairs for its variadic functions.
#[link(name = "gobject-2.0")]
unsafe extern "C" {
    fn g_object_new(ty: usize, first: *const c_char, ...) -> Object;
    fn g_object_get(object: Object, first: *const c_char, ...);
    fn g_object_set(object: Object, first: *const c_char, ...);
    fn g_object_ref(object: Object) -> Object;
    fn g_object_unref(object: Object);
    fn g_object_run_dispose(object: Object);
    fn g_object_add_weak_pointer(object: Object, location: *mut Object);
    fn g_object_freeze_notify(object: Object);
    fn g_object_thaw_notify(object: Object);
    fn g_signal_connect_data(
        object: Object,
        signal: *const c_char,
        handler: *const c_void,
        data: Object,
        destroy: Option<unsafe extern "C" fn(Object, Object)>,
        flags: c_uint,
    ) -> c_ulong;
    fn g_signal_handler_disconnect(object: Object, id: c_ulong);
}

const END: *const c_char = ptr::null();

fn defaults_and_copy() {
    // SAFETY: Each config owns one reference until unref. Saved pointers are
    // read only while present and owned by a live config. No reference into
    // a config crosses a mutation. Nullable out parameters are intentional.
    unsafe {
        let a = meta_window_config_new();
        assert!(!a.is_null());
        assert_eq!(meta_window_config_get_rect(a), Rect::default());
        assert_eq!(meta_window_config_get_is_initial(a), 0);
        assert_eq!(meta_window_config_has_position(a), 0);
        assert_eq!(meta_window_config_get_is_fullscreen(a), 0);
        assert_eq!(meta_window_config_get_maximize_flags(a), 0);
        assert_eq!(meta_window_config_get_tile_mode(a), 0);
        assert_eq!(meta_window_config_get_tile_monitor_number(a), -1);
        assert_eq!(meta_window_config_get_tile_hfraction(a), -1.0);
        assert!(meta_window_config_get_saved_rect(a).is_null());
        assert!(meta_window_config_get_tile_match(a).is_null());
        meta_window_config_set_tile_match(a, ptr::null_mut());

        meta_window_config_update_rect(a, FIRST);
        meta_window_config_set_size(a, FIRST.width, FIRST.height);
        assert_eq!(meta_window_config_has_position(a), 0);
        let mut out = 0;
        meta_window_config_get_position(a, ptr::null_mut(), &mut out);
        assert_eq!(out, FIRST.y);
        meta_window_config_get_position(a, &mut out, ptr::null_mut());
        assert_eq!(out, FIRST.x);
        meta_window_config_get_size(a, ptr::null_mut(), &mut out);
        assert_eq!(out, FIRST.height);
        meta_window_config_get_size(a, &mut out, ptr::null_mut());
        assert_eq!(out, FIRST.width);

        let b = meta_window_config_new_from(a);
        meta_window_config_set_initial(b);
        meta_window_config_set_has_position(b);
        assert_ne!(meta_window_config_is_equivalent(a, b), 0);
        meta_window_config_set_rect(a, SECOND);
        assert_ne!(meta_window_config_has_position(a), 0);
        assert_eq!(meta_window_config_get_rect(b), FIRST);
        assert_eq!(meta_window_config_is_equivalent(a, b), 0);

        meta_window_config_set_saved_rect(a, FIRST);
        let address = meta_window_config_get_saved_rect(a);
        assert!(!address.is_null());
        meta_window_config_set_from(a, b);
        assert!(meta_window_config_get_saved_rect(a).is_null());
        assert_ne!(meta_window_config_get_is_initial(a), 0);
        assert_ne!(meta_window_config_has_position(a), 0);
        meta_window_config_set_saved_rect(b, SECOND);
        assert_eq!(meta_window_config_is_equivalent(a, b), 0);
        meta_window_config_set_saved_rect(a, FIRST);
        assert_eq!(meta_window_config_is_equivalent(a, b), 0);
        meta_window_config_set_from(a, b);
        meta_window_config_set_from(a, a);
        assert_ne!(meta_window_config_is_equivalent(a, b), 0);
        assert_eq!(address, meta_window_config_get_saved_rect(a));
        assert_ne!(address, meta_window_config_get_saved_rect(b));
        g_object_unref(b);
        assert_eq!(address.read(), SECOND);
        g_object_unref(a);
    }
    println!("defaults, copy, independence, saved pointer and equivalence OK");
}

fn modes() {
    // SAFETY: These are owned configs. The tested axis masks and tile modes
    // are defined in the native headers. No geometry operations use these
    // fractions, so testing IEEE comparisons for NaN and signed zero is safe.
    unsafe {
        let a = meta_window_config_new();
        let b = meta_window_config_new();
        meta_window_config_set_maximize_flags(a, 3);
        meta_window_config_unset_maximize_flags(a, 2);
        assert_eq!(meta_window_config_get_maximize_flags(a), 1);
        for axes in 0..4 {
            for tile in 0..4 {
                for full in [0, 1] {
                    meta_window_config_set_maximized_directions(a, axes & 1, axes & 2);
                    meta_window_config_set_tile_mode(a, tile);
                    meta_window_config_set_is_fullscreen(a, full);
                    meta_window_config_set_tile_monitor_number(a, 2);
                    meta_window_config_set_tile_hfraction(a, 0.375);
                    meta_window_config_set_from(b, a);
                    assert_ne!(meta_window_config_is_equivalent(a, b), 0);
                    assert_eq!(meta_window_config_get_maximize_flags(b), axes as u32);
                    assert_eq!(meta_window_config_get_tile_mode(b), tile);
                    assert_eq!(meta_window_config_get_is_fullscreen(b), full);
                    assert_eq!(meta_window_config_get_tile_monitor_number(b), 2);
                    assert_eq!(meta_window_config_get_tile_hfraction(b), 0.375);
                    assert_eq!(meta_window_config_is_any_maximized(b) != 0, axes != 0);
                    assert_eq!(meta_window_config_is_maximized(b) != 0, axes == 3);
                    assert_eq!(
                        meta_window_config_is_maximized_horizontally(b) != 0,
                        axes & 1 != 0
                    );
                    assert_eq!(
                        meta_window_config_is_maximized_vertically(b) != 0,
                        axes & 2 != 0
                    );
                    assert_eq!(
                        meta_window_config_is_tiled_side_by_side(b) != 0,
                        tile != 0 && axes == 2
                    );
                    assert_eq!(
                        meta_window_config_is_floating(b) != 0,
                        tile == 0 && full == 0 && axes != 3
                    );
                    for field in 0..5 {
                        match field {
                            0 => meta_window_config_set_is_fullscreen(b, full ^ 1),
                            1 => meta_window_config_set_maximized_directions(
                                b,
                                (axes ^ 1) & 1,
                                axes & 2,
                            ),
                            2 => meta_window_config_set_tile_mode(b, tile ^ 1),
                            3 => meta_window_config_set_tile_monitor_number(b, 1),
                            _ => meta_window_config_set_tile_hfraction(b, 0.5),
                        }
                        assert_eq!(meta_window_config_is_equivalent(a, b), 0);
                        meta_window_config_set_from(b, a);
                    }
                }
            }
        }
        meta_window_config_set_tile_hfraction(a, f64::NAN);
        assert_eq!(meta_window_config_is_equivalent(a, a), 0);
        meta_window_config_set_tile_hfraction(a, 0.0);
        meta_window_config_set_tile_hfraction(b, -0.0);
        assert_ne!(meta_window_config_is_equivalent(a, b), 0);
        g_object_unref(a);
        g_object_unref(b);
    }
    println!("32 modes, 160 single-field distinctions and IEEE comparisons OK");
}

#[derive(Default)]
struct Notifications {
    rect: Cell<usize>,
    full: Cell<usize>,
    seen: Cell<Rect>,
}

unsafe extern "C" fn on_rect(config: Object, _: Object, data: Object) {
    // SAFETY: This synchronous handler borrows only stack-local Cell values
    // of the notification fixture. It is disconnected before that stack ends.
    unsafe {
        let notifications = &*data.cast::<Notifications>();
        notifications.rect.set(notifications.rect.get() + 1);
        notifications.seen.set(meta_window_config_get_rect(config));
        meta_window_config_set_position(config, 101, 202);
        g_object_set(config, c"is-fullscreen".as_ptr(), 1 as c_int, END);
    }
}

unsafe extern "C" fn on_full(_: Object, _: Object, data: Object) {
    // SAFETY: As in on_rect, the fixture is live through this notification.
    let notifications = unsafe { &*data.cast::<Notifications>() };
    notifications.full.set(notifications.full.get() + 1);
}

fn properties() {
    // SAFETY: Property values are a borrowed rectangle and promoted gboolean.
    // GObject copies the rectangle on set/get. The handlers observe the same
    // stack fixture and are disconnected before the final unref.
    unsafe {
        let config = g_object_new(
            meta_window_config_get_type(),
            c"rect".as_ptr(),
            &FIRST as *const Rect,
            c"is-fullscreen".as_ptr(),
            1 as c_int,
            END,
        );
        assert_eq!(meta_window_config_get_rect(config), FIRST);
        assert_eq!(meta_window_config_has_position(config), 0);
        assert_eq!(meta_window_config_get_is_fullscreen(config), 1);
        let mut boxed: *mut Rect = ptr::null_mut();
        g_object_get(config, c"rect".as_ptr(), &raw mut boxed, END);
        assert!(!boxed.is_null());
        assert_eq!(boxed.read(), FIRST);
        boxed.write(SECOND);
        mtk_rectangle_free(boxed);
        assert_eq!(meta_window_config_get_rect(config), FIRST);

        let n = Notifications::default();
        let data = (&raw const n).cast_mut().cast();
        let a = g_signal_connect_data(
            config,
            c"notify::rect".as_ptr(),
            on_rect as *const c_void,
            data,
            None,
            0,
        );
        let b = g_signal_connect_data(
            config,
            c"notify::is-fullscreen".as_ptr(),
            on_full as *const c_void,
            data,
            None,
            0,
        );
        meta_window_config_set_rect(config, FIRST);
        meta_window_config_set_is_fullscreen(config, 0);
        assert_eq!((n.rect.get(), n.full.get()), (0, 0));
        g_object_freeze_notify(config);
        for rect in [FIRST, SECOND] {
            g_object_set(config, c"rect".as_ptr(), &rect as *const Rect, END);
        }
        assert_eq!(n.rect.get(), 0);
        g_object_thaw_notify(config);
        assert_eq!((n.rect.get(), n.full.get()), (1, 1));
        assert_eq!(n.seen.get(), SECOND);
        assert_eq!(
            meta_window_config_get_rect(config),
            Rect {
                x: 101,
                y: 202,
                ..SECOND
            }
        );
        assert_eq!(meta_window_config_get_is_fullscreen(config), 1);
        g_signal_handler_disconnect(config, a);
        g_signal_handler_disconnect(config, b);
        g_object_unref(config);
    }
    println!("construction, boxed isolation, frozen and reentrant notifications OK");
}

fn lifecycle() {
    // SAFETY: Every iteration has two references to a single config. The
    // weak pointer location is pinned on the stack until final release.
    unsafe {
        for i in 0..10_000 {
            let a = meta_window_config_new();
            let mut weak = a;
            g_object_add_weak_pointer(a, &raw mut weak);
            g_object_ref(a);
            meta_window_config_set_saved_rect(a, FIRST);
            let address = meta_window_config_get_saved_rect(a);
            assert!(!address.is_null());
            g_object_unref(a);
            assert_eq!(weak, a);
            if i % 2 == 0 {
                g_object_run_dispose(a);
                g_object_run_dispose(a);
                assert!(weak.is_null());
            }
            assert_eq!(address, meta_window_config_get_saved_rect(a));
            assert_eq!(address.read(), FIRST);
            g_object_unref(a);
            assert!(weak.is_null());
        }
    }
    println!("10000 reference, weak pointer and disposal cycles OK");
}

// Interleave copies, edits, destruction and repeated dispose. Each slot
// in the model owns one independent object, including after a self-clone.
fn generated_lifetimes() {
    struct Slot {
        object: Object,
        saved: Option<Rect>,
        address: *const Rect,
    }
    let mut seed = 0x4852_4611_u32;
    // SAFETY: Sources stay alive until cloning completes. Replacing a slot
    // forgets its borrowed pointer and releases only the former object.
    // Addresses are dereferenced only when the live getter confirms them.
    unsafe {
        let mut slots: [Slot; 8] = std::array::from_fn(|_| Slot {
            object: meta_window_config_new(),
            saved: None,
            address: ptr::null(),
        });
        for i in 0..4096 {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            let source = &slots[((seed >> 8) & 7) as usize];
            let (other, saved) = (source.object, source.saved);
            let target = &mut slots[(seed & 7) as usize];
            let object = target.object;
            match (seed >> 16) % 6 {
                op @ (0 | 1) => {
                    *target = if op == 0 {
                        Slot {
                            object: meta_window_config_new(),
                            saved: None,
                            address: ptr::null(),
                        }
                    } else {
                        Slot {
                            object: meta_window_config_new_from(other),
                            saved,
                            address: ptr::null(),
                        }
                    };
                    g_object_unref(object);
                }
                2 => {
                    meta_window_config_set_from(object, other);
                    target.saved = saved;
                }
                3 => {
                    let rect = Rect { x: i, ..FIRST };
                    meta_window_config_set_saved_rect(object, rect);
                    target.saved = Some(rect);
                }
                4 => g_object_run_dispose(object),
                _ => {
                    g_object_ref(object);
                    g_object_unref(object);
                }
            }
            for slot in &mut slots {
                let current = meta_window_config_get_saved_rect(slot.object);
                if let Some(expected) = slot.saved {
                    assert!(!current.is_null());
                    if slot.address.is_null() {
                        slot.address = current;
                    }
                    assert_eq!(slot.address, current);
                    assert_eq!(slot.address.read(), expected);
                } else {
                    assert!(current.is_null());
                }
            }
        }
        for slot in slots {
            g_object_unref(slot.object);
        }
    }
    println!("4096 generated lifetime operations across eight configurations OK");
}

// Exercise the private weak slot with genuine GObjects. This never passes
// a substitute window to a MetaWindow API. The live compositor probe checks
// unmanagement separately, before the final window reference is released.
#[cfg(gr8)]
fn weak_partner() {
    unsafe extern "C" {
        fn g_object_get_type() -> usize;
        fn gr8_config_new() -> Object;
        fn gr8_config_free(config: Object);
        fn gr8_config_copy(config: Object, source: Object);
        fn gr8_config_equivalent(config: Object, other: Object) -> c_int;
        fn gr8_config_set_partner(config: Object, partner: Object);
        fn gr8_config_ref_partner(config: Object) -> Object;
    }

    // SAFETY: Each independent allocation and object belongs to this
    // thread. Every successful upgrade is released before dropping the
    // original strong reference. Configurations are each freed once.
    unsafe {
        for _ in 0..1_000 {
            let a = gr8_config_new();
            let b = gr8_config_new();
            let first = g_object_new(g_object_get_type(), END);
            let second = g_object_new(g_object_get_type(), END);
            gr8_config_set_partner(a, first);
            assert_eq!(gr8_config_equivalent(a, b), 1);
            gr8_config_copy(b, a);
            gr8_config_copy(a, a);
            gr8_config_set_partner(a, second);
            let copy_partner = gr8_config_ref_partner(b);
            assert_eq!(copy_partner, first);
            g_object_unref(copy_partner);
            g_object_unref(first);
            assert!(gr8_config_ref_partner(b).is_null());
            gr8_config_copy(b, a);
            gr8_config_free(a);
            let surviving = gr8_config_ref_partner(b);
            assert_eq!(surviving, second);
            g_object_unref(surviving);
            g_object_run_dispose(second);
            assert!(gr8_config_ref_partner(b).is_null());
            g_object_unref(second);
            gr8_config_free(b);
        }
    }
    eprintln!("1000 weak partner replacement and clone lifetimes OK");
}

fn main() {
    defaults_and_copy();
    modes();
    properties();
    lifecycle();
    generated_lifetimes();
    #[cfg(gr8)]
    weak_partner();
}
