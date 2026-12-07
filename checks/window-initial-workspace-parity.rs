// SPDX-License-Identifier: GPL-2.0-or-later

//! Compare the original window constructor's workspace assignment and effects.

use std::ffi::{CString, c_char, c_int, c_uint, c_void};
use std::{fs, path::Path, process::Command};

const PIN: &str = "9134e3a5869ce232bf95b77519005865747ba603";

// SAFETY: Linux dynamic loader functions.
unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlclose(handle: *mut c_void) -> c_int;
}

fn extract<'a>(source: &'a str, begin: &str, end: &str) -> &'a str {
    let start = source.find(begin).expect("start of workspace assignment");
    let finish = source[start..]
        .find(end)
        .expect("end of workspace assignment");
    &source[start..start + finish]
}

fn fixture() -> CString {
    let archived = Command::new("git")
        .args(["show", &format!("{PIN}:src/core/window.c")])
        .output()
        .expect("read archived Mutter");
    assert!(archived.status.success());
    let archived = String::from_utf8(archived.stdout).expect("archived C");
    let (_, constructed) = archived
        .split_once("meta_window_constructed (GObject *object)\n{")
        .expect("archived constructor");
    let reference = extract(
        constructed,
        "  if (window->type == META_WINDOW_DESKTOP ||\n      window->type == META_WINDOW_DOCK)",
        "\n  meta_window_main_monitor_changed (window, NULL);",
    );
    let candidate = fs::read_to_string("mutter/src/core/window.c").expect("GR8 window adapter");
    let candidate = extract(
        &candidate,
        "typedef enum\n{\n  GR8_INITIAL_PREPARE,",
        "\nstatic void\nassign_initial_workspace (",
    );

    let directory = Path::new("build/window-initial-workspace-parity");
    fs::create_dir_all(directory).expect("create fixture directory");
    let source = directory.join("fixture.c");
    let library = directory.join("fixture.so");
    fs::write(
        &source,
        format!(
            "{HEADER}\nstatic void original (MetaWindow *window, MetaWorkspaceManager *workspace_manager)\n{{\n{reference}\n}}\n{candidate}\n{DRIVER}",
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
        .expect("compile workspace fixture");
    assert!(status.success());
    CString::new(library.as_os_str().as_encoded_bytes()).expect("fixture pathname")
}

#[derive(Debug, Default, PartialEq, Eq)]
#[repr(C)]
struct Trace {
    hash: u64,
    count: c_uint,
    workspace: c_int,
    sticky: c_int,
    requested: c_int,
}

fn main() {
    let path = fixture();
    // SAFETY: The exact generated library remains loaded while calling its
    // entry point, whose arguments match the C definition.
    unsafe {
        let library = dlopen(path.as_ptr(), 2);
        assert!(!library.is_null());
        let symbol = dlsym(library, c"run_initial_workspace".as_ptr());
        assert!(!symbol.is_null());
        type Probe = unsafe extern "C" fn(c_int, c_uint, *mut Trace);
        let run = std::mem::transmute::<*mut c_void, Probe>(symbol);
        for seed in 0..4096 {
            let mut reference = Trace::default();
            let mut candidate = Trace::default();
            run(1, seed, &mut reference);
            run(0, seed, &mut candidate);
            assert_eq!(reference, candidate, "workspace assignment {seed:#x}");
        }
        let mut candidate = Trace::default();
        run(0, 4096 | 32, &mut candidate);
        assert_eq!((candidate.workspace, candidate.sticky), (1, 0));
        assert_eq!(dlclose(library), 0);
    }
    println!("4096 initial workspace assignments and effect traces matched Mutter 51.1");
}

const HEADER: &str = r#"
#include <glib.h>
#include <stdarg.h>
typedef struct { int index; } MetaWorkspace;
typedef struct { MetaWorkspace workspaces[3]; MetaWorkspace *active_workspace; } MetaWorkspaceManager;
typedef struct { int index; gboolean present; } MetaWindowInitialWorkspace;
typedef struct _MetaWindow {
  const char *desc;
  struct _MetaWindow *transient_for;
  MetaWorkspace *workspace;
  int type, initial_workspace, initial_workspace_set, storage[2];
  gboolean override_redirect, on_all_workspaces, on_all_workspaces_requested;
} MetaWindow;
typedef struct { guint64 hash; guint count; int workspace, sticky, requested; } Trace;
#define META_WINDOW_DESKTOP 1
#define META_WINDOW_DOCK 2
#define GR8_STICKY_SINGLE 0

MetaWindowInitialWorkspace gr8_workspace_initial_read (const int *);
void gr8_workspace_initial_store (int *, int, gboolean);
static Trace *trace;
static MetaWorkspaceManager *manager;
static MetaWindow *child, *replacement_parent;
static gboolean reference_build;
static guint options;

static void record (const char *format, ...) {
  va_list args;
  va_start (args, format);
  g_autofree char *message = g_strdup_vprintf (format, args);
  va_end (args);
  for (size_t i = 0; i <= strlen (message); i++)
    trace->hash = (trace->hash ^ (guint8) message[i]) * G_GUINT64_CONSTANT (1099511628211);
  trace->count++;
}

static MetaWindowInitialWorkspace meta_window_get_initial_workspace (MetaWindow *window) {
  return gr8_workspace_initial_read (window->storage);
}
static void update_hint (MetaWindow *window, int index, gboolean present) {
  if (reference_build) {
    if (present)
      window->initial_workspace = index;
    window->initial_workspace_set = present;
  } else {
    gr8_workspace_initial_store (window->storage, index, present);
  }
}
static void log_placement (const char *format, ...) {
  va_list args;
  va_start (args, format);
  g_autofree char *message = g_strdup_vprintf (format, args);
  va_end (args);
  record ("%s", message);
  if ((options & 1) && strstr (format, "is initially on space %d")) {
    update_hint (child, 2, TRUE);
    update_hint (child, 0, FALSE);
  }
  if ((options & 2) && strstr (format, "on same workspace as parent"))
    child->transient_for = replacement_parent;
  if ((options & 16) && strstr (format, "on same workspace as parent"))
    child->transient_for = NULL;
  if (strstr (format, "on active workspace"))
    manager->active_workspace =
      &manager->workspaces[(manager->active_workspace->index + 1) % 3];
}
#define meta_topic(topic, ...) log_placement (__VA_ARGS__)
#undef g_warn_if_fail
#define g_warn_if_fail(cond) G_STMT_START { if (!(cond)) { record ("parent warning"); child->transient_for = replacement_parent; } } G_STMT_END

static gboolean should_be_on_all_workspaces (MetaWindow *window) {
  return window->on_all_workspaces_requested || window->override_redirect || (options & 4);
}
static int window_sticky_policy (MetaWindow *window) {
  return should_be_on_all_workspaces (window);
}
static MetaWorkspace *meta_workspace_manager_get_workspace_by_index (MetaWorkspaceManager *manager, int index) {
  record ("lookup %d", index);
  return index < 0 || index >= 3 ? NULL : &manager->workspaces[index];
}
static MetaWorkspace *meta_workspace_manager_get_active_workspace (MetaWorkspaceManager *manager) {
  return manager->active_workspace;
}
static MetaWindow *meta_window_get_transient_for (MetaWindow *window) {
  return window->transient_for;
}
static void set_workspace_state (MetaWindow *window, gboolean all, MetaWorkspace *workspace) {
  record ("assignment %d %d %d", all, workspace ? workspace->index : -1,
          window->on_all_workspaces_requested);
  if (options & 8 && workspace && workspace->index == 2)
    workspace = NULL;
  window->on_all_workspaces = all;
  window->workspace = workspace;
}
static void meta_window_update_struts (MetaWindow *window) {
  record ("struts %s", window->desc);
}
"#;

const DRIVER: &str = r#"
void run_initial_workspace (gboolean original_build, guint seed, Trace *result) {
  const gboolean drop_parent = !original_build && (seed & 4096);
  seed &= 4095;
  MetaWorkspaceManager workspaces = { .workspaces = { {0}, {1}, {2} } };
  workspaces.active_workspace = &workspaces.workspaces[(seed >> 10) % 3];
  MetaWindow parent = {
    .desc = "parent",
    .override_redirect = (seed & 64) != 0,
    .on_all_workspaces = (seed & 128) != 0,
    .workspace = (seed & 128) ? NULL : &workspaces.workspaces[0],
  };
  MetaWindow next_parent = { .desc = "next parent", .workspace = &workspaces.workspaces[1] };
  MetaWindow window = {
    .desc = "child",
    .override_redirect = (seed & 16) != 0,
    .transient_for = (seed & 32) ? &parent : NULL,
    .type = (seed >> 8) % 3,
  };
  const int initial[] = {-2, -1, 0, 1, 2, 8};
  trace = result;
  *trace = (Trace) { .hash = G_GUINT64_CONSTANT (14695981039346656037) };
  options = seed & 15;
  if (drop_parent)
    options |= 16;
  child = &window;
  replacement_parent = &next_parent;
  manager = &workspaces;
  reference_build = original_build;
  update_hint (&window, initial[(seed >> 6) % G_N_ELEMENTS (initial)], (seed & 512) != 0);
  if (reference_build) {
    original (&window, &workspaces);
  } else {
    Gr8InitialWorkspacePlacement placement = { &window, &workspaces };
    gr8_workspace_assign_initial (&placement,
                                  window.type == META_WINDOW_DESKTOP || window.type == META_WINDOW_DOCK,
                                  apply_initial_workspace);
  }
  result->workspace = window.workspace ? window.workspace->index : -1;
  result->sticky = window.on_all_workspaces;
  result->requested = window.on_all_workspaces_requested;
}
"#;
