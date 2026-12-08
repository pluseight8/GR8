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

fn function<'a>(source: &'a str, name: &str) -> &'a str {
    let tail = &source[source.find(name).expect("token state function")..];
    &tail[..tail.find("\n}\n").expect("end of token function") + 3]
}

fn fixture() -> CString {
    let archived = Command::new("git")
        .args(["show", "9134e3a58:src/wayland/meta-wayland-activation.c"])
        .output()
        .expect("read Mutter 51.1 source");
    assert!(archived.status.success());
    let archived = String::from_utf8(archived.stdout).expect("archived UTF-8 source");
    let mut reference = block(&archived, "\nstatic void\nsequence_complete_cb (")
        .replace("sequence_complete_cb", "reference_complete")
        .replace("sequence_timeout_cb", "reference_timeout");
    let port = fs::read_to_string("mutter/src/wayland/meta-wayland-activation.c")
        .expect("read GR8 source");
    let mut adapter = block(&port, "\nstatic void\nremove_startup_sequence (").to_owned();
    for (result, name) in [
        ("void", "token_set_serial"),
        ("void", "token_set_app_id"),
        ("void", "token_set_surface"),
        ("gboolean", "token_can_activate"),
    ] {
        let signature = format!("\nstatic {result}\n{name} (");
        let old_name = format!("old_{name}");
        reference.push_str(&function(&archived, &signature).replace(name, &old_name));
        adapter.push_str(function(&port, &signature));
    }
    adapter.push_str(function(
        &port,
        "\nstatic void\ntoken_handle_surface_destroy (",
    ));

    let directory = Path::new("build/wayland-activation-registry-parity");
    fs::create_dir_all(directory).expect("fixture directory");
    let source = directory.join("fixture.c");
    let library = directory.join("fixture.so");
    fs::write(&source, [HEADER, &reference, &adapter, DRIVER].concat()).expect("write fixture");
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
        let symbol = dlsym(library, c"run_token_state".as_ptr());
        assert!(!symbol.is_null());
        let run = std::mem::transmute::<*mut c_void, Probe>(symbol);
        for flags in 0..256 {
            assert_eq!(run(1, flags), run(0, flags), "token state flags {flags:#x}");
        }
        let symbol = dlsym(library, c"check_registry_lifetimes".as_ptr());
        assert!(!symbol.is_null());
        let check = std::mem::transmute::<*mut c_void, unsafe extern "C" fn()>(symbol);
        check();
        assert_eq!(dlclose(library), 0);
    }
    println!("Matched 512 registry and 256 token traces; passed five Rust lifecycle cases");
}

const HEADER: &str = r#"
#include <glib.h>
#include <stddef.h>
#include <stdint.h>

typedef struct _Gr8WaylandActivationTokens Gr8WaylandActivationTokens;
typedef struct _Gr8WaylandActivationTokenRef Gr8WaylandActivationTokenRef;
typedef struct { GHashTable *tokens; } MetaWaylandActivation;
typedef struct { gpointer startup_notification; } MetaDisplay;
typedef struct { MetaDisplay *display; } MetaStartupSequence;
typedef struct { gpointer keyboard; gboolean keyboard_ok, pointer_ok; } MetaWaylandSeat;
typedef struct { guint index; } MetaWaylandSurface;
struct wl_list { gboolean linked; };
struct wl_listener { struct wl_list link; };
struct wl_resource { gpointer data; };
struct wl_client;
typedef struct {
  MetaWaylandActivation *activation;
  Gr8WaylandActivationTokenRef *reference;
  const char *token;
  char *app_id;
  MetaWaylandSeat *seat;
  MetaWaylandSurface *surface;
  uint32_t serial;
  struct wl_listener surface_listener;
  guint retired, released;
} MetaXdgActivationToken;
typedef struct { MetaStartupSequence *sequence; gulong complete_id, timeout_id; } Gr8WaylandTokenSequence;
typedef struct { const char *key, *app_id; } Gr8WaylandTokenCommit;
typedef struct { MetaWaylandSeat *seat; MetaWaylandSurface *surface; uint32_t serial; } Gr8WaylandTokenAuthorization;

Gr8WaylandActivationTokens * gr8_wayland_activation_tokens_new (void);
void gr8_wayland_activation_tokens_free (Gr8WaylandActivationTokens *);
MetaXdgActivationToken * gr8_wayland_activation_tokens_lookup (Gr8WaylandActivationTokens *, const char *);
Gr8WaylandActivationTokenRef * gr8_wayland_activation_token_new (
  Gr8WaylandActivationTokens *, MetaXdgActivationToken *,
  void (*retire) (Gr8WaylandTokenSequence), void (*destroy) (MetaXdgActivationToken *, gboolean));
void gr8_wayland_activation_token_unref (Gr8WaylandActivationTokenRef *);
gboolean gr8_wayland_activation_token_is_committed (Gr8WaylandActivationTokenRef *);
Gr8WaylandTokenCommit gr8_wayland_activation_token_commit (Gr8WaylandActivationTokenRef *, const char *);
void gr8_wayland_activation_token_set_sequence (Gr8WaylandActivationTokenRef *, Gr8WaylandTokenSequence);
MetaStartupSequence *gr8_wayland_activation_token_get_sequence (Gr8WaylandActivationTokenRef *);
void gr8_wayland_activation_token_set_serial (Gr8WaylandActivationTokenRef *, MetaWaylandSeat *, uint32_t);
void gr8_wayland_activation_token_set_app_id (Gr8WaylandActivationTokenRef *, const char *);
gboolean gr8_wayland_activation_token_set_surface (Gr8WaylandActivationTokenRef *, struct wl_resource *, MetaWaylandSurface *);
gboolean gr8_wayland_activation_token_clear_surface (Gr8WaylandActivationTokenRef *, struct wl_resource *);
Gr8WaylandTokenAuthorization gr8_wayland_activation_token_authorization (Gr8WaylandActivationTokenRef *);
void gr8_wayland_activation_token_register (Gr8WaylandActivationTokenRef *);
void gr8_wayland_activation_token_complete (Gr8WaylandActivationTokenRef *,
                                               MetaStartupSequence *, void (*remove) (MetaStartupSequence *));
void gr8_wayland_activation_token_expire (Gr8WaylandActivationTokenRef *);

static guint64 trace;
static Gr8WaylandActivationTokens *during_callback;
static MetaXdgActivationToken *replacement;
static void record (guint event) { trace = trace * 31 + event; }
static gpointer wl_resource_get_user_data (struct wl_resource *resource) { return resource->data; }
static void wl_resource_add_destroy_listener (struct wl_resource *resource, struct wl_listener *listener) {
  g_assert_true (resource->data != NULL);
  g_assert_false (listener->link.linked);
  listener->link.linked = TRUE;
  record (9);
}
static void wl_list_remove (struct wl_list *link) {
  g_assert_true (link->linked);
  link->linked = FALSE;
  record (10);
}
#define wl_container_of(ptr, sample, member) \
  ((MetaXdgActivationToken *) ((char *) (ptr) - offsetof (MetaXdgActivationToken, member)))
static gboolean meta_wayland_keyboard_can_grab_surface (gpointer keyboard, MetaWaylandSurface *surface, uint32_t serial) {
  record (11);
  record (surface->index);
  record (serial);
  return ((MetaWaylandSeat *) keyboard)->keyboard_ok;
}
static gboolean meta_wayland_seat_get_grab_info (MetaWaylandSeat *seat, MetaWaylandSurface *surface,
                                                  uint32_t serial, gboolean a, gpointer b, gpointer c, gpointer d) {
  g_assert_false (a);
  g_assert_null (b);
  g_assert_null (c);
  g_assert_null (d);
  record (12);
  record (surface->index);
  record (serial);
  return seat->pointer_ok;
}
static MetaDisplay *meta_startup_sequence_get_display (MetaStartupSequence *seq) { return seq->display; }

static void meta_startup_notification_remove_sequence (gpointer notification, MetaStartupSequence *seq) {
  g_assert (notification == seq->display);
  record (1);
  if (replacement)
    gr8_wayland_activation_token_register (replacement->reference);
  else if (during_callback)
    g_clear_pointer (&during_callback, gr8_wayland_activation_tokens_free);
}

static void record_retirement (MetaXdgActivationToken *token) {
  g_assert_cmpuint (++token->retired, ==, 1);
  record (2);
}
static void retire (Gr8WaylandTokenSequence sequence) {
  g_assert_cmpuint (sequence.complete_id, ==, 11);
  g_assert_cmpuint (sequence.timeout_id, ==, 12);
  record_retirement ((MetaXdgActivationToken *) sequence.sequence);
}
static void release (MetaXdgActivationToken *token, gboolean observing_surface) {
  if (observing_surface)
    wl_list_remove (&token->surface_listener.link);
  g_assert_false (token->surface_listener.link.linked);
  g_assert_cmpuint (++token->released, ==, 1);
  record (3);
}
static void release_archive (gpointer token) {
  record_retirement (token);
  release (token, FALSE);
}

static void create_token (Gr8WaylandActivationTokens *registry, MetaXdgActivationToken *token) {
  token->reference = gr8_wayland_activation_token_new (registry, token, retire, release);
}

static void commit_token (MetaXdgActivationToken *token) {
  Gr8WaylandTokenCommit state = gr8_wayland_activation_token_commit (token->reference, token->token);
  g_assert_cmpstr (state.key, ==, token->token);
  gr8_wayland_activation_token_set_sequence (token->reference, (Gr8WaylandTokenSequence) {
    .sequence = (MetaStartupSequence *) token, .complete_id = 11, .timeout_id = 12,
  });
}
"#;

const DRIVER: &str = r#"
guint64 run_token_state (gboolean original, guint flags) {
  trace = 0;
  MetaXdgActivationToken token = { 0 };
  MetaWaylandSeat seat = { .keyboard_ok = !!(flags & 8), .pointer_ok = !!(flags & 16) };
  MetaWaylandSurface surface = { 31 };
  struct wl_resource resource = { &token }, seat_resource = { &seat }, surface_resource = { &surface };
  Gr8WaylandActivationTokens *registry = NULL;
  if (!original) {
    registry = gr8_wayland_activation_tokens_new ();
    create_token (registry, &token);
    g_assert_false (gr8_wayland_activation_token_is_committed (token.reference));
  }
  if (flags & 4)
    seat.keyboard = &seat;
  if (flags & 1) {
    void (*set_serial) (struct wl_client *, struct wl_resource *, uint32_t, struct wl_resource *) =
      original ? old_token_set_serial : token_set_serial;
    set_serial (NULL, &resource, 15, &seat_resource);
    set_serial (NULL, &resource, flags & 128 ? UINT32_MAX : 37, &seat_resource);
  }
  if (flags & 2) {
    if (original)
      old_token_set_surface (NULL, &resource, &surface_resource);
    else
      token_set_surface (NULL, &resource, &surface_resource);
  }
  if (flags & 32) {
    void (*set_app_id) (struct wl_client *, struct wl_resource *, const char *) =
      original ? old_token_set_app_id : token_set_app_id;
    char app_id[] = "org.gnome.GR8";
    set_app_id (NULL, &resource, "previous");
    set_app_id (NULL, &resource, flags & 64 ? "" : app_id);
    app_id[0] = '_';
  }
  record (original ? old_token_can_activate (&token) : token_can_activate (&token));
  if (original) {
    record (token.app_id ? g_str_hash (token.app_id) : 0);
    g_free (token.app_id);
    release (&token, token.surface != NULL);
  } else {
    Gr8WaylandTokenCommit state = gr8_wayland_activation_token_commit (token.reference, "token");
    g_assert_cmpstr (state.key, ==, "token");
    record (state.app_id ? g_str_hash (state.app_id) : 0);
    g_assert_true (gr8_wayland_activation_token_is_committed (token.reference));
    g_assert_null (gr8_wayland_activation_token_commit (token.reference, "later").key);
    gr8_wayland_activation_token_unref (token.reference);
    gr8_wayland_activation_tokens_free (registry);
  }
  return trace;
}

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
    create_token (registry, &token);
    commit_token (&token);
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
    gr8_wayland_activation_token_register (token.reference);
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
  create_token (registry, &uncommitted);
  gr8_wayland_activation_token_unref (uncommitted.reference);
  g_assert_cmpuint (uncommitted.retired, ==, 0);
  g_assert_cmpuint (uncommitted.released, ==, 1);

  MetaXdgActivationToken first = { .token = "scope" };
  create_token (registry, &first);
  commit_token (&first);
  gr8_wayland_activation_token_register (first.reference);
  g_assert (gr8_wayland_activation_token_get_sequence (first.reference) == (MetaStartupSequence *) &first);
  sequence_complete_cb (&sequence, &first);
  g_assert_cmpuint (first.retired, ==, 1);
  g_assert_cmpuint (first.released, ==, 0);
  g_assert_null (gr8_wayland_activation_token_get_sequence (first.reference));
  gr8_wayland_activation_token_unref (first.reference);
  g_assert_cmpuint (first.released, ==, 1);

  MetaXdgActivationToken retired = { .token = "retarget" }, current = { .token = "retarget" };
  create_token (registry, &retired);
  create_token (registry, &current);
  commit_token (&retired);
  commit_token (&current);
  gr8_wayland_activation_token_register (retired.reference);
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

  registry = gr8_wayland_activation_tokens_new ();
  MetaXdgActivationToken observing = { 0 };
  MetaWaylandSurface first_surface = { 1 }, second_surface = { 2 };
  struct wl_resource resource = { &observing }, first_resource = { &first_surface },
    second_resource = { &second_surface };
  create_token (registry, &observing);
  token_set_surface (NULL, &resource, &first_resource);
  token_set_surface (NULL, &resource, &second_resource);
  g_assert (gr8_wayland_activation_token_authorization (observing.reference).surface == &second_surface);
  token_handle_surface_destroy (&observing.surface_listener, &second_resource);
  g_assert_null (gr8_wayland_activation_token_authorization (observing.reference).surface);
  gr8_wayland_activation_token_unref (observing.reference);
  gr8_wayland_activation_tokens_free (registry);
}
"#;
