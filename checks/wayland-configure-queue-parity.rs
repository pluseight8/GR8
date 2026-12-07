// SPDX-License-Identifier: GPL-2.0-or-later

//! Compare Wayland configure lookup and retirement with pinned Mutter 51.1.

use std::ffi::{CString, c_char, c_int, c_uint, c_void};
use std::{fs, path::Path, process::Command};

const PIN: &str = "9134e3a5869ce232bf95b77519005865747ba603";
const CONFIGURATIONS: usize = 8;
const ACKS: usize = 4;
const EVENTS: usize = 9;

#[repr(C)]
#[derive(Clone, Copy, Debug)]
struct Input {
    serials: [u32; CONFIGURATIONS],
    resizing: c_uint,
    acks: [u32; ACKS],
    acks_present: c_uint,
    reenter: c_int,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Release {
    configuration: c_int,
    newest: c_int,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Result {
    matched: c_int,
    peek: c_int,
    has_pending: c_int,
    newest: u32,
    oldest: u32,
    client_resize: c_int,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Trace {
    result: [Result; ACKS],
    events: [Release; EVENTS],
    releases: c_uint,
    warnings: c_uint,
}

// SAFETY: Linux dynamic loader signatures.
unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlclose(handle: *mut c_void) -> c_int;
}

fn block<'a>(source: &'a str, begin: &str) -> &'a str {
    source
        .split_once(begin)
        .expect(begin)
        .1
        .split_once("\n}\n")
        .expect("end of native function")
        .0
}

fn compare_library() -> CString {
    let path = "src/wayland/meta-window-wayland.c";
    let result = Command::new("git")
        .args(["show", &format!("{PIN}:{path}")])
        .output()
        .expect("read pin");
    assert!(result.status.success());
    let reference = String::from_utf8(result.stdout).expect("pin UTF-8");
    let port = fs::read_to_string(format!("mutter/{path}")).expect("port configure source");
    let acquire = "static MetaWaylandWindowConfiguration *\nacquire_acked_configuration (";
    let reference_acquire = block(&reference, acquire);
    let port_acquire = block(&port, acquire);
    let reference_peek = block(&reference, "\nmeta_window_wayland_peek_configuration (");
    let reference_latest = block(&reference, "\nmeta_window_wayland_get_pending_serial (");
    let reference_oldest = block(
        &reference,
        "\nmeta_window_wayland_get_oldest_pending_serial (",
    );

    let dir = Path::new("build/wayland-configure-queue-parity");
    fs::create_dir_all(dir).expect("fixture directory");
    let fixture = dir.join("fixture.c");
    let library_path = dir.join("fixture.so");
    let rust_queue = dir.join("libconfigure-queue.a");
    fs::write(
        &fixture,
        format!(
            "{HEADER}\nstatic MetaWaylandWindowConfiguration *reference_peek ({reference_peek}\n}}\n\
            static gboolean reference_latest ({reference_latest}\n}}\n\
            static gboolean reference_oldest ({reference_oldest}\n}}\n\
            static MetaWaylandWindowConfiguration *reference_acquire ({reference_acquire}\n}}\n\
            static MetaWaylandWindowConfiguration *port_acquire ({port_acquire}\n}}\n{DRIVER}"
        ),
    )
    .expect("write comparison fixture");

    // Compile the actual module separately to exclude unrelated work-area archive exports.
    let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    assert!(
        Command::new(rustc)
            .args([
                "--edition=2024",
                "-Dwarnings",
                "--crate-type=staticlib",
                "-Copt-level=2",
                "-Cpanic=abort",
                "-Crelocation-model=pic",
                "mutter/src/wayland/pending-configurations.rs",
                "-o",
            ])
            .arg(&rust_queue)
            .status()
            .expect("compile Rust configure queue fixture")
            .success()
    );

    let flags = Command::new("pkg-config")
        .args(["--cflags", "--libs", "gobject-2.0"])
        .output()
        .expect("GLib flags");
    assert!(flags.status.success());
    let flags = String::from_utf8(flags.stdout).expect("GLib flags UTF-8");
    let compiler = std::env::var_os("CC").unwrap_or_else(|| "cc".into());
    assert!(
        Command::new(compiler)
            .args([
                "-std=c17",
                "-Wall",
                "-Wextra",
                "-Werror",
                "-fPIC",
                "-shared",
                "-Wl,-z,defs"
            ])
            .arg(fixture)
            .arg("build/mutter/src/gr8-placement.o")
            .arg(rust_queue)
            .args(flags.split_whitespace())
            .args(["-lm", "-ldl", "-pthread", "-o"])
            .arg(&library_path)
            .status()
            .expect("compile configure queue fixture")
            .success()
    );
    CString::new(library_path.as_os_str().as_encoded_bytes()).expect("fixture library path")
}

fn main() {
    let path = compare_library();
    // SAFETY: Keep the produced library loaded while its functions are called.
    let library = unsafe { dlopen(path.as_ptr(), 2) };
    assert!(!library.is_null());
    // SAFETY: The symbol name is NUL-terminated and the library is live.
    let symbol = unsafe { dlsym(library, c"run_configure_queue_fixture".as_ptr()) };
    assert!(!symbol.is_null());
    type Probe = unsafe extern "C" fn(c_int, *const Input, *mut Trace);
    // SAFETY: The fixture defines this exact function signature.
    let probe = unsafe { std::mem::transmute::<*mut c_void, Probe>(symbol) };
    let run = |original, input: &Input| {
        let mut trace = Trace::default();
        // SAFETY: Both records remain live across the synchronous fixture.
        unsafe { probe(original, input, &mut trace) };
        trace
    };

    let explicit = Input {
        serials: [u32::MAX - 3, 0, u32::MAX, 1, 2, 8, 8, 10],
        resizing: 1,
        acks: [8, 0, u32::MAX, 10],
        acks_present: 15,
        reenter: 1,
    };
    let expected = run(1, &explicit);
    assert_eq!(expected.result[0].matched, 7);
    assert_eq!(expected.events[0].configuration, 6);
    assert_eq!(expected.events[0].newest, 8);
    assert_eq!(expected.events[1].newest, 9);
    assert_eq!(run(0, &explicit), expected);

    let no_initial_ack = Input {
        acks_present: 14,
        ..explicit
    };
    let expected = run(1, &no_initial_ack);
    assert_eq!(expected.warnings, 1);
    assert_eq!(run(0, &no_initial_ack), expected);

    let mut random = 0x7d13_451c_69ea_b0f5u64;
    let mut next = || {
        random ^= random << 13;
        random ^= random >> 7;
        random ^= random << 17;
        random as u32
    };
    const CASES: usize = 2048;
    for sequence in 0..CASES {
        let base = next();
        let serials = std::array::from_fn(|_| base.wrapping_add(next() % 8));
        let input = Input {
            serials,
            resizing: next(),
            acks: std::array::from_fn(|_| base.wrapping_add(next() % 9)),
            acks_present: next() & 15,
            reenter: (next() & 1) as c_int,
        };
        assert_eq!(
            run(0, &input),
            run(1, &input),
            "configure queue sequence {sequence}"
        );
    }
    // SAFETY: No later code calls the fixture.
    assert_eq!(unsafe { dlclose(library) }, 0);
    println!("{CASES} sequences of {ACKS} acks and configure retirements matched Mutter 51.1");
}

const HEADER: &str = r#"
#include <glib.h>
#include <stdint.h>
typedef struct { uintptr_t storage[4]; } Gr8PendingConfigurations;
typedef struct { uintptr_t storage[3]; } Gr8ConfigureSnapshots;
enum { GR8_CONFIGURE_ACKNOWLEDGED = 1 };
typedef struct { uint32_t storage[2]; } Gr8PendingConfigureAck;
typedef struct { gboolean has_acked_configure_serial; uint32_t acked_configure_serial; Gr8PendingConfigureAck configure_ack; } MetaWaylandSurfaceState;
typedef struct { uint32_t serials[8]; unsigned int resizing; uint32_t acks[4]; unsigned int acks_present; int reenter; } Input;
typedef struct { int configuration, newest; } Release;
typedef struct { int matched, peek, has_pending; uint32_t newest, oldest; int client_resize; } Result;
typedef struct { Result result[4]; Release events[9]; unsigned int releases, warnings; } Trace;
typedef struct { const char *res_class; } MetaWindow;
#define meta_window_get_wm_class(window) ((window)->res_class)
typedef struct MetaWindowWayland MetaWindowWayland;
typedef struct {
  uint32_t serial;
  gboolean is_resizing;
  int id, refs;
  MetaWindowWayland *window;
} MetaWaylandWindowConfiguration;
struct MetaWindowWayland {
  GList *pending_configurations;
  Gr8PendingConfigurations configure_queue;
  Gr8ConfigureSnapshots configure_snapshots;
  MetaWaylandWindowConfiguration *last_acked_configuration, *reenter;
  void *surface;
  Trace *trace;
  int original;
};
typedef void (*ReleaseConfigure) (MetaWaylandWindowConfiguration *);
void gr8_wayland_configure_snapshots_init (Gr8ConfigureSnapshots *);
MetaWaylandWindowConfiguration *gr8_wayland_configure_snapshots_read (const Gr8ConfigureSnapshots *, gboolean);
MetaWaylandWindowConfiguration *gr8_wayland_configure_snapshots_acknowledged (Gr8ConfigureSnapshots *, MetaWaylandWindowConfiguration *, ReleaseConfigure);
void gr8_wayland_configure_snapshots_clear (Gr8ConfigureSnapshots *, gboolean, ReleaseConfigure);
void gr8_wayland_configures_init (Gr8PendingConfigurations *);
void gr8_wayland_configures_finish (Gr8PendingConfigurations *, ReleaseConfigure);
void gr8_wayland_configures_push (Gr8PendingConfigurations *, MetaWaylandWindowConfiguration *, const uint32_t *, const gboolean *);
MetaWaylandWindowConfiguration *gr8_wayland_configures_at (const Gr8PendingConfigurations *, size_t);
MetaWaylandWindowConfiguration *gr8_wayland_configures_find (const Gr8PendingConfigurations *, uint32_t);
gboolean gr8_wayland_configures_get_serial (const Gr8PendingConfigurations *, gboolean, uint32_t *);
gboolean gr8_wayland_configures_is_resizing (const Gr8PendingConfigurations *);
MetaWaylandWindowConfiguration *gr8_wayland_configures_ack (Gr8PendingConfigurations *, uint32_t, ReleaseConfigure);
void gr8_pending_configure_ack_reset (Gr8PendingConfigureAck *);
void gr8_pending_configure_ack_store (Gr8PendingConfigureAck *, uint32_t);
gboolean gr8_pending_configure_ack_get (const Gr8PendingConfigureAck *, uint32_t *);

static gboolean meta_wayland_surface_get_buffer (void *surface) { return surface != NULL; }
static MetaWindow *meta_wayland_surface_get_toplevel_window (void *surface) { return surface; }
static gboolean meta_window_wayland_get_oldest_pending_serial (MetaWindowWayland *wl_window, uint32_t *serial);
static void meta_wayland_window_configuration_unref (MetaWaylandWindowConfiguration *configuration);
static void record_warning (MetaWindowWayland *window, const char *reason, const char *app) {
  g_assert_true (g_str_has_prefix (reason, "Buggy client"));
  g_assert_cmpstr (app, ==, "configure-queue fixture");
  window->trace->warnings++;
}
#undef g_warning
#define g_warning(reason, app) record_warning (wl_window, reason, app)
"#;

const DRIVER: &str = r#"
static gboolean meta_window_wayland_get_oldest_pending_serial (MetaWindowWayland *wl_window, uint32_t *serial) {
  return wl_window->original ? reference_oldest (wl_window, serial)
                             : gr8_wayland_configures_get_serial (&wl_window->configure_queue, FALSE, serial);
}
static void push (MetaWindowWayland *window, MetaWaylandWindowConfiguration *configuration) {
  configuration->refs++;
  if (window->original)
    window->pending_configurations = g_list_prepend (window->pending_configurations, configuration);
  else
    gr8_wayland_configures_push (&window->configure_queue, configuration, &configuration->serial, &configuration->is_resizing);
}
static int configuration_id (MetaWaylandWindowConfiguration *configuration) {
  return configuration ? configuration->id : 0;
}
static void release_placeholder (MetaWaylandWindowConfiguration *configuration) {
  g_assert_cmpint (configuration->refs, ==, 1);
  configuration->refs--;
}
static void meta_wayland_window_configuration_unref (MetaWaylandWindowConfiguration *configuration) {
  MetaWindowWayland *window = configuration->window;
  Trace *trace = window->trace;
  MetaWaylandWindowConfiguration *newest;
  g_assert_cmpint (configuration->refs, ==, 1);
  configuration->refs--;
  if (window->original)
    newest = window->pending_configurations ? window->pending_configurations->data : NULL;
  else
    newest = gr8_wayland_configures_at (&window->configure_queue, 0);
  g_assert_cmpuint (trace->releases, <, 9);
  trace->events[trace->releases++] = (Release) {configuration->id, configuration_id (newest)};
  if (window->reenter) {
    MetaWaylandWindowConfiguration *incoming = window->reenter;
    window->reenter = NULL;
    push (window, incoming);
  }
}
void run_configure_queue_fixture (int original, const Input *input, Trace *trace) {
  MetaWindow surface = { .res_class = "configure-queue fixture" };
  MetaWaylandWindowConfiguration previously_acked = { 0 };
  MetaWindowWayland window = { .original = original, .trace = trace, .surface = &surface };
  MetaWaylandWindowConfiguration configurations[9] = { 0 };
  if (!original) {
    gr8_wayland_configures_init (&window.configure_queue);
    gr8_wayland_configure_snapshots_init (&window.configure_snapshots);
  }
  for (int i = 0; i < 8; i++) {
    configurations[i] = (MetaWaylandWindowConfiguration) {input->serials[i], !!(input->resizing & (1u << i)), i + 1, 0, &window};
    push (&window, &configurations[i]);
  }
  configurations[8] = (MetaWaylandWindowConfiguration) {67, TRUE, 9, 0, &window};
  if (input->reenter)
    window.reenter = &configurations[8];
  for (int i = 0; i < 4; i++) {
    unsigned int serial = input->acks[i];
    gboolean present = (input->acks_present & (1u << i)) != 0;
    MetaWaylandSurfaceState pending = {.has_acked_configure_serial = present, .acked_configure_serial = serial};
    Result *result = &trace->result[i];
    MetaWaylandWindowConfiguration *matched;
    if (original) {
      result->peek = configuration_id (reference_peek (&window, serial));
      matched = reference_acquire (&window, &pending, &result->client_resize);
      result->has_pending = reference_latest (&window, &result->newest);
    } else {
      gr8_pending_configure_ack_reset (&pending.configure_ack);
      if (present)
        gr8_pending_configure_ack_store (&pending.configure_ack, serial);
      result->peek = configuration_id (gr8_wayland_configures_find (&window.configure_queue, serial));
      matched = port_acquire (&window, &pending, &result->client_resize);
      result->has_pending = gr8_wayland_configures_get_serial (&window.configure_queue, TRUE, &result->newest);
    }
    meta_window_wayland_get_oldest_pending_serial (&window, &result->oldest);
    result->matched = configuration_id (matched);
    if (matched) {
      if (original) {
        window.last_acked_configuration = &previously_acked;
      } else if (!gr8_wayland_configure_snapshots_read (&window.configure_snapshots, GR8_CONFIGURE_ACKNOWLEDGED)) {
        previously_acked.refs = 1;
        g_assert_null (gr8_wayland_configure_snapshots_acknowledged (&window.configure_snapshots, &previously_acked, release_placeholder));
      }
      meta_wayland_window_configuration_unref (matched);
    }
  }
  window.reenter = NULL;
  if (original) {
    GList *detached = g_steal_pointer (&window.pending_configurations);
    g_list_free_full (detached, (GDestroyNotify) meta_wayland_window_configuration_unref);
  } else {
    gr8_wayland_configure_snapshots_clear (&window.configure_snapshots, GR8_CONFIGURE_ACKNOWLEDGED, release_placeholder);
    gr8_wayland_configures_finish (&window.configure_queue, meta_wayland_window_configuration_unref);
  }
  g_assert_cmpint (previously_acked.refs, ==, 0);
  for (int i = 0; i < 9; i++)
    g_assert_cmpint (configurations[i].refs, ==, 0);
}
"#;
