// SPDX-License-Identifier: GPL-2.0-or-later

//! Compare Rust commit orchestration against the previous native implementation.

use std::ffi::{CStr, CString, c_char, c_int, c_uint, c_void};
use std::{fs, path::Path, process::Command};

const NATIVE: &str = "e395c516a79b506f3eb12b436d846dbb0911c903";
const PATH: &str = "src/wayland/meta-wayland-transaction.c";
const SURFACES: usize = 6;

#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
struct Input {
    flags: c_uint,
    target: i64,
}

// SAFETY: Linux dynamic loader signatures.
unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlerror() -> *const c_char;
    fn dlclose(handle: *mut c_void) -> c_int;
}

fn function<'a>(source: &'a str, name: &str) -> &'a str {
    let position = source.find(&format!("\n{name} (")).expect(name);
    let start = source[..position].trim_end().rfind('\n').expect(name);
    let end = position + source[position..].find("\n}\n").expect(name) + 3;
    &source[start..end]
}

fn fixture() -> CString {
    let output = Command::new("git")
        .args(["show", &format!("{NATIVE}:mutter/{PATH}")])
        .output()
        .expect("read native GR8 commit");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let native = String::from_utf8(output.stdout).expect("native source");
    let port = fs::read_to_string(format!("mutter/{PATH}")).expect("GR8 source");
    let begin = port
        .find("typedef struct\n{\n  MetaWaylandSurfaceState *placement_state;")
        .unwrap();
    let end = port
        .find("\nstatic Gr8TransactionCommitEntry\ninspect_commit_entry ")
        .unwrap();
    let mut code = HEADER.to_owned();
    code.push_str(&port[begin..end]);
    code.push_str(
        &function(&native, "meta_wayland_transaction_commit")
            .replace("meta_wayland_transaction_commit (", "reference_commit ("),
    );
    for symbol in [
        "inspect_commit_entry",
        "get_commit_frame_clock",
        "publish_committed_transaction",
        "link_committed_transaction",
        "add_timed_commit",
        "meta_wayland_transaction_commit",
    ] {
        code.push_str(function(&port, symbol));
    }
    code.push_str(DRIVER);

    let dir = Path::new("build/wayland-transaction-commit-parity");
    fs::create_dir_all(dir).expect("fixture directory");
    let source = dir.join("fixture.c");
    let library = dir.join("fixture.so");
    fs::write(&source, code).expect("write fixture");
    let flags = Command::new("pkg-config")
        .args(["--cflags", "--libs", "gobject-2.0"])
        .output()
        .expect("GLib flags");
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
                "-Wno-sign-compare",
                "-fPIC",
                "-shared",
                "-Wl,--exclude-libs,ALL,--gc-sections,-z,defs"
            ])
            .arg(source)
            .arg(archive)
            .args(
                std::str::from_utf8(&flags.stdout)
                    .expect("GLib flags UTF-8")
                    .split_whitespace()
            )
            .args(["-lm", "-o"])
            .arg(&library)
            .status()
            .expect("compile transaction fixture")
            .success()
    );
    CString::new(library.as_os_str().as_encoded_bytes()).expect("fixture path")
}

fn main() {
    type Run = unsafe extern "C" fn(*const Input, c_uint, c_int, *mut i64) -> usize;
    // SAFETY: probe_commit below has this signature in the just-built library.
    unsafe {
        let handle = dlopen(fixture().as_ptr(), 2);
        if handle.is_null() {
            panic!("{}", CStr::from_ptr(dlerror()).to_string_lossy());
        }
        let run = dlsym(handle, c"probe_commit".as_ptr());
        assert!(!run.is_null());
        let run = std::mem::transmute::<*mut c_void, Run>(run);
        for seed in 0..512_u32 {
            let mut rng = seed ^ 0x6a15_45be;
            let input: [Input; SURFACES] = std::array::from_fn(|_| {
                rng ^= rng << 13;
                rng ^= rng >> 17;
                rng ^= rng << 5;
                Input {
                    flags: rng & 0x1ff,
                    target: i64::from((rng >> 10) % 8) * 5 - 5,
                }
            });
            let count = seed % (SURFACES as u32 + 1);
            let mut reference = [0; 128];
            let mut port = [0; 128];
            let old = run(input.as_ptr(), count, 0, reference.as_mut_ptr());
            let new = run(input.as_ptr(), count, 1, port.as_mut_ptr());
            assert_eq!(
                port[..new],
                reference[..old],
                "seed {seed}, inputs {input:?}"
            );
        }
        assert_eq!(dlclose(handle), 0);
    }
    println!("512 commit preparation traces matched the former native GR8 path");
}

const HEADER: &str = r#"
#include <glib.h>
#include <stdint.h>
#undef G_GNUC_INTERNAL
#define G_GNUC_INTERNAL
#define CLUTTER_ACTOR(actor) (actor)
typedef GHashTable Gr8TransactionEntries;
typedef struct Surface MetaWaylandSurface, MetaSurfaceActor, ClutterFrameClock;
typedef MetaWaylandSurface MetaWaylandBuffer, MetaWaylandSyncPoint;
typedef struct {
  MetaWaylandSurface *attachment, *sync_points, *subsurface_placement_ops;
  int64_t schedule;
} MetaWaylandSurfaceState;
typedef struct { MetaWaylandSurfaceState *state; } MetaWaylandTransactionEntry;
typedef struct {
  Gr8TransactionEntries *entries;
  gpointer compositor, committed_owner;
} MetaWaylandTransaction;
struct Surface {
  unsigned id, flags;
  MetaWaylandSurface *transaction_queue;
  MetaWaylandSurfaceState state;
  MetaWaylandTransactionEntry entry;
};
enum { PRESENT = 1, STATE = 2, BUFFER = 4, EXPLICIT = 8, EXPLICIT_OK = 16,
       DMA_OK = 32, PLACEMENT = 64, CLOCK = 128, BUSY_QUEUE = 256 };
enum { FENCE = 1, DMA, PLACE, NOW, FRAME_CLOCK, PUBLISH, LINK, TIMED, FRAME, APPLY };
static size_t length;
static int64_t *events;
static MetaWaylandSurface surfaces[7];
static void record (unsigned event, int64_t value)
{
  g_assert_cmpuint (length, <, 128);
  events[length++] = 128 * event + value;
}
static MetaWaylandTransactionEntry *meta_wayland_transaction_get_entry (
  MetaWaylandTransaction *transaction, MetaWaylandSurface *surface)
{
  return g_hash_table_lookup (transaction->entries, surface);
}
#define gr8_transaction_entries_iter(entries, iter) g_hash_table_iter_init (iter, entries)
#define gr8_transaction_entry_get_state(entry) ((entry) ? (entry)->state : NULL)
#define gr8_pending_attachment_buffer(slot) (*(slot))
#define gr8_pending_subsurface_placements_has_pending(slot) (*(slot) != NULL)
static int gr8_pending_schedule_target (int64_t *schedule, int64_t *target)
{
  if (*schedule == 0)
    return FALSE;
  *target = *schedule;
  return TRUE;
}
typedef struct { MetaWaylandSyncPoint *acquire; } SyncPoints;
static SyncPoints gr8_pending_sync_points_snapshot (MetaWaylandSyncPoint **point)
{
  return (SyncPoints) { *point };
}
static int meta_wayland_transaction_add_drm_syncobj_source (
  MetaWaylandTransaction *transaction, MetaWaylandBuffer *buffer, MetaWaylandSyncPoint *point)
{
  (void) transaction;
  (void) buffer;
  record (FENCE, point->id);
  return (point->flags & EXPLICIT_OK) != 0;
}
static int meta_wayland_transaction_add_dma_buf_source (
  MetaWaylandTransaction *transaction, MetaWaylandBuffer *buffer)
{
  (void) transaction;
  record (DMA, buffer->id);
  return (buffer->flags & DMA_OK) != 0;
}
static int meta_wayland_transaction_admit_buffer_source (
  MetaWaylandTransaction *transaction, MetaWaylandBuffer *buffer, MetaWaylandSyncPoint *point)
{
  return (point && meta_wayland_transaction_add_drm_syncobj_source (transaction, buffer, point)) ||
         (buffer && meta_wayland_transaction_add_dma_buf_source (transaction, buffer));
}
static void meta_wayland_transaction_add_placement_surfaces (
  MetaWaylandTransaction *transaction, MetaWaylandSurfaceState *state)
{
  MetaWaylandSurface *source = state->subsurface_placement_ops;
  record (PLACE, source->id);
  g_hash_table_insert (transaction->entries, &surfaces[6], &surfaces[6].entry);
}
static gint64 fixture_now (void)
{
  record (NOW, 0);
  return 10;
}
#define g_get_monotonic_time fixture_now
static MetaSurfaceActor *meta_wayland_surface_get_actor (MetaWaylandSurface *surface)
{
  record (FRAME_CLOCK, surface->id);
  return (surface->flags & CLOCK) ? surface : NULL;
}
#define clutter_actor_pick_frame_clock(actor, hint) (actor)
static gpointer meta_wayland_compositor_get_committed_transactions (gpointer compositor)
{
  return compositor;
}
static void gr8_committed_transactions_add (gpointer owner, MetaWaylandTransaction *transaction)
{
  g_assert (owner == transaction);
  record (PUBLISH, 0);
}
static int gr8_surface_transactions_append (
  MetaWaylandSurface **slot, MetaWaylandTransaction *transaction)
{
  g_assert (transaction->committed_owner != NULL);
  record (LINK, (*slot)->id);
  return ((*slot)->flags & BUSY_QUEUE) == 0;
}
static void meta_wayland_compositor_add_timed_transaction (
  gpointer compositor, MetaWaylandTransaction *transaction, int64_t timestamp)
{
  g_assert (compositor == transaction && transaction->committed_owner != NULL);
  record (TIMED, timestamp);
}
static void clutter_frame_clock_add_future_time (ClutterFrameClock *clock, int64_t timestamp)
{
  record (FRAME, clock->id * 32 + timestamp);
}
static void meta_wayland_transaction_maybe_apply (MetaWaylandTransaction *transaction)
{
  g_assert (transaction->committed_owner != NULL);
  record (APPLY, 0);
}
"#;

const DRIVER: &str = r#"
typedef struct { unsigned flags; int64_t target; } Input;
size_t probe_commit (const Input *input, unsigned count, int rust, int64_t *output)
{
  MetaWaylandTransaction transaction = { .entries = g_hash_table_new (NULL, NULL) };
  transaction.compositor = &transaction;
  events = output;
  length = 0;
  for (unsigned i = 0; i < G_N_ELEMENTS (surfaces); i++)
    {
      MetaWaylandSurface *s = &surfaces[i];
      unsigned flags = i < count ? input[i].flags : 0;
      *s = (MetaWaylandSurface) {
        .id = i,
        .flags = flags,
        .transaction_queue = s,
        .state = {
          .attachment = (flags & BUFFER) ? s : NULL,
          .sync_points = (flags & EXPLICIT) ? s : NULL,
          .subsurface_placement_ops = (flags & PLACEMENT) ? s : NULL,
          .schedule = i < count ? input[i].target : 0,
        },
        .entry = { (flags & STATE) ? &s->state : NULL },
      };
      if (flags & PRESENT)
        g_hash_table_insert (transaction.entries, s, &s->entry);
    }
  if (rust)
    meta_wayland_transaction_commit (&transaction);
  else
    reference_commit (&transaction);
  g_hash_table_destroy (transaction.entries);
  return length;
}
"#;
