// SPDX-License-Identifier: GPL-2.0-or-later

use std::ffi::{CStr, CString, c_char, c_int, c_uint, c_void};
use std::{fs, path::Path, process::Command};

const REFERENCE: &str = "9134e3a58:src/core/window.c";

// SAFETY: Linux dynamic library operations use valid loader handles and strings.
unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(library: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlclose(library: *mut c_void) -> c_int;
}

fn fixture() -> CString {
    let output = Command::new("git")
        .args(["show", REFERENCE])
        .output()
        .unwrap();
    assert!(output.status.success());
    let archive = String::from_utf8(output.stdout).unwrap();
    let start = archive
        .find("\nvoid\nmeta_window_add_external_constraint (")
        .unwrap();
    let end = archive[start..]
        .find("\nvoid\nmeta_window_set_a11y_properties (")
        .unwrap();
    let reference = archive[start..start + end]
        .replace("meta_window_add_external_constraint", "old_add")
        .replace("meta_window_remove_external_constraint", "old_remove")
        .replace("meta_window_apply_external_constraints", "old_apply");
    let directory = Path::new("build/window-external-constraints-parity");
    fs::create_dir_all(directory).unwrap();
    let source = directory.join("fixture.c");
    let library = directory.join("fixture.so");
    fs::write(&source, format!("{HEADER}{reference}{DRIVER}")).unwrap();
    let pkg_config = Command::new("pkg-config")
        .args(["--cflags", "--libs", "gobject-2.0"])
        .output()
        .unwrap();
    assert!(pkg_config.status.success());
    let flags = std::str::from_utf8(&pkg_config.stdout).unwrap();
    let placement = std::env::var_os("GR8_PLACEMENT_OBJECT")
        .unwrap_or_else(|| "build/mutter/src/gr8-placement.o".into());
    assert!(
        Command::new(std::env::var_os("CC").unwrap_or_else(|| "cc".into()))
            .args([
                "-std=c17",
                "-Wall",
                "-Wextra",
                "-Werror",
                "-fPIC",
                "-shared",
                "-Wl,-z,defs"
            ])
            .arg(source)
            .arg(placement)
            .args(flags.split_whitespace())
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
    order: u64,
    count: c_uint,
    x: c_int,
    result: c_int,
}

fn main() {
    let path = fixture();
    // SAFETY: The fixture defines both symbols with the corresponding C ABI.
    unsafe {
        let library = dlopen(path.as_ptr(), 2);
        assert!(!library.is_null());
        let symbol = |name: &CStr| {
            let address = dlsym(library, name.as_ptr());
            assert!(!address.is_null(), "missing {name:?}");
            address
        };
        type Probe = unsafe extern "C" fn(c_uint, *mut Trace, *mut Trace);
        let compare: Probe = std::mem::transmute(symbol(c"compare_registration"));
        let check_stopping: unsafe extern "C" fn() = std::mem::transmute(symbol(c"check_stopping"));
        for seed in 0..1024 {
            let mut reference = Trace::default();
            let mut candidate = Trace::default();
            compare(seed, &mut reference, &mut candidate);
            assert_eq!(reference, candidate, "external constraints {seed:#x}");
        }
        check_stopping();
        assert_eq!(dlclose(library), 0);
    }
    println!("1024 external constraint registrations and constraint orders matched Mutter 51.1");
    println!("A superseding operation and a workspace switch stopped further callbacks");
}

const HEADER: &str = r#"
#include <glib-object.h>
typedef struct { int x; } MtkRectangle;
typedef int MetaGravity;
typedef guint MetaExternalConstraintFlags;
typedef GObject MetaExternalConstraint;
typedef struct {
  MtkRectangle *new_rect;
  MetaExternalConstraintFlags flags;
  MetaGravity resize_gravity;
} MetaExternalConstraintInfo;
typedef struct { GHashTable *external_constraints; } MetaWindowPrivate;
typedef struct {
  MetaWindowPrivate native;
  gpointer owner;
  guint64 order;
  guint count;
  guint stop;
  gboolean current;
  GObject *active, *replacement;
} MetaWindow;
typedef struct { guint64 order; guint count; int x, result; } Trace;
#define META_IS_WINDOW(window) ((window) != NULL)
#define META_IS_EXTERNAL_CONSTRAINT(constraint) G_IS_OBJECT (constraint)
#define META_EXTERNAL_CONSTRAINT(constraint) ((MetaExternalConstraint *) (constraint))
#define meta_window_get_instance_private(window) (&(window)->native)

void gr8_external_constraints_init (gpointer *owner);
void gr8_external_constraints_retire (gpointer *owner);
gboolean gr8_external_constraints_add (gpointer *owner, MetaExternalConstraint *constraint);
void gr8_external_constraints_remove (gpointer *owner, MetaExternalConstraint *constraint);
gboolean gr8_external_constraints_apply (gpointer *owner, gconstpointer context,
                                        gconstpointer operation,
                                        gboolean (* current) (gconstpointer),
                                        gpointer (* workspace) (gconstpointer),
                                        gboolean (* constrain) (gconstpointer, MetaExternalConstraint *));

static gboolean meta_external_constraint_constrain (MetaExternalConstraint *constraint,
                                                     MetaWindow *window,
                                                     MetaExternalConstraintInfo *info) {
  guint id = GPOINTER_TO_UINT (g_object_get_data (constraint, "id"));
  window->count++;
  window->order = window->order * 8 + id;
  info->new_rect->x += (int) (id * info->flags) + info->resize_gravity;
  if (window->stop == 1)
    window->current = FALSE;
  if (window->stop == 2)
    window->active = window->replacement;
  return id & 1;
}
"#;

const DRIVER: &str = r#"
typedef struct { MetaWindow *window; MtkRectangle *rectangle; } Context;

static gboolean operation_current (gconstpointer data) {
  const MetaWindow *window = data;
  return window->current;
}

static gpointer active_workspace (gconstpointer data) {
  const Context *context = data;
  return context->window->active;
}

static gboolean apply_constraint (gconstpointer data, MetaExternalConstraint *constraint) {
  const Context *context = data;
  MetaExternalConstraintInfo info = {
    .new_rect = context->rectangle,
    .flags = 3,
    .resize_gravity = 2,
  };
  return meta_external_constraint_constrain (constraint, context->window, &info);
}

static Trace run (gboolean original, guint seed, guint stop, GObject **objects) {
  MetaWindow window = { .current = TRUE, .stop = stop };
  MtkRectangle rectangle = { .x = -17 };
  Context context = { &window, &rectangle };
  if (original)
    window.native.external_constraints = g_hash_table_new_full (NULL, NULL, g_object_unref, NULL);
  else
    gr8_external_constraints_init (&window.owner);

  for (guint i = 0; i < 6; i++) {
    guint index = (i + (seed >> 6)) % 6;
    if (!(seed & (1u << index)))
      continue;
    if (original)
      old_add (&window, objects[index]);
    else {
      g_assert_true (gr8_external_constraints_add (&window.owner, objects[index]));
      g_assert_false (gr8_external_constraints_add (&window.owner, objects[index]));
    }
  }
  if (stop) {
    window.active = objects[0];
    window.replacement = objects[1];
  } else if (seed & 64) {
    GObject *removed = objects[(seed >> 7) % 6];
    if (original)
      old_remove (&window, removed);
    else
      gr8_external_constraints_remove (&window.owner, removed);
  }

  gboolean satisfied;
  if (original) {
    satisfied = old_apply (&window, 2, &rectangle, 3);
    g_hash_table_destroy (window.native.external_constraints);
  } else {
    satisfied = gr8_external_constraints_apply (&window.owner, &context, &window,
                                                 operation_current, active_workspace,
                                                 apply_constraint);
    gr8_external_constraints_retire (&window.owner);
  }
  return (Trace) { window.order, window.count, rectangle.x, satisfied };
}

static void init_objects (GObject **objects) {
  for (guint i = 0; i < 6; i++) {
    objects[i] = g_object_new (G_TYPE_OBJECT, NULL);
    g_object_set_data (objects[i], "id", GUINT_TO_POINTER (i + 1));
  }
}

void compare_registration (guint seed, Trace *reference, Trace *candidate) {
  GObject *objects[6];
  init_objects (objects);
  *reference = run (TRUE, seed, 0, objects);
  *candidate = run (FALSE, seed, 0, objects);
  for (guint i = 0; i < 6; i++)
    g_object_unref (objects[i]);
}

void check_stopping (void) {
  GObject *objects[6];
  init_objects (objects);
  for (guint reason = 1; reason <= 2; reason++) {
    Trace trace = run (FALSE, 63, reason, objects);
    g_assert_cmpuint (trace.count, ==, 1);
  }
  for (guint i = 0; i < 6; i++)
    g_object_unref (objects[i]);
}
"#;
