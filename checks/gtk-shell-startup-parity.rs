// SPDX-License-Identifier: GPL-2.0-or-later

//! Compare the archived GTK Wayland launch and focus handlers with the Rust adapter.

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

fn block<'a>(source: &'a str, name: &str) -> &'a str {
    let tail = &source[source.find(name).expect("find GTK handler")..];
    &tail[..tail.find("\n}\n").expect("find GTK handler end") + 3]
}

fn fixture() -> CString {
    let path = "src/wayland/meta-wayland-gtk-shell.c";
    let original = Command::new("git")
        .args(["show", &format!("9134e3a58:{path}")])
        .output()
        .unwrap();
    assert!(original.status.success());
    let original = String::from_utf8(original.stdout).unwrap();
    let port = fs::read_to_string(format!("mutter/{path}")).unwrap();
    let adapters = port
        .split_once("typedef struct\n{\n  MetaStartupSequence * (* lookup)")
        .unwrap()
        .1
        .split_once("static void\ngtk_surface_request_focus (")
        .unwrap()
        .0;
    let mut source =
        format!("{HEADER}typedef struct\n{{\n  MetaStartupSequence * (* lookup){adapters}");
    for name in [
        "gtk_surface_request_focus",
        "gtk_shell_set_startup_id",
        "gtk_shell_notify_launch",
    ] {
        let signature = format!("static void\n{name} (");
        source.push_str(&block(&original, &signature).replace(name, &format!("old_{name}")));
        source.push_str(block(&port, &signature));
    }
    source.push_str(DRIVER);
    let directory = Path::new("build/gtk-shell-startup-parity");
    fs::create_dir_all(directory).unwrap();
    let fixture = directory.join("fixture.c");
    let library = directory.join("fixture.so");
    fs::write(&fixture, source).unwrap();
    let flags = Command::new("pkg-config")
        .args(["--cflags", "--libs", "gobject-2.0"])
        .output()
        .unwrap();
    assert!(flags.status.success());
    let placement = std::env::var_os("GR8_PLACEMENT_OBJECT")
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
            .arg(fixture)
            .arg(placement)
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
    // SAFETY: The fixture defines this driver and returns a GLib C string.
    unsafe {
        let library = dlopen(path.as_ptr(), 2);
        assert!(!library.is_null());
        let symbol = dlsym(library, c"run_gtk_startup".as_ptr());
        assert!(!symbol.is_null());
        let run: unsafe extern "C" fn(c_uint, c_int) -> *mut c_char = mem::transmute(symbol);
        for seed in 0..256 {
            let original = run(seed, 0);
            let candidate = run(seed, 1);
            assert!(!original.is_null() && !candidate.is_null());
            assert_eq!(
                CStr::from_ptr(candidate),
                CStr::from_ptr(original),
                "GTK launch/focus trace {seed:#x}",
            );
            g_free(original.cast());
            g_free(candidate.cast());
        }
        for (case, expected) in [
            (256, c"lookup id;workspace;timestamp;complete;remove;"),
            (
                257,
                c"lookup id;workspace;timestamp;complete;remove;move 1;",
            ),
            (258, c"lookup id;roundtrip;"),
        ] {
            let candidate = run(case, 1);
            assert!(!candidate.is_null());
            assert_eq!(CStr::from_ptr(candidate), expected);
            g_free(candidate.cast());
        }
        assert_eq!(dlclose(library), 0);
    }
    println!("256 GTK shell traces matched Mutter 51.1; three retirement cases passed");
}

const HEADER: &str = r#"
#include <glib-object.h>
#include <stdint.h>
#include <string.h>

typedef GObject MetaStartupSequence;
typedef struct { MetaStartupSequence *sequence; } MetaStartupNotification;
typedef struct { MetaStartupNotification *startup_notification; int closing; } MetaDisplay;
typedef struct { MetaDisplay *display; gboolean unmanaging; } MetaWindow;
typedef MetaDisplay MetaContext;
typedef MetaDisplay MetaWaylandCompositor;
typedef struct { MetaWaylandCompositor *compositor; MetaWindow *window; } MetaWaylandSurface;
typedef struct { MetaWaylandSurface *surface; } MetaWaylandGtkSurface;
typedef struct { MetaWaylandCompositor *compositor; } MetaWaylandGtkShell;
struct wl_client;
struct wl_resource { void *data; };
enum { META_CLIENT_TYPE_APPLICATION = 2 };

static GString *trace;
static MetaWindow *target;
static guint scenario;
static int workspace;
static void no_release (void *object) {}
G_DEFINE_AUTOPTR_CLEANUP_FUNC (MetaDisplay, no_release)
G_DEFINE_AUTOPTR_CLEANUP_FUNC (MetaWindow, no_release)
static void *wl_resource_get_user_data (struct wl_resource *resource) { return resource->data; }
static MetaContext *meta_wayland_compositor_get_context (MetaWaylandCompositor *c) { return c; }
static MetaDisplay *meta_context_get_display (MetaContext *context) { return context; }
static MetaWindow *meta_wayland_surface_get_window (MetaWaylandSurface *s) { return s->window; }

static MetaStartupSequence *meta_startup_notification_lookup_sequence (MetaStartupNotification *n,
                                                                       const char *id) {
  g_string_append_printf (trace, "lookup %s;", id ? id : "(null)");
  return id && strcmp (id, "id") == 0 ? n->sequence : NULL;
}
static int meta_startup_sequence_get_workspace (MetaStartupSequence *sequence) {
  g_string_append (trace, "workspace;");
  return workspace;
}
static uint64_t meta_startup_sequence_get_timestamp (MetaStartupSequence *sequence) {
  g_string_append (trace, "timestamp;");
  return UINT64_C (0x1234567887654321);
}
static void meta_startup_sequence_complete (MetaStartupSequence *sequence) {
  g_string_append (trace, "complete;");
  if (scenario == 256)
    target->unmanaging = TRUE;
}
static void meta_startup_notification_remove_sequence (MetaStartupNotification *n,
                                                       MetaStartupSequence *sequence) {
  g_assert_true (n->sequence == sequence);
  g_string_append (trace, "remove;");
  g_clear_object (&n->sequence);
}
static void meta_window_change_workspace_by_index (MetaWindow *window, int index, gboolean append) {
  g_assert_true (append);
  g_string_append_printf (trace, "move %d;", index);
  if (scenario == 257)
    target->unmanaging = TRUE;
}
static void meta_window_activate_full (MetaWindow *window, uint32_t timestamp, int client, void *target_workspace) {
  g_assert_cmpint (client, ==, META_CLIENT_TYPE_APPLICATION);
  g_assert_null (target_workspace);
  g_string_append_printf (trace, "activate %u;", timestamp);
}
static void meta_window_set_demands_attention (MetaWindow *window) {
  g_string_append (trace, "attention;");
}
static uint32_t meta_display_get_current_time_roundtrip (MetaDisplay *display) {
  g_string_append (trace, "roundtrip;");
  if (scenario == 258)
    display->closing = 1;
  return UINT32_C (0xf1234567);
}
static MetaStartupSequence *new_sequence (MetaDisplay *display, const char *id, uint64_t timestamp) {
  g_string_append_printf (trace, "new %s %" G_GUINT64_FORMAT ";", id, (guint64) timestamp);
  return g_object_new (G_TYPE_OBJECT, NULL);
}
static void meta_startup_notification_add_sequence (MetaStartupNotification *n, MetaStartupSequence *sequence) {
  g_string_append (trace, "add;");
  g_set_object (&n->sequence, sequence);
}
static void warn (const char *format, const char *id) {
  g_string_append_printf (trace, format, id);
  g_string_append_c (trace, ';');
}
#undef g_warning
#define g_warning(format, id) warn (format, id)
#define g_object_new(type, display_prop, display, id_prop, id, time_prop, time, end) new_sequence (display, id, time)
#undef g_object_ref
#define g_object_ref(object) (object)
"#;

const DRIVER: &str = r#"
char *run_gtk_startup (guint seed, gboolean port) {
  MetaStartupNotification registry = { 0 };
  MetaDisplay display = { .startup_notification = &registry };
  MetaWindow window = { .display = &display };
  MetaWaylandSurface surface = { .compositor = &display, .window = &window };
  MetaWaylandGtkSurface gtk_surface = { .surface = &surface };
  MetaWaylandGtkShell gtk_shell = { .compositor = &display };
  struct wl_resource surface_resource = { .data = &gtk_surface };
  struct wl_resource shell_resource = { .data = &gtk_shell };
  void (*focus)(struct wl_client *, struct wl_resource *, const char *) =
    port ? gtk_surface_request_focus : old_gtk_surface_request_focus;
  void (*set_id)(struct wl_client *, struct wl_resource *, const char *) =
    port ? gtk_shell_set_startup_id : old_gtk_shell_set_startup_id;
  void (*launch)(struct wl_client *, struct wl_resource *, const char *) =
    port ? gtk_shell_notify_launch : old_gtk_shell_notify_launch;
  const char *ids[] = { NULL, "", "missing", "id" };

  trace = g_string_new (NULL);
  scenario = seed;
  target = &window;
  if (seed >= 256) {
    if (seed < 258) {
      launch (NULL, &shell_resource, "id");
      g_string_truncate (trace, 0);
      workspace = 1;
      focus (NULL, &surface_resource, "id");
    } else {
      launch (NULL, &shell_resource, "id");
    }
  } else {
    workspace = (int) (seed % 3) - 1;
    for (guint step = 0; step < 12; step++) {
      const char *id = ids[(seed + step) % G_N_ELEMENTS (ids)];
      switch (((seed >> 2) + step) % 3) {
        case 0:
          launch (NULL, &shell_resource, "id");
          break;
        case 1:
          if (id || !registry.sequence)
            set_id (NULL, &shell_resource, id);
          break;
        case 2:
          gtk_surface.surface = (seed & 16) ? NULL : &surface;
          surface.window = (seed & 32) ? NULL : &window;
          focus (NULL, &surface_resource, id);
          break;
      }
    }
  }
  g_clear_object (&registry.sequence);
  return g_string_free (trace, FALSE);
}
"#;
