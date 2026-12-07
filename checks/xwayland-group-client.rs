// SPDX-License-Identifier: GPL-2.0-or-later

//! Exercise X11 group identities using real XWayland windows and WM_HINTS.

use std::{
    ffi::{CStr, c_char, c_int, c_long, c_uint, c_ulong, c_void},
    fs,
    os::unix::fs::FileTypeExt,
    path::Path,
    ptr, thread,
    time::{Duration, Instant},
};

type Connection = *mut c_void;
type Window = c_ulong;

#[repr(C)]
#[derive(Default)]
struct WmHints {
    flags: c_long,
    input: c_int,
    initial_state: c_int,
    icon_pixmap: c_ulong,
    icon_window: Window,
    icon_x: c_int,
    icon_y: c_int,
    icon_mask: c_ulong,
    window_group: Window,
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
    fn XDestroyWindow(display: Connection, window: Window) -> c_int;
    fn XSetWMHints(display: Connection, window: Window, hints: *mut WmHints) -> c_int;
    fn XSync(display: Connection, discard: c_int) -> c_int;
}

unsafe fn join(display: Connection, window: Window, leader: Window) {
    let mut hints = WmHints {
        flags: (1 << 0) | (1 << 6), // InputHint and WindowGroupHint
        input: 1,
        window_group: leader,
        ..WmHints::default()
    };
    // SAFETY: Xlib copies the initialized native hints onto a live window.
    unsafe { XSetWMHints(display, window, &mut hints) };
}

unsafe fn create(
    display: Connection,
    root: Window,
    leader: Window,
    title: &CStr,
    x: c_int,
) -> Window {
    // SAFETY: All XIDs belong to this isolated client connection.
    unsafe {
        let window = XCreateSimpleWindow(display, root, x, 40, 240, 180, 0, 0, 0);
        XStoreName(display, window, title.as_ptr());
        join(display, window, leader);
        XMapWindow(display, window);
        XSync(display, 0);
        window
    }
}

fn wait(marker: &str) {
    let path = Path::new("/run/test").join(marker);
    let deadline = Instant::now() + Duration::from_secs(8);
    while !path.is_file() {
        assert!(
            Instant::now() < deadline,
            "missing native group observation {marker}"
        );
        thread::sleep(Duration::from_millis(10));
    }
}

fn main() {
    assert_eq!(std::env::var("XDG_RUNTIME_DIR").as_deref(), Ok("/run/test"));
    assert_eq!(std::env::var("GSETTINGS_BACKEND").as_deref(), Ok("memory"));
    assert_eq!(std::env::var("HOME").as_deref(), Ok("/home/test"));
    assert!(!Path::new("/run/user").exists());
    let display = std::env::var("DISPLAY").expect("private DISPLAY");
    let index = display.strip_prefix(':').expect("local display number");
    assert!(!index.is_empty() && index.bytes().all(|byte| byte.is_ascii_digit()));
    assert!(
        fs::metadata(format!("/tmp/.X11-unix/X{index}"))
            .expect("private X11 socket")
            .file_type()
            .is_socket()
    );
    assert!(
        std::env::var("XAUTHORITY")
            .unwrap()
            .starts_with("/run/test/.mutter-Xwaylandauth.")
    );

    // SAFETY: All X calls use this private and live test connection. Hidden
    // leader windows remain live while managed windows move between groups.
    unsafe {
        let display = XOpenDisplay(ptr::null());
        assert!(!display.is_null());
        let root = XDefaultRootWindow(display);
        let first = XCreateSimpleWindow(display, root, 0, 0, 1, 1, 0, 0, 0);
        let second = XCreateSimpleWindow(display, root, 0, 0, 1, 1, 0, 0, 0);
        let a = create(display, root, first, c"GR8 Group A", 0);
        let b = create(display, root, first, c"GR8 Group B", 260);
        let c = create(display, root, second, c"GR8 Group C", 520);
        wait("gr8-x11-groups-initial");

        join(display, b, second);
        XSync(display, 0);
        wait("gr8-x11-groups-moved");

        XDestroyWindow(display, a);
        XSync(display, 0);
        wait("gr8-x11-groups-leader-retired");

        let d = create(display, root, first, c"GR8 Group D", 0);
        wait("gr8-x11-groups-leader-reused");

        for window in [b, c, d] {
            XDestroyWindow(display, window);
        }
        XSync(display, 0);
        wait("gr8-x11-groups-done");

        XCloseDisplay(display);
    }
    fs::write("/run/test/gr8-x11-groups-client-closed", []).expect("signal client shutdown");
}
