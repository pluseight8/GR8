// SPDX-License-Identifier: GPL-2.0-or-later

//! Drive real extended XSync counters in an isolated XWayland session.

use super::{
    Client, Connection, Display, Event, SizeHints, XChangeProperty, XCreateSimpleWindow,
    XDefaultRootWindow, XMapWindow, XNextEvent, XPending, XSetWMProtocols, XStoreName, XSync,
    c_int, c_long, c_ulong, until,
};
use std::time::{Duration, Instant};
use std::{fs, path::Path, thread};

#[derive(Clone, Copy)]
#[repr(C)]
struct SyncValue {
    hi: i32,
    lo: u32,
}

impl SyncValue {
    fn from_serial(value: u64) -> Self {
        Self {
            hi: (value >> 32) as i32,
            lo: value as u32,
        }
    }
}

// SAFETY: Xlib's Sync extension ABI and IDs are scoped to this test connection.
#[link(name = "Xext")]
unsafe extern "C" {
    fn XSyncInitialize(display: *mut Display, major: *mut c_int, minor: *mut c_int) -> c_int;
    fn XSyncCreateCounter(display: *mut Display, value: SyncValue) -> c_ulong;
    fn XSyncSetCounter(display: *mut Display, counter: c_ulong, value: SyncValue) -> c_int;
    fn XSyncDestroyCounter(display: *mut Display, counter: c_ulong) -> c_int;
}

fn set_counter_property(client: &Client<'_>, counters: [c_ulong; 2]) {
    let display = client.connection.0;
    let property = client.connection.atom(c"_NET_WM_SYNC_REQUEST_COUNTER");
    // SAFETY: Xlib copies format-32 data from long slots. This is the live test
    // window and both counters belong to its own private connection.
    unsafe {
        XChangeProperty(
            display,
            client.id,
            property,
            6,
            32,
            0,
            counters.as_ptr().cast(),
            2,
        );
        XSync(display, 0);
    }
}

fn set_counter(connection: &Connection, counter: c_ulong, serial: u64) {
    // SAFETY: The caller owns this live counter on the same connection.
    unsafe {
        XSyncSetCounter(connection.0, counter, SyncValue::from_serial(serial));
        XSync(connection.0, 0);
    }
}

fn alarm_events(counter: c_ulong) -> Vec<u64> {
    let trace = fs::read_to_string("/run/test/gr8-xsync-native").unwrap_or_default();
    let Some(alarm) = trace.lines().find_map(|line| {
        let fields = line.split_ascii_whitespace().collect::<Vec<_>>();
        match fields.as_slice() {
            ["create", key, alarm] if key.parse::<c_ulong>().ok() == Some(counter) => Some(*alarm),
            _ => None,
        }
    }) else {
        return Vec::new();
    };
    trace
        .lines()
        .filter_map(|line| {
            let fields = line.split_ascii_whitespace().collect::<Vec<_>>();
            match fields.as_slice() {
                ["event", id, serial] if *id == alarm => serial.parse().ok(),
                _ => None,
            }
        })
        .collect()
}

fn wait_for_alarm(connection: &Connection, counter: c_ulong, start: u64) {
    let deadline = Instant::now() + Duration::from_secs(3);
    let mut serial = start;
    while Instant::now() < deadline {
        set_counter(connection, counter, serial);
        thread::sleep(Duration::from_millis(32));
        if alarm_events(counter)
            .iter()
            .any(|serial_observed| (start..=serial).contains(serial_observed))
        {
            return;
        }
        serial += 2;
    }
    panic!("expected a native alarm event for the live extended counter");
}

pub(super) fn run(connection: &Connection) {
    let mut major = 0;
    let mut minor = 0;
    // SAFETY: The connection is live and XSyncInitialize writes both integers.
    let (first, replacement) = unsafe {
        assert_ne!(XSyncInitialize(connection.0, &mut major, &mut minor), 0);
        (
            XSyncCreateCounter(connection.0, SyncValue::from_serial(0)),
            XSyncCreateCounter(connection.0, SyncValue::from_serial(0x1_0000_0000)),
        )
    };
    assert!(first != 0 && replacement != 0 && first != replacement);
    println!("xsync test counters {first} {replacement}");

    let window = Client::open(connection, SizeHints::default(), 300, 240);
    window.wait_for("XSync client mapped", |_| true);
    set_counter_property(&window, [first, first]);
    wait_for_alarm(connection, first, 256);
    set_counter_property(&window, [first, replacement]);
    wait_for_alarm(connection, replacement, 0x1_0000_0100);

    let obsolete = 4096;
    set_counter(connection, first, obsolete);
    thread::sleep(Duration::from_millis(150));
    assert!(!alarm_events(first).contains(&obsolete));
    drop(window);

    // SAFETY: Both counters still belong to the local connection. A round-trip
    // submits client teardown and the server's alarm notifications in order.
    unsafe {
        XSyncDestroyCounter(connection.0, first);
        XSyncDestroyCounter(connection.0, replacement);
        XSync(connection.0, 0);
    }
    println!("xsync alarms fired for both live counters and ignored the retired counter");
}

pub(super) fn run_resize(connection: Connection) {
    let path = |marker: &str| format!("/run/test/gr8-xsync-resize-{marker}");
    let mark = |marker| fs::write(path(marker), []).expect("publish client operation");
    let wait = |marker: &str| until(marker, || Path::new(&path(marker)).is_file());
    let display = connection.0;
    let mut sync_request = connection.atom(c"_NET_WM_SYNC_REQUEST");
    let wm_protocols = connection.atom(c"WM_PROTOCOLS");
    let motifs = connection.atom(c"_MOTIF_WM_HINTS");

    // SAFETY: Each window, counter and initialized argument belongs to the
    // private test connection. Set the counter before making the window live.
    let (client, counter) = unsafe {
        let mut major = 0;
        let mut minor = 0;
        assert_ne!(XSyncInitialize(display, &mut major, &mut minor), 0);
        let counter = XSyncCreateCounter(display, SyncValue::from_serial(0));
        assert_ne!(counter, 0);
        let root = XDefaultRootWindow(display);
        let id = XCreateSimpleWindow(display, root, 120, 120, 300, 240, 0, 0, 0);
        let client = Client {
            connection: &connection,
            root,
            id,
        };
        XStoreName(display, id, c"GR8 XSync Resize".as_ptr());
        assert_ne!(XSetWMProtocols(display, id, &mut sync_request, 1), 0);
        set_counter_property(&client, [counter, counter]);
        // MWM_HINTS_DECORATIONS with zero decorations keeps bound timers
        // in this test's wire stream attributable to the client counter.
        let decorations = [2 as c_ulong, 0, 0, 0, 0];
        XChangeProperty(
            display,
            id,
            motifs,
            motifs,
            32,
            0,
            decorations.as_ptr().cast(),
            5,
        );
        XMapWindow(display, id);
        XSync(display, 0);
        (client, counter)
    };

    let next_request = || {
        let mut serial = None;
        until("_NET_WM_SYNC_REQUEST", || {
            // SAFETY: Xlib fills an initialized private event buffer. Its
            // ClientMessage tag selects the matching member before reading.
            unsafe {
                while XPending(display) > 0 {
                    let mut event = Event { pad: [0; 24] };
                    XNextEvent(display, &mut event);
                    if event.client_message.kind != 33 {
                        continue;
                    }
                    let message = event.client_message;
                    if message.window == client.id
                        && message.format == 32
                        && message.message_type == wm_protocols
                        && message.data[0] == sync_request as c_long
                    {
                        assert_eq!(message.data[4], 1); // extended counter
                        serial = Some(
                            ((message.data[3] as u32 as u64) << 32)
                                | (message.data[2] as u32 as u64),
                        );
                        return true;
                    }
                }
            }
            false
        });
        serial.unwrap()
    };

    let first = next_request();
    assert_eq!(first, 240);
    set_counter(&connection, counter, first);
    mark("ack");

    let second = next_request();
    assert_eq!(second, 480);
    mark("timeout-pending");
    wait("expired");
    set_counter(&connection, counter, second);
    mark("late-ack");

    assert_eq!(next_request(), 720);
    drop(client);
    // SAFETY: The live connection flushes the normal client window teardown.
    unsafe { XSync(display, 0) };
    mark("unmapped");
    wait("finished");
    drop(connection);
    mark("closed");
    println!("XSync wire requests acknowledged, expired and cancelled on close");
}
