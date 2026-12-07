// SPDX-License-Identifier: GPL-2.0-or-later

//! Compare the pinned suspension notification and configure payload under reentry.

use std::ffi::{CString, c_char, c_int, c_void};
use std::{fs, path::Path, process::Command};

const PIN: &str = "9134e3a5869ce232bf95b77519005865747ba603";
const STEPS: usize = 8;
const EVENTS: usize = 6;

#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
struct Step {
    suspended: c_int,
    resend: c_int,
    nested_notification: c_int,
}

#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
struct Event(c_int, c_int);

// SAFETY: Linux dynamic loader signatures.
unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlclose(handle: *mut c_void) -> c_int;
}

fn block<'a>(source: &'a str, begin: &str, end: &str) -> &'a str {
    source
        .split_once(begin)
        .expect(begin)
        .1
        .split_once(end)
        .expect(end)
        .0
}

fn build_fixture() -> CString {
    let path = "src/wayland/meta-window-wayland.c";
    let reference = Command::new("git")
        .args(["show", &format!("{PIN}:{path}")])
        .output()
        .expect("read pinned Wayland source");
    assert!(reference.status.success());
    let reference = String::from_utf8(reference.stdout).expect("UTF-8 source");
    let port = fs::read_to_string(format!("mutter/{path}")).expect("read port source");
    let notify = |source| block(source, "\nstatic void\nsuspend_state_changed (", "\n}\n");
    let copy_prefix = "static void\nsurface_state_changed (MetaWindow *window)";
    let copy = |source| {
        let body = block(source, copy_prefix, "\n}\n");
        block(
            body,
            "    meta_wayland_window_configuration_new_from_other (last_sent_configuration);\n",
            "\n\n  last_acked_configuration =",
        )
    };
    let ffi = block(
        &port,
        "/* Rust Wayland suspension observation boundary. */\n",
        "\nstruct _MetaWindowWayland",
    );
    let original_notify = notify(&reference);
    let port_notify = notify(&port);
    let original_copy = copy(&reference);
    let port_copy = copy(&port);
    let directory = Path::new("build/wayland-suspend-observation-parity");
    fs::create_dir_all(directory).expect("fixture directory");
    let source = directory.join("fixture.c");
    let library = directory.join("fixture.so");
    let copy_setup = "MetaWindowWayland *wl_window = window;\n\
        Configuration *last_sent_configuration = &window->previous;\n\
        Configuration *configuration = meta_wayland_window_configuration_new_from_other (last_sent_configuration);";
    fs::write(&source, format!(
        "#include <glib.h>\n{ffi}{HEADER}\n\
         static void reference_notify ({original_notify}\n}}\n\
         static void port_notify ({port_notify}\n}}\n\
         static void reference_copy (MetaWindow *window) {{\n{copy_setup}\n{original_copy}\nrecord (window, 3, configuration->is_suspended);\n}}\n\
         static void port_copy (MetaWindow *window) {{\n{copy_setup}\n{port_copy}\nrecord (window, 3, configuration->is_suspended);\n}}\n{DRIVER}"
    )).expect("write comparison fixture");
    let flags = Command::new("pkg-config")
        .args(["--cflags", "--libs", "gobject-2.0"])
        .output()
        .expect("GLib flags");
    assert!(flags.status.success());
    let flags = String::from_utf8(flags.stdout).expect("UTF-8 flags");
    let compiler = std::env::var_os("CC").unwrap_or_else(|| "cc".into());
    let object = std::env::var_os("GR8_PLACEMENT_OBJECT")
        .unwrap_or_else(|| "build/mutter/src/gr8-placement.o".into());
    assert!(
        Command::new(compiler)
            .args([
                "-std=c17",
                "-Wall",
                "-Wextra",
                "-Werror",
                "-Wno-unused-parameter",
                "-fPIC",
                "-shared",
                "-Wl,-z,defs"
            ])
            .arg(&source)
            .arg(object)
            .args(flags.split_whitespace())
            .arg("-lm")
            .arg("-o")
            .arg(&library)
            .status()
            .expect("compile suspension fixture")
            .success()
    );
    CString::new(library.as_os_str().as_encoded_bytes()).expect("fixture path")
}

fn main() {
    let fixture = build_fixture();
    // SAFETY: The produced library remains loaded during fixture calls.
    let library = unsafe { dlopen(fixture.as_ptr(), 2) };
    assert!(!library.is_null());
    // SAFETY: The symbol name is NUL-terminated and the library is live.
    let symbol = unsafe { dlsym(library, c"run_suspend_observation".as_ptr()) };
    assert!(!symbol.is_null());
    type Probe = unsafe extern "C" fn(c_int, *const Step, *mut [Event; EVENTS]);
    // SAFETY: The fixture defines this exact function signature.
    let probe = unsafe { std::mem::transmute::<*mut c_void, Probe>(symbol) };
    let compare = |steps: &[Step; STEPS]| {
        let run = |original| {
            let mut events = [[Event::default(); EVENTS]; STEPS];
            // SAFETY: The fixture reads eight steps and writes up to six events per step.
            unsafe { probe(original, steps.as_ptr(), events.as_mut_ptr()) };
            events
        };
        let reference = run(1);
        assert_eq!(reference, run(0), "steps: {steps:?}");
        reference
    };
    let mut directed = [Step::default(); STEPS];
    directed[1] = Step {
        suspended: 1,
        resend: 0,
        nested_notification: 2,
    };
    directed[2] = Step {
        suspended: 1,
        resend: 0,
        nested_notification: 1,
    };
    directed[3].resend = 1;
    let trace = compare(&directed);
    assert_eq!(
        trace[1],
        [
            Event(1, 1),
            Event(2, 0),
            Event(1, 0),
            Event(2, 0),
            Event(3, 0),
            Event(3, 0)
        ]
    );
    assert_eq!(
        trace[2][..4],
        [Event(1, 1), Event(2, 0), Event(1, 1), Event(3, 1)]
    );
    assert_eq!(trace[3][..2], [Event(2, 0), Event(3, 1)]);

    let mut seed = 0x9ab3e73c_u32;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed
    };
    for _ in 0..2048 {
        let steps = std::array::from_fn(|_| Step {
            suspended: (next() % 2) as c_int,
            resend: (next() % 2) as c_int,
            nested_notification: (next() % 3) as c_int,
        });
        compare(&steps);
    }
    // SAFETY: No fixture function or data is used after closing the library.
    assert_eq!(unsafe { dlclose(library) }, 0);
    println!(
        "2048 sequences of {STEPS} suspension notifications, reentry and configure payloads matched Mutter 51.1"
    );
}

const HEADER: &str = r#"
#define META_WINDOW(window) (window)
#define META_WINDOW_WAYLAND(window) (window)
#define META_MOVE_RESIZE_STATE_CHANGED (1u << 5)

typedef struct Window MetaWindow;
typedef MetaWindow MetaWindowWayland;
typedef MetaWindow GObject;
typedef void GParamSpec;
typedef struct { int kind, value; } Event;
typedef struct { int suspended, resend, nested_notification; } Step;
typedef struct { MetaWindow *window; unsigned int flags; gboolean is_suspended; } Configuration;

struct Window {
  gboolean original, published, is_suspended;
  Gr8WaylandSuspendObservation suspension_observation;
  int nested_notification;
  unsigned int event_index, copy_depth;
  Event *events;
  Configuration previous, copies[2];
};

static void surface_state_changed (MetaWindow *window);
static void reference_notify (GObject *object, GParamSpec *pspec, gpointer data);
static void port_notify (GObject *object, GParamSpec *pspec, gpointer data);

static void record (MetaWindow *window, int kind, int value) {
  g_assert_cmpuint (window->event_index, <, 6);
  window->events[window->event_index++] = (Event) { kind, value };
}

static gboolean meta_window_is_suspended (MetaWindow *window) {
  record (window, 1, window->published);
  return window->published;
}

static void notify (MetaWindow *window) {
  if (window->original)
    reference_notify (window, NULL, NULL);
  else
    port_notify (window, NULL, NULL);
}

static Configuration *meta_wayland_window_configuration_new_from_other (Configuration *source) {
  MetaWindow *window = source->window;
  Configuration *copy = &window->copies[window->copy_depth++];
  int nested = window->nested_notification;
  *copy = *source;
  record (window, 2, 0);
  if (nested) {
    window->nested_notification = 0;
    if (nested == 2)
      window->published = !window->published;
    notify (window);
  }
  window->copy_depth--;
  return copy;
}
"#;

const DRIVER: &str = r#"
static void surface_state_changed (MetaWindow *window) {
  if (window->original)
    reference_copy (window);
  else
    port_copy (window);
}

void run_suspend_observation (int original, const Step steps[8], Event traces[8][6]) {
  MetaWindow window = { .original = original };
  window.previous.window = &window;
  if (!original)
    gr8_wayland_suspend_observation_init (&window.suspension_observation);
  for (unsigned int i = 0; i < 8; i++) {
    window.events = traces[i];
    window.event_index = 0;
    window.published = steps[i].suspended;
    window.nested_notification = steps[i].nested_notification;
    if (steps[i].resend)
      surface_state_changed (&window);
    else
      notify (&window);
  }
}
"#;
