// SPDX-License-Identifier: GPL-2.0-or-later

//! Compare the Rust registry to the exact stamp operations from Mutter 51.1.

use std::{
    ffi::{CStr, CString, c_int, c_void},
    fs, mem,
    path::Path,
    process::Command,
    ptr,
};

#[path = "../mutter/src/core/display-window-stamps.rs"]
mod registry;

const REFERENCE: &str = "9134e3a5869ce232bf95b77519005865747ba603";
const SEED: u64 = 0xb301_c1c7_2486_ef4b;
const LIFETIMES: usize = 64;
const ACTIONS: usize = 512;

type Handle = *mut c_void;
type New = unsafe extern "C" fn() -> Handle;
type Free = unsafe extern "C" fn(Handle);
type Register = unsafe extern "C" fn(Handle, *const u64, Handle) -> c_int;
type Unregister = unsafe extern "C" fn(Handle, u64) -> c_int;
type Lookup = unsafe extern "C" fn(Handle, u64) -> Handle;

// SAFETY: Linux dynamic loader ABI and the private Rust registry's C ABI.
#[link(name = "dl")]
unsafe extern "C" {
    fn dlopen(name: *const std::ffi::c_char, flags: c_int) -> Handle;
    fn dlsym(handle: Handle, name: *const std::ffi::c_char) -> Handle;
    fn dlclose(handle: Handle) -> c_int;

    fn gr8_display_window_stamps_new() -> Handle;
    fn gr8_display_window_stamps_free(stamps: Handle);
    fn gr8_display_window_stamps_register(stamps: Handle, stamp: u64, window: Handle) -> c_int;
    fn gr8_display_window_stamps_unregister(stamps: Handle, stamp: u64) -> c_int;
    fn gr8_display_window_stamps_lookup(stamps: Handle, stamp: u64) -> Handle;
}

fn fixture() -> CString {
    let output = Command::new("git")
        .args(["show", &format!("{REFERENCE}:src/core/display.c")])
        .output()
        .expect("read the pinned C source");
    assert!(output.status.success());
    let source = std::str::from_utf8(&output.stdout).expect("UTF-8 C source");
    let (_, functions) = source
        .split_once("MetaWindow*\nmeta_display_lookup_stamp")
        .expect("start of pinned registry");
    let (functions, _) = functions
        .split_once("MetaWindow*\nmeta_display_lookup_stack_id")
        .expect("end of pinned registry");
    let directory = Path::new("build/display-window-stamp-parity");
    fs::create_dir_all(directory).expect("create fixture directory");
    let source = directory.join("reference.c");
    let output = directory.join("reference.so");
    fs::write(
        &source,
        format!("{HEADER}MetaWindow*\nmeta_display_lookup_stamp{functions}{ADAPTER}"),
    )
    .expect("write the pinned adapter");
    let flags = Command::new("pkg-config")
        .args(["--cflags", "--libs", "glib-2.0"])
        .output()
        .expect("locate the original GLib ABI");
    assert!(flags.status.success());
    let flags = std::str::from_utf8(&flags.stdout).expect("UTF-8 compiler flags");
    let status = Command::new(std::env::var_os("CC").unwrap_or_else(|| "cc".into()))
        .args(["-std=c17", "-shared", "-fPIC", "-Wl,-z,defs"])
        .arg(source)
        .args(flags.split_whitespace())
        .arg("-o")
        .arg(&output)
        .status()
        .expect("compile the pinned adapter");
    assert!(status.success());
    CString::new(output.as_os_str().as_encoded_bytes()).expect("C fixture pathname")
}

struct Original {
    new: New,
    free: Free,
    register: Register,
    unregister: Unregister,
    lookup: Lookup,
}

fn check(original: &Original) {
    // The pinned map borrows keys. Give it immutable storage for every live
    // key. Include equal low words, the XID boundary, zero and full-width stamps.
    let mut keys = std::array::from_fn::<_, 32, _>(|index| (index as u64) << 32 | 13);
    keys[..4].copy_from_slice(&[0, u32::MAX.into(), 0x1_0000_0000, u64::MAX]);
    let mut windows = [0u8; 12];
    let windows = std::array::from_fn::<_, 12, _>(|i| (&raw mut windows[i]).cast());
    let mut seed = SEED;

    // SAFETY: The test pins the key/window storage until both maps are freed.
    // The adapter and Rust registry are called synchronously on this thread.
    unsafe {
        assert!(gr8_display_window_stamps_lookup(ptr::null_mut(), 0).is_null());
        for _ in 0..LIFETIMES {
            let archived = (original.new)();
            let candidate = gr8_display_window_stamps_new();
            for _ in 0..ACTIONS {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                let stamp = &keys[(seed >> 8) as usize % keys.len()];
                let target = windows[(seed >> 16) as usize % windows.len()];
                match seed % 3 {
                    0 => assert_eq!(
                        (original.register)(archived, stamp, target),
                        gr8_display_window_stamps_register(candidate, *stamp, target),
                    ),
                    1 => assert_eq!(
                        (original.unregister)(archived, *stamp),
                        gr8_display_window_stamps_unregister(candidate, *stamp),
                    ),
                    _ => {}
                }
                for &stamp in &keys {
                    assert_eq!(
                        (original.lookup)(archived, stamp),
                        gr8_display_window_stamps_lookup(candidate, stamp),
                    );
                }
            }
            (original.free)(archived);
            gr8_display_window_stamps_free(candidate);
        }
    }
}

fn main() {
    let path = fixture();
    // SAFETY: The freshly compiled trusted fixture matches the declared ABI.
    unsafe {
        let handle = dlopen(path.as_ptr(), 2);
        assert!(!handle.is_null());
        let get = |symbol: &CStr| {
            let address = dlsym(handle, symbol.as_ptr());
            assert!(!address.is_null());
            address
        };
        let original = Original {
            new: mem::transmute::<Handle, New>(get(c"original_new")),
            free: mem::transmute::<Handle, Free>(get(c"original_free")),
            register: mem::transmute::<Handle, Register>(get(c"original_register")),
            unregister: mem::transmute::<Handle, Unregister>(get(c"original_unregister")),
            lookup: mem::transmute::<Handle, Lookup>(get(c"meta_display_lookup_stamp")),
        };
        check(&original);
        dlclose(handle);
    }
    println!(
        "{LIFETIMES} display lifetimes of {ACTIONS} stamp operations matched Mutter 51.1 (seed {SEED:#x})"
    );
}

const HEADER: &str = r#"
#include <glib.h>
typedef void MetaWindow;
typedef struct {
  GHashTable *stamps;
  guint rejected;
  guint log_handler;
} MetaDisplay;
"#;

const ADAPTER: &str = r#"
static void record_critical(const gchar *domain, GLogLevelFlags level,
                            const gchar *message, gpointer data) {
  MetaDisplay *display = data;
  display->rejected++;
}

MetaDisplay *original_new(void) {
  MetaDisplay *display = g_new0(MetaDisplay, 1);
  display->stamps = g_hash_table_new(g_int64_hash, g_int64_equal);
  display->log_handler = g_log_set_handler(NULL, G_LOG_LEVEL_CRITICAL,
                                            record_critical, display);
  return display;
}

void original_free(MetaDisplay *display) {
  g_log_remove_handler(NULL, display->log_handler);
  g_hash_table_destroy(display->stamps);
  g_free(display);
}

gboolean original_register(MetaDisplay *display, guint64 *stamp, MetaWindow *window) {
  guint rejected = display->rejected;
  meta_display_register_stamp(display, stamp, window);
  return display->rejected == rejected;
}

gboolean original_unregister(MetaDisplay *display, guint64 stamp) {
  guint rejected = display->rejected;
  meta_display_unregister_stamp(display, stamp);
  return display->rejected == rejected;
}
"#;
