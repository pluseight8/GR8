// SPDX-License-Identifier: GPL-2.0-or-later

//! Compare output index rebuilds and GLib retirement with Mutter 51.1.

use std::{
    ffi::{CStr, CString, c_char, c_int, c_uint, c_void},
    fs, mem,
    path::Path,
    process::Command,
};

// SAFETY: Linux loader APIs with a live local fixture. GLib frees its result.
#[link(name = "dl")]
#[link(name = "glib-2.0")]
unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(library: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlclose(library: *mut c_void) -> c_int;
    fn g_free(memory: *mut c_void);
}

fn archive(path: &str) -> String {
    let output = Command::new("git")
        .args(["show", &format!("9134e3a58:{path}")])
        .output()
        .unwrap();
    assert!(output.status.success());
    String::from_utf8(output.stdout).unwrap()
}

fn block<'a>(source: &'a str, signature: &str) -> &'a str {
    let tail = &source[source.rfind(signature).expect("find archived function")..];
    &tail[..tail.find("\n}\n").expect("find function end") + 3]
}

fn fixture() -> CString {
    let path = "src/wayland/meta-wayland-outputs.c";
    let original = archive(path);
    let monitor = archive("src/backends/meta-monitor.c");
    let port = fs::read_to_string(format!("mutter/{path}")).unwrap();
    let adapter = fs::read_to_string("mutter/src/wayland/meta-wayland-outputs.h").unwrap();
    let private = fs::read_to_string("mutter/src/wayland/meta-wayland-private.h").unwrap();
    let start = "typedef struct _Gr8OutputIndex Gr8OutputIndex;";
    let index = port.find(start).unwrap();
    let (api, _) = port[index..]
        .split_once("MetaWaylandOutput *\nmeta_wayland_outputs_lookup (")
        .unwrap();
    let prefix = private
        .split_once("/* Read-only native view of the prefix of the Rust index object. */")
        .unwrap()
        .1
        .split_once("struct _MetaWaylandCompositor\n")
        .unwrap()
        .0;
    let peek = block(
        &adapter,
        "static inline GHashTable *\nmeta_wayland_outputs_peek (",
    );
    let mut source = format!("{HEAD}{api}{prefix}{COMPOSITOR}{peek}{SERVICES}");
    for signature in [
        "MetaMonitorSpec *\nmeta_monitor_spec_clone (",
        "guint\nmeta_monitor_spec_hash (",
        "gboolean\nmeta_monitor_spec_equals (",
        "void\nmeta_monitor_spec_free (",
    ] {
        source.push_str(block(&monitor, signature));
    }
    source.push_str(block(&original, "static void\ndelayed_destroy_outputs ("));
    let update = "static void\nmeta_wayland_compositor_update_outputs (";
    source.push_str(&block(&original, update).replace(
        "meta_wayland_compositor_update_outputs",
        "old_update_outputs",
    ));
    source.push_str(block(
        &port,
        "MetaWaylandOutput *\nmeta_wayland_outputs_lookup (",
    ));
    source.push_str(block(&port, update));
    source.push_str(DRIVER);

    let directory = Path::new("build/wayland-output-index-parity");
    fs::create_dir_all(directory).unwrap();
    let fixture = directory.join("fixture.c");
    let library = directory.join("fixture.so");
    fs::write(&fixture, source).unwrap();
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
            .arg(fixture)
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
    // SAFETY: The fixture defines these drivers and returns a GLib C string.
    unsafe {
        let library = dlopen(path.as_ptr(), 2);
        assert!(!library.is_null());
        let symbol = dlsym(library, c"run_output_index".as_ptr());
        assert!(!symbol.is_null());
        let run: unsafe extern "C" fn(c_uint, c_int) -> *mut c_char = mem::transmute(symbol);
        for seed in 0..=128 {
            let original = run(seed, 0);
            let candidate = run(seed, 1);
            assert!(!original.is_null() && !candidate.is_null());
            assert_eq!(
                CStr::from_ptr(candidate),
                CStr::from_ptr(original),
                "Wayland index trace {seed:#x}",
            );
            g_free(original.cast());
            g_free(candidate.cast());
        }
        for name in [c"check_timer_shutdown", c"check_prepublication_reentry"] {
            let verify = dlsym(library, name.as_ptr());
            assert!(!verify.is_null());
            let verify: unsafe extern "C" fn() = mem::transmute(verify);
            verify();
        }
        assert_eq!(dlclose(library), 0);
    }
    println!("128 output index sequences and nested hotplug matched Mutter 51.1");
    println!("Rust output index passed shutdown and two prepublication reentry cases");
}

const HEAD: &str = r#"
#include <glib-object.h>
#include <stdarg.h>
#include <string.h>
typedef struct _MetaWaylandCompositor MetaWaylandCompositor;
typedef GObject MetaWaylandOutput;
typedef GObject MetaMonitor;
typedef struct { char *connector, *vendor, *product, *serial; } MetaMonitorSpec;
typedef struct { GList *monitors; } MetaMonitorManager;
"#;

const COMPOSITOR: &str = r#"
struct _MetaWaylandCompositor {
  GObject parent;
  GHashTable *outputs;
  Gr8OutputIndex *output_index;
};
typedef GObjectClass MetaWaylandCompositorClass;
G_DEFINE_TYPE (MetaWaylandCompositor, fixture_compositor, G_TYPE_OBJECT)
static void fixture_compositor_init (MetaWaylandCompositor *compositor) {}
static void fixture_compositor_class_init (MetaWaylandCompositorClass *klass) {}
"#;

const SERVICES: &str = r#"
void meta_monitor_spec_free (MetaMonitorSpec *);
G_DEFINE_AUTOPTR_CLEANUP_FUNC (MetaMonitorSpec, meta_monitor_spec_free)
G_DEFINE_AUTOPTR_CLEANUP_FUNC (MetaWaylandOutput, g_object_unref)
typedef struct { MetaMonitorSpec spec; gboolean active; guint id; } MonitorInfo;
static GString *trace;
static guint next_id;
static guint living;
static gboolean candidate;
static gboolean reenter;
static gboolean reenter_on_create;
static GObject *mode_to_release;
static MetaWaylandCompositor *current;
static MetaMonitorManager manager;
static MetaMonitor *nested_monitor;
static void (*rebuild) (MetaWaylandCompositor *, MetaMonitorManager *);

static void rebuild_with_nested_monitor (void) {
  g_clear_list (&manager.monitors, NULL);
  manager.monitors = g_list_prepend (NULL, nested_monitor);
  rebuild (current, &manager);
}
static void mode_released (gpointer data, GObject *expired) {
  rebuild_with_nested_monitor ();
}

G_GNUC_PRINTF (1, 2)
static void note (const char *format, ...) {
  va_list args;
  va_start (args, format);
  g_string_append_vprintf (trace, format, args);
  va_end (args);
}
static GHashTable *peek (void) {
  return candidate ? meta_wayland_outputs_peek (current) : current->outputs;
}
static guint output_id (MetaWaylandOutput *output) {
  return output ? GPOINTER_TO_UINT (g_object_get_data (output, "id")) : 0;
}
static void output_released (gpointer data, GObject *expired) {
  note ("free %u;", GPOINTER_TO_UINT (data));
  living--;
}
static MonitorInfo *info (MetaMonitor *monitor) { return g_object_get_data (monitor, "monitor"); }
static GList *meta_monitor_manager_get_monitors (MetaMonitorManager *m) { return m->monitors; }
static MetaMonitorSpec *meta_monitor_get_spec (MetaMonitor *monitor) {
  note ("spec %u;", info (monitor)->id);
  return &info (monitor)->spec;
}
static gboolean meta_monitor_is_active (MetaMonitor *monitor) {
  note ("active %u:%d;", info (monitor)->id, info (monitor)->active);
  return info (monitor)->active;
}
static MetaWaylandOutput *meta_wayland_output_new (MetaWaylandCompositor *compositor, MetaMonitor *monitor) {
  g_assert_null (peek ());
  MetaWaylandOutput *output = g_object_new (G_TYPE_OBJECT, NULL);
  ++next_id;
  ++living;
  g_object_set_data (output, "id", GUINT_TO_POINTER (next_id));
  g_object_weak_ref (output, output_released, GUINT_TO_POINTER (next_id));
  note ("create %u for %u;", next_id, info (monitor)->id);
  if (reenter_on_create) {
    reenter_on_create = FALSE;
    rebuild_with_nested_monitor ();
  }
  return output;
}
static void wayland_output_update_for_output (MetaWaylandOutput *output, MetaMonitor *monitor) {
  g_assert_null (peek ());
  note ("update %u for %u;", output_id (output), info (monitor)->id);
  g_clear_object (&mode_to_release);
}
static void make_output_inert (gpointer key, gpointer value, gpointer data) {
  g_assert_nonnull (peek ());
  note ("inert %u with %u active;", output_id (value), g_hash_table_size (peek ()));
  if (reenter) {
    reenter = FALSE;
    rebuild_with_nested_monitor ();
  }
}
static GSource *fixture_timer (guint interval) {
  GSource *source = g_timeout_source_new_seconds (interval);
  g_assert_cmpuint (interval, ==, 10);
  note ("timer %u;", interval);
  g_source_set_ready_time (source, 0);
  return source;
}
#define g_timeout_source_new_seconds fixture_timer
typedef struct { void (*callback) (gpointer); gpointer data; } LegacyTimer;
static gboolean call_legacy_timer (gpointer data) {
  LegacyTimer *timer = data;
  timer->callback (timer->data);
  return G_SOURCE_REMOVE;
}
static void mtk_timeout_add_seconds_once (guint interval, void (*callback) (gpointer), gpointer data) {
  GSource *source = fixture_timer (interval);
  LegacyTimer *timer = g_new (LegacyTimer, 1);
  *timer = (LegacyTimer) { callback, data };
  g_source_set_callback (source, call_legacy_timer, timer, g_free);
  g_source_attach (source, g_main_context_get_thread_default ());
  g_source_unref (source);
}
"#;

const DRIVER: &str = r#"
static void note_active (gpointer key, gpointer value, gpointer data) {
  MetaMonitorSpec *spec = key;
  note ("%s=%u;", spec->connector, output_id (value));
}
static void start (gboolean port) {
  trace = g_string_new (NULL);
  candidate = port;
  next_id = 0;
  living = 0;
  reenter = FALSE;
  reenter_on_create = FALSE;
  current = g_object_new (fixture_compositor_get_type (), NULL);
  if (port)
    current->output_index = gr8_wayland_output_index_new ();
  rebuild = port ? meta_wayland_compositor_update_outputs : old_update_outputs;
}
static void finish (void) {
  g_clear_list (&manager.monitors, NULL);
  if (candidate)
    g_clear_pointer (&current->output_index, gr8_wayland_output_index_free);
  else
    g_clear_pointer (&current->outputs, g_hash_table_destroy);
  g_assert_cmpuint (living, ==, 0);
  g_clear_object (&current);
}

char *run_output_index (guint seed, gboolean port) {
  MonitorInfo infos[] = {
    { {"A", "g", "p", "one"}, TRUE, 1 }, { {"B", "g", "p", "two"}, TRUE, 2 },
    { {"A", "g", "p", "one"}, TRUE, 3 }, { {"C", "g", "p", "three"}, FALSE, 4 },
    { {"A", "g", "p", "other"}, TRUE, 5 },
  };
  MetaMonitor *monitors[G_N_ELEMENTS (infos)];
  GMainContext *context = g_main_context_new ();
  g_main_context_push_thread_default (context);
  start (port);
  for (guint i = 0; i < G_N_ELEMENTS (infos); i++) {
    monitors[i] = g_object_new (G_TYPE_OBJECT, NULL);
    g_object_set_data (monitors[i], "monitor", &infos[i]);
  }
  guint random = seed + 1;
  for (guint step = 0; step < 12; step++) {
    random ^= random << 13;
    random ^= random >> 17;
    random ^= random << 5;
    g_clear_list (&manager.monitors, NULL);
    if (seed == 128 && step < 2) {
      if (step == 0)
        manager.monitors = g_list_prepend (NULL, monitors[0]);
      else {
        reenter = TRUE;
        nested_monitor = monitors[1];
      }
    } else {
      for (guint i = 0; i < G_N_ELEMENTS (infos); i++) {
        guint index = (i + step) % G_N_ELEMENTS (infos);
        if (random & (1u << index))
          manager.monitors = g_list_prepend (manager.monitors, monitors[index]);
      }
    }
    rebuild (current, &manager);
    note ("table;");
    g_hash_table_foreach (peek (), note_active, NULL);
    MetaMonitorSpec *spec = &infos[2].spec;
    MetaWaylandOutput *looked_up = port ?
      meta_wayland_outputs_lookup (current, spec) : g_hash_table_lookup (peek (), spec);
    note ("lookup %u;", output_id (looked_up));
    if (step % 3 == 2) {
      while (g_main_context_iteration (context, FALSE))
        ;
    }
  }
  finish ();
  for (guint i = 0; i < G_N_ELEMENTS (monitors); i++)
    g_object_unref (monitors[i]);
  g_main_context_pop_thread_default (context);
  g_main_context_unref (context);
  return g_string_free (trace, FALSE);
}

void check_prepublication_reentry (void) {
  MonitorInfo infos[] = {
    { {"A", "g", "p", "one"}, TRUE, 1 }, { {"B", "g", "p", "two"}, TRUE, 2 },
    { {"C", "g", "p", "three"}, TRUE, 3 }, { {"D", "g", "p", "four"}, TRUE, 4 },
  };
  MetaMonitor *monitors[G_N_ELEMENTS (infos)];
  GMainContext *context = g_main_context_new ();
  g_main_context_push_thread_default (context);
  for (guint i = 0; i < G_N_ELEMENTS (infos); i++) {
    monitors[i] = g_object_new (G_TYPE_OBJECT, NULL);
    g_object_set_data (monitors[i], "monitor", &infos[i]);
  }

  for (guint during_create = 0; during_create <= 1; during_create++) {
    start (TRUE);
    nested_monitor = monitors[3];
    manager.monitors = g_list_append (NULL, monitors[0]);
    if (during_create) {
      reenter_on_create = TRUE;
    } else {
      manager.monitors = g_list_append (manager.monitors, monitors[1]);
      rebuild (current, &manager);
      manager.monitors = g_list_remove (manager.monitors, monitors[1]);
      mode_to_release = g_object_new (G_TYPE_OBJECT, NULL);
      g_object_weak_ref (mode_to_release, mode_released, NULL);
    }
    manager.monitors = g_list_append (manager.monitors, monitors[2]);
    g_string_truncate (trace, 0);
    rebuild (current, &manager);

    g_assert_cmpuint (g_hash_table_size (peek ()), ==, 1);
    g_assert_nonnull (meta_wayland_outputs_lookup (current, &infos[3].spec));
    g_assert_null (meta_wayland_outputs_lookup (current, &infos[0].spec));
    g_assert_null (strstr (trace->str, "spec 3;"));
    if (during_create)
      g_assert_null (strstr (trace->str, "update 1 for 1;"));
    else
      g_assert_nonnull (strstr (trace->str, "update 1 for 1;"));

    g_assert_cmpuint (living, ==, during_create ? 2 : 3);
    while (g_main_context_iteration (context, FALSE))
      ;
    g_assert_cmpuint (living, ==, 1);
    finish ();
    g_string_free (trace, TRUE);
  }

  for (guint i = 0; i < G_N_ELEMENTS (monitors); i++)
    g_object_unref (monitors[i]);
  g_main_context_pop_thread_default (context);
  g_main_context_unref (context);
}

void check_timer_shutdown (void) {
  MonitorInfo info = { {"DP-1", "g", "p", "one"}, TRUE, 1 };
  GMainContext *context = g_main_context_new ();
  g_main_context_push_thread_default (context);
  start (TRUE);
  MetaMonitor *monitor = g_object_new (G_TYPE_OBJECT, NULL);
  g_object_set_data (monitor, "monitor", &info);
  manager.monitors = g_list_prepend (NULL, monitor);
  rebuild (current, &manager);
  g_clear_list (&manager.monitors, NULL);
  rebuild (current, &manager);
  rebuild (current, &manager);
  g_assert_cmpuint (living, ==, 1);
  g_assert_true (g_main_context_pending (context));
  finish ();
  g_assert_false (g_main_context_iteration (context, FALSE));
  g_object_unref (monitor);
  g_main_context_pop_thread_default (context);
  g_main_context_unref (context);
  g_string_free (trace, TRUE);
}
"#;
