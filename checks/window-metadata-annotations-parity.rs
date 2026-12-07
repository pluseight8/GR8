// SPDX-License-Identifier: GPL-2.0-or-later

use std::ffi::{CString, c_char, c_uint, c_void};
use std::{fs, path::Path, process::Command};

const PIN: &str = "9134e3a58";

// SAFETY: Linux loader APIs with valid native handles and C strings.
unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: i32) -> *mut c_void;
    fn dlsym(library: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlclose(library: *mut c_void) -> i32;
}

fn archived(path: &str) -> String {
    let output = Command::new("git")
        .args(["show", &format!("{PIN}:{path}")])
        .output()
        .unwrap();
    assert!(output.status.success());
    String::from_utf8(output.stdout).unwrap()
}

fn block<'a>(source: &'a str, signature: &str) -> &'a str {
    let tail = &source[source.find(signature).expect("find metadata function")..];
    &tail[..tail.find("\n}\n").expect("find function end") + 3]
}

fn fixture() -> CString {
    let original = archived("src/core/window.c");
    let role = archived("src/x11/window-props.c");
    let port = fs::read_to_string("mutter/src/core/window.c").unwrap();
    let port_role = fs::read_to_string("mutter/src/x11/window-props.c").unwrap();
    let mut source = String::from(HEADER);
    for signature in [
        "static const char *\nwindow_annotation (",
        "void\nmeta_window_set_role (",
        "void\nmeta_window_set_mutter_hints (",
        "static void\nnotify_a11y_annotation (",
    ] {
        source.push_str(block(&port, signature));
    }
    for (signature, name) in [
        ("void\nmeta_window_set_tag (", "meta_window_set_tag"),
        ("const char *\nmeta_window_get_tag (", "meta_window_get_tag"),
        (
            "const char *\nmeta_window_get_role (",
            "meta_window_get_role",
        ),
        (
            "const char *\nmeta_window_get_mutter_hints (",
            "meta_window_get_mutter_hints",
        ),
        (
            "void\nmeta_window_set_a11y_properties (",
            "meta_window_set_a11y_properties",
        ),
        (
            "gboolean\nmeta_window_get_a11y_properties (",
            "meta_window_get_a11y_properties",
        ),
    ] {
        source.push_str(&block(&original, signature).replace(name, &format!("old_{name}")));
        source.push_str(block(&port, signature));
    }
    for (signature, name) in [
        (
            "static void\nreload_wm_window_role (",
            "reload_wm_window_role",
        ),
        ("static void\nreload_mutter_hints (", "reload_mutter_hints"),
    ] {
        source.push_str(&block(&role, signature).replace(name, &format!("old_{name}")));
        source.push_str(block(&port_role, signature));
    }
    source.push_str(DRIVER);

    let directory = Path::new("build/window-metadata-annotations-parity");
    fs::create_dir_all(directory).unwrap();
    let fixture = directory.join("fixture.c");
    let library = directory.join("fixture.so");
    fs::write(&fixture, source).unwrap();
    let pkg = Command::new("pkg-config")
        .args(["--cflags", "--libs", "gobject-2.0"])
        .output()
        .unwrap();
    assert!(pkg.status.success());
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
            .args(std::str::from_utf8(&pkg.stdout).unwrap().split_whitespace())
            .args(["-lm", "-o"])
            .arg(&library)
            .status()
            .unwrap()
            .success()
    );
    CString::new(library.as_os_str().as_encoded_bytes()).unwrap()
}

#[derive(Debug, Default, PartialEq, Eq)]
#[repr(C)]
struct Trace {
    hash: u64,
    notifications: c_uint,
}

fn main() {
    let path = fixture();
    // SAFETY: The fixture defines the runner with this exact C ABI.
    unsafe {
        let library = dlopen(path.as_ptr(), 2);
        assert!(!library.is_null());
        let symbol = dlsym(library, c"run_annotations".as_ptr());
        assert!(!symbol.is_null());
        let run: unsafe extern "C" fn(c_uint, c_uint, *mut Trace) =
            std::mem::transmute::<*mut c_void, _>(symbol);
        for seed in 0..1024 {
            let mut reference = Trace::default();
            let mut candidate = Trace::default();
            run(seed, 1, &mut reference);
            run(seed, 0, &mut candidate);
            assert_eq!(reference, candidate, "window annotations {seed:#x}");
        }
        assert_eq!(dlclose(library), 0);
    }
    println!("1024 role, hints, tag and accessibility metadata traces matched Mutter 51.1");
}

const HEADER: &str = r#"
#include <glib-object.h>
typedef struct { gpointer storage[5]; } Gr8WindowAnnotations;
typedef enum {
  GR8_ANNOTATION_ROLE, GR8_ANNOTATION_TAG,
  GR8_ANNOTATION_A11Y_BUS_NAME, GR8_ANNOTATION_A11Y_OBJECT_PATH, GR8_ANNOTATION_MUTTER_HINTS
} Gr8Annotation;
typedef struct { guint64 hash; guint notifications; } Trace;
typedef struct {
  Gr8WindowAnnotations annotations;
  char *role, *tag, *a11y_dbus_name, *a11y_object_path, *mutter_hints;
  gboolean original, reenter;
  Trace *trace;
} MetaWindow;
typedef MetaWindow MetaWindowPrivate;
typedef struct { int type; union { char *str; } v; } MetaPropValue;
enum { PROP_TAG, PROP_A11Y_DBUS_NAME, PROP_A11Y_OBJECT_PATH };
enum { META_PROP_VALUE_INVALID };
static const guint obj_props[] = { PROP_TAG, PROP_A11Y_DBUS_NAME, PROP_A11Y_OBJECT_PATH };

void gr8_window_annotations_init (Gr8WindowAnnotations *);
void gr8_window_annotations_retire (const Gr8WindowAnnotations *);
const char *gr8_window_annotations_get (const Gr8WindowAnnotations *, Gr8Annotation);
void gr8_window_annotations_set_role (const Gr8WindowAnnotations *, const char *);
gboolean gr8_window_annotations_set (const Gr8WindowAnnotations *, Gr8Annotation, const char *);
void gr8_window_annotations_set_a11y (const Gr8WindowAnnotations *, MetaWindow *,
                                      const char *, const char *,
                                      void (*) (MetaWindow *, Gr8Annotation));

static void record_notify (MetaWindow *window, guint property);
static void record_named_notify (MetaWindow *window, const char *name);
static void unpin_window (MetaWindow *window) { (void) window; }
G_DEFINE_AUTOPTR_CLEANUP_FUNC (MetaWindow, unpin_window)
#define meta_window_get_instance_private(window) (window)
#define META_IS_WINDOW(window) ((window) != NULL)
#undef G_OBJECT
#define G_OBJECT(window) (window)
#undef g_object_ref
#define g_object_ref(window) (window)
#define g_object_notify_by_pspec(window, property) record_notify (window, property)
#define g_object_notify(window, name) record_named_notify (window, name)
"#;

const DRIVER: &str = r#"
static void observe (Trace *trace, const char *value) {
  trace->hash = trace->hash * 33 + (value == NULL ? 1 : 2);
  if (value) {
    const unsigned char *cursor = (const unsigned char *) value;
    while (*cursor)
      trace->hash = trace->hash * 33 + *cursor++;
  }
}

static const char *get_hints (MetaWindow *window) {
  return window->original ? old_meta_window_get_mutter_hints (window) :
    meta_window_get_mutter_hints (window);
}

static void record_named_notify (MetaWindow *window, const char *name) {
  g_assert_cmpstr (name, ==, "mutter-hints");
  window->trace->notifications++;
  observe (window->trace, get_hints (window));
}

static void observe_accessibility (MetaWindow *window) {
  const char *bus_name = NULL;
  const char *object_path = NULL;
  gboolean ready = window->original ?
    old_meta_window_get_a11y_properties (window, &bus_name, &object_path) :
    meta_window_get_a11y_properties (window, &bus_name, &object_path);
  observe (window->trace, bus_name);
  observe (window->trace, object_path);
  window->trace->hash = window->trace->hash * 33 + ready;
}

static void record_notify (MetaWindow *window, guint property) {
  window->trace->notifications++;
  window->trace->hash = window->trace->hash * 33 + property;
  observe_accessibility (window);
  if (property == PROP_A11Y_DBUS_NAME && window->reenter) {
    window->reenter = FALSE;
    if (window->original)
      old_meta_window_set_a11y_properties (window, "nested.name", "/nested/path");
    else
      meta_window_set_a11y_properties (window, "nested.name", "/nested/path");
  }
}

void run_annotations (guint seed, gboolean original, Trace *trace) {
  const char *values[] = { NULL, "", "app.example", "/app/window", "\xff" };
  const char *hints[] = { NULL, "", "example-a=1:example-a=2:example-b=xx=yy",
                         " example-c=\xff::example-d=on " };
  MetaWindow window = { .trace = trace, .original = original };
  if (!original)
    gr8_window_annotations_init (&window.annotations);
  for (guint i = 0; i < 6; i++) {
    const char *role = values[(seed + i) % G_N_ELEMENTS (values)];
    const char *tag = values[(seed >> (i % 3)) % G_N_ELEMENTS (values)];
    const char *name = values[(seed ^ i) % G_N_ELEMENTS (values)];
    const char *path = values[(seed + 2 * i) % G_N_ELEMENTS (values)];
    MetaPropValue value = { .type = role != NULL, .v.str = (char *) role };
    const char *hint = hints[(seed + i) % G_N_ELEMENTS (hints)];
    MetaPropValue hint_value = { .type = hint != NULL, .v.str = (char *) hint };
    window.reenter = (seed & (1u << i)) != 0;
    if (original) {
      old_reload_wm_window_role (&window, &value, FALSE);
      old_reload_mutter_hints (&window, &hint_value, i == 0);
      old_reload_mutter_hints (&window, &hint_value, FALSE);
      old_meta_window_set_tag (&window, tag);
      old_meta_window_set_a11y_properties (&window, name, path);
      observe (trace, old_meta_window_get_role (&window));
      observe (trace, old_meta_window_get_tag (&window));
    } else {
      reload_wm_window_role (&window, &value, FALSE);
      reload_mutter_hints (&window, &hint_value, i == 0);
      reload_mutter_hints (&window, &hint_value, FALSE);
      meta_window_set_tag (&window, tag);
      meta_window_set_a11y_properties (&window, name, path);
      observe (trace, meta_window_get_role (&window));
      observe (trace, meta_window_get_tag (&window));
    }
    observe_accessibility (&window);
    g_assert_cmpstr (get_hints (&window), ==, hint);
    observe (trace, get_hints (&window));
  }
  if (original) {
    g_free (window.role);
    g_free (window.tag);
    g_free (window.a11y_dbus_name);
    g_free (window.a11y_object_path);
    g_free (window.mutter_hints);
  } else {
    gr8_window_annotations_retire (&window.annotations);
    g_assert_null (get_hints (&window));
  }
}
"#;
