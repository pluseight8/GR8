// SPDX-License-Identifier: GPL-2.0-or-later

//! Compare GTK shell resource ownership and capability events with Mutter 51.1.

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

fn block<'a>(source: &'a str, signature: &str) -> &'a str {
    let tail = &source[source.find(signature).expect("find GTK handler")..];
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
    let begin = "typedef struct _Gr8GtkShellResources Gr8GtkShellResources;";
    let start = port.find(begin).unwrap();
    let (api, _) = port[start..]
        .split_once("struct _MetaWaylandGtkShell\n")
        .unwrap();
    let mut source = format!("{HEADER}{api}{SERVICES}");
    source.push_str(block(
        &original,
        "static uint32_t\ncalculate_capabilities (",
    ));
    for (signature, name) in [
        (
            "static void\ngtk_shell_destructor (",
            "gtk_shell_destructor",
        ),
        ("static void\nbind_gtk_shell (", "bind_gtk_shell"),
        ("static void\nprefs_changed (", "prefs_changed"),
        (
            "static MetaWaylandGtkShell *\nmeta_wayland_gtk_shell_new (",
            "meta_wayland_gtk_shell_new",
        ),
    ] {
        let body = block(&original, signature);
        let mut body = body.replace(name, &format!("old_{name}"));
        for called in ["gtk_shell_destructor", "bind_gtk_shell", "prefs_changed"] {
            if name != called {
                body = body.replace(called, &format!("old_{called}"));
            }
        }
        source.push_str(&body);
        source.push_str(block(&port, signature));
    }
    source.push_str(block(
        &port,
        "static void\nmeta_wayland_gtk_shell_finalize (",
    ));
    source.push_str(block(&port, "static void\nmeta_wayland_gtk_shell_init ("));
    source.push_str(DRIVER);

    let directory = Path::new("build/gtk-shell-resources-parity");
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
    // SAFETY: The fixture defines this driver and returns a GLib C string.
    unsafe {
        let library = dlopen(path.as_ptr(), 2);
        assert!(!library.is_null());
        let symbol = dlsym(library, c"run_gtk_resources".as_ptr());
        assert!(!symbol.is_null());
        let run: unsafe extern "C" fn(c_uint, c_int) -> *mut c_char = mem::transmute(symbol);
        for seed in 0..256 {
            let original = run(seed, 0);
            let candidate = run(seed, 1);
            assert!(!original.is_null() && !candidate.is_null());
            assert_eq!(
                CStr::from_ptr(candidate),
                CStr::from_ptr(original),
                "GTK shell capabilities {seed:#x}",
            );
            g_free(original.cast());
            g_free(candidate.cast());
        }
        let replacement = run(256, 1);
        assert!(!replacement.is_null());
        assert_eq!(
            CStr::from_ptr(replacement),
            c"prefs;4:1;destroy 2;create 2:3;install 2;2:1;3:1;1:1;",
        );
        g_free(replacement.cast());
        assert_eq!(dlclose(library), 0);
    }
    println!("256 GTK shell resource sequences matched Mutter 51.1; binding replacement passed");
}

const HEADER: &str = r#"
#include <glib.h>
#include <stdint.h>

struct wl_client;
struct wl_resource;
enum { GTK_SHELL1_CAPABILITY_GLOBAL_APP_MENU = 1, META_GTK_SHELL1_VERSION = 7 };
"#;

const SERVICES: &str = r#"
typedef struct { void *wayland_display; } MetaWaylandCompositor;
typedef enum { META_PREF_BUTTON_LAYOUT, ANOTHER_PREF } MetaPreference;
typedef struct {
  MetaWaylandCompositor *compositor;
  Gr8GtkShellResources *resources;
  GList *shell_resources;
  uint32_t capabilities;
} MetaWaylandGtkShell;
typedef MetaWaylandGtkShell GObject;
typedef struct { void (*finalize) (GObject *); } GObjectClass;
struct wl_resource {
  guint32 id;
  void *data;
  void (*destroy) (struct wl_resource *);
};
static const int gtk_shell1_interface;
static const int meta_wayland_gtk_shell_interface;
static struct wl_resource resources[4];
static GString *trace;
static gboolean candidate, fallback, replace;
static gboolean finalized;
static void (*listen) (MetaPreference, gpointer);
static void (*bind) (struct wl_client *, void *, guint32, guint32);
static MetaWaylandGtkShell *active_shell;

static void no_release (MetaWaylandGtkShell *shell) {}
G_DEFINE_AUTOPTR_CLEANUP_FUNC (MetaWaylandGtkShell, no_release)
#define g_object_ref(object) (object)
#define META_WAYLAND_GTK_SHELL(object) (object)
#define G_OBJECT_CLASS(object) (object)
static void parent_finalize (GObject *object) {
  g_assert_null (listen);
  finalized = TRUE;
}
static GObjectClass parent_class = { .finalize = parent_finalize };
static GObjectClass *meta_wayland_gtk_shell_parent_class = &parent_class;

static void meta_wayland_gtk_shell_init (MetaWaylandGtkShell *shell);
static MetaWaylandGtkShell *new_shell (void) {
  MetaWaylandGtkShell *shell = g_new0 (MetaWaylandGtkShell, 1);
  if (candidate)
    meta_wayland_gtk_shell_init (shell);
  return shell;
}
#define g_object_new(type, none) new_shell ()

static void *wl_global_create (void *display, const void *interface, gint version,
                               void *data, void (*callback) (struct wl_client *, void *, guint32, guint32)) {
  g_assert_true (interface == &gtk_shell1_interface);
  g_assert_cmpint (version, ==, META_GTK_SHELL1_VERSION);
  g_string_append (trace, "global;");
  bind = callback;
  return data;
}
static struct wl_resource *wl_resource_create (struct wl_client *client,
                                               const void *interface, gint version, guint32 id) {
  g_assert_true (interface == &gtk_shell1_interface);
  struct wl_resource *resource = &resources[id - 1];
  g_assert_null (resource->destroy);
  resource->id = id;
  g_string_append_printf (trace, "create %u:%d;", id, version);
  return resource;
}
static void wl_resource_set_implementation (struct wl_resource *resource, const void *impl,
                                            void *data, void (*destroy) (struct wl_resource *)) {
  g_assert_true (impl == &meta_wayland_gtk_shell_interface);
  resource->data = data;
  resource->destroy = destroy;
  g_string_append_printf (trace, "install %u;", resource->id);
}
static void *wl_resource_get_user_data (struct wl_resource *resource) { return resource->data; }
static void destroy_resource (struct wl_resource *resource) {
  g_string_append_printf (trace, "destroy %u;", resource->id);
  resource->destroy (resource);
  resource->destroy = NULL;
}
static void gtk_shell1_send_capabilities (struct wl_resource *resource, uint32_t caps) {
  g_assert_nonnull (resource->destroy);
  g_string_append_printf (trace, "%u:%u;", resource->id, caps);
  if (replace && resource->id == 4) {
    replace = FALSE;
    destroy_resource (&resources[1]);
    bind (NULL, active_shell, 3, 2);
  }
}
static gboolean meta_prefs_get_show_fallback_app_menu (void) {
  g_string_append (trace, "prefs;");
  return fallback;
}
static void meta_prefs_add_listener (void (*notify) (MetaPreference, gpointer), gpointer data) {
  g_string_append (trace, "listen;");
  g_assert_null (listen);
  listen = notify;
}
static void meta_prefs_remove_listener (void (*notify) (MetaPreference, gpointer), gpointer data) {
  g_assert_true (listen == notify);
  listen = NULL;
}
"#;

const DRIVER: &str = r#"
char *run_gtk_resources (guint seed, gboolean port) {
  MetaWaylandCompositor compositor = { 0 };
  trace = g_string_new (NULL);
  candidate = port;
  fallback = (seed & 1) == 0;
  replace = FALSE;
  finalized = FALSE;
  listen = NULL;
  active_shell = port ? meta_wayland_gtk_shell_new (&compositor) :
    old_meta_wayland_gtk_shell_new (&compositor);
  if (seed >= 256) {
    for (guint32 id = 1; id <= 4; id++)
      bind (NULL, active_shell, 7, id);
    g_string_truncate (trace, 0);
    fallback = FALSE;
    replace = TRUE;
    listen (META_PREF_BUTTON_LAYOUT, active_shell);
  } else {
    guint random = seed + 1;
    for (guint step = 0; step < 24; step++) {
      random ^= random << 13;
      random ^= random >> 17;
      random ^= random << 5;
      guint32 id = 1 + (random % G_N_ELEMENTS (resources));
      struct wl_resource *resource = &resources[id - 1];
      switch ((random >> 8) % 4) {
        case 0:
          if (!resource->destroy)
            bind (NULL, active_shell, 1 + ((random >> 16) % 7), id);
          break;
        case 1:
          if (resource->destroy)
            destroy_resource (resource);
          break;
        default:
          fallback = (random & 16) != 0;
          listen ((random & 32) ? META_PREF_BUTTON_LAYOUT : ANOTHER_PREF, active_shell);
          break;
      }
    }
  }
  char *result = g_strdup (trace->str);
  for (guint i = 0; i < G_N_ELEMENTS (resources); i++) {
    if (resources[i].destroy)
      destroy_resource (&resources[i]);
  }
  if (port) {
    meta_wayland_gtk_shell_finalize (active_shell);
    g_assert_true (finalized);
  } else {
    g_assert_null (active_shell->shell_resources);
  }
  g_free (active_shell);
  g_string_free (trace, TRUE);
  return result;
}
"#;
