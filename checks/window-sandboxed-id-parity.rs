// SPDX-License-Identifier: GPL-2.0-or-later

//! Compare sandbox identity resolution with the pinned Mutter implementation.

#[path = "../mutter/src/core/window-metadata.rs"]
mod window_metadata;
#[path = "../mutter/src/core/window-sandboxed-id.rs"]
mod window_sandboxed_id;

use std::{
    ffi::{CStr, CString, c_char, c_int, c_uint, c_void},
    fs, mem,
    path::Path,
    process::Command,
    ptr,
};
use window_sandboxed_id::{
    gr8_window_sandboxed_id_clear, gr8_window_sandboxed_id_get, gr8_window_sandboxed_id_init,
    gr8_window_sandboxed_id_resolve,
};

// SAFETY: Linux loader APIs with a live local fixture. GLib provides the
// allocator used by the fixture and the Rust metadata owner.
#[link(name = "dl")]
#[link(name = "glib-2.0")]
unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(library: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlclose(library: *mut c_void) -> c_int;
    fn g_free(memory: *mut c_void);
}

fn excerpt<'a>(source: &'a str, from: &str, until: &str) -> &'a str {
    let start = source.find(from).expect("fixture start");
    source[start..].split_once(until).expect("fixture end").0
}

fn fixture() -> CString {
    let source = fs::read_to_string("mutter/src/core/window.c").unwrap();
    let archived = Command::new("git")
        .args(["show", "9134e3a58:src/core/window.c"])
        .output()
        .expect("read pinned Mutter sources");
    assert!(archived.status.success());
    let archived = String::from_utf8(archived.stdout).unwrap();
    let end = "\nstatic void\nmeta_window_update_desc (";
    let archived = excerpt(
        &archived,
        "static gboolean\nmeta_window_update_flatpak_id (",
        end,
    );
    let adapters = excerpt(&source, "static gboolean\nread_flatpak_identity (", end);
    let types = excerpt(
        &source,
        "typedef struct\n{\n  guintptr storage;\n} Gr8SandboxedId;",
        "} Gr8SandboxedIdServices;",
    );
    let directory = Path::new("build/window-sandboxed-id-parity");
    fs::create_dir_all(directory).unwrap();
    let source = directory.join("fixture.c");
    let library = directory.join("fixture.so");
    fs::write(
        &source,
        format!(
            "{INCLUDES}{types}}} Gr8SandboxedIdServices;\n{SERVICES}\n{archived}\n\
             #undef meta_window_update_sandboxed_app_id\n{adapters}\n{DRIVER}"
        ),
    )
    .unwrap();
    let flags = Command::new("pkg-config")
        .args(["--cflags", "--libs", "glib-2.0"])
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

#[derive(Clone, Copy)]
#[repr(C)]
struct Inputs {
    pid: c_int,
    key: *const c_char,
    label: *const u8,
    length: usize,
}

type Case = (
    c_int,
    Option<&'static CStr>,
    Option<&'static [u8]>,
    c_uint,
    Option<&'static [u8]>,
);

fn main() {
    let path = fixture();
    let services = [
        gr8_window_sandboxed_id_init as *const c_void,
        gr8_window_sandboxed_id_get as *const c_void,
        gr8_window_sandboxed_id_clear as *const c_void,
        gr8_window_sandboxed_id_resolve as *const c_void,
    ];
    let snap: Option<&[u8]> = Some(b"snap.desktop.binary (enforce)");
    let cases: &[Case] = &[
        (0, None, snap, 1, None),
        (-1, None, snap, 1, None),
        (1, None, None, 123, None),
        (2, None, Some(b"unconfined"), 123, None),
        (3, None, Some(b"snap"), 123, None),
        (4, None, Some(b"snap."), 123, Some(b"")),
        (5, None, snap, 123, Some(b"desktop_binary")),
        (6, None, Some(b"snap.app.bin\n"), 123, Some(b"app_bin\n")),
        (
            7,
            None,
            Some(b"snap.app\xff.bin"),
            123,
            Some(b"app\xff_bin"),
        ),
        (
            8,
            None,
            Some(b"snap.app\0.bin (enforce)"),
            123,
            Some(b"app"),
        ),
        (9, Some(c"malformed"), snap, 123, Some(b"desktop_binary")),
        (10, Some(c"[Other]\nname=org.gr8.App\n"), snap, 12, None),
        (
            11,
            Some(c"[Application]\nother=org.gr8.App\n"),
            snap,
            12,
            None,
        ),
        (12, Some(c"[Application]\nname=\n"), snap, 12, Some(b"")),
        (
            13,
            Some(c"[Application]\nname=org.gr8.App\n"),
            snap,
            12,
            Some(b"org.gr8.App"),
        ),
    ];
    // SAFETY: The fixture defines this driver and uses the exact C ABIs to
    // resolve both implementations with the same borrowed mock inputs.
    unsafe {
        let library = dlopen(path.as_ptr(), 2);
        assert!(!library.is_null());
        let symbol = dlsym(library, c"run_identity_resolution".as_ptr());
        assert!(!symbol.is_null());
        type Services = *const *const c_void;
        let run: unsafe extern "C" fn(c_int, Services, *const Inputs, *mut c_uint) -> *mut c_char =
            mem::transmute(symbol);
        for &(pid, key, label, order, expected) in cases {
            let inputs = Inputs {
                pid,
                key: key.map_or(ptr::null(), CStr::as_ptr),
                label: label.map_or(ptr::null(), <[u8]>::as_ptr),
                length: label.map_or(0, <[u8]>::len),
            };
            for candidate in [0, 1] {
                let mut actual_order = 0;
                let id = run(candidate, services.as_ptr(), &inputs, &mut actual_order);
                let bytes = (!id.is_null()).then(|| CStr::from_ptr(id).to_bytes());
                assert_eq!((actual_order, bytes), (order, expected), "case {pid}");
                g_free(id.cast());
            }
        }
        assert_eq!(dlclose(library), 0);
    }
    println!("{} sandbox identity cases matched Mutter 51.1", cases.len());
}

const INCLUDES: &str = r#"
#include <glib.h>
#include <stdint.h>
#include <string.h>
#include <sys/types.h>
#define SNAP_SECURITY_LABEL_PREFIX "snap."
typedef struct _MetaWindow MetaWindow;
"#;

const SERVICES: &str = r#"
typedef struct { Gr8SandboxedId sandboxed_id; } MetaWindowPrivate;
struct _MetaWindow {
  MetaWindowPrivate priv;
  char *sandboxed_app_id;
  gboolean port;
};
typedef struct {
  pid_t pid;
  const char *key;
  const guint8 *label;
  gsize length;
} Inputs;
static Inputs current;
static guint order;
static void (*rust_init) (Gr8SandboxedId *);
static const char *(*rust_get) (const Gr8SandboxedId *);
static void (*rust_clear) (const Gr8SandboxedId *);
static void (*gr8_window_sandboxed_id_resolve) (const Gr8SandboxedId *, MetaWindow *,
                                               const Gr8SandboxedIdServices *);
static MetaWindowPrivate *meta_window_get_instance_private (MetaWindow *window) {
  return &window->priv;
}
static const char *peek (MetaWindow *window) {
  return window->port ? rust_get (&window->priv.sandboxed_id) : window->sandboxed_app_id;
}
static pid_t meta_window_get_pid (MetaWindow *window) {
  g_assert_null (peek (window));
  order = order * 10 + 1;
  return current.pid;
}
static gboolean read_key (GKeyFile *file, const char *path, GKeyFileFlags flags, GError **error) {
  g_autofree char *expected = g_strdup_printf ("/proc/%u/root/.flatpak-info", (guint) current.pid);
  g_assert_cmpstr (path, ==, expected);
  g_assert_cmpint (flags, ==, G_KEY_FILE_NONE);
  g_assert_null (error);
  order = order * 10 + 2;
  return current.key && g_key_file_load_from_data (file, current.key, -1, flags, error);
}
static gboolean read_label (const char *path, char **label, gsize *length, GError **error) {
  g_autofree char *expected = g_strdup_printf ("/proc/%u/attr/current", (guint) current.pid);
  g_assert_cmpstr (path, ==, expected);
  g_assert_null (error);
  order = order * 10 + 3;
  if (!current.label)
    return FALSE;
  *length = current.length;
  *label = g_malloc0 (*length + 1);
  memcpy (*label, current.label, *length);
  return TRUE;
}
#define g_key_file_load_from_file read_key
#define g_file_get_contents read_label
#define meta_window_update_sandboxed_app_id archived_resolve
"#;

const DRIVER: &str = r#"
char *run_identity_resolution (int port, const void *const *services, const Inputs *inputs,
                               guint *actual_order)
{
  rust_init = (void (*)(Gr8SandboxedId *)) services[0];
  rust_get = (const char *(*)(const Gr8SandboxedId *)) services[1];
  rust_clear = (void (*)(const Gr8SandboxedId *)) services[2];
  gr8_window_sandboxed_id_resolve =
    (void (*)(const Gr8SandboxedId *, MetaWindow *, const Gr8SandboxedIdServices *)) services[3];
  MetaWindow window = { .port = port };
  void (*resolve) (MetaWindow *) = port ? meta_window_update_sandboxed_app_id : archived_resolve;
  if (port)
    rust_init (&window.priv.sandboxed_id);
  current = (Inputs) { 14, "[Application]\nname=org.gr8.Previous\n", NULL, 0 };
  order = 0;
  resolve (&window);
  g_assert_cmpuint (order, ==, 12);
  g_assert_cmpstr (peek (&window), ==, "org.gr8.Previous");
  current = *inputs;
  order = 0;
  resolve (&window);
  *actual_order = order;
  char *result = g_strdup (peek (&window));
  if (port)
    rust_clear (&window.priv.sandboxed_id);
  else
    g_clear_pointer (&window.sandboxed_app_id, g_free);
  g_assert_null (peek (&window));
  return result;
}
"#;
