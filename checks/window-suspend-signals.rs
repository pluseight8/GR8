// SPDX-License-Identifier: GPL-2.0-or-later

//! Observe the suspension property of a real client in the disposable compositor.

use std::cell::Cell;
use std::ffi::{CStr, c_char, c_int, c_uint, c_ulong, c_void};
use std::{fs, mem, ptr};

type Object = *mut c_void;

#[repr(C)]
struct List {
    data: Object,
    next: *mut List,
    previous: *mut List,
}

#[link(name = "dl")]
unsafe extern "C" {
    fn dlsym(handle: Object, name: *const c_char) -> Object;
}

#[link(name = "glib-2.0")]
unsafe extern "C" {
    fn g_list_free(list: *mut List);
    fn g_timeout_add(
        interval: c_uint,
        callback: unsafe extern "C" fn(Object) -> c_int,
        data: Object,
    ) -> c_uint;
}

#[link(name = "gobject-2.0")]
unsafe extern "C" {
    fn g_object_get(instance: Object, first_property: *const c_char, ...);
    fn g_signal_connect_data(
        instance: Object,
        signal: *const c_char,
        handler: *const c_void,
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

const STATES: [c_int; 7] = [1, 2, 1, 2, 3, 1, 2];

thread_local! {
    static STEP: Cell<usize> = const { Cell::new(0) };
}

unsafe fn state(window: Object) -> c_int {
    let mut value: c_int = 0;
    // SAFETY: The live MetaWindow exposes an enum property. The variadic
    // argument points to writable storage for the GType enum's native int.
    unsafe {
        g_object_get(
            window,
            c"suspend-state".as_ptr(),
            &mut value as *mut c_int,
            ptr::null::<c_char>(),
        )
    };
    value
}

fn record(value: c_int) {
    let step = STEP.get();
    if step != 0 && value == STATES[step - 1] {
        return;
    }
    assert_eq!(STATES.get(step), Some(&value), "suspend transition {step}");
    println!("suspend-state {step}: {value}");
    fs::write(format!("/run/test/gr8-suspend-{step}"), b"").expect("signal the client");
    STEP.set(step + 1);
}

unsafe extern "C" fn notify(window: Object, _: Object, _: Object) {
    // SAFETY: The signal handler receives a live MetaWindow.
    record(unsafe { state(window) });
}

unsafe extern "C" fn unmanaged(_: Object, _: Object) {
    assert_eq!(STEP.get(), STATES.len());
    println!("suspend-state unmanaged");
    fs::write(format!("/run/test/gr8-suspend-{}", STATES.len()), b"").expect("record unmanage");
}

unsafe extern "C" fn observe(display: Object) -> c_int {
    // SAFETY: The compositor still owns its display. Each element refers to
    // a live window while this callback inspects its title and state.
    unsafe {
        let list_windows = symbol!(
            ptr::null_mut(),
            c"meta_display_list_all_windows",
            unsafe extern "C" fn(Object) -> *mut List
        );
        let title = symbol!(
            ptr::null_mut(),
            c"meta_window_get_title",
            unsafe extern "C" fn(Object) -> *const c_char
        );
        let hidden = symbol!(
            ptr::null_mut(),
            c"meta_window_is_hidden",
            unsafe extern "C" fn(Object) -> c_int
        );
        let list = list_windows(display);
        let mut item = list;
        let mut waiting = 1;
        while let Some(node) = item.as_ref() {
            let name = title(node.data);
            if !name.is_null()
                && CStr::from_ptr(name) == c"GR8 XWayland geometry probe"
                && hidden(node.data) == 0
                && state(node.data) == STATES[0]
            {
                g_signal_connect_data(
                    node.data,
                    c"notify::suspend-state".as_ptr(),
                    notify as *const c_void,
                    ptr::null_mut(),
                    None,
                    0,
                );
                g_signal_connect_data(
                    node.data,
                    c"unmanaged".as_ptr(),
                    unmanaged as *const c_void,
                    ptr::null_mut(),
                    None,
                    0,
                );
                record(STATES[0]);
                waiting = 0;
                break;
            }
            item = node.next;
        }
        g_list_free(list);
        waiting
    }
}

/// # Safety
///
/// The real compositor supplies its live MetaContext and error out pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn meta_context_start(context: Object, error: *mut Object) -> c_int {
    // SAFETY: Forward startup before installing the observer on the live display.
    unsafe {
        let start = symbol!(
            (-1_isize) as Object,
            c"meta_context_start",
            unsafe extern "C" fn(Object, *mut Object) -> c_int
        );
        let started = start(context, error);
        if started != 0 {
            assert_eq!(std::env::var("XDG_RUNTIME_DIR").as_deref(), Ok("/run/test"));
            assert_eq!(std::env::var("GSETTINGS_BACKEND").as_deref(), Ok("memory"));
            let display = symbol!(
                ptr::null_mut(),
                c"meta_context_get_display",
                unsafe extern "C" fn(Object) -> Object
            )(context);
            g_timeout_add(20, observe, display);
        }
        started
    }
}
