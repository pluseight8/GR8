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
        let keyboard = Self { bus, object };
        keyboard.session("Start", None);
        keyboard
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
                check_layout(&probe_app).await;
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
