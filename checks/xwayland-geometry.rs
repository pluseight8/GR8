//! Measure actual client geometry through Mutter's private XWayland server.
use std::ffi::{CStr, CString, c_char, c_int, c_long, c_uchar, c_uint, c_ulong, c_void};
use std::os::unix::fs::FileTypeExt;
use std::path::Path;
use std::ptr;
use std::thread;
use std::time::{Duration, Instant};

#[path = "gtk-identity-fixture.rs"]
mod gtk_identity_fixture;
#[path = "xwayland-sync-alarm-client.rs"]
mod sync_alarm_client;

type Window = c_ulong;

#[repr(C)]
struct Display {
    _opaque: [u8; 0],
}

// XClientMessageEvent and the storage for XEvent follow Xlib.h. The client
// message uses the l member of the data union for format 32.
#[derive(Clone, Copy)]
#[repr(C)]
struct ClientMessage {
    kind: c_int,
    serial: c_ulong,
    send_event: c_int,
    display: *mut Display,
    window: Window,
    message_type: c_ulong,
    format: c_int,
    data: [c_long; 5],
}

#[derive(Clone, Copy)]
#[repr(C)]
struct ConfigureEvent {
    kind: c_int,
    serial: c_ulong,
    send_event: c_int,
    display: *mut Display,
    event: Window,
    window: Window,
    x: c_int,
    y: c_int,
    width: c_int,
    height: c_int,
    border_width: c_int,
    above: Window,
    override_redirect: c_int,
}

#[derive(Clone, Copy)]
#[repr(C)]
struct PropertyEvent {
    kind: c_int,
    serial: c_ulong,
    send_event: c_int,
    display: *mut Display,
    window: Window,
    atom: c_ulong,
    time: c_ulong,
    state: c_int,
}

#[repr(C)]
union Event {
    client_message: ClientMessage,
    configure: ConfigureEvent,
    property: PropertyEvent,
    pad: [c_long; 24],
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

// XWMHints uses the layout in X11/Xutil.h.
#[derive(Default)]
#[repr(C)]
struct WmHints {
    flags: c_long,
    input: c_int,
    initial_state: c_int,
    icon_pixmap: c_ulong,
    icon_window: Window,
    icon_x: c_int,
    icon_y: c_int,
    icon_mask: c_ulong,
    window_group: c_ulong,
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
    fn XGetInputFocus(display: *mut Display, focus: *mut Window, revert: *mut c_int) -> c_int;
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
    fn XSetWMProtocols(
        display: *mut Display,
        window: Window,
        protocols: *mut c_ulong,
        count: c_int,
    ) -> c_int;
    fn XSetWMHints(display: *mut Display, window: Window, hints: *mut WmHints) -> c_int;
    fn XSetWMNormalHints(display: *mut Display, window: Window, hints: *mut SizeHints);
    fn XMapWindow(display: *mut Display, window: Window) -> c_int;
    fn XUnmapWindow(display: *mut Display, window: Window) -> c_int;
    fn XDefaultScreen(display: *mut Display) -> c_int;
    fn XIconifyWindow(display: *mut Display, window: Window, screen: c_int) -> c_int;
    fn XSendEvent(
        display: *mut Display,
        target: Window,
        propagate: c_int,
        mask: c_long,
        event: *mut Event,
    ) -> c_int;
    fn XResizeWindow(display: *mut Display, window: Window, width: c_uint, height: c_uint)
    -> c_int;
    fn XMoveWindow(display: *mut Display, window: Window, x: c_int, y: c_int) -> c_int;
    fn XDestroyWindow(display: *mut Display, window: Window) -> c_int;
    fn XQueryTree(
        display: *mut Display,
        window: Window,
        root: *mut Window,
        parent: *mut Window,
        children: *mut *mut Window,
        child_count: *mut c_uint,
    ) -> c_int;
    fn XSync(display: *mut Display, discard: c_int) -> c_int;
    fn XPending(display: *mut Display) -> c_int;
    fn XNextEvent(display: *mut Display, event: *mut Event) -> c_int;
    fn XSelectInput(display: *mut Display, window: Window, mask: c_long) -> c_int;
    fn XChangeProperty(
        display: *mut Display,
        window: Window,
        property: c_ulong,
        type_: c_ulong,
        format: c_int,
        mode: c_int,
        data: *const c_uchar,
        count: c_int,
    ) -> c_int;
    fn XDeleteProperty(display: *mut Display, window: Window, property: c_ulong) -> c_int;
    fn XCheckWindowEvent(
        display: *mut Display,
        window: Window,
        mask: c_long,
        event: *mut Event,
    ) -> c_int;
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

impl Connection {
    fn atom(&self, name: &CStr) -> c_ulong {
        // SAFETY: Xlib reads a NUL-terminated name on a live connection.
        unsafe { XInternAtom(self.0, name.as_ptr(), 0) }
    }

    fn property32(&self, window: Window, atom: c_ulong, expected_type: c_ulong) -> Vec<c_ulong> {
        let mut actual_type = 0;
        let mut format = 0;
        let mut count = 0;
        let mut remaining = 0;
        let mut data = ptr::null_mut();
        // SAFETY: The connection and window remain live. Xlib writes into the
        // storages and returns format-32 values in unsigned long slots.
        unsafe {
            let status = XGetWindowProperty(
                self.0,
                window,
                atom,
                0,
                64,
                0,
                expected_type,
                &mut actual_type,
                &mut format,
                &mut count,
                &mut remaining,
                &mut data,
            );
            let values = if status == 0
                && actual_type == expected_type
                && format == 32
                && !data.is_null()
                && count <= 64
                && remaining == 0
            {
                std::slice::from_raw_parts(data.cast::<c_ulong>(), count as usize).to_vec()
            } else {
                Vec::new()
            };
            if !data.is_null() {
                XFree(data.cast());
            }
            values
        }
    }

    fn send(&self, root: Window, window: Window, message_type: &CStr, data: [c_long; 5]) {
        let mut event = Event { pad: [0; 24] };
        event.client_message = ClientMessage {
            kind: 33, // ClientMessage
            serial: 0,
            send_event: 1,
            display: self.0,
            window,
            message_type: self.atom(message_type),
            format: 32,
            data,
        };
        // SAFETY: XSendEvent only reads an initialized format-32 client
        // message. The destination is the live root of the private server.
        unsafe {
            assert_ne!(
                XSendEvent(self.0, root, 0, (1 << 19) | (1 << 20), &mut event),
                0
            );
            XSync(self.0, 0);
        }
    }

    fn set_cardinal(&self, window: Window, property: c_ulong, value: u32) {
        let value = c_ulong::from(value);
        // SAFETY: Xlib copies one format-32 XA_CARDINAL from the live slot.
        unsafe {
            XChangeProperty(
                self.0,
                window,
                property,
                6,
                32,
                0,
                (&raw const value).cast(),
                1,
            );
            XSync(self.0, 0);
        }
    }

    fn server_time(&self, window: Window) -> u32 {
        const PROPERTY_CHANGE_MASK: c_long = 1 << 22;
        let sample = self.atom(c"_GR8_TEST_TIMESTAMP");
        // SAFETY: This test window belongs to the live local connection.
        unsafe { XSelectInput(self.0, window, PROPERTY_CHANGE_MASK) };
        self.set_cardinal(window, sample, 1);
        let mut timestamp = None;
        until("X server timestamp from PropertyNotify", || {
            let mut event = Event { pad: [0; 24] };
            // SAFETY: The mask selects PropertyNotify. Xlib writes a full
            // event before returning true. The storage and window are live.
            unsafe {
                while XCheckWindowEvent(self.0, window, PROPERTY_CHANGE_MASK, &mut event) != 0 {
                    let property = event.property;
                    if property.atom == sample {
                        timestamp = Some(property.time as u32);
                        return true;
                    }
                }
            }
            false
        });
        let timestamp = timestamp.unwrap();
        assert_ne!(timestamp, 0, "X server time must differ from CurrentTime");
        timestamp
    }
}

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
    fn open(connection: &'a Connection, hints: SizeHints, width: u32, height: u32) -> Self {
        Self::open_with_hint(connection, hints, width, height, None, None)
    }

    fn open_with_hint(
        connection: &'a Connection,
        mut hints: SizeHints,
        width: u32,
        height: u32,
        wm_hints: Option<WmHints>,
        initial_workspace: Option<u32>,
    ) -> Self {
        // SAFETY: The connection is live. Xlib copies the title and size hints.
        // All operations after creation address the returned window ID.
        unsafe {
            let display = connection.0;
            let root = XDefaultRootWindow(display);
            let id = XCreateSimpleWindow(display, root, 0, 0, width, height, 0, 0, 0);
            assert_ne!(id, 0);
            XStoreName(display, id, c"GR8 XWayland geometry probe".as_ptr());
            XSetWMNormalHints(display, id, &mut hints);
            if std::env::var("GR8_FOCUS_TRACE").as_deref() == Ok("first-show")
                && Path::new("/run/test/gr8-first-show-armed").exists()
            {
                let class = b"gr8-metadata-probe\0org.gnome.GR8.MetadataProbe\0";
                XChangeProperty(
                    display,
                    id,
                    connection.atom(c"WM_CLASS"),
                    connection.atom(c"STRING"),
                    8,
                    0,
                    class.as_ptr(),
                    class.len() as c_int,
                );
                let machine = b"gr8-remote.invalid";
                XChangeProperty(
                    display,
                    id,
                    connection.atom(c"WM_CLIENT_MACHINE"),
                    connection.atom(c"STRING"),
                    8,
                    0,
                    machine.as_ptr(),
                    machine.len() as c_int,
                );
                // A hidden group leader supplies an ID without setting the
                // property on the managed first-show window.
                let leader = XCreateSimpleWindow(display, root, 0, 0, 1, 1, 0, 0, 0);
                assert_ne!(leader, 0);
                let startup_id = b"gr8-group-launch";
                XChangeProperty(
                    display,
                    leader,
                    connection.atom(c"_NET_STARTUP_ID"),
                    connection.atom(c"UTF8_STRING"),
                    8,
                    0,
                    startup_id.as_ptr(),
                    startup_id.len() as c_int,
                );
                let mut group = WmHints {
                    flags: 1 << 6, // WindowGroupHint
                    window_group: leader,
                    ..WmHints::default()
                };
                assert_ne!(XSetWMHints(display, id, &mut group), 0);
            }
            if let Some(mut wm_hints) = wm_hints {
                assert_ne!(XSetWMHints(display, id, &mut wm_hints), 0);
            }
            if let Some(workspace) = initial_workspace {
                let desktop = connection.atom(c"_NET_WM_DESKTOP");
                let cardinal = connection.atom(c"CARDINAL");
                let data = c_ulong::from(workspace);
                XChangeProperty(
                    display,
                    id,
                    desktop,
                    cardinal,
                    32,
                    0,
                    (&data as *const c_ulong).cast(),
                    1,
                );
            }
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
        self.wm_state() == Some(1)
    }

    fn parent_window(&self) -> Window {
        let (mut root, mut parent, mut count) = (0, 0, 0);
        let mut children = ptr::null_mut();
        // SAFETY: Xlib fills initialized outputs for this live test window.
        // Any child list belongs to Xlib and is freed before returning.
        unsafe {
            assert_ne!(
                XQueryTree(
                    self.connection.0,
                    self.id,
                    &mut root,
                    &mut parent,
                    &mut children,
                    &mut count
                ),
                0
            );
            if !children.is_null() {
                XFree(children.cast());
            }
        }
        assert_eq!(root, self.root);
        parent
    }

    fn wm_state(&self) -> Option<c_ulong> {
        let atom = self.connection.atom(c"WM_STATE");
        let values = self.connection.property32(self.id, atom, atom);
        (values.len() == 2).then(|| values[0])
    }

    fn active(&self) -> bool {
        let atom = self.connection.atom(c"_NET_ACTIVE_WINDOW");
        self.connection.property32(self.root, atom, 33) == [self.id] // XA_WINDOW
    }

    fn activate(&self) {
        // The probe acts like a pager for an explicit user activation.
        self.connection
            .send(self.root, self.id, c"_NET_ACTIVE_WINDOW", [2, 0, 0, 0, 0]);
    }

    fn set_state(&self, add: bool, first: &CStr, second: Option<&CStr>) {
        let first = self.connection.atom(first) as c_long;
        let second = second.map_or(0, |name| self.connection.atom(name) as c_long);
        self.connection.send(
            self.root,
            self.id,
            c"_NET_WM_STATE",
            [c_long::from(add), first, second, 2, 0],
        );
    }

    fn has_state(&self, name: &CStr) -> bool {
        let atom = self.connection.atom(c"_NET_WM_STATE");
        let state = self.connection.atom(name);
        self.connection
            .property32(self.id, atom, 4)
            .contains(&state) // XA_ATOM
    }

    fn minimize(&self) {
        // SAFETY: Both the client and the default screen belong to the live
        // connection. XIconifyWindow sends the standard ICCCM request.
        unsafe {
            assert_ne!(
                XIconifyWindow(
                    self.connection.0,
                    self.id,
                    XDefaultScreen(self.connection.0)
                ),
                0
            );
            XSync(self.connection.0, 0);
        }
    }

    fn deiconify(&self) {
        // SAFETY: The window is owned and remains live across iconification.
        unsafe {
            XMapWindow(self.connection.0, self.id);
            XSync(self.connection.0, 0);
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

// SAFETY: These GIO, GObject and GLib signatures match their C headers.
#[link(name = "gio-2.0")]
#[link(name = "gobject-2.0")]
#[link(name = "glib-2.0")]
unsafe extern "C" {
    fn g_bus_get_sync(bus_type: c_int, cancellable: *mut c_void, error: *mut c_void)
    -> *mut c_void;
    fn g_dbus_connection_call_sync(
        connection: *mut c_void,
        bus_name: *const c_char,
        path: *const c_char,
        interface: *const c_char,
        method: *const c_char,
        parameters: *mut c_void,
        reply_type: *const c_void,
        flags: c_int,
        timeout_ms: c_int,
        cancellable: *mut c_void,
        error: *mut c_void,
    ) -> *mut c_void;
    fn g_variant_new(format: *const c_char, ...) -> *mut c_void;
    fn g_variant_get_child_value(value: *mut c_void, index: usize) -> *mut c_void;
    fn g_variant_get_string(value: *mut c_void, len: *mut usize) -> *const c_char;
    fn g_variant_get_variant(value: *mut c_void) -> *mut c_void;
    fn g_variant_get_boolean(value: *mut c_void) -> c_int;
    fn g_variant_unref(value: *mut c_void);
    fn g_object_unref(object: *mut c_void);
}

const DESKTOP: &CStr = c"org.gnome.Mutter.RemoteDesktop";
const SESSION: &CStr = c"org.gnome.Mutter.RemoteDesktop.Session";

struct VirtualKeyboard {
    bus: *mut c_void,
    path: CString,
}

impl Drop for VirtualKeyboard {
    fn drop(&mut self) {
        // SAFETY: g_bus_get_sync returned one owned reference.
        unsafe { g_object_unref(self.bus) };
    }
}

impl VirtualKeyboard {
    fn start() -> Self {
        // SAFETY: Select G_BUS_TYPE_SESSION and let GIO use the private
        // address configured by the test runner.
        let bus = unsafe { g_bus_get_sync(2, ptr::null_mut(), ptr::null_mut()) };
        assert!(!bus.is_null());
        let reply = Self::call(
            bus,
            DESKTOP,
            c"/org/gnome/Mutter/RemoteDesktop",
            DESKTOP,
            c"CreateSession",
            ptr::null_mut(),
        );
        // SAFETY: CreateSession returns one object path. Copy it before
        // releasing the reply and child references.
        let path = unsafe {
            let value = g_variant_get_child_value(reply, 0);
            let path = CStr::from_ptr(g_variant_get_string(value, ptr::null_mut())).to_owned();
            g_variant_unref(value);
            g_variant_unref(reply);
            path
        };
        let result = Self { bus, path };
        result.session(c"Start", ptr::null_mut());
        result
    }

    fn call(
        bus: *mut c_void,
        dest: &CStr,
        path: &CStr,
        interface: &CStr,
        method: &CStr,
        params: *mut c_void,
    ) -> *mut c_void {
        // SAFETY: bus is a live connection. All names are valid C strings.
        // GIO consumes a floating GVariant passed as the parameters.
        let reply = unsafe {
            g_dbus_connection_call_sync(
                bus,
                dest.as_ptr(),
                path.as_ptr(),
                interface.as_ptr(),
                method.as_ptr(),
                params,
                ptr::null(),
                0,
                3_000,
                ptr::null_mut(),
                ptr::null_mut(),
            )
        };
        assert!(!reply.is_null(), "private D-Bus call {method:?} failed");
        reply
    }

    fn session(&self, method: &CStr, params: *mut c_void) {
        let reply = Self::call(self.bus, DESKTOP, &self.path, SESSION, method, params);
        // SAFETY: The successful call returned a full GVariant reference.
        unsafe { g_variant_unref(reply) };
    }

    fn overview(&self) -> bool {
        // SAFETY: The input tuple contains two NUL-terminated constant
        // strings. The documented property type is boolean within a variant.
        unsafe {
            let params = g_variant_new(
                c"(ss)".as_ptr(),
                c"org.gnome.Shell".as_ptr(),
                c"OverviewActive".as_ptr(),
            );
            let reply = Self::call(
                self.bus,
                c"org.gnome.Shell",
                c"/org/gnome/Shell",
                c"org.freedesktop.DBus.Properties",
                c"Get",
                params,
            );
            let wrapper = g_variant_get_child_value(reply, 0);
            let value = g_variant_get_variant(wrapper);
            let active = g_variant_get_boolean(value) != 0;
            g_variant_unref(value);
            g_variant_unref(wrapper);
            g_variant_unref(reply);
            active
        }
    }

    fn chord(&self, keys: &[u32]) {
        for (down, &key) in keys
            .iter()
            .map(|key| (true, key))
            .chain(keys.iter().rev().map(|key| (false, key)))
        {
            // SAFETY: NotifyKeyboardKeycode accepts (uint32, gboolean).
            // Variadic booleans are passed as promoted C int.
            let params = unsafe { g_variant_new(c"(ub)".as_ptr(), key, c_int::from(down)) };
            self.session(c"NotifyKeyboardKeycode", params);
            thread::sleep(Duration::from_millis(70));
        }
    }

    fn leave_overview(&self) {
        if self.overview() {
            self.chord(&[125]); // KEY_LEFTMETA
            until("overview closes", || !self.overview());
        }
    }
}

fn until(name: &str, mut check: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !check() {
        assert!(Instant::now() < deadline, "timed out waiting for {name}");
        thread::sleep(Duration::from_millis(50));
    }
}

const MAX_H: &CStr = c"_NET_WM_STATE_MAXIMIZED_HORZ";
const MAX_V: &CStr = c"_NET_WM_STATE_MAXIMIZED_VERT";
const FULLSCREEN: &CStr = c"_NET_WM_STATE_FULLSCREEN";
const HIDDEN: &CStr = c"_NET_WM_STATE_HIDDEN";
const DEMANDS_ATTENTION: &CStr = c"_NET_WM_STATE_DEMANDS_ATTENTION";

fn check_stale_activation(connection: &Connection) {
    let subject = Client::open(connection, SizeHints::default(), 280, 190);
    until("activation target managed", || subject.is_managed());
    subject.minimize();
    until("activation target minimized", || {
        subject.wm_state() == Some(3)
    });
    let front = Client::open(connection, SizeHints::default(), 440, 300);
    until("foreground window managed", || front.is_managed());
    front.activate();
    until("foreground window focused", || front.active());
    assert!(!subject.has_state(DEMANDS_ATTENTION));

    let user_time = connection.server_time(front.id);
    connection.set_cardinal(front.id, connection.atom(c"_NET_WM_USER_TIME"), user_time);
    let mut stale = user_time.wrapping_sub(250);
    if stale == 0 {
        stale = stale.wrapping_sub(1);
    }
    let request = |timestamp| {
        connection.send(
            subject.root,
            subject.id,
            c"_NET_ACTIVE_WINDOW",
            [1, timestamp as c_long, front.id as c_long, 0, 0],
        );
    };
    request(stale);
    until("stale window requests attention", || {
        subject.has_state(DEMANDS_ATTENTION)
    });
    assert!(front.active() && !subject.active() && subject.wm_state() == Some(3));
    println!("activation stale: foreground retained, target minimized, demands-attention set");

    request(connection.server_time(front.id));
    until("fresh activation restores and focuses the target", || {
        subject.active() && subject.is_managed() && !subject.has_state(DEMANDS_ATTENTION)
    });
    println!("activation fresh: target focused and restored, demands-attention cleared");
}

fn check_edge_constraints(connection: &Connection) {
    let subject = Client::open(connection, SizeHints::default(), 300, 240);
    subject.wait_for("edge test client managed", |_| true);
    subject.activate();
    until("edge test client active", || subject.active());

    let keyboard = VirtualKeyboard::start();
    let property = connection.atom(c"_GTK_EDGE_CONSTRAINTS");
    let observe = |label, expected| {
        until(label, || {
            let mut root = 0;
            let mut parent = 0;
            let mut children = ptr::null_mut();
            let mut child_count = 0;
            // SAFETY: Xlib fills initialized outputs for this live window.
            // Any child list belongs to Xlib and is freed before returning.
            unsafe {
                assert_ne!(
                    XQueryTree(
                        connection.0,
                        subject.id,
                        &mut root,
                        &mut parent,
                        &mut children,
                        &mut child_count
                    ),
                    0
                );
                if !children.is_null() {
                    XFree(children.cast());
                }
            }
            let decorated = if parent == root { subject.id } else { parent };
            connection.property32(decorated, property, 6) == [expected] // XA_CARDINAL
        });
        println!("edge X11 {label} {expected:#04x}");
    };

    observe("normal", 0xaa);
    keyboard.chord(&[125, 105]); // Super+Left
    observe("left", 0x59);
    keyboard.chord(&[125, 106]); // Super+Right
    observe("right", 0x95);
    subject.set_state(true, MAX_H, Some(MAX_V));
    observe("maximized", 0x55);
    subject.set_state(false, MAX_H, Some(MAX_V));
    observe("restored", 0xaa);
}

fn state_observation(name: &str, client: &Client<'_>) {
    println!(
        "state {name} {:?} wm={} active={} max_h={} max_v={} fullscreen={} hidden={}",
        client.bounds(),
        client.wm_state().expect("managed client WM_STATE"),
        client.active(),
        client.has_state(MAX_H),
        client.has_state(MAX_V),
        client.has_state(FULLSCREEN),
        client.has_state(HIDDEN)
    );
}

fn check_states(connection: &Connection, mixed_scale: bool) {
    let keyboard = VirtualKeyboard::start();
    keyboard.leave_overview();
    let desktop = |window: Window| {
        let atom = connection.atom(c"_NET_WM_DESKTOP");
        connection.property32(window, atom, 6).first().copied() // XA_CARDINAL
    };
    let active_desktop = |root: Window| {
        let atom = connection.atom(c"_NET_CURRENT_DESKTOP");
        connection.property32(root, atom, 6).first().copied()
    };
    let background = Client::open(connection, SizeHints::default(), 280, 190);
    background.wait_for("background", |b| b.width == 280);
    let subject = Client::open(connection, SizeHints::default(), 440, 300);
    let original = subject.wait_for("normal", |b| b.width == 440 && b.height == 300 && b.y > 0);
    subject.activate();
    until("subject focused", || subject.active());
    assert!(
        !subject.has_state(MAX_H) && !subject.has_state(MAX_V) && !subject.has_state(FULLSCREEN)
    );
    state_observation("normal", &subject);

    subject.set_state(true, MAX_H, Some(MAX_V));
    let maximized = subject.wait_for("maximize", |b| {
        b.width > original.width && b.height > original.height
    });
    until("maximize flags", || {
        subject.has_state(MAX_H) && subject.has_state(MAX_V)
    });
    state_observation("maximized", &subject);

    // Both sandbox layouts place the primary output at y = 0. Its
    // maximized work area excludes the top panel and reaches the bottom.
    let primary_fullscreen = Bounds {
        x: maximized.x,
        y: 0,
        width: maximized.width,
        height: u32::try_from(maximized.y).expect("maximized frame below primary origin")
            + maximized.height,
    };
    subject.set_state(true, FULLSCREEN, None);
    until("fullscreen flag", || subject.has_state(FULLSCREEN));
    subject.wait_for("fullscreen over maximized", |b| b == primary_fullscreen);
    state_observation("fullscreen-from-maximized", &subject);

    subject.set_state(false, FULLSCREEN, None);
    subject.wait_for("restore maximized", |b| b == maximized);
    until("leave fullscreen flag", || !subject.has_state(FULLSCREEN));
    assert!(subject.has_state(MAX_H) && subject.has_state(MAX_V));
    state_observation("maximized-after-fullscreen", &subject);

    subject.set_state(false, MAX_H, Some(MAX_V));
    subject.wait_for("restore normal", |b| b == original);
    until("restore normal flags", || {
        !subject.has_state(MAX_H) && !subject.has_state(MAX_V)
    });
    state_observation("restored", &subject);

    keyboard.chord(&[125, 105]); // Super+Left, standard GNOME tiling
    let tiled = subject.wait_for("left tile", |b| {
        b.width > original.width && b.width < maximized.width && b.height >= maximized.height - 2
    });
    state_observation("tiled", &subject);

    subject.minimize();
    until("minimized and background focused", || {
        subject.wm_state() == Some(3) && subject.has_state(HIDDEN) && background.active()
    });
    state_observation("minimized-from-tile", &subject);
    println!("state minimize-focus-background {}", background.active());

    subject.deiconify();
    subject.activate();
    subject.wait_for("restore tile", |b| b == tiled);
    until("restore tile focus", || {
        subject.active() && !subject.has_state(HIDDEN)
    });
    state_observation("tile-after-minimize", &subject);

    keyboard.chord(&[125, 105]); // Toggle the same tile off
    subject.wait_for("untile", |b| b == original);
    state_observation("restored-after-tile", &subject);

    // XWayland may not have set _NET_CURRENT_DESKTOP before the first
    // workspace change. Both managed windows advertise their own desktop.
    let starting_desktop = desktop(subject.id).expect("subject desktop");
    assert_eq!(desktop(background.id), Some(starting_desktop));
    subject.set_state(true, MAX_H, Some(MAX_V));
    subject.wait_for("maximize before changing workspace", |b| b == maximized);
    connection.send(
        subject.root,
        subject.id,
        c"_NET_WM_DESKTOP",
        [starting_desktop as c_long + 1, 2, 0, 0, 0],
    );
    until("moved to next desktop and focus falls back", || {
        desktop(subject.id) == Some(starting_desktop + 1) && background.active()
    });
    println!("state moved-workspace-from-focus {}", background.active());
    keyboard.chord(&[29, 56, 106]); // Ctrl+Alt+Right
    until("next desktop focus", || {
        active_desktop(subject.root) == Some(starting_desktop + 1) && subject.active()
    });
    subject.wait_for("maximize survives workspace move", |b| b == maximized);
    state_observation("maximized-on-next-workspace", &subject);
    subject.set_state(false, MAX_H, Some(MAX_V));
    subject.wait_for("restore on next workspace", |b| b == original);
    state_observation("restored-on-next-workspace", &subject);

    if mixed_scale {
        // The layout has a 1440-wide primary at scale one and an 800 × 1280
        // portrait output at (1440, 200) in logical coordinates. XWayland
        // can expose a different integer coordinate space to X11 clients.
        let x11_scale = maximized.width / 1440;
        assert!(x11_scale > 0);
        assert_eq!(maximized.width, 1440 * x11_scale);
        let portrait = Bounds {
            x: (1440 * x11_scale) as i32,
            y: (200 * x11_scale) as i32,
            width: 800 * x11_scale,
            height: 1280 * x11_scale,
        };
        keyboard.chord(&[125, 42, 106]); // Super+Shift+Right, standard move to monitor
        let moved = subject.wait_for("move to mixed-scale output", |b| b.x >= portrait.x);
        state_observation("normal-on-fractional-output", &subject);
        subject.set_state(true, FULLSCREEN, None);
        subject.wait_for("fullscreen on fractional output", |b| b == portrait);
        until("fullscreen on fractional output flag", || {
            subject.has_state(FULLSCREEN)
        });
        state_observation("fullscreen-on-fractional-output", &subject);
        subject.set_state(false, FULLSCREEN, None);
        subject.wait_for("restore on fractional output", |b| b == moved);
        state_observation("restored-on-fractional-output", &subject);
        keyboard.chord(&[125, 42, 105]); // Super+Shift+Left
        subject.wait_for("return to primary output", |b| {
            b.x < portrait.x && b.width == original.width && b.height == original.height
        });
        state_observation("normal-back-on-primary", &subject);
    }

    keyboard.session(c"Stop", ptr::null_mut());
}

fn check_initial_iconic_state(connection: &Connection) {
    let keyboard = VirtualKeyboard::start();
    keyboard.leave_overview();
    let background = Client::open(connection, SizeHints::default(), 280, 190);
    background.wait_for("background", |b| b.width == 280);
    background.activate();
    until("background focused", || background.active());

    let iconic = Client::open_with_hint(
        connection,
        SizeHints::default(),
        420,
        260,
        Some(WmHints {
            flags: 1 << 1,    // StateHint
            initial_state: 3, // IconicState
            ..WmHints::default()
        }),
        None,
    );
    until("initially iconic window is managed and hidden", || {
        iconic.wm_state() == Some(3) && iconic.has_state(HIDDEN) && background.active()
    });
    state_observation("initially-iconic", &iconic);

    iconic.deiconify();
    iconic.activate();
    iconic.wait_for("deiconify initially iconic window", |b| {
        b.width == 420 && b.height == 260 && b.y > 0
    });
    until("deiconified window focused", || {
        iconic.active() && !iconic.has_state(HIDDEN)
    });
    state_observation("initially-iconic-now-active", &iconic);
    keyboard.session(c"Stop", ptr::null_mut());
}

fn check_geometry_reentry(connection: &Connection, mode: &str) {
    let expect_destroy = match mode {
        "destroy" | "monitor-destroy" => true,
        "compare" | "nested" | "resize-nested" | "monitor" | "external" | "external-protocol" => {
            false
        }
        _ => panic!("unknown XWayland geometry probe mode {mode}"),
    };
    let keyboard = VirtualKeyboard::start();
    keyboard.leave_overview();
    let subject = Client::open(connection, SizeHints::default(), 420, 280);
    let wm_protocols = connection.atom(c"WM_PROTOCOLS");
    let mut wm_delete = connection.atom(c"WM_DELETE_WINDOW");
    // SAFETY: Xlib copies the initialized protocol atom to the live test
    // window. The test owns its connection until the end of the function.
    unsafe {
        assert_ne!(
            XSetWMProtocols(connection.0, subject.id, &mut wm_delete, 1),
            0
        );
    }
    subject.wait_for("XWayland geometry reentry map", |b| {
        (b.width, b.height) == (420, 280)
    });
    subject.activate();
    until("XWayland geometry reentry focus", || subject.active());
    std::fs::write("/run/test/gr8-geometry-ready", []).expect("geometry ready marker");

    let target = subject.id;
    let external = mode == "external-protocol";
    if external {
        // SAFETY: Both the connection and the test window are live. Select
        // StructureNotify and discard startup events before the resize.
        unsafe {
            XSelectInput(connection.0, target, 1 << 17);
            XSync(connection.0, 1);
        }
        until("external constraint armed", || {
            Path::new("/run/test/gr8-external-armed").exists()
        });
        // SAFETY: The armed probe still owns its window and connection.
        unsafe {
            XResizeWindow(connection.0, target, 500, 300);
            XSync(connection.0, 0);
        }
    }
    let mut configure_notifies = Vec::new();
    let mut subject = Some(subject);
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        // SAFETY: Events are read from the live private X11 connection.
        // Check the event tag before reading its corresponding union member.
        let close_requested = unsafe {
            let mut close = false;
            while XPending(connection.0) > 0 {
                let mut event = Event { pad: [0; 24] };
                XNextEvent(connection.0, &mut event);
                let kind = event.client_message.kind;
                if external && kind == 22 && event.configure.window == target {
                    let configure = event.configure;
                    println!(
                        "geometry configure notify synthetic={} {},{} {}x{}",
                        configure.send_event,
                        configure.x,
                        configure.y,
                        configure.width,
                        configure.height
                    );
                    configure_notifies.push(configure);
                }
                if kind == 33 {
                    let event = event.client_message;
                    close |= event.message_type == wm_protocols
                        && event.format == 32
                        && event.window == target
                        && event.data[0] as c_ulong == wm_delete;
                }
            }
            close
        };
        if close_requested {
            assert!(expect_destroy, "unexpected XWayland client close request");
            println!("geometry client destroys XWayland window");
            drop(subject.take().expect("single WM_DELETE_WINDOW request"));
            // SAFETY: Flush destruction before the compositor leaves its
            // nested main-context loop. The connection is still live.
            unsafe { XSync(connection.0, 0) };
        }

        match std::fs::read_to_string("/run/test/gr8-geometry-complete") {
            Ok(result) => {
                assert_eq!(result, "ok");
                if external {
                    if configure_notifies.len() < 2 {
                        assert!(Instant::now() < deadline, "ConfigureNotify reply missing");
                        thread::sleep(Duration::from_millis(10));
                        continue;
                    }
                    let nested = configure_notifies[0];
                    let reply = configure_notifies[1];
                    assert_eq!(
                        (nested.send_event, nested.width, nested.height),
                        (1, 420, 280)
                    );
                    let bounds = subject.as_ref().unwrap().bounds();
                    match std::env::var("GR8_EXPECT_EXTERNAL_REPLY").as_deref() {
                        Ok("fork") => {
                            assert_eq!(
                                (reply.send_event, reply.width, reply.height),
                                (1, 420, 280)
                            );
                            assert_eq!((reply.x, reply.y), (nested.x, nested.y));
                            assert_eq!((bounds.x, bounds.y), (reply.x, reply.y));
                            assert_eq!((bounds.width, bounds.height), (420, 280));
                        }
                        Ok("original") => {
                            assert_eq!(
                                (reply.send_event, reply.width, reply.height),
                                (0, 500, 300)
                            );
                            assert_eq!((bounds.width, bounds.height), (500, 300));
                        }
                        _ => panic!("missing expected external constraint reply variant"),
                    }
                    println!("geometry configure external reply verified");
                }
                assert_eq!(subject.is_none(), expect_destroy);
                if let Some(subject) = &subject {
                    println!("geometry XWayland client {:?}", subject.bounds());
                }
                return;
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => panic!("read XWayland geometry completion marker: {error}"),
        }
        assert!(
            Instant::now() < deadline,
            "XWayland geometry reentry did not complete"
        );
        thread::sleep(Duration::from_millis(10));
    }
}

fn check_focus_reentry(connection: &Connection) {
    let mode = std::env::var("GR8_FOCUS_TRACE");
    if matches!(mode.as_deref(), Ok("tile-partner" | "first-show")) {
        // The first X client can map before Mutter selects MapRequest.
        // Startup adoption skips first-show policy and the configure used for
        // tiling. Wait for WM_STATE before mapping the test windows.
        let warmup = Client::open(connection, SizeHints::default(), 200, 160);
        warmup.wait_for("XWayland ready to manage new windows", |_| true);
        if mode.as_deref() == Ok("first-show") {
            std::fs::write("/run/test/gr8-first-show-armed", []).unwrap();
        }
    }
    let titles: &[&CStr] =
        if std::env::var("GR8_FOCUS_TRACE").as_deref() == Ok("window-registry-mixed") {
            &[c"GR8 Focus B"]
        } else {
            &[c"GR8 Focus A", c"GR8 Focus B", c"GR8 Focus C"]
        };
    let mut windows: Vec<_> = titles
        .iter()
        .map(|title| {
            let client = Client::open(connection, SizeHints::default(), 300, 240);
            let mut delete = connection.atom(c"WM_DELETE_WINDOW");
            // SAFETY: Xlib copies the title and protocol from storage valid for
            // these calls. The window belongs to the live local connection.
            unsafe {
                XStoreName(connection.0, client.id, title.as_ptr());
                assert_ne!(XSetWMProtocols(connection.0, client.id, &mut delete, 1), 0);
                XSync(connection.0, 0);
            }
            client.wait_for("focus candidate mapped", |_| true);
            Some(client)
        })
        .collect();

    let protocols = connection.atom(c"WM_PROTOCOLS");
    let delete = connection.atom(c"WM_DELETE_WINDOW");
    std::fs::write("/run/test/gr8-focus-ready", []).unwrap();
    let deadline = Instant::now() + Duration::from_secs(8);
    while !Path::new("/run/test/gr8-focus-finished").exists() {
        // SAFETY: XPending and XNextEvent use a live connection. Only
        // ClientMessage events are read through that union member.
        unsafe {
            while XPending(connection.0) > 0 {
                let mut event = Event { pad: [0; 24] };
                XNextEvent(connection.0, &mut event);
                if event.client_message.kind != 33 {
                    continue;
                }
                let message = event.client_message;
                if message.message_type == protocols
                    && message.format == 32
                    && message.data[0] == delete as c_long
                {
                    let target = windows
                        .iter_mut()
                        .find(|window| {
                            window
                                .as_ref()
                                .is_some_and(|window| window.id == message.window)
                        })
                        .expect("delete request for a test window");
                    drop(target.take());
                    XSync(connection.0, 0);
                }
            }
        }
        assert!(
            Instant::now() < deadline,
            "missing XWayland focus probe result"
        );
        thread::sleep(Duration::from_millis(10));
    }

    let mut focused = 0;
    let mut revert = 0;
    // SAFETY: Xlib fills exactly one window ID and one integer on the live connection.
    unsafe { XGetInputFocus(connection.0, &mut focused, &mut revert) };
    for (label, client) in ["A", "B", "C"].into_iter().zip(&windows) {
        let has_input = client.as_ref().is_some_and(|window| window.id == focused);
        let is_active = client.as_ref().is_some_and(Client::active);
        println!("focus X11 {label} input={has_input} active={is_active}");
    }
}

fn check_gtk_identity(connection: &Connection) {
    let client = Client::open(connection, SizeHints::default(), 180, 160);
    let display = client.connection.0;
    let utf8 = connection.atom(c"UTF8_STRING");
    let atoms = [
        c"_GTK_APPLICATION_ID",
        c"_GTK_UNIQUE_BUS_NAME",
        c"_GTK_APP_MENU_OBJECT_PATH",
        c"_GTK_MENUBAR_OBJECT_PATH",
        c"_GTK_APPLICATION_OBJECT_PATH",
        c"_GTK_WINDOW_OBJECT_PATH",
    ]
    .map(|name| connection.atom(name));
    let wait = |step| {
        let marker = gtk_identity_fixture::marker(step);
        until(&marker, || Path::new(&marker).exists());
    };
    // SAFETY: Xlib copies the title for this isolated window.
    unsafe {
        XStoreName(display, client.id, gtk_identity_fixture::TITLE.as_ptr());
        XSync(display, 0);
    }
    client.wait_for("GTK identity window mapped", |_| true);
    wait(0);
    for (stage, delete) in [false, false, true].into_iter().enumerate() {
        for (field, atom) in atoms.into_iter().enumerate() {
            let value = gtk_identity_fixture::VALUES[field].to_bytes();
            // SAFETY: The window and connection are live and Xlib copies
            // the format-8 value before returning.
            unsafe {
                if delete {
                    XDeleteProperty(display, client.id, atom);
                } else {
                    XChangeProperty(
                        display,
                        client.id,
                        atom,
                        utf8,
                        8,
                        0,
                        value.as_ptr(),
                        value.len() as c_int,
                    );
                }
                XSync(display, 0);
            }
            wait(stage * atoms.len() + field + 1);
        }
    }
    let hints_atom = connection.atom(c"_MUTTER_HINTS");
    let string = connection.atom(c"STRING");
    let hints_start = 3 * atoms.len() + 1;
    for (stage, hints) in gtk_identity_fixture::HINTS.into_iter().enumerate() {
        for repeat in [false, true] {
            // SAFETY: Xlib copies the format-8 value from this live window.
            unsafe {
                if let Some(hints) = hints {
                    XChangeProperty(
                        display,
                        client.id,
                        hints_atom,
                        string,
                        8,
                        0,
                        hints.as_ptr().cast(),
                        hints.to_bytes().len() as c_int,
                    );
                } else {
                    XDeleteProperty(display, client.id, hints_atom);
                }
                if repeat {
                    // This later reload always emits notify, including when
                    // unchanged, so the observer can acknowledge a silent hint reload.
                    let value = gtk_identity_fixture::VALUES[0].to_bytes();
                    XChangeProperty(
                        display,
                        client.id,
                        atoms[0],
                        utf8,
                        8,
                        0,
                        value.as_ptr(),
                        value.len() as c_int,
                    );
                }
                XSync(display, 0);
            }
            wait(hints_start + stage * 2 + usize::from(repeat));
        }
    }
}

fn check_icon_geometry(connection: &Connection) {
    let window = Client::open(connection, SizeHints::default(), 180, 160);
    let icon = connection.atom(c"_NET_WM_ICON_GEOMETRY");
    let cardinal = connection.atom(c"CARDINAL");
    let wait = |step| {
        let marker = format!("/run/test/gr8-icon-ready-{step}");
        until("icon geometry published by Mutter", || {
            Path::new(&marker).exists()
        });
    };
    // SAFETY: The display and window belong to the isolated XWayland
    // client. Xlib copies the title and format-32 property words.
    unsafe {
        XStoreName(connection.0, window.id, c"GR8 icon geometry".as_ptr());
        XSync(connection.0, 0);
        wait(0);
        for (index, rectangle) in [[12, 34, 56, 78], [300, 240, 15, 16]]
            .into_iter()
            .enumerate()
        {
            let values = rectangle.map(|value| value as c_ulong);
            XChangeProperty(
                connection.0,
                window.id,
                icon,
                cardinal,
                32,
                0,
                values.as_ptr().cast(),
                4,
            );
            XSync(connection.0, 0);
            wait(index + 1);
        }
        XDeleteProperty(connection.0, window.id, icon);
        XSync(connection.0, 0);
        wait(3);
    }
}

fn check_requested_geometry(connection: &Connection) {
    let initial_size = |bounds: Bounds| (bounds.width, bounds.height) == (310, 225);
    let client = Client::open(connection, SizeHints::default(), 310, 225);
    client.wait_for("request-hints mapped", initial_size);
    client.move_to(120, 100);
    // XMoveWindow positions the frame. The root-relative client origin
    // includes the title bar and must remain stable during the hint reload.
    let before = client.observe("request-hints before-property", |bounds| {
        bounds.x == 120 && (100..180).contains(&bounds.y) && initial_size(bounds)
    });

    let mut hints = SizeHints {
        flags: MIN_SIZE,
        obsolete: [-310, -260, 100, 90],
        min: [475, 350],
        ..SizeHints::default()
    };
    // SAFETY: Xlib copies the initialized hints for the live test window.
    unsafe {
        XSetWMNormalHints(connection.0, client.id, &mut hints);
        XSync(connection.0, 0);
    }
    let resized = Bounds {
        width: 475,
        height: 350,
        ..before
    };
    client.observe("request-hints after-property", |bounds| bounds == resized);
    client.move_to(150, 125);
    let moved = Bounds {
        x: before.x + 30,
        y: before.y + 25,
        ..resized
    };
    client.observe("request-hints position-only", |bounds| bounds == moved);
}

fn check_initial_workspace(connection: &Connection) {
    // SAFETY: The root is queried on the probe's initialized connection.
    let root = unsafe { XDefaultRootWindow(connection.0) };
    let cardinal = connection.atom(c"CARDINAL");
    let desktop = connection.atom(c"_NET_WM_DESKTOP");
    let current_desktop = connection.atom(c"_NET_CURRENT_DESKTOP");
    let desktop_count = connection.atom(c"_NET_NUMBER_OF_DESKTOPS");
    let property = |window, atom| {
        connection
            .property32(window, atom, cardinal)
            .first()
            .map(|&value| value as u32)
    };
    connection.send(root, root, c"_NET_NUMBER_OF_DESKTOPS", [2, 0, 0, 0, 0]);
    until("two test workspaces", || {
        property(root, desktop_count) == Some(2)
    });
    let count = 2;
    let active = 1;
    // Ensure a real workspace switch publishes the root hint in a fresh Xwayland
    // session, where the workspace count can be ready before the active hint.
    for index in [0, active] {
        connection.send(
            root,
            root,
            c"_NET_CURRENT_DESKTOP",
            [index as c_long, 0, 0, 0, 0],
        );
    }
    until("active workspace published", || {
        property(root, current_desktop) == Some(active)
    });
    let other = (active + 1) % count;

    for (label, hint, expected) in [
        ("active", None, active),
        ("explicit", Some(other), other),
        ("absent-target", Some(count), active),
        ("sticky", Some(u32::MAX), u32::MAX),
    ] {
        let client = Client::open_with_hint(connection, SizeHints::default(), 240, 160, None, hint);
        until(label, || {
            client.wm_state().is_some()
                && property(client.id, desktop) == Some(expected)
                && client.has_state(c"_NET_WM_STATE_STICKY") == (expected == u32::MAX)
        });
        println!("initial workspace {label} {expected}");
    }

    let client = Client::open(connection, SizeHints::default(), 240, 160);
    until("workspace request client mapped", || {
        client.wm_state().is_some() && property(client.id, desktop) == Some(active)
    });
    connection.send(
        root,
        client.id,
        c"_NET_WM_DESKTOP",
        [other as c_long, 1, 0, 0, 0],
    );
    until("workspace request moved", || {
        property(client.id, desktop) == Some(other)
    });
    println!("workspace request move {other}");

    // Both earlier messages must be handled before the count change makes
    // their requested index available.
    connection.send(
        root,
        client.id,
        c"_NET_WM_DESKTOP",
        [count as c_long, 1, 0, 0, 0],
    );
    connection.send(
        root,
        root,
        c"_NET_CURRENT_DESKTOP",
        [count as c_long, 0, 0, 0, 0],
    );
    connection.send(root, root, c"_NET_NUMBER_OF_DESKTOPS", [3, 0, 0, 0, 0]);
    until("third workspace published", || {
        property(root, desktop_count) == Some(3)
    });
    assert_eq!(property(client.id, desktop), Some(other));
    assert_eq!(property(root, current_desktop), Some(active));
    println!("workspace request ignores absent desktop");

    let timestamp = connection.server_time(client.id);
    assert_ne!(timestamp, 0);
    connection.send(
        root,
        root,
        c"_NET_CURRENT_DESKTOP",
        [other as c_long, timestamp as c_long, 0, 0, 0],
    );
    until("timestamped activation published", || {
        property(root, current_desktop) == Some(other)
    });
    println!("workspace request timestamped activation {other}");

    connection.send(root, client.id, c"_NET_WM_DESKTOP", [-1, 1, 0, 0, 0]);
    until("workspace request stick", || {
        property(client.id, desktop) == Some(u32::MAX)
    });
    println!("workspace request stick");
    connection.send(
        root,
        client.id,
        c"_NET_WM_DESKTOP",
        [active as c_long, 1, 0, 0, 0],
    );
    until("workspace request unstick and move", || {
        property(client.id, desktop) == Some(active)
    });
    println!("workspace request unstick and move {active}");
}

fn check_suspend_state(connection: &Connection) {
    let client = Client::open(connection, SizeHints::default(), 200, 160);
    let wait = |step| {
        let marker = format!("/run/test/gr8-suspend-{step}");
        until(&marker, || Path::new(&marker).exists());
    };
    wait(0);
    client.minimize();
    wait(1);
    client.deiconify();
    client.activate();
    wait(2);
    thread::sleep(Duration::from_secs(4));
    client.minimize();
    wait(3);
    wait(4);
    client.deiconify();
    client.activate();
    wait(5);
    client.minimize();
    wait(6);
    drop(client);
    // SAFETY: Flush the destruction request on the still-live connection.
    unsafe { XSync(connection.0, 0) };
    wait(7);
    thread::sleep(Duration::from_secs(4));
}

fn check_ping_lifecycle(connection: &Connection) {
    let client = Client::open(connection, SizeHints::default(), 300, 240);
    let protocol = connection.atom(c"WM_PROTOCOLS");
    let mut ping = connection.atom(c"_NET_WM_PING");
    // SAFETY: Xlib copies the title and protocol from live test storage.
    unsafe {
        XStoreName(connection.0, client.id, c"GR8 Ping Probe".as_ptr());
        assert_ne!(XSetWMProtocols(connection.0, client.id, &mut ping, 1), 0);
        XSync(connection.0, 0);
    }
    client.wait_for("XWayland ping candidate mapped", |_| true);
    std::fs::write("/run/test/gr8-ping-ready", []).unwrap();
    // SAFETY: Xlib reads the root from the live private connection.
    let root = unsafe { XDefaultRootWindow(connection.0) };
    let mut client = Some(client);
    let mut serials = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(8);
    while !Path::new("/run/test/gr8-ping-finished").exists() {
        // SAFETY: The private connection stays live, and the kind field
        // selects the initialized XClientMessageEvent member.
        unsafe {
            while XPending(connection.0) > 0 {
                let mut event = Event { pad: [0; 24] };
                XNextEvent(connection.0, &mut event);
                if event.client_message.kind != 33 {
                    continue;
                }
                let message = event.client_message;
                if message.message_type != protocol
                    || message.format != 32
                    || message.data[0] != ping as c_long
                {
                    continue;
                }
                assert_eq!(
                    message.window,
                    client.as_ref().expect("pending test client").id
                );
                serials.push(message.data[1] as u32);
                match serials.len() {
                    1 | 3 => connection.send(root, root, c"WM_PROTOCOLS", message.data),
                    2 => {}
                    4 => {
                        drop(client.take());
                        XSync(connection.0, 0);
                    }
                    _ => panic!("duplicate ping reached the XWayland client"),
                }
            }
        }
        assert!(
            Instant::now() < deadline,
            "missing XWayland liveness results"
        );
        thread::sleep(Duration::from_millis(10));
    }
    assert!(client.is_none());
    assert_eq!(serials.len(), 4);
    assert_ne!(serials[0], 0);
    assert_eq!(serials[0], serials[1]);
    assert_eq!(serials[2], serials[0].wrapping_add(2));
    assert_eq!(serials[3], serials[0].wrapping_add(3));
    println!("ping wire: immediate reply, timeout, recovery, pending close");
}

fn check_window_features(connection: &Connection) {
    let warmup = Client::open(connection, SizeHints::default(), 200, 160);
    warmup.wait_for("XWayland ready to publish window features", |_| true);
    let client = Client::open(connection, SizeHints::default(), 300, 240);
    client.wait_for("XWayland feature window mapped", |_| true);
    until("XWayland feature frame installed", || {
        client.parent_window() != client.root
    });
    let frame = client.parent_window();
    let display = client.connection.0;
    let allowed = connection.atom(c"_NET_WM_ALLOWED_ACTIONS");
    let atom_type = connection.atom(c"ATOM");
    let actions = [
        c"_NET_WM_ACTION_MOVE",
        c"_NET_WM_ACTION_RESIZE",
        c"_NET_WM_ACTION_FULLSCREEN",
        c"_NET_WM_ACTION_MINIMIZE",
        c"_NET_WM_ACTION_MAXIMIZE_HORZ",
        c"_NET_WM_ACTION_MAXIMIZE_VERT",
        c"_NET_WM_ACTION_CHANGE_DESKTOP",
        c"_NET_WM_ACTION_CLOSE",
        c"_NET_WM_ACTION_ABOVE",
        c"_NET_WM_ACTION_BELOW",
    ];
    let check = |label, disabled: &[usize]| {
        let expected: Vec<_> = actions
            .iter()
            .enumerate()
            .filter(|(index, _)| !disabled.contains(index))
            .map(|(_, action)| connection.atom(action))
            .collect();
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let actual = connection.property32(client.id, allowed, atom_type);
            let frame_actions = connection.property32(frame, allowed, atom_type);
            if actual == expected && frame_actions == expected {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "{label}: allowed actions {actual:?}, frame {frame_actions:?}, expected {expected:?}"
            );
            thread::sleep(Duration::from_millis(50));
        }
        println!(
            "window features {label}: {} ordered actions",
            expected.len()
        );
    };
    let motif = connection.atom(c"_MOTIF_WM_HINTS");
    let hints: [c_ulong; 5] = [1, 1 | (1 << 1) | (1 << 5), 0, 0, 0];
    // SAFETY: Xlib copies the initialized Motif function hints for this window.
    unsafe {
        XChangeProperty(
            display,
            client.id,
            motif,
            motif,
            32,
            0,
            hints.as_ptr().cast(),
            5,
        );
        XSync(display, 0);
    }
    check("Motif close disabled, normal resize preserved", &[7]);

    let mut fixed = SizeHints {
        flags: (1 << 4) | (1 << 5),
        min: [300, 240],
        max: [300, 240],
        ..SizeHints::default()
    };
    // SAFETY: Xlib copies the initialized normal hints for this live window.
    unsafe {
        XSetWMNormalHints(display, client.id, &mut fixed);
        XSync(display, 0);
    }
    check("fixed-size window", &[1, 2, 4, 5, 7]);

    // SAFETY: Restore the ordinary properties on this isolated test client.
    unsafe {
        XDeleteProperty(display, client.id, motif);
        XSetWMNormalHints(display, client.id, &mut SizeHints::default());
        XSync(display, 0);
    }
    check("normal hints restored", &[]);

    client.set_state(true, c"_NET_WM_STATE_SKIP_TASKBAR", None);
    check("skip-taskbar hides minimize", &[3]);

    let icccm_state = connection.atom(c"WM_STATE");
    let ewmh_state = connection.atom(c"_NET_WM_STATE");
    let skip_pager = connection.atom(c"_NET_WM_STATE_SKIP_PAGER");
    let skip_taskbar = connection.atom(c"_NET_WM_STATE_SKIP_TASKBAR");
    let above = connection.atom(c"_NET_WM_STATE_ABOVE");
    let focused = connection.atom(c"_NET_WM_STATE_FOCUSED");
    let hidden = connection.atom(c"_NET_WM_STATE_HIDDEN");
    let has_properties = |state: c_ulong, atoms: &[c_ulong]| {
        connection.property32(client.id, icccm_state, icccm_state) == [state, 0]
            && connection.property32(client.id, ewmh_state, atom_type) == atoms
            && connection.property32(frame, ewmh_state, atom_type) == atoms
    };
    client.activate();
    client.set_state(
        true,
        c"_NET_WM_STATE_SKIP_PAGER",
        Some(c"_NET_WM_STATE_ABOVE"),
    );
    until("normal state, ordered atoms on client and frame", || {
        has_properties(1, &[skip_pager, skip_taskbar, above, focused])
    });
    println!("window property normal: WM_STATE and ordered atoms");

    let sticky = connection.atom(c"_NET_WM_STATE_STICKY");
    // Send STICKY first on the wire. Its later publication witnesses that
    // the already-above, non-attention-demanding window processed ABOVE.
    connection.send(
        client.root,
        client.id,
        c"_NET_WM_STATE",
        [2, sticky as c_long, above as c_long, 1, 0],
    );
    until("ABOVE toggle uses attention state before STICKY", || {
        has_properties(1, &[skip_pager, skip_taskbar, above, sticky, focused])
    });
    println!("window property above toggle: above retained before sticky");
    client.set_state(false, c"_NET_WM_STATE_STICKY", None);
    until("request fixture clears sticky", || {
        has_properties(1, &[skip_pager, skip_taskbar, above, focused])
    });

    client.set_state(false, c"_NET_WM_STATE_SKIP_TASKBAR", None);
    until("minimize available again", || {
        connection
            .property32(client.id, allowed, atom_type)
            .contains(&connection.atom(c"_NET_WM_ACTION_MINIMIZE"))
    });
    client.minimize();
    until("iconic state, ordered atoms on client and frame", || {
        has_properties(3, &[skip_pager, hidden, above])
    });
    println!("window property iconic: WM_STATE and ordered atoms");
}

fn check_frame_transitions(connection: &Connection) {
    const STRUCTURE_NOTIFY: c_long = 1 << 17;
    const MAP_NOTIFY: c_int = 19;
    const UNMAP_NOTIFY: c_int = 18;
    const REPARENT_NOTIFY: c_int = 21;

    // Let the window manager claim MapRequest before opening the test window.
    let warmup = Client::open(connection, SizeHints::default(), 200, 160);
    warmup.wait_for("XWayland ready to manage frames", |_| true);
    let client = Client::open(connection, SizeHints::default(), 260, 200);
    let display = client.connection.0;
    let parent = || client.parent_window();
    let has_input_focus = || {
        let (mut window, mut revert) = (0, 0);
        // SAFETY: Xlib writes the ID and policy into initialized storage.
        unsafe { XGetInputFocus(display, &mut window, &mut revert) };
        window == client.id
    };
    let focused = || has_input_focus() && client.active();
    until("initial server frame", || {
        client.is_managed() && parent() != client.root
    });
    client.activate();
    until("focus on initially framed window", focused);

    // SAFETY: Structure notifications on the test window record its own
    // server-driven changes without interfering with Mutter's subscriptions.
    unsafe { XSelectInput(display, client.id, STRUCTURE_NOTIFY) };
    let drain = |events: &mut Vec<c_int>| {
        // SAFETY: Xlib writes a selected event into the generic XEvent union.
        unsafe {
            let mut event = Event { pad: [0; 24] };
            while XCheckWindowEvent(display, client.id, STRUCTURE_NOTIFY, &mut event) != 0 {
                let kind = event.configure.kind;
                if [UNMAP_NOTIFY, REPARENT_NOTIFY, MAP_NOTIFY].contains(&kind) {
                    events.push(kind);
                }
            }
        }
    };

    let motif = connection.atom(c"_MOTIF_WM_HINTS");
    let extents = connection.atom(c"_GTK_FRAME_EXTENTS");
    for (label, server_frame) in [
        ("detach", false),
        ("attach", true),
        ("detach again", false),
        ("attach again", true),
    ] {
        if !focused() {
            client.activate();
            until("focus before reparenting", focused);
        }
        let hints: [c_ulong; 5] = [2, 0, c_ulong::from(server_frame), 0, 0];
        let borders: [c_ulong; 4] = [4, 4, 10, 4];
        // SAFETY: Format 32 uses unsigned long storage on the client. The
        // properties belong to this window and Xlib copies their contents.
        unsafe {
            if server_frame {
                XDeleteProperty(display, client.id, extents);
            } else {
                XChangeProperty(
                    display,
                    client.id,
                    extents,
                    6,
                    32,
                    0,
                    borders.as_ptr().cast(),
                    4,
                );
            }
            XChangeProperty(
                display,
                client.id,
                motif,
                motif,
                32,
                0,
                hints.as_ptr().cast(),
                5,
            );
            XSync(display, 0);
        }

        let mut events = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            drain(&mut events);
            let expected = [UNMAP_NOTIFY, REPARENT_NOTIFY, MAP_NOTIFY];
            let mut next = 0;
            for event in &events {
                if expected.get(next) == Some(event) {
                    next += 1;
                }
            }
            let framed = parent() != client.root;
            let managed = client.is_managed();
            if next == expected.len() && managed && framed == server_frame {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "frame {label}: events {events:?}, framed={framed}, managed={managed}"
            );
            thread::sleep(Duration::from_millis(50));
        }
        // The X server reports the MapNotify before the same request has been
        // read by the window manager. Detaching preserves focus. On attach,
        // visibility may already have handed focus to another window while
        // waiting for the frame. Record that timing-dependent outcome.
        if server_frame {
            thread::sleep(Duration::from_millis(150));
        } else {
            until("focus after frame detach", focused);
        }
        drain(&mut events);
        assert_eq!(events, [UNMAP_NOTIFY, REPARENT_NOTIFY, MAP_NOTIFY]);
        println!(
            "frame {label}: unmap reparent map, active={}, input focus={}",
            client.active(),
            has_input_focus()
        );
    }

    // SAFETY: Only the ordinary live test client's X11 window is withdrawn.
    unsafe {
        XUnmapWindow(display, client.id);
        XSync(display, 0);
    }
    until("unmanaged after client withdrawal", || {
        client.wm_state() == Some(0)
            && parent() == client.root
            && !client.active()
            && !has_input_focus()
    });
    println!("frame client withdrawal: unmanaged and unfocused");
}

fn check_window_struts(connection: &Connection) {
    const CARDINAL: c_ulong = 6;
    const MONITORS: usize = 4;
    let warmup = Client::open(connection, SizeHints::default(), 200, 160);
    warmup.wait_for("XWayland ready to publish work areas", |_| true);
    let root = warmup.root;
    let area_atom = connection.atom(c"_GTK_WORKAREAS_D0");
    let areas = || connection.property32(root, area_atom, CARDINAL);
    until("four monitor work areas", || areas().len() == MONITORS * 4);
    let full = areas();
    let scale = full[2] / 800;
    assert!(scale > 0);
    let logical = [
        0, 0, 800, 600, 800, 0, 1280, 960, 2080, 0, 1200, 800, 3280, 0, 800, 600,
    ];
    assert_eq!(full, logical.map(|coordinate| coordinate * scale));

    let display = connection.0;
    let kind = connection.atom(c"_NET_WM_WINDOW_TYPE");
    let dock_kind = connection.atom(c"_NET_WM_WINDOW_TYPE_DOCK");
    let legacy = connection.atom(c"_NET_WM_STRUT");
    let partial = connection.atom(c"_NET_WM_STRUT_PARTIAL");
    // SAFETY: Create an ordinary dock window on the isolated XWayland root.
    let id = unsafe { XCreateSimpleWindow(display, root, 0, 0, 50, 24, 0, 0, 0) };
    assert_ne!(id, 0);
    let dock = Client {
        connection,
        root,
        id,
    };
    let set = |atom, property_type, values: &[c_ulong]| {
        // SAFETY: Each value occupies an unsigned long for the format-32 Xlib API.
        unsafe {
            if values.is_empty() {
                XDeleteProperty(display, id, atom);
            } else {
                XChangeProperty(
                    display,
                    id,
                    atom,
                    property_type,
                    32,
                    0,
                    values.as_ptr().cast(),
                    values.len() as c_int,
                );
            }
        }
    };
    let thickness = 32 * scale;
    let top = [0, 0, thickness, 0];
    let mut second_monitor = [0; 12];
    second_monitor[2] = thickness;
    second_monitor[8] = full[4];
    second_monitor[9] = full[4] + full[6] - scale;

    let expected = |height, monitors: &[usize]| {
        let mut result = full.clone();
        for &index in monitors {
            result[index * 4 + 1] = height;
            result[index * 4 + 3] -= height;
        }
        result
    };
    let check = |label, result| {
        until(label, || areas() == result);
        println!("window-struts {label} {result:?}");
    };

    set(kind, 4, &[dock_kind]); // XA_ATOM
    set(legacy, CARDINAL, &top);
    set(partial, CARDINAL, &second_monitor);
    dock.deiconify();
    until("dock managed", || dock.is_managed());
    check("partial", expected(thickness, &[1]));

    set(partial, CARDINAL, &second_monitor[..11]);
    check(
        "invalid partial falls back",
        expected(thickness, &[0, 1, 2, 3]),
    );

    second_monitor[2] = 48 * scale;
    set(partial, CARDINAL, &second_monitor);
    check("changed partial", expected(48 * scale, &[1]));

    set(partial, CARDINAL, &[]);
    check(
        "deleted partial falls back",
        expected(thickness, &[0, 1, 2, 3]),
    );
    set(legacy, CARDINAL, &[]);
    check("deleted properties restore", full.clone());

    set(partial, CARDINAL, &second_monitor);
    check("restored partial", expected(48 * scale, &[1]));
    // SAFETY: Only this isolated XWayland dock is withdrawn.
    unsafe {
        XUnmapWindow(display, id);
        XSync(display, 0);
    };
    check("withdrawal restores", full.clone());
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

    if std::env::var_os("GR8_DISPLAY_PING_TEST").is_some() {
        check_ping_lifecycle(&connection);
        return;
    }

    if std::env::var_os("GR8_X11_SYNC_RESIZE_TEST").is_some() {
        sync_alarm_client::run_resize(connection);
        return;
    }

    if std::env::var_os("GR8_XWAYLAND_SYNC_ALARM").is_some() {
        sync_alarm_client::run(&connection);
        return;
    }

    if std::env::var("GR8_XWAYLAND_STATE_TEST").as_deref() == Ok("suspend") {
        check_suspend_state(&connection);
        return;
    }

    if std::env::var("GR8_XWAYLAND_STATE_TEST").as_deref() == Ok("frame-transitions") {
        check_frame_transitions(&connection);
        return;
    }

    if std::env::var("GR8_XWAYLAND_STATE_TEST").as_deref() == Ok("window-struts") {
        check_window_struts(&connection);
        return;
    }

    if std::env::var("GR8_XWAYLAND_STATE_TEST").as_deref() == Ok("window-features") {
        check_window_features(&connection);
        return;
    }

    if let Ok(mode) = std::env::var("GR8_FOCUS_TRACE") {
        match mode.as_str() {
            "icon-geometry" => check_icon_geometry(&connection),
            "x11-gtk-identity" => check_gtk_identity(&connection),
            _ => check_focus_reentry(&connection),
        }
        return;
    }

    if let Ok(mode) = std::env::var("GR8_WINDOW_GEOMETRY_TEST") {
        check_geometry_reentry(&connection, &mode);
        return;
    }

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
    if let Ok(mode) = std::env::var("GR8_XWAYLAND_STATE_TEST") {
        match mode.as_str() {
            "single" | "mixed" => check_states(&connection, mode == "mixed"),
            "iconic" => check_initial_iconic_state(&connection),
            "stale-activation" => check_stale_activation(&connection),
            "requested" => check_requested_geometry(&connection),
            "edges" => check_edge_constraints(&connection),
            "initial-workspace" => check_initial_workspace(&connection),
            _ => panic!("Unknown XWayland scenario {mode}"),
        }
        return;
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
