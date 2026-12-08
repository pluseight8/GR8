// SPDX-License-Identifier: GPL-2.0-or-later

//! Compare the archived timed queue and transaction readiness with Rust.

use std::ffi::{CString, c_char, c_int, c_void};
use std::{fs, path::Path, process::Command};

const PIN: &str = "9134e3a5869ce232bf95b77519005865747ba603";
const COMPOSITOR: &str = "src/wayland/meta-wayland.c";
const TRANSACTION: &str = "src/wayland/meta-wayland-transaction.c";
const EVENTS: usize = 1024;

#[derive(Clone, Copy, Default)]
#[repr(C)]
struct Step {
    action: u32,
    transaction: u32,
    target: i64,
}

type Replay = unsafe extern "C" fn(c_int, *const Step, usize, *mut u64) -> usize;

// SAFETY: Linux dynamic loader signatures.
unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlclose(handle: *mut c_void) -> c_int;
}

fn archived(path: &str) -> String {
    let output = Command::new("git")
        .args(["show", &format!("{PIN}:{path}")])
        .output()
        .expect("read archived Mutter");
    assert!(output.status.success());
    String::from_utf8(output.stdout).expect("UTF-8 archive")
}

fn function<'a>(source: &'a str, name: &str) -> &'a str {
    let signature = format!("\n{name} (");
    let body = source.find(&signature).expect(name);
    let start = source[..body].rfind('\n').expect("return type");
    let end = body + source[body..].find("\n}\n").expect("function end") + 3;
    &source[start..end]
}

fn fixture() -> CString {
    let old_compositor = archived(COMPOSITOR);
    let old_transaction = archived(TRANSACTION);
    let compositor = fs::read_to_string(format!("mutter/{COMPOSITOR}")).unwrap();
    let transaction = fs::read_to_string(format!("mutter/{TRANSACTION}")).unwrap();
    let mut capsule = HEADER.to_owned();

    capsule.push_str(function(
        &old_transaction,
        "meta_wayland_transaction_get_target_presentation_time_us",
    ));
    let unblock = "meta_wayland_transaction_unblock_timed";
    let legacy_unblock = "legacy_meta_wayland_transaction_unblock_timed";
    capsule.push_str(&function(&old_transaction, unblock).replace(unblock, legacy_unblock));
    let readiness = function(&old_transaction, "has_dependencies");
    capsule.push_str(&readiness.replace("has_dependencies", "legacy_has_dependencies"));
    // Apply just c6c1f2552b to the archived function. Keep the 51.1 timed
    // backend here so the maintained actor-query order can be compared alone.
    assert!(readiness.contains(LEGACY_FIFO));
    capsule.push_str(
        &readiness
            .replace("has_dependencies", "maintained_has_dependencies")
            .replace(LEGACY_FIFO, MAINTAINED_FIFO),
    );
    capsule.push_str(function(&old_compositor, "compare_transaction_times"));
    let add = "meta_wayland_compositor_add_timed_transaction";
    capsule.push_str(&function(&old_compositor, add).replace(add, &format!("legacy_{add}")));
    capsule.push_str(
        &function(
            &old_compositor,
            "clear_time_constraints_for_stage_view_transactions",
        )
        .replace(unblock, legacy_unblock),
    );

    let declarations = compositor
        .split_once("#pragma GCC visibility push(hidden)\nGr8TimedTransactions")
        .unwrap()
        .1
        .split_once("#pragma GCC visibility pop")
        .unwrap()
        .0;
    capsule.push_str("\nGr8TimedTransactions");
    capsule.push_str(declarations);
    capsule.push_str(function(&transaction, unblock));
    for name in [
        add,
        "meta_wayland_compositor_remove_timed_transaction",
        "meta_wayland_compositor_has_timed_transaction",
        "clear_time_constraints_for_transactions",
    ] {
        capsule.push_str(function(&compositor, name));
    }
    let types = transaction
        .split_once("Gr8SurfaceTransactions *(*queue) (MetaWaylandSurface *);")
        .unwrap()
        .1
        .split_once("\nstatic Gr8SurfaceTransactions *\n")
        .unwrap()
        .0;
    capsule.push_str(
        "\ntypedef struct\n{\n  Gr8SurfaceTransactions *(*queue) (MetaWaylandSurface *);",
    );
    capsule.push_str(types);
    for name in [
        "transaction_surface_queue",
        "transaction_actor_is_mapped",
        "transaction_state_waits_for_fifo",
        "transaction_surface_has_fifo_barrier",
        "has_dependencies",
    ] {
        capsule.push_str(function(&transaction, name));
    }
    capsule.push_str(DRIVER);

    let directory = Path::new("build/wayland-timed-transactions-parity");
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
    // SAFETY: Keep the loaded fixture live while calling its exports.
    let library = unsafe { dlopen(path.as_ptr(), 2) };
    assert!(!library.is_null());
    // SAFETY: Both exported symbol names are terminated and the fixture remains loaded.
    let (replay, verify) = unsafe {
        (
            dlsym(library, c"replay".as_ptr()),
            dlsym(library, c"verify_directed".as_ptr()),
        )
    };
    assert!(!replay.is_null() && !verify.is_null());
    // SAFETY: The exports have these exact signatures.
    let (replay, verify): (Replay, unsafe extern "C" fn()) =
        unsafe { (std::mem::transmute(replay), std::mem::transmute(verify)) };
    let deadlines = [1, 2, 2, 3, 5, i64::MAX];
    let mut seed = 0x4abc_6dd8u32;
    for case in 0..512 {
        let steps: [Step; 64] = std::array::from_fn(|_| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            Step {
                action: (seed >> 8) % 14,
                transaction: (seed >> 21) % 8,
                target: deadlines[((seed >> 12) as usize) % deadlines.len()],
            }
        });
        let mut expected = [0; EVENTS];
        let mut actual = [0; EVENTS];
        let mut maintained = [0; EVENTS];
        // SAFETY: The fixture accepts both fixed-size trace buffers and live steps.
        unsafe {
            let before = replay(0, steps.as_ptr(), steps.len(), expected.as_mut_ptr());
            let after = replay(1, steps.as_ptr(), steps.len(), actual.as_mut_ptr());
            let supported = replay(2, steps.as_ptr(), steps.len(), maintained.as_mut_ptr());
            assert_eq!(expected[..before], actual[..after], "schedule {case}");
            assert_eq!(
                expected[..before],
                maintained[..supported],
                "maintained readiness {case}"
            );
        }
    }
    // SAFETY: The directed case retains all fixture objects until dispatch ends.
    unsafe { verify() };
    // SAFETY: No exports are used after closing the fixture.
    assert_eq!(unsafe { dlclose(library) }, 0);
    println!(
        "512 mixed timed and FIFO readiness schedules matched Mutter 51.1 and the maintained FIFO clause"
    );
    println!("surface chain, actor queries and FIFO short-circuit order passed");
    println!("timed fallback source deadline, frame priority, blockers and cancellation passed");
}

const LEGACY_FIFO: &str = r#"      if (!entry || !entry->state)
        continue;

      actor = meta_wayland_surface_get_actor (surface);
      if (!actor || meta_surface_actor_is_effectively_obscured (actor) ||
          !clutter_actor_is_mapped (CLUTTER_ACTOR (actor)))
        continue;

      if (entry->state->fifo_wait && surface->fifo_barrier)
        return TRUE;"#;

const MAINTAINED_FIFO: &str = r#"      if (!entry || !entry->state || !entry->state->fifo_wait ||
          !surface->fifo_barrier)
        continue;

      actor = meta_wayland_surface_get_actor (surface);
      if (actor &&
          !meta_surface_actor_is_effectively_obscured (actor) &&
          clutter_actor_is_mapped (CLUTTER_ACTOR (actor)))
        return TRUE;"#;

const HEADER: &str = r#"
#include <glib-object.h>
#include <stdint.h>

typedef void ClutterStageView;
typedef struct _Gr8TimedTransactions Gr8TimedTransactions;
typedef struct { Gr8TimedTransactions *timed_transactions; } MetaWaylandCompositorPrivate;
typedef struct {
  GObject parent;
  GQueue *timed_transactions;
} MetaWaylandCompositor;
typedef GObjectClass MetaWaylandCompositorClass;
G_DEFINE_TYPE_WITH_PRIVATE (MetaWaylandCompositor, meta_wayland_compositor, G_TYPE_OBJECT)
G_DEFINE_AUTOPTR_CLEANUP_FUNC (MetaWaylandCompositor, g_object_unref)
static void meta_wayland_compositor_init (MetaWaylandCompositor *object) {}
static void meta_wayland_compositor_class_init (MetaWaylandCompositorClass *klass) {}

typedef struct _MetaWaylandTransaction {
  guint id;
  MetaWaylandCompositor *compositor;
  int64_t target_presentation_time_us;
  gpointer buf_sources;
  GHashTable *entries;
} MetaWaylandTransaction;
typedef GHashTable Gr8TransactionEntries;
typedef struct _Gr8BufferSources Gr8BufferSources;
typedef struct _Gr8SurfaceTransactions Gr8SurfaceTransactions;
typedef struct {
  struct { MetaWaylandTransaction *first_committed; } transaction;
  Gr8SurfaceTransactions *transaction_queue;
  gboolean fifo_barrier;
  gboolean has_actor, obscured, mapped;
  guint actor_reads, obscured_reads, mapped_reads;
} MetaWaylandSurface;
gboolean gr8_surface_transactions_append (Gr8SurfaceTransactions **slot,
                                          MetaWaylandTransaction *transaction);
MetaWaylandTransaction *gr8_surface_transactions_front (const Gr8SurfaceTransactions *owner);
void gr8_surface_transactions_withdraw (Gr8SurfaceTransactions *owner,
                                        MetaWaylandTransaction *transaction);
void gr8_surface_transactions_free (Gr8SurfaceTransactions *owner);
enum { GR8_PENDING_FIFO_WAIT = 2 };
typedef struct {
  GObject parent;
  gboolean fifo_wait;
  guint schedule;
} MetaWaylandSurfaceState;
typedef GObjectClass MetaWaylandSurfaceStateClass;
G_DEFINE_TYPE (MetaWaylandSurfaceState, fixture_surface_state, G_TYPE_OBJECT)
static void fixture_surface_state_init (MetaWaylandSurfaceState *object) {}
static void fixture_surface_state_class_init (MetaWaylandSurfaceStateClass *klass) {}
#define gr8_pending_schedule_fifo(schedule) (*(schedule))
typedef struct { MetaWaylandSurfaceState *state; } MetaWaylandTransactionEntry;
MetaWaylandTransactionEntry *gr8_transaction_entry_new (void);
MetaWaylandSurfaceState *gr8_transaction_entry_ensure_state (
  MetaWaylandTransactionEntry *entry, MetaWaylandSurfaceState *(*create) (void));
void gr8_transaction_entry_free (MetaWaylandTransactionEntry *entry,
                                  void (*release_buffer) (MetaWaylandSurfaceState *));
typedef void (*FixtureFenceDispatch) (gpointer, gpointer);
typedef struct {
  GSource * (*explicit) (gpointer, gpointer, uint64_t, FixtureFenceDispatch, gpointer);
  GSource * (*implicit) (gpointer, FixtureFenceDispatch, gpointer);
  FixtureFenceDispatch dispatch;
} Gr8BufferSourceOps;
gboolean gr8_transaction_buffer_sources_admit (Gr8BufferSources **sources, gpointer buffer,
                                               gconstpointer acquire, MetaWaylandTransaction *transaction,
                                               const Gr8BufferSourceOps *ops);
void gr8_transaction_buffer_sources_free (Gr8BufferSources *sources);
typedef MetaWaylandSurface MetaSurfaceActor;
#define CLUTTER_ACTOR(actor) (actor)

static MetaSurfaceActor *meta_wayland_surface_get_actor (MetaWaylandSurface *surface) {
  surface->actor_reads++;
  return surface->has_actor ? surface : NULL;
}
static gboolean meta_surface_actor_is_effectively_obscured (MetaSurfaceActor *actor) {
  actor->obscured_reads++;
  return actor->obscured;
}
static gboolean clutter_actor_is_mapped (MetaSurfaceActor *actor) {
  actor->mapped_reads++;
  return actor->mapped;
}

static void meta_wayland_transaction_maybe_apply (MetaWaylandTransaction *transaction);
"#;

const DRIVER: &str = r#"
enum { CAPACITY = 1024, TRANSACTIONS = 8 };
enum { APPLY = 1, BLOCKED, RELEASED, WAITING };

typedef struct { uint32_t action, transaction; int64_t target; } Step;
typedef struct {
  MetaWaylandCompositor *compositor;
  gboolean port;
  gboolean maintained;
  MetaWaylandTransaction slots[TRANSACTIONS];
  MetaWaylandSurface surfaces[TRANSACTIONS];
  MetaWaylandTransactionEntry entries[TRANSACTIONS];
  MetaWaylandTransactionEntry *owned_entries[TRANSACTIONS];
  MetaWaylandSurfaceState *states[TRANSACTIONS];
  uint64_t *events;
  size_t count;
  void (*during_apply) (MetaWaylandTransaction *);
} Fixture;

static Fixture *active;

static MetaWaylandSurfaceState *create_state (void) {
  return g_object_new (fixture_surface_state_get_type (), NULL);
}

static void release_state_buffer (MetaWaylandSurfaceState *state) {}

static MetaWaylandTransactionEntry *entry_at (Fixture *f, guint slot) {
  return f->port ? f->owned_entries[slot] : &f->entries[slot];
}

static void set_fifo_wait (MetaWaylandSurfaceState *state, gboolean wait) {
  state->fifo_wait = wait;
  state->schedule = wait ? GR8_PENDING_FIFO_WAIT : 0;
}

static Fixture *fixture_new (int variant, uint64_t *events) {
  Fixture *f = g_new0 (Fixture, 1);
  f->compositor = g_object_new (meta_wayland_compositor_get_type (), NULL);
  MetaWaylandCompositorPrivate *priv = meta_wayland_compositor_get_instance_private (f->compositor);
  priv->timed_transactions = gr8_timed_transactions_new ();
  f->compositor->timed_transactions = g_queue_new ();
  f->port = variant == 1;
  f->maintained = variant == 2;
  f->events = events;
  for (guint i = 0; i < TRANSACTIONS; i++) {
    MetaWaylandTransaction *t = &f->slots[i];
    t->id = i;
    t->compositor = f->compositor;
    t->entries = g_hash_table_new (NULL, NULL);
    if (!f->port)
      t->buf_sources = g_hash_table_new (NULL, NULL);
    f->surfaces[i].transaction.first_committed = t;
    g_assert_true (gr8_surface_transactions_append (&f->surfaces[i].transaction_queue, t));
    if (f->port) {
      f->owned_entries[i] = gr8_transaction_entry_new ();
      f->states[i] = gr8_transaction_entry_ensure_state (f->owned_entries[i], create_state);
    } else {
      f->states[i] = create_state ();
      f->entries[i].state = f->states[i];
    }
    f->surfaces[i].has_actor = TRUE;
    f->surfaces[i].mapped = TRUE;
    set_fifo_wait (f->states[i], TRUE);
    g_hash_table_insert (t->entries, &f->surfaces[i], entry_at (f, i));
  }
  active = f;
  return f;
}

static void fixture_free (Fixture *f) {
  MetaWaylandCompositorPrivate *priv = meta_wayland_compositor_get_instance_private (f->compositor);
  gr8_timed_transactions_free (priv->timed_transactions);
  g_queue_free (f->compositor->timed_transactions);
  g_object_unref (f->compositor);
  for (guint i = 0; i < TRANSACTIONS; i++) {
    /* A synthetic predecessor from another slot may still be queued. */
    gr8_surface_transactions_withdraw (f->surfaces[i].transaction_queue,
                                      &f->slots[(i+1) % TRANSACTIONS]);
    gr8_surface_transactions_withdraw (f->surfaces[i].transaction_queue, &f->slots[i]);
    gr8_surface_transactions_free (f->surfaces[i].transaction_queue);
    g_hash_table_destroy (f->slots[i].entries);
    if (f->port) {
      gr8_transaction_entry_free (f->owned_entries[i], release_state_buffer);
      if (f->slots[i].buf_sources)
        gr8_transaction_buffer_sources_free (f->slots[i].buf_sources);
    } else {
      g_object_unref (f->states[i]);
      g_hash_table_destroy (f->slots[i].buf_sources);
    }
  }
  active = NULL;
  g_free (f);
}

static void record (guint effect, guint slot) {
  g_assert_cmpuint (active->count, <, CAPACITY);
  active->events[active->count++] = ((uint64_t) effect << 32) | slot;
}

static gboolean is_waiting (Fixture *f, MetaWaylandTransaction *t) {
  if (f->port)
    return meta_wayland_compositor_has_timed_transaction (f->compositor, t);
  return t->target_presentation_time_us != 0;
}

static gboolean readiness_blocked (Fixture *f, MetaWaylandTransaction *t) {
  if (f->port)
    return has_dependencies (t);
  return f->maintained ? maintained_has_dependencies (t) : legacy_has_dependencies (t);
}

static void meta_wayland_transaction_maybe_apply (MetaWaylandTransaction *t) {
  g_assert_false (is_waiting (active, t));
  gboolean blocked = readiness_blocked (active, t);
  record (blocked ? BLOCKED : APPLY, t->id);
  if (active->during_apply)
    active->during_apply (t);
}

static GSource *fixture_explicit (gpointer buffer, gpointer timeline, uint64_t point,
                                  FixtureFenceDispatch dispatch, gpointer data) {
  return NULL;
}

static GSource *fixture_implicit (gpointer buffer, FixtureFenceDispatch dispatch, gpointer data) {
  return g_timeout_source_new (G_MAXUINT);
}

static void fixture_dispatch (gpointer buffer, gpointer data) {
}

static void set_fence (MetaWaylandTransaction *t, gboolean enabled) {
  if (active->port) {
    static const Gr8BufferSourceOps ops = { fixture_explicit, fixture_implicit, fixture_dispatch };
    Gr8BufferSources *owner = t->buf_sources;
    if (enabled && !owner) {
      g_assert_true (gr8_transaction_buffer_sources_admit (&owner, t, NULL, t, &ops));
      t->buf_sources = owner;
    } else if (!enabled && owner)
      gr8_transaction_buffer_sources_free (g_steal_pointer (&t->buf_sources));
  } else if (enabled)
    g_hash_table_add (t->buf_sources, t);
  else
    g_hash_table_remove (t->buf_sources, t);
}

static void enqueue (Fixture *f, MetaWaylandTransaction *t, int64_t target) {
  if (f->port) {
    meta_wayland_compositor_add_timed_transaction (f->compositor, t, target);
  } else {
    if (!is_waiting (f, t))
      t->target_presentation_time_us = target;
    legacy_meta_wayland_compositor_add_timed_transaction (f->compositor, t);
  }
}

static void release_at (Fixture *f, int64_t target) {
  gboolean released = f->port ? clear_time_constraints_for_transactions (f->compositor, target) :
    clear_time_constraints_for_stage_view_transactions (f->compositor, NULL, target);
  record (RELEASED, !!released);
}

static void set_predecessor (Fixture *f, guint slot, gboolean blocked) {
  MetaWaylandSurface *surface = &f->surfaces[slot];
  MetaWaylandTransaction *next = &f->slots[slot];
  MetaWaylandTransaction *previous = &f->slots[(slot+1) % TRANSACTIONS];
  gr8_surface_transactions_withdraw (surface->transaction_queue, previous);
  gr8_surface_transactions_withdraw (surface->transaction_queue, next);
  surface->transaction.first_committed = blocked ? previous : next;
  if (blocked)
    gr8_surface_transactions_append (&surface->transaction_queue, previous);
  gr8_surface_transactions_append (&surface->transaction_queue, next);
}

size_t replay (int variant, const Step *steps, size_t count, uint64_t *events) {
  Fixture *f = fixture_new (variant, events);
  release_at (f, INT64_MIN);
  for (size_t i = 0; i < count; i++) {
    const Step *step = &steps[i];
    MetaWaylandTransaction *t = &f->slots[step->transaction];
    MetaWaylandSurface *surface = &f->surfaces[step->transaction];
    guint alternate = (step->transaction+1) % TRANSACTIONS;
    gboolean flag = step->target % 2;
    switch (step->action) {
      case 0: case 1: case 2: enqueue (f, t, step->target); break;
      case 3: release_at (f, step->target); break;
      case 4: set_fence (t, flag); break;
      case 5: surface->fifo_barrier = flag; break;
      case 6: surface->has_actor = flag; break;
      case 7: surface->obscured = flag; break;
      case 8: surface->mapped = flag; break;
      case 9: set_fifo_wait (f->states[step->transaction], flag); break;
      case 10: set_predecessor (f, step->transaction, flag); break;
      case 11:
        g_hash_table_insert (t->entries, surface, flag ? entry_at (f, step->transaction) : NULL);
        break;
      case 12:
        if (flag)
          g_hash_table_insert (t->entries, &f->surfaces[alternate], entry_at (f, alternate));
        else
          g_hash_table_remove (t->entries, &f->surfaces[alternate]);
        break;
      default: record (WAITING, !!is_waiting (f, t)); break;
    }
    record (readiness_blocked (f, t) ? BLOCKED : APPLY, t->id);
  }
  release_at (f, INT64_MAX);
  release_at (f, INT64_MAX);
  size_t used = f->count;
  fixture_free (f);
  return used;
}

static void replace_during_apply (MetaWaylandTransaction *t) {
  g_assert_cmpuint (t->id, ==, 2);
  active->during_apply = NULL;
  meta_wayland_compositor_remove_timed_transaction (active->compositor, &active->slots[1]);
  enqueue (active, t, 80);
  enqueue (active, &active->slots[3], 40);
}

static gboolean simulate_before_update (gpointer data) {
  Fixture *f = data;
  release_at (f, g_get_monotonic_time ());
  return G_SOURCE_REMOVE;
}

static void verify_fallback_source (void) {
  uint64_t events[CAPACITY];
  Fixture *f = fixture_new (TRUE, events);
  MetaWaylandCompositorPrivate *priv =
    meta_wayland_compositor_get_instance_private (f->compositor);
  GMainContext *context = g_main_context_new ();
  GSourceFuncs funcs = { .dispatch = gr8_timed_transactions_dispatch };
  GSource *source = g_source_new (&funcs, sizeof (GSource));
  g_source_ref (source);
  gr8_timed_transactions_attach (priv->timed_transactions, source, context,
                                 f->compositor, meta_wayland_transaction_unblock_timed);
  g_assert_cmpint (g_source_get_priority (source), ==, G_PRIORITY_DEFAULT_IDLE);
  g_assert_cmpint (g_source_get_ready_time (source), ==, -1);
  g_assert_false (g_main_context_iteration (context, FALSE));

  int64_t now = g_get_monotonic_time ();
  int64_t future = now + 60 * G_USEC_PER_SEC;
  enqueue (f, &f->slots[0], future);
  enqueue (f, &f->slots[1], future + 1);
  enqueue (f, &f->slots[1], now - 1);
  g_assert_cmpint (g_source_get_ready_time (source), ==, future);
  enqueue (f, &f->slots[2], future - 1);
  g_assert_cmpint (g_source_get_ready_time (source), ==, future - 1);
  meta_wayland_compositor_remove_timed_transaction (f->compositor, &f->slots[2]);
  g_assert_cmpint (g_source_get_ready_time (source), ==, future);
  meta_wayland_compositor_remove_timed_transaction (f->compositor, &f->slots[0]);
  g_assert_cmpint (g_source_get_ready_time (source), ==, future + 1);

  enqueue (f, &f->slots[3], now - 1);
  enqueue (f, &f->slots[4], now - 1);
  f->surfaces[3].fifo_barrier = TRUE;
  set_fence (&f->slots[4], TRUE);
  g_assert_true (g_main_context_iteration (context, FALSE));
  g_assert_cmpuint (f->count, ==, 2);
  g_assert_cmpuint (events[0], ==, ((uint64_t) BLOCKED << 32) | 4);
  g_assert_cmpuint (events[1], ==, ((uint64_t) BLOCKED << 32) | 3);
  g_assert_false (is_waiting (f, &f->slots[3]));
  g_assert_false (is_waiting (f, &f->slots[4]));
  g_assert_cmpint (g_source_get_ready_time (source), ==, future + 1);
  g_assert_false (g_main_context_iteration (context, FALSE));
  f->surfaces[3].fifo_barrier = FALSE;
  set_fence (&f->slots[4], FALSE);
  meta_wayland_transaction_maybe_apply (&f->slots[3]);
  meta_wayland_transaction_maybe_apply (&f->slots[4]);
  g_assert_cmpuint (events[2], ==, ((uint64_t) APPLY << 32) | 3);
  g_assert_cmpuint (events[3], ==, ((uint64_t) APPLY << 32) | 4);

  meta_wayland_compositor_remove_timed_transaction (f->compositor, &f->slots[1]);
  enqueue (f, &f->slots[5], now - 1);
  GSource *frame = g_idle_source_new ();
  g_source_set_priority (frame, G_PRIORITY_DEFAULT);
  g_source_set_callback (frame, simulate_before_update, f, NULL);
  g_source_attach (frame, context);
  g_source_unref (frame);
  g_assert_true (g_main_context_iteration (context, FALSE));
  g_assert_cmpuint (events[4], ==, ((uint64_t) APPLY << 32) | 5);
  g_assert_cmpuint (events[5], ==, ((uint64_t) RELEASED << 32) | 1);
  g_assert_cmpint (g_source_get_ready_time (source), ==, -1);
  g_assert_false (g_main_context_iteration (context, FALSE));

  enqueue (f, &f->slots[6], now - 1);
  gr8_timed_transactions_detach (priv->timed_transactions);
  g_assert_true (g_source_is_destroyed (source));
  g_assert_true (is_waiting (f, &f->slots[6]));
  g_assert_false (g_main_context_iteration (context, FALSE));
  g_source_unref (source);
  g_main_context_unref (context);
  fixture_free (f);
}

static void verify_query_order (void) {
  uint64_t events[CAPACITY];
  for (int variant = 0; variant < 3; variant++) {
    Fixture *f = fixture_new (variant, events);
    MetaWaylandTransaction *t = &f->slots[0];
    MetaWaylandSurface *s = &f->surfaces[0];

    s->fifo_barrier = TRUE;
    set_fifo_wait (f->states[0], FALSE);
    g_assert_false (readiness_blocked (f, t));
    g_assert_cmpuint (s->actor_reads, ==, variant != 2);
    g_assert_cmpuint (s->obscured_reads, ==, variant != 2);
    g_assert_cmpuint (s->mapped_reads, ==, variant != 2);
    s->actor_reads = s->obscured_reads = s->mapped_reads = 0;
    set_fifo_wait (f->states[0], TRUE);

    enqueue (f, t, 80);
    set_fence (t, TRUE);
    g_assert_true (readiness_blocked (f, t));
    release_at (f, 80);
    g_assert_true (readiness_blocked (f, t));
    set_fence (t, FALSE);

    set_predecessor (f, 0, TRUE);
    g_hash_table_insert (t->entries, s, NULL);
    g_assert_true (readiness_blocked (f, t));
    set_predecessor (f, 0, FALSE);
    g_assert_false (readiness_blocked (f, t));
    g_assert_cmpuint (s->actor_reads, ==, 0);

    g_hash_table_insert (t->entries, s, entry_at (f, 0));
    s->has_actor = FALSE;
    g_assert_false (readiness_blocked (f, t));
    g_assert_cmpuint (s->actor_reads, ==, 1);
    g_assert_cmpuint (s->obscured_reads, ==, 0);
    g_assert_cmpuint (s->mapped_reads, ==, 0);

    s->has_actor = TRUE;
    s->obscured = TRUE;
    g_assert_false (readiness_blocked (f, t));
    g_assert_cmpuint (s->obscured_reads, ==, 1);
    g_assert_cmpuint (s->mapped_reads, ==, 0);

    s->obscured = FALSE;
    s->mapped = FALSE;
    g_assert_false (readiness_blocked (f, t));
    g_assert_cmpuint (s->mapped_reads, ==, 1);
    s->mapped = TRUE;
    g_assert_true (readiness_blocked (f, t));
    fixture_free (f);
  }
}

void verify_directed (void) {
  uint64_t events[CAPACITY];
  for (guint port = 0; port < 2; port++) {
    Fixture *f = fixture_new (port, events);
    g_assert_false (is_waiting (f, &f->slots[0]));
    enqueue (f, &f->slots[1], 40);
    enqueue (f, &f->slots[2], 40);
    enqueue (f, &f->slots[2], 10);
    set_fence (&f->slots[1], TRUE);
    f->surfaces[2].fifo_barrier = TRUE;
    release_at (f, 39);
    release_at (f, 40);
    g_assert_cmpuint (f->count, ==, 4);
    g_assert_cmpuint (events[0], ==, (uint64_t) RELEASED << 32);
    g_assert_cmpuint (events[1], ==, ((uint64_t) BLOCKED << 32) | 2);
    g_assert_cmpuint (events[2], ==, ((uint64_t) BLOCKED << 32) | 1);
    g_assert_cmpuint (events[3], ==, ((uint64_t) RELEASED << 32) | 1);
    g_assert_false (is_waiting (f, &f->slots[1]));
    g_assert_false (is_waiting (f, &f->slots[2]));
    set_fence (&f->slots[1], FALSE);
    f->surfaces[2].fifo_barrier = FALSE;
    meta_wayland_transaction_maybe_apply (&f->slots[1]);
    meta_wayland_transaction_maybe_apply (&f->slots[2]);
    g_assert_cmpuint (events[4], ==, ((uint64_t) APPLY << 32) | 1);
    g_assert_cmpuint (events[5], ==, ((uint64_t) APPLY << 32) | 2);
    fixture_free (f);
  }

  Fixture *f = fixture_new (TRUE, events);
  enqueue (f, &f->slots[1], 40);
  enqueue (f, &f->slots[2], 40);
  f->during_apply = replace_during_apply;
  release_at (f, 40);
  g_assert_cmpuint (f->count, ==, 3);
  g_assert_cmpuint (events[0], ==, ((uint64_t) APPLY << 32) | 2);
  g_assert_cmpuint (events[1], ==, ((uint64_t) APPLY << 32) | 3);
  g_assert_true (is_waiting (f, &f->slots[2]));
  g_assert_false (is_waiting (f, &f->slots[1]));
  release_at (f, 80);
  g_assert_cmpuint (events[3], ==, ((uint64_t) APPLY << 32) | 2);
  fixture_free (f);
  verify_query_order ();
  verify_fallback_source ();
}
"#;
