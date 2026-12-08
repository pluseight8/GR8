// SPDX-License-Identifier: GPL-2.0-or-later

use std::{
    env,
    fs::{self, OpenOptions},
    io::{self, Write},
    os::{fd::AsFd, unix::fs::OpenOptionsExt},
    path::Path,
    process::{self, Command},
    thread,
    time::{Duration, Instant},
};

use wayland_client::{
    Connection, Dispatch, DispatchError, EventQueue, QueueHandle,
    backend::WaylandError,
    delegate_noop,
    protocol::{
        wl_buffer, wl_callback, wl_compositor, wl_keyboard, wl_output, wl_registry, wl_seat,
        wl_shm, wl_shm_pool, wl_subcompositor, wl_subsurface, wl_surface,
    },
};
use wayland_protocols::{
    wp::commit_timing::v1::client::{wp_commit_timer_v1, wp_commit_timing_manager_v1},
    wp::fifo::v1::client::{wp_fifo_manager_v1, wp_fifo_v1},
    wp::presentation_time::client::{wp_presentation, wp_presentation_feedback},
    xdg::shell::client::{xdg_surface, xdg_toplevel, xdg_wm_base},
};

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

#[derive(Clone, Debug, Default)]
struct Layout {
    width: i32,
    height: i32,
    states: Vec<u32>,
}

impl Layout {
    fn contains(&self, state: xdg_toplevel::State) -> bool {
        self.states.contains(&(state as u32))
    }

    fn size(&self) -> (i32, i32) {
        (self.width, self.height)
    }
}

#[derive(Clone, Debug)]
struct Configure {
    layout: Layout,
    serial: u32,
    ordinal: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Presented {
    seconds: u64,
    nanoseconds: u32,
    sequence: u64,
    refresh: u32,
    kind: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SubsurfaceEvent {
    Release(u8),
    Frame(u8),
}

#[derive(Default)]
struct Client {
    compositor: Option<wl_compositor::WlCompositor>,
    subcompositor: Option<wl_subcompositor::WlSubcompositor>,
    shm: Option<wl_shm::WlShm>,
    shell: Option<xdg_wm_base::XdgWmBase>,
    outputs: Vec<(String, wl_output::WlOutput)>,
    staged_layout: Layout,
    received: usize,
    pending: Vec<Configure>,
    close_requested: bool,
    ping_serials: Option<Vec<u32>>,
    focus_label: Option<&'static str>,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    keyboard_focused: bool,
    observe_presentation: bool,
    fifo_manager: Option<wp_fifo_manager_v1::WpFifoManagerV1>,
    timing_manager: Option<wp_commit_timing_manager_v1::WpCommitTimingManagerV1>,
    presentation: Option<[wp_presentation::WpPresentation; 2]>,
    presented: [Option<Presented>; 4],
    synced_outputs: [u32; 4],
    discarded_pending_feedback: Vec<usize>,
    subsurface_events: Vec<SubsurfaceEvent>,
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
        if let wl_registry::Event::Global {
            name,
            interface,
            version,
        } = event
        {
            match interface.as_str() {
                "wl_compositor" => client.compositor = Some(registry.bind(name, 1, queue, ())),
                "wl_subcompositor" if client.observe_presentation => {
                    client.subcompositor = Some(registry.bind(name, 1, queue, ()));
                }
                "wl_shm" => client.shm = Some(registry.bind(name, 1, queue, ())),
                "wl_output" if version >= 4 => {
                    registry.bind::<wl_output::WlOutput, _, _>(name, 4, queue, ());
                }
                "wl_seat" if client.focus_label.is_some() => {
                    registry.bind::<wl_seat::WlSeat, _, _>(name, 1, queue, ());
                }
                "xdg_wm_base" => {
                    client.shell = Some(registry.bind(name, version.min(6), queue, ()))
                }
                "wp_fifo_manager_v1" if client.observe_presentation => {
                    client.fifo_manager = Some(registry.bind(name, 1, queue, ()));
                }
                "wp_commit_timing_manager_v1" if client.observe_presentation => {
                    client.timing_manager = Some(registry.bind(name, 1, queue, ()));
                }
                "wp_presentation" if client.observe_presentation && version >= 2 => {
                    client.presentation = Some([
                        registry.bind(name, 1, queue, ()),
                        registry.bind(name, 2, queue, ()),
                    ]);
                }
                _ => {}
            }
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
            capabilities: wayland_client::WEnum::Value(capabilities),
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
            wl_keyboard::Event::Enter { .. } => client.keyboard_focused = true,
            wl_keyboard::Event::Leave { .. } => client.keyboard_focused = false,
            _ => {}
        }
    }
}

impl Dispatch<wl_output::WlOutput, ()> for Client {
    fn event(
        client: &mut Self,
        output: &wl_output::WlOutput,
        event: wl_output::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_output::Event::Name { name } = event {
            client.outputs.push((name, output.clone()));
        }
    }
}

impl Dispatch<xdg_wm_base::XdgWmBase, ()> for Client {
    fn event(
        client: &mut Self,
        shell: &xdg_wm_base::XdgWmBase,
        event: xdg_wm_base::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_wm_base::Event::Ping { serial } = event {
            if let Some(serials) = &mut client.ping_serials {
                serials.push(serial);
                match serials.len() {
                    1 | 3 => shell.pong(serial),
                    2 | 4 => {}
                    _ => panic!("duplicate ping reached the Wayland client"),
                }
            } else {
                shell.pong(serial);
            }
        }
    }
}

impl Dispatch<xdg_toplevel::XdgToplevel, ()> for Client {
    fn event(
        client: &mut Self,
        _: &xdg_toplevel::XdgToplevel,
        event: xdg_toplevel::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if matches!(event, xdg_toplevel::Event::Close) {
            client.close_requested = true;
        }
        if let xdg_toplevel::Event::Configure {
            width,
            height,
            states,
        } = event
        {
            let (states, remainder) = states.as_chunks::<4>();
            assert!(remainder.is_empty(), "invalid xdg_toplevel state array");
            let mut states: Vec<_> = states.iter().copied().map(u32::from_ne_bytes).collect();
            states.sort_unstable();
            client.staged_layout = Layout {
                width,
                height,
                states,
            };
        }
    }
}

impl Dispatch<xdg_surface::XdgSurface, ()> for Client {
    fn event(
        client: &mut Self,
        _: &xdg_surface::XdgSurface,
        event: xdg_surface::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_surface::Event::Configure { serial } = event {
            client.received += 1;
            let configure = Configure {
                layout: client.staged_layout.clone(),
                serial,
                ordinal: client.received,
            };
            println!(
                "protocol configure {} {}x{} states={:?}",
                configure.ordinal,
                configure.layout.width,
                configure.layout.height,
                configure.layout.states,
            );
            client.pending.push(configure);
        }
    }
}

impl Dispatch<wp_presentation_feedback::WpPresentationFeedback, usize> for Client {
    fn event(
        client: &mut Self,
        _: &wp_presentation_feedback::WpPresentationFeedback,
        event: wp_presentation_feedback::Event,
        &slot: &usize,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if slot >= client.presented.len() {
            assert!(matches!(event, wp_presentation_feedback::Event::Discarded));
            client.discarded_pending_feedback.push(slot);
            return;
        }
        assert!(client.presented[slot].is_none());
        match event {
            wp_presentation_feedback::Event::SyncOutput { .. } => client.synced_outputs[slot] += 1,
            wp_presentation_feedback::Event::Presented {
                tv_sec_hi,
                tv_sec_lo,
                tv_nsec,
                refresh,
                seq_hi,
                seq_lo,
                flags,
            } => {
                let kind = match flags {
                    wayland_client::WEnum::Value(flags) => flags.bits(),
                    wayland_client::WEnum::Unknown(flags) => flags,
                };
                client.presented[slot] = Some(Presented {
                    seconds: u64::from(tv_sec_hi) << 32 | u64::from(tv_sec_lo),
                    nanoseconds: tv_nsec,
                    sequence: u64::from(seq_hi) << 32 | u64::from(seq_lo),
                    refresh,
                    kind,
                });
            }
            wp_presentation_feedback::Event::Discarded => panic!("visible frame was discarded"),
            _ => {}
        }
    }
}

impl Dispatch<wl_buffer::WlBuffer, u8> for Client {
    fn event(
        client: &mut Self,
        _: &wl_buffer::WlBuffer,
        event: wl_buffer::Event,
        &id: &u8,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if matches!(event, wl_buffer::Event::Release) {
            client.subsurface_events.push(SubsurfaceEvent::Release(id));
        }
    }
}

impl Dispatch<wl_callback::WlCallback, u8> for Client {
    fn event(
        client: &mut Self,
        _: &wl_callback::WlCallback,
        event: wl_callback::Event,
        &id: &u8,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if matches!(event, wl_callback::Event::Done { .. }) {
            client.subsurface_events.push(SubsurfaceEvent::Frame(id));
        }
    }
}

delegate_noop!(Client: ignore wl_compositor::WlCompositor);
delegate_noop!(Client: ignore wl_subcompositor::WlSubcompositor);
delegate_noop!(Client: ignore wl_subsurface::WlSubsurface);
delegate_noop!(Client: ignore wl_surface::WlSurface);
delegate_noop!(Client: ignore wl_shm::WlShm);
delegate_noop!(Client: ignore wl_shm_pool::WlShmPool);
delegate_noop!(Client: ignore wl_buffer::WlBuffer);
delegate_noop!(Client: ignore wp_fifo_manager_v1::WpFifoManagerV1);
delegate_noop!(Client: ignore wp_fifo_v1::WpFifoV1);
delegate_noop!(Client: ignore wp_commit_timing_manager_v1::WpCommitTimingManagerV1);
delegate_noop!(Client: ignore wp_commit_timer_v1::WpCommitTimerV1);
delegate_noop!(Client: ignore wp_presentation::WpPresentation);

fn wait_for_configure(
    queue: &mut EventQueue<Client>,
    client: &mut Client,
    after: usize,
    description: &str,
    matches: impl Fn(&Layout) -> bool,
) -> TestResult<Configure> {
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        queue.roundtrip(client)?;
        if let Some(configure) = client
            .pending
            .iter()
            .rev()
            .find(|configure| configure.ordinal > after && matches(&configure.layout))
        {
            return Ok(configure.clone());
        }
        if Instant::now() >= deadline {
            return Err(format!("missing {description} configure after event {after}").into());
        }
        thread::sleep(Duration::from_millis(10));
    }
}

struct Window {
    surface: wl_surface::WlSurface,
    xdg: xdg_surface::XdgSurface,
    toplevel: xdg_toplevel::XdgToplevel,
    buffers: Vec<wl_buffer::WlBuffer>,
}

fn create_shm_buffer<D: Send + Sync + 'static>(
    client: &Client,
    handle: &QueueHandle<Client>,
    width: i32,
    height: i32,
    data: D,
) -> TestResult<wl_buffer::WlBuffer>
where
    Client: Dispatch<wl_buffer::WlBuffer, D>,
{
    let size = width * height * 4;
    let path = "/run/test/gr8-config-trace.buffer";
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?;
    fs::remove_file(path)?;
    file.set_len(size.try_into()?)?;
    let pool =
        client
            .shm
            .as_ref()
            .ok_or("missing wl_shm")?
            .create_pool(file.as_fd(), size, handle, ());
    let buffer = pool.create_buffer(
        0,
        width,
        height,
        width * 4,
        wl_shm::Format::Xrgb8888,
        handle,
        data,
    );
    pool.destroy();
    Ok(buffer)
}

impl Window {
    fn destroy(self) {
        self.toplevel.destroy();
        self.xdg.destroy();
        self.surface.destroy();
        for buffer in self.buffers {
            buffer.destroy();
        }
    }

    fn present(
        &mut self,
        client: &mut Client,
        queue: &mut EventQueue<Client>,
        configure: &Configure,
    ) -> TestResult {
        let (width, height) = match configure.layout.size() {
            (0, 0) => (420, 280),
            size => size,
        };
        self.commit_size(client, queue, width, height, Some(configure))
    }

    fn commit_size(
        &mut self,
        client: &mut Client,
        queue: &mut EventQueue<Client>,
        width: i32,
        height: i32,
        configure: Option<&Configure>,
    ) -> TestResult {
        self.submit_size(client, queue, width, height, configure)?;
        queue.roundtrip(client)?;
        Ok(())
    }

    fn submit_size(
        &mut self,
        client: &mut Client,
        queue: &EventQueue<Client>,
        width: i32,
        height: i32,
        configure: Option<&Configure>,
    ) -> TestResult {
        let buffer = create_shm_buffer(client, &queue.handle(), width, height, ())?;

        if let Some(configure) = configure {
            let pending = client
                .pending
                .iter()
                .position(|event| {
                    event.serial == configure.serial && event.ordinal == configure.ordinal
                })
                .ok_or("commit requires a pending configure for this surface")?;
            println!("protocol ack {}", configure.ordinal);
            self.xdg.ack_configure(configure.serial);
            client.pending.drain(..=pending);
        }
        self.xdg.set_window_geometry(0, 0, width, height);
        self.surface.attach(Some(&buffer), 0, 0);
        self.surface.damage(0, 0, width, height);
        if let Some(configure) = configure {
            println!("protocol commit {} {width}x{height}", configure.ordinal);
        } else {
            println!("protocol commit client {width}x{height}");
        }
        self.surface.commit();
        self.buffers.push(buffer);
        Ok(())
    }
}

fn display_layout(portrait_scale: Option<&str>) -> TestResult {
    let mut command = Command::new("gdctl");
    command.args([
        "set",
        "--layout-mode",
        "logical",
        "--logical-monitor",
        "--monitor",
        "Meta-0",
        "--primary",
        "--x",
        "0",
        "--y",
        "0",
    ]);
    if let Some(scale) = portrait_scale {
        command.args([
            "--logical-monitor",
            "--monitor",
            "Meta-1",
            "--scale",
            scale,
            "--transform",
            "90",
            "--x",
            "1440",
            "--y",
            "200",
        ]);
    }
    let status = command.status()?;
    if !status.success() {
        return Err(format!("gdctl layout failed with {status}").into());
    }
    Ok(())
}

fn initial_integer_scale(mode: &str) -> Option<&'static str> {
    match mode {
        "external-scale-up" | "external-scale-newer-up" => Some("1"),
        "external-scale-down" | "external-scale-remove" | "external-scale-newer-down" => Some("2"),
        _ => None,
    }
}

fn integer_display_layout(scale: &str) -> TestResult {
    let status = Command::new("gdctl")
        .args([
            "set",
            "--layout-mode",
            "physical",
            "--logical-monitor",
            "--monitor",
            "Meta-0",
            "--primary",
            "--scale",
            scale,
            "--x",
            "0",
            "--y",
            "0",
            "--logical-monitor",
            "--monitor",
            "Meta-1",
            "--scale",
            "1",
            "--x",
            "1920",
            "--y",
            "0",
        ])
        .status()?;
    if !status.success() {
        return Err(format!("setting physical layout with primary scale {scale}: {status}").into());
    }
    Ok(())
}

fn request(client: &Client, description: &str) -> usize {
    println!("protocol request {description}");
    client.received
}

fn check_sandbox() -> TestResult {
    if env::var("XDG_RUNTIME_DIR").as_deref() != Ok("/run/test")
        || env::var("HOME").as_deref() != Ok("/home/test")
        || env::var("GSETTINGS_BACKEND").as_deref() != Ok("memory")
        || env::var("WAYLAND_DISPLAY").as_deref() != Ok("wayland-0")
        || ["/run/user", "/dev/input", "/dev/dri"]
            .into_iter()
            .any(|path| Path::new(path).exists())
    {
        return Err("wayland-config-trace requires the disposable compositor sandbox".into());
    }
    Ok(())
}

fn geometry_complete() -> TestResult<bool> {
    match fs::read_to_string("/run/test/gr8-geometry-complete") {
        Ok(result) if result == "ok" => Ok(true),
        Ok(result) => Err(result.into()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error.into()),
    }
}

const FIRST_CLIENT_RESIZE: (i32, i32) = (510, 362);
const NEXT_CLIENT_RESIZE: (i32, i32) = (502, 348);

fn submit_overlapping_scale_commits(
    window: &mut Window,
    client: &mut Client,
    queue: &mut EventQueue<Client>,
    deadline: Instant,
) -> TestResult {
    let (width, height) = FIRST_CLIENT_RESIZE;
    window.submit_size(client, queue, width, height, None)?;
    queue.flush()?;
    // A roundtrip here would wait for the callback whose progress this
    // client is meant to test. The observer publishes a marker once the
    // scale has changed while the first commit is still being handled.
    while !Path::new("/run/test/gr8-scale-send-next-commit").exists() {
        if geometry_complete()? || Instant::now() >= deadline {
            return Err("observer did not request the second buffer commit".into());
        }
        thread::sleep(Duration::from_millis(1));
    }
    let (width, height) = NEXT_CLIENT_RESIZE;
    window.submit_size(client, queue, width, height, None)?;
    queue.flush()?;
    println!("protocol second buffer flushed during scale callback");
    fs::write("/run/test/gr8-scale-next-commit-flushed", [])?;
    queue.roundtrip(client)?;
    Ok(())
}

fn run_geometry_probe(
    mode: &str,
    mut window: Window,
    client: &mut Client,
    queue: &mut EventQueue<Client>,
) -> TestResult {
    let expect_destroy = match mode {
        "destroy" | "monitor-destroy" => true,
        "compare"
        | "nested"
        | "resize-nested"
        | "monitor"
        | "external"
        | "external-protocol"
        | "external-scale-up"
        | "external-scale-down"
        | "external-scale-remove"
        | "external-scale-newer-up"
        | "external-scale-newer-down"
        | "external-workspace-round-trip"
        | "external-workspace-replace"
        | "external-workspace-membership"
        | "external-strut" => false,
        _ => return Err(format!("unknown geometry probe mode {mode}").into()),
    };
    fs::write("/run/test/gr8-geometry-ready", [])?;
    let deadline = Instant::now() + Duration::from_secs(8);
    let changes_scale = initial_integer_scale(mode).is_some();
    let next_buffer = matches!(
        mode,
        "external-scale-newer-up" | "external-scale-newer-down"
    );
    let mut resize_pending = mode == "external-protocol" || changes_scale;
    let mut resize_sent = false;
    loop {
        queue.roundtrip(client)?;
        if client.close_requested {
            if !expect_destroy {
                return Err("unexpected close request in geometry probe".into());
            }
            println!("geometry client destroys window");
            window.destroy();
            queue.roundtrip(client)?;
            while !geometry_complete()? {
                if Instant::now() >= deadline {
                    return Err("move/resize did not complete after unmanaging".into());
                }
                thread::sleep(Duration::from_millis(10));
            }
            return Ok(());
        }
        if let Some(configure) = client.pending.last().cloned() {
            if changes_scale && resize_sent {
                if Path::new("/run/test/gr8-scale-frame-ready").exists() {
                    // This is a floating window. Keep the latest logical
                    // buffer size while acknowledging the monitor configure.
                    let (width, height) = if next_buffer {
                        NEXT_CLIENT_RESIZE
                    } else {
                        FIRST_CLIENT_RESIZE
                    };
                    window.commit_size(client, queue, width, height, Some(&configure))?;
                    fs::write("/run/test/gr8-scale-client-acked", [])?;
                }
            } else {
                window.present(client, queue, &configure)?;
            }
        }
        if resize_pending && Path::new("/run/test/gr8-external-armed").exists() {
            if next_buffer {
                submit_overlapping_scale_commits(&mut window, client, queue, deadline)?;
            } else {
                let (width, height) = FIRST_CLIENT_RESIZE;
                window.commit_size(client, queue, width, height, None)?;
            }
            resize_pending = false;
            resize_sent = true;
        }
        if geometry_complete()? {
            if expect_destroy {
                return Err("geometry destruction case did not request client close".into());
            }
            window.destroy();
            queue.roundtrip(client)?;
            return Ok(());
        }
        if Instant::now() >= deadline {
            if changes_scale && Path::new("/run/test/gr8-scale-frame-ready").exists() {
                return Err("monitor scale changed without a completed follow-up configure".into());
            }
            return Err("missing geometry test result".into());
        }
        thread::sleep(Duration::from_millis(10));
    }
}

fn create_window(client: &Client, handle: &QueueHandle<Client>, title: &str) -> TestResult<Window> {
    let surface = client
        .compositor
        .as_ref()
        .ok_or("missing wl_compositor")?
        .create_surface(handle, ());
    let xdg = client
        .shell
        .as_ref()
        .ok_or("missing xdg_wm_base")?
        .get_xdg_surface(&surface, handle, ());
    let toplevel = xdg.get_toplevel(handle, ());
    toplevel.set_title(title.into());
    if env::var("GR8_FOCUS_TRACE").as_deref() == Ok("first-show") {
        toplevel.set_app_id("org.gnome.GR8.MetadataProbe".into());
    }
    Ok(Window {
        surface,
        xdg,
        toplevel,
        buffers: Vec::new(),
    })
}

fn run_focus_probe() -> TestResult {
    let mut windows = Vec::new();
    let labels: &[&str] = if env::var("GR8_FOCUS_TRACE").as_deref() == Ok("window-registry-mixed") {
        &["A", "C"]
    } else {
        &["A", "B", "C"]
    };
    for &label in labels {
        let connection = Connection::connect_to_env()?;
        let mut queue = connection.new_event_queue();
        let handle = queue.handle();
        let mut client = Client {
            focus_label: Some(label),
            ..Client::default()
        };
        connection.display().get_registry(&handle, ());
        queue.roundtrip(&mut client)?;
        let mut window = create_window(&client, &handle, &format!("GR8 Focus {label}"))?;
        window.surface.commit();
        let initial = wait_for_configure(&mut queue, &mut client, 0, "initial", |_| true)?;
        window.present(&mut client, &mut queue, &initial)?;
        wait_for_configure(
            &mut queue,
            &mut client,
            initial.ordinal,
            "activation",
            |layout| layout.contains(xdg_toplevel::State::Activated),
        )?;
        windows.push((client, queue, Some(window)));
    }
    fs::write("/run/test/gr8-focus-ready", [])?;
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        for (client, queue, window) in &mut windows {
            queue.roundtrip(client)?;
            if client.close_requested {
                if let Some(window) = window.take() {
                    window.destroy();
                    queue.flush()?;
                }
            } else if let Some(window) = window
                && let Some(configure) = client.pending.last().cloned()
            {
                window.present(client, queue, &configure)?;
            }
        }
        if Path::new("/run/test/gr8-focus-finished").exists() {
            for (client, queue, window) in &mut windows {
                queue.roundtrip(client)?;
                println!(
                    "focus seat {} {}",
                    client.focus_label.unwrap(),
                    window.is_some() && client.keyboard_focused
                );
            }
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err("missing focus probe result".into());
        }
        thread::sleep(Duration::from_millis(10));
    }
}

fn run_ping_probe() -> TestResult {
    let connection = Connection::connect_to_env()?;
    let mut queue = connection.new_event_queue();
    let handle = queue.handle();
    let mut client = Client {
        ping_serials: Some(Vec::new()),
        ..Client::default()
    };
    connection.display().get_registry(&handle, ());
    queue.roundtrip(&mut client)?;
    let mut window = create_window(&client, &handle, "GR8 Ping Probe")?;
    window.surface.commit();
    let initial = wait_for_configure(&mut queue, &mut client, 0, "ping probe window", |_| true)?;
    window.present(&mut client, &mut queue, &initial)?;
    fs::write("/run/test/gr8-ping-ready", [])?;

    let mut window = Some(window);
    let deadline = Instant::now() + Duration::from_secs(8);
    while !Path::new("/run/test/gr8-ping-finished").exists() {
        queue.roundtrip(&mut client)?;
        let serials = client.ping_serials.as_ref().unwrap();
        if serials.len() == 4
            && let Some(window) = window.take()
        {
            assert_ne!(serials[0], 0);
            assert_eq!(serials[0], serials[1]);
            assert_eq!(serials[2], serials[0].wrapping_add(2));
            assert_eq!(serials[3], serials[0].wrapping_add(3));
            window.destroy();
            queue.flush()?;
        }
        assert!(
            Instant::now() < deadline,
            "missing Wayland liveness results"
        );
        thread::sleep(Duration::from_millis(10));
    }
    assert!(window.is_none());
    println!("ping wire: immediate reply, timeout, recovery, pending close");
    Ok(())
}

fn create_timing_redraw() -> TestResult<(Window, EventQueue<Client>, Client)> {
    let connection = Connection::connect_to_env()?;
    let mut queue = connection.new_event_queue();
    let handle = queue.handle();
    let mut client = Client::default();
    connection.display().get_registry(&handle, ());
    queue.roundtrip(&mut client)?;
    let mut window = create_window(&client, &handle, "GR8 Timing Redraw")?;
    window.surface.commit();
    let configure = wait_for_configure(&mut queue, &mut client, 0, "redraw window", |_| true)?;
    window.commit_size(&mut client, &mut queue, 100, 80, Some(&configure))?;
    Ok((window, queue, client))
}

fn set_commit_timestamp(timer: &wp_commit_timer_v1::WpCommitTimerV1, micros: u64) -> (u64, u32) {
    let seconds = micros / 1_000_000;
    let nanoseconds = (micros % 1_000_000) as u32 * 1_000;
    timer.set_timestamp((seconds >> 32) as u32, seconds as u32, nanoseconds);
    (seconds, nanoseconds)
}

fn assert_presentation_deadline(frame: Presented, timestamp: (u64, u32)) {
    assert!(
        (frame.seconds, frame.nanoseconds) >= timestamp,
        "frame occurred before the requested commit timestamp",
    );
}

fn run_presentation_probe() -> TestResult {
    let connection = Connection::connect_to_env()?;
    let mut queue = connection.new_event_queue();
    let handle = queue.handle();
    let mut client = Client {
        observe_presentation: true,
        ..Client::default()
    };
    connection.display().get_registry(&handle, ());
    queue.roundtrip(&mut client)?;
    queue.roundtrip(&mut client)?;
    let presentation = client
        .presentation
        .clone()
        .ok_or("missing wp_presentation v2")?;
    let mut window = create_window(&client, &handle, "GR8 Presentation Probe")?;
    let fifo = client
        .fifo_manager
        .as_ref()
        .ok_or("missing wp_fifo_manager_v1")?
        .get_fifo(&window.surface, &handle, ());
    let timer = client
        .timing_manager
        .as_ref()
        .ok_or("missing wp_commit_timing_manager_v1")?
        .get_timer(&window.surface, &handle, ());
    window.surface.commit();
    let configure = wait_for_configure(&mut queue, &mut client, 0, "initial", |_| true)?;

    let mut redraw = None;
    for (frame, initial) in [Some(&configure), None].into_iter().enumerate() {
        let target = if frame == 0 {
            fifo.set_barrier();
            None
        } else {
            if env::var_os("GR8_PRESENTATION_TIMING_FALLBACK").is_none() {
                redraw = Some(create_timing_redraw()?);
            }
            fifo.wait_barrier();
            let target_us = u64::try_from(gtk::glib::monotonic_time())? + 350_000;
            Some((target_us, set_commit_timestamp(&timer, target_us)))
        };
        let slot = 2 * frame;
        let _v1 = presentation[0].feedback(&window.surface, &handle, slot);
        let _v2 = presentation[1].feedback(&window.surface, &handle, slot + 1);
        window.submit_size(&mut client, &queue, 320, 240, initial)?;

        let deadline = Instant::now() + Duration::from_secs(3);
        let mut requested_redraw = false;
        loop {
            queue.roundtrip(&mut client)?;
            if let (Some(v1), Some(v2)) = (client.presented[slot], client.presented[slot + 1]) {
                assert_eq!(v1, v2);
                assert_eq!(&client.synced_outputs[slot..slot + 2], &[1, 1]);
                assert!(v1.nanoseconds < 1_000_000_000 && (v1.seconds != 0 || v1.nanoseconds != 0));
                assert!(v1.refresh > 0);
                assert_ne!(
                    v1.kind & wp_presentation_feedback::Kind::HwCompletion.bits(),
                    0
                );
                if frame > 0 {
                    assert!(v1.sequence >= client.presented[0].unwrap().sequence);
                }
                if let Some((_, timestamp)) = target {
                    assert_presentation_deadline(v1, timestamp);
                }
                println!(
                    "presentation frame {} versions 1/2 sync-output and feedback matched",
                    frame + 1
                );
                break;
            }
            if let Some((target_us, _)) = target
                && !requested_redraw
                && u64::try_from(gtk::glib::monotonic_time())? >= target_us
                && let Some((window, queue, client)) = redraw.as_mut()
            {
                // Mutter 51.1 applies expired constraints before a stage update.
                // A separate surface supplies damage without touching this commit.
                window.commit_size(client, queue, 100, 80, None)?;
                requested_redraw = true;
            }
            if Instant::now() >= deadline {
                return Err(
                    format!("missing presentation feedback for frame {}", frame + 1).into(),
                );
            }
            thread::sleep(Duration::from_millis(10));
        }
    }
    if let Some((redraw, mut redraw_queue, mut redraw_client)) = redraw {
        redraw.destroy();
        redraw_queue.roundtrip(&mut redraw_client)?;
    }
    timer.destroy();
    fifo.destroy();

    // These requests have no commit to carry them into the presentation queue.
    let _v1 = presentation[0].feedback(&window.surface, &handle, 4);
    let _v2 = presentation[1].feedback(&window.surface, &handle, 5);
    window.destroy();
    queue.roundtrip(&mut client)?;
    assert_eq!(client.discarded_pending_feedback, [5, 4]);
    println!("presentation pending feedback discarded newest first on surface destruction");
    Ok(())
}

fn wait_for_subsurface_commit(
    queue: &mut EventQueue<Client>,
    client: &mut Client,
    expected: &[SubsurfaceEvent],
    feedback_slot: usize,
) -> TestResult<Presented> {
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        queue.roundtrip(client)?;
        assert!(
            expected.starts_with(&client.subsurface_events),
            "unexpected release or frame order: {:?}",
            client.subsurface_events,
        );
        if client.subsurface_events == expected
            && let Some(presented) = client.presented[feedback_slot]
        {
            assert_eq!(client.synced_outputs[feedback_slot], 1);
            return Ok(presented);
        }
        if Instant::now() >= deadline {
            return Err(format!(
                "incomplete subsurface commit: {:?}, presentation {}",
                client.subsurface_events,
                client.presented[feedback_slot].is_some(),
            )
            .into());
        }
        thread::sleep(Duration::from_millis(10));
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SubsurfaceTiming {
    Unconstrained,
    Reference,
    Maintained,
}

fn run_subsurface_cache_probe(timing: SubsurfaceTiming) -> TestResult {
    use SubsurfaceEvent::{Frame, Release};

    let connection = Connection::connect_to_env()?;
    let mut queue = connection.new_event_queue();
    let handle = queue.handle();
    let mut client = Client {
        observe_presentation: true,
        ..Client::default()
    };
    connection.display().get_registry(&handle, ());
    queue.roundtrip(&mut client)?;
    let presentation = client
        .presentation
        .as_ref()
        .ok_or("missing wp_presentation v2")?[1]
        .clone();
    let mut parent = create_window(&client, &handle, "GR8 Synchronized Subsurface")?;
    parent.surface.commit();
    let configure = wait_for_configure(&mut queue, &mut client, 0, "subsurface parent", |_| true)?;
    parent.commit_size(&mut client, &mut queue, 320, 240, Some(&configure))?;

    let child = client
        .compositor
        .as_ref()
        .ok_or("missing wl_compositor")?
        .create_surface(&handle, ());
    let subsurface = client
        .subcompositor
        .as_ref()
        .ok_or("missing wl_subcompositor")?
        .get_subsurface(&child, &parent.surface, &handle, ());
    subsurface.set_position(32, 32);

    let cache_commit = |client: &Client, id: u8, size: i32, slot: usize| {
        let buffer = create_shm_buffer(client, &handle, size, size, id)?;
        let _frame = child.frame(&handle, id);
        let _feedback = presentation.feedback(&child, &handle, slot);
        child.attach(Some(&buffer), 0, 0);
        child.damage(0, 0, size, size);
        child.commit();
        Ok::<_, Box<dyn std::error::Error>>(buffer)
    };

    let timer = if timing == SubsurfaceTiming::Unconstrained {
        None
    } else {
        Some(
            client
                .timing_manager
                .as_ref()
                .ok_or("missing wp_commit_timing_manager_v1")?
                .get_timer(&child, &handle, ()),
        )
    };
    if let Some(timer) = &timer {
        set_commit_timestamp(timer, 0);
    }
    let first = cache_commit(&client, 1, 32, 4)?;
    queue.roundtrip(&mut client)?;
    assert!(client.subsurface_events.is_empty());
    assert!(client.discarded_pending_feedback.is_empty());

    let merged_target = if let Some(timer) = &timer {
        let target_us = u64::try_from(gtk::glib::monotonic_time())? + 1_000_000;
        Some((target_us, set_commit_timestamp(timer, target_us)))
    } else {
        None
    };
    let second = cache_commit(&client, 2, 48, 0)?;
    queue.roundtrip(&mut client)?;
    assert_eq!(client.subsurface_events, [Release(1)]);
    assert_eq!(client.discarded_pending_feedback, [4]);
    assert!(client.presented[0].is_none());
    println!("subsurface cached replacement released and discarded only the first commit");

    if let Some((target_us, _)) = merged_target {
        assert!(
            u64::try_from(gtk::glib::monotonic_time())? < target_us,
            "cached commits exhausted the test deadline before the parent commit",
        );
    }
    parent.surface.commit();
    let committed = [Release(1), Release(2), Frame(2), Frame(1)];
    let presented = wait_for_subsurface_commit(&mut queue, &mut client, &committed, 0)?;
    if timing == SubsurfaceTiming::Maintained {
        let (_, target) = merged_target.expect("maintained timing requires a target");
        assert_presentation_deadline(presented, target);
        println!("subsurface-timing merged presentation honored the later timestamp");
    }
    println!(
        "subsurface parent commit presented the replacement and completed callbacks newest first"
    );

    let reused_target = if let Some(timer) = &timer {
        let target_us = u64::try_from(gtk::glib::monotonic_time())? + 500_000;
        Some(set_commit_timestamp(timer, target_us))
    } else {
        None
    };
    if timing == SubsurfaceTiming::Reference {
        let Err(DispatchError::Backend(WaylandError::Protocol(error))) =
            queue.roundtrip(&mut client)
        else {
            panic!("pinned Mutter should reject a timestamp on the reused pending state");
        };
        assert_eq!(error.object_interface, "wp_commit_timer_v1");
        assert_eq!(
            error.code,
            wp_commit_timer_v1::Error::TimestampExists as u32
        );
        println!("subsurface-timing pinned pending state rejected the next timestamp");
        return Ok(());
    }

    let third = cache_commit(&client, 3, 64, 1)?;
    queue.roundtrip(&mut client)?;
    assert_eq!(client.subsurface_events, committed);
    assert!(client.presented[1].is_none());
    subsurface.set_desync();
    let desynced = [
        Release(1),
        Release(2),
        Frame(2),
        Frame(1),
        Release(3),
        Frame(3),
    ];
    let presented = wait_for_subsurface_commit(&mut queue, &mut client, &desynced, 1)?;
    if let Some(target) = reused_target {
        assert_presentation_deadline(presented, target);
        println!("subsurface-timing reused pending state honored a new timestamp");
    }
    println!("subsurface desync released and presented the remaining commit");

    if let Some(timer) = timer {
        timer.destroy();
    }
    subsurface.destroy();
    child.destroy();
    for buffer in [first, second, third] {
        buffer.destroy();
    }
    parent.destroy();
    queue.roundtrip(&mut client)?;
    assert_eq!(client.subsurface_events, desynced);
    assert_eq!(client.discarded_pending_feedback, [4]);
    Ok(())
}

fn run() -> TestResult {
    check_sandbox()?;
    if let Ok(tree) = env::var("GR8_SUBSURFACE_TIMING_TRACE") {
        return run_subsurface_cache_probe(match tree.as_str() {
            "original" => SubsurfaceTiming::Reference,
            "mutter" => SubsurfaceTiming::Maintained,
            _ => return Err(format!("unknown subsurface timing reference {tree}").into()),
        });
    }
    if env::var_os("GR8_SUBSURFACE_CACHE_TRACE").is_some() {
        return run_subsurface_cache_probe(SubsurfaceTiming::Unconstrained);
    }
    if env::var_os("GR8_PRESENTATION_TRACE").is_some() {
        return run_presentation_probe();
    }
    if env::var_os("GR8_DISPLAY_PING_TEST").is_some() {
        return run_ping_probe();
    }
    if env::var_os("GR8_FOCUS_TRACE").is_some() {
        return run_focus_probe();
    }
    let mode = env::var("GR8_WINDOW_GEOMETRY_TEST").ok();
    if let Some(scale) = mode.as_deref().and_then(initial_integer_scale) {
        integer_display_layout(scale)?;
    } else {
        display_layout(Some("1.25"))?;
    }
    let connection = Connection::connect_to_env()?;
    let mut queue = connection.new_event_queue();
    let handle = queue.handle();
    let mut client = Client::default();
    connection.display().get_registry(&handle, ());
    queue.roundtrip(&mut client)?;
    queue.roundtrip(&mut client)?;
    let portrait = client
        .outputs
        .iter()
        .find(|(name, _)| name == "Meta-1")
        .ok_or("missing rotated virtual output Meta-1")?
        .1
        .clone();
    let mut window = create_window(&client, &handle, "GR8 Config Trace")?;

    let maximized = |layout: &Layout| layout.contains(xdg_toplevel::State::Maximized);
    let fullscreen = |layout: &Layout| layout.contains(xdg_toplevel::State::Fullscreen);
    let normal = |layout: &Layout| !maximized(layout) && !fullscreen(layout);

    let after = request(&client, "map");
    window.surface.commit();
    let initial = wait_for_configure(&mut queue, &mut client, after, "initial", normal)?;
    window.present(&mut client, &mut queue, &initial)?;
    // Mapping schedules focus asynchronously. Wait for its own configure before
    // sending state requests so unrelated activation cannot race fullscreen.
    let activated = wait_for_configure(
        &mut queue,
        &mut client,
        initial.ordinal,
        "activation",
        |layout| layout.contains(xdg_toplevel::State::Activated),
    )?;
    window.present(&mut client, &mut queue, &activated)?;

    if let Some(mode) = mode.as_deref() {
        return run_geometry_probe(mode, window, &mut client, &mut queue);
    }

    if let Ok(mode) = env::var("GR8_WINDOW_AXIS_TEST") {
        let deadline = Instant::now() + Duration::from_secs(5);
        window.toplevel.set_maximized();
        loop {
            queue.roundtrip(&mut client)?;
            if client.close_requested {
                println!("axis client destroys window");
                window.destroy();
                queue.roundtrip(&mut client)?;
                break;
            }
            if Path::new("/run/test/gr8-axis-complete").exists() {
                window.destroy();
                queue.roundtrip(&mut client)?;
                break;
            }
            if Instant::now() >= deadline {
                return Err("missing axis test result or close request".into());
            }
            thread::sleep(Duration::from_millis(10));
        }
        if mode == "destroy" && !client.close_requested {
            return Err("destruction case did not request client close".into());
        }
        return Ok(());
    }

    let after = request(&client, "maximize without acknowledgement");
    window.toplevel.set_maximized();
    let maximize = wait_for_configure(&mut queue, &mut client, after, "maximize", maximized)?;

    let after = request(
        &client,
        "fullscreen on fractional portrait output without acknowledgement",
    );
    window.toplevel.set_fullscreen(Some(&portrait));
    let fractional = wait_for_configure(
        &mut queue,
        &mut client,
        after,
        "fractional fullscreen",
        |layout| fullscreen(layout) && layout.size() == (800, 1280),
    )?;
    assert!(
        client
            .pending
            .iter()
            .any(|event| event.ordinal == maximize.ordinal)
    );
    assert_ne!(fractional.serial, maximize.serial);
    window.present(&mut client, &mut queue, &fractional)?;

    let after = request(&client, "repeat fullscreen");
    window.toplevel.set_fullscreen(Some(&portrait));
    for _ in 0..5 {
        queue.roundtrip(&mut client)?;
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(
        client.received, after,
        "repeated fullscreen changed the layout"
    );

    let after = request(&client, "leave fullscreen without acknowledgement");
    window.toplevel.unset_fullscreen();
    let restoring = wait_for_configure(
        &mut queue,
        &mut client,
        after,
        "restoring maximized",
        |layout| maximized(layout) && !fullscreen(layout),
    )?;

    request(
        &client,
        "change portrait output scale with pending configure",
    );
    display_layout(Some("1"))?;
    queue.roundtrip(&mut client)?;
    let after = request(&client, "fullscreen on rescaled portrait output");
    window.toplevel.set_fullscreen(Some(&portrait));
    let scaled = wait_for_configure(
        &mut queue,
        &mut client,
        after,
        "rescaled fullscreen",
        |layout| fullscreen(layout) && layout.size() == (1000, 1600),
    )?;
    assert!(
        client
            .pending
            .iter()
            .any(|event| event.ordinal == restoring.ordinal)
    );
    assert_ne!(scaled.serial, restoring.serial);
    window.present(&mut client, &mut queue, &scaled)?;

    let after = request(&client, "leave fullscreen before disabling output");
    window.toplevel.unset_fullscreen();
    let restoring = wait_for_configure(
        &mut queue,
        &mut client,
        after,
        "restoring prior to output removal",
        |layout| maximized(layout) && !fullscreen(layout),
    )?;

    request(&client, "disable portrait output with pending configure");
    display_layout(None)?;
    queue.roundtrip(&mut client)?;
    let after = request(&client, "fullscreen after output removal");
    window.toplevel.set_fullscreen(None);
    let relocated = wait_for_configure(
        &mut queue,
        &mut client,
        after,
        "relocated fullscreen",
        |layout| fullscreen(layout) && layout.size() == (1440, 900),
    )?;
    assert!(
        client
            .pending
            .iter()
            .any(|event| event.ordinal == restoring.ordinal)
    );
    window.present(&mut client, &mut queue, &relocated)?;

    let after = request(&client, "leave fullscreen and restore maximized");
    window.toplevel.unset_fullscreen();
    let restored = wait_for_configure(
        &mut queue,
        &mut client,
        after,
        "restored maximized",
        |layout| maximized(layout) && !fullscreen(layout),
    )?;
    window.present(&mut client, &mut queue, &restored)?;

    let after = request(&client, "unmaximize and restore normal geometry");
    window.toplevel.unset_maximized();
    let restored = wait_for_configure(
        &mut queue,
        &mut client,
        after,
        "restored normal",
        |layout| normal(layout) && layout.size() == (420, 280),
    )?;
    window.present(&mut client, &mut queue, &restored)?;

    let after = request(&client, "maximize before close");
    window.toplevel.set_maximized();
    let closing = wait_for_configure(
        &mut queue,
        &mut client,
        after,
        "maximize before close",
        maximized,
    )?;
    println!(
        "protocol destroy with pending configure {}",
        closing.ordinal
    );
    window.destroy();
    queue.roundtrip(&mut client)?;
    println!("protocol complete");
    io::stdout().flush()?;
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("wayland-config-trace: {error}");
        process::exit(1);
    }
}
