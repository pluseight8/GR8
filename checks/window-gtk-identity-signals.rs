// SPDX-License-Identifier: GPL-2.0-or-later

//! Observe XWayland GTK metadata and hints through GObject and the public getters.

use super::{CStr, Object, c_char, c_int, c_void, connect, dlsym, fs, mem, ptr, read_list};
use std::{cell::Cell, sync::OnceLock};

#[path = "gtk-identity-fixture.rs"]
mod fixture;

api! {
    window_get_gtk_application_id(Object) -> *const c_char;
    window_get_gtk_unique_bus_name(Object) -> *const c_char;
    window_get_gtk_app_menu_object_path(Object) -> *const c_char;
    window_get_gtk_menubar_object_path(Object) -> *const c_char;
    window_get_gtk_application_object_path(Object) -> *const c_char;
    window_get_gtk_window_object_path(Object) -> *const c_char;
    window_get_mutter_hints(Object) -> *const c_char;
}

static API: OnceLock<Api> = OnceLock::new();
const NAMES: [&CStr; 6] = [
    c"gtk-application-id",
    c"gtk-unique-bus-name",
    c"gtk-app-menu-object-path",
    c"gtk-menubar-object-path",
    c"gtk-application-object-path",
    c"gtk-window-object-path",
];

thread_local! {
    static OBSERVATIONS: Cell<usize> = const { Cell::new(0) };
    static HINT_STEPS: Cell<usize> = const { Cell::new(0) };
}

// SAFETY: These signatures match the GLib and GObject APIs.
#[link(name = "gobject-2.0")]
#[link(name = "glib-2.0")]
unsafe extern "C" {
    fn g_param_spec_get_name(spec: Object) -> *const c_char;
    fn g_object_get(object: Object, property: *const c_char, ...);
    fn g_free(memory: Object);
}

unsafe fn check_value(window: Object, field: usize, expected: Option<&CStr>) {
    let api = API.get().expect("observer registered");
    let getters = [
        api.window_get_gtk_application_id,
        api.window_get_gtk_unique_bus_name,
        api.window_get_gtk_app_menu_object_path,
        api.window_get_gtk_menubar_object_path,
        api.window_get_gtk_application_object_path,
        api.window_get_gtk_window_object_path,
    ];
    // SAFETY: The signal or timer holds the window. Its borrowed string is
    // read and compared before any further dispatch.
    unsafe { check_text(window, NAMES[field], getters[field](window), expected) };
}

unsafe fn check_text(
    window: Object,
    property: &CStr,
    borrowed: *const c_char,
    expected: Option<&CStr>,
) {
    let mut copied: *mut c_char = ptr::null_mut();
    // SAFETY: The caller supplies a live window and its borrowed string.
    unsafe {
        g_object_get(
            window,
            property.as_ptr(),
            &mut copied,
            ptr::null::<c_char>(),
        );
        let borrowed = (!borrowed.is_null()).then(|| CStr::from_ptr(borrowed));
        let property = (!copied.is_null()).then(|| CStr::from_ptr(copied));
        assert_eq!(borrowed, expected);
        assert_eq!(property, expected);
        g_free(copied.cast());
    }
}

unsafe fn observe_hints(window: Object, barrier: bool) {
    let seen = OBSERVATIONS.get();
    assert_eq!(seen, NAMES.len() * 3);
    let step = HINT_STEPS.get();
    let stage = step / 2;
    assert!(stage < fixture::HINTS.len() && barrier == (step % 2 == 1));
    let api = API.get().expect("observer registered");
    // SAFETY: Notify borrows the window while reading its getter and property.
    unsafe {
        check_text(
            window,
            c"mutter-hints",
            (api.window_get_mutter_hints)(window),
            fixture::HINTS[stage],
        );
    }
    let event = if barrier { "barrier" } else { "notify" };
    println!("mutter hints {stage} {event}");
    HINT_STEPS.set(step + 1);
    fs::write(fixture::marker(seen + step + 1), []).unwrap();
}

unsafe extern "C" fn notified(window: Object, property: Object, _: Object) {
    // SAFETY: The notify signal supplies a live GParamSpec with a stable name.
    let name = unsafe { CStr::from_ptr(g_param_spec_get_name(property)) };
    if name == c"mutter-hints" {
        // SAFETY: The notify callback supplies a live window.
        unsafe { observe_hints(window, false) };
        return;
    }
    if !name.to_bytes().starts_with(b"gtk-") {
        return;
    }
    let seen = OBSERVATIONS.get();
    if seen == NAMES.len() * 3 {
        assert_eq!(name, NAMES[0]);
        // SAFETY: The notify callback supplies a live window.
        unsafe { observe_hints(window, true) };
        return;
    }
    let stage = seen / NAMES.len() + 1;
    let field = seen % NAMES.len();
    assert!(stage <= 3);
    assert_eq!(name, NAMES[field]);
    // SAFETY: The signal keeps this window valid for the getter calls.
    let expected = (stage <= 2).then_some(fixture::VALUES[field]);
    unsafe { check_value(window, field, expected) };
    println!("gtk identity {stage} {}", name.to_string_lossy());
    OBSERVATIONS.set(seen + 1);
    fs::write(fixture::marker(seen + 1), []).unwrap();
}

pub(super) unsafe extern "C" fn observe(display: Object) -> c_int {
    // SAFETY: This timeout runs on the compositor thread with a live display.
    unsafe {
        for window in read_list((super::api().display_list_all_windows)(display)) {
            let title = (super::api().window_get_title)(window);
            if title.is_null() || CStr::from_ptr(title) != fixture::TITLE {
                continue;
            }
            API.get_or_init(|| Api::load());
            for field in 0..NAMES.len() {
                check_value(window, field, None);
            }
            let api = API.get().expect("observer registered");
            check_text(
                window,
                c"mutter-hints",
                (api.window_get_mutter_hints)(window),
                None,
            );
            connect(window, c"notify", notified as *const c_void);
            fs::write(fixture::marker(0), []).unwrap();
            return 0;
        }
    }
    1
}
