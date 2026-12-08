// SPDX-License-Identifier: GPL-2.0-or-later

//! Compare subsurface placement queues against the archived Mutter 51.1 paths.

use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::{fs, path::Path, process::Command};

const PIN: &str = "9134e3a5869ce232bf95b77519005865747ba603";
const SUBSURFACE: &str = "src/wayland/meta-wayland-subsurface.c";
const SURFACE: &str = "src/wayland/meta-wayland-surface.c";
const TRANSACTION: &str = "src/wayland/meta-wayland-transaction.c";
const STEPS: usize = 64;

#[repr(C)]
#[derive(Clone, Copy, Debug)]
struct Step {
    action: u32,
    queue: u32,
    sibling: u32,
    direction: u32,
}

// SAFETY: Linux dynamic loader signatures.
#[link(name = "dl")]
unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlerror() -> *const c_char;
    fn dlclose(handle: *mut c_void) -> c_int;
}

fn archived(path: &str) -> String {
    let output = Command::new("git")
        .args(["show", &format!("{PIN}:{path}")])
        .output()
        .expect("read archived Mutter source");
    assert!(output.status.success());
    String::from_utf8(output.stdout).expect("UTF-8 Mutter source")
}

fn section<'a>(source: &'a str, begin: &str, end: &str) -> &'a str {
    let tail = &source[source.find(begin).expect(begin)..];
    &tail[..tail.find(end).expect(end)]
}

fn comparison_library() -> CString {
    let subsurface = archived(SUBSURFACE);
    let surface = archived(SURFACE);
    let transaction = archived(TRANSACTION);
    let current = fs::read_to_string(Path::new("mutter").join(TRANSACTION)).unwrap();
    let append = section(
        &subsurface,
        "  pending_state->subsurface_placement_ops =",
        "\n}",
    );
    let clear = section(&surface, "  if (state->subsurface_placement_ops)", "\n\n");
    let merge = section(
        &surface,
        "  if (from->subsurface_placement_ops != NULL)",
        "\n\n  if (from->fifo_wait)",
    );
    let destroy = section(
        &subsurface,
        "void\nmeta_wayland_subsurface_destroy_placement_op (",
        "\nstatic void",
    );
    let old_visit = section(
        &transaction,
        "static void\nmeta_wayland_transaction_add_placement_surfaces (",
        "\nvoid\nmeta_wayland_transaction_commit",
    )
    .replace(
        "meta_wayland_transaction_add_placement_surfaces (",
        "legacy_visit (",
    );
    let ensure = section(
        &current,
        "static void\nensure_placement_surfaces (",
        "\n}\n",
    );
    let visit = section(
        &current,
        "static void\nmeta_wayland_transaction_add_placement_surfaces (",
        "\n}\n",
    );
    let visit = format!("{ensure}\n}}\n{visit}\n}}")
        .replace(
            "meta_wayland_transaction_add_placement_surfaces (",
            "port_visit (",
        )
        .replace("MetaWaylandSurfaceState *state", "PortState *state");
    let input = format!(
        "{HEADER}\n{destroy}\n{old_visit}\n{visit}\n\
         static void legacy_push (MetaWaylandSurfaceState *pending_state, MetaWaylandSubsurfacePlacementOp *op) {{\n{append}\n}}\n\
         static void legacy_merge (MetaWaylandSurfaceState *from, MetaWaylandSurfaceState *to) {{\n{merge}\n}}\n\
         static void legacy_clear (MetaWaylandSurfaceState *state) {{\n{clear}\n}}\n{DRIVER}"
    );

    let directory = Path::new("build/wayland-subsurface-placements");
    fs::create_dir_all(directory).expect("fixture directory");
    let source = directory.join("fixture.c");
    let library = directory.join("fixture.so");
    fs::write(&source, input).expect("write fixture");
    let flags = Command::new("pkg-config")
        .args(["--cflags", "--libs", "gobject-2.0"])
        .output()
        .expect("query GObject flags");
    assert!(flags.status.success());
    let flags = String::from_utf8(flags.stdout).expect("read GObject flags");
    let archive = std::env::var_os("GR8_WORKAREA_ARCHIVE")
        .unwrap_or_else(|| "build/mutter/src/libgr8-workarea.a".into());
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
                "-Wl,--exclude-libs,ALL,--gc-sections,-z,defs",
            ])
            .arg(source)
            .arg(archive)
            .args(flags.split_whitespace())
            .args(["-lm", "-o"])
            .arg(&library)
            .status()
            .expect("compile comparison fixture")
            .success()
    );
    CString::new(library.as_os_str().as_encoded_bytes()).expect("fixture pathname")
}

fn main() {
    let library = comparison_library();
    // SAFETY: The loaded fixture exports the declared signature and writes at
    // most the passed capacity. Inputs and outputs live through each call.
    unsafe {
        let handle = dlopen(library.as_ptr(), 2);
        if handle.is_null() {
            panic!("{}", CStr::from_ptr(dlerror()).to_string_lossy());
        }
        let symbol = dlsym(handle, c"replay".as_ptr());
        assert!(!symbol.is_null());
        type Replay = unsafe extern "C" fn(c_int, *const Step, usize, *mut u32, usize) -> usize;
        let replay = std::mem::transmute::<*mut c_void, Replay>(symbol);
        for seed in 0..256_u32 {
            let mut rng = seed ^ 0xc36d_aa31;
            let mut next = || {
                rng ^= rng << 13;
                rng ^= rng >> 17;
                rng ^= rng << 5;
                rng
            };
            let steps: [Step; STEPS] = std::array::from_fn(|_| Step {
                action: next() % 6,
                queue: next() % 2,
                sibling: next() % 3,
                direction: next() % 2,
            });
            let mut original = [0; 8192];
            let mut port = [0; 8192];
            let old = replay(
                0,
                steps.as_ptr(),
                steps.len(),
                original.as_mut_ptr(),
                original.len(),
            );
            let new = replay(
                1,
                steps.as_ptr(),
                steps.len(),
                port.as_mut_ptr(),
                port.len(),
            );
            assert_eq!(port[..new], original[..old], "placement queue trace {seed}");
        }
        assert_eq!(dlclose(handle), 0);
    }
    println!("256 subsurface placement sequences matched archived Mutter 51.1");
}

const HEADER: &str = r#"
#include <glib-object.h>
#include <stdint.h>

typedef GObject MetaWaylandSurface;
typedef struct
{
  unsigned int placement;
  MetaWaylandSurface *surface;
  MetaWaylandSurface *sibling;
} MetaWaylandSubsurfacePlacementOp;
typedef struct { GSList *subsurface_placement_ops; } MetaWaylandSurfaceState;
typedef struct { uintptr_t storage[3]; } Gr8PendingSubsurfacePlacements;
typedef struct { Gr8PendingSubsurfacePlacements subsurface_placement_ops; } PortState;
typedef struct { uint32_t *events; size_t length, capacity; } MetaWaylandTransaction;
typedef struct { uint32_t action, queue, sibling, direction; } Step;

void gr8_pending_subsurface_placements_init (Gr8PendingSubsurfacePlacements *);
void gr8_pending_subsurface_placements_push (Gr8PendingSubsurfacePlacements *, MetaWaylandSubsurfacePlacementOp);
void gr8_pending_subsurface_placements_merge (Gr8PendingSubsurfacePlacements *, Gr8PendingSubsurfacePlacements *);
gboolean gr8_pending_subsurface_placements_has_pending (const Gr8PendingSubsurfacePlacements *);
void gr8_pending_subsurface_placements_visit (const Gr8PendingSubsurfacePlacements *, gpointer,
                                              void (*) (gpointer, const MetaWaylandSubsurfacePlacementOp *));
void gr8_pending_subsurface_placements_clear (Gr8PendingSubsurfacePlacements *);

static void record (MetaWaylandTransaction *trace, uint32_t event)
{
  g_assert (trace->length < trace->capacity);
  trace->events[trace->length++] = event;
}

static unsigned int surface_id (MetaWaylandSurface *surface)
{
  return GPOINTER_TO_UINT (g_object_get_data (surface, "test-id"));
}

static void meta_wayland_transaction_ensure_entry (MetaWaylandTransaction *transaction,
                                                   MetaWaylandSurface     *surface)
{
  record (transaction, surface_id (surface));
}

typedef struct { MetaWaylandTransaction *trace; unsigned int id; } Lifetime;

static void retired (gpointer data, GObject *object)
{
  Lifetime *lifetime = data;
  g_assert (object != NULL);
  record (lifetime->trace, 0x10000 + lifetime->id);
  g_free (lifetime);
}

static MetaWaylandSurface *new_surface (MetaWaylandTransaction *trace, unsigned int id)
{
  MetaWaylandSurface *surface = g_object_new (G_TYPE_OBJECT, NULL);
  Lifetime *lifetime = g_new (Lifetime, 1);
  *lifetime = (Lifetime) { trace, id };
  g_object_set_data (surface, "test-id", GUINT_TO_POINTER (id));
  g_object_weak_ref (surface, retired, lifetime);
  return surface;
}
"#;

const DRIVER: &str = r#"
size_t replay (int port, const Step *steps, size_t count, uint32_t *events, size_t capacity)
{
  MetaWaylandTransaction trace = { events, 0, capacity };
  MetaWaylandSurfaceState original[2] = { 0 };
  PortState rust[2];
  MetaWaylandSurface *siblings[3] = { NULL, new_surface (&trace, 1), new_surface (&trace, 2) };
  for (size_t i = 0; i < G_N_ELEMENTS (rust); i++)
    gr8_pending_subsurface_placements_init (&rust[i].subsurface_placement_ops);

  for (size_t i = 0; i < count; i++)
    {
      const Step *step = &steps[i];
      unsigned int q = step->queue;
      unsigned int other = 1 - q;
      record (&trace, 0x20000 + i);
      switch (step->action)
        {
        case 0:
        case 1:
        case 2:
          {
            MetaWaylandSubsurfacePlacementOp op = {
              .placement = step->direction,
              .surface = new_surface (&trace, i + 3),
              .sibling = siblings[step->sibling] ? g_object_ref (siblings[step->sibling]) : NULL,
            };
            if (port)
              gr8_pending_subsurface_placements_push (&rust[q].subsurface_placement_ops, op);
            else
              legacy_push (&original[q], g_memdup2 (&op, sizeof (op)));
            break;
          }
        case 3:
          if (port)
            gr8_pending_subsurface_placements_merge (&rust[q].subsurface_placement_ops,
                                                     &rust[other].subsurface_placement_ops);
          else
            legacy_merge (&original[q], &original[other]);
          break;
        case 4:
          if (port)
            port_visit (&trace, &rust[q]);
          else
            legacy_visit (&trace, &original[q]);
          break;
        case 5:
          if (port)
            gr8_pending_subsurface_placements_clear (&rust[q].subsurface_placement_ops);
          else
            {
              legacy_clear (&original[q]);
              original[q].subsurface_placement_ops = NULL;
            }
          break;
        }
      for (size_t j = 0; j < G_N_ELEMENTS (rust); j++)
        record (&trace, port ?
                gr8_pending_subsurface_placements_has_pending (&rust[j].subsurface_placement_ops) :
                original[j].subsurface_placement_ops != NULL);
    }

  /* Only the queues may retain the sibling references during retirement. */
  g_clear_object (&siblings[1]);
  g_clear_object (&siblings[2]);
  for (size_t i = 0; i < G_N_ELEMENTS (rust); i++)
    {
      gr8_pending_subsurface_placements_clear (&rust[i].subsurface_placement_ops);
      legacy_clear (&original[i]);
    }
  return trace.length;
}
"#;
