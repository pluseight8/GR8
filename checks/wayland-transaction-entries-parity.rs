// SPDX-License-Identifier: GPL-2.0-or-later

//! Compare transaction membership, merge and retirement with Mutter 51.1.

use std::ffi::{CStr, CString, c_char, c_int, c_uint, c_void};
use std::{fs, path::Path, process::Command};

const PATH: &str = "src/wayland/meta-wayland-transaction.c";
const PIN: &str = "9134e3a5869ce232bf95b77519005865747ba603";

// SAFETY: Linux dynamic loader signatures.
unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlerror() -> *const c_char;
    fn dlclose(handle: *mut c_void) -> c_int;
}

fn fixture() -> CString {
    let output = Command::new("git")
        .args(["show", &format!("{PIN}:{PATH}")])
        .output()
        .expect("read Mutter pin");
    assert!(output.status.success());
    let reference = String::from_utf8(output.stdout).expect("archived source");
    let port = fs::read_to_string(format!("mutter/{PATH}")).expect("GR8 source");
    let mut code = HEADER.to_owned();

    for (prefix, source, release) in [
        (
            "reference",
            &reference,
            "g_hash_table_destroy (transaction->entries);\n  g_free (transaction);",
        ),
        (
            "port",
            &port,
            "gr8_wayland_transaction_retire (transaction, TRUE, FALSE, &retire_ops);",
        ),
    ] {
        code.push_str(&format!(
            "\nstatic void {prefix}_free (MetaWaylandTransaction *transaction) {{\n  {release}\n}}\n"
        ));
        let names = [
            ("get_entry", "MetaWaylandTransactionEntry *"),
            ("ensure_entry", "MetaWaylandTransactionEntry *"),
            ("new", "MetaWaylandTransaction *"),
            ("merge_into", "void"),
        ];
        for (name, _) in names.into_iter().chain([("free", "")]) {
            code.push_str(&format!(
                "#define meta_wayland_transaction_{name} {prefix}_{name}\n"
            ));
        }
        for (name, returns) in names {
            let signature = format!("\nmeta_wayland_transaction_{name} (");
            let function = source.split_once(&signature).expect(&signature).1;
            let body = function.split_once("\n}\n").expect("function end").0;
            code.push_str(&format!("static {returns}{signature}{body}\n}}\n"));
        }
        for (name, _) in names.into_iter().chain([("free", "")]) {
            code.push_str(&format!("#undef meta_wayland_transaction_{name}\n"));
        }
    }

    code.push_str(DRIVER);
    let dir = Path::new("build/wayland-transaction-entries-parity");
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
            .expect("compile entry table fixture")
            .success()
    );
    CString::new(library.as_os_str().as_encoded_bytes()).expect("fixture path")
}

fn main() {
    type Run = unsafe extern "C" fn(c_uint, c_uint, c_uint) -> c_int;
    // SAFETY: These signatures match the functions in the just-built fixture.
    unsafe {
        let handle = dlopen(fixture().as_ptr(), 2);
        if handle.is_null() {
            panic!("{}", CStr::from_ptr(dlerror()).to_string_lossy());
        }
        let step = dlsym(handle, c"probe_step".as_ptr());
        assert!(!step.is_null());
        let step = std::mem::transmute::<*mut c_void, Run>(step);
        for seed in 0..256_u32 {
            assert_eq!(step(0, 0, 0), 0);
            let mut rng = seed ^ 0x915c_3c1b;
            for index in 1..=64 {
                rng ^= rng << 13;
                rng ^= rng >> 17;
                rng ^= rng << 5;
                assert_eq!(
                    step(1 + rng % 4, (rng >> 8) % 16, index),
                    0,
                    "transaction table seed {seed}, step {index}",
                );
            }
        }
        assert_eq!(step(5, 0, 0), 0);
        assert_eq!(
            step(6, 0, 0),
            0,
            "key lifetime survives a transaction merge"
        );
        assert_eq!(step(7, 0, 0), 0, "explicit and drained retirement");
        assert_eq!(dlclose(handle), 0);
    }
    println!("256 transaction membership sequences matched Mutter 51.1");
}

const HEADER: &str = r#"
#include <glib-object.h>
#include <stdint.h>
typedef GObject MetaWaylandSurface;
typedef void MetaWaylandCompositor;
typedef struct { unsigned value; } MetaWaylandTransactionEntry;
typedef struct {
  MetaWaylandCompositor *compositor;
  gpointer committed_owner;
  GHashTable *entries;
  gpointer buf_sources;
  gboolean retiring;
} MetaWaylandTransaction;
typedef struct {
  void (*unlink) (MetaWaylandTransaction *, MetaWaylandSurface *);
  void (*remove_time_constraint) (MetaWaylandTransaction *);
} Gr8TransactionRetireOps;
static uint64_t *events;
static gboolean reenter;
static void meta_wayland_transaction_entry_free (MetaWaylandTransactionEntry *entry)
{
  *events = (*events * 131) ^ (2 * entry->value);
  g_free (entry);
}
static void meta_wayland_transaction_entry_merge_into (MetaWaylandTransactionEntry *from,
                                                       MetaWaylandTransactionEntry *to)
{
  *events = (*events * 131) ^ (2 * from->value + 1);
  to->value = from->value;
}
static MetaWaylandTransactionEntry *gr8_transaction_entry_new (void)
{
  return g_new0 (MetaWaylandTransactionEntry, 1);
}
extern GHashTable *gr8_transaction_entries_new (void (*) (MetaWaylandTransactionEntry *));
extern MetaWaylandTransactionEntry *gr8_transaction_entries_lookup (GHashTable *, MetaWaylandSurface *);
extern MetaWaylandTransactionEntry *gr8_transaction_entries_ensure (GHashTable *, MetaWaylandSurface *, MetaWaylandTransactionEntry *(*) (void));
extern MetaWaylandSurface **gr8_transaction_entries_keys (GHashTable *, unsigned *);
extern void gr8_transaction_entries_merge (GHashTable *, GHashTable *,
                                           void (*) (MetaWaylandTransactionEntry *, MetaWaylandTransactionEntry *),
                                           void (*) (MetaWaylandTransactionEntry *));
extern void gr8_transaction_entries_free (GHashTable *);
extern gpointer gr8_committed_transactions_new (void);
extern void gr8_committed_transactions_add (gpointer, MetaWaylandTransaction *);
extern void gr8_committed_transactions_drain (gpointer, void (*) (MetaWaylandTransaction *));
extern void gr8_committed_transactions_free (gpointer);
extern MetaWaylandTransaction *gr8_wayland_transaction_new (
  MetaWaylandCompositor *, void (*) (MetaWaylandTransactionEntry *));
extern void gr8_wayland_transaction_retire (
  MetaWaylandTransaction *, gboolean, gboolean, const Gr8TransactionRetireOps *);
static void port_free (MetaWaylandTransaction *);
static void trace_unlink (MetaWaylandTransaction *transaction, MetaWaylandSurface *surface)
{
  g_assert_null (transaction->committed_owner);
  g_assert_true (G_IS_OBJECT (surface));
  *events = (*events * 131) ^ 2;
  if (reenter)
    {
      reenter = FALSE;
      port_free (transaction);
    }
}
static void trace_time (MetaWaylandTransaction *transaction)
{
  g_assert_null (transaction->committed_owner);
  *events = (*events * 131) ^ 3;
}
static const Gr8TransactionRetireOps retire_ops = { trace_unlink, trace_time };
"#;

const DRIVER: &str = r#"
static void surface_retired (gpointer data, GObject *surface)
{
  uint64_t *trace = data;
  (void) surface;
  *trace = (*trace * 131) ^ 1;
}

static int key_lifetime (int rust)
{
  uint64_t trace = 0;
  MetaWaylandTransaction *(*create) (MetaWaylandCompositor *) = rust ? port_new : reference_new;
  MetaWaylandTransactionEntry *(*ensure) (MetaWaylandTransaction *, MetaWaylandSurface *) =
    rust ? port_ensure_entry : reference_ensure_entry;
  void (*merge) (MetaWaylandTransaction *, MetaWaylandTransaction *) =
    rust ? port_merge_into : reference_merge_into;
  void (*retire) (MetaWaylandTransaction *) = rust ? port_free : reference_free;
  MetaWaylandTransaction *from = create (NULL), *to = create (NULL);
  MetaWaylandSurface *surface = g_object_new (G_TYPE_OBJECT, NULL);
  events = &trace;
  g_object_weak_ref (surface, surface_retired, &trace);
  ensure (from, surface)->value = 3;
  g_object_unref (surface);
  g_assert_cmpuint (trace, ==, 0);
  merge (from, to);
  g_assert_cmpuint (trace, ==, 0);
  retire (to);
  events = NULL;
  return trace == (131 ^ 6) ? 0 : 6;
}

static void retire_drained (MetaWaylandTransaction *transaction)
{
  gr8_wayland_transaction_retire (transaction, TRUE, TRUE, &retire_ops);
}

static int committed_lifetime (int drained, int links)
{
  uint64_t trace = 0;
  gpointer owner = gr8_committed_transactions_new ();
  MetaWaylandTransaction *transaction = port_new (NULL);
  MetaWaylandSurface *surface = g_object_new (G_TYPE_OBJECT, NULL);
  events = &trace;
  reenter = links;
  g_object_weak_ref (surface, surface_retired, &trace);
  port_ensure_entry (transaction, surface)->value = 3;
  g_object_unref (surface);
  transaction->committed_owner = owner;
  gr8_committed_transactions_add (owner, transaction);
  if (drained)
    gr8_committed_transactions_drain (owner, retire_drained);
  else
    gr8_wayland_transaction_retire (transaction, links, FALSE, &retire_ops);
  gr8_committed_transactions_free (owner);
  events = NULL;
  uint64_t expected = links ? (2 * 131) ^ 3 : 3;
  expected = (expected * 131) ^ 1;
  return trace == ((expected * 131) ^ 6) && !reenter ? 0 : 7;
}

int probe_step (unsigned operation, unsigned surface, unsigned value)
{
  static MetaWaylandSurface *surfaces[16];
  static MetaWaylandTransaction *reference[2], *port[2];
  static uint64_t reference_events, port_events;
  unsigned slot = operation & 1;
  if (operation == 6)
    return key_lifetime (0) || key_lifetime (1);
  if (operation == 7)
    return committed_lifetime (0, 0) || committed_lifetime (0, 1) ||
           committed_lifetime (1, 1);
  if (operation == 0 || operation == 5)
    {
      for (unsigned i = 0; i < 2; i++)
        {
          if (reference[i])
            {
              events = &reference_events;
              reference_free (reference[i]);
              events = &port_events;
              port_free (port[i]);
              reference[i] = port[i] = NULL;
            }
        }
      if (reference_events != port_events)
        return 1;
      if (operation == 5)
        {
          for (unsigned i = 0; i < G_N_ELEMENTS (surfaces); i++)
            g_clear_object (&surfaces[i]);
          return 0;
        }
      reference_events = port_events = 0;
      for (unsigned i = 0; i < G_N_ELEMENTS (surfaces); i++)
        if (!surfaces[i])
          surfaces[i] = g_object_new (G_TYPE_OBJECT, NULL);
      for (unsigned i = 0; i < 2; i++)
        {
          reference[i] = reference_new (NULL);
          port[i] = port_new (NULL);
        }
    }
  else if (operation <= 2)
    {
      events = &reference_events;
      reference_ensure_entry (reference[slot], surfaces[surface])->value = value;
      events = &port_events;
      port_ensure_entry (port[slot], surfaces[surface])->value = value;
    }
  else
    {
      events = &reference_events;
      reference_merge_into (reference[slot], reference[1-slot]);
      reference[slot] = reference_new (NULL);
      events = &port_events;
      port_merge_into (port[slot], port[1-slot]);
      port[slot] = port_new (NULL);
    }
  if (reference_events != port_events)
    return 2;
  for (unsigned i = 0; i < 2; i++)
    {
      unsigned old_length, new_length;
      g_autofree gpointer *old_keys = g_hash_table_get_keys_as_array (reference[i]->entries, &old_length);
      g_autofree MetaWaylandSurface **new_keys = gr8_transaction_entries_keys (port[i]->entries, &new_length);
      if (old_length != new_length)
        return 3;
      for (unsigned j = 0; j < old_length; j++)
        {
          if (old_keys[j] != new_keys[j])
            return 4;
          if (reference_get_entry (reference[i], old_keys[j])->value !=
              port_get_entry (port[i], new_keys[j])->value)
            return 5;
        }
    }
  return 0;
}
"#;
