// SPDX-License-Identifier: GPL-2.0-or-later

//! Compare the pending xdg_surface acknowledgment and surface-state merging.

use std::collections::BTreeMap;
use std::ffi::{CString, c_char, c_int, c_uint, c_void};
use std::{fs, path::Path, process::Command};

const PIN: &str = "9134e3a5869ce232bf95b77519005865747ba603";
const STEPS: usize = 12;

#[repr(C)]
#[derive(Clone, Copy, Debug)]
struct Step {
    operation: c_uint,
    serial: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Trace {
    present: [c_int; 2],
    serial: [u32; 2],
    errors: c_uint,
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
    let shell_path = "src/wayland/meta-wayland-xdg-shell.c";
    let surface_path = "src/wayland/meta-wayland-surface.c";
    let reference = pinned_source(shell_path);
    let reference_surface = pinned_source(surface_path);
    let port = fs::read_to_string(format!("mutter/{shell_path}")).expect("port xdg source");
    let port_surface =
        fs::read_to_string(format!("mutter/{surface_path}")).expect("port surface source");
    let ack = "static void\nxdg_surface_ack_configure (";
    let reference_ack = block(&reference, ack, "\n}\n");
    let port_ack = block(&port, ack, "\n}\n");
    let reference_reset = reference_surface
        .lines()
        .find(|line| {
            line.trim_start()
                .starts_with("state->has_acked_configure_serial =")
        })
        .expect("pinned reset");
    let port_reset = port_surface
        .lines()
        .find(|line| {
            line.trim_start()
                .starts_with("gr8_pending_configure_ack_reset (")
        })
        .expect("ported reset");
    let reference_merge = block(
        &reference_surface,
        "  if (from->has_acked_configure_serial)\n",
        "\n  if (from->has_new_min_size)",
    );
    let port_merge = port_surface
        .lines()
        .find(|line| {
            line.trim_start()
                .starts_with("gr8_pending_configure_ack_merge (")
        })
        .expect("ported merge");

    let dir = Path::new("build/pending-configure-ack-parity");
    fs::create_dir_all(dir).expect("fixture directory");
    let fixture = dir.join("fixture.c");
    let library_path = dir.join("fixture.so");
    fs::write(
        &fixture,
        format!(
            "{HEADER}\nstatic void reference_ack ({reference_ack}\n}}\n\
             static void port_ack ({port_ack}\n}}\n\
             static void reference_reset (MetaWaylandSurfaceState *state) {{\n{reference_reset}\n}}\n\
             static void port_reset (MetaWaylandSurfaceState *state) {{\n{port_reset}\n}}\n\
             static void reference_merge (MetaWaylandSurfaceState *from, MetaWaylandSurfaceState *to) {{\n  if (from->has_acked_configure_serial)\n{reference_merge}\n}}\n\
             static void port_merge (MetaWaylandSurfaceState *from, MetaWaylandSurfaceState *to) {{\n{port_merge}\n}}\n{DRIVER}"
        ),
    )
    .expect("write comparison fixture");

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
            .arg("-lm")
            .arg("-o")
            .arg(&library_path)
            .status()
            .expect("compile ack fixture")
            .success()
    );
    CString::new(library_path.as_os_str().as_encoded_bytes()).expect("fixture library path")
}

fn compare_wire(original: &Path, port: &Path) {
    let read = |path: &Path| {
        let log = fs::read_to_string(path).expect("read Wayland client trace");
        let mut tests = BTreeMap::<String, Vec<(usize, &str, usize)>>::new();
        let mut current = None;
        let mut surfaces = BTreeMap::new();
        let mut serials = BTreeMap::new();
        let mut next_surface = 0;
        for line in log.lines() {
            if let Some((_, name)) = line
                .strip_prefix("test:")
                .and_then(|line| line.rsplit_once("mutter:"))
            {
                current = Some(name.trim());
                surfaces.clear();
                serials.clear();
                next_surface = 0;
                continue;
            }
            let Some(name) = current else { continue };
            let Some((_, event)) = line.split_once("{Default Queue}") else {
                continue;
            };
            let event = event.trim_start().trim_start_matches("-> ");
            let Some((object, call)) = event.split_once('.') else {
                continue;
            };
            let Some((method, arguments)) =
                call.strip_suffix(')').and_then(|call| call.split_once('('))
            else {
                continue;
            };
            if method == "get_xdg_surface" && object.starts_with("xdg_wm_base#") {
                let (xdg, surface) = arguments
                    .strip_prefix("new id ")
                    .unwrap()
                    .split_once(", ")
                    .unwrap();
                let id = next_surface;
                next_surface += 1;
                surfaces.insert(xdg, id);
                surfaces.insert(surface, id);
                tests
                    .entry(name.to_owned())
                    .or_default()
                    .push((id, "new", 0));
                continue;
            }
            if method == "destroy" {
                surfaces.remove(object);
                continue;
            }
            let Some(&id) = surfaces.get(object) else {
                continue;
            };
            let serial = match method {
                "configure" if object.starts_with("xdg_surface#") => {
                    let next_serial = serials.len();
                    *serials.entry((id, arguments)).or_insert(next_serial)
                }
                "ack_configure" => serials[&(id, arguments)],
                "commit" if object.starts_with("wl_surface#") => 0,
                _ => continue,
            };
            tests.entry(name.to_owned()).or_default().push((
                id,
                match method {
                    "configure" => "configure",
                    "ack_configure" => "ack",
                    _ => "commit",
                },
                serial,
            ));
        }
        tests
    };
    let reference = read(original);
    for name in ["popup-focus", "fullscreen-after-tiled"] {
        assert!(
            reference[name].iter().any(|entry| entry.1 == "ack"),
            "missing ack in {name}"
        );
    }
    assert_eq!(reference, read(port), "normalized Wayland configure trace");
    let count: usize = reference.values().map(Vec::len).sum();
    println!("{count} normalized Wayland surface, configure, ack and commit events matched");
}

fn main() {
    let arguments = std::env::args_os().skip(1).collect::<Vec<_>>();
    if let [original, port] = arguments.as_slice() {
        compare_wire(Path::new(original), Path::new(port));
        return;
    }
    assert!(
        arguments.is_empty(),
        "expected original and GR8 Wayland client logs"
    );
    let path = compare_library();
    // SAFETY: Keep the produced library loaded while its functions are called.
    let library = unsafe { dlopen(path.as_ptr(), 2) };
    assert!(!library.is_null());
    // SAFETY: The symbol name is NUL-terminated and the library is live.
    let symbol = unsafe { dlsym(library, c"run_pending_ack_fixture".as_ptr()) };
    assert!(!symbol.is_null());
    type Probe = unsafe extern "C" fn(c_int, *const Step, *mut Trace);
    // SAFETY: The fixture defines this exact function signature.
    let probe = unsafe { std::mem::transmute::<*mut c_void, Probe>(symbol) };
    let run = |original, steps: &[Step; STEPS]| {
        let mut traces = [Trace::default(); STEPS];
        // SAFETY: Both arrays remain live across the synchronous fixture.
        unsafe { probe(original, steps.as_ptr(), traces.as_mut_ptr()) };
        traces
    };

    let batch = [
        (0, u32::MAX),
        (6, 0),
        (4, 0),
        (6, 0),
        (0, 0),
        (6, 0),
        (2, 19),
        (7, 0),
        (8, 0),
        (1, 21),
        (7, 0),
        (5, 0),
    ]
    .map(|(operation, serial)| Step { operation, serial });
    let reference = run(1, &batch);
    assert_eq!(reference[3].present, [0, 1]);
    assert_eq!(reference[3].serial[1], u32::MAX);
    assert_eq!(reference[5].present, [1, 1]);
    assert_eq!(reference[5].serial, [0, 0]);
    assert_eq!(reference[6].errors, 1);
    assert_eq!(reference[10].serial, [21, 21]);
    assert_eq!(run(0, &batch), reference);

    let mut random = 0xe349_5f1c_8b92_74a6u64;
    let mut next = || {
        random ^= random << 13;
        random ^= random >> 7;
        random ^= random << 17;
        random as u32
    };
    const CASES: usize = 2048;
    for sequence in 0..CASES {
        let steps = std::array::from_fn(|_| Step {
            operation: next() % 9,
            serial: next(),
        });
        assert_eq!(
            run(0, &steps),
            run(1, &steps),
            "pending ack sequence {sequence}"
        );
    }
    // SAFETY: No later code calls the fixture.
    assert_eq!(unsafe { dlclose(library) }, 0);
    println!("{CASES} sequences of {STEPS} pending ack requests and merges matched Mutter 51.1");
}

const HEADER: &str = r#"
#include <assert.h>
#include <stddef.h>
#include <stdint.h>
#include <string.h>
typedef int gboolean;
#define FALSE 0
#define TRUE 1
#define XDG_WM_BASE_ERROR_INVALID_SURFACE_STATE 4
typedef struct { uint32_t storage[2]; } Gr8PendingConfigureAck;
typedef struct {
  gboolean has_acked_configure_serial;
  uint32_t acked_configure_serial;
  Gr8PendingConfigureAck configure_ack;
} MetaWaylandSurfaceState;
typedef struct { MetaWaylandSurfaceState *pending; } MetaWaylandSurface;
struct wl_client;
struct wl_resource { MetaWaylandSurface *surface; unsigned int errors; };
typedef struct { unsigned int operation; uint32_t serial; } Step;
typedef struct { int present[2]; uint32_t serial[2]; unsigned int errors; } Trace;
void gr8_pending_configure_ack_reset (Gr8PendingConfigureAck *);
void gr8_pending_configure_ack_store (Gr8PendingConfigureAck *, uint32_t);
void gr8_pending_configure_ack_merge (const Gr8PendingConfigureAck *, Gr8PendingConfigureAck *);
gboolean gr8_pending_configure_ack_get (const Gr8PendingConfigureAck *, uint32_t *);

static MetaWaylandSurface *surface_from_xdg_surface_resource (struct wl_resource *resource) {
  return resource->surface;
}
static MetaWaylandSurfaceState *meta_wayland_surface_get_pending_state (MetaWaylandSurface *surface) {
  return surface->pending;
}
static void wl_resource_post_error (struct wl_resource *resource, int error, const char *reason) {
  assert (error == XDG_WM_BASE_ERROR_INVALID_SURFACE_STATE);
  assert (strcmp (reason, "underlying wl_surface already destroyed") == 0);
  resource->errors++;
}
"#;

const DRIVER: &str = r#"
void run_pending_ack_fixture (int original, const Step steps[12], Trace traces[12]) {
  MetaWaylandSurfaceState state[2] = { 0 };
  MetaWaylandSurface surface = { 0 };
  struct wl_resource resource = { .surface = &surface };
  void (*ack) (struct wl_client *, struct wl_resource *, uint32_t) = original ? reference_ack : port_ack;
  void (*reset) (MetaWaylandSurfaceState *) = original ? reference_reset : port_reset;
  void (*merge) (MetaWaylandSurfaceState *, MetaWaylandSurfaceState *) = original ? reference_merge : port_merge;

  reset (&state[0]);
  reset (&state[1]);
  for (int i = 0; i < 12; i++) {
    const Step step = steps[i];
    if (step.operation < 4) {
      surface.pending = step.operation < 2 ? &state[step.operation] : NULL;
      ack (NULL, &resource, step.serial);
    } else if (step.operation < 6) {
      reset (&state[step.operation - 4]);
    } else if (step.operation < 8) {
      merge (&state[step.operation - 6], &state[7 - step.operation]);
    } else {
      merge (&state[1], &state[1]);
    }
    traces[i].errors = resource.errors;
    for (int item = 0; item < 2; item++) {
      traces[i].serial[item] = UINT32_MAX - 1;
      if (original) {
        traces[i].present[item] = state[item].has_acked_configure_serial;
        if (traces[i].present[item])
          traces[i].serial[item] = state[item].acked_configure_serial;
      } else {
        traces[i].present[item] = gr8_pending_configure_ack_get (&state[item].configure_ack, &traces[i].serial[item]);
        assert (traces[i].present[item] == gr8_pending_configure_ack_get (&state[item].configure_ack, NULL));
      }
    }
  }
}
"#;
