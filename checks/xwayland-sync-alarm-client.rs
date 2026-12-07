// SPDX-License-Identifier: GPL-2.0-or-later

//! Drive real extended XSync counters in an isolated XWayland session.

use super::{Client, Connection, Display, SizeHints, XChangeProperty, XSync, c_int, c_ulong};
use std::time::{Duration, Instant};
use std::{fs, thread};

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
