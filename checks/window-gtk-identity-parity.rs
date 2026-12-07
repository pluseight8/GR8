// SPDX-License-Identifier: GPL-2.0-or-later

//! Compare owned GTK identity updates with the archived GObject setters.

#[path = "../mutter/src/core/window-gtk-identity.rs"]
mod window_gtk_identity;
#[path = "../mutter/src/core/window-metadata.rs"]
mod window_metadata;

use std::{
    ffi::{CString, c_char, c_int, c_uint, c_void},
    fs, mem,
    path::Path,
    process::Command,
};
use window_gtk_identity::{
    gr8_window_gtk_identity_clear, gr8_window_gtk_identity_get, gr8_window_gtk_identity_init,
    gr8_window_gtk_identity_replace, gr8_window_gtk_identity_update,
};

const CASES: usize = 128;
const STEPS: usize = 32;

#[derive(Clone, Copy, Debug)]
#[repr(C)]
struct Operation {
    field: c_int,
    values: [c_uint; 6],
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
struct Trace {
    count: c_uint,
    notifications: [c_uint; 6],
    current: [c_uint; 6],
}

// SAFETY: Linux loader APIs with a live local fixture. GLib provides the
// allocator used by the included Rust metadata owner.
#[link(name = "dl")]
#[link(name = "glib-2.0")]
unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(library: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlclose(library: *mut c_void) -> c_int;
}

fn archive(path: &str) -> String {
    let output = Command::new("git")
        .args(["show", &format!("9134e3a58:{path}")])
        .output()
        .expect("read pinned Mutter sources");
    assert!(output.status.success());
    String::from_utf8(output.stdout).unwrap()
}

fn excerpt(source: &str, from: &str, until: &str) -> String {
    let (_, after) = source.split_once(from).expect("archived start");
    let (body, _) = after.split_once(until).expect("archived end");
    format!("{from}{body}")
}

fn fixture() -> CString {
    let wayland = archive("src/core/window.c");
    let wayland = excerpt(
        &wayland,
        "void\nmeta_window_set_gtk_dbus_properties (",
        "\n\nstatic gboolean",
    );
    let x11 = excerpt(
        &archive("src/x11/window-props.c"),
        "#define RELOAD_STRING(",
        "\n#undef RELOAD_STRING",
    );
    let directory = Path::new("build/window-gtk-identity-parity");
    fs::create_dir_all(directory).unwrap();
    let source = directory.join("fixture.c");
    let library = directory.join("fixture.so");
    fs::write(&source, format!("{HEADER}{wayland}\n{x11}\n{DRIVER}")).unwrap();
    let flags = Command::new("pkg-config")
        .args(["--cflags", "--libs", "gobject-2.0"])
        .output()
        .unwrap();
    assert!(flags.status.success());
    assert!(
        Command::new(std::env::var_os("CC").unwrap_or_else(|| "cc".into()))
            .args(["-std=c17", "-shared", "-fPIC", "-Wl,-z,defs"])
            .arg(source)
            .args(
                std::str::from_utf8(&flags.stdout)
                    .unwrap()
                    .split_whitespace()
            )
            .arg("-o")
            .arg(&library)
            .status()
            .unwrap()
            .success()
    );
    CString::new(library.as_os_str().as_encoded_bytes()).unwrap()
}

fn main() {
    let path = fixture();
    let services = [
        gr8_window_gtk_identity_init as *const c_void,
        gr8_window_gtk_identity_get as *const c_void,
        gr8_window_gtk_identity_replace as *const c_void,
        gr8_window_gtk_identity_update as *const c_void,
        gr8_window_gtk_identity_clear as *const c_void,
    ];
    let mut random = 0x286a_a6e7_u32;
    let mut next = || {
        random ^= random << 13;
        random ^= random >> 17;
        random ^= random << 5;
        random
    };
    // SAFETY: The fixture defines this driver, which uses the pointer-sized
    // slots and calls the five Rust functions with their exact C ABIs.
    unsafe {
        let library = dlopen(path.as_ptr(), 2);
        assert!(!library.is_null());
        let symbol = dlsym(library, c"run_gtk_identity".as_ptr());
        assert!(!symbol.is_null());
        let run: unsafe extern "C" fn(
            c_int,
            *const *const c_void,
            *const Operation,
            c_uint,
            *mut Trace,
        ) = mem::transmute(symbol);
        for case in 0..CASES {
            let mut operations = std::array::from_fn::<_, STEPS, _>(|_| Operation {
                field: (next() % 10) as c_int - 4,
                values: std::array::from_fn(|_| next() % 6),
            });
            for step in (1..STEPS).step_by(4) {
                operations[step] = operations[step - 1];
            }
            let mut original = [Trace::default(); STEPS];
            let mut port = [Trace::default(); STEPS];
            for (candidate, trace) in [(0, &mut original), (1, &mut port)] {
                run(
                    candidate,
                    services.as_ptr(),
                    operations.as_ptr(),
                    STEPS as c_uint,
                    trace.as_mut_ptr(),
                );
            }
            assert_eq!(port, original, "GTK identity sequence {case}");
        }
        assert_eq!(dlclose(library), 0);
    }
    println!("{CASES} sequences of {STEPS} GTK identity updates matched Mutter 51.1");
}

const HEADER: &str = r#"
#include <glib-object.h>
typedef struct { int field; guint values[6]; } Operation;
typedef struct { guint count, notifications[6], current[6]; } Trace;
typedef struct {
  GObject parent;
  union {
    gpointer storage[6];
    struct {
      char *gtk_application_id, *gtk_unique_bus_name, *gtk_app_menu_object_path;
      char *gtk_menubar_object_path, *gtk_application_object_path, *gtk_window_object_path;
    };
  };
  gboolean port;
  Trace *trace;
} MetaWindow;
typedef GObjectClass MetaWindowClass;
G_DEFINE_TYPE (MetaWindow, probe_window, G_TYPE_OBJECT)
typedef struct { int type; union { const char *str; } v; } MetaPropValue;
enum { META_PROP_VALUE_INVALID, META_PROP_VALUE_UTF8 };
enum {
  PROP_0, PROP_GTK_APPLICATION_ID, PROP_GTK_UNIQUE_BUS_NAME, PROP_GTK_APPLICATION_OBJECT_PATH,
  PROP_GTK_WINDOW_OBJECT_PATH, PROP_GTK_APP_MENU_OBJECT_PATH, PROP_GTK_MENUBAR_OBJECT_PATH
};
static const guint properties[6] = {
  PROP_GTK_APPLICATION_ID, PROP_GTK_UNIQUE_BUS_NAME, PROP_GTK_APP_MENU_OBJECT_PATH,
  PROP_GTK_MENUBAR_OBJECT_PATH, PROP_GTK_APPLICATION_OBJECT_PATH, PROP_GTK_WINDOW_OBJECT_PATH
};
static const char *names[6] = {
  "gtk-application-id", "gtk-unique-bus-name", "gtk-app-menu-object-path",
  "gtk-menubar-object-path", "gtk-application-object-path", "gtk-window-object-path"
};
static const char *tokens[] = { NULL, "", "org.gr8.App", "/org/gr8/App", ":1.55", "/org/gr8/App/Window" };
static GParamSpec *obj_props[7];
static void (*rust_init) (void *);
static const char *(*rust_get) (const void *, guint);
static void (*rust_replace) (const void *, guint, const char *);
static void (*rust_update) (const void *, const char *const *, MetaWindow *, void (*notify) (MetaWindow *, guint));
static void (*rust_clear) (const void *);

static const char *peek (MetaWindow *window, guint field) {
  return window->port ? rust_get (window->storage, field) : window->storage[field];
}
static void probe_window_get_property (GObject *object, guint prop, GValue *value, GParamSpec *spec) {
  for (guint field = 0; field < G_N_ELEMENTS (properties); ++field) {
    if (properties[field] == prop) {
      g_value_set_string (value, peek ((MetaWindow *) object, field));
      return;
    }
  }
  G_OBJECT_WARN_INVALID_PROPERTY_ID (object, prop, spec);
}
static void probe_window_finalize (GObject *object) {
  MetaWindow *window = (MetaWindow *) object;
  if (window->port) {
    rust_clear (window->storage);
    for (guint field = 0; field < G_N_ELEMENTS (properties); ++field)
      g_assert_null (peek (window, field));
  } else {
    for (guint field = 0; field < G_N_ELEMENTS (properties); ++field)
      g_free (window->storage[field]);
  }
  G_OBJECT_CLASS (probe_window_parent_class)->finalize (object);
}
static void probe_window_class_init (MetaWindowClass *klass) {
  klass->get_property = probe_window_get_property;
  klass->finalize = probe_window_finalize;
  for (guint field = 0; field < G_N_ELEMENTS (properties); ++field) {
    guint prop = properties[field];
    obj_props[prop] = g_param_spec_string (names[field], NULL, NULL, NULL, G_PARAM_READABLE);
    g_object_class_install_property (klass, prop, obj_props[prop]);
  }
}
static void probe_window_init (MetaWindow *window) { (void) window; }
static void notified (MetaWindow *window, GParamSpec *spec, gpointer unused) {
  (void) unused;
  for (guint field = 0; field < G_N_ELEMENTS (properties); ++field) {
    if (obj_props[properties[field]] == spec) {
      Trace *trace = window->trace;
      char *copy = NULL;
      g_object_get (window, names[field], &copy, NULL);
      g_assert_cmpstr (copy, ==, peek (window, field));
      g_free (copy);
      g_assert_cmpuint (trace->count, <, G_N_ELEMENTS (trace->notifications));
      trace->notifications[trace->count++] = field;
      return;
    }
  }
  g_assert_not_reached ();
}
static void enqueue (MetaWindow *window, guint field) {
  g_object_notify_by_pspec (G_OBJECT (window), obj_props[properties[field]]);
}
"#;

const DRIVER: &str = r#"
void run_gtk_identity (int port, const void *const *services, const Operation *operations,
                       guint length, Trace *trace)
{
  static void (*reload[6]) (MetaWindow *, MetaPropValue *, gboolean) = {
    reload_gtk_application_id, reload_gtk_unique_bus_name, reload_gtk_app_menu_object_path,
    reload_gtk_menubar_object_path, reload_gtk_application_object_path, reload_gtk_window_object_path
  };
  rust_init = (void (*)(void *)) services[0];
  rust_get = (const char *(*)(const void *, guint)) services[1];
  rust_replace = (void (*)(const void *, guint, const char *)) services[2];
  rust_update = (void (*)(const void *, const char *const *, MetaWindow *, void (*)(MetaWindow *, guint))) services[3];
  rust_clear = (void (*)(const void *)) services[4];
  MetaWindow *window = g_object_new (probe_window_get_type (), NULL);
  window->port = port;
  if (port)
    rust_init (window->storage);
  g_signal_connect (window, "notify", G_CALLBACK (notified), NULL);
  for (guint step = 0; step < length; ++step) {
    window->trace = &trace[step];
    const Operation *operation = &operations[step];
    const char *inputs[6];
    for (guint field = 0; field < G_N_ELEMENTS (inputs); ++field)
      inputs[field] = tokens[operation->values[field]];
    if (operation->field < 0) {
      if (port) {
        g_object_freeze_notify (G_OBJECT (window));
        rust_update (window->storage, inputs, window, enqueue);
        g_object_thaw_notify (G_OBJECT (window));
      } else {
        meta_window_set_gtk_dbus_properties (window, inputs[0], inputs[1], inputs[2],
                                             inputs[3], inputs[4], inputs[5]);
      }
    } else {
      guint field = operation->field;
      MetaPropValue input = { inputs[field] ? META_PROP_VALUE_UTF8 : META_PROP_VALUE_INVALID,
                              { .str = inputs[field] } };
      if (port) {
        rust_replace (window->storage, field, inputs[field]);
        g_object_notify (G_OBJECT (window), names[field]);
      } else {
        reload[field] (window, &input, FALSE);
      }
    }
    for (guint field = 0; field < G_N_ELEMENTS (inputs); ++field) {
      const char *value = peek (window, field);
      for (guint index = 0; index < G_N_ELEMENTS (tokens); ++index) {
        if (g_strcmp0 (value, tokens[index]) == 0) {
          window->trace->current[field] = index;
          break;
        }
      }
    }
  }
  g_object_unref (window);
}
"#;
