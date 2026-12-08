// SPDX-License-Identifier: GPL-2.0-or-later

use std::{
    ffi::{CStr, CString, c_char, c_int, c_uint, c_void},
    fs,
    path::Path,
    process::Command,
};

const PIN: &str = "9134e3a58";
const SOURCE: &str = "src/wayland/meta-wayland-transaction.c";
const ARCHIVED_ADAPTERS: &[&str] = &[
    "meta_wayland_transaction_dma_buf_dispatch",
    "ensure_buf_sources",
    "meta_wayland_transaction_add_dma_buf_source",
    "meta_wayland_transaction_add_drm_syncobj_source",
];

fn function<'a>(source: &'a str, name: &str) -> &'a str {
    let name = source.find(&format!("\n{name} (")).expect("function name");
    let start = source[..name].rfind('\n').expect("return type");
    let end = name + source[name..].find("\n}\n").expect("function end") + 3;
    &source[start..end]
}

fn fixture() -> CString {
    let output = Command::new("git")
        .args(["show", &format!("{PIN}:{SOURCE}")])
        .output()
        .expect("read archived transaction");
    assert!(output.status.success());
    let archived = String::from_utf8(output.stdout).expect("archived source as UTF-8");
    let current =
        fs::read_to_string(format!("mutter/{SOURCE}")).expect("current transaction source");
    let mut capsule = HEADER.to_owned();

    let (_, declarations) = current
        .split_once("typedef struct _Gr8BufferSources Gr8BufferSources;")
        .expect("buffer source registry declaration");
    let (declarations, _) = declarations
        .split_once("struct _MetaWaylandTransaction")
        .expect("end of buffer source declarations");
    capsule.push_str(declarations);

    for name in ARCHIVED_ADAPTERS {
        let mut code =
            function(&archived, name).replace("MetaWaylandTransaction", "LegacyTransaction");
        for symbol in ARCHIVED_ADAPTERS
            .iter()
            .copied()
            .chain(["meta_wayland_transaction_maybe_apply"])
        {
            code = code.replace(symbol, &format!("legacy_{symbol}"));
        }
        capsule.push_str(&code);
    }
    let (_, condition) = function(&archived, "meta_wayland_transaction_commit")
        .split_once("          if (")
        .expect("archived commit fence condition");
    let (condition, _) = condition
        .split_once(")\n            maybe_apply = FALSE;")
        .expect("end of archived commit fence condition");
    let condition = condition
        .replace("entry->state->drm_syncobj.acquire", "acquire")
        .replace(
            "meta_wayland_transaction_add_drm_syncobj_source",
            "legacy_meta_wayland_transaction_add_drm_syncobj_source",
        )
        .replace(
            "meta_wayland_transaction_add_dma_buf_source",
            "legacy_meta_wayland_transaction_add_dma_buf_source",
        );
    capsule.push_str(&format!(
        "\nstatic gboolean legacy_admit (LegacyTransaction *transaction,\n\
                                           MetaWaylandBuffer *buffer,\n\
                                           MetaWaylandSyncPoint *acquire) {{\n\
          return {condition};\n}}\n"
    ));
    for name in [
        "meta_wayland_transaction_dma_buf_dispatch",
        "meta_wayland_transaction_admit_buffer_source",
    ] {
        capsule.push_str(function(&current, name));
    }
    capsule.push_str(DRIVER);

    let directory = Path::new("build/wayland-transaction-buffer-sources-parity");
    fs::create_dir_all(directory).expect("create buffer source probe directory");
    let source = directory.join("fixture.c");
    let library = directory.join("fixture.so");
    fs::write(&source, capsule).expect("write fixture");
    let flags = Command::new("pkg-config")
        .args(["--cflags", "--libs", "gobject-2.0"])
        .output()
        .expect("query GObject flags");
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
                "-Wl,--wrap=g_source_attach",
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

// SAFETY: These signatures match the dynamic loader and the GLib allocator ABI.
unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlerror() -> *const c_char;
    fn dlclose(handle: *mut c_void) -> c_int;
}

// SAFETY: The native fixture transfers a GLib-allocated trace string.
#[link(name = "glib-2.0")]
unsafe extern "C" {
    fn g_free(memory: *mut c_void);
}

fn main() {
    let path = fixture();
    // SAFETY: The fixture defines both symbols and returns owned GLib strings.
    unsafe {
        let library = dlopen(path.as_ptr(), 2);
        if library.is_null() {
            let error = dlerror();
            assert!(!error.is_null());
            panic!("{}", CStr::from_ptr(error).to_string_lossy());
        }
        let symbol = dlsym(library, c"replay".as_ptr());
        assert!(!symbol.is_null());
        let replay: unsafe extern "C" fn(c_uint, c_int) -> *mut c_char =
            std::mem::transmute(symbol);
        for seed in 0..256 {
            let original = replay(seed, 0);
            let port = replay(seed, 1);
            assert!(!original.is_null() && !port.is_null());
            assert_eq!(
                CStr::from_ptr(port),
                CStr::from_ptr(original),
                "seed {seed}"
            );
            g_free(original.cast());
            g_free(port.cast());
        }
        let symbol = dlsym(library, c"verify_lifetime".as_ptr());
        assert!(!symbol.is_null());
        let verify: unsafe extern "C" fn() = std::mem::transmute(symbol);
        verify();
        assert_eq!(dlclose(library), 0);
    }
    println!("256 Wayland buffer source traces matched Mutter 51.1");
    println!(
        "Rust buffer sources rejected stale dispatch and retained a failed attachment until cancellation"
    );
}

const HEADER: &str = r#"
#include <glib.h>
#include <stdint.h>

enum { NUM_BUFFERS = 8 };
typedef struct _Gr8BufferSources Gr8BufferSources;
typedef struct { guint index; gboolean implicit; gboolean explicit; } MetaWaylandBuffer;
typedef void MetaWaylandSyncobjTimeline;
typedef struct { MetaWaylandSyncobjTimeline *timeline; uint64_t sync_point; } MetaWaylandSyncPoint;
typedef struct { GHashTable *buf_sources; } LegacyTransaction;
typedef struct { Gr8BufferSources *buf_sources; } MetaWaylandTransaction;
typedef void (*Dispatch) (MetaWaylandBuffer *, gpointer);
typedef Dispatch MetaWaylandDmaBufSourceDispatch;

typedef struct {
  GSource base;
  MetaWaylandBuffer *buffer;
  Dispatch dispatch;
  gpointer transaction;
} BufferSource;

typedef struct {
  gboolean port;
  LegacyTransaction original;
  MetaWaylandTransaction current;
  MetaWaylandBuffer buffers[NUM_BUFFERS];
  GSource *sources[NUM_BUFFERS];
  GMainContext *context;
  GString *trace;
  guint created, attached, finalized, applied;
  guint delivering;
  gboolean fail_attach;
  gboolean close_on_reconsider;
  gboolean reenter_explicit;
} Fixture;
static Fixture *active;

static void meta_wayland_transaction_maybe_apply (MetaWaylandTransaction *transaction);
static void legacy_meta_wayland_transaction_maybe_apply (LegacyTransaction *transaction);
static gboolean meta_wayland_transaction_admit_buffer_source (MetaWaylandTransaction *transaction,
                                                               MetaWaylandBuffer *buffer,
                                                               MetaWaylandSyncPoint *acquire);

static gboolean dispatch (GSource *base, GSourceFunc callback, gpointer data) {
  BufferSource *source = (BufferSource *) base;
  active->delivering = source->buffer->index;
  g_string_append_printf (active->trace, "D%u;", active->delivering);
  source->dispatch (source->buffer, source->transaction);
  return G_SOURCE_REMOVE;
}

static void finalize (GSource *base) {
  BufferSource *source = (BufferSource *) base;
  guint index = source->buffer->index;
  if (active->sources[index] == base)
    active->sources[index] = NULL;
  active->finalized++;
}

static GSourceFuncs source_funcs = {
  .dispatch = dispatch,
  .finalize = finalize,
};

static GSource *create_source (MetaWaylandBuffer *buffer, Dispatch callback,
                               gpointer transaction, gboolean tracked) {
  BufferSource *source = (BufferSource *) g_source_new (&source_funcs, sizeof *source);
  source->buffer = buffer;
  source->dispatch = callback;
  source->transaction = transaction;
  active->created++;
  if (tracked)
    active->sources[buffer->index] = &source->base;
  return &source->base;
}

static GSource *meta_wayland_dma_buf_create_source (MetaWaylandBuffer *buffer,
                                                     Dispatch callback, gpointer transaction) {
  g_string_append_printf (active->trace, "I%u;", buffer->index);
  return buffer->implicit ? create_source (buffer, callback, transaction, TRUE) : NULL;
}

static GSource *meta_wayland_drm_syncobj_create_source (MetaWaylandBuffer *buffer,
                                                         gpointer timeline,
                                                         uint64_t sync_point,
                                                         Dispatch callback, gpointer transaction) {
  g_assert_true (timeline == buffer);
  g_assert_cmpuint (sync_point, ==, 100 + buffer->index);
  g_string_append_printf (active->trace, "X%u;", buffer->index);
  if (active->reenter_explicit) {
    active->reenter_explicit = FALSE;
    g_assert_true (meta_wayland_transaction_admit_buffer_source (transaction, buffer, NULL));
  }
  return buffer->explicit ? create_source (buffer, callback, transaction, TRUE) : NULL;
}

guint __real_g_source_attach (GSource *source, GMainContext *context);
guint __wrap_g_source_attach (GSource *base, GMainContext *context) {
  BufferSource *source = (BufferSource *) base;
  g_assert_true (context == active->context);
  if (active->fail_attach)
    return 0;
  active->attached++;
  g_string_append_printf (active->trace, "+%u;", source->buffer->index);
  return __real_g_source_attach (base, context);
}
"#;

const DRIVER: &str = r#"
static gboolean contains (MetaWaylandBuffer *buffer) {
  if (active->port)
    return gr8_transaction_buffer_sources_contains (active->current.buf_sources, buffer);
  return active->original.buf_sources && g_hash_table_contains (active->original.buf_sources, buffer);
}

static gboolean pending (void) {
  if (active->port)
    return gr8_transaction_buffer_sources_pending (active->current.buf_sources);
  return active->original.buf_sources && g_hash_table_size (active->original.buf_sources) > 0;
}

static void close_sources (void) {
  if (active->port)
    g_clear_pointer (&active->current.buf_sources, gr8_transaction_buffer_sources_free);
  else
    g_clear_pointer (&active->original.buf_sources, g_hash_table_destroy);
  g_assert_false (pending ());
}

static void reconsider (void) {
  g_assert_false (contains (&active->buffers[active->delivering]));
  active->applied++;
  g_string_append_printf (active->trace, "R%u:%d;", active->delivering, pending ());
  if (active->close_on_reconsider)
    close_sources ();
}

static void meta_wayland_transaction_maybe_apply (MetaWaylandTransaction *transaction) {
  g_assert_true (transaction == &active->current);
  reconsider ();
}

static void legacy_meta_wayland_transaction_maybe_apply (LegacyTransaction *transaction) {
  g_assert_true (transaction == &active->original);
  reconsider ();
}

static void init (gboolean port) {
  active = g_new0 (Fixture, 1);
  active->port = port;
  active->context = g_main_context_new ();
  g_main_context_push_thread_default (active->context);
  active->trace = g_string_new (NULL);
  for (guint i = 0; i < NUM_BUFFERS; i++)
    active->buffers[i].index = i;
}

static gchar *finish (void) {
  close_sources ();
  g_assert_false (g_main_context_iteration (active->context, FALSE));
  g_assert_cmpuint (active->created, ==, active->finalized);
  g_main_context_pop_thread_default (active->context);
  g_main_context_unref (active->context);
  gchar *trace = g_string_free (active->trace, FALSE);
  g_clear_pointer (&active, g_free);
  return trace;
}

static gboolean add (guint index, gboolean explicit) {
  MetaWaylandBuffer *buffer = &active->buffers[index];
  MetaWaylandSyncPoint acquire = { buffer, 100 + index };
  if (active->port)
    return meta_wayland_transaction_admit_buffer_source (&active->current, buffer,
                                                         explicit ? &acquire : NULL);
  return legacy_admit (&active->original, buffer, explicit ? &acquire : NULL);
}

static void fire (GSource *source) {
  g_assert_nonnull (source);
  g_source_set_ready_time (source, 0);
  g_assert_true (g_main_context_iteration (active->context, FALSE));
}

static void snapshot (void) {
  guint mask = 0;
  for (guint i = 0; i < NUM_BUFFERS; i++) {
    gboolean attached = active->sources[i] && !g_source_is_destroyed (active->sources[i]);
    g_assert_cmpint (contains (&active->buffers[i]), ==, attached);
    mask |= attached << i;
  }
  g_assert_cmpint (pending (), ==, mask != 0);
  g_string_append_printf (active->trace, "[%u:%u:%u:%u]\n",
                          mask, active->attached, active->applied, active->finalized);
}

gchar *replay (guint seed, gboolean port) {
  init (port);
  for (guint step = 0; step < 96; step++) {
    seed = seed * 1664525u + 1013904223u;
    guint index = (seed >> 8) % NUM_BUFFERS;
    MetaWaylandBuffer *buffer = &active->buffers[index];
    buffer->implicit = (seed & 64) != 0;
    buffer->explicit = (seed & 128) != 0;
    switch ((seed >> 16) % 8) {
    case 0:
      close_sources ();
      break;
    case 1:
    case 2:
      if (active->sources[index])
        fire (active->sources[index]);
      break;
    case 3:
      if (active->sources[index]) {
        active->close_on_reconsider = TRUE;
        fire (active->sources[index]);
        active->close_on_reconsider = FALSE;
      }
      break;
    case 4:
      g_string_append_printf (active->trace, "i:%d;", add (index, FALSE));
      break;
    case 5:
      buffer->implicit = FALSE;
      g_string_append_printf (active->trace, "x:%d;", add (index, TRUE));
      break;
    default:
      g_string_append_printf (active->trace, "a:%d;", add (index, TRUE));
      break;
    }
    snapshot ();
  }
  return finish ();
}

void verify_lifetime (void) {
  init (TRUE);
  g_assert_false (meta_wayland_transaction_admit_buffer_source (&active->current, NULL, NULL));
  active->buffers[0].implicit = TRUE;
  active->reenter_explicit = TRUE;
  g_assert_false (add (0, TRUE));
  g_assert_true (contains (&active->buffers[0]));
  g_assert_cmpstr (active->trace->str, ==, "X0;I0;+0;");
  g_free (finish ());

  init (TRUE);
  active->buffers[0].explicit = TRUE;
  active->fail_attach = TRUE;
  g_assert_true (add (0, TRUE));
  g_assert_true (contains (&active->buffers[0]));
  g_assert_cmpuint (active->finalized, ==, 0);
  close_sources ();
  g_assert_null (active->sources[0]);
  g_assert_cmpuint (active->finalized, ==, 1);
  active->fail_attach = FALSE;
  g_assert_true (add (0, TRUE));
  GSource *live = active->sources[0];
  g_autoptr (GSource) stale = create_source (&active->buffers[0],
                                           meta_wayland_transaction_dma_buf_dispatch,
                                           &active->current, FALSE);
  g_source_attach (stale, active->context);
  fire (stale);
  g_assert_cmpuint (active->applied, ==, 0);
  g_assert_true (active->sources[0] == live);
  g_assert_true (pending ());
  g_clear_pointer (&stale, g_source_unref);
  fire (live);
  g_assert_cmpuint (active->applied, ==, 1);
  g_assert_false (pending ());
  g_free (finish ());
}
"#;
