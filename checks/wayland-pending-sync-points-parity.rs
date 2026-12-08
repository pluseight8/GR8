// SPDX-License-Identifier: GPL-2.0-or-later

//! Compare pending explicit synchronization ownership with the archived Mutter.

use std::ffi::{CStr, CString, c_char, c_int, c_uint, c_void};
use std::{fs, path::Path, process::Command};

const PIN: &str = "9134e3a5869ce232bf95b77519005865747ba603";
const SYNCOBJ: &str = "src/wayland/meta-wayland-linux-drm-syncobj.c";
const SURFACE: &str = "src/wayland/meta-wayland-surface.c";

// SAFETY: Linux loader APIs with a live local fixture. GLib frees trace strings.
#[link(name = "dl")]
#[link(name = "glib-2.0")]
unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlclose(handle: *mut c_void) -> c_int;
    fn dlerror() -> *const c_char;
    fn g_free(memory: *mut c_void);
}

fn archived(path: &str) -> String {
    let output = Command::new("git")
        .args(["show", &format!("{PIN}:{path}")])
        .output()
        .expect("read archived Mutter source");
    assert!(output.status.success());
    String::from_utf8(output.stdout).expect("UTF-8 Mutter source")
}

fn between<'a>(source: &'a str, begin: &str, end: &str) -> &'a str {
    let offset = source.find(begin).expect("find pinned start");
    let tail = &source[offset..];
    &tail[..tail.find(end).expect("find pinned end")]
}

fn fixture() -> CString {
    const SET: &str = "static void\nmeta_wayland_sync_point_set (";
    let legacy_set = between(
        &archived(SYNCOBJ),
        SET,
        "static void\nmeta_wayland_sync_point_finalize (",
    )
    .replace("meta_wayland_sync_point_set (", "legacy_set (");
    let surface = archived(SURFACE);
    let default = between(&surface, "  state->drm_syncobj.acquire = NULL;", "\n\n");
    let clear = between(
        &surface,
        "  g_clear_object (&state->drm_syncobj.acquire);",
        "  g_clear_object (&state->color_state);",
    );
    let merge = between(
        &surface,
        "  g_set_object (&to->drm_syncobj.acquire,",
        "  if (from->has_new_color_state)",
    );
    let port_source = fs::read_to_string(Path::new("mutter").join(SYNCOBJ)).unwrap();
    let port_set = between(
        &port_source,
        "static MetaWaylandSyncPoint *\ncreate_sync_point (",
        "static void\nmeta_wayland_sync_point_finalize (",
    );
    let contents = format!(
        "{HEADER}\n{legacy_set}\n{port_set}\n\
         static void legacy_default (State *state) {{ {default} }}\n\
         static void legacy_clear (State *state) {{ {clear} }}\n\
         static void legacy_merge (State *from, State *to) {{ {merge} }}\n{DRIVER}"
    );
    let dir = Path::new("build/wayland-pending-sync-points-parity");
    fs::create_dir_all(dir).expect("fixture directory");
    let source = dir.join("fixture.c");
    let library = dir.join("fixture.so");
    fs::write(&source, contents).expect("write fixture");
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
    // SAFETY: Fixture signatures below match their C definitions. Trace strings
    // are GLib allocations and stay valid until freed.
    unsafe {
        let handle = dlopen(path.as_ptr(), 2);
        if handle.is_null() {
            panic!("{}", CStr::from_ptr(dlerror()).to_string_lossy());
        }
        let symbol = dlsym(handle, c"replay".as_ptr());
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
                "pending explicit-sync sequence {seed:#x}",
            );
            g_free(original.cast());
            g_free(port.cast());
        }
        let symbol = dlsym(handle, c"verify_reentry".as_ptr());
        assert!(!symbol.is_null());
        let verify: unsafe extern "C" fn() = std::mem::transmute(symbol);
        verify();
        assert_eq!(dlclose(handle), 0);
    }
    println!("256 pending explicit-sync sequences matched Mutter 51.1");
    println!("Both sync points were published before nested GObject retirement");
}

const HEADER: &str = r#"
#include <glib-object.h>
#include <stdint.h>

typedef GObject MetaWaylandSyncobjTimeline;
typedef struct {
  GObject parent;
  MetaWaylandSyncobjTimeline *timeline;
  uint64_t sync_point;
  unsigned id;
} MetaWaylandSyncPoint;
typedef GObjectClass MetaWaylandSyncPointClass;
G_DEFINE_TYPE (MetaWaylandSyncPoint, fixture_sync_point, G_TYPE_OBJECT)
G_DEFINE_AUTOPTR_CLEANUP_FUNC (MetaWaylandSyncPoint, g_object_unref)
#define META_TYPE_WAYLAND_SYNC_POINT (fixture_sync_point_get_type ())

typedef struct {
  gpointer storage[2];
} Gr8PendingSyncPoints;
typedef struct {
  MetaWaylandSyncPoint *acquire;
  MetaWaylandSyncPoint *release;
} Gr8SyncPointSnapshot;
void gr8_pending_sync_points_init (Gr8PendingSyncPoints *owner);
Gr8SyncPointSnapshot gr8_pending_sync_points_snapshot (const Gr8PendingSyncPoints *owner);
MetaWaylandSyncPoint *gr8_pending_sync_points_ensure (Gr8PendingSyncPoints *owner,
                                                     gboolean release,
                                                     MetaWaylandSyncPoint *(*create) (void));
void gr8_pending_sync_points_clear (Gr8PendingSyncPoints *owner);
void gr8_pending_sync_points_merge (Gr8PendingSyncPoints *from, Gr8PendingSyncPoints *to);

typedef struct {
  Gr8SyncPointSnapshot drm_syncobj;
  Gr8PendingSyncPoints port;
} State;

static GString *trace;
static unsigned next_id, alive;

static void fixture_sync_point_init (MetaWaylandSyncPoint *point) {
  point->id = ++next_id;
  alive++;
  g_string_append_printf (trace, "new:%u;", point->id);
}

static void fixture_sync_point_finalize (GObject *object) {
  MetaWaylandSyncPoint *point = (MetaWaylandSyncPoint *) object;
  g_string_append_printf (trace, "free:%u;", point->id);
  alive--;
  g_object_unref (point->timeline);
  G_OBJECT_CLASS (fixture_sync_point_parent_class)->finalize (object);
}

static void fixture_sync_point_class_init (MetaWaylandSyncPointClass *klass) {
  klass->finalize = fixture_sync_point_finalize;
}
"#;

const DRIVER: &str = r#"
static void set_point (State *state, gboolean port, gboolean release,
                       GObject *timeline, uint32_t hi, uint32_t lo) {
  if (port)
    meta_wayland_sync_point_set (&state->port, release, timeline, hi, lo);
  else
    legacy_set (release ? &state->drm_syncobj.release : &state->drm_syncobj.acquire,
                timeline, hi, lo);
}

static void clear_points (State *state, gboolean port) {
  if (port)
    gr8_pending_sync_points_clear (&state->port);
  else {
    legacy_clear (state);
    legacy_default (state);
  }
}

static void note_point (MetaWaylandSyncPoint *point) {
  if (point)
    g_string_append_printf (trace, "%u=%u/%" G_GUINT64_FORMAT ";", point->id,
                            GPOINTER_TO_UINT (g_object_get_data (point->timeline, "id")),
                            (guint64) point->sync_point);
  else
    g_string_append (trace, "-;");
}

static uint32_t next (uint32_t *value) {
  *value = *value * UINT32_C (1664525) + UINT32_C (1013904223);
  return *value;
}

char *replay (unsigned seed, gboolean port) {
  State states[2];
  GObject *timelines[3];
  MetaWaylandSyncPoint *retained_release = NULL;
  uint32_t random = seed;
  trace = g_string_new (NULL);
  next_id = 0;
  g_assert_cmpuint (alive, ==, 0);
  for (unsigned i = 0; i < G_N_ELEMENTS (states); i++) {
    if (port)
      gr8_pending_sync_points_init (&states[i].port);
    else
      legacy_default (&states[i]);
  }
  for (unsigned i = 0; i < G_N_ELEMENTS (timelines); i++) {
    timelines[i] = g_object_new (G_TYPE_OBJECT, NULL);
    g_object_set_data (timelines[i], "id", GUINT_TO_POINTER (i + 1));
  }

  for (unsigned i = 0; i < 64; i++) {
    unsigned code = next (&random) >> 16;
    unsigned src = (code >> 4) % G_N_ELEMENTS (states);
    unsigned kind = code % 8;
    State *from = &states[src], *to = &states[1 - src];
    g_string_append_printf (trace, "[%u,%u]", src, kind);
    if (kind < 5) {
      uint32_t hi = kind ? next (&random) : 0;
      uint32_t lo = kind ? next (&random) : 0;
      set_point (from, port, kind % 2, timelines[(code >> 7) % G_N_ELEMENTS (timelines)], hi, lo);
    } else if (kind == 5) {
      if (port)
        gr8_pending_sync_points_merge (&from->port, &to->port);
      else
        legacy_merge (from, to);
    } else if (kind == 6) {
      Gr8SyncPointSnapshot snapshot = port ? gr8_pending_sync_points_snapshot (&from->port)
                                           : from->drm_syncobj;
      g_set_object (&retained_release, snapshot.release);
    } else {
      clear_points (from, port);
    }
    for (unsigned j = 0; j < G_N_ELEMENTS (states); j++) {
      Gr8SyncPointSnapshot snapshot = port ? gr8_pending_sync_points_snapshot (&states[j].port)
                                           : states[j].drm_syncobj;
      note_point (snapshot.acquire);
      note_point (snapshot.release);
    }
  }

  for (unsigned i = 0; i < G_N_ELEMENTS (states); i++)
    clear_points (&states[i], port);
  g_clear_object (&retained_release);
  for (unsigned i = 0; i < G_N_ELEMENTS (timelines); i++)
    g_object_unref (timelines[i]);
  g_assert_cmpuint (alive, ==, 0);
  return g_string_free (trace, FALSE);
}

typedef struct {
  Gr8PendingSyncPoints *from;
  Gr8PendingSyncPoints *to;
  MetaWaylandSyncPoint *acquire, *release;
  GObject *timeline;
  gboolean called;
} Reentry;

static void on_retire (gpointer data, GObject *retired) {
  Reentry *reentry = data;
  (void) retired;
  Gr8SyncPointSnapshot from = gr8_pending_sync_points_snapshot (reentry->from);
  Gr8SyncPointSnapshot to = gr8_pending_sync_points_snapshot (reentry->to);
  g_assert_null (from.acquire);
  g_assert_null (from.release);
  g_assert_true (to.acquire == reentry->acquire);
  g_assert_true (to.release == reentry->release);
  meta_wayland_sync_point_set (reentry->to, TRUE, reentry->timeline, 0, 7);
  reentry->called = TRUE;
}

void verify_reentry (void) {
  trace = g_string_new (NULL);
  GObject *timeline = g_object_new (G_TYPE_OBJECT, NULL);
  Gr8PendingSyncPoints from, to;
  gr8_pending_sync_points_init (&from);
  gr8_pending_sync_points_init (&to);

  for (unsigned i = 0; i < 2; i++) {
    meta_wayland_sync_point_set (&from, i, timeline, 0, i);
    meta_wayland_sync_point_set (&to, i, timeline, 0, i + 2);
  }
  Gr8SyncPointSnapshot snapshot = gr8_pending_sync_points_snapshot (&from);
  Reentry merge = { &from, &to, snapshot.acquire, snapshot.release, timeline, FALSE };
  g_object_weak_ref (G_OBJECT (gr8_pending_sync_points_snapshot (&to).acquire), on_retire, &merge);
  gr8_pending_sync_points_merge (&from, &to);
  g_assert_true (merge.called);
  g_assert_cmpuint (gr8_pending_sync_points_snapshot (&to).release->sync_point, ==, 7);

  Reentry clear = { &from, &to, NULL, NULL, timeline, FALSE };
  g_object_weak_ref (G_OBJECT (gr8_pending_sync_points_snapshot (&to).acquire), on_retire, &clear);
  gr8_pending_sync_points_clear (&to);
  g_assert_true (clear.called);
  g_assert_cmpuint (gr8_pending_sync_points_snapshot (&to).release->sync_point, ==, 7);
  gr8_pending_sync_points_clear (&to);
  g_assert_cmpuint (alive, ==, 0);
  g_object_unref (timeline);
  g_string_free (trace, TRUE);
}
"#;
