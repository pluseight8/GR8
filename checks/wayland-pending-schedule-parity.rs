// SPDX-License-Identifier: GPL-2.0-or-later

//! Compare the archived Mutter handlers with the maintained timestamp fix.

use std::ffi::{CString, c_char, c_int, c_void};
use std::{fs, path::Path, process::Command};

const PIN: &str = "9134e3a5869ce232bf95b77519005865747ba603";

// SAFETY: Linux dynamic loader signatures.
unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlclose(handle: *mut c_void) -> c_int;
}

fn source(file: &str, reference: bool) -> String {
    let path = format!("src/wayland/meta-wayland-{file}.c");
    if reference {
        let output = Command::new("git")
            .args(["show", &format!("{PIN}:{path}")])
            .output()
            .expect("read Mutter pin");
        assert!(output.status.success());
        return String::from_utf8(output.stdout).expect("upstream source");
    }
    fs::read_to_string(format!("mutter/{path}")).expect("GR8 source")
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

fn compile_fixture() -> CString {
    let surface = source("surface", true);
    let port = source("surface", false);
    let reset = block(&surface, "  state->fifo_wait = FALSE;", "\n}");
    let merge = block(
        &surface,
        "  if (from->fifo_wait)",
        "\n  if (from->has_new_premult)",
    );
    let mut code = format!(
        "{HEADER}\nstatic void ref_reset (MetaWaylandSurfaceState *state) {{\n  state->has_target_time = FALSE;\n  state->fifo_wait = FALSE;{reset}\n}}\n\
         static void ref_merge (MetaWaylandSurfaceState *from, MetaWaylandSurfaceState *to) {{\n{UPSTREAM_TARGET_MERGE}\n  if (from->fifo_wait){merge}\n}}\n"
    );
    let frame_clock = block(
        &port,
        "static gboolean\nsurface_has_fifo_frame_clock (",
        "\n}\n",
    );
    let arm = block(&port, "  if (gr8_pending_schedule_arm_barrier ", "\n    }");
    let ref_arm = block(&surface, "  if (state->fifo_barrier)", "\n    }");
    let params = "MetaWaylandSurfaceState *state, MetaWaylandSurface *surface";
    code.push_str(&format!(
        "static gboolean surface_has_fifo_frame_clock ({frame_clock}\n}}\n\
         static void ref_arm ({params}) {{\n  if (state->fifo_barrier){ref_arm}\n    }}\n}}\n\
         static void port_arm ({params}) {{\n  if (gr8_pending_schedule_arm_barrier {arm}\n    }}\n}}\n"
    ));
    for (prefix, reference) in [("ref_", true), ("port_", false)] {
        for (file, names) in [
            ("fifo", &["set_barrier", "wait_barrier"][..]),
            ("commit-timing", &["commit_timer_set_target_time"][..]),
        ] {
            let source = source(file, reference);
            for name in names {
                let signature = format!("static void\n{name} (");
                let body = block(&source, &signature, "\n}\n");
                code.push_str(&format!("static void\n{prefix}{name} ({body}\n}}\n"));
            }
        }
    }
    for (name, args, marker) in [
        (
            "reset",
            "MetaWaylandSurfaceState *state",
            "gr8_pending_schedule_reset",
        ),
        (
            "merge",
            "MetaWaylandSurfaceState *from, MetaWaylandSurfaceState *to",
            "gr8_pending_schedule_merge",
        ),
        (
            "sync",
            "MetaWaylandSurfaceState *pending",
            "gr8_pending_schedule_update_fifo (&pending->schedule, 0",
        ),
    ] {
        let call = port
            .lines()
            .find(|line| line.trim_start().starts_with(marker))
            .expect(marker);
        code.push_str(&format!(
            "static void port_{name} ({args}) {{\n{call}\n}}\n"
        ));
    }
    let sync_clear = surface
        .lines()
        .find(|line| line.trim_start() == "pending->fifo_wait = FALSE;")
        .expect("pinned synchronized clear");
    code.push_str(&format!(
        "static void ref_sync (MetaWaylandSurfaceState *pending) {{\n{sync_clear}\n}}\n{DRIVER}"
    ));

    let dir = Path::new("build/wayland-pending-schedule-parity");
    fs::create_dir_all(dir).expect("fixture directory");
    let fixture = dir.join("fixture.c");
    let library = dir.join("fixture.so");
    fs::write(&fixture, code).expect("write fixture");
    let flags = Command::new("pkg-config")
        .args(["--libs", "gobject-2.0"])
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
                "-Wno-unused-parameter",
                "-fPIC",
                "-shared",
                "-Wl,-z,defs"
            ])
            .arg(fixture)
            .arg(object)
            .args(flags.split_whitespace())
            .args(["-lm", "-o"])
            .arg(&library)
            .status()
            .expect("compile pending schedule fixture")
            .success()
    );
    CString::new(library.as_os_str().as_encoded_bytes()).expect("fixture library path")
}

fn main() {
    type Run = unsafe extern "C" fn(c_int, u32, u32, u32, u32) -> c_int;
    type Arm = unsafe extern "C" fn(c_int, c_int, c_int) -> c_int;
    let library = compile_fixture();
    // SAFETY: The library was just built, and probe_step has the signature above.
    unsafe {
        let handle = dlopen(library.as_ptr(), 2);
        assert!(!handle.is_null());
        let symbol = dlsym(handle, c"probe_step".as_ptr());
        assert!(!symbol.is_null());
        let run = std::mem::transmute::<*mut c_void, Run>(symbol);
        let arm = dlsym(handle, c"probe_arm_barrier".as_ptr());
        assert!(!arm.is_null());
        let arm = std::mem::transmute::<*mut c_void, Arm>(arm);
        for requested in [0, 1] {
            for actor in [0, 1] {
                for clock in [0, 1] {
                    // The pinned implementation publishes whenever requested.
                    // Maintained Mutter also requires an actor and a frame clock.
                    assert_eq!(
                        arm(requested, actor, clock),
                        requested | ((requested & actor & clock) << 1),
                    );
                }
            }
        }

        assert_eq!(run(0, 0, 0, 0, 0), 0);
        assert_eq!(run(6, 0, 0, 0, 0), 0, "timestamp zero");
        assert_eq!(run(6, 0, 0, 0, u32::MAX), 0, "duplicate before invalid");
        assert_eq!(run(6, 1, 0, 0, u32::MAX), 0, "invalid nanoseconds");
        assert_eq!(run(7, 1, 0, 0, u32::MAX), 0, "destroyed before invalid");
        assert_eq!(
            run(6, 1, u32::MAX, u32::MAX, 999_999_999),
            0,
            "wrapped timestamp"
        );
        assert_eq!(run(4, 0, 0, 0, 0), 0, "merge explicit timestamps");
        assert_eq!(
            run(4, 1, 0, 0, 0),
            0,
            "earlier wrapped timestamp preserves zero"
        );
        assert_eq!(run(3, 0, 0, 0, 0), 0, "reset of a timed owner");
        assert_eq!(run(6, 0, 0, 1, 0), 0, "accept a new timestamp after reset");
        assert_eq!(
            run(4, 0, 0, 0, 0),
            0,
            "merge a later timestamp into a timed owner"
        );
        assert_eq!(run(3, 0, 0, 0, 0), 0);
        assert_eq!(
            run(4, 1, 0, 0, 0),
            0,
            "merge a timestamp into an untimed owner"
        );

        for seed in 0..512_u32 {
            assert_eq!(run(0, 0, 0, 0, 0), 0);
            let mut rng = seed ^ 0xb47c_9af5;
            let mut next = || {
                rng ^= rng << 13;
                rng ^= rng >> 17;
                rng ^= rng << 5;
                rng
            };
            for step in 0..32 {
                let operation = 1 + next() % 9;
                let index = next() % 2;
                assert_eq!(
                    run(operation as c_int, index, next(), next(), next()),
                    0,
                    "pending schedule seed {seed}, step {step}, operation {operation}",
                );
            }
        }
        assert_eq!(dlclose(handle), 0);
    }
    println!(
        "Pending FIFO and commit timing match Mutter 51.1 with the maintained fix over 512 traces"
    );
}

// GNOME Mutter gnome-51 commit 55b4d95a85237ad93a9aad881cba5abb2fee6bdf.
const UPSTREAM_TARGET_MERGE: &str = r#"
  if (from->has_target_time &&
      (!to->has_target_time ||
       from->target_time_us > to->target_time_us))
    {
      to->target_time_us = from->target_time_us;
      to->has_target_time = TRUE;
    }
"#;

// Extracted inherited C is executed against the real Rust object.
const HEADER: &str = r#"
#include <assert.h>
#include <stddef.h>
#include <stdint.h>
#define FALSE 0
#define TRUE 1
#define g_assert_not_reached() assert(0)
typedef int gboolean;
typedef struct { uint64_t storage[2]; } Gr8PendingSchedule;
enum { GR8_PENDING_FIFO_BARRIER = 1, GR8_PENDING_FIFO_WAIT = 2 };
enum { GR8_PENDING_TARGET_ACCEPTED, GR8_PENDING_TARGET_EXISTS, GR8_PENDING_TARGET_INVALID };
enum { WP_COMMIT_TIMER_V1_ERROR_SURFACE_DESTROYED = 1,
       WP_COMMIT_TIMER_V1_ERROR_TIMESTAMP_EXISTS, WP_COMMIT_TIMER_V1_ERROR_INVALID_TIMESTAMP,
       WP_FIFO_V1_ERROR_SURFACE_DESTROYED };
typedef struct {
  int fifo_wait, fifo_barrier, has_target_time;
  int64_t target_time_us;
  Gr8PendingSchedule schedule;
} MetaWaylandSurfaceState;
typedef struct {
  MetaWaylandSurfaceState *pending;
  unsigned *compositor;
  int has_actor, has_clock, fifo_barrier;
} MetaWaylandSurface;
typedef MetaWaylandSurface MetaSurfaceActor;
typedef struct { MetaWaylandSurface *surface; } MetaWaylandFifoSurface, MetaWaylandCommitTimerSurface;
struct wl_client;
struct wl_resource { void *data; unsigned error; };

extern void gr8_pending_schedule_init (Gr8PendingSchedule *);
extern void gr8_pending_schedule_reset (Gr8PendingSchedule *);
extern void gr8_pending_schedule_merge (const Gr8PendingSchedule *, Gr8PendingSchedule *);
extern void gr8_pending_schedule_update_fifo (Gr8PendingSchedule *, unsigned, unsigned);
extern unsigned gr8_pending_schedule_fifo (const Gr8PendingSchedule *);
extern int gr8_pending_schedule_arm_barrier (const Gr8PendingSchedule *,
                                             MetaWaylandSurface *,
                                             int (*) (MetaWaylandSurface *));
extern int gr8_pending_schedule_set_target (Gr8PendingSchedule *, uint32_t, uint32_t, uint32_t);
extern int gr8_pending_schedule_target (const Gr8PendingSchedule *, int64_t *);
#define wl_resource_get_user_data(resource) ((resource)->data)
#define wl_resource_post_error(resource, code, message) ((void) ((resource)->error = (code)))
#define meta_wayland_surface_get_pending_state(surface) ((surface)->pending)
#define CLUTTER_ACTOR(actor) (actor)
#define meta_wayland_surface_get_actor(surface) ((surface)->has_actor ? (surface) : NULL)
#define clutter_actor_pick_frame_clock(actor, hint) ((actor)->has_clock ? (actor) : NULL)
#define meta_wayland_compositor_add_barrier_surface(compositor, surface) (++*(compositor))
"#;

const DRIVER: &str = r#"
int probe_arm_barrier (int requested, int has_actor, int has_clock)
{
  unsigned publications[2] = { 0 };
  MetaWaylandSurface reference = { NULL, &publications[0], has_actor, has_clock, 0 };
  MetaWaylandSurface port = { NULL, &publications[1], has_actor, has_clock, 0 };
  MetaWaylandSurfaceState state = { .fifo_barrier = requested };
  gr8_pending_schedule_init (&state.schedule);
  if (requested)
    gr8_pending_schedule_update_fifo (&state.schedule, GR8_PENDING_FIFO_BARRIER, 0);
  ref_arm (&state, &reference);
  port_arm (&state, &port);
  assert (publications[0] == (unsigned) reference.fifo_barrier);
  assert (publications[1] == (unsigned) port.fifo_barrier);
  return reference.fifo_barrier | (port.fifo_barrier << 1);
}

int probe_step (int operation, uint32_t index, uint32_t hi, uint32_t lo, uint32_t ns)
{
  static MetaWaylandSurfaceState reference[2], port[2];
  MetaWaylandSurface ref_surface = { .pending = &reference[index] };
  MetaWaylandSurface port_surface = { .pending = &port[index] };
  MetaWaylandFifoSurface ref_target = { &ref_surface }, port_target = { &port_surface };
  struct wl_resource ref_resource = { &ref_target, 0 }, port_resource = { &port_target, 0 };
  if (operation == 0)
    for (unsigned i = 0; i < 2; i++)
      {
        reference[i] = (MetaWaylandSurfaceState) { 0 };
        gr8_pending_schedule_init (&port[i].schedule);
      }
  switch (operation)
    {
    case 8: ref_target.surface = port_target.surface = 0; /* fall through */
    case 1:
      ref_set_barrier (0, &ref_resource);
      port_set_barrier (0, &port_resource);
      break;
    case 9: ref_target.surface = port_target.surface = 0; /* fall through */
    case 2:
      ref_wait_barrier (0, &ref_resource);
      port_wait_barrier (0, &port_resource);
      break;
    case 3: ref_reset (&reference[index]); port_reset (&port[index]); break;
    case 4: ref_merge (&reference[index], &reference[1-index]); port_merge (&port[index], &port[1-index]); break;
    case 5: ref_sync (&reference[index]); port_sync (&port[index]); break;
    case 7: ref_target.surface = port_target.surface = 0; /* fall through */
    case 6:
      ref_commit_timer_set_target_time (0, &ref_resource, hi, lo, ns);
      port_commit_timer_set_target_time (0, &port_resource, hi, lo, ns);
      break;
    }
  if (ref_resource.error != port_resource.error)
    return 1;
  for (unsigned i = 0; i < 2; i++)
    {
      unsigned fifo = (reference[i].fifo_barrier ? GR8_PENDING_FIFO_BARRIER : 0) |
                      (reference[i].fifo_wait ? GR8_PENDING_FIFO_WAIT : 0);
      if (fifo != gr8_pending_schedule_fifo (&port[i].schedule))
        return 2;
      int64_t timestamp = 42;
      if (reference[i].has_target_time != gr8_pending_schedule_target (&port[i].schedule, &timestamp))
        return 3;
      if (timestamp != (reference[i].has_target_time ? reference[i].target_time_us : 42))
        return 4;
    }
  return 0;
}
"#;
