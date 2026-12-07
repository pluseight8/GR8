// SPDX-License-Identifier: GPL-2.0-or-later

//! Compare title, description and WM_CLASS updates with archived Mutter 51.1.

use std::ffi::{CString, c_char, c_int, c_uint, c_void};
use std::{fs, path::Path, process::Command};

const REFERENCE: &str = "9134e3a58:src/core/window.c";

// SAFETY: Linux dynamic loader functions.
#[link(name = "dl")]
unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlclose(handle: *mut c_void) -> c_int;
}

fn section<'a>(content: &'a str, begin: &str, end: &str) -> &'a str {
    let tail = &content[content.find(begin).expect("start of metadata block")..];
    &tail[..tail.find(end).expect("end of metadata block")]
}

fn description(source: &str) -> &str {
    section(
        source,
        "\nstatic void\nmeta_window_update_desc (",
        "\nstatic void\nmeta_window_main_monitor_changed (",
    )
}

fn setters(source: &str) -> String {
    let title = section(source, "\nvoid\nmeta_window_set_title (", "\n}\n");
    let class = section(source, "\nvoid\nmeta_window_set_wm_class (", "\n}\n");
    format!("{title}\n}}\n{class}\n}}\n")
}

fn fixture() -> CString {
    let source = Command::new("git")
        .args(["show", REFERENCE])
        .output()
        .expect("read archived Mutter");
    assert!(source.status.success());
    let original = String::from_utf8(source.stdout).expect("reference UTF-8 source");
    let port = fs::read_to_string("mutter/src/core/window.c").expect("GR8 metadata adapters");
    let original_description =
        description(&original).replace("meta_window_update_desc", "reference_desc");
    let reference = setters(&original)
        .replace("meta_window_set_title", "reference_title")
        .replace("meta_window_set_wm_class", "reference_class")
        .replace("meta_window_update_desc", "reference_desc");
    let port_description = description(&port);
    let port_setters = setters(&port);
    let title = section(
        &port,
        "\nconst char *\nmeta_window_get_title (",
        "\nMetaStackLayer\nmeta_window_get_layer (",
    );
    let class = section(
        &port,
        "\nconst char *\nmeta_window_get_wm_class (",
        "\n/**\n * meta_window_get_sandboxed_app_id:",
    );

    let directory = Path::new("build/window-identity-metadata-parity");
    fs::create_dir_all(directory).expect("create fixture directory");
    let source = directory.join("fixture.c");
    let library = directory.join("fixture.so");
    fs::write(
        &source,
        format!(
            "{HEADER}{original_description}{reference}{title}{class}
             {port_description}{port_setters}{DRIVER}",
        ),
    )
    .expect("write fixture");
    let glib = Command::new("pkg-config")
        .args(["--cflags", "--libs", "gobject-2.0"])
        .output()
        .expect("GLib flags");
    assert!(glib.status.success());
    let flags = std::str::from_utf8(&glib.stdout).expect("GLib flags UTF-8");
    let placement = std::env::var_os("GR8_PLACEMENT_OBJECT")
        .unwrap_or_else(|| "build/mutter/src/gr8-placement.o".into());
    let status = Command::new(std::env::var_os("CC").unwrap_or_else(|| "cc".into()))
        .args([
            "-std=c17",
            "-Wall",
            "-Wextra",
            "-Werror",
            "-fPIC",
            "-shared",
            "-Wl,-z,defs",
        ])
        .arg(&source)
        .arg(placement)
        .args(flags.split_whitespace())
        .args(["-lm", "-o"])
        .arg(&library)
        .status()
        .expect("compile metadata fixture");
    assert!(status.success());
    CString::new(library.as_os_str().as_encoded_bytes()).expect("fixture pathname")
}

fn main() {
    let path = fixture();
    // SAFETY: The shared library remains loaded while calling its exact FFI entry.
    unsafe {
        let library = dlopen(path.as_ptr(), 2);
        assert!(!library.is_null());
        let symbol = dlsym(library, c"run_identity_metadata".as_ptr());
        assert!(!symbol.is_null());
        type Probe = unsafe extern "C" fn(c_int, c_int, c_uint) -> u64;
        let run = std::mem::transmute::<*mut c_void, Probe>(symbol);
        for protocol in 0..2 {
            for sequence in 0..256 {
                assert_eq!(
                    run(1, protocol, sequence),
                    run(0, protocol, sequence),
                    "protocol {protocol}, metadata sequence {sequence}"
                );
            }
        }
        assert_eq!(dlclose(library), 0);
    }
    println!("512 window title, WM_CLASS and description sequences matched Mutter 51.1");
}

const HEADER: &str = r#"
#include <glib.h>
#define HAVE_XWAYLAND 1
#define META_WINDOW_CLIENT_TYPE_X11 1
#define META_IS_WINDOW(window) ((window) != NULL)
#define G_OBJECT(window) (window)
typedef struct { gpointer storage[4]; } Gr8WindowIdentityMetadata;
typedef struct { Gr8WindowIdentityMetadata identity_metadata; } MetaWindowPrivate;
typedef struct {
  MetaWindowPrivate priv;
  gboolean original;
  int client_type;
  guint64 stamp, trace;
  char *title, *res_class, *res_name, *desc;
} MetaWindow;
enum { GR8_WINDOW_TITLE, GR8_WINDOW_CLASS, GR8_WINDOW_INSTANCE };
enum { PROP_TITLE, PROP_WM_CLASS };
static const guint obj_props[] = { PROP_TITLE, PROP_WM_CLASS };

void gr8_window_identity_metadata_init (Gr8WindowIdentityMetadata *);
void gr8_window_identity_metadata_finalize (Gr8WindowIdentityMetadata *);
const char *gr8_window_identity_metadata_get (const Gr8WindowIdentityMetadata *, guint);
gboolean gr8_window_identity_metadata_set_title (const Gr8WindowIdentityMetadata *, const char *);
gboolean gr8_window_identity_metadata_set_wm_class (const Gr8WindowIdentityMetadata *, const char *, const char *);

static MetaWindowPrivate *meta_window_get_instance_private (MetaWindow *window) {
  return &window->priv;
}
static unsigned long meta_window_x11_get_xwindow (MetaWindow *window) {
  return window->stamp;
}
static const char *observe (MetaWindow *window, guint field) {
  if (!window->original)
    return gr8_window_identity_metadata_get (&window->priv.identity_metadata, field);
  switch (field) {
    case GR8_WINDOW_TITLE: return window->title;
    case GR8_WINDOW_CLASS: return window->res_class;
    default: return window->res_name;
  }
}
static void record_byte (MetaWindow *window, guint byte) {
  window->trace = (window->trace ^ byte) * G_GUINT64_CONSTANT (1099511628211);
}
static void record (MetaWindow *window, const char *value) {
  record_byte (window, value != NULL);
  if (value) {
    for (const guint8 *p = (const guint8 *) value; *p; p++)
      record_byte (window, *p);
  }
  record_byte (window, 0);
}
static void g_object_notify_by_pspec (MetaWindow *window, guint property) {
  record_byte (window, property);
  record (window, observe (window, GR8_WINDOW_TITLE));
  record (window, observe (window, GR8_WINDOW_CLASS));
  record (window, observe (window, GR8_WINDOW_INSTANCE));
  record (window, window->desc);
}
"#;

const DRIVER: &str = r#"
guint64 run_identity_metadata (gboolean original, int client_type, guint seed) {
  static const char *const values[] = { NULL, "", "editor", "instance", "\xff" };
  MetaWindow window = {
    .original = original,
    .client_type = client_type,
    .stamp = G_GUINT64_CONSTANT (0x10000003a),
    .trace = G_GUINT64_CONSTANT (14695981039346656037),
  };
  void (*title) (MetaWindow *, const char *) = original ? reference_title : meta_window_set_title;
  void (*class) (MetaWindow *, const char *, const char *) = original ? reference_class : meta_window_set_wm_class;
  if (original) {
    reference_desc (&window);
  } else {
    gr8_window_identity_metadata_init (&window.priv.identity_metadata);
    meta_window_update_desc (&window);
  }
  record (&window, window.desc);
  class (&window, "class", "instance");
  g_assert_null (observe (&window, GR8_WINDOW_INSTANCE));
  class (&window, "class", "instance");
  g_assert_cmpstr (observe (&window, GR8_WINDOW_INSTANCE), ==, "instance");
  for (guint step = 0; step < 32; step++) {
    seed = seed * 1664525u + 1013904223u;
    const char *first = values[(seed >> 9) % G_N_ELEMENTS (values)];
    const char *second = values[(seed >> 17) % G_N_ELEMENTS (values)];
    if (seed & 64) {
      title (&window, first);
    } else {
      class (&window, first, second);
    }
  }
  if (original) {
    g_free (window.title);
    g_free (window.res_class);
    g_free (window.res_name);
  } else {
    g_assert_true (meta_window_get_title (&window) == observe (&window, GR8_WINDOW_TITLE));
    g_assert_true (meta_window_get_wm_class (&window) == observe (&window, GR8_WINDOW_CLASS));
    g_assert_true (meta_window_get_wm_class_instance (&window) == observe (&window, GR8_WINDOW_INSTANCE));
    gr8_window_identity_metadata_finalize (&window.priv.identity_metadata);
  }
  g_free (window.desc);
  return window.trace;
}
"#;
