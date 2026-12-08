// SPDX-License-Identifier: GPL-2.0-or-later

//! Compare the archived token callbacks with the Rust registry and native adapters.

use std::ffi::{CString, c_char, c_int, c_uint, c_void};
use std::{fs, path::Path, process::Command};

// SAFETY: Linux loader APIs with live handles and NUL-terminated paths.
unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlclose(handle: *mut c_void) -> c_int;
}

fn block<'a>(source: &'a str, begin: &str) -> &'a str {
    let tail = &source[source.find(begin).expect("first token callback")..];
    &tail[..tail
        .find("\nstatic char *\ncreate_startup_token (")
        .expect("last token callback")]
}

fn fixture() -> CString {
    let archived = Command::new("git")
        .args(["show", "9134e3a58:src/wayland/meta-wayland-activation.c"])
        .output()
        .expect("read Mutter 51.1 source");
    assert!(archived.status.success());
    let archived = String::from_utf8(archived.stdout).expect("archived UTF-8 source");
    let reference = block(&archived, "\nstatic void\nsequence_complete_cb (")
        .replace("sequence_complete_cb", "reference_complete")
        .replace("sequence_timeout_cb", "reference_timeout");
    let port = fs::read_to_string("mutter/src/wayland/meta-wayland-activation.c")
        .expect("read GR8 source");
    let adapter = block(&port, "\nstatic void\nremove_startup_sequence (");

    let directory = Path::new("build/wayland-activation-registry-parity");
    fs::create_dir_all(directory).expect("fixture directory");
    let source = directory.join("fixture.c");
    let library = directory.join("fixture.so");
    fs::write(&source, [HEADER, &reference, adapter, DRIVER].concat()).expect("write fixture");
    let flags = Command::new("pkg-config")
        .args(["--cflags", "--libs", "gobject-2.0"])
        .output()
        .expect("read GLib flags");
    assert!(flags.status.success());
    let flags = std::str::from_utf8(&flags.stdout).expect("GLib flags UTF-8");
    let object = std::env::var_os("GR8_WORKAREA_ARCHIVE")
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
            .arg(object)
            .args(flags.split_whitespace())
            .args(["-lm", "-o"])
            .arg(&library)
            .status()
            .expect("build activation registry fixture")
            .success()
    );
    CString::new(library.as_os_str().as_encoded_bytes()).expect("fixture pathname")
}

fn main() {
    let fixture = fixture();
    // SAFETY: The exact native fixture symbols are used before unloading it.
    unsafe {
        let library = dlopen(fixture.as_ptr(), 2);
        assert!(!library.is_null());
        let symbol = dlsym(library, c"run_registry".as_ptr());
        assert!(!symbol.is_null());
        type Probe = unsafe extern "C" fn(c_int, c_uint) -> u64;
        let run = std::mem::transmute::<*mut c_void, Probe>(symbol);
        for flags in 0..512 {
            assert_eq!(run(1, flags), run(0, flags), "activation flags {flags:#x}");
        }
        let symbol = dlsym(library, c"check_registry_lifetimes".as_ptr());
        assert!(!symbol.is_null());
        let check = std::mem::transmute::<*mut c_void, unsafe extern "C" fn()>(symbol);
        check();
        assert_eq!(dlclose(library), 0);
    }
    println!("512 archived registry traces matched; four Rust ownership cases passed");
}

const HEADER: &str = r#"
#include <glib.h>

typedef struct _Gr8WaylandActivationTokens Gr8WaylandActivationTokens;
typedef struct _Gr8WaylandActivationTokenRef Gr8WaylandActivationTokenRef;
typedef struct { GHashTable *tokens; } MetaWaylandActivation;
typedef struct { gpointer startup_notification; } MetaDisplay;
typedef struct { MetaDisplay *display; } MetaStartupSequence;
typedef struct {
  MetaWaylandActivation *activation;
  Gr8WaylandActivationTokenRef *reference;
  const char *token;
  guint retired, released;
} MetaXdgActivationToken;

Gr8WaylandActivationTokens * gr8_wayland_activation_tokens_new (void);
void gr8_wayland_activation_tokens_free (Gr8WaylandActivationTokens *);
MetaXdgActivationToken * gr8_wayland_activation_tokens_lookup (Gr8WaylandActivationTokens *, const char *);
Gr8WaylandActivationTokenRef * gr8_wayland_activation_token_new (
  Gr8WaylandActivationTokens *, MetaXdgActivationToken *,
  void (*retire) (MetaXdgActivationToken *), void (*destroy) (MetaXdgActivationToken *));
void gr8_wayland_activation_token_unref (Gr8WaylandActivationTokenRef *);
void gr8_wayland_activation_token_register (Gr8WaylandActivationTokenRef *, const char *);
void gr8_wayland_activation_token_complete (Gr8WaylandActivationTokenRef *, const char *,
                                               MetaStartupSequence *, void (*remove) (MetaStartupSequence *));
void gr8_wayland_activation_token_expire (Gr8WaylandActivationTokenRef *, const char *);

static guint64 trace;
static Gr8WaylandActivationTokens *during_callback;
static MetaXdgActivationToken *replacement;
static void record (guint event) { trace = trace * 31 + event; }
static MetaDisplay *meta_startup_sequence_get_display (MetaStartupSequence *seq) { return seq->display; }

static void meta_startup_notification_remove_sequence (gpointer notification, MetaStartupSequence *seq) {
  g_assert (notification == seq->display);
  record (1);
  if (replacement)
    gr8_wayland_activation_token_register (replacement->reference, replacement->token);
  else if (during_callback)
    g_clear_pointer (&during_callback, gr8_wayland_activation_tokens_free);
}

static void retire (MetaXdgActivationToken *token) {
  g_assert_cmpuint (++token->retired, ==, 1);
  record (2);
}
static void release (MetaXdgActivationToken *token) {
  g_assert_cmpuint (++token->released, ==, 1);
  record (3);
}
static void release_archive (gpointer token) {
  retire (token);
  release (token);
}
"#;

const DRIVER: &str = r#"
guint64 run_registry (gboolean original, guint flags) {
  g_autofree char *key = g_strdup_printf ("activation-%u_TIME%u", flags >> 5, flags >> 2);
  trace = 0;
  MetaDisplay display = { .startup_notification = &display };
  MetaStartupSequence sequence = { &display };
  MetaWaylandActivation activation = { 0 };
  MetaXdgActivationToken token = { .activation = &activation, .token = key };
  Gr8WaylandActivationTokens *registry = NULL;

  if (original)
    activation.tokens = g_hash_table_new_full (g_str_hash, g_str_equal, NULL, release_archive);
  else {
    registry = gr8_wayland_activation_tokens_new ();
    token.reference = gr8_wayland_activation_token_new (registry, &token, retire, release);
  }
  if (flags & 1) {
    if (original)
      reference_complete (&sequence, &token);
    else
      sequence_complete_cb (&sequence, &token);
  }
  if (original)
    g_hash_table_insert (activation.tokens, key, &token);
  else {
    gr8_wayland_activation_token_register (token.reference, key);
    gr8_wayland_activation_token_unref (token.reference);
  }
  const char *lookup = flags & 2 ? "unknown" : key;
  record (4 + (original ? g_hash_table_lookup (activation.tokens, lookup) != NULL :
                         gr8_wayland_activation_tokens_lookup (registry, lookup) != NULL));
  if (flags & 4) {
    if (original)
      reference_complete (&sequence, &token);
    else
      sequence_complete_cb (&sequence, &token);
  } else if (flags & 8) {
    if (original)
      reference_timeout (&sequence, &token);
    else
      sequence_timeout_cb (&sequence, &token);
  }
  record (6 + (original ? g_hash_table_lookup (activation.tokens, key) != NULL :
                         gr8_wayland_activation_tokens_lookup (registry, key) != NULL));
  if (original)
    g_hash_table_destroy (activation.tokens);
  else
    gr8_wayland_activation_tokens_free (registry);
  return trace;
}

void check_registry_lifetimes (void) {
  MetaDisplay display = { .startup_notification = &display };
  MetaStartupSequence sequence = { &display };
  Gr8WaylandActivationTokens *registry = gr8_wayland_activation_tokens_new ();
  MetaXdgActivationToken uncommitted = { 0 };
  uncommitted.reference = gr8_wayland_activation_token_new (registry, &uncommitted, retire, release);
  gr8_wayland_activation_token_unref (uncommitted.reference);
  g_assert_cmpuint (uncommitted.retired, ==, 0);
  g_assert_cmpuint (uncommitted.released, ==, 1);

  MetaXdgActivationToken first = { .token = "scope" };
  first.reference = gr8_wayland_activation_token_new (registry, &first, retire, release);
  gr8_wayland_activation_token_register (first.reference, first.token);
  sequence_complete_cb (&sequence, &first);
  g_assert_cmpuint (first.retired, ==, 1);
  g_assert_cmpuint (first.released, ==, 0);
  gr8_wayland_activation_token_unref (first.reference);
  g_assert_cmpuint (first.released, ==, 1);

  MetaXdgActivationToken retired = { .token = "retarget" }, current = { .token = "retarget" };
  retired.reference = gr8_wayland_activation_token_new (registry, &retired, retire, release);
  current.reference = gr8_wayland_activation_token_new (registry, &current, retire, release);
  gr8_wayland_activation_token_register (retired.reference, retired.token);
  replacement = &current;
  sequence_complete_cb (&sequence, &retired);
  replacement = NULL;
  g_assert (gr8_wayland_activation_tokens_lookup (registry, current.token) == &current);
  g_assert_cmpuint (retired.retired, ==, 1);
  gr8_wayland_activation_token_unref (retired.reference);

  during_callback = registry;
  sequence_complete_cb (&sequence, &current);
  g_assert (during_callback == NULL);
  g_assert_cmpuint (current.retired, ==, 1);
  g_assert_cmpuint (current.released, ==, 0);
  gr8_wayland_activation_token_unref (current.reference);
  g_assert_cmpuint (current.released, ==, 1);
}
"#;
