//! Check the build in SESSION.md with two separate virtual Super presses.
#![forbid(unsafe_code)]

use gtk::{
    gio::{self, BusType, Cancellable, DBusCallFlags},
    glib::{Variant, prelude::*},
};
use std::{env, path::Path, thread, time::Duration};

fn main() {
    assert_eq!(env::var("XDG_RUNTIME_DIR").as_deref(), Ok("/run/test"));
    assert_eq!(env::var("GSETTINGS_BACKEND").as_deref(), Ok("memory"));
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

    send("Start", None);
    let mut visible = overview();
    println!("Overview at startup: {visible}");
    for _ in 0..2 {
        for pressed in [true, false] {
            // Linux KEY_LEFTMETA on Mutter's temporary virtual keyboard.
            send(
                "NotifyKeyboardKeycode",
                Some(&(125u32, pressed).to_variant()),
            );
            thread::sleep(Duration::from_millis(90));
        }
        thread::sleep(Duration::from_millis(1200));
        let next = overview();
        println!("Overview after Super: {next}");
        assert_ne!(visible, next);
        visible = next;
    }
    send("Stop", None);
}
