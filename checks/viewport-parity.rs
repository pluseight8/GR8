// SPDX-License-Identifier: GPL-2.0-or-later

//! Compare the archived wp_viewport handlers with the Rust-backed adapters.

use std::{
    ffi::{CString, c_char, c_int, c_void},
    fs,
    path::Path,
    process::Command,
};

const PIN: &str = "9134e3a5869ce232bf95b77519005865747ba603";
const SOURCE: &str = "src/wayland/meta-wayland-viewporter.c";
const SURFACE: &str = "src/wayland/meta-wayland-surface.c";
const SOURCE_REQUEST: &str = "wp_viewport_set_source";
const DESTINATION_REQUEST: &str = "wp_viewport_set_destination";

unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlclose(handle: *mut c_void) -> c_int;
}

fn handler(source: &str, ty: &str, name: &str, label: &str) -> String {
    let body = source
        .split_once(&format!("\n{name} ("))
        .unwrap()
        .1
        .split_once("\n}\n")
        .unwrap()
        .0;
    format!("static {ty}\n{label} ({body}\n}}\n")
}

fn archived(path: &str) -> String {
    let old = Command::new("git")
        .args(["show", &format!("{PIN}:{path}")])
        .output()
        .unwrap();
    assert!(old.status.success());
    String::from_utf8(old.stdout).unwrap()
}

fn excerpt<'a>(source: &'a str, begin: &str, end: &str) -> &'a str {
    let tail = &source[source.find(begin).expect("first viewport operation")..];
    &tail[..tail.find(end).expect("last viewport operation")]
}

fn fixture() -> CString {
    let old = archived(SOURCE);
    let old_surface = archived(SURFACE);
    let current = fs::read_to_string(format!("mutter/{SOURCE}")).unwrap();
    let mut capsule = NATIVE.to_owned();
    capsule.push_str(&handler(
        &current,
        "Gr8PendingViewport *",
        "get_pending_viewport",
        "get_pending_viewport",
    ));
    for (name, old_name, current_name) in [
        (SOURCE_REQUEST, "old_source", "new_source"),
        (DESTINATION_REQUEST, "old_destination", "new_destination"),
    ] {
        capsule.push_str(&handler(&old, "void", name, old_name));
        capsule.push_str(&handler(&current, "void", name, current_name));
    }
    let native_apply = excerpt(
        &old_surface,
        "\nmeta_wayland_surface_apply_viewport (",
        "\nvoid\nmeta_wayland_surface_apply_state (",
    );
    let normalize = excerpt(
        native_apply,
        "      gboolean has_dst_size = state->viewport_dst_width > 0;",
        "\n    }",
    );
    let apply = excerpt(
        native_apply,
        "  if (state->has_new_viewport_src_rect)",
        "\n#ifdef HAVE_XWAYLAND",
    );
    let merge = excerpt(
        &old_surface,
        "  if (from->has_new_viewport_src_rect)",
        "\n  if (from->subsurface_placement_ops",
    );
    let reset = excerpt(
        &old_surface,
        "  state->has_new_viewport_src_rect = FALSE;",
        "\n\n  state->subsurface_placement_ops",
    );
    let unset = excerpt(
        &old,
        "      pending->viewport_src_rect.size.width = -1;",
        "\n    }",
    );
    capsule.push_str(&format!(
        "static gboolean old_normalize (MetaWaylandSurface *surface, MetaWaylandSurfaceState *state) {{
           gboolean update_xwayland = FALSE;
           {normalize}
           return update_xwayland;
         }}
         static void old_apply (MetaWaylandSurface *surface, MetaWaylandSurfaceState *state) {{
           {apply}
         }}
         static void old_merge (MetaWaylandSurfaceState *from, MetaWaylandSurfaceState *to) {{
           {merge}
         }}
         static void old_reset (MetaWaylandSurfaceState *state) {{ {reset} }}
         static void old_unset (MetaWaylandSurfaceState *pending) {{ {unset} }}\n"
    ));
    capsule.push_str(DRIVER);

    let directory = Path::new("build/viewport-parity");
    fs::create_dir_all(directory).unwrap();
    let source = directory.join("fixture.c");
    let library = directory.join("fixture.so");
    fs::write(&source, capsule).unwrap();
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
                "-Wno-unused-parameter",
                "-fPIC",
                "-shared",
                "-Wl,-z,defs"
            ])
            .arg(source)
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
    let path = fixture();
    // SAFETY: The produced library remains open until the test returns.
    let library = unsafe { dlopen(path.as_ptr(), 2) };
    assert!(!library.is_null());
    // SAFETY: The fixture provides this NUL-terminated symbol.
    let entry = unsafe { dlsym(library, c"run_cases".as_ptr()) };
    assert!(!entry.is_null());
    // SAFETY: The fixture exports exactly this signature.
    let run: unsafe extern "C" fn() = unsafe { std::mem::transmute(entry) };
    // SAFETY: The fixture owns all the state needed for the test.
    unsafe { run() };
    // SAFETY: No executable code from the fixture is used after this call.
    assert_eq!(unsafe { dlclose(library) }, 0);
    println!("2,136 viewport source and destination requests matched Mutter 51.1");
    println!("1,024 viewport merge and commit cases matched Mutter 51.1");
    println!("The retired Rust viewport left the current binding intact");
}

const NATIVE: &str = r#"
#include <glib.h>
#include <stdint.h>

typedef int32_t wl_fixed_t;
struct wl_client { int value; };
struct wl_resource { void *data; guint error; const char *description; guint reads; };
typedef struct { struct { float x, y; } origin; struct { float width, height; } size; } FixtureRect;
typedef struct { uint32_t storage[8]; } Gr8PendingViewport;
typedef struct { uint32_t storage[8]; } Gr8AppliedViewport;
typedef struct {
  gboolean has_src_rect;
  FixtureRect src_rect;
  gboolean has_dst_size;
  int dst_width, dst_height;
} Gr8ViewportSnapshot;
typedef struct {
  FixtureRect viewport_src_rect;
  int viewport_dst_width, viewport_dst_height;
  gboolean has_new_viewport_src_rect, has_new_viewport_dst_size;
  Gr8PendingViewport viewport;
} MetaWaylandSurfaceState;
typedef struct {
  MetaWaylandSurfaceState *pending;
  struct wl_resource *resource;
  struct { int scale; } applied_state;
  Gr8ViewportSnapshot viewport;
} MetaWaylandSurface;
typedef enum { GR8_VIEWPORT_APPLIED, GR8_VIEWPORT_NO_SURFACE, GR8_VIEWPORT_BAD_VALUE } Gr8ViewportRequest;
enum { WP_VIEWPORT_ERROR_NO_SURFACE = 1, WP_VIEWPORT_ERROR_BAD_VALUE };

extern Gr8ViewportRequest gr8_viewport_set_source (MetaWaylandSurface *, wl_fixed_t, wl_fixed_t, wl_fixed_t, wl_fixed_t,
                                                 Gr8PendingViewport * (*)(MetaWaylandSurface *));
extern Gr8ViewportRequest gr8_viewport_set_destination (MetaWaylandSurface *, int, int,
                                                      Gr8PendingViewport * (*)(MetaWaylandSurface *));
extern void gr8_viewport_init (void *);
extern void gr8_viewport_attach (void *, struct wl_resource *, gulong);
extern gulong gr8_viewport_detach (void *, struct wl_resource *);
extern struct wl_resource *gr8_viewport_retire (void *);
extern gboolean gr8_viewport_is_bound (const void *);
extern void gr8_pending_viewport_init (Gr8PendingViewport *);
extern void gr8_pending_viewport_reset (Gr8PendingViewport *);
extern void gr8_pending_viewport_unset (Gr8PendingViewport *);
extern void gr8_pending_viewport_merge (const Gr8PendingViewport *, Gr8PendingViewport *);
extern gboolean gr8_pending_viewport_has_updates (const Gr8PendingViewport *);
extern void gr8_applied_viewport_init (Gr8AppliedViewport *);
extern Gr8ViewportSnapshot gr8_applied_viewport_snapshot (const Gr8AppliedViewport *);
extern gboolean gr8_viewport_normalize_xwayland (Gr8PendingViewport *, const Gr8AppliedViewport *, int);
extern void gr8_viewport_apply (const Gr8PendingViewport *, Gr8AppliedViewport *);

static double wl_fixed_to_double (wl_fixed_t value) {
  return value / 256.0;
}

static void *wl_resource_get_user_data (struct wl_resource *resource) {
  return resource->data;
}

static void wl_resource_post_error (struct wl_resource *resource, guint error, const char *description) {
  g_assert_cmpuint (resource->error, ==, 0);
  resource->error = error;
  resource->description = description;
}

static MetaWaylandSurfaceState *meta_wayland_surface_get_pending_state (MetaWaylandSurface *surface) {
  surface->resource->reads++;
  return surface->pending;
}
"#;

const DRIVER: &str = r#"
static void compare_snapshot (Gr8ViewportSnapshot old, Gr8ViewportSnapshot new) {
  g_assert_cmpint (old.has_src_rect, ==, new.has_src_rect);
  g_assert_cmpfloat (old.src_rect.origin.x, ==, new.src_rect.origin.x);
  g_assert_cmpfloat (old.src_rect.origin.y, ==, new.src_rect.origin.y);
  g_assert_cmpfloat (old.src_rect.size.width, ==, new.src_rect.size.width);
  g_assert_cmpfloat (old.src_rect.size.height, ==, new.src_rect.size.height);
  g_assert_cmpint (old.has_dst_size, ==, new.has_dst_size);
  g_assert_cmpint (old.dst_width, ==, new.dst_width);
  g_assert_cmpint (old.dst_height, ==, new.dst_height);
}

static void compare (guint availability, const wl_fixed_t values[4], gboolean source) {
  MetaWaylandSurfaceState old_state = {0}, new_state = {0};
  struct wl_resource old_resource = {0}, new_resource = {0};
  MetaWaylandSurface old_surface = { .pending = availability == 2 ? &old_state : NULL, .resource = &old_resource };
  MetaWaylandSurface new_surface = { .pending = availability == 2 ? &new_state : NULL, .resource = &new_resource };
  Gr8AppliedViewport applied;
  gr8_pending_viewport_init (&new_state.viewport);
  gr8_applied_viewport_init (&applied);
  old_resource.data = availability ? &old_surface : NULL;
  new_resource.data = availability ? &new_surface : NULL;
  if (source) {
    old_source (NULL, &old_resource, values[0], values[1], values[2], values[3]);
    new_source (NULL, &new_resource, values[0], values[1], values[2], values[3]);
  } else {
    old_destination (NULL, &old_resource, values[2], values[3]);
    new_destination (NULL, &new_resource, values[2], values[3]);
  }
  g_assert_cmpuint (old_resource.reads, ==, new_resource.reads);
  g_assert_cmpuint (old_resource.error, ==, new_resource.error);
  g_assert_cmpstr (old_resource.description, ==, new_resource.description);
  g_assert_cmpint (old_state.has_new_viewport_src_rect || old_state.has_new_viewport_dst_size,
                   ==, gr8_pending_viewport_has_updates (&new_state.viewport));
  old_apply (&old_surface, &old_state);
  gr8_viewport_apply (&new_state.viewport, &applied);
  compare_snapshot (old_surface.viewport, gr8_applied_viewport_snapshot (&applied));
}

static void request (MetaWaylandSurfaceState *old, MetaWaylandSurfaceState *new, guint fields, int width) {
  struct wl_resource old_resource = {0}, new_resource = {0};
  MetaWaylandSurface old_surface = { .pending = old, .resource = &old_resource };
  MetaWaylandSurface new_surface = { .pending = new, .resource = &new_resource };
  old_resource.data = &old_surface;
  new_resource.data = &new_surface;
  if (fields & 1) {
    int x = width > 0 ? 123 : -256, y = width > 0 ? 37 : -256;
    int w = width > 0 ? 413 : -256, h = width > 0 ? 891 : -256;
    old_source (NULL, &old_resource, x, y, w, h);
    new_source (NULL, &new_resource, x, y, w, h);
  }
  if (fields & 2) {
    old_destination (NULL, &old_resource, width, width > 0 ? 11 : -1);
    new_destination (NULL, &new_resource, width, width > 0 ? 11 : -1);
  }
  g_assert_cmpuint (old_resource.error, ==, 0);
  g_assert_cmpuint (new_resource.error, ==, 0);
}

static void compare_commit (guint flags) {
  MetaWaylandSurfaceState old_from = {0}, old_to = {0};
  MetaWaylandSurfaceState new_from = {0}, new_to = {0};
  MetaWaylandSurface surface = { .applied_state.scale = flags & 512 ? 3 : 2 };
  Gr8AppliedViewport applied;
  gr8_pending_viewport_init (&new_from.viewport);
  gr8_pending_viewport_init (&new_to.viewport);
  gr8_applied_viewport_init (&applied);

  request (&old_to, &new_to, (flags >> 2) & 3, flags & 16 ? 1 : 9);
  old_apply (&surface, &old_to);
  gr8_viewport_apply (&new_to.viewport, &applied);
  if (flags & 32) {
    old_reset (&old_to);
    gr8_pending_viewport_reset (&new_to.viewport);
  }
  request (&old_from, &new_from, flags & 3, flags & 64 ? -1 : 1);
  if (flags & 128) {
    old_unset (&old_from);
    gr8_pending_viewport_unset (&new_from.viewport);
  }
  old_merge (&old_from, &old_to);
  gr8_pending_viewport_merge (&new_from.viewport, &new_to.viewport);
  gboolean updates = old_to.has_new_viewport_src_rect || old_to.has_new_viewport_dst_size;
  g_assert_cmpint (updates, ==, gr8_pending_viewport_has_updates (&new_to.viewport));
  if (updates && (flags & 256)) {
    gboolean original_refresh = old_normalize (&surface, &old_to);
    gboolean rust_refresh = gr8_viewport_normalize_xwayland (&new_to.viewport, &applied,
                                                             surface.applied_state.scale);
    g_assert_cmpint (original_refresh, ==, rust_refresh);
  }
  old_apply (&surface, &old_to);
  gr8_viewport_apply (&new_to.viewport, &applied);
  compare_snapshot (surface.viewport, gr8_applied_viewport_snapshot (&applied));
}

void run_cases (void) {
  const wl_fixed_t values[] = {INT32_MIN, -257, -256, -1, 0, 1, 128, 256, 511, INT32_MAX};
  const wl_fixed_t positions[][2] = {{0, 0}, {-256, -256}, {INT32_MAX, 129}, {1, -1}, {-256, 0}, {-1, -1}};
  for (guint availability = 0; availability < 3; availability++)
    for (guint width = 0; width < G_N_ELEMENTS (values); width++)
      for (guint height = 0; height < G_N_ELEMENTS (values); height++) {
        for (guint position = 0; position < G_N_ELEMENTS (positions); position++) {
          const wl_fixed_t rect[] = {positions[position][0], positions[position][1], values[width], values[height]};
          compare (availability, rect, TRUE);
        }
        const wl_fixed_t rect[] = {0, 0, values[width], values[height]};
        compare (availability, rect, FALSE);
      }

  const wl_fixed_t common[][4] = {{128, 128, 1, 1}, {256, 256, 256, 256},
    {538, 120, 144, 900}, {32, 99, 42, 44}, {0, 0, 1, 4000}, {1, 0, INT32_MAX, 256}};
  for (guint mode = 0; mode < 3; mode++)
    for (guint i = 0; i < G_N_ELEMENTS (common); i++) {
      compare (mode, common[i], TRUE);
      compare (mode, common[i], FALSE);
    }

  for (guint flags = 0; flags < 1024; flags++)
    compare_commit (flags);

  gpointer binding[2];
  struct wl_resource first = {0}, second = {0};
  gr8_viewport_init (binding);
  g_assert_false (gr8_viewport_is_bound (binding));
  gr8_viewport_attach (binding, &first, 7);
  g_assert_true (gr8_viewport_retire (binding) == &first);
  gr8_viewport_attach (binding, &second, 9);
  g_assert_cmpuint (gr8_viewport_detach (binding, &first), ==, 0);
  g_assert_true (gr8_viewport_is_bound (binding));
  g_assert_cmpuint (gr8_viewport_detach (binding, &second), ==, 9);
  g_assert_false (gr8_viewport_is_bound (binding));
}
"#;
