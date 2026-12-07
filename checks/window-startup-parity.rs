// SPDX-License-Identifier: GPL-2.0-or-later

//! Compare startup ID fallback and metadata assignment with Mutter 51.1.

use std::ffi::{CString, c_char, c_int, c_uint, c_void};
use std::{fs, path::Path, process::Command};

const REFERENCE: &str = "9134e3a58";

// SAFETY: Linux dynamic loader functions.
#[link(name = "dl")]
unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlclose(handle: *mut c_void) -> c_int;
}

fn archived(path: &str) -> String {
    let output = Command::new("git")
        .args(["show", &format!("{REFERENCE}:{path}")])
        .output()
        .expect("read archived Mutter");
    assert!(output.status.success());
    String::from_utf8(output.stdout).expect("reference UTF-8 source")
}

fn section<'a>(content: &'a str, begin: &str, end: &str) -> &'a str {
    let tail = &content[content.find(begin).expect("start of startup block")..];
    &tail[..tail.find(end).expect("end of startup block")]
}

fn fixture() -> CString {
    let original_window = archived("src/core/window.c");
    let original_display = archived("src/core/display.c");
    let getter = "\nconst char*\nmeta_window_get_startup_id (";
    let reference_getter = section(&original_window, getter, "\n}\n")
        .replace("meta_window_get_startup_id", "reference_startup_id");
    let reference_apply = section(
        &original_display,
        "\ngboolean\nmeta_display_apply_startup_properties (",
        "\nstatic gboolean\nset_work_area_later_func (",
    )
    .replace("meta_window_get_startup_id", "reference_startup_id")
    .replace("meta_display_apply_startup_properties", "reference_apply");

    let window = fs::read_to_string("mutter/src/core/window.c").expect("GR8 window adapters");
    let display = fs::read_to_string("mutter/src/core/display.c").expect("GR8 display adapter");
    let port_getter = section(
        &window,
        "\nconst char *\nmeta_window_get_stored_startup_id (",
        "\nG_STATIC_ASSERT (sizeof (GSList)",
    );
    let adapter = section(
        &display,
        "\ntypedef enum\n{\n  GR8_STARTUP_CAPTURE_ID,",
        "\n/* Apply startup properties",
    );

    let directory = Path::new("build/window-startup-parity");
    fs::create_dir_all(directory).expect("create fixture directory");
    let source = directory.join("fixture.c");
    let library = directory.join("fixture.so");
    let fixture = [
        HEADER,
        &reference_getter,
        "\n}\n",
        &reference_apply,
        port_getter,
        adapter,
        DRIVER,
    ]
    .concat();
    fs::write(&source, fixture).expect("write fixture");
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
        .expect("compile startup fixture");
    assert!(status.success());
    CString::new(library.as_os_str().as_encoded_bytes()).expect("fixture pathname")
}

fn main() {
    let path = fixture();
    // SAFETY: The shared library remains loaded while calling its exact FFI entry.
    unsafe {
        let library = dlopen(path.as_ptr(), 2);
        assert!(!library.is_null());
        let symbol = dlsym(library, c"run_startup_fixture".as_ptr());
        assert!(!symbol.is_null());
        type Probe = unsafe extern "C" fn(c_int, c_uint) -> u64;
        let run = std::mem::transmute::<*mut c_void, Probe>(symbol);
        for flags in 0..4096 {
            assert_eq!(run(1, flags), run(0, flags), "startup flags {flags:#x}");
        }
        assert_eq!(dlclose(library), 0);
    }
    println!("4096 explicit, group and legacy startup property traces matched Mutter 51.1");
}

const HEADER: &str = r#"
#include <glib.h>
#include <stdarg.h>
#include <string.h>
#define HAVE_XWAYLAND 1
#define META_WINDOW_CLIENT_TYPE_X11 1
#define GR8_WINDOW_STARTUP_ID 3
#define g_object_ref(object) (object)
typedef struct { gpointer storage[4]; } Gr8WindowIdentityMetadata;
typedef struct { Gr8WindowIdentityMetadata identity_metadata; } MetaWindowPrivate;
typedef struct { const char *id; } MetaGroup;
typedef struct { const char *id; int workspace; guint64 timestamp; } MetaStartupSequence;
typedef struct {
  MetaWindowPrivate priv;
  const char *desc;
  MetaGroup *group;
  int client_type;
  char *startup_id;
  gboolean initial_workspace_set, initial_timestamp_set;
  int initial_workspace;
  guint32 initial_timestamp;
} MetaWindow;
typedef struct { MetaStartupSequence *legacy, *lookup; } MetaStartupNotification;
typedef struct { MetaStartupNotification *startup_notification; } MetaDisplay;
typedef struct { int index; gboolean present; } MetaWindowInitialWorkspace;
typedef struct { guint32 value; gboolean present; } MetaWindowStartupTime;
static guint64 trace;
static guint flags;
static MetaWindow *live_window;

void gr8_window_identity_metadata_init (Gr8WindowIdentityMetadata *);
void gr8_window_identity_metadata_finalize (Gr8WindowIdentityMetadata *);
const char *gr8_window_identity_metadata_get (const Gr8WindowIdentityMetadata *, guint);
void gr8_window_identity_metadata_set_startup_id (const Gr8WindowIdentityMetadata *, const char *);
const char *gr8_window_identity_metadata_resolve_startup_id (
  const Gr8WindowIdentityMetadata *, MetaWindow *, const char *(* group_id) (MetaWindow *));

static void record (const char *format, ...) {
  va_list args;
  va_start (args, format);
  g_autofree char *message = g_strdup_vprintf (format, args);
  va_end (args);
  for (size_t i = 0; i <= strlen (message); i++)
    trace = (trace ^ (guint8) message[i]) * G_GUINT64_CONSTANT (1099511628211);
}
#define meta_topic(topic, ...) record (__VA_ARGS__)

static MetaWindowPrivate *meta_window_get_instance_private (MetaWindow *window) {
  return &window->priv;
}
static MetaGroup *meta_window_x11_get_group (MetaWindow *window) {
  record ("resolve group");
  return window->group;
}
static const char *meta_group_get_startup_id (MetaGroup *group) { return group->id; }
static MetaStartupSequence *find_startup_sequence_by_wmclass (MetaDisplay *display, MetaWindow *window) {
  record ("find legacy class %s", window->desc);
  return display->startup_notification->legacy;
}
static MetaStartupSequence *meta_startup_notification_lookup_sequence (MetaStartupNotification *notification, const char *id) {
  record ("lookup <%s>", id);
  return notification->lookup;
}
static const char *meta_startup_sequence_get_id (MetaStartupSequence *sequence) { return sequence->id; }
static int meta_startup_sequence_get_workspace (MetaStartupSequence *sequence) {
  record ("read workspace");
  return sequence->workspace;
}
static guint64 meta_startup_sequence_get_timestamp (MetaStartupSequence *sequence) {
  record ("read timestamp");
  return sequence->timestamp;
}
static void meta_startup_sequence_complete (MetaStartupSequence *sequence) {
  record ("complete %s", sequence->id);
  if (flags & 512) {
    live_window->initial_timestamp_set = TRUE;
    live_window->initial_timestamp = 93;
  }
}
static MetaWindowInitialWorkspace meta_window_get_initial_workspace (MetaWindow *window) {
  return (MetaWindowInitialWorkspace) { window->initial_workspace, window->initial_workspace_set };
}
static void meta_window_set_initial_workspace (MetaWindow *window, int index) {
  window->initial_workspace = index;
  window->initial_workspace_set = TRUE;
}
static MetaWindowStartupTime meta_window_get_startup_time (MetaWindow *window) {
  return (MetaWindowStartupTime) { window->initial_timestamp, window->initial_timestamp_set };
}
static void meta_window_set_startup_time (MetaWindow *window, guint32 timestamp) {
  window->initial_timestamp = timestamp;
  window->initial_timestamp_set = TRUE;
}
"#;

const DRIVER: &str = r#"
guint64 run_startup_fixture (gboolean original, guint options) {
  flags = options;
  trace = G_GUINT64_CONSTANT (14695981039346656037);
  const char *id = flags & 2 ? (flags & 4 ? "" : "explicit") : NULL;
  MetaGroup group = { flags & 16 ? "" : "group" };
  MetaStartupSequence legacy = { flags & 2048 ? NULL : "legacy", flags & 1024 ? -1 : 4, 707 };
  MetaStartupSequence lookup = { "resolved", flags & 1024 ? -1 : 7, G_GUINT64_CONSTANT (0x123456789) };
  MetaStartupNotification notification = { flags & 32 ? &legacy : NULL, flags & 64 ? &lookup : NULL };
  MetaDisplay display = { &notification };
  MetaWindow window = {
    .desc = "client",
    .group = flags & 8 ? &group : NULL,
    .client_type = flags & 1,
    .initial_workspace_set = !!(flags & 128),
    .initial_timestamp_set = !!(flags & 256),
    .initial_workspace = 1,
    .initial_timestamp = 2,
  };
  live_window = &window;
  gboolean changed;
  if (original) {
    window.startup_id = g_strdup (id);
    changed = reference_apply (&display, &window);
    record ("stored <%s>", window.startup_id);
    g_free (window.startup_id);
  } else {
    gr8_window_identity_metadata_init (&window.priv.identity_metadata);
    meta_window_set_startup_id (&window, id);
    Gr8StartupProperties properties = { .display = &display, .window = &window };
    changed = gr8_window_apply_startup_properties (&properties, apply_startup_property);
    record ("stored <%s>", meta_window_get_stored_startup_id (&window));
    g_free (properties.id);
    gr8_window_identity_metadata_finalize (&window.priv.identity_metadata);
  }
  record ("changed=%d workspace=%d/%d timestamp=%d/%u",
          changed, window.initial_workspace_set, window.initial_workspace,
          window.initial_timestamp_set, window.initial_timestamp);
  return trace;
}
"#;
