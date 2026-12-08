// SPDX-License-Identifier: GPL-2.0-or-later

//! Compare the archived compositor surface queue with the actual Rust owner.

use std::ffi::{CString, c_char, c_int, c_void};
use std::{fs, path::Path, process::Command};

const PIN: &str = "9134e3a5869ce232bf95b77519005865747ba603";
const SOURCE: &str = "src/wayland/meta-wayland.c";
const MAX_EVENTS: usize = 4096;
type Replay = unsafe extern "C" fn(c_int, c_int, *const u8, usize, *mut u64) -> usize;

// SAFETY: Linux dynamic loader signatures.
unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlclose(handle: *mut c_void) -> c_int;
}

fn function<'a>(source: &'a str, name: &str) -> &'a str {
    let body = source.find(&format!("\n{name} (")).expect("function name");
    let start = source[..body].rfind('\n').expect("return type");
    let end = body + source[body..].find("\n}\n").expect("function end") + 3;
    &source[start..end]
}

fn fixture() -> CString {
    let original = Command::new("git")
        .args(["show", &format!("{PIN}:{SOURCE}")])
        .output()
        .expect("read archived compositor");
    assert!(original.status.success());
    let original = String::from_utf8(original.stdout).expect("UTF-8 compositor source");
    let current = fs::read_to_string(format!("mutter/{SOURCE}")).expect("current compositor");
    let interfaces = [
        "emit_frame_callbacks_for_stage_view",
        "meta_wayland_compositor_add_frame_callback_surface",
        "meta_wayland_compositor_remove_frame_callback_surface",
        "clear_barrier_for_stage_view_surfaces",
        "meta_wayland_compositor_add_barrier_surface",
        "meta_wayland_compositor_remove_barrier_surface",
    ];
    let mut capsule = HEADER.to_owned();
    for name in interfaces {
        capsule.push_str(&function(&original, name).replace(name, &format!("legacy_{name}")));
    }
    let declarations = current
        .split_once("#pragma GCC visibility push(hidden)\nGr8ReadySurfaces")
        .expect("Rust registry declarations")
        .1
        .split_once("#pragma GCC visibility pop")
        .expect("end of Rust registry declarations")
        .0;
    capsule.push_str("\nGr8ReadySurfaces");
    capsule.push_str(declarations);
    for name in [
        "surface_has_frame_callbacks_for_view",
        "emit_surface_frame_callbacks",
        "surface_barrier_is_ready",
    ]
    .into_iter()
    .chain(interfaces)
    {
        capsule.push_str(function(&current, name));
    }
    capsule.push_str(DRIVER);

    let dir = Path::new("build/wayland-frame-callback-surfaces-parity");
    fs::create_dir_all(dir).expect("fixture directory");
    let source = dir.join("fixture.c");
    let library = dir.join("fixture.so");
    fs::write(&source, capsule).expect("write comparison fixture");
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
            .expect("compile Rust registry comparison fixture")
            .success()
    );
    CString::new(library.as_os_str().as_encoded_bytes()).expect("fixture pathname")
}

fn main() {
    let path = fixture();
    // SAFETY: The produced library remains loaded while calling its exports.
    let library = unsafe { dlopen(path.as_ptr(), 2) };
    assert!(!library.is_null());
    // SAFETY: Both exported symbol names are NUL-terminated.
    let (replay, reenter) = unsafe {
        (
            dlsym(library, c"replay".as_ptr()),
            dlsym(library, c"verify_reentry".as_ptr()),
        )
    };
    assert!(!replay.is_null() && !reenter.is_null());
    // SAFETY: The fixture defines both exports with these exact signatures.
    let (replay, reenter): (Replay, unsafe extern "C" fn()) =
        unsafe { (std::mem::transmute(replay), std::mem::transmute(reenter)) };
    let mut seed = 0xc502_ddd1u32;
    for case in 0..512 {
        let mut steps = [0u8; 64];
        for step in &mut steps {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            *step = (seed >> 24) as u8;
        }
        for fifo in 0..=1 {
            let mut expected = [0; MAX_EVENTS];
            let mut actual = [0; MAX_EVENTS];
            // SAFETY: The trace allocations have the capacity expected by the
            // fixture, and the step bytes remain live for both replays.
            unsafe {
                let before = replay(0, fifo, steps.as_ptr(), steps.len(), expected.as_mut_ptr());
                let after = replay(1, fifo, steps.as_ptr(), steps.len(), actual.as_mut_ptr());
                assert_eq!(
                    expected[..before],
                    actual[..after],
                    "case {case}, FIFO {fifo}"
                );
            }
        }
    }
    // SAFETY: The modeled effects are contained in the native fixture.
    unsafe { reenter() };
    // SAFETY: Neither entry point is used after closing the library.
    assert_eq!(unsafe { dlclose(library) }, 0);
    println!(
        "512 compositor frame callback surface sequences matched Mutter 51.1; 3 reentry cases passed"
    );
    println!(
        "512 FIFO barrier surface sequences matched Mutter 51.1; next barrier survived reentry"
    );
}

const HEADER: &str = r#"
#include <glib-object.h>
#include <stdint.h>

typedef struct _Gr8ReadySurfaces Gr8ReadySurfaces;
typedef struct {
  Gr8ReadySurfaces *frame_callback_surfaces;
  Gr8ReadySurfaces *barrier_surfaces;
} MetaWaylandCompositorPrivate;
typedef struct {
  GObject parent;
  GList *frame_callback_surfaces;
  GList *barrier_surfaces;
} MetaWaylandCompositor;
typedef GObjectClass MetaWaylandCompositorClass;
G_DEFINE_TYPE_WITH_PRIVATE (MetaWaylandCompositor, meta_wayland_compositor, G_TYPE_OBJECT)
G_DEFINE_AUTOPTR_CLEANUP_FUNC (MetaWaylandCompositor, g_object_unref)
static void meta_wayland_compositor_init (MetaWaylandCompositor *object) {}
static void meta_wayland_compositor_class_init (MetaWaylandCompositorClass *klass) {}

typedef struct {
  GObject parent;
  gpointer role;
  guint id, view;
  gboolean has_actor, flush, obscured, mapped;
} MetaWaylandSurface;
typedef GObjectClass MetaWaylandSurfaceClass;
G_DEFINE_TYPE (MetaWaylandSurface, meta_wayland_surface, G_TYPE_OBJECT)
static void meta_wayland_surface_init (MetaWaylandSurface *surface) {
  surface->role = surface;
  surface->has_actor = TRUE;
  surface->mapped = TRUE;
}
static void meta_wayland_surface_class_init (MetaWaylandSurfaceClass *klass) {}
typedef MetaWaylandSurface MetaSurfaceActor;
typedef MetaWaylandSurface MetaWaylandActorSurface;
typedef GObject ClutterStageView;
G_DEFINE_AUTOPTR_CLEANUP_FUNC (ClutterStageView, g_object_unref)
#define META_WAYLAND_ACTOR_SURFACE(role) ((MetaWaylandActorSurface *) (role))
#define CLUTTER_ACTOR(actor) (actor)

static uint64_t *events;
static size_t trace_len;
static int64_t clock_us;
static void (*on_emit) (MetaWaylandSurface *surface);
static void (*on_unblock) (MetaWaylandSurface *surface);

static void record (guint effect, MetaWaylandSurface *surface, guint value) {
  g_assert_cmpuint (trace_len, <, 4096);
  events[trace_len++] = ((uint64_t) effect << 48) | ((uint64_t) surface->id << 32) | value;
}

static int64_t fixture_clock (void) { return clock_us; }
#define g_get_monotonic_time fixture_clock

static MetaSurfaceActor *meta_wayland_surface_get_actor (MetaWaylandSurface *surface) {
  record (1, surface, surface->has_actor);
  return surface->has_actor ? surface : NULL;
}
static gboolean meta_wayland_surface_flush_frame_callbacks (MetaWaylandSurface *surface) {
  gboolean result = surface->flush;
  surface->flush = FALSE;
  record (2, surface, result);
  return result;
}
static gboolean meta_surface_actor_wayland_is_view_primary (MetaSurfaceActor *actor, ClutterStageView *view) {
  guint id = GPOINTER_TO_UINT (g_object_get_data (view, "fixture-view"));
  record (3, actor, id);
  return actor->view == id;
}
static void meta_wayland_actor_surface_emit_frame_callbacks (MetaWaylandActorSurface *actor, uint32_t timestamp) {
  record (4, actor, timestamp);
  if (on_emit)
    on_emit (actor);
}
static gboolean meta_surface_actor_is_effectively_obscured (MetaSurfaceActor *actor) {
  record (5, actor, actor->obscured);
  return actor->obscured;
}
static gboolean clutter_actor_is_mapped (MetaSurfaceActor *actor) {
  record (6, actor, actor->mapped);
  return actor->mapped;
}
static void meta_wayland_transaction_unblock_surface (MetaWaylandSurface *surface) {
  record (7, surface, 0);
  if (on_unblock)
    on_unblock (surface);
}
"#;

const DRIVER: &str = r#"
typedef struct {
  MetaWaylandCompositor *compositor;
  MetaWaylandSurface *surfaces[8];
  ClutterStageView *views[3];
} Fixture;

static Fixture fixture_new (void) {
  Fixture fixture = {0};
  fixture.compositor = g_object_new (meta_wayland_compositor_get_type (), NULL);
  MetaWaylandCompositorPrivate *priv = meta_wayland_compositor_get_instance_private (fixture.compositor);
  priv->frame_callback_surfaces = gr8_ready_surfaces_new ();
  priv->barrier_surfaces = gr8_ready_surfaces_new ();
  for (guint i = 0; i < G_N_ELEMENTS (fixture.surfaces); i++) {
    MetaWaylandSurface *surface = g_object_new (meta_wayland_surface_get_type (), NULL);
    surface->id = i;
    surface->view = i % 3;
    fixture.surfaces[i] = surface;
  }
  for (guint i = 0; i < G_N_ELEMENTS (fixture.views); i++) {
    fixture.views[i] = g_object_new (G_TYPE_OBJECT, NULL);
    g_object_set_data (fixture.views[i], "fixture-view", GUINT_TO_POINTER (i));
  }
  return fixture;
}

static void fixture_clear (Fixture *fixture) {
  MetaWaylandCompositorPrivate *priv = meta_wayland_compositor_get_instance_private (fixture->compositor);
  gr8_ready_surfaces_free (priv->frame_callback_surfaces);
  gr8_ready_surfaces_free (priv->barrier_surfaces);
  g_list_free (fixture->compositor->frame_callback_surfaces);
  g_list_free (fixture->compositor->barrier_surfaces);
  g_object_unref (fixture->compositor);
  for (guint i = 0; i < G_N_ELEMENTS (fixture->surfaces); i++)
    g_clear_object (&fixture->surfaces[i]);
  for (guint i = 0; i < G_N_ELEMENTS (fixture->views); i++)
    g_object_unref (fixture->views[i]);
}

size_t replay (int port, int fifo, const uint8_t *steps, size_t count, uint64_t *trace) {
  Fixture f = fixture_new ();
  events = trace;
  trace_len = 0;
  void (*add) (MetaWaylandCompositor *, MetaWaylandSurface *) = port ?
    meta_wayland_compositor_add_frame_callback_surface : legacy_meta_wayland_compositor_add_frame_callback_surface;
  void (*remove) (MetaWaylandCompositor *, MetaWaylandSurface *) = port ?
    meta_wayland_compositor_remove_frame_callback_surface : legacy_meta_wayland_compositor_remove_frame_callback_surface;
  void (*emit) (MetaWaylandCompositor *, ClutterStageView *) = port ?
    emit_frame_callbacks_for_stage_view : legacy_emit_frame_callbacks_for_stage_view;
  if (fifo) {
    add = port ? meta_wayland_compositor_add_barrier_surface : legacy_meta_wayland_compositor_add_barrier_surface;
    remove = port ? meta_wayland_compositor_remove_barrier_surface : legacy_meta_wayland_compositor_remove_barrier_surface;
    emit = port ? clear_barrier_for_stage_view_surfaces : legacy_clear_barrier_for_stage_view_surfaces;
  }
  for (size_t step = 0; step < count; step++) {
    guint action = steps[step] >> 5;
    guint slot = steps[step] & 7;
    guint value = (steps[step] >> 3) & 3;
    MetaWaylandSurface *surface = f.surfaces[slot];
    clock_us = (INT64_C (1) << 42) + step * 1491;
    switch (action) {
      case 0: case 1: add (f.compositor, surface); break;
      case 2: remove (f.compositor, surface); break;
      case 3: surface->has_actor = value & 1; break;
      case 4:
        if (fifo) {
          surface->mapped = value & 1;
          surface->obscured = (value & 2) != 0;
        } else {
          surface->flush = value & 1;
        }
        break;
      case 5: surface->view = value % 3; break;
      default: emit (f.compositor, f.views[value % 3]); break;
    }
  }
  for (guint i = 0; i < G_N_ELEMENTS (f.surfaces); i++) {
    f.surfaces[i]->has_actor = !fifo;
    f.surfaces[i]->flush = TRUE;
  }
  emit (f.compositor, f.views[0]);
  emit (f.compositor, f.views[0]);
  fixture_clear (&f);
  events = NULL;
  return trace_len;
}

static Fixture *active;
static guint mode;

static void reenter_once (MetaWaylandSurface *surface) {
  MetaWaylandCompositor *compositor = active->compositor;
  g_assert_cmpuint (surface->id, ==, 0);
  on_emit = NULL;
  if (mode == 0) {
    meta_wayland_compositor_remove_frame_callback_surface (compositor, active->surfaces[1]);
    meta_wayland_compositor_add_frame_callback_surface (compositor, active->surfaces[1]);
    meta_wayland_compositor_add_frame_callback_surface (compositor, surface);
  } else if (mode == 1) {
    meta_wayland_compositor_remove_frame_callback_surface (compositor, active->surfaces[1]);
    g_clear_object (&active->surfaces[1]);
  } else {
    emit_frame_callbacks_for_stage_view (compositor, active->views[0]);
  }
}

static void assert_deliveries (guint effect, const guint *expected, guint count) {
  guint index = 0;
  for (size_t i = 0; i < trace_len; i++) {
    if (events[i] >> 48 != effect)
      continue;
    g_assert_cmpuint (index, <, count);
    g_assert_cmpuint ((events[i] >> 32) & 0xffff, ==, expected[index]);
    index++;
  }
  g_assert_cmpuint (index, ==, count);
}

static void replace_barrier_once (MetaWaylandSurface *surface) {
  MetaWaylandCompositor *compositor = active->compositor;
  MetaWaylandSurface *next = active->surfaces[1];
  g_assert_true (surface == active->surfaces[0]);
  on_unblock = NULL;
  meta_wayland_compositor_remove_barrier_surface (compositor, next);
  meta_wayland_compositor_add_barrier_surface (compositor, next);
  meta_wayland_compositor_add_barrier_surface (compositor, surface);
}

static void verify_barrier_reentry (void) {
  Fixture fixture = fixture_new ();
  active = &fixture;
  fixture.surfaces[1]->view = 0;
  meta_wayland_compositor_add_barrier_surface (fixture.compositor, fixture.surfaces[1]);
  meta_wayland_compositor_add_barrier_surface (fixture.compositor, fixture.surfaces[0]);
  on_unblock = replace_barrier_once;
  trace_len = 0;
  clear_barrier_for_stage_view_surfaces (fixture.compositor, fixture.views[0]);
  assert_deliveries (7, (const guint[]) {0}, 1);
  trace_len = 0;
  clear_barrier_for_stage_view_surfaces (fixture.compositor, fixture.views[0]);
  assert_deliveries (7, (const guint[]) {0, 1}, 2);
  fixture_clear (&fixture);
  active = NULL;
}

void verify_reentry (void) {
  uint64_t trace[4096];
  events = trace;
  for (mode = 0; mode < 3; mode++) {
    Fixture fixture = fixture_new ();
    active = &fixture;
    fixture.surfaces[1]->view = 0;
    meta_wayland_compositor_add_frame_callback_surface (fixture.compositor, fixture.surfaces[1]);
    meta_wayland_compositor_add_frame_callback_surface (fixture.compositor, fixture.surfaces[0]);
    trace_len = 0;
    on_emit = reenter_once;
    emit_frame_callbacks_for_stage_view (fixture.compositor, fixture.views[0]);
    assert_deliveries (4, (const guint[]) {0, 1}, mode == 2 ? 2 : 1);
    trace_len = 0;
    emit_frame_callbacks_for_stage_view (fixture.compositor, fixture.views[0]);
    assert_deliveries (4, (const guint[]) {0, 1}, mode == 0 ? 2 : 0);
    fixture_clear (&fixture);
    active = NULL;
  }
  verify_barrier_reentry ();
  events = NULL;
}
"#;
