// SPDX-License-Identifier: GPL-2.0-or-later

//! Compare Wayland buffer mapping requests and staged state with Mutter 51.1.

use std::ffi::{CString, c_char, c_int, c_void};
use std::{fs, path::Path, process::Command};

const SOURCE: &str = "src/wayland/meta-wayland-surface.c";

// SAFETY: Linux loader APIs with live handles and NUL-terminated paths.
unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlclose(handle: *mut c_void) -> c_int;
}

fn excerpt<'a>(source: &'a str, begin: &str, end: &str) -> &'a str {
    let tail = &source[source.find(begin).expect("first mapping statement")..];
    &tail[..tail.find(end).expect("last mapping statement")]
}

fn function<'a>(source: &'a str, signature: &str) -> &'a str {
    let body = excerpt(source, signature, "\n}\n");
    let start = source.find(signature).unwrap();
    &source[start..start + body.len() + 3]
}

fn fixture() -> CString {
    let old = Command::new("git")
        .args(["show", &format!("9134e3a58:{SOURCE}")])
        .output()
        .expect("read pinned source");
    assert!(old.status.success());
    let old = String::from_utf8(old.stdout).expect("UTF-8 source");
    let port = fs::read_to_string(format!("mutter/{SOURCE}")).expect("read candidate source");
    let mut capsule = HEADER.to_owned();
    capsule.push_str(function(
        &old,
        "\nstatic MtkMonitorTransform\ntransform_from_wl_output_transform (",
    ));
    for prop in ["scale", "transform"] {
        let name = format!("wl_surface_set_buffer_{prop}");
        let signature = format!("\nstatic void\n{name} (");
        let replacement = format!("old_{name}");
        capsule.push_str(&function(&old, &signature).replace(&name, &replacement));
        capsule.push_str(function(&port, &signature));
    }
    let old_reset_scale = excerpt(&old, "  state->scale = 0;", "\n");
    let old_reset_transform = excerpt(&old, "  state->has_new_buffer_transform = FALSE;", "\n");
    let old_merge = excerpt(
        &old,
        "  if (from->scale > 0)",
        "\n  if (from->has_new_viewport_src_rect)",
    );
    let old_commit = excerpt(
        &old,
        "  if (pending->scale > 0)",
        "\n  if (!meta_wayland_surface_explicit_sync_validate",
    );
    let old_apply = excerpt(
        &old,
        "  if (state->has_new_buffer_transform)",
        "\n  if (state->has_new_viewport_src_rect",
    );
    let apply = excerpt(
        &port,
        "  gr8_surface_buffer_mapping_apply_transform (",
        "\n  if (gr8_pending_viewport_has_updates",
    );
    let init = excerpt(
        &old,
        "  surface->applied_state.scale = 1;",
        "\n\n  surface_version",
    );
    capsule.push_str(&format!(
        "static void old_reset (MetaWaylandSurfaceState *state) {{
           {old_reset_scale}
           {old_reset_transform}
         }}
         static void old_merge (MetaWaylandSurfaceState *from, MetaWaylandSurfaceState *to) {{
           {old_merge}
         }}
         static void old_commit (MetaWaylandSurface *surface, MetaWaylandSurfaceState *pending) {{
           {old_commit}
         }}
         static void old_apply (MetaWaylandSurface *surface, MetaWaylandSurfaceState *state) {{
           {old_apply}
         }}
         static void apply (MetaWaylandSurface *surface, MetaWaylandSurfaceState *state) {{
           {apply}
         }}
         static void old_init (MetaWaylandSurface *surface) {{ {init} }}\n"
    ));
    capsule.push_str(DRIVER);

    let directory = Path::new("build/buffer-mapping-parity");
    fs::create_dir_all(directory).expect("fixture directory");
    let source = directory.join("fixture.c");
    let library = directory.join("fixture.so");
    fs::write(&source, capsule).expect("write fixture");
    let flags = Command::new("pkg-config")
        .args(["--cflags", "--libs", "gobject-2.0"])
        .output()
        .expect("GLib flags");
    assert!(flags.status.success());
    let flags = std::str::from_utf8(&flags.stdout).expect("UTF-8 flags");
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
                "-Wl,-z,defs",
            ])
            .arg(source)
            .arg(object)
            .args(flags.split_whitespace())
            .args(["-lm", "-o"])
            .arg(&library)
            .status()
            .expect("build buffer mapping fixture")
            .success()
    );
    CString::new(library.as_os_str().as_encoded_bytes()).expect("fixture pathname")
}

fn main() {
    let fixture = fixture();
    // SAFETY: Use the exact native fixture symbol before unloading the library.
    unsafe {
        let library = dlopen(fixture.as_ptr(), 2);
        assert!(!library.is_null());
        let symbol = dlsym(library, c"run_cases".as_ptr());
        assert!(!symbol.is_null());
        let run = std::mem::transmute::<*mut c_void, unsafe extern "C" fn()>(symbol);
        run();
        assert_eq!(dlclose(library), 0);
    }
    println!("1,024 buffer mapping sequences matched Mutter 51.1");
}

const HEADER: &str = r#"
#include <glib.h>
#include <stdarg.h>
#include <stdint.h>
#define HAVE_XWAYLAND 1

typedef int MtkMonitorTransform;
enum { MTK_MONITOR_TRANSFORM_NORMAL, MTK_MONITOR_TRANSFORM_90,
       MTK_MONITOR_TRANSFORM_180, MTK_MONITOR_TRANSFORM_270,
       MTK_MONITOR_TRANSFORM_FLIPPED, MTK_MONITOR_TRANSFORM_FLIPPED_90,
       MTK_MONITOR_TRANSFORM_FLIPPED_180, MTK_MONITOR_TRANSFORM_FLIPPED_270 };
enum wl_output_transform {
  WL_OUTPUT_TRANSFORM_NORMAL, WL_OUTPUT_TRANSFORM_90, WL_OUTPUT_TRANSFORM_180,
  WL_OUTPUT_TRANSFORM_270, WL_OUTPUT_TRANSFORM_FLIPPED, WL_OUTPUT_TRANSFORM_FLIPPED_90,
  WL_OUTPUT_TRANSFORM_FLIPPED_180, WL_OUTPUT_TRANSFORM_FLIPPED_270
};
enum { WL_SURFACE_ERROR_INVALID_SCALE, WL_SURFACE_ERROR_INVALID_TRANSFORM };
struct wl_client;
struct wl_resource { gpointer data; guint error; const char *description; int argument; };

typedef struct { int storage[2]; } Gr8PendingBufferMapping;
typedef struct { int storage[3]; } Gr8SurfaceBufferMapping;
typedef struct { int scale, transform; } Gr8SurfaceBufferSnapshot;
typedef struct {
  int scale, buffer_transform;
  gboolean has_new_buffer_transform;
  Gr8PendingBufferMapping buffer_mapping;
} MetaWaylandSurfaceState;
typedef struct MetaWaylandSurface MetaWaylandSurface;
typedef struct {
  MetaWaylandSurface *surface;
  int scale, sampled_transform;
  guint reads;
} MetaXWaylandManager;
typedef struct { MetaXWaylandManager xwayland_manager; } MetaWaylandCompositor;
struct MetaWaylandSurface {
  MetaWaylandSurfaceState *pending_state;
  MetaWaylandCompositor *compositor;
  gboolean port, is_xwayland;
  struct { int scale; } applied_state, committed_state;
  int buffer_transform;
  Gr8SurfaceBufferMapping buffer_mapping;
};

void gr8_pending_buffer_mapping_reset (Gr8PendingBufferMapping *);
void gr8_pending_buffer_mapping_set_scale (Gr8PendingBufferMapping *, int);
void gr8_pending_buffer_mapping_set_transform (Gr8PendingBufferMapping *, int);
void gr8_pending_buffer_mapping_merge (const Gr8PendingBufferMapping *, Gr8PendingBufferMapping *);
void gr8_surface_buffer_mapping_init (Gr8SurfaceBufferMapping *);
void gr8_surface_buffer_mapping_commit (Gr8SurfaceBufferMapping *, const Gr8PendingBufferMapping *);
int gr8_surface_buffer_mapping_committed_scale (const Gr8SurfaceBufferMapping *);
void gr8_surface_buffer_mapping_apply_transform (Gr8SurfaceBufferMapping *, const Gr8PendingBufferMapping *);
void gr8_surface_buffer_mapping_apply_client_scale (Gr8SurfaceBufferMapping *, const Gr8PendingBufferMapping *);
void gr8_surface_buffer_mapping_refresh_xwayland_scale (Gr8SurfaceBufferMapping *, int);
Gr8SurfaceBufferSnapshot gr8_surface_buffer_mapping_snapshot (const Gr8SurfaceBufferMapping *);

static gpointer wl_resource_get_user_data (struct wl_resource *resource) { return resource->data; }
static void wl_resource_post_error (struct wl_resource *resource, guint error, const char *format, ...) {
  va_list args;
  va_start (args, format);
  resource->argument = va_arg (args, int);
  va_end (args);
  resource->error = error;
  resource->description = format;
}
static gboolean meta_wayland_surface_is_xwayland (MetaWaylandSurface *surface) {
  return surface->is_xwayland;
}
static int meta_xwayland_get_effective_scale (MetaXWaylandManager *manager) {
  MetaWaylandSurface *surface = manager->surface;
  manager->sampled_transform = surface->port ?
    gr8_surface_buffer_mapping_snapshot (&surface->buffer_mapping).transform : surface->buffer_transform;
  manager->reads++;
  return manager->scale;
}
"#;

const DRIVER: &str = r#"
static void compare (MetaWaylandSurface *old, MetaWaylandSurface *port) {
  Gr8SurfaceBufferSnapshot mapping = gr8_surface_buffer_mapping_snapshot (&port->buffer_mapping);
  g_assert_cmpint (old->applied_state.scale, ==, mapping.scale);
  g_assert_cmpint (old->buffer_transform, ==, mapping.transform);
  g_assert_cmpint (old->committed_state.scale, ==,
                   gr8_surface_buffer_mapping_committed_scale (&port->buffer_mapping));
  g_assert_cmpuint (old->compositor->xwayland_manager.reads, ==, port->compositor->xwayland_manager.reads);
  g_assert_cmpint (old->compositor->xwayland_manager.sampled_transform, ==,
                   port->compositor->xwayland_manager.sampled_transform);
}

static void compare_request (MetaWaylandSurface *old, MetaWaylandSurface *port, int value, gboolean scale) {
  struct wl_resource a = { .data = old }, b = { .data = port };
  if (scale) {
    old_wl_surface_set_buffer_scale (NULL, &a, value);
    wl_surface_set_buffer_scale (NULL, &b, value);
  } else {
    old_wl_surface_set_buffer_transform (NULL, &a, value);
    wl_surface_set_buffer_transform (NULL, &b, value);
  }
  g_assert_cmpuint (a.error, ==, b.error);
  g_assert_cmpstr (a.description, ==, b.description);
  g_assert_cmpint (a.argument, ==, b.argument);
}

static void commit_and_apply (MetaWaylandSurface *old, MetaWaylandSurface *port) {
  old_commit (old, old->pending_state);
  gr8_surface_buffer_mapping_commit (&port->buffer_mapping, &port->pending_state->buffer_mapping);
  compare (old, port);
  old_apply (old, old->pending_state);
  apply (port, port->pending_state);
  compare (old, port);
}

void run_cases (void) {
  for (guint flags = 0; flags < 1024; flags++) {
    MetaWaylandSurfaceState old_to = {0}, new_to = {0}, old_from = {0}, new_from = {0};
    MetaWaylandCompositor old_compositor = {0}, new_compositor = {0};
    MetaWaylandSurface old = { .pending_state = &old_to, .compositor = &old_compositor };
    MetaWaylandSurface port = { .pending_state = &new_to, .compositor = &new_compositor, .port = TRUE };
    old_compositor.xwayland_manager.surface = &old;
    new_compositor.xwayland_manager.surface = &port;
    old_compositor.xwayland_manager.scale = new_compositor.xwayland_manager.scale = flags & 2 ? 3 : 1;
    old.is_xwayland = port.is_xwayland = !!(flags & 1);
    old_init (&old);
    gr8_surface_buffer_mapping_init (&port.buffer_mapping);
    old_reset (&old_to);
    gr8_pending_buffer_mapping_reset (&new_to.buffer_mapping);
    compare (&old, &port);
    compare_request (&old, &port, 2, TRUE);
    compare_request (&old, &port, 1, FALSE);
    commit_and_apply (&old, &port);

    if (flags & 4) {
      old_reset (&old_to);
      gr8_pending_buffer_mapping_reset (&new_to.buffer_mapping);
    }
    old_reset (&old_from);
    gr8_pending_buffer_mapping_reset (&new_from.buffer_mapping);
    old.pending_state = &old_from;
    port.pending_state = &new_from;
    if (flags & 8)
      compare_request (&old, &port, flags & 16 ? INT32_MAX : 0, TRUE);
    if (flags & 32)
      compare_request (&old, &port, ((int) (flags >> 6) % 10) - 1, FALSE);
    old_merge (&old_from, &old_to);
    gr8_pending_buffer_mapping_merge (&new_from.buffer_mapping, &new_to.buffer_mapping);
    old.pending_state = &old_to;
    port.pending_state = &new_to;
    old_compositor.xwayland_manager.scale = new_compositor.xwayland_manager.scale = 2;
    commit_and_apply (&old, &port);
  }
}
"#;
