// SPDX-License-Identifier: GPL-2.0-or-later

//! Exercise X11-originated focus and its EWMH publication on an isolated XWayland.

use std::{
    ffi::{c_char, c_int, c_long, c_uchar, c_uint, c_ulong, c_void},
    fs,
    os::unix::fs::FileTypeExt,
    path::Path,
    ptr, thread,
    time::{Duration, Instant},
};

type Connection = *mut c_void;
type Window = c_ulong;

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
    fn XSetInputFocus(
        display: Connection,
        window: Window,
        revert_to: c_int,
        timestamp: c_ulong,
    ) -> c_int;
    fn XGetInputFocus(display: Connection, window: *mut Window, revert_to: *mut c_int) -> c_int;
    fn XInternAtom(display: Connection, name: *const c_char, only_if_exists: c_int) -> c_ulong;
    fn XGetWindowProperty(
        display: Connection,
        window: Window,
        property: c_ulong,
        long_offset: c_long,
        long_length: c_long,
        delete: c_int,
        requested_type: c_ulong,
        actual_type: *mut c_ulong,
        actual_format: *mut c_int,
        n_items: *mut c_ulong,
        remaining_bytes: *mut c_ulong,
        data: *mut *mut c_uchar,
    ) -> c_int;
    fn XFree(data: *mut c_void) -> c_int;
}

fn until(label: &str, mut check: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !check() {
        assert!(Instant::now() < deadline, "timed out waiting for {label}");
        thread::sleep(Duration::from_millis(10));
    }
}

unsafe fn first_card32(
    display: Connection,
    window: Window,
    atom: c_ulong,
    kind: c_ulong,
) -> Option<c_ulong> {
    let mut actual_type = 0;
    let mut actual_format = 0;
    let mut n_items = 0;
    let mut remaining = 0;
    let mut data = ptr::null_mut();
    // SAFETY: Xlib writes into the supplied writable slots and returns a
    // newly allocated value represented by longs for format-32 properties.
    unsafe {
        let status = XGetWindowProperty(
            display,
            window,
            atom,
            0,
            1,
            0,
            kind,
            &mut actual_type,
            &mut actual_format,
            &mut n_items,
            &mut remaining,
            &mut data,
        );
        let value = (status == 0
            && actual_type == kind
            && actual_format == 32
            && n_items > 0
            && !data.is_null())
        .then(|| *data.cast::<c_ulong>());
        if !data.is_null() {
            XFree(data.cast());
        }
        value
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

    // SAFETY: All native objects and X11 operations use this private live
    // connection. Xlib returns object identities scoped to that server.
    unsafe {
        let display = XOpenDisplay(ptr::null());
        assert!(!display.is_null());
        let root = XDefaultRootWindow(display);
        let first = XCreateSimpleWindow(display, root, 40, 100, 230, 160, 0, 0, 0);
        let second = XCreateSimpleWindow(display, root, 340, 100, 230, 160, 0, 0, 0);
        XStoreName(display, first, c"GR8 Server Focus First".as_ptr());
        XStoreName(display, second, c"GR8 Server Focus Second".as_ptr());
        XMapWindow(display, first);
        XMapWindow(display, second);
        XSync(display, 0);

        let wm_state = XInternAtom(display, c"WM_STATE".as_ptr(), 0);
        let active = XInternAtom(display, c"_NET_ACTIVE_WINDOW".as_ptr(), 0);
        until("both managed X11 windows", || {
            [first, second]
                .into_iter()
                .all(|window| first_card32(display, window, wm_state, wm_state) == Some(1))
        });

        let verify = |native_focus, managed_focus| {
            let mut observed = 0;
            let mut revert_to = 0;
            XGetInputFocus(display, &mut observed, &mut revert_to);
            observed == native_focus
                && first_card32(display, root, active, 33) == Some(managed_focus)
        };

        for (window, label) in [(first, "first"), (second, "second")] {
            XSetInputFocus(display, window, 1, 0); // RevertToPointerRoot, CurrentTime
            XSync(display, 0);
            until(label, || verify(window, window));
            println!("external X11 focus published for {label} window");
        }

        let child = XCreateSimpleWindow(display, second, 20, 20, 70, 50, 0, 0, 0);
        XMapWindow(display, child);
        XSetInputFocus(display, child, 1, 0);
        XSync(display, 0);
        until("child focus and toplevel EWMH hint", || {
            verify(child, second)
        });
        // Observe the state after the server delivers the focus-out event.
        thread::sleep(Duration::from_millis(120));
        assert!(verify(child, second));
        println!("focus moved to child and EWMH retained its toplevel");

        XSetInputFocus(display, first, 1, 0);
        XSync(display, 0);
        until("return from the child to another toplevel", || {
            verify(first, first)
        });
        println!("external X11 focus returned to first window");
        XCloseDisplay(display);
    }
}
