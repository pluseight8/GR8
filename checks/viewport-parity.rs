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

fn fixture() -> CString {
    let old = Command::new("git")
        .args(["show", &format!("{PIN}:{SOURCE}")])
        .output()
        .unwrap();
    assert!(old.status.success());
    let old = String::from_utf8(old.stdout).unwrap();
    let current = fs::read_to_string(format!("mutter/{SOURCE}")).unwrap();
    let mut capsule = NATIVE.to_owned();
    for name in [
        "set_pending_viewport_source",
        "set_pending_viewport_destination",
    ] {
        capsule.push_str(&handler(&current, "gboolean", name, name));
    }
    for (name, old_name, current_name) in [
        (SOURCE_REQUEST, "old_source", "new_source"),
        (DESTINATION_REQUEST, "old_destination", "new_destination"),
    ] {
        capsule.push_str(&handler(&old, "void", name, old_name));
        capsule.push_str(&handler(&current, "void", name, current_name));
    }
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
    println!("The retired Rust viewport left the current binding intact");
}

const NATIVE: &str = r#"
#include <glib.h>
#include <stdint.h>

typedef int32_t wl_fixed_t;
struct wl_client { int value; };
struct wl_resource { void *data; guint error; const char *description; guint reads; };
typedef struct {
  struct { struct { float x, y; } origin; struct { float width, height; } size; } viewport_src_rect;
  int viewport_dst_width, viewport_dst_height;
  gboolean has_new_viewport_src_rect, has_new_viewport_dst_size;
} MetaWaylandSurfaceState;
typedef struct { MetaWaylandSurfaceState *pending; struct wl_resource *resource; } MetaWaylandSurface;
typedef struct { float x, y, width, height; } Gr8ViewportSource;
typedef enum { GR8_VIEWPORT_APPLIED, GR8_VIEWPORT_NO_SURFACE, GR8_VIEWPORT_BAD_VALUE } Gr8ViewportRequest;
enum { WP_VIEWPORT_ERROR_NO_SURFACE = 1, WP_VIEWPORT_ERROR_BAD_VALUE };

extern Gr8ViewportRequest gr8_viewport_set_source (MetaWaylandSurface *, wl_fixed_t, wl_fixed_t, wl_fixed_t, wl_fixed_t,
                                                 gboolean (*)(MetaWaylandSurface *, const Gr8ViewportSource *));
extern Gr8ViewportRequest gr8_viewport_set_destination (MetaWaylandSurface *, int, int,
                                                      gboolean (*)(MetaWaylandSurface *, int, int));
extern void gr8_viewport_init (void *);
extern void gr8_viewport_attach (void *, struct wl_resource *, gulong);
extern gulong gr8_viewport_detach (void *, struct wl_resource *);
extern struct wl_resource *gr8_viewport_retire (void *);
extern gboolean gr8_viewport_is_bound (const void *);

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
static void compare (guint availability, const wl_fixed_t values[4], gboolean source) {
  MetaWaylandSurfaceState old_state = {{ {8, 7}, {6, 5} }, 4, 3, FALSE, FALSE};
  MetaWaylandSurfaceState new_state = old_state;
  struct wl_resource old_resource = {0}, new_resource = {0};
  MetaWaylandSurface old_surface = {availability == 2 ? &old_state : NULL, &old_resource};
  MetaWaylandSurface new_surface = {availability == 2 ? &new_state : NULL, &new_resource};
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
  g_assert_cmpfloat (old_state.viewport_src_rect.origin.x, ==, new_state.viewport_src_rect.origin.x);
  g_assert_cmpfloat (old_state.viewport_src_rect.origin.y, ==, new_state.viewport_src_rect.origin.y);
  g_assert_cmpfloat (old_state.viewport_src_rect.size.width, ==, new_state.viewport_src_rect.size.width);
  g_assert_cmpfloat (old_state.viewport_src_rect.size.height, ==, new_state.viewport_src_rect.size.height);
  g_assert_cmpint (old_state.viewport_dst_width, ==, new_state.viewport_dst_width);
  g_assert_cmpint (old_state.viewport_dst_height, ==, new_state.viewport_dst_height);
  g_assert_cmpint (old_state.has_new_viewport_src_rect, ==, new_state.has_new_viewport_src_rect);
  g_assert_cmpint (old_state.has_new_viewport_dst_size, ==, new_state.has_new_viewport_dst_size);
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
