// SPDX-License-Identifier: GPL-2.0-or-later

//! Compare the archived Wayland commit graph with its Rust replacement.

use std::ffi::{CString, c_char, c_int, c_void};
use std::{fs, path::Path, process::Command};

const PIN: &str = "9134e3a5869ce232bf95b77519005865747ba603";
const TRANSACTION: &str = "src/wayland/meta-wayland-transaction.c";
const EVENTS: usize = 4096;

#[derive(Clone, Copy)]
#[repr(C)]
struct Step {
    action: u32,
    transaction: u32,
    surfaces: u32,
    flags: u32,
}

type Replay = unsafe extern "C" fn(c_int, *const Step, usize, *mut u64) -> usize;

// SAFETY: Linux dynamic loader signatures.
unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlclose(handle: *mut c_void) -> c_int;
}

fn function<'a>(source: &'a str, name: &str) -> &'a str {
    let signature = format!("\n{name} (");
    let body = source.find(&signature).expect(name);
    let start = source[..body].rfind('\n').expect("return type");
    let end = body + source[body..].find("\n}\n").expect("function end") + 3;
    &source[start..end]
}

fn baseline() -> String {
    let output = Command::new("git")
        .args(["show", &format!("{PIN}:{TRANSACTION}")])
        .output()
        .expect("read archived Mutter");
    assert!(output.status.success());
    String::from_utf8(output.stdout).expect("UTF-8 archive")
}

fn adapt_links(name: &str, body: &str) -> String {
    let mut body = body.to_owned();
    match name {
        "meta_wayland_transaction_commit" => {
            let first = body
                .find("      if (surface->transaction.first_committed)")
                .expect("archived surface link append");
            let last = "      surface->transaction.last_committed = transaction;\n";
            let end = first + body[first..].find(last).expect("archived last link") + last.len();
            body.replace_range(
                first..end,
                "      if (!gr8_surface_transactions_append (&surface->chain, transaction))\n\
                         maybe_apply = FALSE;\n",
            );
        }
        "meta_wayland_transaction_apply" => {
            let first = body
                .find("      if (surface->transaction.last_committed == transaction)")
                .expect("archived surface link advance");
            let end = first
                + body[first..]
                    .find("    }\n\n  /* Synchronize child states")
                    .expect("end of archived link advance");
            body.replace_range(
                first..end,
                "      MetaWaylandTransaction *next_transaction =\n\
                       gr8_surface_transactions_advance (surface->chain, transaction);\n\
                     if (next_transaction)\n\
                       ensure_next_candidate (next_transaction, first_candidate);\n",
            );
        }
        "has_dependencies" | "meta_wayland_transaction_consider_surface" => {
            let first = "surface->transaction.first_committed";
            assert!(body.contains(first));
            body = body.replace(first, "gr8_surface_transactions_front (surface->chain)");
        }
        "meta_wayland_transaction_free" => {
            let marker = "  g_clear_pointer (&transaction->buf_sources, g_hash_table_destroy);";
            let start = body.find(marker).expect("archived transaction destruction");
            body.insert_str(
                start,
                "  GHashTableIter iter;\n\
                   MetaWaylandSurface *surface;\n\
                   g_hash_table_iter_init (&iter, transaction->entries);\n\
                   while (g_hash_table_iter_next (&iter, (gpointer *) &surface, NULL))\n\
                     gr8_surface_transactions_withdraw (surface->chain, transaction);\n",
            );
        }
        _ => {}
    }
    body
}

fn append_variant(builder: &mut String, prefix: &str, port: bool) {
    let source = baseline();
    let functions = [
        "ensure_next_candidate",
        "meta_wayland_transaction_apply",
        "has_dependencies",
        "meta_wayland_transaction_maybe_apply_one",
        "meta_wayland_transaction_maybe_apply",
        "meta_wayland_transaction_consider_surface",
        "meta_wayland_transaction_commit",
        "meta_wayland_transaction_free",
    ];
    for name in functions {
        builder.push_str(&format!("#define {name} {prefix}_{name}\n"));
    }

    builder.push_str("void meta_wayland_transaction_free (MetaWaylandTransaction *);\n");
    for name in functions {
        if name == "meta_wayland_transaction_free" {
            builder.push_str("\n#undef g_free\n#define g_free finish_transaction\n");
        }
        let body = function(&source, name);
        if port {
            builder.push_str(&adapt_links(name, body));
        } else {
            builder.push_str(body);
        }
        if name == "meta_wayland_transaction_free" {
            builder.push_str("\n#undef g_free\n");
        }
    }
    for name in functions {
        builder.push_str(&format!("#undef {name}\n"));
    }
}

fn fixture() -> CString {
    let mut capsule = HEADER.to_owned();
    append_variant(&mut capsule, "legacy", false);
    append_variant(&mut capsule, "port", true);
    capsule.push_str(DRIVER);

    let directory = Path::new("build/wayland-transaction-graph-parity");
    fs::create_dir_all(directory).unwrap();
    let source = directory.join("fixture.c");
    let library = directory.join("fixture.so");
    fs::write(&source, capsule).unwrap();
    let flags = Command::new("pkg-config")
        .args(["--cflags", "--libs", "gobject-2.0"])
        .output()
        .unwrap();
    assert!(flags.status.success());
    let archive = std::env::var_os("GR8_WORKAREA_ARCHIVE")
        .unwrap_or_else(|| "build/mutter/src/libgr8-workarea.a".into());
    assert!(
        Command::new(std::env::var_os("CC").unwrap_or_else(|| "cc".into()))
            .args([
                "-std=c17",
                "-Wall",
                "-Wextra",
                "-Werror",
                "-Wno-unused-parameter",
                "-Wno-sign-compare",
                "-fPIC",
                "-shared",
                "-Wl,--exclude-libs,ALL,--gc-sections,-z,defs",
            ])
            .arg(source)
            .arg(archive)
            .args(
                std::str::from_utf8(&flags.stdout)
                    .unwrap()
                    .split_whitespace()
            )
            .args(["-lm", "-o"])
            .arg(&library)
            .status()
            .unwrap()
            .success()
    );
    CString::new(library.as_os_str().as_encoded_bytes()).unwrap()
}

fn main() {
    let path = fixture();
    // SAFETY: The library stays loaded until its tests return.
    unsafe {
        let library = dlopen(path.as_ptr(), 2);
        assert!(!library.is_null());
        let replay = dlsym(library, c"replay".as_ptr());
        let verify = dlsym(library, c"verify_directed".as_ptr());
        assert!(!replay.is_null() && !verify.is_null());
        let replay: Replay = std::mem::transmute(replay);
        let verify: unsafe extern "C" fn() = std::mem::transmute(verify);
        let mut seed = 0xc13e_f71cu32;
        for case in 0..512 {
            let steps: [Step; 96] = std::array::from_fn(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                Step {
                    action: (seed >> 28) % 8,
                    transaction: (seed >> 16) % 24,
                    surfaces: (seed >> 2) & 31,
                    flags: (seed >> 10) & 31,
                }
            });
            let mut original = [0; EVENTS];
            let mut port = [0; EVENTS];
            let expected = replay(0, steps.as_ptr(), steps.len(), original.as_mut_ptr());
            let actual = replay(1, steps.as_ptr(), steps.len(), port.as_mut_ptr());
            assert_eq!(port[..actual], original[..expected], "schedule {case}");
        }
        verify();
        assert_eq!(dlclose(library), 0);
    }
    println!("512 committed transaction schedules matched Mutter 51.1");
    println!("Directed Wayland successor order and reentrant lifetime checks passed");
}

const HEADER: &str = r#"
#include <glib-object.h>
#include <stdint.h>
#include <stdlib.h>

#define META_WAYLAND_TRANSACTION_NONE ((void *)(uintptr_t) G_MAXSIZE)
enum { CAPACITY = 4096, TRANSACTIONS = 24, SURFACES = 5 };
enum { APPLIED = 1, HEAD, RETIRED };

typedef struct _Fixture Fixture;
typedef struct _MetaWaylandCompositor MetaWaylandCompositor;
typedef struct _MetaWaylandSurface MetaWaylandSurface;
typedef struct _MetaWaylandTransaction MetaWaylandTransaction;
typedef struct _Gr8SurfaceTransactions Gr8SurfaceTransactions;
typedef MetaWaylandSurface MetaSurfaceActor;
typedef void MetaWaylandBuffer;
typedef void ClutterFrameClock;

typedef struct {
  MetaWaylandTransaction *transaction;
  MetaWaylandBuffer *buffer;
  struct { gpointer acquire; } drm_syncobj;
  gpointer subsurface_placement_ops;
  gboolean has_target_time;
  gint64 target_time_us;
  gboolean fifo_wait;
} MetaWaylandSurfaceState;

typedef struct {
  MetaWaylandTransaction *next_transaction;
  MetaWaylandSurfaceState *state;
} MetaWaylandTransactionEntry;

struct _MetaWaylandSurface {
  MetaWaylandCompositor *compositor;
  struct {
    MetaWaylandTransaction *first_committed;
    MetaWaylandTransaction *last_committed;
  } transaction;
  Gr8SurfaceTransactions *chain;
  gboolean fifo_barrier, actor, obscured, mapped;
};

struct _MetaWaylandTransaction {
  GList node;
  MetaWaylandCompositor *compositor;
  MetaWaylandTransaction *next_candidate;
  uint64_t committed_sequence;
  GHashTable *entries;
  GHashTable *buf_sources;
  int64_t target_presentation_time_us;
  guint id;
};

struct _MetaWaylandCompositor {
  GQueue transactions;
  Fixture *fixture;
  gpointer graph;
};

struct _Fixture {
  MetaWaylandCompositor compositor;
  MetaWaylandSurface surfaces[SURFACES];
  MetaWaylandTransaction *slots[TRANSACTIONS];
  gboolean used[TRANSACTIONS];
  uint64_t *events;
  size_t count;
  gboolean port, retiring, teardown;
  void (*during_apply) (Fixture *, MetaWaylandTransaction *, MetaWaylandSurface *);
};

typedef struct { uint32_t action, transaction, surfaces, flags; } Step;
#define CLUTTER_ACTOR(actor) (actor)

gboolean gr8_surface_transactions_append (Gr8SurfaceTransactions **slot,
                                          MetaWaylandTransaction  *transaction);
MetaWaylandTransaction *gr8_surface_transactions_front (Gr8SurfaceTransactions *chain);
MetaWaylandTransaction *gr8_surface_transactions_advance (Gr8SurfaceTransactions *chain,
                                                          MetaWaylandTransaction *transaction);
void gr8_surface_transactions_withdraw (Gr8SurfaceTransactions *chain,
                                        MetaWaylandTransaction *transaction);
void gr8_surface_transactions_free (Gr8SurfaceTransactions *chain);

static void record (Fixture *f, guint effect, guint slot) {
  g_assert_cmpuint (f->count, <, CAPACITY);
  f->events[f->count++] = ((uint64_t) effect << 32) | slot;
}

static void finish_transaction (MetaWaylandTransaction *t) {
  Fixture *f = t->compositor->fixture;
  g_assert_true (f->slots[t->id] == t);
  f->slots[t->id] = NULL;
  if (!f->teardown)
    record (f, f->retiring ? RETIRED : APPLIED, t->id);
  g_free (t);
}

static MetaWaylandTransactionEntry *meta_wayland_transaction_get_entry (
    MetaWaylandTransaction *t, MetaWaylandSurface *surface) {
  return g_hash_table_lookup (t->entries, surface);
}
static void meta_wayland_transaction_apply_subsurface_position (
    MetaWaylandSurface *surface, MetaWaylandTransactionEntry *entry) {}
static void meta_wayland_surface_apply_placement_ops (
    MetaWaylandSurface *surface, MetaWaylandSurfaceState *state) {}
static int meta_wayland_transaction_compare (const void *left, const void *right) {
  /* The fixture models unrelated surface siblings. */
  return 0;
}
static void meta_wayland_surface_apply_state (
    MetaWaylandSurface *surface, MetaWaylandSurfaceState *state) {
  Fixture *f = surface->compositor->fixture;
  if (f->during_apply)
    f->during_apply (f, state->transaction, surface);
}
static void meta_wayland_transaction_sync_child_states (MetaWaylandSurface *surface) {}
static MetaSurfaceActor *meta_wayland_surface_get_actor (MetaWaylandSurface *surface) {
  return surface->actor ? surface : NULL;
}
static gboolean meta_surface_actor_is_effectively_obscured (MetaSurfaceActor *actor) {
  return actor->obscured;
}
static gboolean clutter_actor_is_mapped (MetaSurfaceActor *actor) {
  return actor->mapped;
}
static gboolean meta_wayland_transaction_add_drm_syncobj_source (
    MetaWaylandTransaction *t, MetaWaylandBuffer *buffer, gpointer acquire) {
  return FALSE;
}
static gboolean meta_wayland_transaction_add_dma_buf_source (
    MetaWaylandTransaction *t, MetaWaylandBuffer *buffer) {
  return FALSE;
}
static void meta_wayland_transaction_add_placement_surfaces (
    MetaWaylandTransaction *t, MetaWaylandSurfaceState *state) {}
static ClutterFrameClock *clutter_actor_pick_frame_clock (MetaSurfaceActor *actor, gpointer unused) {
  return NULL;
}
static void clutter_frame_clock_add_future_time (ClutterFrameClock *clock, int64_t time) {}
static void meta_wayland_compositor_add_timed_transaction (
    MetaWaylandCompositor *compositor, MetaWaylandTransaction *t) {}
static GQueue *meta_wayland_compositor_get_committed_transactions (MetaWaylandCompositor *compositor) {
  return &compositor->transactions;
}
"#;

const DRIVER: &str = r#"
enum { BUFFER_BLOCKED = 1, TIMED_BLOCKED = 2, FIFO_WAIT = 4, LINK_ONLY = 8 };

static Fixture *fixture_new (gboolean port, uint64_t *events) {
  Fixture *f = g_new0 (Fixture, 1);
  f->compositor.fixture = f;
  g_queue_init (&f->compositor.transactions);
  f->events = events;
  f->port = port;
  for (guint i = 0; i < SURFACES; i++) {
    f->surfaces[i].compositor = &f->compositor;
    f->surfaces[i].actor = TRUE;
    f->surfaces[i].mapped = TRUE;
  }
  return f;
}

static void release_entry (MetaWaylandTransactionEntry *entry) {
  g_free (entry->state);
  g_free (entry);
}

static void commit (Fixture *f, guint id, guint mask, guint flags) {
  if (f->used[id])
    return;
  MetaWaylandTransaction *t = g_new0 (MetaWaylandTransaction, 1);
  t->id = id;
  t->compositor = &f->compositor;
  t->entries = g_hash_table_new_full (NULL, NULL, NULL, (GDestroyNotify) release_entry);
  if (flags & BUFFER_BLOCKED) {
    t->buf_sources = g_hash_table_new (NULL, NULL);
    g_hash_table_add (t->buf_sources, t);
  }
  if (flags & TIMED_BLOCKED)
    t->target_presentation_time_us = G_MAXINT64;
  for (guint i = 0; i < SURFACES; i++) {
    if (!(mask & (1u << i)))
      continue;
    MetaWaylandTransactionEntry *entry = g_new0 (MetaWaylandTransactionEntry, 1);
    if (!(flags & LINK_ONLY)) {
      entry->state = g_new0 (MetaWaylandSurfaceState, 1);
      entry->state->transaction = t;
      entry->state->fifo_wait = (flags & FIFO_WAIT) != 0;
    }
    g_hash_table_insert (t->entries, &f->surfaces[i], entry);
  }
  f->slots[id] = t;
  f->used[id] = TRUE;
  if (f->port)
    port_meta_wayland_transaction_commit (t);
  else
    legacy_meta_wayland_transaction_commit (t);
}

static void reconsider (Fixture *f, MetaWaylandTransaction *t) {
  if (f->port)
    port_meta_wayland_transaction_maybe_apply (t);
  else
    legacy_meta_wayland_transaction_maybe_apply (t);
}

static void consider_surface (Fixture *f, MetaWaylandSurface *surface) {
  if (f->port)
    port_meta_wayland_transaction_consider_surface (surface);
  else
    legacy_meta_wayland_transaction_consider_surface (surface);
}

static void withdraw (Fixture *f, MetaWaylandTransaction *t) {
  if (f->port)
    port_meta_wayland_transaction_free (t);
  else
    legacy_meta_wayland_transaction_free (t);
}

static MetaWaylandTransaction *head (Fixture *f, guint index) {
  MetaWaylandSurface *surface = &f->surfaces[index];
  return f->port ? gr8_surface_transactions_front (surface->chain) :
    surface->transaction.first_committed;
}

static void snapshot (Fixture *f) {
  for (guint i = 0; i < SURFACES; i++) {
    MetaWaylandTransaction *t = head (f, i);
    record (f, HEAD, t ? t->id + 1 : 0);
  }
}

static void fixture_free (Fixture *f) {
  f->teardown = TRUE;
  while (!g_queue_is_empty (&f->compositor.transactions)) {
    MetaWaylandTransaction *t = g_queue_peek_head (&f->compositor.transactions);
    withdraw (f, t);
  }
  for (guint i = 0; i < SURFACES; i++) {
    if (f->surfaces[i].chain)
      gr8_surface_transactions_free (f->surfaces[i].chain);
  }
  g_free (f);
}

static void unstick (Fixture *f) {
  for (guint i = 0; i < SURFACES; i++)
    f->surfaces[i].fifo_barrier = FALSE;
  for (guint i = 0; i < TRANSACTIONS; i++) {
    MetaWaylandTransaction *t = f->slots[i];
    if (!t)
      continue;
    t->target_presentation_time_us = 0;
    if (t->buf_sources)
      g_hash_table_remove_all (t->buf_sources);
  }
  for (guint i = 0; i < SURFACES; i++)
    consider_surface (f, &f->surfaces[i]);
  for (guint i = 0; i < TRANSACTIONS; i++) {
    if (f->slots[i])
      reconsider (f, f->slots[i]);
    g_assert_null (f->slots[i]);
  }
}

size_t replay (int port, const Step *steps, size_t count, uint64_t *events) {
  Fixture *f = fixture_new (port, events);
  for (size_t i = 0; i < count; i++) {
    Step step = steps[i];
    MetaWaylandTransaction *t = f->slots[step.transaction];
    MetaWaylandSurface *surface = &f->surfaces[step.transaction % SURFACES];
    switch (step.action) {
    case 0: case 1: case 2:
      commit (f, step.transaction, step.surfaces, step.flags);
      break;
    case 3:
      if (t && t->buf_sources) {
        g_hash_table_remove_all (t->buf_sources);
        reconsider (f, t);
      }
      break;
    case 4:
      if (t) {
        t->target_presentation_time_us = 0;
        reconsider (f, t);
      }
      break;
    case 5:
      surface->fifo_barrier = (step.flags & 1) != 0;
      consider_surface (f, surface);
      break;
    case 6:
      surface->obscured = (step.flags & 2) != 0;
      surface->mapped = (step.flags & 4) == 0;
      consider_surface (f, surface);
      break;
    default:
      surface->actor = (step.flags & 8) == 0;
      consider_surface (f, surface);
      break;
    }
    snapshot (f);
  }
  unstick (f);
  snapshot (f);
  size_t used = f->count;
  fixture_free (f);
  return used;
}

static void add_during_apply (Fixture *f, MetaWaylandTransaction *t, MetaWaylandSurface *surface) {
  f->during_apply = NULL;
  g_assert_true (head (f, 0) == t);
  g_assert_true (head (f, 1) == t);
  commit (f, 5, 1, 0);
}

static void verify_order (gboolean port, uint64_t *events) {
  Fixture *f = fixture_new (port, events);
  commit (f, 0, 3, BUFFER_BLOCKED);
  commit (f, 4, 4, 0);
  commit (f, 2, 2, 0);
  commit (f, 1, 1, 0);
  commit (f, 3, 3, 0);
  g_assert_cmpuint (f->count, ==, 1);
  f->during_apply = add_during_apply;
  unstick (f);
  const guint expected[] = {4, 0, 2, 1, 3, 5};
  g_assert_cmpuint (f->count, ==, G_N_ELEMENTS (expected));
  for (guint i = 0; i < G_N_ELEMENTS (expected); i++)
    g_assert_cmpuint (events[i], ==, ((uint64_t) APPLIED << 32) | expected[i]);
  fixture_free (f);
}

void verify_directed (void) {
  uint64_t events[CAPACITY];
  verify_order (FALSE, events);
  verify_order (TRUE, events);

  Fixture *f = fixture_new (TRUE, events);
  commit (f, 0, 3, BUFFER_BLOCKED);
  commit (f, 1, 1, 0);
  commit (f, 2, 3, 0);
  MetaWaylandTransaction *old_head = f->slots[0];
  g_assert_null (gr8_surface_transactions_advance (f->surfaces[0].chain, f->slots[1]));
  g_assert_true (head (f, 0) == old_head);
  f->retiring = TRUE;
  withdraw (f, f->slots[1]);
  f->retiring = FALSE;
  g_assert_true (head (f, 0) == old_head);
  g_assert_true (head (f, 1) == old_head);
  unstick (f);
  const uint64_t expected[] = {
    ((uint64_t) RETIRED << 32) | 1,
    ((uint64_t) APPLIED << 32) | 0,
    ((uint64_t) APPLIED << 32) | 2,
  };
  g_assert_cmpuint (f->count, ==, G_N_ELEMENTS (expected));
  for (guint i = 0; i < G_N_ELEMENTS (expected); i++)
    g_assert_cmpuint (events[i], ==, expected[i]);
  fixture_free (f);
}
"#;
