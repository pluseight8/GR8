// SPDX-License-Identifier: GPL-2.0-or-later

//! Compare the X11 workspace client-message handlers with archived Mutter 51.1.

use std::ffi::{CString, c_char, c_int, c_long, c_uint, c_void};
use std::{fs, path::Path, process::Command};

const PIN: &str = "9134e3a5869ce232bf95b77519005865747ba603";

// SAFETY: Linux dynamic loader functions.
#[link(name = "dl")]
unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlclose(handle: *mut c_void) -> c_int;
}

fn archived(path: &str) -> String {
    let output = Command::new("git")
        .args(["show", &format!("{PIN}:{path}")])
        .output()
        .expect("read archived Mutter");
    assert!(output.status.success());
    String::from_utf8(output.stdout).expect("archived C")
}

fn extract<'a>(source: &'a str, begin: &str, end: &str) -> &'a str {
    let (_, body) = source.split_once(begin).expect("archived start");
    body.split_once(end).expect("archived end").0
}

fn fixture() -> CString {
    let archived_window = archived("src/x11/window-x11.c");
    let archived_events = archived("src/x11/events.c");
    let window = extract(
        &archived_window,
        "else if (event->xclient.message_type ==\n           x11_display->atom__NET_WM_DESKTOP)",
        "\n  else if (event->xclient.message_type ==\n           x11_display->atom__NET_WM_STATE)",
    );
    let activate = extract(
        &archived_events,
        "if (event->xclient.message_type ==\n                  x11_display->atom__NET_CURRENT_DESKTOP)",
        "\n              else if",
    );
    let count = extract(
        &archived_events,
        "else if (event->xclient.message_type ==\n                       x11_display->atom__NET_NUMBER_OF_DESKTOPS)",
        "\n              else if",
    );
    let events = fs::read_to_string("mutter/src/x11/events.c").expect("GR8 events adapter");
    let (_, adapter) = events
        .split_once("typedef enum\n{\n  GR8_X11_WORKSPACE_REQUEST,")
        .expect("workspace effects");
    let (adapter, _) = adapter
        .split_once("\nvoid\nmeta_x11_display_dispatch_workspace_request (")
        .expect("end of workspace adapter");

    let directory = Path::new("build/x11-workspace-requests-parity");
    fs::create_dir_all(directory).expect("create fixture directory");
    let source = directory.join("fixture.c");
    let library = directory.join("fixture.so");
    fs::write(
        &source,
        format!(
            "{HEADER}\nstatic gboolean old_move (MetaWindow *window, XEvent *event) {window}\n+             static void old_activate (MetaX11Display *x11_display, MetaWorkspaceManager *workspace_manager, XEvent *event) {activate}\n+             static void old_count (XEvent *event) {count}\n+             typedef enum\n{{\n  GR8_X11_WORKSPACE_REQUEST,{adapter}\n{DRIVER}",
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

fn main() {
    let path = fixture();
    // SAFETY: The shared library remains loaded while calling its exact FFI entry.
    unsafe {
        let library = dlopen(path.as_ptr(), 2);
        assert!(!library.is_null());
        let symbol = dlsym(library, c"dispatch_workspace_request_fixture".as_ptr());
        assert!(!symbol.is_null());
        type Probe = unsafe extern "C" fn(c_int, c_uint, c_long, c_long, c_int) -> u64;
        let run = std::mem::transmute::<*mut c_void, Probe>(symbol);
        let mut cases = 0;
        for request in 0..3 {
            for index in [-2, -1, 0, 1, 2, 3, 5, 0xffff_ffff_u32 as c_long] {
                for timestamp in [0, 1, 17_382, 0xffff_fff0_u32 as c_long] {
                    for count in 0..=4 {
                        assert_eq!(
                            run(1, request, index, timestamp, count),
                            run(0, request, index, timestamp, count),
                            "request={request} index={index} timestamp={timestamp} count={count}",
                        );
                        cases += 1;
                    }
                }
            }
        }
        assert_eq!(dlclose(library), 0);
        println!("{cases} X11 workspace request traces matched Mutter 51.1");
    }
}

const HEADER: &str = r#"
#include <glib.h>
#include <stdarg.h>
typedef struct { int workspace; } MetaWorkspace;
typedef struct { int count; MetaWorkspace items[4]; } MetaWorkspaceManager;
typedef struct { int unused; } MetaX11Display;
typedef struct { MetaWorkspaceManager *workspace_manager; } MetaDisplay;
typedef struct { MetaDisplay *display; const char *desc; gboolean on_all_workspaces; } MetaWindow;
typedef struct { struct { struct { long l[5]; } data; } xclient; } XEvent;
typedef enum { GR8_X11_WORKSPACE_MOVE = 0, GR8_X11_WORKSPACE_ACTIVATE = 1, GR8_X11_WORKSPACE_SET_COUNT = 2 } Gr8X11WorkspaceRequest;
static guint64 trace;

static void record (const char *format, ...) {
  va_list args;
  va_start (args, format);
  g_autofree char *message = g_strdup_vprintf (format, args);
  va_end (args);
  for (size_t i = 0; i <= strlen (message); i++)
    trace = (trace ^ (guint8) message[i]) * G_GUINT64_CONSTANT (1099511628211);
}
#define meta_topic(topic, ...) record (__VA_ARGS__)
#define g_object_ref(object) (object)

static MetaWorkspace *meta_workspace_manager_get_workspace_by_index (MetaWorkspaceManager *manager, int index) {
  record ("lookup %d", index);
  return index < 0 || index >= manager->count ? NULL : &manager->items[index];
}
static void meta_window_change_workspace (MetaWindow *window, MetaWorkspace *workspace) {
  record ("move %d", workspace->workspace);
  window->on_all_workspaces = FALSE;
}
static void meta_window_stick (MetaWindow *window) {
  record ("stick");
  window->on_all_workspaces = TRUE;
}
static guint32 meta_x11_display_get_current_time_roundtrip (MetaX11Display *display) {
  (void) display;
  record ("roundtrip");
  return 0xfffffedc;
}
static void meta_workspace_activate (MetaWorkspace *workspace, guint32 timestamp) {
  record ("activate %d at %u", workspace->workspace, timestamp);
}
static void meta_prefs_set_num_workspaces (int count) {
  record ("set count %d", count);
}
"#;

const DRIVER: &str = r#"
guint64 dispatch_workspace_request_fixture (gboolean original, guint request, long index, long time, int count) {
  MetaWorkspaceManager manager = { count, { {0}, {1}, {2}, {3} } };
  MetaX11Display x11_display = { 0 };
  MetaDisplay display = { &manager };
  MetaWindow window = { &display, "client", TRUE };
  XEvent event = { .xclient.data.l = { index, time } };
  trace = G_GUINT64_CONSTANT (14695981039346656037);
  if (original) {
    switch (request) {
      case GR8_X11_WORKSPACE_MOVE:
        old_move (&window, &event);
        break;
      case GR8_X11_WORKSPACE_ACTIVATE:
        old_activate (&x11_display, &manager, &event);
        break;
      case GR8_X11_WORKSPACE_SET_COUNT:
        old_count (&event);
        break;
    }
  } else {
    Gr8X11WorkspaceDispatch dispatch = {
      .x11_display = &x11_display,
      .manager = &manager,
      .window = &window,
      .request = request,
      .index = index,
    };
    gr8_x11_dispatch_workspace_request (&dispatch, request, index,
                                        request == GR8_X11_WORKSPACE_ACTIVATE ? time : 0,
                                        apply_x11_workspace_request);
  }
  return trace;
}
"#;
