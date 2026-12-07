// SPDX-License-Identifier: GPL-2.0-or-later

//! Exercise a successor requested during synchronous visibility publication.

use std::cell::Cell;
use std::ffi::{CStr, c_char, c_int, c_uint, c_ulong, c_void};
use std::path::Path;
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
    fn g_object_ref(object: Object) -> Object;
    fn g_object_unref(object: Object);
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

thread_local! {
    static TARGET: Cell<Object> = const { Cell::new(ptr::null_mut()) };
    static MIXED_TARGETS: Cell<[Object; 2]> = const { Cell::new([ptr::null_mut(); 2]) };
    static EVENTS: Cell<c_uint> = const { Cell::new(0) };
}

unsafe fn contains(mut list: *mut List, window: Object) -> bool {
    // SAFETY: Signal arguments contain live links for this handler.
    while let Some(node) = unsafe { list.as_ref() } {
        if node.data == window {
            return true;
        }
        list = node.next;
    }
    false
}

unsafe extern "C" fn visibility_updated(
    _: Object,
    _: *mut List,
    shown: *mut List,
    hidden: *mut List,
    _: Object,
) {
    let target = TARGET.get();
    if target.is_null() {
        return;
    }
    // SAFETY: Both lists belong to the synchronous visibility signal. The
    // target remains pinned until the observer receives both notifications.
    unsafe {
        if contains(hidden, target) {
            assert_eq!(EVENTS.replace(1), 0);
            symbol!(
                ptr::null_mut(),
                c"meta_window_unminimize",
                unsafe extern "C" fn(Object)
            )(target);
        } else if contains(shown, target) {
            assert_eq!(EVENTS.replace(2), 1);
        }
    }
}

unsafe fn find_targets(display: Object, mixed: bool) -> [Object; 2] {
    let mut targets = [ptr::null_mut(); 2];
    // SAFETY: The compositor still owns the live display and the borrowed
    // windows in this synchronous list snapshot.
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
        let client_type = symbol!(
            ptr::null_mut(),
            c"meta_window_get_client_type",
            unsafe extern "C" fn(Object) -> c_int
        );
        let list = list_windows(display);
        let mut item = list;
        while let Some(node) = item.as_ref() {
            let name = title(node.data);
            if !name.is_null() && CStr::from_ptr(name) == c"GR8 Focus A" && hidden(node.data) == 0 {
                if !mixed {
                    targets[0] = node.data;
                    break;
                }
                targets[client_type(node.data) as usize] = node.data;
            }
            item = node.next;
        }
        g_list_free(list);
    }
    targets
}

unsafe extern "C" fn observe(display: Object) -> c_int {
    let target = TARGET.get();
    // SAFETY: This callback runs on the live compositor thread.
    unsafe {
        let hidden = symbol!(
            ptr::null_mut(),
            c"meta_window_is_hidden",
            unsafe extern "C" fn(Object) -> c_int
        );
        if !target.is_null() {
            if EVENTS.get() != 2 {
                return 1;
            }
            assert_eq!(hidden(target), 0);
            println!("visibility queue settled after both notifications");
            TARGET.set(ptr::null_mut());
            g_object_unref(target);
            fs::write("/run/test/gr8-focus-finished", b"").expect("release probe clients");
            return 0;
        }
        if !Path::new("/run/test/gr8-focus-ready").exists() {
            return 1;
        }
        let [target, _] = find_targets(display, false);
        if target.is_null() {
            return 1;
        }
        TARGET.set(g_object_ref(target));

        let minimize = symbol!(
            ptr::null_mut(),
            c"meta_window_minimize",
            unsafe extern "C" fn(Object)
        );
        let raise = symbol!(
            ptr::null_mut(),
            c"meta_window_raise",
            unsafe extern "C" fn(Object)
        );
        minimize(target);
        raise(target);
        assert_eq!(EVENTS.get(), 1);
        assert_ne!(hidden(target), 0);
        raise(target);
        let immediate = EVENTS.get() == 2;
        assert_eq!(hidden(target) == 0, immediate);
        let expected = std::env::var("GR8_EXPECT_SECOND_FLUSH").expect("set expected flush");
        assert_eq!(immediate.to_string(), expected);
        println!("visibility queue second flush synchronous={immediate}");
        // Keep the clients mapped until the original also drains its
        // pending successor through the normal asynchronous queue.
    }
    1
}

unsafe extern "C" fn visibility_updated_mixed(
    _: Object,
    _: *mut List,
    shown: *mut List,
    hidden: *mut List,
    _: Object,
) {
    let targets = MIXED_TARGETS.get();
    if targets[0].is_null() {
        return;
    }
    // SAFETY: The lists are borrowed by the synchronous visibility signal
    // and both test windows remain pinned throughout the two batches.
    unsafe {
        let invisible = targets.map(|target| contains(hidden, target));
        let visible = targets.map(|target| contains(shown, target));
        if invisible.contains(&true) {
            assert_eq!(invisible, [true; 2]);
            assert_eq!(EVENTS.replace(1), 0);
            let unminimize = symbol!(
                ptr::null_mut(),
                c"meta_window_unminimize",
                unsafe extern "C" fn(Object)
            );
            for target in targets {
                unminimize(target);
            }
            println!("visibility queue mixed hide batch contained Wayland and XWayland");
        } else if visible.contains(&true) {
            assert_eq!(visible, [true; 2]);
            assert_eq!(EVENTS.replace(2), 1);
            println!("visibility queue mixed show batch contained Wayland and XWayland");
        }
    }
}

unsafe extern "C" fn observe_mixed(display: Object) -> c_int {
    let targets = MIXED_TARGETS.get();
    // SAFETY: The live compositor owns its display. The targets are pinned
    // during the two native batches and released before the test clients exit.
    unsafe {
        if !targets[0].is_null() {
            if EVENTS.get() != 2 {
                return 1;
            }
            MIXED_TARGETS.set([ptr::null_mut(); 2]);
            for target in targets {
                g_object_unref(target);
            }
            fs::write("/run/test/gr8-focus-finished", b"").expect("release probe clients");
            return 0;
        }
        if !Path::new("/run/test/gr8-mixed-queue-start").exists() {
            return 1;
        }
        let targets = find_targets(display, true);
        if targets.iter().any(|target| target.is_null()) {
            return 1;
        }
        MIXED_TARGETS.set(targets.map(|target| g_object_ref(target)));
        let minimize = symbol!(
            ptr::null_mut(),
            c"meta_window_minimize",
            unsafe extern "C" fn(Object)
        );
        for target in targets {
            minimize(target);
        }
    }
    1
}

/// # Safety
///
/// The real compositor supplies its live MetaContext and error out pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn meta_context_start(context: Object, error: *mut Object) -> c_int {
    // SAFETY: Forward startup before installing handlers on the live display.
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
            let (visibility, observe): (*const c_void, unsafe extern "C" fn(Object) -> c_int) =
                if std::env::var("GR8_WINDOW_QUEUE_TEST").as_deref() == Ok("mixed") {
                    (visibility_updated_mixed as *const c_void, observe_mixed)
                } else {
                    (visibility_updated as *const c_void, observe)
                };
            g_signal_connect_data(
                display,
                c"window-visibility-updated".as_ptr(),
                visibility,
                ptr::null_mut(),
                None,
                0,
            );
            g_timeout_add(20, observe, display);
        }
        started
    }
}
