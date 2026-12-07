// SPDX-License-Identifier: GPL-2.0-or-later

//! Compare configure reference replacement, including reentry during native destruction.

use std::ffi::{CString, c_char, c_int, c_uint, c_void};
use std::{fs, path::Path, process::Command};

const PIN: &str = "9134e3a5869ce232bf95b77519005865747ba603";
const MOVES: usize = 6;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Trace {
    wire: [c_uint; 3],
    geometry: [c_uint; 2],
    observed_release: [c_uint; 2],
    sent: c_uint,
    acknowledged: c_uint,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
struct Move {
    flags: c_uint,
    can_move: c_int,
    matched: c_int,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct MoveTrace {
    flags: c_uint,
    x: c_int,
    y: c_int,
}

// SAFETY: Linux dynamic loader signatures.
unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlclose(handle: *mut c_void) -> c_int;
}

fn pinned_source(path: &str) -> String {
    let output = Command::new("git")
        .args(["show", &format!("{PIN}:{path}")])
        .output()
        .expect("read pin");
    assert!(output.status.success());
    String::from_utf8(output.stdout).expect("pin UTF-8")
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

fn compare_library() -> CString {
    let native_path = "src/wayland/meta-window-wayland.c";
    let reference = pinned_source(native_path);
    let native_refs = pinned_source("src/wayland/meta-wayland-window-configuration.c");
    let port = fs::read_to_string(format!("mutter/{native_path}")).expect("read port source");
    let configure = "\nmeta_window_wayland_configure (";
    let reference_send = block(&reference, configure, "\n}\n");
    let port_send = block(&port, configure, "\n}\n");
    let reference_ack = block(
        &reference,
        "      g_clear_pointer (&wl_window->last_acked_configuration,\n",
        "\n  /* Force unconstrained move",
    );
    let port_ack = block(
        &port,
        "        gr8_wayland_configure_snapshots_acknowledged (",
        "\n  /* Force unconstrained move",
    );
    let retain = block(
        &native_refs,
        "\nmeta_wayland_window_configuration_ref (",
        "\n}\n",
    );
    let release = block(
        &native_refs,
        "\nmeta_wayland_window_configuration_unref (",
        "\n}\n",
    );
    let move_prefix = "  if (can_move_now)\n    {\n      new_x = constrained_rect.x;\n";
    let move_end = "\n  if (new_x != frame_rect.x || new_y != frame_rect.y)";
    let reference_move = block(&reference, move_prefix, move_end);
    let port_move = block(&port, move_prefix, move_end);
    let apply_prefix = "    flags |= META_MOVE_RESIZE_MOVE_ACTION;\n\n";
    let apply_end = "\n  if (rect.width != frame_rect.width || rect.height != frame_rect.height)";
    let reference_apply = block(&reference, apply_prefix, apply_end);
    let port_apply = block(&port, apply_prefix, apply_end);

    let dir = Path::new("build/wayland-configure-snapshots-parity");
    fs::create_dir_all(dir).expect("fixture directory");
    let fixture = dir.join("fixture.c");
    let library_path = dir.join("fixture.so");
    fs::write(
        &fixture,
        format!(
            "{HEADER}\nstatic MetaWaylandWindowConfiguration *meta_wayland_window_configuration_ref ({retain}\n}}\n\
             static void meta_wayland_window_configuration_unref ({release}\n}}\n\
             static void reference_send ({reference_send}\n}}\n\
             static void port_send ({port_send}\n}}\n\
             static void reference_ack (MetaWindowWayland *wl_window, MetaWaylandWindowConfiguration *acked_configuration) {{\n\
               if (acked_configuration) {{\n      g_clear_pointer (&wl_window->last_acked_configuration,\n{reference_ack}\n}}\n\
             static MetaWaylandWindowConfiguration *port_ack (MetaWindowWayland *wl_window, MetaWaylandWindowConfiguration *acked_configuration) {{\n\
               MetaWaylandWindowConfiguration *retired_acked_configuration = NULL;\n\
               if (acked_configuration) {{\n      retired_acked_configuration = gr8_wayland_configure_snapshots_acknowledged ({port_ack}\n\
               return retired_acked_configuration;\n}}\n\
             static void reference_defer (MetaWindowWayland *wl_window, gboolean can_move_now, unsigned int flags, MoveTrace *output) {{\n\
               int new_x, new_y; Position constrained_rect = {{120, 80}}, temporary_rect = {{31, 44}};\n{move_prefix}{reference_move}\n\
               output->x = new_x; output->y = new_y;\n}}\n\
             static void port_defer (MetaWindowWayland *wl_window, gboolean can_move_now, unsigned int flags, MoveTrace *output) {{\n\
               int new_x, new_y; Position constrained_rect = {{120, 80}}, temporary_rect = {{31, 44}};\n{move_prefix}{port_move}\n\
               output->x = new_x; output->y = new_y;\n}}\n\
             static unsigned int reference_apply (MetaWindowWayland *wl_window, gboolean found, unsigned int flags) {{\n\
               gboolean acked_configuration = found;\n{reference_apply}\nreturn flags;\n}}\n\
             static unsigned int port_apply (MetaWindowWayland *wl_window, gboolean found, unsigned int flags) {{\n\
               gboolean acked_configuration = found;\n{port_apply}\nreturn flags;\n}}\n{DRIVER}"
        ),
    )
    .expect("write comparison fixture");

    let flags = Command::new("pkg-config")
        .args(["--cflags", "--libs", "gobject-2.0"])
        .output()
        .expect("GLib flags");
    assert!(flags.status.success());
    let flags = String::from_utf8(flags.stdout).expect("GLib flags UTF-8");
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
                "-fPIC",
                "-shared",
                "-Wl,-z,defs"
            ])
            .arg(fixture)
            .arg(object)
            .args(flags.split_whitespace())
            .args(["-lm", "-o"])
            .arg(&library_path)
            .status()
            .expect("compile configure snapshot fixture")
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
    let symbol = unsafe { dlsym(library, c"run_configure_snapshots_fixture".as_ptr()) };
    assert!(!symbol.is_null());
    type Probe = unsafe extern "C" fn(c_int, c_int, *mut Trace);
    // SAFETY: The fixture defines this exact function signature.
    let probe = unsafe { std::mem::transmute::<*mut c_void, Probe>(symbol) };
    let run = |original, mode| {
        let mut trace = Trace::default();
        // SAFETY: The trace remains live across the synchronous fixture.
        unsafe { probe(original, mode, &mut trace) };
        trace
    };

    let ordinary = run(1, 0);
    assert_eq!(ordinary.observed_release, [0, 0]);
    assert_eq!(
        run(0, 0),
        Trace {
            observed_release: [2, 0],
            ..ordinary
        }
    );
    // SURFACE_CONFIGURE runs before the outer wire send, so the outer configure
    // is the latest publication when that signal causes a nested send.
    let signal = run(1, 1);
    assert_eq!(signal.wire, [1, 3, 2]);
    assert_eq!(signal.sent, 2);
    assert_eq!(signal.observed_release, [0, 0]);
    assert_eq!(
        run(0, 1),
        Trace {
            observed_release: [3, 0],
            ..signal
        }
    );

    // The pinned implementation overwrites the later wire publication when
    // releasing the old reference reenters the actual native configure path.
    let reference = run(1, 2);
    assert_eq!(reference.wire, [1, 2, 3]);
    assert_eq!(reference.observed_release, [0, 0]);
    assert_eq!(reference.sent, 2);
    assert_eq!(
        run(0, 2),
        Trace {
            observed_release: [2, 0],
            sent: 3,
            ..reference
        }
    );

    // Neither ack has applied geometry yet when the destructor is entered.
    // The inner commit applies first and the outer still uses its own snapshot.
    let acked = run(0, 3);
    assert_eq!(acked.geometry, [3, 2]);
    assert_eq!(acked.acknowledged, 2);
    assert_eq!(acked, run(1, 3));

    // SAFETY: Use the live fixture library and a NUL-terminated symbol name.
    let symbol = unsafe { dlsym(library, c"run_deferred_state_fixture".as_ptr()) };
    assert!(!symbol.is_null());
    type DeferredProbe = unsafe extern "C" fn(c_int, *const Move, *mut MoveTrace);
    // SAFETY: The produced fixture defines this exact function signature.
    let deferred = unsafe { std::mem::transmute::<*mut c_void, DeferredProbe>(symbol) };
    let observe = |original, moves: &[Move; MOVES]| {
        let mut trace = [MoveTrace::default(); MOVES];
        // SAFETY: The input and output arrays remain live until the call returns.
        unsafe { deferred(original, moves.as_ptr(), trace.as_mut_ptr()) };
        trace
    };
    let sequence = [
        (32, 1, 0),
        (0, 0, 0),
        (32, 0, 0),
        (0, 1, 0),
        (4, 1, 1),
        (4, 0, 1),
    ]
    .map(|(flags, can_move, matched)| Move {
        flags,
        can_move,
        matched,
    });
    let reference = observe(1, &sequence);
    assert_eq!(reference[3].flags, 0);
    assert_eq!(reference[4].flags, 4 | 512);
    assert_eq!(reference[5].flags, 4);
    assert_eq!(observe(0, &sequence), reference);

    let mut random = 0x46df_7263_0c15_97bdu64;
    let mut next = || {
        random ^= random << 13;
        random ^= random >> 7;
        random ^= random << 17;
        random as u32
    };
    const CASES: usize = 2048;
    for sequence in 0..CASES {
        let moves = std::array::from_fn(|_| Move {
            flags: next() & 1023,
            can_move: (next() & 1) as c_int,
            matched: (next() & 1) as c_int,
        });
        assert_eq!(
            observe(0, &moves),
            observe(1, &moves),
            "deferred state {sequence}"
        );
    }

    // SAFETY: No later code calls the fixture.
    assert_eq!(unsafe { dlclose(library) }, 0);
    println!(
        "configure snapshot publication matched ordinary Mutter 51.1 order and preserved the latest nested wire send"
    );
    println!("{CASES} sequences of {MOVES} deferred Wayland state changes matched Mutter 51.1");
}

const HEADER: &str = r#"
#include <glib-object.h>
#include <stdint.h>
typedef struct { uintptr_t storage[2]; } Gr8ConfigureSnapshots;
typedef struct { int storage; } Gr8DeferredStateChange;
enum { GR8_CONFIGURE_SENT, GR8_CONFIGURE_ACKNOWLEDGED };
enum { META_MOVE_RESIZE_STATE_CHANGED = 1u << 5, META_MOVE_RESIZE_WAYLAND_STATE_CHANGED = 1u << 9 };
typedef struct { int x, y; } Position;
typedef struct { unsigned int flags; int can_move, matched; } Move;
typedef struct { unsigned int flags; int x, y; } MoveTrace;
typedef struct { unsigned int wire[3], geometry[2], observed_release[2], sent, acknowledged; } Trace;
typedef struct Scene Scene;
typedef struct { grefcount ref_count; uint32_t serial; gboolean is_resizing; GObject *config, *window_drag; } MetaWaylandWindowConfiguration;
typedef struct {
  Scene *surface;
  GList *pending_configurations;
  Scene *configure_queue;
  Gr8ConfigureSnapshots configure_snapshots;
  gboolean has_pending_state_change;
  Gr8DeferredStateChange deferred_state_change;
  MetaWaylandWindowConfiguration *last_sent_configuration, *last_acked_configuration;
} MetaWindowWayland;
struct Scene {
  MetaWindowWayland window;
  MetaWaylandWindowConfiguration *nested;
  Trace *trace;
  unsigned int wires, geometry;
  int original, mode;
};

typedef void (*Release)(MetaWaylandWindowConfiguration *);
void gr8_wayland_configure_snapshots_init (Gr8ConfigureSnapshots *);
MetaWaylandWindowConfiguration *gr8_wayland_configure_snapshots_read (const Gr8ConfigureSnapshots *, int);
void gr8_wayland_configure_snapshots_clear (Gr8ConfigureSnapshots *, int, Release);
void gr8_wayland_configure_snapshots_sent (Gr8ConfigureSnapshots *, MetaWaylandWindowConfiguration *, Release);
MetaWaylandWindowConfiguration *gr8_wayland_configure_snapshots_acknowledged (Gr8ConfigureSnapshots *, MetaWaylandWindowConfiguration *, Release);
void gr8_wayland_deferred_state_change_init (Gr8DeferredStateChange *);
void gr8_wayland_deferred_state_change_record (Gr8DeferredStateChange *, unsigned int);
unsigned int gr8_wayland_deferred_state_change_apply (Gr8DeferredStateChange *, unsigned int);

static void meta_wayland_surface_configure_notify (Scene *, MetaWaylandWindowConfiguration *);
static void meta_wayland_surface_queue_flush_frame_callbacks (Scene *scene) { (void) scene; }
static void gr8_wayland_configures_push (Scene **queue, MetaWaylandWindowConfiguration *configuration,
                                        const uint32_t *serial, const gboolean *resizing) {
  (void) serial;
  (void) resizing;
  (*queue)->window.pending_configurations = g_list_prepend ((*queue)->window.pending_configurations, configuration);
}
"#;

const DRIVER: &str = r#"
static unsigned int serial (MetaWaylandWindowConfiguration *configuration) {
  return configuration ? configuration->serial : 0;
}
static unsigned int snapshot (Scene *scene, int acknowledged) {
  MetaWaylandWindowConfiguration *configuration;
  if (scene->original)
    configuration = acknowledged ? scene->window.last_acked_configuration : scene->window.last_sent_configuration;
  else
    configuration = gr8_wayland_configure_snapshots_read (&scene->window.configure_snapshots, acknowledged);
  return serial (configuration);
}
static void send (Scene *scene, MetaWaylandWindowConfiguration *configuration) {
  if (scene->original)
    reference_send (&scene->window, configuration);
  else
    port_send (&scene->window, configuration);
}
static void ack (Scene *scene, MetaWaylandWindowConfiguration *configuration) {
  MetaWaylandWindowConfiguration *owned = meta_wayland_window_configuration_ref (configuration);
  MetaWaylandWindowConfiguration *retired = NULL;
  if (scene->original)
    reference_ack (&scene->window, owned);
  else
    retired = port_ack (&scene->window, owned);
  if (configuration->serial != 1)
    scene->trace->geometry[scene->geometry++] = snapshot (scene, GR8_CONFIGURE_ACKNOWLEDGED);
  g_clear_pointer (&retired, meta_wayland_window_configuration_unref);
}
static void meta_wayland_surface_configure_notify (Scene *scene, MetaWaylandWindowConfiguration *configuration) {
  if (scene->mode == 1 && configuration->serial == 2)
    send (scene, scene->nested);
  scene->trace->wire[scene->wires++] = configuration->serial;
}
static void observe_old_config (gpointer data, GObject *object) {
  Scene *scene = data;
  (void) object;
  scene->trace->observed_release[0] = snapshot (scene, GR8_CONFIGURE_SENT);
  scene->trace->observed_release[1] = snapshot (scene, GR8_CONFIGURE_ACKNOWLEDGED);
  if (scene->mode == 2)
    send (scene, scene->nested);
  if (scene->mode == 3)
    ack (scene, scene->nested);
}
static MetaWaylandWindowConfiguration *new_configuration (unsigned int serial) {
  MetaWaylandWindowConfiguration *configuration = g_new0 (MetaWaylandWindowConfiguration, 1);
  g_ref_count_init (&configuration->ref_count);
  configuration->serial = serial;
  configuration->config = g_object_new (G_TYPE_OBJECT, NULL);
  return configuration;
}
void run_configure_snapshots_fixture (int original, int mode, Trace *trace) {
  Scene scene = { .original = original, .mode = mode, .trace = trace };
  scene.window.surface = &scene;
  scene.window.configure_queue = &scene;
  if (!original)
    gr8_wayland_configure_snapshots_init (&scene.window.configure_snapshots);
  MetaWaylandWindowConfiguration *prior = new_configuration (1);
  MetaWaylandWindowConfiguration *outer = new_configuration (2);
  scene.nested = new_configuration (3);
  if (mode == 3)
    ack (&scene, prior);
  else
    send (&scene, prior);
  g_list_free_full (g_steal_pointer (&scene.window.pending_configurations), (GDestroyNotify) meta_wayland_window_configuration_unref);
  g_object_weak_ref (prior->config, observe_old_config, &scene);
  meta_wayland_window_configuration_unref (prior);
  if (mode == 3)
    ack (&scene, outer);
  else
    send (&scene, outer);
  trace->sent = snapshot (&scene, GR8_CONFIGURE_SENT);
  trace->acknowledged = snapshot (&scene, GR8_CONFIGURE_ACKNOWLEDGED);
  if (original) {
    g_clear_pointer (&scene.window.last_acked_configuration, meta_wayland_window_configuration_unref);
    g_clear_pointer (&scene.window.last_sent_configuration, meta_wayland_window_configuration_unref);
  } else {
    gr8_wayland_configure_snapshots_clear (&scene.window.configure_snapshots, GR8_CONFIGURE_ACKNOWLEDGED, meta_wayland_window_configuration_unref);
    gr8_wayland_configure_snapshots_clear (&scene.window.configure_snapshots, GR8_CONFIGURE_SENT, meta_wayland_window_configuration_unref);
  }
  g_list_free_full (g_steal_pointer (&scene.window.pending_configurations), (GDestroyNotify) meta_wayland_window_configuration_unref);
  if (original && (mode == 2 || mode == 3))
    meta_wayland_window_configuration_unref (scene.nested);
  g_assert_true (g_ref_count_compare (&outer->ref_count, 1));
  g_assert_true (g_ref_count_compare (&scene.nested->ref_count, 1));
  meta_wayland_window_configuration_unref (outer);
  meta_wayland_window_configuration_unref (scene.nested);
}
void run_deferred_state_fixture (gboolean original, const Move moves[6], MoveTrace traces[6]) {
  MetaWindowWayland window = { 0 };
  if (!original)
    gr8_wayland_deferred_state_change_init (&window.deferred_state_change);
  for (int i = 0; i < 6; i++) {
    const Move move = moves[i];
    if (original) {
      reference_defer (&window, move.can_move, move.flags, &traces[i]);
      traces[i].flags = reference_apply (&window, move.matched, move.flags);
    } else {
      port_defer (&window, move.can_move, move.flags, &traces[i]);
      traces[i].flags = port_apply (&window, move.matched, move.flags);
    }
  }
}
"#;
