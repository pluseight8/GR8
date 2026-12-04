//! Compare rendered window geometry in isolated Mutter sessions.
#![forbid(unsafe_code)]

use gtk::{gdk_pixbuf::Pixbuf, gio, glib, prelude::*};
use std::{
    env, fs,
    path::{Path, PathBuf},
    time::Duration,
};

const DESKTOP: &str = "org.gnome.Mutter.RemoteDesktop";
const SESSION: &str = "org.gnome.Mutter.RemoteDesktop.Session";
const SHELL: &str = "org.gnome.Shell";
const GREEN: [u8; 3] = [23, 235, 113];
const RED: [u8; 3] = [244, 59, 105];
const BLUE: [u8; 3] = [36, 174, 245];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Rect {
    x: usize,
    y: usize,
    width: usize,
    height: usize,
}

impl Rect {
    fn right(self) -> usize {
        self.x + self.width
    }

    fn bottom(self) -> usize {
        self.y + self.height
    }

    fn overlaps(self, other: Self) -> bool {
        self.x < other.right()
            && other.x < self.right()
            && self.y < other.bottom()
            && other.y < self.bottom()
    }
}

fn bounds(image: &Pixbuf, color: [u8; 3]) -> Option<Rect> {
    assert_eq!(image.bits_per_sample(), 8);
    let bytes = image.read_pixel_bytes();
    let width = image.width() as usize;
    let height = image.height() as usize;
    let stride = image.rowstride() as usize;
    let channels = image.n_channels() as usize;
    let (mut left, mut top, mut right, mut bottom) = (width, height, 0, 0);
    for y in 0..height {
        let row = &bytes[y * stride..y * stride + width * channels];
        for (x, pixel) in row.chunks_exact(channels).enumerate() {
            if pixel[..3] == color {
                left = left.min(x);
                top = top.min(y);
                right = right.max(x + 1);
                bottom = bottom.max(y + 1);
            }
        }
    }
    (left < right && top < bottom).then(|| Rect {
        x: left,
        y: top,
        width: right - left,
        height: bottom - top,
    })
}

struct VirtualKeyboard {
    bus: gio::DBusConnection,
    object: String,
}

impl VirtualKeyboard {
    fn start() -> Self {
        let bus = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).unwrap();
        let object = bus
            .call_sync(
                Some(DESKTOP),
                "/org/gnome/Mutter/RemoteDesktop",
                DESKTOP,
                "CreateSession",
                None,
                None,
                gio::DBusCallFlags::NONE,
                3000,
                gio::Cancellable::NONE,
            )
            .unwrap()
            .child_value(0)
            .str()
            .unwrap()
            .to_owned();
        let input = Self { bus, object };
        input.session("Start", None);
        input
    }

    fn session(&self, method: &str, params: Option<&glib::Variant>) {
        self.bus
            .call_sync(
                Some(DESKTOP),
                &self.object,
                SESSION,
                method,
                params,
                None,
                gio::DBusCallFlags::NONE,
                3000,
                gio::Cancellable::NONE,
            )
            .unwrap();
    }

    fn overview(&self) -> bool {
        self.bus
            .call_sync(
                Some(SHELL),
                "/org/gnome/Shell",
                "org.freedesktop.DBus.Properties",
                "Get",
                Some(&(SHELL, "OverviewActive").to_variant()),
                None,
                gio::DBusCallFlags::NONE,
                3000,
                gio::Cancellable::NONE,
            )
            .unwrap()
            .child_value(0)
            .as_variant()
            .unwrap()
            .get::<bool>()
            .unwrap()
    }

    async fn chord(&self, keys: &[u32]) {
        for (pressed, key) in keys
            .iter()
            .map(|&key| (true, key))
            .chain(keys.iter().rev().map(|&key| (false, key)))
        {
            self.session("NotifyKeyboardKeycode", Some(&(key, pressed).to_variant()));
            tick(70).await;
        }
    }
}

async fn tick(ms: u64) {
    glib::timeout_future(Duration::from_millis(ms)).await;
}

fn screenshots() -> Vec<PathBuf> {
    let directory = glib::user_special_dir(glib::UserDirectory::Pictures)
        .unwrap_or_else(glib::home_dir)
        .join("Screenshots");
    match fs::read_dir(directory) {
        Ok(entries) => entries.map(|entry| entry.unwrap().path()).collect(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(error) => panic!("read screenshot directory: {error}"),
    }
}

async fn capture(keyboard: &VirtualKeyboard, label: &str) -> Pixbuf {
    let existing = screenshots();
    // Shift+Print invokes the standard Shell shortcut on the virtual seat.
    keyboard.chord(&[42, 99]).await;
    for _ in 0..50 {
        tick(100).await;
        if let Some(path) = screenshots().into_iter().find(|p| !existing.contains(p))
            && let Ok(image) = Pixbuf::from_file(&path)
        {
            fs::copy(path, Path::new("/output").join(format!("{label}.png"))).unwrap();
            return image;
        }
    }
    panic!("Shell screenshot timed out for {label}");
}

fn surface(
    app: &gtk::Application,
    title: &str,
    size: (i32, i32),
    color: [u8; 3],
) -> gtk::ApplicationWindow {
    let drawing_area = gtk::DrawingArea::new();
    drawing_area.set_draw_func(move |_, ctx, _, _| {
        let [red, green, blue] = color.map(|channel| f64::from(channel) / 255.0);
        ctx.set_source_rgb(red, green, blue);
        ctx.paint().unwrap();
    });
    gtk::ApplicationWindow::builder()
        .application(app)
        .title(title)
        .decorated(false)
        .default_width(size.0)
        .default_height(size.1)
        .child(&drawing_area)
        .build()
}

async fn check_layout(app: &gtk::Application) {
    let centered = match env::var("GR8_PLACEMENT_MODE").as_deref() {
        Ok("centered") => true,
        Ok("first-fit") => false,
        _ => panic!("Expected GR8_PLACEMENT_MODE=first-fit or centered"),
    };
    let attached = env::var("GR8_ATTACH_DIALOGS").as_deref() != Ok("false");
    let keyboard = VirtualKeyboard::start();
    if keyboard.overview() {
        keyboard.chord(&[125]).await;
        tick(900).await;
        assert!(!keyboard.overview(), "failed to leave startup overview");
    }

    let first = surface(app, "Primary geometry probe", (360, 240), GREEN);
    first.present();
    tick(900).await;
    let image = capture(&keyboard, "01-first").await;
    let screen = (image.width() as usize, image.height() as usize);
    let initial = bounds(&image, GREEN).expect("first window is visible");
    assert_eq!((initial.width, initial.height), (360, 240));
    assert!(initial.y > 0 && initial.bottom() <= screen.1);
    if !centered {
        let window_center = initial.x + initial.width / 2;
        if env::var("CLUTTER_TEXT_DIRECTION").as_deref() == Ok("rtl") {
            assert!(window_center > screen.0 / 2);
        } else {
            assert!(window_center < screen.0 / 2);
        }
    }
    println!("geometry {screen:?} first={initial:?}");

    let second_size = if centered { (360, 240) } else { (320, 220) };
    let second = surface(app, "Second geometry probe", second_size, RED);
    second.present();
    tick(750).await;
    let image = capture(&keyboard, "02-second").await;
    let stationary = bounds(&image, GREEN).expect("first window is visible");
    let next = bounds(&image, RED).expect("second window is visible");
    assert_eq!(initial, stationary);
    assert_eq!(
        (next.width, next.height),
        (second_size.0 as usize, second_size.1 as usize)
    );
    println!("geometry second={next:?}");
    if centered {
        assert!(next.overlaps(stationary), "centered windows should cascade");
        // Plain centered placement would produce exactly the same origin.
        // An occupied origin moves by Mutter's 50-pixel cascade step.
        let expected_x = if env::var("CLUTTER_TEXT_DIRECTION").as_deref() == Ok("rtl") {
            stationary.x - 50
        } else {
            stationary.x + 50
        };
        assert_eq!((next.x, next.y), (expected_x, stationary.y + 50));
    } else {
        assert!(!next.overlaps(stationary), "first-fit must avoid overlap");
    }

    let dialog = surface(app, "Modal geometry probe", (160, 100), BLUE);
    dialog.set_transient_for(Some(&second));
    dialog.set_modal(true);
    dialog.present();
    tick(750).await;
    let image = capture(&keyboard, "03-dialog").await;
    let modal = bounds(&image, BLUE).expect("modal window is visible");
    assert_eq!((modal.width, modal.height), (160, 100));
    assert_eq!(modal.x * 2 + modal.width, next.x * 2 + next.width);
    // Shell's attached modal constraint centers the dialog. With that
    // preference disabled, Mutter's transient placement is top-biased.
    let divisor = if attached { 2 } else { 3 };
    assert_eq!(modal.y, next.y + (next.height - modal.height) / divisor);
    println!("geometry modal={modal:?}");

    dialog.close();
    second.close();
    first.maximize();
    tick(750).await;
    let image = capture(&keyboard, "04-maximize").await;
    let maximized = bounds(&image, GREEN).expect("maximized window is visible");
    assert_eq!(maximized.right(), screen.0);
    assert_eq!(maximized.bottom(), screen.1);
    assert!(maximized.y > 0 && maximized.width > initial.width);
    println!("geometry maximized={maximized:?}");

    first.unmaximize();
    tick(750).await;
    let image = capture(&keyboard, "05-restore").await;
    let restored = bounds(&image, GREEN).expect("restored window is visible");
    assert!(restored.width < maximized.width && restored.height < maximized.height);
    assert!(restored.y >= maximized.y && restored.bottom() <= screen.1);
    println!("geometry restored={restored:?}");

    // Super+Left is GNOME's default split-left shortcut, exercised normally.
    keyboard.chord(&[125, 105]).await;
    tick(750).await;
    let image = capture(&keyboard, "06-tile-left").await;
    let tiled = bounds(&image, GREEN).expect("tiled window is visible");
    assert_eq!(tiled.x, 0);
    assert_eq!(tiled.y, maximized.y);
    assert_eq!(tiled.width, screen.0.div_ceil(2));
    assert_eq!(tiled.bottom(), screen.1);
    println!("geometry tiled={tiled:?}");

    first.close();
    if !centered {
        // Two windows each exceeding half of both work area dimensions
        // cannot fit without overlap, so the second one uses the fallback.
        let size = (screen.0 * 3 / 4, maximized.height * 3 / 4);
        let far = surface(
            app,
            "First large probe",
            (size.0 as i32, size.1 as i32),
            GREEN,
        );
        far.present();
        tick(750).await;
        let image = capture(&keyboard, "07-large-first").await;
        let large = bounds(&image, GREEN).expect("first large window is visible");
        assert_eq!((large.width, large.height), size);
        println!("geometry large-first={large:?}");

        let near = surface(
            app,
            "Second large probe",
            (size.0 as i32, size.1 as i32),
            RED,
        );
        near.present();
        tick(750).await;
        let image = capture(&keyboard, "08-large-fallback").await;
        let fallback = bounds(&image, RED).expect("second large window is visible");
        assert_eq!((fallback.width, fallback.height), size);
        assert!(large.overlaps(fallback));
        assert_ne!((large.x, large.y), (fallback.x, fallback.y));
        println!("geometry large-fallback={fallback:?}");
        near.close();
        far.close();
    }
    keyboard.session("Stop", None);
}

#[derive(Debug, PartialEq)]
struct DisplaySample {
    connector: String,
    output: (i32, i32, i32, i32),
    scale: f64,
    window: (i32, i32),
}

fn display_sample(window: &gtk::ApplicationWindow) -> Option<DisplaySample> {
    let surface = window.surface()?;
    let monitor = surface.display().monitor_at_surface(&surface)?;
    let rect = monitor.geometry();
    Some(DisplaySample {
        connector: monitor.connector()?.into(),
        output: (rect.x(), rect.y(), rect.width(), rect.height()),
        scale: surface.scale(),
        window: (surface.width(), surface.height()),
    })
}

async fn wait_for_display(
    window: &gtk::ApplicationWindow,
    checkpoint: &str,
    connector: &str,
    output: (i32, i32, i32, i32),
    scale: f64,
    window_size: (i32, i32),
) {
    let expected = DisplaySample {
        connector: connector.into(),
        output,
        scale,
        window: window_size,
    };
    for _ in 0..50 {
        tick(100).await;
        if display_sample(window).as_ref() == Some(&expected) {
            println!("display-layout {checkpoint} {expected:?}");
            return;
        }
    }
    panic!(
        "{checkpoint}: expected {expected:?}, observed {:?}",
        display_sample(window)
    );
}

async fn check_display_layout(app: &gtk::Application) {
    const LANDSCAPE: (i32, i32, i32, i32) = (0, 0, 1440, 900);
    const PORTRAIT: (i32, i32, i32, i32) = (1440, 200, 800, 1280);
    const INITIAL_SIZE: (i32, i32) = (360, 240);
    let keyboard = VirtualKeyboard::start();
    if keyboard.overview() {
        keyboard.chord(&[125]).await;
        tick(900).await;
        assert!(!keyboard.overview(), "failed to leave startup overview");
    }

    let window = surface(app, "Mixed-scale geometry probe", INITIAL_SIZE, GREEN);
    window.present();
    wait_for_display(&window, "primary", "Meta-0", LANDSCAPE, 1.0, INITIAL_SIZE).await;
    let display = gtk::prelude::WidgetExt::display(&window);
    let monitors = display.monitors();
    assert_eq!(monitors.n_items(), 2);
    let portrait = (0..monitors.n_items())
        .filter_map(|index| monitors.item(index).and_downcast::<gtk::gdk::Monitor>())
        .find(|monitor| monitor.connector().as_deref() == Some("Meta-1"))
        .expect("find the portrait output");
    // GTK sends an xdg_toplevel.set_fullscreen request with this wl_output.
    window.fullscreen_on_monitor(&portrait);
    wait_for_display(
        &window,
        "portrait-fullscreen",
        "Meta-1",
        PORTRAIT,
        1.25,
        (800, 1280),
    )
    .await;

    // Disable the active portrait output using Mutter's normal display
    // configuration interface. The probe is restricted to the private bus.
    let status = std::process::Command::new("gdctl")
        .args([
            "set",
            "--layout-mode",
            "logical",
            "--logical-monitor",
            "--monitor",
            "Meta-0",
            "--primary",
        ])
        .status()
        .expect("apply single-output display configuration");
    assert!(status.success());
    wait_for_display(
        &window,
        "disabled-portrait",
        "Meta-0",
        LANDSCAPE,
        1.0,
        (1440, 900),
    )
    .await;
    let monitor_count = gtk::prelude::WidgetExt::display(&window)
        .monitors()
        .n_items();
    assert_eq!(monitor_count, 1);
    println!("display-layout active-output-count={monitor_count}");
    window.close();
    keyboard.session("Stop", None);
}

async fn check_focus(app: &gtk::Application) {
    let input = VirtualKeyboard::start();
    if input.overview() {
        input.chord(&[125]).await;
        tick(900).await;
        assert!(!input.overview(), "failed to leave startup overview");
    }

    let a = surface(app, "Focus A", (360, 240), GREEN);
    let b = surface(app, "Focus B", (320, 220), RED);
    let c = surface(app, "Focus C", (300, 180), BLUE);
    let windows = [&a, &b, &c];
    for window in windows {
        window.present();
        tick(450).await;
    }

    wait_for_focus(&windows, Some(&c)).await;
    println!("focus opened={}", c.title().unwrap());

    // Visit the trailing empty workspace and return. The old workspace
    // should restore its previous active window.
    input.chord(&[29, 56, 106]).await;
    wait_for_focus(&windows, None).await;
    println!("focus empty-workspace=none");
    input.chord(&[29, 56, 105]).await;
    wait_for_focus(&windows, Some(&c)).await;
    println!("focus restored-workspace={}", c.title().unwrap());

    // Alt+Escape cycles ordinary windows using Mutter's normal keybinding.
    input.chord(&[56, 1]).await;
    wait_for_focus(&windows, Some(&b)).await;
    println!("focus cycled={}", b.title().unwrap());

    input.chord(&[42, 56, 1]).await;
    wait_for_focus(&windows, Some(&a)).await;
    println!("focus cycled-backward={}", a.title().unwrap());

    // B is now the most recently active survivor although C opened last.
    a.close();
    assert!(!a.is_visible());
    wait_for_focus(&[&b, &c], Some(&b)).await;
    println!("focus after-close={}", b.title().unwrap());

    // B remains in MRU history but minimizing it transfers focus to C.
    b.minimize();
    wait_for_focus(&[&b, &c], Some(&c)).await;
    println!("focus after-minimize={}", c.title().unwrap());

    c.close();
    for _ in 0..10 {
        tick(100).await;
        assert!(!b.is_active(), "a minimized window must stay inactive");
    }
    println!("focus after-last-visible-close=none");
    b.close();
    input.session("Stop", None);
}

async fn wait_for_focus(
    windows: &[&gtk::ApplicationWindow],
    expected: Option<&gtk::ApplicationWindow>,
) {
    for _ in 0..50 {
        tick(100).await;
        if windows
            .iter()
            .all(|window| window.is_active() == (Some(*window) == expected))
        {
            return;
        }
    }
    let active: Vec<_> = windows
        .iter()
        .filter(|window| window.is_active())
        .map(|window| window.title())
        .collect();
    panic!(
        "expected focus on {:?}, active surfaces: {active:?}",
        expected.and_then(|window| window.title())
    );
}

#[derive(Debug, PartialEq)]
struct WindowStateSample {
    display: DisplaySample,
    maximized: bool,
    fullscreen: bool,
    tiled: bool,
    active: bool,
}

fn window_state_sample(window: &gtk::ApplicationWindow) -> Option<WindowStateSample> {
    let display = display_sample(window)?;
    let toplevel = window.surface()?.downcast::<gtk::gdk::Toplevel>().ok()?;
    let state = toplevel.state();
    Some(WindowStateSample {
        display,
        maximized: state.contains(gtk::gdk::ToplevelState::MAXIMIZED),
        fullscreen: state.contains(gtk::gdk::ToplevelState::FULLSCREEN),
        tiled: state.contains(gtk::gdk::ToplevelState::TILED),
        active: window.is_active(),
    })
}

async fn sample_window_state(
    window: &gtk::ApplicationWindow,
    checkpoint: &str,
    ready: impl Fn(&WindowStateSample) -> bool,
) -> WindowStateSample {
    let mut previous = None;
    for _ in 0..50 {
        tick(100).await;
        if let Some(sample) = window_state_sample(window)
            && ready(&sample)
        {
            if previous.as_ref() == Some(&sample) {
                println!("window-state {checkpoint} {sample:?}");
                return sample;
            }
            previous = Some(sample);
        } else {
            previous = None;
        }
    }
    panic!("{checkpoint}: observed {:?}", window_state_sample(window));
}

async fn sample_window_bounds(keyboard: &VirtualKeyboard, checkpoint: &str) -> Rect {
    let image = capture(keyboard, checkpoint).await;
    let rect = bounds(&image, GREEN).expect("state subject is visible");
    println!("window-bounds {checkpoint} {rect:?}");
    rect
}

async fn check_window_state(app: &gtk::Application) {
    let keyboard = VirtualKeyboard::start();
    if keyboard.overview() {
        keyboard.chord(&[125]).await;
        tick(900).await;
        assert!(!keyboard.overview(), "failed to leave startup overview");
    }

    let fallback = surface(app, "State focus fallback", (320, 220), RED);
    let window = surface(app, "State subject", (360, 240), GREEN);
    fallback.present();
    tick(500).await;
    window.present();
    tick(500).await;
    // A mapped application can be denied initial focus in a headless
    // session. Select it with the normal window cycling shortcut.
    for _ in 0..3 {
        if window.is_active() {
            break;
        }
        keyboard.chord(&[56, 1]).await;
        tick(400).await;
    }
    wait_for_focus(&[&fallback, &window], Some(&window)).await;
    let normal = sample_window_state(&window, "normal", |s| {
        s.display.connector == "Meta-0"
            && s.display.scale == 1.0
            && s.display.window == (360, 240)
            && s.active
    })
    .await;
    assert!(!normal.maximized && !normal.fullscreen && !normal.tiled);
    let initial_bounds = sample_window_bounds(&keyboard, "state-normal").await;

    window.maximize();
    let maximized = sample_window_state(&window, "maximized", |s| s.maximized && s.active).await;
    assert_eq!(maximized.display.connector, normal.display.connector);
    assert_eq!(maximized.display.window.0, maximized.display.output.2);
    assert!(maximized.display.window.1 > normal.display.window.1);

    let monitors = gtk::prelude::WidgetExt::display(&window).monitors();
    let portrait = (0..monitors.n_items())
        .filter_map(|index| monitors.item(index).and_downcast::<gtk::gdk::Monitor>())
        .find(|monitor| monitor.connector().as_deref() == Some("Meta-1"))
        .expect("find the portrait output");
    window.fullscreen_on_monitor(&portrait);
    let fullscreen = sample_window_state(&window, "fullscreen-on-portrait", |s| {
        s.fullscreen && s.display.connector == "Meta-1" && s.display.scale == 1.25 && s.active
    })
    .await;
    assert_eq!(fullscreen.display.window, (800, 1280));

    // Both outputs follow workspace switches in this test session.
    keyboard.chord(&[29, 56, 106]).await;
    wait_for_focus(&[&fallback, &window], None).await;
    sample_window_state(&window, "fullscreen-workspace-away", |s| {
        s.fullscreen && !s.active
    })
    .await;
    keyboard.chord(&[29, 56, 105]).await;
    wait_for_focus(&[&fallback, &window], Some(&window)).await;
    sample_window_state(&window, "fullscreen-workspace-return", |s| {
        s.fullscreen && s.active
    })
    .await;

    window.unfullscreen();
    sample_window_state(&window, "restored-maximized", |s| {
        !s.fullscreen && s.maximized && s.active && s.display == maximized.display
    })
    .await;
    window.unmaximize();
    sample_window_state(&window, "restored-normal", |s| {
        !s.fullscreen && !s.maximized && !s.tiled && s.active && s.display == normal.display
    })
    .await;
    let restored_bounds = sample_window_bounds(&keyboard, "state-restored").await;
    assert_eq!(restored_bounds, initial_bounds);

    keyboard.chord(&[125, 105]).await;
    let tiled = sample_window_state(&window, "tiled-left", |s| s.tiled && s.active).await;
    assert!(!tiled.maximized && !tiled.fullscreen);
    assert_eq!(tiled.display.window.0, (tiled.display.output.2 + 1) / 2);

    window.minimize();
    wait_for_focus(&[&fallback, &window], Some(&fallback)).await;
    let image = capture(&keyboard, "state-minimized").await;
    assert!(bounds(&image, GREEN).is_none());
    sample_window_state(&window, "minimized-focus-fallback", |s| !s.active).await;

    window.unminimize();
    window.present();
    wait_for_focus(&[&fallback, &window], Some(&window)).await;
    sample_window_state(&window, "restored-tiled-focus", |s| {
        s.tiled && s.active && s.display == tiled.display
    })
    .await;

    // Super+Down invokes Shell's normal unmaximize/untile action.
    keyboard.chord(&[125, 108]).await;
    sample_window_state(&window, "untiled-normal", |s| {
        !s.tiled && !s.maximized && !s.fullscreen && s.active && s.display == normal.display
    })
    .await;
    assert_eq!(
        sample_window_bounds(&keyboard, "state-untiled").await,
        initial_bounds
    );

    // Move the active window to the next workspace, then visit the original
    // workspace without it. This distinguishes a move from a plain switch.
    keyboard.chord(&[29, 42, 56, 106]).await;
    tick(900).await;
    keyboard.chord(&[29, 56, 105]).await;
    wait_for_focus(&[&fallback, &window], Some(&fallback)).await;
    let image = capture(&keyboard, "state-original-workspace").await;
    assert!(bounds(&image, GREEN).is_none());
    assert!(bounds(&image, RED).is_some());
    println!("window-state original-workspace fallback-active");

    keyboard.chord(&[29, 56, 106]).await;
    wait_for_focus(&[&fallback, &window], Some(&window)).await;
    sample_window_state(&window, "moved-workspace", |s| {
        s.active && s.display == normal.display
    })
    .await;
    assert_eq!(
        sample_window_bounds(&keyboard, "state-moved-workspace").await,
        initial_bounds
    );
    window.close();
    fallback.close();
    keyboard.session("Stop", None);
}

fn main() -> glib::ExitCode {
    assert_eq!(env::var("XDG_RUNTIME_DIR").as_deref(), Ok("/run/test"));
    assert_eq!(env::var("GSETTINGS_BACKEND").as_deref(), Ok("memory"));
    assert_eq!(env::var("HOME").as_deref(), Ok("/home/test"));
    assert_eq!(env::var("WAYLAND_DISPLAY").as_deref(), Ok("wayland-0"));
    assert!(Path::new("/run/test/wayland-0").exists());
    for host_path in ["/run/user", "/dev/input", "/dev/dri"] {
        assert!(!Path::new(host_path).exists());
    }

    let app = gtk::Application::builder()
        .application_id("io.github.pluseight8.GR8.WindowPlacementProbe")
        .build();
    let passed = std::rc::Rc::new(std::cell::Cell::new(false));
    let success = passed.clone();
    app.connect_activate(move |app| {
        let app = app.clone();
        let hold = app.hold();
        let success = success.clone();
        glib::MainContext::default().spawn_local(async move {
            let probe_app = app.clone();
            let probe = glib::MainContext::default().spawn_local(async move {
                if env::var("GR8_WINDOW_STATE_TEST").as_deref() == Ok("1") {
                    check_window_state(&probe_app).await;
                } else if env::var("GR8_DISPLAY_LAYOUT_TEST").as_deref() == Ok("1") {
                    check_display_layout(&probe_app).await;
                } else if env::var("GR8_FOCUS_TEST").as_deref() == Ok("1") {
                    check_focus(&probe_app).await;
                } else {
                    check_layout(&probe_app).await;
                }
            });
            success.set(probe.await.is_ok());
            drop(hold);
            app.quit();
        });
    });
    let status = app.run_with_args(&["window-placement"]);
    if passed.get() {
        status
    } else {
        glib::ExitCode::FAILURE
    }
}
