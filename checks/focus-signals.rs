// SPDX-License-Identifier: GPL-2.0-or-later

//! Preloaded in the isolated compositor to exercise synchronous focus callbacks.

use std::{
    cell::Cell,
    env,
    ffi::{CStr, c_char, c_int, c_uint, c_ulong, c_void},
    fs, mem,
    path::Path,
    ptr,
    sync::OnceLock,
    thread,
    time::{Duration, Instant},
};

type Object = *mut c_void;

#[repr(C)]
struct List {
    data: Object,
    next: *mut List,
    prev: *mut List,
}

#[link(name = "dl")]
unsafe extern "C" {
    fn dlsym(handle: Object, name: *const c_char) -> Object;
}

#[link(name = "glib-2.0")]
unsafe extern "C" {
    fn g_list_free(list: *mut List);
    fn g_main_context_iteration(context: Object, may_block: c_int) -> c_int;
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
    fn g_object_notify(object: Object, property: *const c_char);
    fn g_object_set_data_full(
        object: Object,
        key: *const c_char,
        data: Object,
        destroy: unsafe extern "C" fn(Object),
    );
    fn g_signal_connect_data(
        instance: Object,
        signal: *const c_char,
        handler: *const c_void,
        data: Object,
        destroy: Option<unsafe extern "C" fn(Object, Object)>,
        flags: c_uint,
    ) -> c_ulong;
}

macro_rules! api {
    ($($name:ident($($arg:ty),*) $(-> $ret:ty)?;)*) => {
        struct Api { $($name: unsafe extern "C" fn($($arg),*) $(-> $ret)?,)* }
        impl Api {
            unsafe fn load() -> Self {
                Self { $($name: {
                    let name = concat!("meta_", stringify!($name), "\0");
                    let symbol = unsafe { dlsym(ptr::null_mut(), name.as_ptr().cast()) };
                    assert!(!symbol.is_null(), "missing {name}");
                    unsafe { mem::transmute::<Object, unsafe extern "C" fn($($arg),*) $(-> $ret)?>(symbol) }
                },)* }
            }
        }
    };
}

#[path = "tile-partner-signals.rs"]
mod tile_partner_signals;
#[path = "window-gtk-identity-signals.rs"]
mod window_gtk_identity_signals;
#[path = "window-stamp-signals.rs"]
mod window_stamp_signals;
#[path = "workspace-membership-signals.rs"]
mod workspace_membership_signals;
#[path = "workspace-switch-signals.rs"]
mod workspace_switch_signals;

api! {
    context_get_backend(Object) -> Object;
    context_get_display(Object) -> Object;
    backend_get_default_seat(Object) -> Object;
    display_list_all_windows(Object) -> *mut List;
    display_get_focus_window(Object) -> Object;
    display_get_tab_list(Object, c_int, Object) -> *mut List;
    display_get_current_time_roundtrip(Object) -> u32;
    window_get_title(Object) -> *const c_char;
    window_get_icon_geometry(Object, *mut [c_int; 4]) -> c_int;
    window_has_focus(Object) -> c_int;
    window_focus(Object, u32);
    window_activate(Object, u32);
    window_delete(Object, u32);
    window_get_workspace(Object) -> Object;
}

static API: OnceLock<Api> = OnceLock::new();
static MODE: OnceLock<String> = OnceLock::new();

thread_local! {
    static ICON_GEOMETRY_STEP: Cell<usize> = const { Cell::new(0) };
}

unsafe extern "C" fn observe_icon_geometry(display: Object) -> c_int {
    const EXPECTED: [Option<[c_int; 4]>; 4] =
        [None, Some([12, 34, 56, 78]), Some([300, 240, 15, 16]), None];
    const SENTINEL: [c_int; 4] = [-29, -31, -37, -41];
    let step = ICON_GEOMETRY_STEP.get();
    // SAFETY: The timeout runs on the live compositor's main thread. The
    // borrowed windows and titles are used only during this callback.
    unsafe {
        for window in read_list((api().display_list_all_windows)(display)) {
            let title = (api().window_get_title)(window);
            if title.is_null() || CStr::from_ptr(title) != c"GR8 icon geometry" {
                continue;
            }
            let mut rectangle = SENTINEL;
            let present = (api().window_get_icon_geometry)(window, &mut rectangle) != 0;
            let query = (api().window_get_icon_geometry)(window, ptr::null_mut()) != 0;
            assert_eq!(present, query);
            assert!(present || rectangle == SENTINEL);
            let observed = present.then_some(rectangle);
            if observed == EXPECTED[step] {
                println!("icon geometry {observed:?} null-query={query} output={rectangle:?}");
                fs::write(format!("/run/test/gr8-icon-ready-{step}"), []).unwrap();
                ICON_GEOMETRY_STEP.set(step + 1);
                return c_int::from(step + 1 < EXPECTED.len());
            }
            break;
        }
    }
    1
}

#[derive(Clone, Copy)]
struct Probe {
    windows: [Object; 3],
    timestamp: u32,
}

thread_local! {
    static PROBE: Cell<Option<Probe>> = const { Cell::new(None) };
    static TRIGGERED: Cell<bool> = const { Cell::new(false) };
    static BRIDGING_SIGNAL: Cell<bool> = const { Cell::new(false) };
    static UNMANAGED: Cell<bool> = const { Cell::new(false) };
}

fn api() -> &'static Api {
    API.get().expect("Mutter test API was not initialized")
}

fn mode() -> &'static str {
    MODE.get().expect("focus test mode was not initialized")
}

unsafe fn connect(instance: Object, name: &CStr, handler: *const c_void) {
    // The test only connects callbacks with the registered signal signature.
    unsafe { g_signal_connect_data(instance, name.as_ptr(), handler, ptr::null_mut(), None, 0) };
}

unsafe extern "C" fn prepare_shutdown(context: Object, _: Object) {
    // Drop the virtual keyboard while the backend still owns a live seat.
    unsafe {
        g_object_set_data_full(
            context,
            c"gr8-focus-keyboard".as_ptr(),
            ptr::null_mut(),
            g_object_unref,
        );
    }
}

unsafe fn label(window: Object) -> &'static str {
    if window.is_null() {
        return "-";
    }
    let title = unsafe { (api().window_get_title)(window) };
    if title.is_null() {
        return "?";
    }
    match unsafe { CStr::from_ptr(title) }.to_bytes() {
        b"GR8 Focus A" => "A",
        b"GR8 Focus B" => "B",
        b"GR8 Focus C" => "C",
        _ => "?",
    }
}

unsafe extern "C" fn focus_signal(display: Object, target: Object, _: i64, _: Object) {
    let Some(probe) = PROBE.get() else {
        return;
    };
    unsafe {
        println!("focus signal {}", label(target));
        if target != probe.windows[1]
            || !matches!(mode(), "signal" | "cross-signal" | "destroy")
            || TRIGGERED.replace(true)
        {
            return;
        }
        if mode() == "signal" {
            println!("focus nested C");
            (api().window_focus)(probe.windows[2], probe.timestamp);
            return;
        }
        if mode() == "cross-signal" {
            println!("focus bridge through display notify");
            BRIDGING_SIGNAL.set(true);
            g_object_notify(display, c"focus-window".as_ptr());
            return;
        }
        println!("focus close B");
        (api().window_delete)(target, probe.timestamp);
        let deadline = Instant::now() + Duration::from_secs(3);
        while !UNMANAGED.get() && Instant::now() < deadline {
            g_main_context_iteration(ptr::null_mut(), 0);
            thread::sleep(Duration::from_millis(1));
        }
        if !UNMANAGED.get() {
            println!("focus close timed out");
        }
    }
}

unsafe extern "C" fn display_notify(display: Object, _: Object, _: Object) {
    if let Some(probe) = PROBE.get() {
        unsafe {
            println!(
                "focus notify display {}",
                label((api().display_get_focus_window)(display))
            );
            if BRIDGING_SIGNAL.replace(false) {
                println!("focus nested C");
                (api().window_focus)(probe.windows[2], probe.timestamp);
            }
        }
    }
}

unsafe extern "C" fn late_focus_signal(_: Object, target: Object, _: i64, _: Object) {
    if PROBE.get().is_some() && matches!(mode(), "signal" | "cross-signal") {
        unsafe { println!("focus late listener {}", label(target)) };
    }
}

unsafe extern "C" fn appearance_notify(window: Object, _: Object, _: Object) {
    let Some(probe) = PROBE.get() else {
        return;
    };
    unsafe {
        let focused = (api().window_has_focus)(window) != 0;
        println!("focus notify window {} {focused}", label(window));
        if mode() == "blur" && window == probe.windows[0] && !focused && !TRIGGERED.replace(true) {
            println!("focus nested C");
            (api().window_activate)(probe.windows[2], probe.timestamp);
        }
    }
}

unsafe extern "C" fn unmanaged(window: Object, _: Object) {
    if PROBE.get().is_some() {
        unsafe { println!("focus unmanaged {}", label(window)) };
        UNMANAGED.set(true);
    }
}

unsafe fn read_list(list: *mut List) -> Vec<Object> {
    let mut objects = Vec::new();
    let mut node = list;
    unsafe {
        while let Some(entry) = node.as_ref() {
            objects.push(entry.data);
            node = entry.next;
        }
        g_list_free(list);
    }
    objects
}

unsafe extern "C" fn run_probe(display: Object) -> c_int {
    if !Path::new("/run/test/gr8-focus-ready").exists() {
        return 1;
    }
    let mut windows = [ptr::null_mut(); 3];
    unsafe {
        for window in read_list((api().display_list_all_windows)(display)) {
            if let Some(index) = ["A", "B", "C"]
                .iter()
                .position(|name| label(window) == *name)
            {
                windows[index] = window;
            }
        }
        if windows.iter().any(|window| window.is_null()) {
            return 1;
        }
        if mode() == "tile-partner" {
            tile_partner_signals::run(display, windows);
            return 0;
        }
        if matches!(mode(), "window-stamps" | "window-registry-mixed") {
            window_stamp_signals::run(display, windows, mode() == "window-registry-mixed");
            return 0;
        }
        if let Some(scenario) = mode().strip_prefix("workspace-") {
            workspace_switch_signals::run(display, windows, scenario);
            return 0;
        }
        if let Some(scenario) = mode().strip_prefix("membership-") {
            workspace_membership_signals::run(display, windows, scenario);
            return 0;
        }
        for window in windows {
            g_object_ref(window);
            connect(
                window,
                c"notify::appears-focused",
                appearance_notify as *const c_void,
            );
            connect(window, c"unmanaged", unmanaged as *const c_void);
        }
        let timestamp = (api().display_get_current_time_roundtrip)(display);
        (api().window_focus)(windows[0], timestamp);
        PROBE.set(Some(Probe { windows, timestamp }));
        println!("focus begin {}", mode());
        (api().window_focus)(windows[1], timestamp);
        let focused = (api().display_get_focus_window)(display);
        let flags = windows.map(|window| (api().window_has_focus)(window) != 0);
        let mru = read_list((api().display_get_tab_list)(
            display,
            4, // META_TAB_LIST_NORMAL_ALL_MRU
            (api().window_get_workspace)(windows[0]),
        ));
        let mru = mru
            .into_iter()
            .map(|window| label(window))
            .collect::<Vec<_>>();
        println!(
            "focus final {} flags={flags:?} mru={}",
            label(focused),
            mru.join("")
        );
        PROBE.set(None);
        for window in windows {
            g_object_unref(window);
        }
    }
    fs::write("/run/test/gr8-focus-finished", []).expect("could not write focus probe result");
    0
}

/// # Safety
///
/// The caller supplies the live Mutter context and GError out pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn meta_context_start(context: Object, error: *mut Object) -> c_int {
    unsafe {
        let next = dlsym((-1_isize) as Object, c"meta_context_start".as_ptr());
        if next.is_null() {
            return 0;
        }
        let start =
            mem::transmute::<Object, unsafe extern "C" fn(Object, *mut Object) -> c_int>(next);
        let started = start(context, error);
        if started != 0
            && let Ok(mode) = env::var("GR8_FOCUS_TRACE")
        {
            API.get_or_init(|| Api::load());
            if mode == "icon-geometry" {
                let display = (api().context_get_display)(context);
                g_timeout_add(20, observe_icon_geometry, display);
                return started;
            }
            if mode == "x11-gtk-identity" {
                let display = (api().context_get_display)(context);
                g_timeout_add(20, window_gtk_identity_signals::observe, display);
                return started;
            }
            MODE.get_or_init(|| mode);
            let backend = (api().context_get_backend)(context);
            let seat = (api().backend_get_default_seat)(backend);
            let create_device = dlsym(
                ptr::null_mut(),
                c"clutter_seat_create_virtual_device".as_ptr(),
            );
            assert!(!create_device.is_null());
            let create_device = mem::transmute::<
                Object,
                unsafe extern "C" fn(Object, c_int) -> Object,
            >(create_device);
            let keyboard = create_device(seat, 1); // CLUTTER_KEYBOARD_DEVICE
            assert!(!keyboard.is_null());
            g_object_set_data_full(
                context,
                c"gr8-focus-keyboard".as_ptr(),
                keyboard,
                g_object_unref,
            );
            connect(
                context,
                c"prepare-shutdown",
                prepare_shutdown as *const c_void,
            );
            let display = (api().context_get_display)(context);
            connect(display, c"focus-window", focus_signal as *const c_void);
            connect(display, c"focus-window", late_focus_signal as *const c_void);
            connect(
                display,
                c"notify::focus-window",
                display_notify as *const c_void,
            );
            g_timeout_add(20, run_probe, display);
        }
        started
    }
}
