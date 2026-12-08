// SPDX-License-Identifier: GPL-2.0-or-later

//! Compare pending Wayland region requests and state with the Mutter 51.1 archive.

use std::{
    ffi::{CStr, CString, c_char, c_int, c_void},
    fs,
    path::Path,
    process::Command,
};

const SURFACE: &str = "src/wayland/meta-wayland-surface.c";
const BACKGROUND: &str = "src/wayland/meta-wayland-background-effect.c";

unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlerror() -> *const c_char;
    fn dlclose(handle: *mut c_void) -> c_int;
}

fn archived(file: &str) -> String {
    let output = Command::new("git")
        .args(["show", &format!("9134e3a58:{file}")])
        .output()
        .expect("read pinned source");
    assert!(output.status.success(), "missing archived {file}");
    String::from_utf8(output.stdout).expect("archived source encoding")
}

fn selection<'a>(source: &'a str, begin: &str, end: &str) -> &'a str {
    let (_, tail) = source
        .split_once(begin)
        .unwrap_or_else(|| panic!("missing {begin}"));
    let length = tail.find(end).unwrap_or_else(|| panic!("missing {end}"));
    let index = source.len() - tail.len() - begin.len();
    &source[index..index + begin.len() + length]
}

fn function<'a>(source: &'a str, name: &str) -> &'a str {
    let signature = format!("\n{name} (");
    let found = source
        .find(&signature)
        .unwrap_or_else(|| panic!("missing {name}"));
    let start = source[..found].trim_end().rfind('\n').unwrap();
    let end = found + source[found..].find("\n}\n").unwrap() + 3;
    &source[start..end]
}

fn phase(code: &mut String, name: &str, parameters: &str, body: &str) {
    code.push_str(&format!(
        "\nstatic void {name} ({parameters})\n{{\n{body}\n}}\n"
    ));
}

fn fixture() -> CString {
    let old = archived(SURFACE);
    let current =
        fs::read_to_string(format!("mutter/{SURFACE}")).expect("candidate surface source");
    let old_blur = archived(BACKGROUND);
    let blur =
        fs::read_to_string(format!("mutter/{BACKGROUND}")).expect("candidate background source");
    let mut code = HEADER.to_owned();
    code.push_str(selection(
        &current,
        "static const Gr8SurfaceRegionOps surface_region_ops",
        "\n};",
    ));
    code.push_str("\n};\n");
    code.push_str(function(
        &current,
        "meta_wayland_surface_state_set_region_resource",
    ));
    code.push_str(function(&current, "get_region_input_scale"));
    for (old, current, name) in [
        (&old, &current, "wl_surface_damage"),
        (&old, &current, "wl_surface_damage_buffer"),
        (&old, &current, "wl_surface_set_input_region"),
        (&old, &current, "wl_surface_set_opaque_region"),
        (
            &old_blur,
            &blur,
            "background_effect_surface_set_blur_region",
        ),
        (
            &old_blur,
            &blur,
            "background_effect_surface_unset_pending_blur_region",
        ),
    ] {
        code.push_str(&function(old, name).replace(name, &format!("old_{name}")));
        code.push_str(function(current, name));
    }
    let state = "MetaWaylandSurfaceState *state";
    let states = "MetaWaylandSurfaceState *from, MetaWaylandSurfaceState *to";
    let apply = "MetaWaylandSurface *surface, MetaWaylandSurfaceState *state";
    phase(
        &mut code,
        "old_init",
        state,
        selection(
            &old,
            "  state->input_region = NULL;",
            "\n  wl_list_init (&state->frame_callback_list);",
        ),
    );
    phase(
        &mut code,
        "old_clear",
        state,
        selection(
            &old,
            "  g_clear_pointer (&state->surface_damage,",
            "\n  g_clear_pointer (&state->xdg_positioner,",
        ),
    );
    phase(
        &mut code,
        "old_merge",
        states,
        selection(
            &old,
            "  mtk_region_union (to->surface_damage,",
            "\n  if (from->has_new_geometry)",
        ),
    );
    phase(
        &mut code,
        "old_apply_regions",
        apply,
        selection(
            &old,
            "  if (state->opaque_region_set)",
            "\n  if (state->has_new_color_state)",
        ),
    );
    let apply_regions = selection(
        &current,
        "  gr8_pending_surface_regions_apply (",
        "get_region_input_scale);",
    );
    phase(
        &mut code,
        "apply_regions",
        apply,
        &format!("{apply_regions}get_region_input_scale);"),
    );
    let old_damage = selection(
        &old,
        "  if (!mtk_region_is_empty (state->surface_damage)",
        "\n      had_damage = TRUE;",
    );
    let damage = selection(
        &current,
        "  if (gr8_pending_surface_regions_get_damage (&state->regions,",
        "\n      had_damage = TRUE;",
    );
    phase(
        &mut code,
        "old_apply_damage",
        apply,
        &format!("{old_damage}\n    }}"),
    );
    phase(
        &mut code,
        "apply_damage",
        apply,
        &format!("  MtkRegion *surface_damage, *buffer_damage;\n{damage}\n    }}"),
    );
    code.push_str(ADAPTER);

    let dir = Path::new("build/wayland-surface-regions-parity");
    fs::create_dir_all(dir).expect("fixture directory");
    let source = dir.join("fixture.c");
    let library = dir.join("fixture.so");
    fs::write(&source, code).expect("write fixture");
    let flags = Command::new("pkg-config")
        .args(["--cflags", "--libs", "gobject-2.0"])
        .output()
        .expect("GLib flags");
    assert!(flags.status.success());
    let flags = std::str::from_utf8(&flags.stdout).expect("GLib flags encoding");
    let mtk = fs::canonicalize("build/original/mtk/mtk").expect("build pinned Mutter");
    let object = std::env::var_os("GR8_PLACEMENT_OBJECT")
        .unwrap_or_else(|| "build/mutter/src/gr8-placement.o".into());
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
                "-Wl,-z,defs"
            ])
            .arg(source)
            .arg(object)
            .arg(format!("-L{}", mtk.display()))
            .arg(format!("-Wl,-rpath,{}", mtk.display()))
            .arg("-lmutter-mtk-51")
            .args(flags.split_whitespace())
            .args(["-lm", "-o"])
            .arg(&library)
            .status()
            .expect("compile source fixture")
            .success()
    );
    CString::new(library.as_os_str().as_encoded_bytes()).expect("fixture path")
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
struct Step {
    operation: c_int,
    state: c_int,
    argument: c_int,
    cells: [c_int; 4],
}

fn next(random: &mut u32) -> u32 {
    *random = random.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
    *random >> 8
}

fn main() {
    let library = fixture();
    // SAFETY: Load the native test adapter and use the exact C signatures. Each
    // pair of isolated fixtures lives within the lifetime of the loaded library.
    unsafe {
        let handle = dlopen(library.as_ptr(), 2);
        if handle.is_null() {
            panic!("load fixture: {:?}", CStr::from_ptr(dlerror()));
        }
        macro_rules! function {
            ($name:literal, $signature:ty) => {{
                let symbol = dlsym(handle, $name.as_ptr());
                assert!(!symbol.is_null(), "missing {:?}", $name);
                std::mem::transmute::<*mut c_void, $signature>(symbol)
            }};
        }
        let create = function!(c"probe_new", unsafe extern "C" fn(c_int) -> *mut c_void);
        let release = function!(c"probe_free", unsafe extern "C" fn(*mut c_void));
        let execute = function!(
            c"probe_step",
            unsafe extern "C" fn(*mut c_void, Step) -> u32
        );
        let compare = function!(
            c"probe_compare",
            unsafe extern "C" fn(*const c_void, *const c_void) -> u32
        );
        let mut random = 0x2876_89b3;
        let mut diagnostics = 0;
        for case in 0..512 {
            let old = create(0);
            let port = create(1);
            let mut step = |operation, state, argument, cells| {
                let step = Step {
                    operation,
                    state,
                    argument,
                    cells,
                };
                let expected = execute(old, step);
                assert_eq!(execute(port, step), expected, "case {case}: {step:?}");
                assert_eq!(compare(old, port), 0, "case {case}: {step:?}");
                diagnostics |= expected & 3;
            };
            // Transfer a shared input reference, then union another pending input
            // into it. Compare the effect on the already applied reference.
            let cells = [1, 2, 27, 35];
            step(2, 0, 1, cells);
            step(6, 0, 1, cells);
            step(7, 0, 1, cells);
            step(2, 0, 0, cells);
            step(6, 0, 1, cells);
            step(6, 0, 2, cells);
            step(4, 2, 1, cells);
            step(5, 2, 0, cells);
            step(7, 2, 2, cells);
            step(2, 0, 1, [-5, -12, 4, 7]);
            step(6, 0, 1, cells);
            step(7, 1, 3, cells);
            step(7, 1, 4, cells);
            for _ in 0..96 {
                let operation = (next(&mut random) % 10) as c_int;
                let state = (next(&mut random) % 3) as c_int;
                let argument = match operation {
                    6 => (state + 1 + (next(&mut random) % 2) as c_int) % 3,
                    7 => (next(&mut random) % 5) as c_int,
                    _ => (next(&mut random) % 3) as c_int,
                };
                let cells = [
                    (next(&mut random) % 101) as c_int - 38,
                    (next(&mut random) % 101) as c_int - 38,
                    (next(&mut random) % 63) as c_int,
                    (next(&mut random) % 63) as c_int,
                ];
                step(operation, state, argument, cells);
            }
            release(old);
            release(port);
        }
        assert_eq!(diagnostics, 3, "exercise both archived null diagnostics");
        assert_eq!(dlclose(handle), 0);
    }
    println!("512 pending surface region sequences matched Mutter 51.1");
}

const HEADER: &str = r#"
#include <glib.h>
#include <stdint.h>

typedef struct _MtkRegion MtkRegion;
typedef struct { int x, y, width, height; } MtkRectangle;
MtkRegion *mtk_region_create (void);
MtkRegion *mtk_region_ref (MtkRegion *);
void mtk_region_unref (MtkRegion *);
MtkRegion *mtk_region_copy (const MtkRegion *);
void mtk_region_union (MtkRegion *, const MtkRegion *);
void mtk_region_union_rectangle (MtkRegion *, const MtkRectangle *);
gboolean mtk_region_is_empty (const MtkRegion *);
gboolean mtk_region_equal (const MtkRegion *, const MtkRegion *);
MtkRegion *mtk_region_downscale (MtkRegion *, int);

typedef struct { uintptr_t storage[8]; } Gr8PendingSurfaceRegions;
typedef struct {
  MtkRegion *(*create) (void);
  void (*unref) (MtkRegion *);
  MtkRegion *(*retain) (MtkRegion *);
  MtkRegion *(*copy) (const MtkRegion *);
  void (*merge) (MtkRegion *, const MtkRegion *);
  void (*union_rectangle) (MtkRegion *, const MtkRectangle *);
  gboolean (*is_empty) (const MtkRegion *);
  MtkRegion *(*downscale) (MtkRegion *, int);
} Gr8SurfaceRegionOps;
typedef enum { GR8_SURFACE_REGION_INPUT, GR8_SURFACE_REGION_OPAQUE, GR8_SURFACE_REGION_BLUR }
  Gr8SurfaceRegionKind;
typedef struct {
  MtkRegion *surface_damage, *buffer_damage, *input_region, *opaque_region, *background_blur_region;
  gboolean input_region_set, opaque_region_set, background_blur_region_set;
  Gr8PendingSurfaceRegions regions;
} MetaWaylandSurfaceState;
typedef struct {
  MetaWaylandSurfaceState *pending_state;
  MtkRegion *input_region, *opaque_region, *background_blur_region;
  MtkRegion *last_surface_damage, *last_buffer_damage;
  struct { int scale; } applied_state;
  gboolean xwayland;
} MetaWaylandSurface;
typedef struct { MetaWaylandSurface *surface; } MetaWaylandBackgroundEffectSurface;
typedef MtkRegion MetaWaylandRegion;

void gr8_pending_surface_regions_init (Gr8PendingSurfaceRegions *, const Gr8SurfaceRegionOps *);
void gr8_pending_surface_regions_clear (Gr8PendingSurfaceRegions *);
void gr8_pending_surface_regions_merge (const Gr8PendingSurfaceRegions *, Gr8PendingSurfaceRegions *);
void gr8_pending_surface_regions_set (Gr8PendingSurfaceRegions *, unsigned int, const MtkRegion *);
void gr8_pending_surface_regions_damage (Gr8PendingSurfaceRegions *, gboolean, int, int, int, int);
gboolean gr8_pending_surface_regions_get_damage (const Gr8PendingSurfaceRegions *, MtkRegion **, MtkRegion **);
void gr8_pending_surface_regions_apply (const Gr8PendingSurfaceRegions *, MtkRegion **, MtkRegion **,
                                        MtkRegion **, MetaWaylandSurface *, int (*) (MetaWaylandSurface *));

struct wl_client;
struct wl_resource { gpointer data; unsigned errors; };
enum { EXT_BACKGROUND_EFFECT_SURFACE_V1_ERROR_SURFACE_DESTROYED };
static gpointer wl_resource_get_user_data (struct wl_resource *resource) { return resource->data; }
static void wl_resource_post_error (struct wl_resource *resource, int error, const char *description, ...)
{ resource->errors++; }
static MtkRegion *meta_wayland_region_peek_region (MetaWaylandRegion *region) { return region; }
static MetaWaylandSurfaceState *meta_wayland_surface_get_pending_state (MetaWaylandSurface *surface)
{ return surface->pending_state; }
static gboolean meta_wayland_surface_is_xwayland (MetaWaylandSurface *surface) { return surface->xwayland; }
static int meta_wayland_surface_get_buffer_scale (MetaWaylandSurface *surface)
{ return surface->applied_state.scale; }

static void surface_process_damage (MetaWaylandSurface *surface, MtkRegion *window, MtkRegion *buffer)
{
  g_clear_pointer (&surface->last_surface_damage, mtk_region_unref);
  g_clear_pointer (&surface->last_buffer_damage, mtk_region_unref);
  surface->last_surface_damage = mtk_region_copy (window);
  surface->last_buffer_damage = mtk_region_copy (buffer);
}
"#;

const ADAPTER: &str = r#"
typedef struct {
  gboolean port;
  MetaWaylandSurface surface;
  MetaWaylandSurfaceState states[3];
} Probe;
typedef struct { int operation, state, argument; MtkRectangle rect; } Step;
static unsigned diagnostics;

static void record_critical (const char *domain, GLogLevelFlags flags, const char *message, gpointer data)
{
  if (g_str_has_prefix (message, "mtk_region_ref:"))
    diagnostics |= 1;
  else if (g_str_has_prefix (message, "mtk_region_union:"))
    diagnostics |= 2;
  else
    g_assert_not_reached ();
}

Probe *probe_new (gboolean port)
{
  Probe *probe = g_new0 (Probe, 1);
  probe->port = port;
  for (int i = 0; i < 3; i++)
    if (port)
      gr8_pending_surface_regions_init (&probe->states[i].regions, &surface_region_ops);
    else
      old_init (&probe->states[i]);
  return probe;
}

void probe_free (Probe *probe)
{
  for (int i = 0; i < 3; i++)
    if (probe->port)
      gr8_pending_surface_regions_clear (&probe->states[i].regions);
    else
      old_clear (&probe->states[i]);
  g_clear_pointer (&probe->surface.input_region, mtk_region_unref);
  g_clear_pointer (&probe->surface.opaque_region, mtk_region_unref);
  g_clear_pointer (&probe->surface.background_blur_region, mtk_region_unref);
  g_clear_pointer (&probe->surface.last_surface_damage, mtk_region_unref);
  g_clear_pointer (&probe->surface.last_buffer_damage, mtk_region_unref);
  g_free (probe);
}

unsigned probe_step (Probe *probe, Step step)
{
  MetaWaylandSurface *surface = &probe->surface;
  MetaWaylandSurfaceState *state = &probe->states[step.state];
  const MtkRectangle *rect = &step.rect;
  struct wl_resource resource = { .data = surface };
  MtkRegion *region = NULL;
  struct wl_resource region_resource = { 0 };
  MetaWaylandBackgroundEffectSurface background = { .surface = surface };
  struct wl_resource background_resource = { .data = &background };
  guint handler = g_log_set_handler ("Mtk", G_LOG_LEVEL_CRITICAL, record_critical, NULL);

  diagnostics = 0;
  surface->pending_state = state;
  if (step.operation >= 2 && step.operation <= 4 && step.argument != 0)
    {
      region = mtk_region_create ();
      if (step.argument == 1)
        mtk_region_union_rectangle (region, rect);
      region_resource.data = region;
    }

  #define CALL(name) (probe->port ? name : old_ ## name)
  switch (step.operation)
    {
    case 0:
      CALL (wl_surface_damage) (NULL, &resource, rect->x, rect->y, rect->width, rect->height);
      break;
    case 1:
      CALL (wl_surface_damage_buffer) (NULL, &resource, rect->x, rect->y, rect->width, rect->height);
      break;
    case 2:
      CALL (wl_surface_set_input_region) (NULL, &resource, region ? &region_resource : NULL);
      break;
    case 3:
      CALL (wl_surface_set_opaque_region) (NULL, &resource, region ? &region_resource : NULL);
      break;
    case 4:
      CALL (background_effect_surface_set_blur_region) (NULL, &background_resource,
                                                         region ? &region_resource : NULL);
      break;
    case 5:
      CALL (background_effect_surface_unset_pending_blur_region) (surface);
      break;
    case 6:
      if (probe->port)
        gr8_pending_surface_regions_merge (&state->regions, &probe->states[step.argument].regions);
      else
        old_merge (state, &probe->states[step.argument]);
      break;
    case 7:
      surface->xwayland = step.argument >= 2;
      surface->applied_state.scale = step.argument == 0 ? 2 : step.argument == 4 ? 1 : step.argument;
      if (probe->port)
        {
          apply_damage (surface, state);
          apply_regions (surface, state);
        }
      else
        {
          old_apply_damage (surface, state);
          old_apply_regions (surface, state);
        }
      break;
    case 8:
      if (probe->port)
        {
          gr8_pending_surface_regions_clear (&state->regions);
          gr8_pending_surface_regions_init (&state->regions, &surface_region_ops);
        }
      else
        {
          old_clear (state);
          old_init (state);
        }
      break;
    case 9:
      background.surface = NULL;
      CALL (background_effect_surface_set_blur_region) (NULL, &background_resource, NULL);
      break;
    }
  #undef CALL

  if (region)
    {
      const MtkRectangle resource_mutation = { 145, 195, 13, 17 };
      mtk_region_union_rectangle (region, &resource_mutation);
    }
  g_clear_pointer (&region, mtk_region_unref);
  g_log_remove_handler ("Mtk", handler);
  return diagnostics | (background_resource.errors << 2);
}

static gboolean same (const MtkRegion *old, const MtkRegion *port)
{
  if (!old || !port)
    return old == port;
  return mtk_region_equal (old, port);
}

unsigned probe_compare (const Probe *old, const Probe *port)
{
  if (!same (old->surface.input_region, port->surface.input_region))
    return 1;
  if (!same (old->surface.opaque_region, port->surface.opaque_region))
    return 2;
  if (!same (old->surface.background_blur_region, port->surface.background_blur_region))
    return 3;
  if (!same (old->surface.last_surface_damage, port->surface.last_surface_damage))
    return 4;
  if (!same (old->surface.last_buffer_damage, port->surface.last_buffer_damage))
    return 5;

  for (int i = 0; i < 3; i++)
    {
      MtkRegion *surface, *buffer;
      gboolean damaged =
        gr8_pending_surface_regions_get_damage (&port->states[i].regions, &surface, &buffer);
      if (!same (old->states[i].surface_damage, surface))
        return 6;
      if (!same (old->states[i].buffer_damage, buffer))
        return 7;
      if (damaged != (!mtk_region_is_empty (surface) || !mtk_region_is_empty (buffer)))
        return 8;
    }

  return 0;
}
"#;
