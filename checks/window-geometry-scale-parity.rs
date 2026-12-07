// SPDX-License-Identifier: GPL-2.0-or-later

//! Compare the applied Wayland scale with pinned Mutter 51.1.

use std::ffi::{CString, c_char, c_float, c_int, c_void};
use std::{fs, path::Path, process::Command};

const PIN: &str = "9134e3a5869ce232bf95b77519005865747ba603";
const STEPS: usize = 8;

#[repr(C)]
#[derive(Clone, Copy, Debug)]
struct Step {
    monitor: c_int,
    actor: c_int,
    desired: c_int,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
struct Trace {
    changed: c_int,
    before: c_int,
    after: c_int,
    actor_scale: c_int,
    actor_saw: c_int,
    factor: c_float,
}

// SAFETY: Linux dynamic loader signatures.
unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlclose(handle: *mut c_void) -> c_int;
}

fn split_function<'a>(source: &'a str, signature: &str) -> &'a str {
    let (_, body) = source.split_once(signature).expect("function starts");
    body.split_once("\n}\n").expect("function ends").0
}

fn compare_library() -> CString {
    let source_path = "src/wayland/meta-window-wayland.c";
    let upstream = Command::new("git")
        .args(["show", &format!("{PIN}:{source_path}")])
        .output()
        .expect("read pin");
    assert!(upstream.status.success());
    let upstream = String::from_utf8(upstream.stdout).expect("pin source UTF-8");
    let signature = "static void\nset_geometry_scale_for_window (";
    let reference_set = split_function(&upstream, signature);
    let reference_monitor = split_function(
        &upstream,
        "static void\nmeta_window_wayland_main_monitor_changed (",
    );
    let reference_before = reference_monitor
        .lines()
        .find(|line| line.starts_with("  int old_geometry_scale = "))
        .expect("applied scale capture");
    let (_, reference_monitor) = reference_monitor
        .split_once("  if (!window->monitor)\n")
        .expect("monitor guard");
    let (reference_monitor, _) = reference_monitor
        .split_once("\n  /* Window size. */")
        .expect("native effects begin");
    let port = fs::read_to_string(format!("mutter/{source_path}")).expect("read port");
    let port_set = split_function(&port, signature);

    let directory = Path::new("build/window-geometry-scale-parity");
    fs::create_dir_all(directory).expect("fixture directory");
    let fixture = directory.join("fixture.c");
    let library_path = directory.join("fixture.so");
    fs::write(
        &fixture,
        format!(
            "{HEADER}\nstatic void reference_set ({reference_set}\n}}\n\
             static void port_set ({port_set}\n}}\n\
             static void reference_plan (MetaWindow *window, Trace *trace) {{\n\
               MetaWindowWayland *wl_window = META_WINDOW_WAYLAND (window);\n\
               {reference_before}\nint geometry_scale;\nfloat scale_factor;\n\
               if (!window->monitor)\n{reference_monitor}\n\
               trace->changed = 1;\ntrace->before = old_geometry_scale;\ntrace->factor = scale_factor;\n}}\n\
             {DRIVER}"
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
            .expect("compile applied scale fixture")
            .success()
    );
    CString::new(library_path.as_os_str().as_encoded_bytes()).expect("fixture library path")
}

fn main() {
    let path = compare_library();
    // SAFETY: The produced library remains loaded during fixture calls.
    let library = unsafe { dlopen(path.as_ptr(), 2) };
    assert!(!library.is_null());
    // SAFETY: The symbol name is NUL-terminated and the library is live.
    let symbol = unsafe { dlsym(library, c"run_scale_fixture".as_ptr()) };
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

    let mut random = 0xa682_73e8_4dd7_3a5cu64;
    let mut next = || {
        random ^= random << 13;
        random ^= random >> 7;
        random ^= random << 17;
        random as u32
    };
    const CASES: usize = 2048;
    for sequence in 0..CASES {
        let steps = std::array::from_fn(|_| Step {
            monitor: (next() & 1) as c_int,
            actor: (next() & 1) as c_int,
            desired: (next() % 4) as c_int + 1,
        });
        let reference = run(1, &steps);
        let port = run(0, &steps);
        for (index, (original, migrated)) in reference.iter().zip(port.iter()).enumerate() {
            assert!(
                original.changed == migrated.changed
                    && original.before == migrated.before
                    && original.after == migrated.after
                    && original.actor_scale == migrated.actor_scale
                    && original.actor_saw == migrated.actor_saw
                    && original.factor.to_bits() == migrated.factor.to_bits(),
                "sequence {sequence} step {index}: {original:?} vs {migrated:?}"
            );
            if original.actor_scale != 0 {
                assert_eq!(original.actor_saw, original.after);
            }
        }
    }
    // SAFETY: All fixture calls have ended.
    assert_eq!(unsafe { dlclose(library) }, 0);
    println!("{CASES} sequences of {STEPS} applied Wayland scale updates matched Mutter 51.1");
}

const HEADER: &str = r#"
#include <stddef.h>
typedef struct { int storage; } Gr8WaylandAppliedGeometryScale;
typedef struct { int previous; float factor; } Gr8GeometryScaleChange;
typedef struct { int monitor, actor, desired; } Step;
typedef struct { int changed, before, after, actor_scale, actor_saw; float factor; } Trace;
typedef struct {
  int geometry_scale, monitor, original;
  Gr8WaylandAppliedGeometryScale applied_geometry_scale;
  Step step;
  Trace *trace;
} MetaWindowWayland;
typedef MetaWindowWayland MetaWindow;
typedef MetaWindowWayland MetaWindowActor;
#define META_WINDOW(value) (value)
#define META_WINDOW_WAYLAND(value) (value)
void gr8_wayland_geometry_scale_init (Gr8WaylandAppliedGeometryScale *);
void gr8_wayland_geometry_scale_store (Gr8WaylandAppliedGeometryScale *, int);
int gr8_wayland_geometry_scale_read (const Gr8WaylandAppliedGeometryScale *);
int gr8_wayland_geometry_scale_plan (const Gr8WaylandAppliedGeometryScale *, int, Gr8GeometryScaleChange *);

static int meta_window_wayland_get_geometry_scale (MetaWindow *window) {
  return window->step.desired;
}
static MetaWindowActor *meta_window_actor_from_window (MetaWindow *window) {
  return window->step.actor ? window : NULL;
}
static int read_scale (MetaWindowWayland *wl_window) {
  return wl_window->original ? wl_window->geometry_scale
                             : gr8_wayland_geometry_scale_read (&wl_window->applied_geometry_scale);
}
static void meta_window_actor_set_geometry_scale (MetaWindowActor *actor, int scale) {
  actor->trace->actor_scale = scale;
  actor->trace->actor_saw = read_scale (actor);
}
"#;

const DRIVER: &str = r#"
void run_scale_fixture (int original, const Step steps[8], Trace traces[8]) {
  MetaWindowWayland window = { .geometry_scale = 1, .original = original };
  if (!original)
    gr8_wayland_geometry_scale_init (&window.applied_geometry_scale);
  for (int i = 0; i < 8; i++) {
    window.monitor = steps[i].monitor;
    window.step = steps[i];
    window.trace = &traces[i];
    if (original) {
      reference_plan (&window, window.trace);
      if (window.trace->changed)
        reference_set (&window, window.step.desired);
    } else if (window.monitor) {
      Gr8GeometryScaleChange change;
      if (gr8_wayland_geometry_scale_plan (&window.applied_geometry_scale, window.step.desired, &change)) {
        window.trace->changed = 1;
        window.trace->before = change.previous;
        window.trace->factor = change.factor;
        port_set (&window, window.step.desired);
      }
    }
    window.trace->after = read_scale (&window);
  }
}
"#;
