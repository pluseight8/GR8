// SPDX-License-Identifier: GPL-2.0-or-later

//! Verify that a consumed xdg-activation token cannot transfer keyboard focus.

use std::{
    env,
    fs::{self, OpenOptions},
    os::fd::AsFd,
    path::Path,
    thread,
    time::{Duration, Instant},
};

use gtk::{
    gio,
    glib::{Variant, variant::ToVariant},
};
use wayland_client::{
    Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum,
    backend::ObjectId,
    delegate_noop,
    protocol::{
        wl_buffer, wl_compositor, wl_keyboard, wl_registry, wl_seat, wl_shm, wl_shm_pool,
        wl_surface,
    },
};
use wayland_protocols::xdg::{
    activation::v1::client::{xdg_activation_token_v1, xdg_activation_v1},
    shell::client::{xdg_surface, xdg_toplevel, xdg_wm_base},
};

#[derive(Default)]
struct Client {
    compositor: Option<wl_compositor::WlCompositor>,
    shm: Option<wl_shm::WlShm>,
    shell: Option<xdg_wm_base::XdgWmBase>,
    activation: Option<xdg_activation_v1::XdgActivationV1>,
    seat: Option<wl_seat::WlSeat>,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    configured: [bool; 2],
    focus: Option<(ObjectId, u32)>,
    focus_changes: Vec<FocusChange>,
    token: Option<String>,
}

#[derive(Debug, PartialEq, Eq)]
enum FocusChange {
    Enter(ObjectId),
    Leave(ObjectId),
}

impl Dispatch<wl_registry::WlRegistry, ()> for Client {
    fn event(
        client: &mut Self,
        registry: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        queue: &QueueHandle<Self>,
    ) {
        let wl_registry::Event::Global {
            name, interface, ..
        } = event
        else {
            return;
        };
        match interface.as_str() {
            "wl_compositor" => client.compositor = Some(registry.bind(name, 1, queue, ())),
            "wl_shm" => client.shm = Some(registry.bind(name, 1, queue, ())),
            "xdg_wm_base" => client.shell = Some(registry.bind(name, 1, queue, ())),
            "xdg_activation_v1" => client.activation = Some(registry.bind(name, 1, queue, ())),
            "wl_seat" => client.seat = Some(registry.bind(name, 1, queue, ())),
            _ => {}
        }
    }
}

impl Dispatch<wl_seat::WlSeat, ()> for Client {
    fn event(
        client: &mut Self,
        seat: &wl_seat::WlSeat,
        event: wl_seat::Event,
        _: &(),
        _: &Connection,
        queue: &QueueHandle<Self>,
    ) {
        if let wl_seat::Event::Capabilities {
            capabilities: WEnum::Value(capabilities),
        } = event
            && capabilities.contains(wl_seat::Capability::Keyboard)
            && client.keyboard.is_none()
        {
            client.keyboard = Some(seat.get_keyboard(queue, ()));
        }
    }
}

impl Dispatch<wl_keyboard::WlKeyboard, ()> for Client {
    fn event(
        client: &mut Self,
        _: &wl_keyboard::WlKeyboard,
        event: wl_keyboard::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_keyboard::Event::Enter {
                serial, surface, ..
            } => {
                client.focus = Some((surface.id(), serial));
                client.focus_changes.push(FocusChange::Enter(surface.id()));
            }
            wl_keyboard::Event::Leave { surface, .. } => {
                client.focus = None;
                client.focus_changes.push(FocusChange::Leave(surface.id()));
            }
            _ => {}
        }
    }
}

impl Dispatch<xdg_wm_base::XdgWmBase, ()> for Client {
    fn event(
        _: &mut Self,
        shell: &xdg_wm_base::XdgWmBase,
        event: xdg_wm_base::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_wm_base::Event::Ping { serial } = event {
            shell.pong(serial);
        }
    }
}

impl Dispatch<xdg_surface::XdgSurface, usize> for Client {
    fn event(
        client: &mut Self,
        surface: &xdg_surface::XdgSurface,
        event: xdg_surface::Event,
        index: &usize,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_surface::Event::Configure { serial } = event {
            surface.ack_configure(serial);
            client.configured[*index] = true;
        }
    }
}

impl Dispatch<xdg_activation_token_v1::XdgActivationTokenV1, ()> for Client {
    fn event(
        client: &mut Self,
        provider: &xdg_activation_token_v1::XdgActivationTokenV1,
        event: xdg_activation_token_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_activation_token_v1::Event::Done { token } = event {
            assert!(client.token.replace(token).is_none());
            provider.destroy();
        }
    }
}

delegate_noop!(Client: ignore wl_compositor::WlCompositor);
delegate_noop!(Client: ignore wl_shm::WlShm);
delegate_noop!(Client: ignore wl_shm_pool::WlShmPool);
delegate_noop!(Client: ignore wl_buffer::WlBuffer);
delegate_noop!(Client: ignore wl_surface::WlSurface);
delegate_noop!(Client: ignore xdg_toplevel::XdgToplevel);
delegate_noop!(Client: ignore xdg_activation_v1::XdgActivationV1);

fn wait(
    queue: &mut EventQueue<Client>,
    client: &mut Client,
    label: &str,
    ready: impl Fn(&Client) -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        queue.roundtrip(client).expect("compositor round trip");
        if ready(client) {
            return;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {label}");
        thread::sleep(Duration::from_millis(20));
    }
}

fn map(queue: &mut EventQueue<Client>, client: &mut Client, index: usize) -> wl_surface::WlSurface {
    let handle = queue.handle();
    let surface = client
        .compositor
        .as_ref()
        .unwrap()
        .create_surface(&handle, ());
    let role = client
        .shell
        .as_ref()
        .unwrap()
        .get_xdg_surface(&surface, &handle, index);
    let toplevel = role.get_toplevel(&handle, ());
    toplevel.set_title(format!("GR8 activation replay {index}"));
    surface.commit();
    wait(queue, client, "initial configure", |client| {
        client.configured[index]
    });

    let size = 200;
    let stride = size * 4;
    let path = Path::new("/run/test").join(format!("activation-{}-{index}", std::process::id()));
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(&path)
        .unwrap();
    fs::remove_file(path).unwrap();
    file.set_len((size * stride) as u64).unwrap();
    let pool = client
        .shm
        .as_ref()
        .unwrap()
        .create_pool(file.as_fd(), size * stride, &handle, ());
    let buffer = pool.create_buffer(0, size, size, stride, wl_shm::Format::Xrgb8888, &handle, ());
    pool.destroy();
    surface.attach(Some(&buffer), 0, 0);
    surface.damage(0, 0, size, size);
    surface.commit();
    queue.roundtrip(client).expect("map toplevel");
    surface
}

fn token(
    queue: &mut EventQueue<Client>,
    client: &mut Client,
    issuer: &wl_surface::WlSurface,
    serial: u32,
) -> String {
    let provider = client
        .activation
        .as_ref()
        .unwrap()
        .get_activation_token(&queue.handle(), ());
    provider.set_surface(issuer);
    provider.set_serial(serial, client.seat.as_ref().unwrap());
    provider.set_app_id("org.gnome.GR8.ActivationReplay".into());
    provider.commit();
    wait(queue, client, "activation token", |client| {
        client.token.is_some()
    });
    client.token.take().unwrap()
}

fn start_virtual_keyboard() -> gio::DBusConnection {
    const DESKTOP: &str = "org.gnome.Mutter.RemoteDesktop";
    const SESSION: &str = "org.gnome.Mutter.RemoteDesktop.Session";
    let bus = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).unwrap();
    let call = |path, interface, method, parameters: Option<&Variant>| {
        bus.call_sync(
            Some(DESKTOP),
            path,
            interface,
            method,
            parameters,
            None,
            gio::DBusCallFlags::NONE,
            3_000,
            gio::Cancellable::NONE,
        )
        .unwrap_or_else(|error| panic!("private remote desktop {method}: {error}"))
    };
    let session = call(
        "/org/gnome/Mutter/RemoteDesktop",
        DESKTOP,
        "CreateSession",
        None,
    );
    let path = session.child_value(0);
    let path = path.str().expect("remote desktop object path");
    call(path, SESSION, "Start", None);
    // A standalone headless compositor has no physical keyboard. The first
    // key event instantiates a virtual one before either test window maps.
    for pressed in [true, false] {
        call(
            path,
            SESSION,
            "NotifyKeyboardKeycode",
            Some(&(30u32, pressed).to_variant()),
        );
    }
    bus
}

fn gtk_shell_launch() {
    use gtk::{gdk, prelude::*};

    gtk::init().expect("GTK initialization in disposable compositor");
    let display = gdk::Display::default().expect("Wayland GDK display");
    let context = display.app_launch_context();
    let info = gio::AppInfo::create_from_commandline(
        "/usr/bin/true",
        Some("GR8 GTK launch probe"),
        gio::AppInfoCreateFlags::SUPPORTS_STARTUP_NOTIFICATION,
    )
    .expect("launch metadata");
    let id = context
        .startup_notify_id(Some(&info), &[])
        .expect("GTK shell startup ID");
    #[allow(deprecated)]
    display.notify_startup_complete(&id);
    display.sync();
    println!("GTK shell launch and completion sent");
}

fn main() {
    assert_eq!(env::var("XDG_RUNTIME_DIR").as_deref(), Ok("/run/test"));
    assert_eq!(env::var("GSETTINGS_BACKEND").as_deref(), Ok("memory"));
    assert_eq!(env::var("HOME").as_deref(), Ok("/home/test"));
    for path in ["/run/user", "/dev/input", "/dev/dri"] {
        assert!(!Path::new(path).exists());
    }
    if env::var_os("GR8_GTK_SHELL_LAUNCH").is_some() {
        gtk_shell_launch();
        return;
    }
    let _keyboard_session = start_virtual_keyboard();
    let connection = Connection::connect_to_env().expect("private Wayland connection");
    let mut queue = connection.new_event_queue();
    let mut client = Client::default();
    connection.display().get_registry(&queue.handle(), ());
    wait(
        &mut queue,
        &mut client,
        "compositor, shell, activation and keyboard",
        |client| {
            client.compositor.is_some()
                && client.shm.is_some()
                && client.shell.is_some()
                && client.activation.is_some()
                && client.keyboard.is_some()
        },
    );
    let windows = [
        map(&mut queue, &mut client, 0),
        map(&mut queue, &mut client, 1),
    ];
    wait(&mut queue, &mut client, "keyboard focus", |client| {
        client.focus.is_some()
    });
    let (focused, serial) = client.focus.clone().unwrap();
    let issuer = windows
        .iter()
        .position(|window| window.id() == focused)
        .unwrap();
    let destination = &windows[1 - issuer];
    let issuer = &windows[issuer];
    let activation = client.activation.clone().unwrap();
    let consumed = token(&mut queue, &mut client, issuer, serial);

    // Use the token on the issuer so the serial remains eligible for a real
    // transfer. The compositor must reject reuse independently of serial checks.
    activation.activate(consumed.clone(), issuer);
    queue
        .roundtrip(&mut client)
        .expect("consume token on the issuer");
    assert_eq!(client.focus, Some((issuer.id(), serial)));
    let changes = client.focus_changes.len();
    activation.activate(consumed.clone(), destination);
    queue.roundtrip(&mut client).expect("replay token");

    let fresh = token(&mut queue, &mut client, issuer, serial);
    assert_ne!(fresh, consumed);
    assert_eq!(client.focus, Some((issuer.id(), serial)));
    assert_eq!(client.focus_changes.len(), changes);
    println!("activation replay: issuer retains keyboard focus");

    activation.activate(fresh, destination);
    wait(&mut queue, &mut client, "fresh token focus", |client| {
        client
            .focus
            .as_ref()
            .is_some_and(|(id, _)| id == &destination.id())
    });
    assert_eq!(
        client.focus_changes[changes..],
        [
            FocusChange::Leave(issuer.id()),
            FocusChange::Enter(destination.id())
        ]
    );
    println!("activation fresh: issuer leaves before destination enters");
}
