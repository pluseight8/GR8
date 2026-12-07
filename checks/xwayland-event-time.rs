// SPDX-License-Identifier: GPL-2.0-or-later

//! Compare an actual XWayland PropertyNotify timestamp with the compositor clock.

use std::{
    ffi::{c_char, c_int, c_long, c_uint, c_ulong, c_void},
    fs,
    os::unix::fs::FileTypeExt,
    path::Path,
    ptr, thread,
    time::{Duration, Instant},
};

type Connection = *mut c_void;
type Window = c_ulong;

#[repr(C)]
#[derive(Clone, Copy)]
struct Property {
    kind: c_int,
    serial: c_ulong,
    send_event: c_int,
    display: Connection,
    window: Window,
    atom: c_ulong,
    time: c_ulong,
    state: c_int,
}

#[repr(C)]
union Event {
    property: Property,
    padding: [c_long; 24],
}

#[link(name = "X11")]
unsafe extern "C" {
    fn XOpenDisplay(name: *const c_char) -> Connection;
    fn XCloseDisplay(display: Connection) -> c_int;
    fn XDefaultRootWindow(display: Connection) -> Window;
    fn XCreateSimpleWindow(
        display: Connection,
        parent: Window,
        x: c_int,
        y: c_int,
        width: c_uint,
        height: c_uint,
        border: c_uint,
        border_color: c_ulong,
        background: c_ulong,
    ) -> Window;
    fn XStoreName(display: Connection, window: Window, title: *const c_char) -> c_int;
    fn XMapWindow(display: Connection, window: Window) -> c_int;
    fn XSync(display: Connection, discard: c_int) -> c_int;
    fn XSelectInput(display: Connection, window: Window, mask: c_long) -> c_int;
    fn XInternAtom(display: Connection, name: *const c_char, only_if_exists: c_int) -> c_ulong;
    fn XCheckTypedWindowEvent(
        display: Connection,
        window: Window,
        kind: c_int,
        event_return: *mut Event,
    ) -> c_int;
}

fn until<T>(mut observe: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        if let Some(value) = observe() {
            return value;
        }
        assert!(Instant::now() < deadline, "XWayland event probe timed out");
        thread::sleep(Duration::from_millis(10));
    }
}

fn main() {
    assert_eq!(std::env::var("XDG_RUNTIME_DIR").as_deref(), Ok("/run/test"));
    assert_eq!(std::env::var("GSETTINGS_BACKEND").as_deref(), Ok("memory"));
    assert!(
        std::env::var("XAUTHORITY")
            .unwrap()
            .starts_with("/run/test/.mutter-Xwaylandauth.")
    );
    assert_eq!(std::env::var("HOME").as_deref(), Ok("/home/test"));
    let display = std::env::var("DISPLAY").expect("private DISPLAY");
    let index = display.strip_prefix(':').expect("local display number");
    assert!(!index.is_empty() && index.bytes().all(|byte| byte.is_ascii_digit()));
    assert!(
        fs::metadata(format!("/tmp/.X11-unix/X{index}"))
            .expect("private X11 socket")
            .file_type()
            .is_socket()
    );
    assert!(!Path::new("/run/user").exists());
    // SAFETY: Xlib uses the isolated private connection. Every window,
    // initialized event buffer and C string belongs to the calling thread.
    unsafe {
        let display = XOpenDisplay(ptr::null());
        assert!(!display.is_null());
        let root = XDefaultRootWindow(display);
        let window = XCreateSimpleWindow(display, root, 40, 40, 300, 240, 0, 0, 0);
        XStoreName(display, window, c"GR8 Event Probe".as_ptr());
        XMapWindow(display, window);
        XSync(display, 0);
        until(|| {
            Path::new("/run/test/gr8-event-x11-ready")
                .is_file()
                .then_some(())
        });

        let wm_name = XInternAtom(display, c"WM_NAME".as_ptr(), 0);
        XSelectInput(display, window, 1 << 22); // PropertyChangeMask
        XStoreName(display, window, c"GR8 Event Observed".as_ptr());
        XSync(display, 0);

        let timestamp = until(|| {
            let mut event = Event { padding: [0; 24] };
            while XCheckTypedWindowEvent(display, window, 28, &mut event) != 0 {
                // PropertyNotify selects the initialized XPropertyEvent.
                if event.property.atom == wm_name {
                    return Some(event.property.time as u32);
                }
            }
            None
        });
        let observed = until(|| {
            fs::read_to_string("/run/test/gr8-event-x11-observed")
                .ok()
                .and_then(|value| value.parse::<u32>().ok())
        });
        assert_ne!(observed, 0);
        assert_eq!(timestamp, observed);
        println!("XWayland active time equals PropertyNotify time");
        fs::write("/run/test/gr8-event-x11-finished", []).expect("publish checked event");
        XCloseDisplay(display);
    }
}
