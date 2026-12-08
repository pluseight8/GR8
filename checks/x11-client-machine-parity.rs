// SPDX-License-Identifier: GPL-2.0-or-later

//! Compare X11 client-machine classification and title publication with Mutter 51.1.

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

fn archived(path: &str) -> String {
    let output = Command::new("git")
        .args(["show", &format!("9134e3a58:{path}")])
        .output()
        .unwrap();
    assert!(output.status.success());
    String::from_utf8(output.stdout).unwrap()
}

fn block<'a>(source: &'a str, signature: &str) -> &'a str {
    let tail = &source[source.find(signature).expect("find archived function")..];
    &tail[..tail.find("\n}\n").expect("find function end") + 3]
}

fn fixture() -> CString {
    let x11 = archived("src/x11/window-props.c");
    let core = archived("src/core/window.c");
    let util = archived("src/core/util.c");
    let live_x11 = fs::read_to_string("mutter/src/x11/window-props.c").unwrap();
    let live_core = fs::read_to_string("mutter/src/core/window.c").unwrap();
    let header = fs::read_to_string("mutter/src/x11/window-x11-private.h").unwrap();
    let types = header
        .split_once("typedef struct _MetaWindowX11Private MetaWindowX11Private;")
        .unwrap()
        .1
        .split_once("struct _MetaWindowX11Private\n")
        .unwrap()
        .0;
    let mut source = format!("{INCLUDES}{types}{SERVICES}");
    source.push_str(block(&util, "char *\nmeta_g_utf8_strndup ("));
    let remote = "gboolean\nmeta_window_is_remote (";
    source.push_str(&block(&core, remote).replace("meta_window_is_remote", "old_remote"));
    source.push_str(block(&live_core, remote));
    let reload = "static void\nreload_wm_client_machine (";
    source.push_str(&block(&x11, reload).replace("reload_wm_client_machine", "old_reload"));
    source.push_str(block(&live_x11, "static void\nreport_wm_client_machine ("));
    source.push_str(block(&live_x11, reload));
    let title = "static gboolean\nset_title_text (";
    source.push_str(
        &block(&x11, title)
            .replace("set_title_text", "old_title")
            .replace("meta_window_is_remote", "old_remote"),
    );
    source.push_str(block(&live_x11, title));
    source.push_str(DRIVER);

    let directory = Path::new("build/x11-client-machine-parity");
    fs::create_dir_all(directory).unwrap();
    let fixture = directory.join("fixture.c");
    let library = directory.join("fixture.so");
    fs::write(&fixture, source).unwrap();
    let flags = Command::new("pkg-config")
        .args(["--cflags", "--libs", "gobject-2.0"])
        .output()
        .unwrap();
    assert!(flags.status.success());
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
        let symbol = dlsym(library, c"run_client_machine".as_ptr());
        assert!(!symbol.is_null());
        let run: unsafe extern "C" fn(c_uint, c_int) -> *mut c_char = mem::transmute(symbol);
        for seed in 0..512 {
            let original = run(seed, 0);
            let candidate = run(seed, 1);
            assert!(!original.is_null() && !candidate.is_null());
            assert_eq!(
                CStr::from_ptr(candidate),
                CStr::from_ptr(original),
                "WM_CLIENT_MACHINE sequence {seed:#x}"
            );
            g_free(original.cast());
            g_free(candidate.cast());
        }
        assert_eq!(dlclose(library), 0);
    }
    println!("512 X11 client-machine and title sequences matched Mutter 51.1");
}

const INCLUDES: &str = r#"
#include <glib-object.h>
#include <limits.h>
#include <string.h>
typedef struct _MetaWindow MetaWindow;
typedef struct _MetaWindowX11Private MetaWindowX11Private;
"#;

const SERVICES: &str = r#"
typedef unsigned long Atom;
#define None 0
#define HAVE_XWAYLAND 1
#ifndef HOST_NAME_MAX
#define HOST_NAME_MAX 255
#endif
#define MAX_TITLE_LENGTH 512
#define _(text) (text)
typedef struct { void *xdisplay; } MetaX11Display;
typedef struct { MetaX11Display *x11_display; } MetaDisplay;
struct _MetaWindowX11Private {
  char *wm_client_machine;
  Gr8X11ClientMachine client_machine;
};
struct _MetaWindow {
  MetaWindowX11Private priv;
  MetaDisplay *display;
  gboolean is_remote;
};
typedef struct { int type; union { const char *str; } v; } MetaPropValue;
enum { META_PROP_VALUE_INVALID };
#define META_WINDOW_X11(window) (window)
#define META_IS_WINDOW_X11(window) ((window) != NULL)
#define meta_window_x11_get_private(window) (&(window)->priv)
#define meta_window_x11_get_xwindow(window) 42u
static void release_window (MetaWindow *window) {}
G_DEFINE_AUTOPTR_CLEANUP_FUNC (MetaWindow, release_window)
#undef g_object_ref
#define g_object_ref(window) (window)

static GString *trace;
static const char *local_hostname;
static MetaWindow *current;
static gboolean candidate;

static void note (const char *entry, const char *value) {
  g_string_append_printf (trace, "%s:%s\n", entry, value ? value : "(null)");
}
static void diagnostic (const char *format, const char *name) {
  g_autofree char *message = g_strdup_printf (format, name);
  note ("diagnostic", message);
  gboolean remote = candidate ?
    gr8_x11_client_machine_remote (&current->priv.client_machine) : current->is_remote;
  note ("previous remote during diagnostic", remote ? "1" : "0");
}
#define meta_topic(topic, format, name) diagnostic (format, name)
static int mock_hostname (char *destination, size_t capacity) {
  g_assert_cmpuint (capacity, ==, HOST_NAME_MAX + 1);
  note ("gethostname", local_hostname);
  if (!local_hostname)
    return -1;
  g_strlcpy (destination, local_hostname, capacity);
  return 0;
}
#define gethostname mock_hostname
static void meta_prop_set_utf8_string_hint (MetaX11Display *display, Atom window,
                                             Atom atom, const char *text) {
  g_assert_cmpuint (window, ==, 42);
  g_assert_cmpuint (atom, ==, 7);
  note ("set visible title", text);
}
static void mtk_x11_error_trap_push (void *display) { note ("trap push", NULL); }
static void mtk_x11_error_trap_pop (void *display) { note ("trap pop", NULL); }
static void XDeleteProperty (void *display, Atom window, Atom atom) {
  g_assert_cmpuint (window, ==, 42);
  note ("delete visible title", atom == 7 ? "7" : "0");
}
"#;

const DRIVER: &str = r#"
char *run_client_machine (guint seed, gboolean port)
{
  MetaX11Display x11 = { 0 };
  MetaDisplay display = { .x11_display = &x11 };
  MetaWindow window = { .display = &display };
  const char *hosts[] = { NULL, "", "host", "remote", "Host", "remote-\xff" };
  g_autofree char *at_limit = g_strnfill (512, 'a');
  g_autofree char *long_ascii = g_strnfill (513, 'a');
  GString *multibyte = g_string_new (NULL);
  for (int i = 0; i < 520; i++)
    g_string_append (multibyte, "\xc3\xa9");
  const char *titles[] = { NULL, "", "Title", at_limit, long_ascii, multibyte->str };
  gboolean (*get_remote) (MetaWindow *) = port ? meta_window_is_remote : old_remote;
  void (*reload) (MetaWindow *, MetaPropValue *, gboolean) =
    port ? reload_wm_client_machine : old_reload;
  gboolean (*title) (MetaWindow *, gboolean, const char *, Atom, char **) =
    port ? set_title_text : old_title;
  g_autofree char *previous_title = NULL;
  gboolean previous_modified = FALSE;

  trace = g_string_new (NULL);
  current = &window;
  candidate = port;
  if (port)
    gr8_x11_client_machine_init (&window.priv.client_machine);
  note ("initial remote", get_remote (&window) ? "1" : "0");
  for (guint step = 0; step < 12; step++) {
    const char *hostname = hosts[(seed + step) % G_N_ELEMENTS (hosts)];
    local_hostname = hosts[((seed >> 3) + step / 3) % G_N_ELEMENTS (hosts)];
    MetaPropValue property = { .type = (seed + step) % 7 != 0, .v.str = hostname };
    reload (&window, &property, step == 0);
    note ("remote", get_remote (&window) ? "1" : "0");
    note ("previous title after reload", previous_title);

    const char *new_title = titles[((seed >> 2) + step) % G_N_ELEMENTS (titles)];
    Atom atom = (seed + step) % 3 ? 7 : None;
    if (step % 4 == 0)
      g_assert_false (title (&window, previous_modified, new_title, atom, NULL));
    previous_modified = title (&window, previous_modified, new_title, atom, &previous_title);
    note ("title", previous_title);
    note ("modified", previous_modified ? "1" : "0");
  }
  if (port) {
    gr8_x11_client_machine_finalize (&window.priv.client_machine);
    g_assert_null (gr8_x11_client_machine_name (&window.priv.client_machine));
  } else {
    g_free (window.priv.wm_client_machine);
  }
  g_string_free (multibyte, TRUE);
  return g_string_free (trace, FALSE);
}
"#;
