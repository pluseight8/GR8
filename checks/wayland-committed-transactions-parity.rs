// SPDX-License-Identifier: GPL-2.0-or-later

//! Compare the archived compositor-wide transaction lifecycle with the Rust owner.

use std::ffi::{CString, c_char, c_int, c_void};
use std::{fs, path::Path, process::Command};

const PIN: &str = "9134e3a5869ce232bf95b77519005865747ba603";
const TRANSACTION: &str = "src/wayland/meta-wayland-transaction.c";
const EVENTS: usize = 1024;
type Replay = unsafe extern "C" fn(c_int, u32, *mut u32) -> usize;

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
    let old_transaction = archived(TRANSACTION);
    let old_compositor = archived("src/wayland/meta-wayland.c");
    let mut capsule = HEADER.to_owned();
    capsule.push_str(function(
        &old_compositor,
        "meta_wayland_compositor_get_committed_transactions",
    ));
    for name in [
        "meta_wayland_transaction_init",
        "meta_wayland_transaction_free",
        "meta_wayland_transaction_finalize",
    ] {
        capsule.push_str(function(&old_transaction, name));
    }

    // The full commit path also links surface dependencies. Extract only its
    // exact compositor-wide insertion block for this independent owner.
    let insertion = old_transaction
        .split_once("  transaction->committed_sequence = ++committed_sequence;\n")
        .unwrap()
        .1
        .split_once("\n\n  g_hash_table_iter_init")
        .unwrap()
        .0;
    capsule.push_str(
        "\nstatic void insert_original (MetaWaylandTransaction *transaction) {\n  GQueue *committed_queue;\n",
    );
    capsule.push_str(insertion);
    capsule.push_str("\n}\n");
    capsule.push_str(DRIVER);

    let dir = Path::new("build/wayland-committed-transactions-parity");
    fs::create_dir_all(dir).expect("fixture directory");
    let source = dir.join("fixture.c");
    let library = dir.join("fixture.so");
    fs::write(&source, capsule).expect("write fixture");
    let flags = Command::new("pkg-config")
        .args(["--cflags", "--libs", "gobject-2.0"])
        .output()
        .expect("read GLib flags");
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
            .expect("compile comparison fixture")
            .success()
    );
    CString::new(library.as_os_str().as_encoded_bytes()).expect("fixture pathname")
}

fn main() {
    let path = fixture();
    // SAFETY: The produced library remains loaded while calling its exports.
    let library = unsafe { dlopen(path.as_ptr(), 2) };
    assert!(!library.is_null());
    // SAFETY: Both exported symbol names are terminated and the fixture is live.
    let (replay, verify) = unsafe {
        (
            dlsym(library, c"replay".as_ptr()),
            dlsym(library, c"verify_reentry".as_ptr()),
        )
    };
    assert!(!replay.is_null() && !verify.is_null());
    // SAFETY: Both exports use these exact C signatures.
    let (replay, verify): (Replay, unsafe extern "C" fn()) =
        unsafe { (std::mem::transmute(replay), std::mem::transmute(verify)) };
    for seed in 0..512 {
        let mut original = [0; EVENTS];
        let mut candidate = [0; EVENTS];
        // SAFETY: Both arrays have the event capacity declared in the C fixture.
        let (old_count, new_count) = unsafe {
            (
                replay(0, seed, original.as_mut_ptr()),
                replay(1, seed, candidate.as_mut_ptr()),
            )
        };
        assert_eq!(original[..old_count], candidate[..new_count], "seed {seed}");
    }
    // SAFETY: The no-argument verifier owns its fixture and dlclose runs once.
    unsafe {
        verify();
        assert_eq!(dlclose(library), 0);
    }
    println!(
        "512 committed transaction retirement traces matched Mutter 51.1; nested shutdown passed"
    );
}

const HEADER: &str = r#"
#include <glib.h>
#include <stdint.h>

typedef struct _Gr8CommittedTransactions Gr8CommittedTransactions;
typedef struct {
  GQueue committed_transactions;
  Gr8CommittedTransactions *owner;
} MetaWaylandCompositor;
typedef struct {
  GList node;
  MetaWaylandCompositor *compositor;
  GHashTable *buf_sources;
  GHashTable *entries;
  uint32_t slot;
  gboolean committed;
} MetaWaylandTransaction;

extern Gr8CommittedTransactions *gr8_committed_transactions_new (void);
extern void gr8_committed_transactions_free (Gr8CommittedTransactions *);
extern void gr8_committed_transactions_add (Gr8CommittedTransactions *, MetaWaylandTransaction *);
extern gboolean gr8_committed_transactions_remove (Gr8CommittedTransactions *, MetaWaylandTransaction *);
extern void gr8_committed_transactions_drain (Gr8CommittedTransactions *,
                                              void (*retire) (MetaWaylandTransaction *));
"#;

const DRIVER: &str = r#"
enum { SLOTS = 12, EVENTS = 1024, SOURCE = 0x100, STATE = 0x200 };
typedef struct {
  MetaWaylandCompositor compositor;
  MetaWaylandTransaction *transactions[SLOTS];
  uint32_t *events;
  size_t count;
  gboolean port;
  gboolean reenter;
} Fixture;

static Fixture *active;
static void insert (MetaWaylandTransaction *transaction);
static void retire (MetaWaylandTransaction *transaction);

static void record (uint32_t effect, MetaWaylandTransaction *transaction) {
  g_assert_cmpuint (active->count, <, EVENTS);
  active->events[active->count++] = effect + transaction->slot;
}

static void destroy_source (gpointer data) {
  record (SOURCE, data);
}

static void destroy_state (gpointer data) {
  MetaWaylandTransaction *transaction = data;
  g_assert_true (active->transactions[transaction->slot] == transaction);
  active->transactions[transaction->slot] = NULL;
  record (STATE, transaction);
  if (active->reenter && transaction->slot == 0) {
    retire (active->transactions[1]);
    insert (active->transactions[3]);
  }
}

static MetaWaylandTransaction *ensure (uint32_t slot) {
  MetaWaylandTransaction *transaction = active->transactions[slot];
  if (!transaction) {
    transaction = g_new0 (MetaWaylandTransaction, 1);
    transaction->compositor = &active->compositor;
    transaction->slot = slot;
    transaction->buf_sources = g_hash_table_new_full (NULL, NULL, NULL, destroy_source);
    transaction->entries = g_hash_table_new_full (NULL, NULL, NULL, destroy_state);
    g_hash_table_insert (transaction->buf_sources, transaction, transaction);
    g_hash_table_insert (transaction->entries, transaction, transaction);
    active->transactions[slot] = transaction;
  }
  return transaction;
}

static void insert (MetaWaylandTransaction *transaction) {
  if (transaction->committed)
    return;
  if (active->port)
    gr8_committed_transactions_add (active->compositor.owner, transaction);
  else
    insert_original (transaction);
  transaction->committed = TRUE;
}

static void retire_detached (MetaWaylandTransaction *transaction) {
  g_assert_false (gr8_committed_transactions_remove (active->compositor.owner, transaction));
  g_clear_pointer (&transaction->buf_sources, g_hash_table_destroy);
  g_hash_table_destroy (transaction->entries);
  g_free (transaction);
}

static void retire (MetaWaylandTransaction *transaction) {
  if (!transaction)
    return;
  if (active->port) {
    gboolean removed = gr8_committed_transactions_remove (active->compositor.owner, transaction);
    g_assert_cmpint (removed, ==, transaction->committed);
    retire_detached (transaction);
  } else {
    meta_wayland_transaction_free (transaction);
  }
}

static void drain (void) {
  if (active->port)
    gr8_committed_transactions_drain (active->compositor.owner, retire_detached);
  else
    meta_wayland_transaction_finalize (&active->compositor);
}

static void begin (gboolean port, uint32_t *events) {
  active = g_new0 (Fixture, 1);
  active->port = port;
  active->events = events;
  if (port)
    active->compositor.owner = gr8_committed_transactions_new ();
  else
    meta_wayland_transaction_init (&active->compositor);
}

static size_t finish (void) {
  drain ();
  for (uint32_t slot = 0; slot < SLOTS; slot++)
    retire (active->transactions[slot]);
  if (active->port)
    gr8_committed_transactions_free (active->compositor.owner);
  size_t count = active->count;
  g_clear_pointer (&active, g_free);
  return count;
}

size_t replay (gboolean port, uint32_t seed, uint32_t *events) {
  begin (port, events);
  insert (ensure (2));
  insert (ensure (0));
  insert (ensure (1));
  retire (active->transactions[0]);
  drain ();
  for (uint32_t i = 0; i < 128; i++) {
    seed = seed * 1664525u + 1013904223u;
    uint32_t slot = (seed >> 13) % SLOTS;
    switch ((seed >> 24) % 12) {
      case 0: drain (); break;
      case 1:
      case 2:
      case 3: retire (active->transactions[slot]); break;
      case 4:
      case 5: ensure (slot); break;
      default: insert (ensure (slot)); break;
    }
  }
  return finish ();
}

void verify_reentry (void) {
  uint32_t events[EVENTS];
  begin (TRUE, events);
  insert (ensure (0));
  insert (ensure (1));
  insert (ensure (2));
  ensure (3);
  gr8_committed_transactions_add (active->compositor.owner, active->transactions[0]);
  active->reenter = TRUE;
  size_t count = finish ();
  const uint32_t expected[] = { SOURCE, STATE, SOURCE + 1, STATE + 1,
                                SOURCE + 2, STATE + 2, SOURCE + 3, STATE + 3 };
  g_assert_cmpuint (count, ==, G_N_ELEMENTS (expected));
  for (size_t i = 0; i < count; i++)
    g_assert_cmpuint (events[i], ==, expected[i]);
}
"#;
