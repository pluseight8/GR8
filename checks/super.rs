//! Exercise the virtual input devices of the isolated Shell in SESSION.md.
#![forbid(unsafe_code)]

use gtk::{
    gio::{self, BusType, Cancellable, DBusCallFlags},
    glib::{Variant, prelude::*},
};
use std::{collections::BTreeMap, env, path::Path, thread, time::Duration};

fn main() {
    assert_eq!(env::var("XDG_RUNTIME_DIR").as_deref(), Ok("/run/test"));
    assert_eq!(env::var("GSETTINGS_BACKEND").as_deref(), Ok("memory"));
    assert_eq!(env::var("HOME").as_deref(), Ok("/home/test"));
    assert!(Path::new("/run/test/wayland-0").exists());
    assert!(!Path::new("/run/user").exists() && !Path::new("/dev/input").exists());

    let bus = gio::bus_get_sync(BusType::Session, Cancellable::NONE).unwrap();
    let call = |name: &str, path: &str, iface: &str, method: &str, params: Option<&Variant>| {
        bus.call_sync(
            Some(name),
            path,
            iface,
            method,
            params,
            None,
            DBusCallFlags::NONE,
            2000,
            Cancellable::NONE,
        )
        .unwrap()
    };
    const DESKTOP: &str = "org.gnome.Mutter.RemoteDesktop";
    const SHELL: &str = "org.gnome.Shell";
    let session = call(
        DESKTOP,
        "/org/gnome/Mutter/RemoteDesktop",
        DESKTOP,
        "CreateSession",
        None,
    )
    .child_value(0);
    let send = |method: &str, params: Option<&Variant>| {
        call(
            DESKTOP,
            session.str().unwrap(),
            "org.gnome.Mutter.RemoteDesktop.Session",
            method,
            params,
        )
    };
    let overview = || {
        call(
            SHELL,
            "/org/gnome/Shell",
            "org.freedesktop.DBus.Properties",
            "Get",
            Some(&(SHELL, "OverviewActive").to_variant()),
        )
        .child_value(0)
        .as_variant()
        .unwrap()
        .get::<bool>()
        .unwrap()
    };

    let stream = match env::args().nth(1).as_deref() {
        None => None,
        Some("--touch") => {
            // Mutter maps absolute touchscreen coordinates through a monitor stream.
            const CAST: &str = "org.gnome.Mutter.ScreenCast";
            let id = call(
                DESKTOP,
                session.str().unwrap(),
                "org.freedesktop.DBus.Properties",
                "Get",
                Some(&("org.gnome.Mutter.RemoteDesktop.Session", "SessionId").to_variant()),
            )
            .child_value(0)
            .as_variant()
            .unwrap();
            let options = BTreeMap::from([("remote-desktop-session-id", id)]);
            let cast = call(
                CAST,
                "/org/gnome/Mutter/ScreenCast",
                CAST,
                "CreateSession",
                Some(&(options,).to_variant()),
            )
            .child_value(0);
            let options = BTreeMap::<String, Variant>::new();
            Some(
                call(
                    CAST,
                    cast.str().unwrap(),
                    "org.gnome.Mutter.ScreenCast.Session",
                    "RecordMonitor",
                    Some(&("Meta-0", options).to_variant()),
                )
                .child_value(0),
            )
        }
        _ => panic!("Expected no arguments or --touch"),
    };
    send("Start", None);
    let mut visible = overview();
    let key = |code: u32, pressed: bool| {
        send("NotifyKeyboardKeycode", Some(&(code, pressed).to_variant()));
        thread::sleep(Duration::from_millis(90));
    };
    let toggle = || {
        // Linux KEY_LEFTMETA on Mutter's temporary virtual keyboard.
        key(125, true);
        key(125, false);
        thread::sleep(Duration::from_millis(1200));
    };
    if let Some(stream) = stream {
        for in_overview in [false, true] {
            if overview() != in_overview {
                toggle();
            }
            for direction in [0, -1, 1] {
                if direction != 0 {
                    swipe(stream.str().unwrap(), direction, &send);
                }
                assert_eq!(overview(), in_overview);
                // Use the normal Shift+Print shortcut for visual review.
                for (code, down) in [(42, true), (99, true), (99, false), (42, false)] {
                    key(code, down);
                }
                thread::sleep(Duration::from_millis(1200));
            }
        }
        send("Stop", None);
        return;
    }
    println!("Overview at startup: {visible}");
    for _ in 0..2 {
        toggle();
        let next = overview();
        println!("Overview after Super: {next}");
        assert_ne!(visible, next);
        visible = next;
    }
    send("Stop", None);
}

fn swipe(stream: &str, direction: i32, send: &impl Fn(&str, Option<&Variant>) -> Variant) {
    // Three contacts cross the 1440 x 900 virtual display together.
    for step in 0..=30 {
        let method = if step == 0 {
            "NotifyTouchDown"
        } else {
            "NotifyTouchMotion"
        };
        let x = 720.0 + f64::from(direction * (step - 15) * 35);
        for slot in 0u32..3 {
            let y = 450.0 + f64::from(slot * 48);
            send(method, Some(&(stream, slot, x, y).to_variant()));
        }
        thread::sleep(Duration::from_millis(16));
    }
    for slot in 0u32..3 {
        send("NotifyTouchUp", Some(&(slot,).to_variant()));
    }
    thread::sleep(Duration::from_millis(1800));
}
