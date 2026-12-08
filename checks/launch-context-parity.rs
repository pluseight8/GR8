// SPDX-License-Identifier: GPL-2.0-or-later

//! Compare the archived launch vfuncs with the linked Rust dispatch.

use std::{
    ffi::{CString, c_char, c_int, c_void},
    fs,
    path::Path,
    process::Command,
};

const PIN: &str = "9134e3a5869ce232bf95b77519005865747ba603";

unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlclose(handle: *mut c_void) -> c_int;
}

fn build_fixture() -> CString {
    let output = Command::new("git")
        .args(["show", &format!("{PIN}:src/core/meta-launch-context.c")])
        .output()
        .expect("read pinned launch context");
    assert!(output.status.success());
    let source = String::from_utf8(output.stdout).expect("UTF-8 source");
    let vfuncs = source
        .split_once("\nstatic gchar *\nmeta_launch_context_get_startup_notify_id (")
        .unwrap()
        .1
        .split_once("\nstatic void\nmeta_launch_context_class_init")
        .unwrap()
        .0;
    let directory = Path::new("build/launch-context-parity");
    fs::create_dir_all(directory).unwrap();
    let fixture = directory.join("fixture.c");
    let library = directory.join("fixture.so");
    fs::write(
        &fixture,
        format!(
            "{NATIVE}\n#define g_object_new create_from_properties\n\
             static gchar *\nmeta_launch_context_get_startup_notify_id ({vfuncs}\n\
             #undef g_object_new\n{DRIVER}"
        ),
    )
    .unwrap();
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
                "-Wl,-z,defs",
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
    // SAFETY: The produced library is kept open until the test completes.
    let library = unsafe { dlopen(path.as_ptr(), 2) };
    assert!(!library.is_null());
    // SAFETY: The library exposes this symbol and the name is NUL-terminated.
    let symbol = unsafe { dlsym(library, c"run_launch_cases".as_ptr()) };
    assert!(!symbol.is_null());
    // SAFETY: The driver defines this exact function signature.
    let run: unsafe extern "C" fn() = unsafe { std::mem::transmute(symbol) };
    // SAFETY: The driver takes no arguments and retains its fixtures for each call.
    unsafe { run() };
    // SAFETY: No stored code or data from the library is used after closure.
    assert_eq!(unsafe { dlclose(library) }, 0);
    println!("768 launch dispatch and failure traces matched Mutter 51.1");
    println!("Rust retained the failed sequence across nested removal and retired the workspace");
}

const NATIVE: &str = r#"
#include <glib-object.h>
#include <stdarg.h>
#include <stdint.h>

typedef GObject MetaWorkspace;
typedef GObject GAppInfo;
typedef GObject MetaStartupNotification;
typedef GObject MetaStartupSequence;
typedef struct { GObject parent; gpointer x11_display; } MetaDisplay;
typedef GObjectClass MetaDisplayClass;
G_DEFINE_TYPE (MetaDisplay, test_display, G_TYPE_OBJECT)
static void test_display_class_init (MetaDisplayClass *klass) {}
static void test_display_init (MetaDisplay *display) {}

typedef struct {
  MetaDisplay *display;
  MetaWorkspace *workspace;
  uint32_t timestamp;
  gpointer state[2];
} MetaLaunchContext;
typedef MetaLaunchContext GAppLaunchContext;

enum { WORKSPACE = 1, X11, NEW_ID, DESKTOP, APP_ID, NOTIFICATION, APP_NAME, CREATE, ADD,
       LOOKUP, COMPLETE, REMOVE, REENTER };
enum { HAS_X11 = 1, LEGACY_ID = 2, DESKTOP_INFO = 4, HAS_WORKSPACE = 8,
       UPDATE_TIMESTAMP = 16, HAS_INFO = 32, NO_XWAYLAND = 64 };
typedef struct { int kind; int64_t value; } Event;
typedef struct { Event events[24]; guint len; } Trace;
static Trace *trace;
static MetaLaunchContext *current;
static MetaStartupNotification *notification;
static MetaStartupSequence *sequence;
static guint flags;
static gboolean rust_mode;
static gboolean reenter;
static gboolean registered;
static gpointer weak_sequence;

static void emit (int kind, int64_t value) {
  g_assert_cmpuint (trace->len, <, G_N_ELEMENTS (trace->events));
  trace->events[trace->len++] = (Event) {kind, value};
}

typedef struct {
  int (*workspace_index) (MetaWorkspace *);
  char *(*try_x11) (MetaDisplay *, GAppInfo *, uint32_t, int);
  char *(*new_id) (void);
  const char *(*application_id) (GAppInfo *);
  MetaStartupNotification *(*notification) (MetaDisplay *);
  MetaStartupSequence *(*create_sequence) (MetaDisplay *, GAppInfo *, const char *, const char *, uint32_t, int);
  void (*add_sequence) (MetaStartupNotification *, MetaStartupSequence *);
  MetaStartupSequence *(*lookup_sequence) (MetaStartupNotification *, const char *);
  void (*complete_sequence) (MetaStartupSequence *);
  void (*remove_sequence) (MetaStartupNotification *, MetaStartupSequence *);
} Services;

extern void gr8_launch_context_init (gpointer);
extern void gr8_launch_context_finalize (gpointer);
extern MetaWorkspace *gr8_launch_context_get_workspace (gconstpointer);
extern void gr8_launch_context_set_workspace (gpointer, MetaWorkspace *);
extern uint32_t gr8_launch_context_get_timestamp (gconstpointer);
extern void gr8_launch_context_set_timestamp (gpointer, uint32_t);
extern char *gr8_launch_context_startup_id (gconstpointer, MetaDisplay *, GAppInfo *, const Services *);
extern void gr8_launch_context_failed (MetaDisplay *, const char *, const Services *);

#define META_LAUNCH_CONTEXT(context) (context)
#define META_TYPE_STARTUP_SEQUENCE (1)
#define HAVE_XWAYLAND 1
#define G_DESKTOP_APP_INFO(info) (info)
#define G_IS_DESKTOP_APP_INFO(info) is_desktop(info)
#define g_uuid_string_random new_id

static int meta_workspace_index (MetaWorkspace *workspace) {
  emit (WORKSPACE, 5);
  return 5;
}

static char *meta_x11_startup_notification_launch (gpointer x11, GAppInfo *info, uint32_t time, int ws) {
  g_assert_nonnull (x11);
  emit (X11, (int64_t) time * 8 + ws);
  if (flags & UPDATE_TIMESTAMP) {
    if (rust_mode)
      gr8_launch_context_set_timestamp (current->state, 79);
    else
      current->timestamp = 79;
  }
  return flags & LEGACY_ID ? g_strdup ("x11") : NULL;
}

static char *try_x11 (MetaDisplay *display, GAppInfo *info, uint32_t time, int ws) {
  if (!display->x11_display)
    return NULL;
  return meta_x11_startup_notification_launch (display->x11_display, info, time, ws);
}

static char *new_id (void) {
  emit (NEW_ID, 0);
  return g_strdup ("uuid");
}

static gboolean is_desktop (GAppInfo *info) {
  emit (DESKTOP, info != NULL && (flags & DESKTOP_INFO));
  return info && (flags & DESKTOP_INFO);
}

static const char *g_desktop_app_info_get_filename (GAppInfo *info) {
  emit (APP_ID, 0);
  return "org.gr8.Fixture.desktop";
}

static const char *application_id (GAppInfo *info) {
  return is_desktop (info) ? g_desktop_app_info_get_filename (info) : NULL;
}

static const char *g_app_info_get_name (GAppInfo *info) {
  emit (APP_NAME, 0);
  return "Fixture";
}

static MetaStartupNotification *meta_display_get_startup_notification (MetaDisplay *display) {
  g_assert_true (display == current->display);
  emit (NOTIFICATION, 0);
  return notification;
}

static MetaStartupSequence *create_from_values (MetaDisplay *display, const char *id,
                                                const char *app, const char *name,
                                                int ws, uint64_t time) {
  g_assert_true (display == current->display);
  g_assert_cmpstr (id, ==, "uuid");
  gboolean is_desktop_info = (flags & HAS_INFO) && (flags & DESKTOP_INFO);
  g_assert_cmpstr (app, ==, is_desktop_info ? "org.gr8.Fixture.desktop" : NULL);
  g_assert_cmpstr (name, ==, flags & HAS_INFO ? "Fixture" : NULL);
  g_assert_null (sequence);
  sequence = g_object_new (G_TYPE_OBJECT, NULL);
  weak_sequence = sequence;
  g_object_add_weak_pointer (sequence, &weak_sequence);
  emit (CREATE, (int64_t) time * 8 + ws);
  return sequence;
}

static MetaStartupSequence *create_sequence (MetaDisplay *display, GAppInfo *info, const char *id,
                                             const char *app, uint32_t time, int ws) {
  return create_from_values (display, id, app, info ? g_app_info_get_name (info) : NULL, ws, time);
}

static MetaStartupSequence *create_from_properties (int object_type, ...) {
  va_list args;
  g_assert_cmpint (object_type, ==, META_TYPE_STARTUP_SEQUENCE);
  va_start (args, object_type);
  g_assert_cmpstr (va_arg (args, const char *), ==, "display");
  MetaDisplay *display = va_arg (args, MetaDisplay *);
  g_assert_cmpstr (va_arg (args, const char *), ==, "id");
  const char *id = va_arg (args, const char *);
  g_assert_cmpstr (va_arg (args, const char *), ==, "application-id");
  const char *app = va_arg (args, const char *);
  g_assert_cmpstr (va_arg (args, const char *), ==, "name");
  const char *name = va_arg (args, const char *);
  g_assert_cmpstr (va_arg (args, const char *), ==, "workspace");
  int ws = va_arg (args, int);
  g_assert_cmpstr (va_arg (args, const char *), ==, "timestamp");
  uint64_t time = va_arg (args, uint64_t);
  va_end (args);
  return create_from_values (display, id, app, name, ws, time);
}

static void meta_startup_notification_add_sequence (MetaStartupNotification *sn, MetaStartupSequence *seq) {
  g_assert_true (sn == notification && seq == sequence);
  emit (ADD, 0);
  g_object_ref (seq);
  registered = TRUE;
}

static MetaStartupSequence *meta_startup_notification_lookup_sequence (MetaStartupNotification *sn, const char *id) {
  g_assert_true (sn == notification);
  emit (LOOKUP, 0);
  return registered && g_str_equal (id, "uuid") ? sequence : NULL;
}

static void meta_startup_notification_remove_sequence (MetaStartupNotification *sn, MetaStartupSequence *seq) {
  g_assert_true (sn == notification && seq == weak_sequence);
  if (!registered)
    return;
  emit (REMOVE, 0);
  registered = FALSE;
  g_object_unref (seq);
}

static void meta_startup_sequence_complete (MetaStartupSequence *seq) {
  g_assert_true (seq == sequence);
  emit (COMPLETE, 0);
  if (reenter) {
    emit (REENTER, 0);
    meta_startup_notification_remove_sequence (notification, seq);
  }
}
"#;

const DRIVER: &str = r#"
static const Services services = {
  meta_workspace_index, try_x11, new_id, application_id, meta_display_get_startup_notification,
  create_sequence, meta_startup_notification_add_sequence, meta_startup_notification_lookup_sequence,
  meta_startup_sequence_complete, meta_startup_notification_remove_sequence,
};

static Trace invoke (guint options, uint32_t timestamp, gboolean rust, gboolean nested) {
  Trace result = {0};
  MetaLaunchContext context = {0};
  g_autoptr (GObject) workspace = options & HAS_WORKSPACE ? g_object_new (G_TYPE_OBJECT, NULL) : NULL;
  g_autoptr (GObject) app = options & HAS_INFO ? g_object_new (G_TYPE_OBJECT, NULL) : NULL;
  g_autoptr (GObject) display = g_object_new (test_display_get_type (), NULL);
  context.display = (MetaDisplay *) display;
  context.display->x11_display = options & HAS_X11 ? display : NULL;
  context.timestamp = timestamp;
  context.workspace = workspace;
  trace = &result;
  flags = options;
  rust_mode = rust;
  reenter = nested;
  registered = FALSE;
  sequence = NULL;
  weak_sequence = NULL;
  notification = g_object_new (G_TYPE_OBJECT, NULL);
  current = &context;

  Services chosen = services;
  if (options & NO_XWAYLAND) {
    chosen.try_x11 = NULL;
    context.display->x11_display = NULL;
  }
  g_autofree char *id = NULL;
  if (rust) {
    gr8_launch_context_init (context.state);
    g_assert_null (gr8_launch_context_get_workspace (context.state));
    g_assert_cmpuint (gr8_launch_context_get_timestamp (context.state), ==, 0);
    if (workspace) {
      gr8_launch_context_set_workspace (context.state, workspace);
      gr8_launch_context_set_workspace (context.state, workspace);
    }
    g_assert_true (gr8_launch_context_get_workspace (context.state) == workspace);
    gr8_launch_context_set_timestamp (context.state, timestamp);
    id = gr8_launch_context_startup_id (context.state, context.display, app, &chosen);
    gr8_launch_context_failed (context.display, "unknown", &chosen);
    gr8_launch_context_failed (context.display, id, &chosen);
    g_assert_null (weak_sequence);
    gpointer weak_workspace = workspace;
    if (workspace)
      g_object_add_weak_pointer (workspace, &weak_workspace);
    g_clear_object (&workspace);
    gr8_launch_context_finalize (context.state);
    g_assert_null (weak_workspace);
  } else {
    id = meta_launch_context_get_startup_notify_id (&context, app, NULL);
    meta_launch_context_launch_failed (&context, "unknown");
    meta_launch_context_launch_failed (&context, id);
    g_assert_null (weak_sequence);
  }

  g_assert_cmpstr (id, ==, context.display->x11_display && (options & LEGACY_ID) ? "x11" : "uuid");
  g_clear_object (&notification);
  return result;
}

void run_launch_cases (void) {
  const uint32_t times[] = {0, 1, 0x7fffffffu, 0x80000000u, UINT32_MAX-1, UINT32_MAX};
  for (guint options = 0; options < 128; options++) {
    for (guint t = 0; t < G_N_ELEMENTS (times); t++) {
      Trace original = invoke (options, times[t], FALSE, FALSE);
      Trace port = invoke (options, times[t], TRUE, FALSE);
      g_assert_cmpuint (original.len, ==, port.len);
      for (guint i = 0; i < original.len; i++) {
        g_assert_cmpint (original.events[i].kind, ==, port.events[i].kind);
        g_assert_cmpint (original.events[i].value, ==, port.events[i].value);
      }
    }
  }
  Trace nested = invoke (HAS_WORKSPACE, UINT32_MAX, TRUE, TRUE);
  g_assert_cmpint (nested.events[nested.len - 2].kind, ==, REENTER);
  g_assert_cmpint (nested.events[nested.len - 1].kind, ==, REMOVE);
}
"#;
