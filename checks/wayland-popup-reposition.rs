// SPDX-License-Identifier: GPL-2.0-or-later

//! Replay popup reposition requests and retain the causal client wire events.

use std::{env, fs, os::fd::AsFd, path::PathBuf};
use wayland_client::{
    Connection, Dispatch, DispatchError, EventQueue, QueueHandle,
    backend::WaylandError,
    delegate_noop,
    protocol::{wl_buffer, wl_compositor, wl_registry, wl_seat, wl_shm, wl_shm_pool, wl_surface},
};
use wayland_protocols::xdg::shell::client::{
    xdg_popup, xdg_positioner, xdg_surface, xdg_toplevel, xdg_wm_base,
};

#[derive(Clone, Copy)]
enum Role {
    Parent,
    Popup,
}

#[derive(Debug, PartialEq, Eq)]
enum PopupEvent {
    Repositioned(u32),
    Geometry(i32, i32, i32, i32),
    Configure,
    Acknowledge,
    Commit,
}

#[derive(Default)]
struct Client {
    compositor: Option<wl_compositor::WlCompositor>,
    shm: Option<wl_shm::WlShm>,
    shell: Option<xdg_wm_base::XdgWmBase>,
    seat: Option<wl_seat::WlSeat>,
    parent_ready: bool,
    popup_buffer_releases: usize,
    events: Vec<PopupEvent>,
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
            name,
            interface,
            version,
        } = event
        else {
            return;
        };
        match interface.as_str() {
            "wl_compositor" => client.compositor = Some(registry.bind(name, 1, queue, ())),
            "wl_shm" => client.shm = Some(registry.bind(name, 1, queue, ())),
            "wl_seat" => client.seat = Some(registry.bind(name, 1, queue, ())),
            "xdg_wm_base" => {
                assert!(
                    version >= 3,
                    "popup reposition requires xdg-shell version 3"
                );
                client.shell = Some(registry.bind(name, 3, queue, ()));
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

impl Dispatch<xdg_surface::XdgSurface, Role> for Client {
    fn event(
        client: &mut Self,
        surface: &xdg_surface::XdgSurface,
        event: xdg_surface::Event,
        role: &Role,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_surface::Event::Configure { serial } = event {
            if matches!(role, Role::Popup) {
                client.events.push(PopupEvent::Configure);
                surface.ack_configure(serial);
                client.events.push(PopupEvent::Acknowledge);
            } else {
                surface.ack_configure(serial);
                client.parent_ready = true;
            }
        }
    }
}

impl Dispatch<xdg_popup::XdgPopup, ()> for Client {
    fn event(
        client: &mut Self,
        _: &xdg_popup::XdgPopup,
        event: xdg_popup::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            xdg_popup::Event::Repositioned { token } => {
                client.events.push(PopupEvent::Repositioned(token));
            }
            xdg_popup::Event::Configure {
                x,
                y,
                width,
                height,
            } => {
                client
                    .events
                    .push(PopupEvent::Geometry(x, y, width, height));
            }
            xdg_popup::Event::PopupDone => panic!("the compositor dismissed the popup"),
            _ => {}
        }
    }
}

impl Dispatch<wl_buffer::WlBuffer, Role> for Client {
    fn event(
        client: &mut Self,
        _: &wl_buffer::WlBuffer,
        event: wl_buffer::Event,
        role: &Role,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if matches!(event, wl_buffer::Event::Release) && matches!(role, Role::Popup) {
            client.popup_buffer_releases += 1;
        }
    }
}

delegate_noop!(Client: ignore wl_compositor::WlCompositor);
delegate_noop!(Client: ignore wl_seat::WlSeat);
delegate_noop!(Client: ignore wl_shm::WlShm);
delegate_noop!(Client: ignore wl_shm_pool::WlShmPool);
delegate_noop!(Client: ignore wl_surface::WlSurface);
delegate_noop!(Client: ignore xdg_toplevel::XdgToplevel);
delegate_noop!(Client: ignore xdg_positioner::XdgPositioner);

fn dispatch_until(
    queue: &mut EventQueue<Client>,
    client: &mut Client,
    done: impl Fn(&Client) -> bool,
) {
    while !done(client) {
        queue
            .blocking_dispatch(client)
            .expect("dispatch Wayland events");
    }
}

fn positioner(
    shell: &xdg_wm_base::XdgWmBase,
    queue: &QueueHandle<Client>,
    x: i32,
    y: i32,
) -> xdg_positioner::XdgPositioner {
    let positioner = shell.create_positioner(queue, ());
    positioner.set_size(72, 56);
    positioner.set_anchor_rect(x, y, 1, 1);
    positioner.set_anchor(xdg_positioner::Anchor::TopLeft);
    positioner.set_gravity(xdg_positioner::Gravity::BottomRight);
    positioner
}

fn map_popup(
    queue: &mut EventQueue<Client>,
    client: &mut Client,
    parent: &xdg_surface::XdgSurface,
    buffer: &wl_buffer::WlBuffer,
) -> (
    wl_surface::WlSurface,
    xdg_surface::XdgSurface,
    xdg_popup::XdgPopup,
) {
    let handle = queue.handle();
    let shell = client.shell.as_ref().expect("xdg_wm_base");
    let surface = client
        .compositor
        .as_ref()
        .expect("wl_compositor")
        .create_surface(&handle, ());
    let xdg = shell.get_xdg_surface(&surface, &handle, Role::Popup);
    let initial = positioner(shell, &handle, 20, 25);
    let popup = xdg.get_popup(Some(parent), &initial, &handle, ());
    initial.destroy();
    client.events.clear();
    surface.commit();
    dispatch_until(queue, client, |client| {
        client.events.contains(&PopupEvent::Acknowledge)
    });
    assert_eq!(
        client.events,
        [
            PopupEvent::Geometry(20, 25, 72, 56),
            PopupEvent::Configure,
            PopupEvent::Acknowledge
        ]
    );
    surface.attach(Some(buffer), 0, 0);
    surface.commit();
    queue.roundtrip(client).expect("map popup");
    (surface, xdg, popup)
}

fn main() {
    let connection = Connection::connect_to_env().expect("connect to Mutter");
    let mut queue = connection.new_event_queue();
    let handle = queue.handle();
    let mut client = Client::default();
    connection.display().get_registry(&handle, ());
    queue.roundtrip(&mut client).expect("bind Wayland globals");
    let compositor = client.compositor.clone().expect("wl_compositor");
    let shell = client.shell.clone().expect("xdg_wm_base");
    let shm = client.shm.clone().expect("wl_shm");

    let path = PathBuf::from(env::var_os("XDG_RUNTIME_DIR").expect("sandbox runtime directory"))
        .join(format!("popup-reposition-{}", std::process::id()));
    let file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(&path)
        .expect("create shared pixels");
    fs::remove_file(path).expect("unlink shared pixels");
    let parent_pixels = 360 * 280 * 4;
    let pool_size = parent_pixels + 72 * 56 * 4;
    file.set_len(pool_size as u64).expect("size shared pixels");
    let pool = shm.create_pool(file.as_fd(), pool_size, &handle, ());
    let parent_buffer = pool.create_buffer(
        0,
        360,
        280,
        360 * 4,
        wl_shm::Format::Xrgb8888,
        &handle,
        Role::Parent,
    );
    let popup_buffer = pool.create_buffer(
        parent_pixels,
        72,
        56,
        72 * 4,
        wl_shm::Format::Xrgb8888,
        &handle,
        Role::Popup,
    );
    pool.destroy();

    let parent = compositor.create_surface(&handle, ());
    let parent_xdg = shell.get_xdg_surface(&parent, &handle, Role::Parent);
    let toplevel = parent_xdg.get_toplevel(&handle, ());
    toplevel.set_title("GR8 popup reposition parent".into());
    parent.commit();
    dispatch_until(&mut queue, &mut client, |client| client.parent_ready);
    parent.attach(Some(&parent_buffer), 0, 0);
    parent.commit();
    queue.roundtrip(&mut client).expect("map parent");

    let (popup_surface, popup_xdg, popup) =
        map_popup(&mut queue, &mut client, &parent_xdg, &popup_buffer);

    for (token, x, y) in [(0, 52, 48), (u32::MAX, 80, 68), (u32::MAX, 115, 82)] {
        client.events.clear();
        let next = positioner(&shell, &handle, x, y);
        popup.reposition(&next, token);
        next.destroy();
        dispatch_until(&mut queue, &mut client, |client| {
            client.events.contains(&PopupEvent::Acknowledge)
        });
        assert_eq!(
            client.events,
            [
                PopupEvent::Repositioned(token),
                PopupEvent::Geometry(x, y, 72, 56),
                PopupEvent::Configure,
                PopupEvent::Acknowledge
            ]
        );
        popup_surface.commit();
        client.events.push(PopupEvent::Commit);
        println!("{token}: {:?}", client.events);
        queue
            .roundtrip(&mut client)
            .expect("commit popup configure");
    }
    client.events.clear();
    for (token, x, y) in [(7, 45, 50), (8, 82, 71)] {
        let next = positioner(&shell, &handle, x, y);
        popup.reposition(&next, token);
        next.destroy();
    }
    dispatch_until(&mut queue, &mut client, |client| {
        client
            .events
            .iter()
            .filter(|event| **event == PopupEvent::Acknowledge)
            .count()
            >= 2
    });
    assert_eq!(
        client.events,
        [
            PopupEvent::Repositioned(7),
            PopupEvent::Geometry(45, 50, 72, 56),
            PopupEvent::Configure,
            PopupEvent::Acknowledge,
            PopupEvent::Repositioned(8),
            PopupEvent::Geometry(82, 71, 72, 56),
            PopupEvent::Configure,
            PopupEvent::Acknowledge,
        ]
    );
    popup_surface.commit();
    client.events.push(PopupEvent::Commit);
    println!("burst: {:?}", client.events);
    queue
        .roundtrip(&mut client)
        .expect("commit configure burst");

    let closing = positioner(&shell, &handle, 99, 50);
    popup.reposition(&closing, 9);
    closing.destroy();
    popup.destroy();
    popup_xdg.destroy();
    popup_surface.destroy();
    queue.roundtrip(&mut client).expect("release popup");

    let (dismissed, _, dismissed_popup) =
        map_popup(&mut queue, &mut client, &parent_xdg, &popup_buffer);
    client.events.clear();
    dismissed.attach(None, 0, 0);
    dismissed.commit();
    queue
        .roundtrip(&mut client)
        .expect("dismiss popup with a null buffer");
    assert!(client.events.is_empty());
    let before_ignored = client.popup_buffer_releases;
    dismissed.attach(Some(&popup_buffer), 0, 0);
    dismissed.commit();
    queue
        .roundtrip(&mut client)
        .expect("ignore later buffer commits for the unmapped popup");
    assert!(client.events.is_empty());
    assert_eq!(client.popup_buffer_releases, before_ignored + 1);
    println!("dismissal: null buffer unmaps popup, later buffer released");

    dismissed_popup.grab(client.seat.as_ref().expect("wl_seat"), 0);
    let Err(DispatchError::Backend(WaylandError::Protocol(error))) = queue.roundtrip(&mut client)
    else {
        panic!("the compositor should reject a late popup grab");
    };
    assert_eq!(error.code, xdg_popup::Error::InvalidGrab as u32);
    assert_eq!(error.message, "tried to grab after popup was mapped");
    println!("grab: {}", error.message);
}
