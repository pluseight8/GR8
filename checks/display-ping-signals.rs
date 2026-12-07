// SPDX-License-Identifier: GPL-2.0-or-later

//! Observe real client round trips and liveness notifications in a private compositor.

use std::{
    cell::Cell,
    ffi::{CStr, c_char, c_int, c_ulong, c_void},
    fs, mem,
    path::Path,
    ptr,
    time::{Duration, Instant},
};

type Object = *mut c_void;
const TIMEOUT: u32 = 600;
const READY: &str = "/run/test/gr8-ping-ready";
const FINISHED: &str = "/run/test/gr8-ping-finished";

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
    fn g_timeout_add(
        interval: u32,
        callback: unsafe extern "C" fn(Object) -> c_int,
        data: Object,
    ) -> u32;
}

#[link(name = "gobject-2.0")]
unsafe extern "C" {
    fn g_object_ref(object: Object) -> Object;
    fn g_object_unref(object: Object);
    fn g_object_get(object: Object, first_property_name: *const c_char, ...);
    fn g_signal_handler_disconnect(object: Object, handler: c_ulong);
    fn g_signal_connect_data(
        object: Object,
        signal: *const c_char,
        handler: *const c_void,
        data: Object,
        destroy: Option<unsafe extern "C" fn(Object, Object)>,
        flags: u32,
    ) -> c_ulong;
}

#[link(name = "gio-2.0")]
unsafe extern "C" {
    fn g_settings_new(schema: *const c_char) -> Object;
    fn g_settings_set_uint(settings: Object, key: *const c_char, value: u32) -> c_int;
}

type Start = unsafe extern "C" fn(Object, *mut Object) -> c_int;
type Display = unsafe extern "C" fn(Object) -> Object;
type Windows = unsafe extern "C" fn(Object) -> *mut List;
type Title = unsafe extern "C" fn(Object) -> *const c_char;
type Now = unsafe extern "C" fn(Object) -> u32;
type Check = unsafe extern "C" fn(Object, u32);

struct Api {
    windows: Windows,
    title: Title,
    now: Now,
    check: Check,
}

unsafe fn symbol(handle: Object, name: &CStr) -> Object {
    // SAFETY: The lookup takes an accessible, terminated name and dl handle.
    let symbol = unsafe { dlsym(handle, name.as_ptr()) };
    assert!(!symbol.is_null(), "missing {name:?}");
    symbol
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Wait,
    Initial,
    Timeout,
    Recover,
    Close,
    Late,
}

struct Probe {
    api: Api,
    display: Object,
    window: Cell<Object>,
    signal: Cell<c_ulong>,
    phase: Cell<Phase>,
    since: Cell<Instant>,
    notifications: Cell<u32>,
    serial: Cell<u32>,
}

impl Probe {
    fn switch(&self, phase: Phase) {
        self.phase.set(phase);
        self.since.set(Instant::now());
    }

    fn elapsed(&self) -> Duration {
        self.since.get().elapsed()
    }

    fn ping(&self, window: Object, serial: u32) {
        // SAFETY: The probe holds a strong reference to this live window.
        unsafe { (self.api.check)(window, serial) };
    }

    fn find_window(&self) -> Object {
        let mut found = ptr::null_mut();
        // SAFETY: The active display owns all window objects; free the
        // independently returned list after comparing their borrowed titles.
        unsafe {
            let list = (self.api.windows)(self.display);
            let mut cursor = list;
            while let Some(node) = cursor.as_ref() {
                let title = (self.api.title)(node.data);
                if !title.is_null() && CStr::from_ptr(title) == c"GR8 Ping Probe" {
                    found = node.data;
                    break;
                }
                cursor = node.next;
            }
            g_list_free(list);
        }
        found
    }
}

fn alive(window: Object) -> bool {
    let mut value: c_int = 0;
    // SAFETY: Window is pinned and is-alive is a GObject boolean property;
    // its output is a writable gboolean terminated by a null property name.
    unsafe {
        g_object_get(
            window,
            c"is-alive".as_ptr(),
            &mut value,
            ptr::null::<c_char>(),
        );
    }
    value != 0
}

unsafe extern "C" fn notified(window: Object, _: Object, data: Object) {
    // SAFETY: The fixture owns Probe until after dropping the observed window.
    let probe = unsafe { &*data.cast::<Probe>() };
    let notifications = probe.notifications.get();
    probe.notifications.set(notifications + 1);
    match (notifications, probe.phase.get(), alive(window)) {
        (0, Phase::Timeout, false) => {
            println!("ping timeout published alive=false");
            // A timer that is publishing timeout remains registered through
            // this signal, so a synchronously nested request cannot send.
            probe.ping(window, probe.serial.get().wrapping_add(11));
        }
        (1, Phase::Recover, true) => println!("next pong published alive=true"),
        _ => panic!("unexpected is-alive notification"),
    }
}

unsafe extern "C" fn step(data: Object) -> c_int {
    // SAFETY: The main context holds the allocated probe until completion.
    let probe = unsafe { &*data.cast::<Probe>() };
    let guard = Duration::from_millis(u64::from(TIMEOUT) + 200);
    assert!(
        probe.elapsed() < Duration::from_secs(8),
        "ping lifecycle stalled"
    );

    match probe.phase.get() {
        Phase::Wait if Path::new(READY).exists() => {
            let window = probe.find_window();
            if window.is_null() {
                return 1;
            }
            // SAFETY: The display has a live window; pin it beyond unmanage.
            unsafe {
                probe.window.set(g_object_ref(window));
                probe.signal.set(g_signal_connect_data(
                    window,
                    c"notify::is-alive".as_ptr(),
                    notified as *const c_void,
                    data,
                    None,
                    0,
                ));
                probe.serial.set((probe.api.now)(probe.display).max(1));
            }
            assert!(alive(window));
            probe.switch(Phase::Initial);
            probe.ping(window, probe.serial.get());
            probe.ping(window, probe.serial.get().wrapping_add(1));
        }
        Phase::Initial if probe.elapsed() >= guard => {
            assert!(alive(probe.window.get()));
            assert_eq!(probe.notifications.get(), 0);
            println!("immediate pong kept alive=true");
            probe.switch(Phase::Timeout);
            // Reuse the first timestamp only once the real pong consumed it.
            probe.ping(probe.window.get(), probe.serial.get());
        }
        Phase::Timeout if probe.notifications.get() == 1 => {
            probe.switch(Phase::Recover);
            probe.ping(probe.window.get(), probe.serial.get().wrapping_add(2));
        }
        Phase::Recover if probe.notifications.get() == 2 => {
            probe.switch(Phase::Close);
            probe.ping(probe.window.get(), probe.serial.get().wrapping_add(3));
        }
        Phase::Close | Phase::Late if probe.elapsed() >= guard => {
            assert!(probe.find_window().is_null());
            assert!(alive(probe.window.get()));
            assert_eq!(probe.notifications.get(), 2);
            if probe.phase.get() == Phase::Close
                && std::env::var_os("GR8_DISPLAY_PING_CHECK_UNMANAGED").is_some()
            {
                probe.switch(Phase::Late);
                probe.ping(probe.window.get(), probe.serial.get().wrapping_add(4));
                return 1;
            }
            if probe.phase.get() == Phase::Late {
                println!("new ping ignored on retained unmanaged window");
            }
            println!("window with pending ping removed without timeout");
            fs::write(FINISHED, []).expect("publish compositor result");
            // SAFETY: Disconnect while the window is still pinned, then
            // drop the probe. No further source dispatch is requested.
            unsafe {
                g_signal_handler_disconnect(probe.window.get(), probe.signal.get());
                g_object_unref(probe.window.get());
                drop(Box::from_raw(data.cast::<Probe>()));
            }
            return 0;
        }
        _ => {}
    }
    1
}

/// # Safety
///
/// Called with a valid native Mutter context and GError result pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn meta_context_start(context: Object, error: *mut Object) -> c_int {
    // SAFETY: These names have public Mutter ABI signatures. The original
    // startup runs before registering any effects on its display.
    unsafe {
        let next: Start = mem::transmute(symbol((-1_isize) as Object, c"meta_context_start"));
        let started = next(context, error);
        if started == 0 || std::env::var_os("GR8_DISPLAY_PING_TEST").is_none() {
            return started;
        }
        assert_eq!(std::env::var("XDG_RUNTIME_DIR").as_deref(), Ok("/run/test"));
        assert_eq!(std::env::var("GSETTINGS_BACKEND").as_deref(), Ok("memory"));
        let settings = g_settings_new(c"org.gnome.mutter".as_ptr());
        assert_ne!(
            g_settings_set_uint(settings, c"check-alive-timeout".as_ptr(), TIMEOUT),
            0
        );
        g_object_unref(settings);
        let handle = ptr::null_mut();
        let display: Display = mem::transmute(symbol(handle, c"meta_context_get_display"));
        let probe = Box::new(Probe {
            api: Api {
                windows: mem::transmute::<Object, Windows>(symbol(
                    handle,
                    c"meta_display_list_all_windows",
                )),
                title: mem::transmute::<Object, Title>(symbol(handle, c"meta_window_get_title")),
                now: mem::transmute::<Object, Now>(symbol(
                    handle,
                    c"meta_display_get_current_time_roundtrip",
                )),
                check: mem::transmute::<Object, Check>(symbol(handle, c"meta_window_check_alive")),
            },
            display: display(context),
            window: Cell::new(ptr::null_mut()),
            signal: Cell::new(0),
            phase: Cell::new(Phase::Wait),
            since: Cell::new(Instant::now()),
            notifications: Cell::new(0),
            serial: Cell::new(0),
        });
        g_timeout_add(20, step, Box::into_raw(probe).cast());
        started
    }
}
