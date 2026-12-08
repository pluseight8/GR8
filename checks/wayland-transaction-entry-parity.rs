// SPDX-License-Identifier: GPL-2.0-or-later

//! Compare the archived entry payload operations with the native Rust owner.

use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::{fs, path::Path, process::Command};

const PIN: &str = "9134e3a5869ce232bf95b77519005865747ba603";
const TRANSACTION: &str = "src/wayland/meta-wayland-transaction.c";
const CAPACITY: usize = 1024;
const STEPS: usize = 40;

#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
struct Step {
    operation: u32,
    entry: u32,
    value: u32,
}

type Replay = unsafe extern "C" fn(*const Step, usize, *mut u64) -> usize;

// SAFETY: Linux dynamic loader signatures.
unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlerror() -> *const c_char;
    fn dlclose(handle: *mut c_void) -> c_int;
}

fn function<'a>(source: &'a str, name: &str) -> &'a str {
    let signature = format!("\n{name} (");
    let body = source.find(&signature).expect(name);
    let start = source[..body].rfind('\n').expect("return type");
    let end = body + source[body..].find("\n}\n").expect("function end") + 3;
    &source[start..end]
}

fn fixture(port: bool) -> CString {
    let transaction = if port {
        fs::read_to_string(format!("mutter/{TRANSACTION}")).expect("read the port")
    } else {
        let output = Command::new("git")
            .args(["show", &format!("{PIN}:{TRANSACTION}")])
            .output()
            .expect("read pinned source");
        assert!(output.status.success());
        String::from_utf8(output.stdout).expect("archived source")
    };
    let mut capsule = HEADER.to_owned();
    if port {
        let declarations = transaction
            .split_once("\nMetaWaylandTransactionEntry * gr8_transaction_entry_new")
            .expect("hidden entry ABI")
            .1
            .split_once("#pragma GCC visibility pop")
            .expect("end of entry ABI")
            .0;
        capsule.push_str("\nMetaWaylandTransactionEntry * gr8_transaction_entry_new");
        capsule.push_str(declarations);
        capsule.push_str(function(&transaction, "release_entry_buffer"));
    }
    for name in [
        "meta_wayland_transaction_entry_free",
        "meta_wayland_transaction_apply_subsurface_position",
        "meta_wayland_transaction_add_subsurface_position",
        "meta_wayland_transaction_entry_merge_into",
        "meta_wayland_transaction_merge_pending_state",
    ] {
        capsule.push_str(function(&transaction, name));
    }
    capsule.push_str(DRIVER);

    let directory = Path::new("build/wayland-transaction-entry-parity");
    fs::create_dir_all(directory).expect("fixture directory");
    let label = if port { "port" } else { "original" };
    let source = directory.join(format!("{label}.c"));
    let library = directory.join(format!("{label}.so"));
    fs::write(&source, capsule).expect("write fixture");
    let flags = Command::new("pkg-config")
        .args(["--cflags", "--libs", "gobject-2.0"])
        .output()
        .expect("query GObject flags");
    assert!(flags.status.success());
    let mut compiler = Command::new(std::env::var_os("CC").unwrap_or_else(|| "cc".into()));
    compiler
        .args([
            "-std=c17",
            "-Wall",
            "-Wextra",
            "-Werror",
            "-fPIC",
            "-shared",
            "-Wl,--exclude-libs,ALL,--gc-sections,-z,defs",
        ])
        .arg(&source);
    if port {
        compiler.arg("-DPORT").arg(
            std::env::var_os("GR8_WORKAREA_ARCHIVE")
                .unwrap_or_else(|| "build/mutter/src/libgr8-workarea.a".into()),
        );
    }
    assert!(
        compiler
            .args(
                std::str::from_utf8(&flags.stdout)
                    .unwrap()
                    .split_whitespace()
            )
            .args(["-lm", "-o"])
            .arg(&library)
            .status()
            .expect("compile comparison fixture")
            .success()
    );
    CString::new(library.as_os_str().as_encoded_bytes()).expect("fixture pathname")
}

fn run_fixture(port: bool, inputs: &[[Step; STEPS]]) -> (*mut c_void, Vec<Vec<u64>>) {
    let path = fixture(port);
    // SAFETY: The produced library stays loaded during its export calls.
    unsafe {
        let handle = dlopen(path.as_ptr(), 2);
        if handle.is_null() {
            panic!("{}", CStr::from_ptr(dlerror()).to_string_lossy());
        }
        let symbol = dlsym(handle, c"replay".as_ptr());
        assert!(!symbol.is_null());
        let replay = std::mem::transmute::<*mut c_void, Replay>(symbol);
        let traces = inputs
            .iter()
            .map(|steps| {
                let mut events = [0; CAPACITY];
                let count = replay(steps.as_ptr(), steps.len(), events.as_mut_ptr());
                events[..count].to_vec()
            })
            .collect();
        (handle, traces)
    }
}

fn main() {
    let mut directed = [Step::default(); STEPS];
    for (step, (operation, entry, value)) in directed.iter_mut().zip([
        (1, 0, 10), // Initial state transfers without a merge.
        (1, 0, 11), // A second pending commit reuses the pending state.
        (2, 0, 0),  // A zero position is set, not absent.
        (3, 0, 0),  // Move a whole cached state to an empty destination.
        (1, 0, 12),
        (2, 0, 7),
        (3, 0, 0), // Merge two cached states and retire the source.
        (4, 1, 0), // Release the latest buffer use before finalizing its state.
    ]) {
        *step = Step {
            operation,
            entry,
            value,
        };
    }
    let mut inputs = vec![directed];
    for seed in 0..256_u32 {
        let mut rng = seed ^ 0x7d45_d2a3;
        inputs.push(std::array::from_fn(|_| {
            rng ^= rng << 13;
            rng ^= rng >> 17;
            rng ^= rng << 5;
            Step {
                operation: 1 + (rng >> 1) % 4,
                entry: rng & 1,
                value: rng.rotate_right(11),
            }
        }));
    }
    let (original_handle, original) = run_fixture(false, &inputs);
    let (port_handle, port) = run_fixture(true, &inputs);
    for (index, (original, port)) in original.iter().zip(port.iter()).enumerate() {
        assert_eq!(original, port, "entry trace {index}");
    }
    // SAFETY: Both previously loaded handles stay open until replay ends.
    unsafe {
        assert_eq!(dlclose(port_handle), 0);
        assert_eq!(dlclose(original_handle), 0);
    }
    println!("256 seeded Wayland entry traces and directed retirement matched Mutter 51.1");
}

const HEADER: &str = r#"
#include <glib-object.h>
#include <stdint.h>

typedef struct { guint serial; guint uses; } MetaWaylandBuffer;
typedef struct {
  GObject parent;
  guint serial;
  union { MetaWaylandBuffer *buffer, *attachment; };
} MetaWaylandSurfaceState;
typedef struct { MetaWaylandSurfaceState *pending_state; struct { int x, y; } sub; } MetaWaylandSurface;
typedef struct {
  MetaWaylandSurfaceState *state;
  gboolean has_sub_pos;
  int x, y;
} MetaWaylandTransactionEntry;
typedef struct { MetaWaylandTransactionEntry *entry; } MetaWaylandTransaction;

enum { CREATE = 1, MERGE, RESET, BUFFER_RELEASE, FINALIZE, ENTRY, PENDING, X, Y };
static uint64_t *events;
static size_t count;
static guint next_serial;

static void record (guint effect, guint value)
{
  g_assert_cmpuint (count, <, 1024);
  events[count++] = ((uint64_t) effect << 32) | value;
}

#ifdef PORT
typedef MetaWaylandSurfaceState PortSurfaceState;
typedef GObjectClass PortSurfaceStateClass;
G_DEFINE_TYPE (PortSurfaceState, fixture_state, G_TYPE_OBJECT)
#else
typedef MetaWaylandSurfaceState ArchiveSurfaceState;
typedef GObjectClass ArchiveSurfaceStateClass;
G_DEFINE_TYPE (ArchiveSurfaceState, fixture_state, G_TYPE_OBJECT)
#endif

static void fixture_state_class_init (GObjectClass *class) { (void) class; }
static void fixture_state_init (MetaWaylandSurfaceState *state) { (void) state; }

static void state_finalized (gpointer serial, GObject *state)
{
  (void) state;
  record (FINALIZE, GPOINTER_TO_UINT (serial));
}

static MetaWaylandSurfaceState *meta_wayland_surface_state_new (void)
{
  MetaWaylandSurfaceState *state = g_object_new (fixture_state_get_type (), NULL);
  state->serial = ++next_serial;
  g_object_weak_ref (G_OBJECT (state), state_finalized, GUINT_TO_POINTER (state->serial));
  record (CREATE, state->serial);
  return state;
}

static void meta_wayland_buffer_dec_use_count (MetaWaylandBuffer *buffer)
{
  g_assert_cmpuint (buffer->uses, ==, 1);
  buffer->uses--;
  record (BUFFER_RELEASE, buffer->serial);
}

static void meta_wayland_surface_state_merge_into (MetaWaylandSurfaceState *from,
                                                   MetaWaylandSurfaceState *to)
{
  record (MERGE, from->serial * 256 + to->serial);
  if (from->buffer)
    {
      if (to->buffer)
        meta_wayland_buffer_dec_use_count (to->buffer);
      to->buffer = g_steal_pointer (&from->buffer);
    }
}

static void meta_wayland_surface_state_reset (MetaWaylandSurfaceState *state)
{
  g_assert_null (state->buffer);
  record (RESET, state->serial);
}

static MetaWaylandTransactionEntry *meta_wayland_transaction_ensure_entry (
  MetaWaylandTransaction *transaction, MetaWaylandSurface *surface)
{
  (void) surface;
  return transaction->entry;
}

#define gr8_pending_attachment_buffer(slot) (*(slot))
"#;

const DRIVER: &str = r#"
typedef struct { uint32_t operation, entry, value; } Step;

#ifdef PORT
#define new_entry() gr8_transaction_entry_new ()
#define entry_state(entry) gr8_transaction_entry_get_state (entry)
#else
#define new_entry() g_new0 (MetaWaylandTransactionEntry, 1)
#define entry_state(entry) ((entry)->state)
#endif

size_t replay (const Step *steps, size_t length, uint64_t *trace)
{
  MetaWaylandTransaction transactions[2];
  MetaWaylandSurface surface = { 0 };
  MetaWaylandBuffer buffers[40] = { 0 };
  events = trace;
  next_serial = count = 0;
  g_assert_cmpuint (length, <=, G_N_ELEMENTS (buffers));
  surface.pending_state = meta_wayland_surface_state_new ();
  for (guint i = 0; i < 2; i++)
    transactions[i].entry = new_entry ();
  for (size_t i = 0; i < length; i++)
    {
      Step step = steps[i];
      MetaWaylandTransaction *transaction = &transactions[step.entry];
      switch (step.operation)
        {
        case 1:
          buffers[i] = (MetaWaylandBuffer) { step.value, 1 };
          surface.pending_state->buffer = &buffers[i];
          meta_wayland_transaction_merge_pending_state (transaction, &surface);
          break;
        case 2:
          meta_wayland_transaction_add_subsurface_position (transaction, &surface,
                                                             (int32_t) step.value,
                                                             ~step.value & 0x7fffffff);
          break;
        case 3:
          meta_wayland_transaction_entry_merge_into (transaction->entry,
                                                      transactions[1 - step.entry].entry);
          break;
        case 4:
          meta_wayland_transaction_entry_free (transaction->entry);
          transaction->entry = new_entry ();
          break;
        }

      record (PENDING, surface.pending_state->serial);
      for (guint j = 0; j < 2; j++)
        {
          MetaWaylandTransactionEntry *entry = transactions[j].entry;
          MetaWaylandSurfaceState *state = entry_state (entry);
          surface.sub.x = -17;
          surface.sub.y = -31;
          meta_wayland_transaction_apply_subsurface_position (&surface, entry);
          record (ENTRY, state ? state->serial : 0);
          record (X, (guint) surface.sub.x);
          record (Y, (guint) surface.sub.y);
        }
    }
  for (guint i = 0; i < 2; i++)
    meta_wayland_transaction_entry_free (transactions[i].entry);
  g_object_unref (surface.pending_state);
  for (size_t i = 0; i < length; i++)
    g_assert_cmpuint (buffers[i].uses, ==, 0);
  return count;
}
"#;
