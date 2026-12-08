// SPDX-License-Identifier: GPL-2.0-or-later

//! Observe synchronous window signals during first-show focus.

use std::cell::Cell;
use std::ffi::{CStr, c_char, c_int, c_uint, c_ulong, c_void};
use std::path::Path;
use std::{fs, mem, ptr};

type Object = *mut c_void;

#[link(name = "dl")]
unsafe extern "C" {
    fn dlsym(handle: Object, name: *const c_char) -> Object;
}

#[link(name = "glib-2.0")]
unsafe extern "C" {
    fn g_list_find(list: Object, data: *const c_void) -> Object;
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

#[path = "launch-context-live.rs"]
mod launch_context_live;

thread_local! {
    static TARGET: Cell<Object> = const { Cell::new(ptr::null_mut()) };
    static MAPPING_INHIBITED: Cell<bool> = const { Cell::new(false) };
    static FOCUSED: Cell<bool> = const { Cell::new(false) };
    static INSIDE_RAISE: Cell<bool> = const { Cell::new(false) };
    static NESTED: Cell<bool> = const { Cell::new(false) };
    static SHOWN: Cell<bool> = const { Cell::new(false) };
}

unsafe extern "C" fn on_shown(window: Object, _: Object) {
    if window == TARGET.get() {
        assert!(FOCUSED.get() && NESTED.get());
        assert!(!INSIDE_RAISE.get());
        // SAFETY: The signal borrows a live window and neither getter
        // changes its owned metadata.
        unsafe {
            type Text = unsafe extern "C" fn(Object) -> *const c_char;
            let title = symbol!(ptr::null_mut(), c"meta_window_get_title", Text)(window);
            let class = symbol!(ptr::null_mut(), c"meta_window_get_wm_class", Text)(window);
            let startup = symbol!(ptr::null_mut(), c"meta_window_get_startup_id", Text)(window);
            let remote = symbol!(
                ptr::null_mut(),
                c"meta_window_is_remote",
                unsafe extern "C" fn(Object) -> c_int
            )(window);
            assert!(!title.is_null() && !class.is_null());
            assert!(CStr::from_ptr(title).to_bytes().starts_with(b"GR8"));
            assert_eq!(CStr::from_ptr(class), c"org.gnome.GR8.MetadataProbe");
            if std::env::var_os("GR8_FIRST_SHOW_X11").is_some() {
                assert_ne!(remote, 0);
                let host = b"gr8-remote.invalid";
                assert!(
                    CStr::from_ptr(title)
                        .to_bytes()
                        .windows(host.len())
                        .any(|part| part == host)
                );
                assert!(!startup.is_null());
                assert_eq!(CStr::from_ptr(startup), c"gr8-group-launch");
            } else {
                assert_eq!(remote, 0);
                assert!(startup.is_null());
            }
        }
        println!("window metadata published with client title and class");
        println!("window startup ID matches backend");
        println!("window remote classification matches backend");
        assert!(!SHOWN.replace(true));
        println!("first show shown");
    }
}

unsafe extern "C" fn on_raised(window: Object, _: Object) {
    if window == TARGET.get() && INSIDE_RAISE.get() {
        assert!(FOCUSED.get() && !SHOWN.get());
        assert!(!NESTED.replace(true));
        println!("first show nested raise");
    }
}

unsafe extern "C" fn on_created(_: Object, window: Object, _: Object) {
    if !TARGET.get().is_null() || SHOWN.get() {
        return;
    }
    let xwayland = std::env::var_os("GR8_FIRST_SHOW_X11").is_some();
    if xwayland && !Path::new("/run/test/gr8-first-show-armed").exists() {
        return;
    }
    // SAFETY: The signal provides a live MetaWindow. Only the first standard
    // client window in this disposable compositor is selected.
    unsafe {
        let kind = symbol!(
            ptr::null_mut(),
            c"meta_window_get_window_type",
            unsafe extern "C" fn(Object) -> c_int
        );
        if kind(window) != 0 {
            return;
        }
        let actor = symbol!(
            ptr::null_mut(),
            c"meta_window_get_compositor_private",
            unsafe extern "C" fn(Object) -> Object
        )(window);
        let workspace = symbol!(
            ptr::null_mut(),
            c"meta_window_get_workspace",
            unsafe extern "C" fn(Object) -> Object
        )(window);
        assert!(!actor.is_null() && !workspace.is_null());
        let sandbox_id = symbol!(
            ptr::null_mut(),
            c"meta_window_get_sandboxed_app_id",
            unsafe extern "C" fn(Object) -> *const c_char
        )(window);
        assert!(sandbox_id.is_null());
        println!("window sandbox identity absent for ordinary client");
        println!("window creation published with actor and workspace");
        TARGET.set(g_object_ref(window));
        for (name, handler) in [
            (c"shown", on_shown as *const c_void),
            (c"raised", on_raised as *const c_void),
        ] {
            g_signal_connect_data(window, name.as_ptr(), handler, ptr::null_mut(), None, 0);
        }
        if xwayland {
            // A frame can map before the first visibility pass. Force that
            // pass to hide the target so the eventual show emits `shown`.
            MAPPING_INHIBITED.set(true);
            symbol!(
                ptr::null_mut(),
                c"meta_window_inhibit_mapped",
                unsafe extern "C" fn(Object)
            )(window);
        }
    }
}

unsafe extern "C" fn on_visibility(
    _: Object,
    unplaced: Object,
    _: Object,
    hidden: Object,
    _: Object,
) {
    if !MAPPING_INHIBITED.get() {
        return;
    }
    let target = TARGET.get();
    // SAFETY: The signal borrows both lists for the duration of this call.
    // The test holds its target until after the required `shown` notification.
    unsafe {
        if g_list_find(hidden, target).is_null() && g_list_find(unplaced, target).is_null() {
            return;
        }
        let is_hidden = symbol!(
            ptr::null_mut(),
            c"meta_window_is_hidden",
            unsafe extern "C" fn(Object) -> c_int
        );
        // The unplaced list may contain windows kept hidden by this pass.
        assert_ne!(is_hidden(target), 0);
        assert!(!FOCUSED.get() && !SHOWN.get());
        MAPPING_INHIBITED.set(false);
        symbol!(
            ptr::null_mut(),
            c"meta_window_uninhibit_mapped",
            unsafe extern "C" fn(Object)
        )(target);
    }
}

unsafe extern "C" fn on_focus(_: Object, window: Object, _: i64, _: Object) {
    if window.is_null() || window != TARGET.get() || SHOWN.get() {
        return;
    }
    assert!(!MAPPING_INHIBITED.get());
    assert!(!FOCUSED.replace(true), "first-show focus repeated");
    println!("first show focus");
    INSIDE_RAISE.set(true);
    // SAFETY: This ordinary raise runs on the pinned live window while its
    // first-show focus callback is active.
    unsafe {
        symbol!(
            ptr::null_mut(),
            c"meta_window_raise",
            unsafe extern "C" fn(Object)
        )(window);
    }
    INSIDE_RAISE.set(false);
    assert!(
        NESTED.get(),
        "the raise did not synchronously emit its signal"
    );
}

unsafe extern "C" fn finish(_: Object) -> c_int {
    if !SHOWN.get() || !Path::new("/run/test/gr8-focus-ready").exists() {
        return 1;
    }
    let target = TARGET.replace(ptr::null_mut());
    // SAFETY: The observer owns this target reference until the scenario completes.
    unsafe { g_object_unref(target) };
    fs::write("/run/test/gr8-focus-finished", b"").expect("release probe clients");
    0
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
            for (name, handler) in [
                (c"window-created", on_created as *const c_void),
                (c"focus-window", on_focus as *const c_void),
                (c"window-visibility-updated", on_visibility as *const c_void),
            ] {
                g_signal_connect_data(display, name.as_ptr(), handler, ptr::null_mut(), None, 0);
            }
            launch_context_live::check(display);
            g_timeout_add(20, finish, display);
        }
        started
    }
}
