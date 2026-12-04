//! Measure actual client geometry through Mutter's private XWayland server.
use std::ffi::{c_char, c_int, c_long, c_uchar, c_uint, c_ulong, c_void};
use std::os::unix::fs::FileTypeExt;
use std::path::Path;
use std::ptr;
use std::thread;
use std::time::{Duration, Instant};

type Window = c_ulong;

#[repr(C)]
struct Display {
    _opaque: [u8; 0],
}

// XSizeHints and its aspect pairs follow X11/Xutil.h.
#[derive(Default)]
#[repr(C)]
struct SizeHints {
    flags: c_long,
    obsolete: [c_int; 4],
    min: [c_int; 2],
    max: [c_int; 2],
    increment: [c_int; 2],
    min_aspect: [c_int; 2],
    max_aspect: [c_int; 2],
    base: [c_int; 2],
    gravity: c_int,
}

const MIN_SIZE: c_long = 1 << 4;
const MAX_SIZE: c_long = 1 << 5;
const RESIZE_INC: c_long = 1 << 6;
const ASPECT: c_long = 1 << 7;
const BASE_SIZE: c_long = 1 << 8;

// SAFETY: Signatures mirror Xlib.h and Xutil.h. All calls use the live local
// connection and initialized or writable storage for all non-null pointers.
#[link(name = "X11")]
unsafe extern "C" {
    fn XOpenDisplay(name: *const c_char) -> *mut Display;
    fn XCloseDisplay(display: *mut Display) -> c_int;
    fn XDefaultRootWindow(display: *mut Display) -> Window;
    fn XCreateSimpleWindow(
        display: *mut Display,
        parent: Window,
        x: c_int,
        y: c_int,
        width: c_uint,
        height: c_uint,
        border_width: c_uint,
        border: c_ulong,
        background: c_ulong,
    ) -> Window;
    fn XStoreName(display: *mut Display, window: Window, name: *const c_char) -> c_int;
    fn XSetWMNormalHints(display: *mut Display, window: Window, hints: *mut SizeHints);
    fn XMapWindow(display: *mut Display, window: Window) -> c_int;
    fn XResizeWindow(display: *mut Display, window: Window, width: c_uint, height: c_uint)
    -> c_int;
    fn XMoveWindow(display: *mut Display, window: Window, x: c_int, y: c_int) -> c_int;
    fn XDestroyWindow(display: *mut Display, window: Window) -> c_int;
    fn XSync(display: *mut Display, discard: c_int) -> c_int;
    fn XGetGeometry(
        display: *mut Display,
        window: Window,
        root: *mut Window,
        x: *mut c_int,
        y: *mut c_int,
        width: *mut c_uint,
        height: *mut c_uint,
        border: *mut c_uint,
        depth: *mut c_uint,
    ) -> c_int;
    fn XTranslateCoordinates(
        display: *mut Display,
        source: Window,
        destination: Window,
        source_x: c_int,
        source_y: c_int,
        destination_x: *mut c_int,
        destination_y: *mut c_int,
        child: *mut Window,
    ) -> c_int;
    fn XInternAtom(display: *mut Display, name: *const c_char, only_if_exists: c_int) -> c_ulong;
    fn XGetWindowProperty(
        display: *mut Display,
        window: Window,
        atom: c_ulong,
        offset: c_long,
        length: c_long,
        delete: c_int,
        requested_type: c_ulong,
        actual_type: *mut c_ulong,
        actual_format: *mut c_int,
        count: *mut c_ulong,
        remaining: *mut c_ulong,
        property: *mut *mut c_uchar,
    ) -> c_int;
    fn XFree(data: *mut c_void) -> c_int;
}

struct Connection(*mut Display);

impl Drop for Connection {
    fn drop(&mut self) {
        // SAFETY: This connection owns the successful XOpenDisplay result.
        unsafe { XCloseDisplay(self.0) };
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Bounds {
    x: c_int,
    y: c_int,
    width: c_uint,
    height: c_uint,
}

struct Client<'a> {
    connection: &'a Connection,
    root: Window,
    id: Window,
}

impl Drop for Client<'_> {
    fn drop(&mut self) {
        // SAFETY: The ID is owned and remains valid on this live connection.
        unsafe { XDestroyWindow(self.connection.0, self.id) };
    }
}

impl<'a> Client<'a> {
    fn open(connection: &'a Connection, mut hints: SizeHints, width: u32, height: u32) -> Self {
        // SAFETY: The connection is live. Xlib copies the title and size hints.
        // All operations after creation address the returned window ID.
        unsafe {
            let display = connection.0;
            let root = XDefaultRootWindow(display);
            let id = XCreateSimpleWindow(display, root, 0, 0, width, height, 0, 0, 0);
            assert_ne!(id, 0);
            XStoreName(display, id, c"GR8 XWayland geometry probe".as_ptr());
            XSetWMNormalHints(display, id, &mut hints);
            XMapWindow(display, id);
            XSync(display, 0);
            Self {
                connection,
                root,
                id,
            }
        }
    }

    fn is_managed(&self) -> bool {
        let mut actual_type = 0;
        let mut format = 0;
        let mut count = 0;
        let mut remaining = 0;
        let mut data = ptr::null_mut();
        // SAFETY: The window and connection are live, and Xlib writes into the
        // supplied storages. A successful format-32 property uses c_long slots
        // and XFree releases the owned buffer exactly once.
        unsafe {
            let display = self.connection.0;
            let wm_state = XInternAtom(display, c"WM_STATE".as_ptr(), 0);
            let status = XGetWindowProperty(
                display,
                self.id,
                wm_state,
                0,
                2,
                0,
                wm_state,
                &mut actual_type,
                &mut format,
                &mut count,
                &mut remaining,
                &mut data,
            );
            let normal = status == 0
                && actual_type == wm_state
                && format == 32
                && count == 2
                && !data.is_null()
                && *data.cast::<c_long>() == 1;
            if !data.is_null() {
                XFree(data.cast());
            }
            normal
        }
    }

    fn bounds(&self) -> Bounds {
        let mut bounds = Bounds::default();
        let mut root = 0;
        let mut border = 0;
        let mut depth = 0;
        let mut child = 0;
        // SAFETY: Both window IDs are live. Every returned value is stored in
        // writable memory of the exact C type. Translate past any frame window.
        unsafe {
            assert_ne!(
                XGetGeometry(
                    self.connection.0,
                    self.id,
                    &mut root,
                    &mut bounds.x,
                    &mut bounds.y,
                    &mut bounds.width,
                    &mut bounds.height,
                    &mut border,
                    &mut depth,
                ),
                0
            );
            assert_eq!(root, self.root);
            assert_ne!(
                XTranslateCoordinates(
                    self.connection.0,
                    self.id,
                    root,
                    0,
                    0,
                    &mut bounds.x,
                    &mut bounds.y,
                    &mut child,
                ),
                0
            );
        }
        bounds
    }

    fn resize(&self, width: u32, height: u32) {
        // SAFETY: This is the live client window and both dimensions are
        // bounded positive X11 dimensions supplied by the test.
        unsafe {
            XResizeWindow(self.connection.0, self.id, width, height);
            XSync(self.connection.0, 0);
        }
    }

    fn move_to(&self, x: i32, y: i32) {
        // SAFETY: This window belongs to the live connection.
        unsafe {
            XMoveWindow(self.connection.0, self.id, x, y);
            XSync(self.connection.0, 0);
        }
    }

    fn wait_for(&self, name: &str, check: impl Fn(Bounds) -> bool) -> Bounds {
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut previous = None;
        loop {
            let bounds = self.bounds();
            if self.is_managed() && check(bounds) {
                if previous == Some(bounds) {
                    return bounds;
                }
                previous = Some(bounds);
            } else {
                previous = None;
            }
            assert!(Instant::now() < deadline, "{name} reached {bounds:?}");
            thread::sleep(Duration::from_millis(75));
        }
    }

    fn observe(&self, name: &str, check: impl Fn(Bounds) -> bool) -> Bounds {
        let bounds = self.wait_for(name, check);
        println!("geometry {name} {bounds:?}");
        bounds
    }
}

fn main() {
    // The test runner supplies ephemeral authentication and private sockets.
    // Check before opening the display so a normal desktop never receives probes.
    assert_eq!(std::env::var("XDG_RUNTIME_DIR").as_deref(), Ok("/run/test"));
    assert_eq!(std::env::var("GSETTINGS_BACKEND").as_deref(), Ok("memory"));
    assert_eq!(std::env::var("HOME").as_deref(), Ok("/home/test"));
    for path in ["/run/user", "/dev/input", "/dev/dri"] {
        assert!(!Path::new(path).exists());
    }
    let display = std::env::var("DISPLAY").expect("private DISPLAY");
    let index = display.strip_prefix(':').expect("local display number");
    assert!(!index.is_empty() && index.bytes().all(|b| b.is_ascii_digit()));
    assert!(
        std::fs::metadata(format!("/tmp/.X11-unix/X{index}"))
            .expect("private X11 socket")
            .file_type()
            .is_socket()
    );
    assert!(
        std::env::var("XAUTHORITY")
            .expect("private Xauthority")
            .starts_with("/run/test/.mutter-Xwaylandauth.")
    );
    // SAFETY: Xlib reads and authenticates the isolated display from its env.
    let display = unsafe { XOpenDisplay(ptr::null()) };
    assert!(!display.is_null(), "cannot open private XWayland display");
    let connection = Connection(display);

    let size = |width, height| {
        move |observed: Bounds| {
            (observed.width, observed.height) == (width, height)
                && observed.x >= 0
                && observed.y >= 0
        }
    };
    // The pinned compositor can place its first X11 client before Shell's
    // work area is ready. Settle the managed resize path before measuring.
    {
        let warmup = Client::open(&connection, SizeHints::default(), 200, 160);
        warmup.wait_for("warmup map", size(200, 160));
        warmup.resize(240, 180);
        warmup.wait_for("warmup resize", size(240, 180));
    }
    {
        let hints = SizeHints {
            flags: MIN_SIZE | MAX_SIZE,
            min: [160, 120],
            max: [620, 440],
            ..SizeHints::default()
        };
        let client = Client::open(&connection, hints, 340, 250);
        client.observe("initial", size(340, 250));
        client.resize(79, 56);
        client.observe("minimum", size(160, 120));
        client.resize(730, 480);
        let maximum = client.observe("maximum", size(620, 440));
        client.move_to(-520, -300);
        client.observe("offscreen-move", |bounds| {
            (bounds.width, bounds.height) == (620, 440)
                && bounds.x < maximum.x
                && bounds.y < maximum.y
                && bounds.x > -520
                && bounds.y > -300
        });
    }
    {
        let hints = SizeHints {
            flags: MIN_SIZE | MAX_SIZE | RESIZE_INC | BASE_SIZE,
            min: [130, 110],
            max: [530, 450],
            increment: [20, 10],
            base: [10, 0],
            ..SizeHints::default()
        };
        let client = Client::open(&connection, hints, 310, 220);
        client.observe("increment-initial", size(310, 220));
        client.resize(373, 274);
        client.observe("increment", size(370, 270));
    }
    {
        let hints = SizeHints {
            flags: ASPECT,
            min_aspect: [4, 3],
            max_aspect: [4, 3],
            ..SizeHints::default()
        };
        let client = Client::open(&connection, hints, 320, 240);
        client.observe("aspect-initial", size(320, 240));
        client.resize(430, 200);
        client.observe("aspect", |bounds| {
            let error = i64::from(bounds.width) * 3 - i64::from(bounds.height) * 4;
            bounds.width > 330 && error.abs() < 5
        });
    }
}
