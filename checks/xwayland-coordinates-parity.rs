// SPDX-License-Identifier: GPL-2.0-or-later

//! Compare the complete archived XWayland conversion entry points.

use std::{
    ffi::{CString, c_char, c_int, c_void},
    fs,
    path::Path,
    process::Command,
};

const PIN: &str = "9134e3a5869ce232bf95b77519005865747ba603";
const SOURCE: &str = "src/wayland/meta-window-xwayland.c";
const FUNCTIONS: [&str; 4] = [
    "meta_window_xwayland_stage_to_protocol",
    "meta_window_xwayland_stage_to_protocol_size",
    "meta_window_xwayland_protocol_to_stage",
    "meta_window_xwayland_protocol_to_stage_size",
];

unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlclose(handle: *mut c_void) -> c_int;
}

fn conversion_block<'a>(source: &'a str, begin: &str) -> &'a str {
    let start = source.find(begin).expect("first conversion declaration");
    source[start..]
        .split_once("\nvoid\nmeta_window_xwayland_viewport_changed (")
        .expect("last conversion declaration")
        .0
}

fn build_fixture() -> CString {
    let output = Command::new("git")
        .args(["show", &format!("{PIN}:{SOURCE}")])
        .output()
        .unwrap();
    assert!(output.status.success());
    let original = String::from_utf8(output.stdout).unwrap();
    let current = fs::read_to_string(format!("mutter/{SOURCE}")).unwrap();
    let mut capsule = NATIVE.to_owned();
    for function in FUNCTIONS {
        capsule.push_str(&format!("#define {function} archived_{function}\n"));
    }
    capsule.push_str(conversion_block(
        &original,
        "static int\nscale_and_handle_overflow (",
    ));
    for function in FUNCTIONS {
        capsule.push_str(&format!("#undef {function}\n"));
    }
    capsule.push_str(conversion_block(
        &current,
        "typedef struct\n{\n  float source[2];",
    ));
    capsule.push_str(DRIVER);

    let dir = Path::new("build/xwayland-coordinates-parity");
    fs::create_dir_all(dir).unwrap();
    let fixture = dir.join("fixture.c");
    let library = dir.join("fixture.so");
    fs::write(&fixture, capsule).unwrap();
    let flags = Command::new("pkg-config")
        .args(["--cflags", "--libs", "gobject-2.0"])
        .output()
        .unwrap();
    assert!(flags.status.success());
    let flags = String::from_utf8(flags.stdout).unwrap();
    assert!(
        Command::new("cc")
            .args([
                "-std=c17",
                "-Wall",
                "-Wextra",
                "-Werror",
                "-fPIC",
                "-shared",
                "-Wl,-z,defs"
            ])
            .arg(fixture)
            .arg("build/mutter/src/gr8-placement.o")
            .args(flags.split_whitespace())
            .args(["-lm", "-o"])
            .arg(&library)
            .status()
            .unwrap()
            .success()
    );
    CString::new(library.as_os_str().as_encoded_bytes()).unwrap()
}

fn main() {
    let path = build_fixture();
    // SAFETY: The produced library remains open while the exported probe runs.
    let library = unsafe { dlopen(path.as_ptr(), 2) };
    assert!(!library.is_null());
    // SAFETY: The loaded fixture provides this NUL-terminated symbol.
    let entry = unsafe { dlsym(library, c"run_cases".as_ptr()) };
    assert!(!entry.is_null());
    // SAFETY: The driver defines this exact function signature.
    let run: unsafe extern "C" fn() = unsafe { std::mem::transmute(entry) };
    // SAFETY: The driver takes no arguments and owns its native fixtures.
    unsafe { run() };
    // SAFETY: The returned function address is never called after closing.
    assert_eq!(unsafe { dlclose(library) }, 0);
    println!("32,768 XWayland point and size scenarios matched Mutter 51.1");
    println!("Rust defines zero for a zero-size product with a bufferless scale");
}

const NATIVE: &str = r#"
#include <glib.h>
#include <limits.h>
#include <math.h>
#include <stdint.h>

typedef enum {
  MTK_ROUNDING_STRATEGY_SHRINK, MTK_ROUNDING_STRATEGY_GROW, MTK_ROUNDING_STRATEGY_ROUND
} MtkRoundingStrategy;

typedef struct {
  gboolean has_src_rect;
  struct { struct { float width, height; } size; } src_rect;
  gboolean has_dst_size;
  int dst_width, dst_height;
} Gr8ViewportSnapshot;
typedef struct { int scale; gboolean transform; } Gr8SurfaceBufferSnapshot;
typedef struct {
  Gr8ViewportSnapshot viewport;
  struct { int scale; } applied_state;
  gboolean buffer_transform;
  int width, height;
} MetaWaylandSurface;
typedef struct { int scale; } MetaXWaylandManager;
typedef struct { MetaXWaylandManager xwayland_manager; } MetaWaylandCompositor;
typedef struct { MetaWaylandCompositor compositor; } MetaContext;
typedef struct { MetaContext context; } MetaDisplay;
typedef struct { MetaDisplay display; MetaWaylandSurface *surface; } MetaWindow;

static MetaDisplay *meta_window_get_display (MetaWindow *window) { return &window->display; }
static MetaContext *meta_display_get_context (MetaDisplay *display) { return &display->context; }
static MetaWaylandCompositor *meta_context_get_wayland_compositor (MetaContext *context) { return &context->compositor; }
static int meta_xwayland_get_effective_scale (MetaXWaylandManager *manager) { return manager->scale; }
static MetaWaylandSurface *meta_window_get_wayland_surface (MetaWindow *window) { return window->surface; }
static Gr8ViewportSnapshot meta_wayland_surface_get_viewport (const MetaWaylandSurface *surface) { return surface->viewport; }
static Gr8SurfaceBufferSnapshot meta_wayland_surface_get_buffer_mapping (const MetaWaylandSurface *surface) {
  return (Gr8SurfaceBufferSnapshot) { surface->applied_state.scale, surface->buffer_transform };
}
static int meta_wayland_surface_get_buffer_width (MetaWaylandSurface *surface) { return surface->width; }
static int meta_wayland_surface_get_buffer_height (MetaWaylandSurface *surface) { return surface->height; }
static gboolean mtk_monitor_transform_is_rotated (gboolean rotated) { return rotated; }

/* Invalid Mtk enum values are outside the comparison. */
#undef g_return_val_if_reached
#define g_return_val_if_reached(value) g_assert_not_reached ()
"#;

const DRIVER: &str = r#"
static uint32_t next (uint32_t *seed) {
  *seed = *seed * UINT32_C (1664525) + UINT32_C (1013904223);
  return *seed;
}

static void check (MetaWindow *window, int x, int y, guint options, MtkRoundingStrategy rounding) {
  int archived[2] = {23, -29};
  int port[2] = {23, -29};
  int *a = options & 1 ? &archived[0] : NULL;
  int *b = options & 2 ? &archived[1] : NULL;
  int *c = options & 1 ? &port[0] : NULL;
  int *d = options & 2 ? &port[1] : NULL;
  if (options & 4) {
    archived_meta_window_xwayland_stage_to_protocol (window, x, y, a, b, rounding);
    meta_window_xwayland_stage_to_protocol (window, x, y, c, d, rounding);
  } else {
    archived_meta_window_xwayland_protocol_to_stage (window, x, y, a, b, rounding);
    meta_window_xwayland_protocol_to_stage (window, x, y, c, d, rounding);
  }
  g_assert_cmpint (archived[0], ==, port[0]);
  g_assert_cmpint (archived[1], ==, port[1]);
  if (options & 4) {
    archived_meta_window_xwayland_stage_to_protocol_size (window, x, y, a, b);
    meta_window_xwayland_stage_to_protocol_size (window, x, y, c, d);
  } else {
    archived_meta_window_xwayland_protocol_to_stage_size (window, x, y, a, b);
    meta_window_xwayland_protocol_to_stage_size (window, x, y, c, d);
  }
  g_assert_cmpint (archived[0], ==, port[0]);
  g_assert_cmpint (archived[1], ==, port[1]);
}

void run_cases (void) {
  uint32_t seed = UINT32_C (0x4c0feb93);
  const int boundary[] = {INT_MIN, INT_MIN + 1, -33554433, -1, 0, 1, 33554433, INT_MAX - 1, INT_MAX};
  for (guint i = 0; i < 32768; i++) {
    guint options = next (&seed) >> 24;
    MetaWaylandSurface surface = {0};
    MetaWindow window = {0};
    window.display.context.compositor.xwayland_manager.scale = 1 + (next (&seed) >> 24) % 8;
    window.surface = options & 8 ? &surface : NULL;
    surface.viewport.has_dst_size = options & 16;
    surface.viewport.has_src_rect = options & 32;
    surface.buffer_transform = options & 64;
    surface.viewport.dst_width = 1 + (next (&seed) >> 20);
    surface.viewport.dst_height = 1 + (next (&seed) >> 20);
    surface.viewport.src_rect.size.width = (1 + (next (&seed) >> 20)) / 256.0f;
    surface.viewport.src_rect.size.height = (1 + (next (&seed) >> 20)) / 256.0f;
    surface.applied_state.scale = 1 + (next (&seed) >> 24) % 4;
    surface.width = 1 + (next (&seed) >> 20);
    surface.height = 1 + (next (&seed) >> 20);
    int x = i & 1 ? boundary[(next (&seed) >> 24) % G_N_ELEMENTS (boundary)] : (int) (next (&seed) >> 16) - 32768;
    int y = i & 2 ? boundary[(next (&seed) >> 24) % G_N_ELEMENTS (boundary)] : (int) (next (&seed) >> 16) - 32768;
    check (&window, x, y, options, (next (&seed) >> 24) % 3);
  }

  MetaWindow window = {0};
  window.display.context.compositor.xwayland_manager.scale = 1;
  MetaWaylandSurface surface = {0};
  surface.viewport.has_dst_size = TRUE;
  surface.viewport.dst_width = 450;
  surface.applied_state.scale = 1;
  window.surface = &surface;
  int width = 32;
  meta_window_xwayland_protocol_to_stage_size (&window, 0, 0, &width, NULL);
  g_assert_cmpint (width, ==, 0);
}
"#;
