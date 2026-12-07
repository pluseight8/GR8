// SPDX-License-Identifier: GPL-2.0-or-later

//! Compare the actual Mutter startup GObject on the pinned and ported builds.

use std::cell::Cell;
use std::ffi::{CStr, c_char, c_int, c_uint, c_ulong, c_void};
use std::ptr;

type Object = *mut c_void;
type GType = usize;
type TextGetter = unsafe extern "C" fn(Object) -> *const c_char;

#[repr(C)]
struct TypeQuery {
    type_id: GType,
    type_name: *const c_char,
    class_size: c_uint,
    instance_size: c_uint,
}

// SAFETY: These signatures match the public Mutter startup sequence ABI.
#[link(name = "mutter-51")]
unsafe extern "C" {
    fn meta_startup_sequence_get_type() -> GType;
    fn meta_startup_sequence_get_id(sequence: Object) -> *const c_char;
    fn meta_startup_sequence_get_wmclass(sequence: Object) -> *const c_char;
    fn meta_startup_sequence_get_name(sequence: Object) -> *const c_char;
    fn meta_startup_sequence_get_application_id(sequence: Object) -> *const c_char;
    fn meta_startup_sequence_get_icon_name(sequence: Object) -> *const c_char;
    fn meta_startup_sequence_get_timestamp(sequence: Object) -> u64;
    fn meta_startup_sequence_get_workspace(sequence: Object) -> c_int;
    fn meta_startup_sequence_get_completed(sequence: Object) -> c_int;
    fn meta_startup_sequence_complete(sequence: Object);
}

// SAFETY: These declarations match the native GLib and GObject APIs.
#[link(name = "glib-2.0")]
#[link(name = "gobject-2.0")]
unsafe extern "C" {
    fn g_free(memory: Object);
    fn g_object_new(type_id: GType, first_property: *const c_char, ...) -> Object;
    fn g_object_get(object: Object, first_property: *const c_char, ...);
    fn g_object_unref(object: Object);
    fn g_type_query(type_id: GType, query: *mut TypeQuery);
    fn g_type_register_static_simple(
        parent: GType,
        name: *const c_char,
        class_size: c_uint,
        class_init: Option<unsafe extern "C" fn(Object, Object)>,
        instance_size: c_uint,
        instance_init: Option<unsafe extern "C" fn(Object, Object)>,
        flags: c_uint,
    ) -> GType;
    fn g_signal_override_class_handler(
        signal: *const c_char,
        type_id: GType,
        handler: *const c_void,
    );
    fn g_signal_lookup(signal: *const c_char, type_id: GType) -> c_uint;
    fn g_signal_connect_data(
        object: Object,
        signal: *const c_char,
        handler: *const c_void,
        data: Object,
        destroy: Option<unsafe extern "C" fn(Object, Object)>,
        flags: c_uint,
    ) -> c_ulong;
}

const TEXT_PROPERTIES: [(&CStr, TextGetter); 5] = [
    (c"id", meta_startup_sequence_get_id),
    (c"wmclass", meta_startup_sequence_get_wmclass),
    (c"name", meta_startup_sequence_get_name),
    (c"application-id", meta_startup_sequence_get_application_id),
    (c"icon-name", meta_startup_sequence_get_icon_name),
];

thread_local! {
    static COMPLETION_ORDER: Cell<u16> = const { Cell::new(0) };
}

unsafe extern "C" fn on_complete(sequence: Object, _: Object) {
    // SAFETY: The signal passes a live MetaStartupSequence throughout emission.
    unsafe {
        assert_eq!(meta_startup_sequence_get_completed(sequence), 1);
        assert_eq!(COMPLETION_ORDER.replace(1), 0);
        meta_startup_sequence_complete(sequence);
    }
}

unsafe extern "C" fn class_complete(_: Object, _: Object) {
    assert_eq!(COMPLETION_ORDER.replace(12), 1);
}

unsafe extern "C" fn after_complete(_: Object, _: Object) {
    assert_eq!(COMPLETION_ORDER.replace(123), 12);
}

fn main() {
    let end = ptr::null::<c_char>();
    // SAFETY: All constructed instances remain referenced through use. The
    // variadic arguments match their property types and end with a null name.
    unsafe {
        let parent = meta_startup_sequence_get_type();
        let defaults = g_object_new(parent, end);
        assert!(!defaults.is_null());
        assert_eq!(meta_startup_sequence_get_completed(defaults), 0);
        assert_eq!(meta_startup_sequence_get_workspace(defaults), -1);
        assert_eq!(meta_startup_sequence_get_timestamp(defaults), 0);
        for (_, get) in TEXT_PROPERTIES {
            assert!(get(defaults).is_null());
        }

        let mut query = std::mem::MaybeUninit::<TypeQuery>::uninit();
        g_type_query(parent, query.as_mut_ptr());
        let query = query.assume_init();
        let child = g_type_register_static_simple(
            parent,
            c"Gr8StartupSequenceProbe".as_ptr(),
            query.class_size,
            None,
            query.instance_size,
            None,
            0,
        );
        assert_ne!(child, 0);
        assert_ne!(g_signal_lookup(c"timeout".as_ptr(), child), 0);
        g_signal_override_class_handler(c"complete".as_ptr(), child, class_complete as _);
        g_object_unref(defaults);

        let text = [c"launch".as_ptr(), c"".as_ptr(), end, c"name\xFF".as_ptr()];
        for (index, (timestamp, workspace)) in [
            (0_u64, c_int::MIN),
            (u64::from(u32::MAX) + 1, -1),
            (1, 0),
            (u64::MAX, c_int::MAX),
        ]
        .into_iter()
        .enumerate()
        {
            let values: [_; 5] = std::array::from_fn(|i| text[(index + i) % text.len()]);
            let sequence = g_object_new(
                child,
                c"id".as_ptr(),
                values[0],
                c"wmclass".as_ptr(),
                values[1],
                c"name".as_ptr(),
                values[2],
                c"application-id".as_ptr(),
                values[3],
                c"icon-name".as_ptr(),
                values[4],
                c"timestamp".as_ptr(),
                timestamp,
                c"workspace".as_ptr(),
                workspace,
                end,
            );
            assert!(!sequence.is_null());
            assert_eq!(meta_startup_sequence_get_timestamp(sequence), timestamp);
            assert_eq!(meta_startup_sequence_get_workspace(sequence), workspace);
            let mut timestamp_property = 0_u64;
            let mut workspace_property: c_int = 0;
            g_object_get(
                sequence,
                c"timestamp".as_ptr(),
                &raw mut timestamp_property,
                c"workspace".as_ptr(),
                &raw mut workspace_property,
                end,
            );
            assert_eq!(
                (timestamp_property, workspace_property),
                (timestamp, workspace)
            );

            for ((property, get), expected) in TEXT_PROPERTIES.into_iter().zip(values) {
                let borrowed = get(sequence);
                let mut copy = ptr::null_mut::<c_char>();
                g_object_get(sequence, property.as_ptr(), &raw mut copy, end);
                if expected.is_null() {
                    assert!(borrowed.is_null() && copy.is_null());
                } else {
                    assert!(!borrowed.is_null() && !copy.is_null());
                    assert_ne!(borrowed, expected);
                    assert_ne!(borrowed, copy.cast_const());
                    assert_eq!(CStr::from_ptr(borrowed), CStr::from_ptr(expected));
                    assert_eq!(CStr::from_ptr(copy), CStr::from_ptr(expected));
                }
                g_free(copy.cast());
                assert_eq!(get(sequence), borrowed);
            }

            for (handler, flags) in [
                (on_complete as *const c_void, 0),
                (after_complete as _, 1),
            ] {
                assert_ne!(
                    g_signal_connect_data(
                        sequence,
                        c"complete".as_ptr(),
                        handler,
                        ptr::null_mut(),
                        None,
                        flags,
                    ),
                    0,
                );
            }
            COMPLETION_ORDER.set(0);
            assert_eq!(meta_startup_sequence_get_completed(sequence), 0);
            meta_startup_sequence_complete(sequence);
            meta_startup_sequence_complete(sequence);
            assert_eq!(COMPLETION_ORDER.get(), 123);
            g_object_unref(sequence);
            println!("startup sequence {index}: {timestamp} {workspace} complete=123");
        }
    }
}
