// SPDX-License-Identifier: GPL-2.0-or-later

//! Observe both directions of a native transient link during retirement.

use std::cell::Cell;
use std::ffi::{c_char, c_int, c_uint, c_ulong, c_void};
use std::{mem, ptr};

type Object = *mut c_void;

#[link(name = "dl")]
unsafe extern "C" {
    fn dlsym(handle: Object, name: *const c_char) -> Object;
}

#[link(name = "glib-2.0")]
unsafe extern "C" {
    fn g_idle_add_full(
        priority: c_int,
        callback: unsafe extern "C" fn(Object) -> c_int,
        data: Object,
        destroy: Option<unsafe extern "C" fn(Object)>,
    ) -> c_uint;
    fn g_ptr_array_find(array: Object, value: Object, index: *mut c_uint) -> c_int;
}

#[link(name = "gobject-2.0")]
unsafe extern "C" {
    fn g_object_ref(object: Object) -> Object;
    fn g_object_unref(object: Object);
    fn g_signal_connect_data(
        instance: Object,
        signal: *const c_char,
        callback: *const c_void,
        data: Object,
        destroy: Option<unsafe extern "C" fn(Object, Object)>,
        flags: c_uint,
    ) -> c_ulong;
}

macro_rules! symbol {
    ($handle:expr, $name:expr, $signature:ty) => {{
        let address = dlsym($handle, $name.as_ptr());
        assert!(!address.is_null(), "missing {:?}", $name);
        mem::transmute::<Object, $signature>(address)
    }};
}

thread_local! {
    static OBSERVED: Cell<Option<(Object, Object)>> = const { Cell::new(None) };
    static COMPLETE: Cell<bool> = const { Cell::new(false) };
}

unsafe fn parent_of(window: Object) -> Object {
    // SAFETY: The caller supplies a live MetaWindow to its installed getter.
    unsafe {
        symbol!(
            ptr::null_mut(),
            c"meta_window_get_transient_for",
            unsafe extern "C" fn(Object) -> Object
        )(window)
    }
}

unsafe fn contains(parent: Object, child: Object) -> bool {
    // SAFETY: The parent is pinned by the caller and its children are borrowed.
    unsafe {
        let children = symbol!(
            ptr::null_mut(),
            c"meta_window_get_transient_children",
            unsafe extern "C" fn(Object) -> Object
        )(parent);
        !children.is_null() && g_ptr_array_find(children, child, ptr::null_mut()) != 0
    }
}

unsafe extern "C" fn after_retirement(_: Object) -> c_int {
    let (window, parent) = OBSERVED.take().expect("observed transient");
    COMPLETE.set(true);
    // SAFETY: The observer owns both references through the retirement check.
    unsafe {
        assert!(parent_of(window).is_null());
        assert!(!contains(parent, window));
        println!("transient retired unlinked");
        g_object_unref(window);
        g_object_unref(parent);
    }
    0
}

unsafe extern "C" fn on_unmanaged(window: Object, _: Object) {
    let Some((child, parent)) = OBSERVED.get() else {
        return;
    };
    if window != child {
        return;
    }
    // SAFETY: Both objects remain pinned from the UNMANAGING notification.
    unsafe {
        assert_eq!(parent_of(window), parent);
        assert!(contains(parent, window));
        println!("transient unmanaged linked");
        g_idle_add_full(0, after_retirement, ptr::null_mut(), None);
    }
}

unsafe extern "C" fn on_unmanaging(window: Object, _: Object) {
    if COMPLETE.get() || OBSERVED.get().is_some() {
        return;
    }
    // SAFETY: A live child supplies the parent during the signal. Keep one
    // strong reference to each object through the later comparison.
    unsafe {
        let parent = parent_of(window);
        if !parent.is_null() {
            assert!(contains(parent, window));
            OBSERVED.set(Some((g_object_ref(window), g_object_ref(parent))));
            println!("transient unmanaging linked");
        }
    }
}

unsafe extern "C" fn on_created(_: Object, window: Object, _: Object) {
    // SAFETY: The signal supplies a live MetaWindow on the compositor thread.
    unsafe {
        for (signal, callback) in [
            (c"unmanaging", on_unmanaging as *const c_void),
            (c"unmanaged", on_unmanaged as *const c_void),
        ] {
            g_signal_connect_data(window, signal.as_ptr(), callback, ptr::null_mut(), None, 0);
        }
    }
}

/// # Safety
/// The real compositor supplies its live MetaContext and error out pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn meta_context_start(context: Object, error: *mut Object) -> c_int {
    // SAFETY: Forward startup before connecting to the live display.
    unsafe {
        let start = symbol!(
            (-1_isize) as Object,
            c"meta_context_start",
            unsafe extern "C" fn(Object, *mut Object) -> c_int
        );
        let started = start(context, error);
        if started != 0 {
            assert_eq!(
                std::env::var("GR8_TRANSIENT_SANDBOX").as_deref(),
                Ok("true")
            );
            assert_eq!(std::env::var("GSETTINGS_BACKEND").as_deref(), Ok("memory"));
            let display = symbol!(
                ptr::null_mut(),
                c"meta_context_get_display",
                unsafe extern "C" fn(Object) -> Object
            )(context);
            g_signal_connect_data(
                display,
                c"window-created".as_ptr(),
                on_created as *const c_void,
                ptr::null_mut(),
                None,
                0,
            );
        }
        started
    }
}
