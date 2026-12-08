// SPDX-License-Identifier: GPL-2.0-or-later

//! Compare the X11 session property query and diagnostic order with Mutter 51.1.

use std::ffi::{CString, c_char, c_int, c_uint, c_void};
use std::{fs, path::Path, process::Command};

// SAFETY: Linux loader APIs with live handles and NUL-terminated paths.
unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlclose(handle: *mut c_void) -> c_int;
}

fn block<'a>(source: &'a str, begin: &str) -> &'a str {
    let tail = &source[source.find(begin).expect("session management entry")..];
    &tail[..tail
        .find("\nstatic void\nsend_configure_notify (")
        .expect("session management end")]
}

fn fixture() -> CString {
    let archived = Command::new("git")
        .args(["show", "9134e3a58:src/x11/window-x11.c"])
        .output()
        .expect("read Mutter 51.1 source");
    assert!(archived.status.success());
    let archived = String::from_utf8(archived.stdout).expect("archived UTF-8 source");
    let reference = block(&archived, "\nstatic Window\nread_client_leader (")
        .replace("read_client_leader", "reference_read_leader")
        .replace("find_client_leader_func", "reference_walk")
        .replace("update_sm_hints", "reference_update");
    let port = fs::read_to_string("mutter/src/x11/window-x11.c").expect("GR8 source");
    let adapter = block(
        &port,
        "\ntypedef struct\n{\n  Window leader;\n  const char *id;\n} Gr8X11SessionSnapshot;",
    );

    let directory = Path::new("build/x11-session-hints-parity");
    fs::create_dir_all(directory).expect("fixture directory");
    let source = directory.join("fixture.c");
    let library = directory.join("fixture.so");
    fs::write(&source, [HEADER, &reference, adapter, DRIVER].concat()).expect("write fixture");
    let flags = Command::new("pkg-config")
        .args(["--cflags", "--libs", "gobject-2.0"])
        .output()
        .expect("read GLib flags");
    assert!(flags.status.success());
    let flags = std::str::from_utf8(&flags.stdout).expect("GLib flags UTF-8");
    let object = std::env::var_os("GR8_PLACEMENT_OBJECT")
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
                "-Wl,-z,defs",
            ])
            .arg(source)
            .arg(object)
            .args(flags.split_whitespace())
            .args(["-lm", "-o"])
            .arg(&library)
            .status()
            .expect("build X11 session hints fixture")
            .success()
    );
    CString::new(library.as_os_str().as_encoded_bytes()).expect("fixture pathname")
}

fn main() {
    let fixture = fixture();
    // SAFETY: The exact native fixture symbol is invoked before unloading it.
    unsafe {
        let library = dlopen(fixture.as_ptr(), 2);
        assert!(!library.is_null());
        let symbol = dlsym(library, c"run_session_hints".as_ptr());
        assert!(!symbol.is_null());
        type Probe = unsafe extern "C" fn(c_int, c_uint) -> u64;
        let run = std::mem::transmute::<*mut c_void, Probe>(symbol);
        for flags in 0..512 {
            assert_eq!(run(1, flags), run(0, flags), "session flags {flags:#x}");
        }
        assert_eq!(dlclose(library), 0);
    }
    println!("512 X11 leader and SM client ID traces matched Mutter 51.1");
}

const HEADER: &str = r#"
#include <glib.h>
#include <stdarg.h>
#include <string.h>
typedef unsigned long Window;
#define None 0UL
#define META_WINDOW_X11(window) (window)
typedef struct { guintptr storage[2]; } Gr8X11SessionHints;
typedef struct {
  Window xwindow, xclient_leader;
  char *sm_client_id;
  Gr8X11SessionHints session_hints;
} MetaWindowX11Private;
typedef struct { Window atom_WM_CLIENT_LEADER, atom_SM_CLIENT_ID; } MetaX11Display;
typedef struct { MetaX11Display *x11_display; } MetaDisplay;
typedef struct _MetaWindow {
  MetaWindowX11Private priv;
  MetaDisplay *display;
  struct _MetaWindow *transient_for;
  const char *desc;
} MetaWindow, MetaWindowX11;

void gr8_x11_session_hints_init (Gr8X11SessionHints *);
void gr8_x11_session_hints_finalize (Gr8X11SessionHints *);

static guint flags;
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

static MetaWindowX11Private *meta_window_x11_get_private (MetaWindowX11 *window) {
  return &window->priv;
}

static Window meta_window_x11_get_xwindow (MetaWindow *window) { return window->priv.xwindow; }

static void meta_window_foreach_ancestor (MetaWindow *window,
                                         gboolean (*visit) (MetaWindow *, void *),
                                         void *data) {
  record ("walk ancestors");
  while ((window = window->transient_for) && visit (window, data)) {}
}

static gboolean meta_prop_get_window (MetaX11Display *display, Window xid, Window atom, Window *out) {
  record ("leader property %lu %lu", xid, atom);
  g_assert (atom == display->atom_WM_CLIENT_LEADER);
  guint index = (guint) (xid / 10 - 1);
  *out = flags & (1u << index) ? 80 + index : None;
  return *out != None;
}

static gboolean meta_prefs_get_disable_workarounds (void) {
  record ("read preference");
  return !!(flags & 16);
}

static gboolean meta_prop_get_latin1_string (MetaX11Display *display, Window xid, Window atom, char **out) {
  record ("SM client ID property %lu %lu", xid, atom);
  g_assert (atom == display->atom_SM_CLIENT_ID);
  static const char * const strings[] = { NULL, "", "session", "caf\xe9" };
  guint type = xid == 10 ? (flags >> 7) & 3 : (flags >> 5) & 3;
  *out = g_strdup (strings[type]);
  return *out != NULL;
}
"#;

const DRIVER: &str = r#"
guint64 run_session_hints (gboolean original, guint options) {
  flags = options;
  trace = G_GUINT64_CONSTANT (14695981039346656037);
  MetaX11Display x11 = { 901, 902 };
  MetaDisplay display = { &x11 };
  MetaWindow grandparent = { .priv.xwindow = 30, .display = &display };
  MetaWindow parent = { .priv.xwindow = 20, .display = &display, .transient_for = &grandparent };
  MetaWindow subject = {
    .priv.xwindow = 10,
    .display = &display,
    .desc = "subject",
    .transient_for = flags & 8 ? &parent : NULL,
  };
  if (original) {
    reference_update (&subject);
    g_free (subject.priv.sm_client_id);
  } else {
    gr8_x11_session_hints_init (&subject.priv.session_hints);
    update_sm_hints (&subject);
    gr8_x11_session_hints_finalize (&subject.priv.session_hints);
  }
  return trace;
}
"#;
