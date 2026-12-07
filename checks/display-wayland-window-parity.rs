// SPDX-License-Identifier: GPL-2.0-or-later

//! Compare the actual display listing code with the archived Mutter 51.1 code.

use std::{
    ffi::{CStr, CString, c_int, c_uint, c_void},
    fs, mem,
    path::Path,
    process::Command,
};

#[path = "../mutter/src/core/display-wayland-windows.rs"]
mod registry;

const REFERENCE: &str = "9134e3a5869ce232bf95b77519005865747ba603";
const SEED: u64 = 0xbd50_6916_57d2_f94e;
const LIFETIMES: usize = 32;
const ACTIONS: usize = 512;
const WINDOW_COUNT: usize = 24;

type Handle = *mut c_void;
type Prepend = unsafe extern "C" fn(*const Handle, usize, Handle, c_uint) -> Handle;
type New = unsafe extern "C" fn(*const RustOps) -> Handle;
type Free = unsafe extern "C" fn(Handle);
type Apply = unsafe extern "C" fn(Handle, u32, u32, u32);
type Listing = unsafe extern "C" fn(Handle, u32, *mut u32) -> usize;

// SAFETY: Linux loader APIs and private GR8 functions have their declared ABI.
#[link(name = "dl")]
unsafe extern "C" {
    fn dlopen(name: *const std::ffi::c_char, flags: c_int) -> Handle;
    fn dlsym(handle: Handle, name: *const std::ffi::c_char) -> Handle;
    fn dlclose(handle: Handle) -> c_int;

    fn gr8_display_wayland_windows_new() -> Handle;
    fn gr8_display_wayland_windows_free(members: Handle);
    fn gr8_display_wayland_windows_register(members: Handle, window: Handle);
    fn gr8_display_wayland_windows_unregister(members: Handle, window: Handle);
    fn gr8_display_wayland_windows_prepend(
        members: Handle,
        list: Handle,
        flags: c_uint,
        prepend: Prepend,
    ) -> Handle;
}

#[repr(C)]
struct RustOps {
    new: unsafe extern "C" fn() -> Handle,
    free: Free,
    register: unsafe extern "C" fn(Handle, Handle),
    unregister: unsafe extern "C" fn(Handle, Handle),
    prepend: unsafe extern "C" fn(Handle, Handle, c_uint, Prepend) -> Handle,
}

static OPS: RustOps = RustOps {
    new: gr8_display_wayland_windows_new,
    free: gr8_display_wayland_windows_free,
    register: gr8_display_wayland_windows_register,
    unregister: gr8_display_wayland_windows_unregister,
    prepend: gr8_display_wayland_windows_prepend,
};

fn section<'a>(source: &'a str, begin: &str, end: &str) -> &'a str {
    let start = source.find(begin).expect("section start");
    let end = source[start..].find(end).expect("section end");
    &source[start..start + end]
}

fn fixture(directory: &Path, name: &str, source: &str, flags: &str) -> CString {
    let variant = if name == "fork" {
        "#define FORK 1\n"
    } else {
        ""
    };
    let mru = section(source, "static int\nmru_cmp", "/**");
    let operations = section(
        source,
        "void\nmeta_display_register_wayland_window",
        "MetaWindow*\nmeta_display_lookup_stamp",
    );
    let listing = section(source, "static gint\nptrcmp", "void\nmeta_display_close");
    let adapter = directory.join(format!("{name}.c"));
    let library = directory.join(format!("{name}.so"));
    fs::write(
        &adapter,
        format!("{variant}{HEADER}{mru}{operations}{listing}{BODY}"),
    )
    .expect("write the exact C adapter");
    let status = Command::new(std::env::var_os("CC").unwrap_or_else(|| "cc".into()))
        .args(["-std=c17", "-shared", "-fPIC", "-Wl,-z,defs"])
        .arg(&adapter)
        .args(flags.split_whitespace())
        .arg("-o")
        .arg(&library)
        .status()
        .expect("compile the extracted listing");
    assert!(status.success(), "build {name} display listing probe");
    CString::new(library.as_os_str().as_encoded_bytes()).expect("C fixture pathname")
}

struct Probe {
    library: Handle,
    new: New,
    free: Free,
    apply: Apply,
    list: Listing,
}

impl Probe {
    fn load(path: &CStr) -> Self {
        // SAFETY: Both libraries were built from the trusted exact-source adapters.
        unsafe {
            let library = dlopen(path.as_ptr(), 2);
            assert!(!library.is_null());
            let get = |symbol: &CStr| {
                let address = dlsym(library, symbol.as_ptr());
                assert!(!address.is_null());
                address
            };
            Self {
                library,
                new: mem::transmute::<Handle, New>(get(c"probe_new")),
                free: mem::transmute::<Handle, Free>(get(c"probe_free")),
                apply: mem::transmute::<Handle, Apply>(get(c"probe_apply")),
                list: mem::transmute::<Handle, Listing>(get(c"probe_list")),
            }
        }
    }
}

impl Drop for Probe {
    fn drop(&mut self) {
        // SAFETY: All probe objects are freed before the loader handle is closed.
        unsafe { dlclose(self.library) };
    }
}

fn check(original: &Probe, fork: &Probe) {
    let mut seed = SEED;
    // SAFETY: Both synthetic displays, their embedded windows and outputs live
    // for the whole sample and the ops table is statically available to C.
    unsafe {
        for _ in 0..LIFETIMES {
            let archived = (original.new)(&OPS);
            let candidate = (fork.new)(&OPS);
            for _ in 0..ACTIONS {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                let action = (seed % 5) as u32;
                let index = (seed >> 8) as u32 % WINDOW_COUNT as u32;
                let argument = (seed >> 32) as u32;
                (original.apply)(archived, action, index, argument);
                (fork.apply)(candidate, action, index, argument);
                for flags in 0..4 {
                    let mut expected = [0; WINDOW_COUNT];
                    let mut listed = [0; WINDOW_COUNT];
                    let count = (original.list)(archived, flags, expected.as_mut_ptr());
                    assert_eq!((fork.list)(candidate, flags, listed.as_mut_ptr()), count);
                    assert_eq!(listed, expected, "listing flags {flags:#b}");
                }
            }
            (original.free)(archived);
            (fork.free)(candidate);
        }
    }
}

fn main() {
    let output = Command::new("git")
        .args(["show", &format!("{REFERENCE}:src/core/display.c")])
        .output()
        .expect("read the pinned C source");
    assert!(output.status.success());
    let original = std::str::from_utf8(&output.stdout).expect("UTF-8 C source");
    let fork = fs::read_to_string("mutter/src/core/display.c").expect("read GR8 display source");
    let flags = Command::new("pkg-config")
        .args(["--cflags", "--libs", "glib-2.0"])
        .output()
        .expect("find GLib development files");
    assert!(flags.status.success());
    let flags = std::str::from_utf8(&flags.stdout).expect("UTF-8 compiler flags");
    let directory = Path::new("build/display-wayland-window-parity");
    fs::create_dir_all(directory).expect("prepare fixture directory");
    let original = Probe::load(&fixture(directory, "original", original, flags));
    let fork = Probe::load(&fixture(directory, "fork", &fork, flags));
    check(&original, &fork);
    println!(
        "{} mixed-registry listings matched Mutter 51.1 (seed {SEED:#x})",
        LIFETIMES * ACTIONS * 4
    );
}

const HEADER: &str = r#"
#include <glib.h>
#define HAVE_XWAYLAND 1
#define WINDOW_COUNT 24u
#define HALF (WINDOW_COUNT / 2u)
typedef enum {
  META_LIST_INCLUDE_OVERRIDE_REDIRECT = 1u << 0,
  META_LIST_SORTED = 1u << 1,
} MetaListWindowsFlags;
typedef struct {
  guint index;
  gboolean valid, unmanaging, override_redirect;
  guint32 user_time;
} MetaWindow;
typedef struct { GHashTable *xids; } MetaX11Display;
typedef struct {
  MetaWindow windows[WINDOW_COUNT];
  MetaX11Display x11, *x11_display;
#ifdef FORK
  gpointer wayland_windows;
#else
  GHashTable *wayland_windows;
#endif
} MetaDisplay;
typedef GSList *(*Prepend)(MetaWindow *const *, gsize, GSList *, MetaListWindowsFlags);
typedef struct {
  gpointer (*new)(void);
  void (*free)(gpointer);
  void (*register_window)(gpointer, MetaWindow *);
  void (*unregister_window)(gpointer, MetaWindow *);
  GSList *(*prepend)(gpointer, GSList *, MetaListWindowsFlags, Prepend);
} RustOps;
#ifdef FORK
typedef MetaDisplay MetaDisplayPrivate;
#define meta_display_get_instance_private(display) (display)
static const RustOps *ops;
static void meta_x11_display_foreach_x_window(MetaX11Display *display, GHFunc visit, gpointer data) {
  g_hash_table_foreach(display->xids, visit, data);
}
#define gr8_display_wayland_windows_register ops->register_window
#define gr8_display_wayland_windows_unregister ops->unregister_window
#define gr8_display_wayland_windows_prepend ops->prepend
#endif
#define META_IS_WINDOW(window) ((window) && (window)->valid)
static guint32 meta_window_get_user_time(MetaWindow *window) { return window->user_time; }
"#;

const BODY: &str = r#"
MetaDisplay *probe_new(const RustOps *provided) {
  MetaDisplay *display = g_new0(MetaDisplay, 1);
  for (guint index = 0; index < WINDOW_COUNT; index++) {
    display->windows[index].index = index;
    display->windows[index].valid = TRUE;
  }
  display->x11_display = &display->x11;
  display->x11.xids = g_hash_table_new(NULL, NULL);
#ifdef FORK
  ops = provided;
  display->wayland_windows = ops->new();
#else
  display->wayland_windows = g_hash_table_new(NULL, NULL);
#endif
  return display;
}

void probe_free(MetaDisplay *display) {
#ifdef FORK
  ops->free(display->wayland_windows);
#else
  g_hash_table_destroy(display->wayland_windows);
#endif
  g_hash_table_destroy(display->x11.xids);
  g_free(display);
}

void probe_apply(MetaDisplay *display, guint action, guint index, guint argument) {
  /* The first half represents Wayland. Multiple XIDs can refer to each window
   * in the second half, for example when it has a corresponding X11 frame. */
  gpointer xid = GUINT_TO_POINTER(argument % WINDOW_COUNT + 1);
  switch (action) {
  case 0: meta_display_register_wayland_window(display, &display->windows[index % HALF]); break;
  case 1: meta_display_unregister_wayland_window(display, &display->windows[index % HALF]); break;
  case 2: g_hash_table_insert(display->x11.xids, xid, &display->windows[HALF + index % HALF]); break;
  case 3: g_hash_table_remove(display->x11.xids, xid); break;
  case 4:
    display->windows[index].valid = !!(argument & 1u);
    display->windows[index].unmanaging = !!(argument & 2u);
    display->windows[index].override_redirect = !!(argument & 4u);
    display->windows[index].user_time = (argument >> 3) % 4u;
    break;
  }
}

gsize probe_list(MetaDisplay *display, MetaListWindowsFlags flags, guint *order) {
  GSList *windows = meta_display_list_windows(display, flags);
  gsize count = 0;
  for (GSList *link = windows; link; link = link->next) {
    MetaWindow *window = link->data;
    g_assert(count < WINDOW_COUNT);
    order[count++] = window->index;
  }
  g_slist_free(windows);
  return count;
}
"#;
