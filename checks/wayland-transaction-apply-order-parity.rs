// SPDX-License-Identifier: GPL-2.0-or-later

//! Compare the complete surface application schedule with Mutter 51.1.

use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::{fs, path::Path, process::Command};

const PIN: &str = "9134e3a5869ce232bf95b77519005865747ba603";
const TRANSACTION: &str = "src/wayland/meta-wayland-transaction.c";
const SURFACES: usize = 32;
const EVENTS: usize = 256;

#[repr(C)]
#[derive(Clone, Copy, Debug)]
struct Entry {
    parent: u32,
    new_parent: u32,
    flags: u32,
    successor: u32,
}

#[repr(C)]
#[derive(PartialEq, Eq)]
struct Trace {
    length: usize,
    events: [u32; EVENTS],
}

impl Trace {
    fn new() -> Self {
        Self {
            length: 0,
            events: [0; EVENTS],
        }
    }

    fn events(&self) -> &[u32] {
        &self.events[..self.length]
    }
}

// SAFETY: Linux dynamic loader signatures.
#[link(name = "dl")]
unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlerror() -> *const c_char;
    fn dlclose(handle: *mut c_void) -> c_int;
}

fn comparison_library() -> CString {
    let result = Command::new("git")
        .args(["show", &format!("{PIN}:{TRANSACTION}")])
        .output()
        .expect("read archived Mutter source");
    assert!(result.status.success());
    let body = String::from_utf8(result.stdout).expect("UTF-8 Mutter source");
    let legacy = body
        .split_once("static void\nmeta_wayland_transaction_apply_subsurface_position (")
        .expect("archived apply start")
        .1
        .split_once("static gboolean\nhas_dependencies (")
        .expect("archived apply end")
        .0;
    let input = format!(
        "{HEADER}\nstatic void\nmeta_wayland_transaction_apply_subsurface_position ({legacy}\n{DRIVER}"
    );

    let dir = Path::new("build/wayland-transaction-apply-order");
    fs::create_dir_all(dir).expect("fixture directory");
    let source = dir.join("fixture.c");
    let library = dir.join("fixture.so");
    fs::write(&source, input).expect("write fixture");
    let flags = Command::new("pkg-config")
        .args(["--cflags", "--libs", "glib-2.0"])
        .output()
        .expect("query GLib flags");
    assert!(flags.status.success());
    let flags = String::from_utf8(flags.stdout).expect("read GLib flags");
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
                "-Wno-sign-compare",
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
            .expect("compile application order fixture")
            .success()
    );
    CString::new(library.as_os_str().as_encoded_bytes()).expect("fixture pathname")
}

fn main() {
    let library = comparison_library();
    type Replay = unsafe extern "C" fn(*const Entry, u32, *mut Trace, *mut Trace);
    // SAFETY: The just-built fixture exports the declared ABI. Legal inputs
    // have strictly decreasing parent indices and at most SURFACES entries.
    unsafe {
        let handle = dlopen(library.as_ptr(), 2);
        if handle.is_null() {
            panic!("{}", CStr::from_ptr(dlerror()).to_string_lossy());
        }
        let symbol = dlsym(handle, c"replay".as_ptr());
        assert!(!symbol.is_null());
        let replay = std::mem::transmute::<*mut c_void, Replay>(symbol);
        for seed in 0..1024_u32 {
            let mut rng = seed ^ 0xe7d9_ba33;
            let mut next = || {
                rng ^= rng << 13;
                rng ^= rng >> 17;
                rng ^= rng << 5;
                rng
            };
            let entries: [Entry; SURFACES] = std::array::from_fn(|index| Entry {
                parent: next() % (index as u32 + 1),
                new_parent: next() % (index as u32 + 1),
                flags: next() % 16,
                successor: next() % 5,
            });
            let count = seed % (SURFACES as u32 + 1);
            let (mut reference, mut port) = (Trace::new(), Trace::new());
            replay(entries.as_ptr(), count, &mut reference, &mut port);
            assert_eq!(port.events(), reference.events(), "seed {seed}");
        }
        let chain = [
            Entry {
                parent: 0,
                new_parent: 0,
                flags: 1,
                successor: 0,
            },
            Entry {
                parent: 1,
                new_parent: 0,
                flags: 1,
                successor: 0,
            },
            Entry {
                parent: 2,
                new_parent: 0,
                flags: 1,
                successor: 0,
            },
        ];
        let (mut reference, mut port) = (Trace::new(), Trace::new());
        replay(
            chain.as_ptr(),
            chain.len() as u32,
            &mut reference,
            &mut port,
        );
        assert_eq!(port.events(), reference.events());
        assert_eq!(
            &port.events()[..6],
            &[0x203, 0x202, 0x201, 0x301, 0x302, 0x303]
        );
        assert_eq!(dlclose(handle), 0);
    }
    println!("1024 Wayland transaction application traces matched Mutter 51.1");
}

const HEADER: &str = r#"
#include <glib.h>
#include <stdint.h>
#include <stdlib.h>

#define META_WAYLAND_TRANSACTION_NONE ((void *)(uintptr_t) G_MAXSIZE)

typedef struct _MetaWaylandTransaction MetaWaylandTransaction;
typedef struct _MetaWaylandSurface MetaWaylandSurface;
typedef struct {
  size_t length;
  uint32_t events[256];
} Trace;
typedef struct {
  void *subsurface_placement_ops;
  MetaWaylandSurface *new_parent;
} MetaWaylandSurfaceState;
typedef struct {
  MetaWaylandTransaction *next_transaction;
  MetaWaylandSurfaceState *state;
  gboolean has_sub_pos;
  int x, y;
} MetaWaylandTransactionEntry;
struct _MetaWaylandSurface {
  uint32_t id;
  gboolean roleless;
  Trace *trace;
  struct { MetaWaylandSurface *parent; } applied_state;
  struct { MetaWaylandTransaction *first_committed, *last_committed; } transaction;
  struct { int x, y; } sub;
};
struct _MetaWaylandTransaction {
  uint64_t committed_sequence;
  MetaWaylandTransaction *next_candidate;
  GHashTable *entries;
};

static void record (Trace *trace, uint32_t event)
{
  g_assert (trace->length < G_N_ELEMENTS (trace->events));
  trace->events[trace->length++] = event;
}

static MetaWaylandTransactionEntry *
meta_wayland_transaction_get_entry (MetaWaylandTransaction *transaction, MetaWaylandSurface *surface)
{
  return g_hash_table_lookup (transaction->entries, surface);
}

MetaWaylandSurface *gr8_transaction_surface_parent (MetaWaylandSurface *surface)
{
  return surface->applied_state.parent;
}

MetaWaylandSurface *meta_wayland_surface_get_toplevel (MetaWaylandSurface *surface)
{
  if (surface->roleless)
    return NULL;
  while (surface->applied_state.parent)
    surface = surface->applied_state.parent;
  return surface;
}

static void
meta_wayland_surface_apply_placement_ops (MetaWaylandSurface *surface, MetaWaylandSurfaceState *state)
{
  if (state->subsurface_placement_ops)
    {
      record (surface->trace, 0x100 + surface->id);
      surface->applied_state.parent = state->new_parent;
    }
}

static void meta_wayland_surface_apply_state (MetaWaylandSurface *surface, MetaWaylandSurfaceState *state)
{
  g_assert (state);
  record (surface->trace, 0x200 + surface->id);
}

static void meta_wayland_transaction_sync_child_states (MetaWaylandSurface *surface)
{
  record (surface->trace, 0x300 + surface->id);
}

static void meta_wayland_transaction_free (MetaWaylandTransaction *transaction)
{
  g_hash_table_destroy (g_steal_pointer (&transaction->entries));
}

struct Gr8TransactionSurfaceTree {
  MetaWaylandSurface *(*parent) (MetaWaylandSurface *);
  MetaWaylandSurface *(*toplevel) (MetaWaylandSurface *);
};
extern void gr8_wayland_transaction_apply (
  MetaWaylandTransaction *, MetaWaylandTransaction **, MetaWaylandSurface **, unsigned int,
  const struct Gr8TransactionSurfaceTree *,
  void (*) (MetaWaylandTransaction *, MetaWaylandSurface *),
  gboolean (*) (MetaWaylandTransaction *, MetaWaylandTransaction **, MetaWaylandSurface *),
  void (*) (MetaWaylandSurface *));
"#;

const DRIVER: &str = r#"
typedef struct { uint32_t parent, new_parent, flags, successor; } Input;

static void prepare (MetaWaylandTransaction *transaction, MetaWaylandSurface *surface)
{
  MetaWaylandTransactionEntry *entry = meta_wayland_transaction_get_entry (transaction, surface);
  meta_wayland_transaction_apply_subsurface_position (surface, entry);
  if (entry->state)
    meta_wayland_surface_apply_placement_ops (surface, entry->state);
}

static gboolean apply (MetaWaylandTransaction *transaction, MetaWaylandTransaction **first,
                       MetaWaylandSurface *surface)
{
  MetaWaylandTransactionEntry *entry = meta_wayland_transaction_get_entry (transaction, surface);
  if (entry->state)
    meta_wayland_surface_apply_state (surface, entry->state);
  if (entry->next_transaction)
    ensure_next_candidate (entry->next_transaction, first);
  else
    surface->transaction.last_committed = NULL;
  surface->transaction.first_committed = entry->next_transaction;
  return entry->state != NULL;
}

static void run (const Input *input, unsigned int count, Trace *trace,
                 MetaWaylandSurface *surfaces, gboolean port)
{
  MetaWaylandTransaction transaction = { .entries = g_hash_table_new (NULL, NULL) };
  MetaWaylandTransaction successors[4] = { 0 };
  MetaWaylandTransactionEntry entries[32];
  MetaWaylandSurfaceState states[32];
  MetaWaylandTransaction *first = META_WAYLAND_TRANSACTION_NONE;

  for (unsigned int i = 0; i < G_N_ELEMENTS (successors); i++)
    successors[i].committed_sequence = i + 1;
  for (unsigned int i = 0; i < count; i++)
    {
      const Input *entry = &input[i];
      MetaWaylandTransaction *next = entry->successor ? &successors[entry->successor - 1] : NULL;
      surfaces[i] = (MetaWaylandSurface) {
        .id = i + 1,
        .trace = trace,
        .roleless = !!(entry->flags & 8),
        .applied_state = { entry->parent ? &surfaces[entry->parent - 1] : NULL },
        .transaction = { &transaction, next ? next : &transaction },
      };
      states[i] = (MetaWaylandSurfaceState) {
        .subsurface_placement_ops = entry->flags & 2 ? &entries[i] : NULL,
        .new_parent = entry->new_parent ? &surfaces[entry->new_parent - 1] : NULL,
      };
      entries[i] = (MetaWaylandTransactionEntry) {
        .next_transaction = next,
        .state = entry->flags & 1 ? &states[i] : NULL,
        .has_sub_pos = !!(entry->flags & 4),
        .x = (int) i + 1,
        .y = -(int) i - 1,
      };
      g_hash_table_insert (transaction.entries, &surfaces[i], &entries[i]);
    }
  if (port)
    {
      unsigned int n_keys;
      g_autofree void **keys = g_hash_table_get_keys_as_array (transaction.entries, &n_keys);
      const struct Gr8TransactionSurfaceTree tree = {
        gr8_transaction_surface_parent, meta_wayland_surface_get_toplevel,
      };
      gr8_wayland_transaction_apply (&transaction, &first, (MetaWaylandSurface **) keys, n_keys, &tree,
                                     prepare, apply, meta_wayland_transaction_sync_child_states);
      meta_wayland_transaction_free (&transaction);
    }
  else
    meta_wayland_transaction_apply (&transaction, &first);
  g_assert_null (transaction.entries);

  for (MetaWaylandTransaction *next = first; next != META_WAYLAND_TRANSACTION_NONE;
       next = next->next_candidate)
    record (trace, 0x400 + next->committed_sequence);
  for (unsigned int i = 0; i < count; i++)
    {
      MetaWaylandSurface *surface = &surfaces[i];
      MetaWaylandTransaction *next = surface->transaction.first_committed;
      record (trace, surface->sub.x ? 0x500 + (unsigned int) surface->sub.x : 0x500);
      g_assert_cmpint (surface->sub.x, ==, -surface->sub.y);
      record (trace, next ? 0x600 + next->committed_sequence : 0x600);
    }
}

void replay (const Input *input, unsigned int count, Trace *reference, Trace *port)
{
  MetaWaylandSurface surfaces[32];
  g_assert_cmpuint (count, <=, G_N_ELEMENTS (surfaces));
  /* Both runs use the same addresses for hash order and toplevel comparison. */
  run (input, count, reference, surfaces, FALSE);
  run (input, count, port, surfaces, TRUE);
}
"#;
