// SPDX-License-Identifier: GPL-2.0-or-later

//! Compare the Rust alarm registry to the exact archived X11 routing operations.

use std::{
    ffi::{CStr, CString, c_int, c_ulong, c_void},
    fs, mem,
    path::Path,
    process::Command,
    ptr,
};

#[path = "../mutter/src/x11/sync-alarms.rs"]
mod registry;

const REFERENCE: &str = "9134e3a5869ce232bf95b77519005865747ba603";
const SEED: u64 = 0x3f61_084b_31d6_bd75;
const LIFETIMES: usize = 32;
const ACTIONS: usize = 512;

type Handle = *mut c_void;
type New = unsafe extern "C" fn() -> Handle;
type Free = unsafe extern "C" fn(Handle);
type Register = unsafe extern "C" fn(Handle, *const c_ulong, Handle) -> c_int;
type Unregister = unsafe extern "C" fn(Handle, c_ulong) -> c_int;
type Lookup = unsafe extern "C" fn(Handle, c_ulong) -> Handle;

// SAFETY: Linux dynamic loader ABI and the private Rust registry's C ABI.
#[link(name = "dl")]
unsafe extern "C" {
    fn dlopen(name: *const std::ffi::c_char, flags: c_int) -> Handle;
    fn dlsym(handle: Handle, name: *const std::ffi::c_char) -> Handle;
    fn dlclose(handle: Handle) -> c_int;

    fn gr8_x11_sync_alarms_new() -> Handle;
    fn gr8_x11_sync_alarms_free(alarms: Handle);
    fn gr8_x11_sync_alarms_register(alarms: Handle, alarm: c_ulong, counter: Handle) -> c_int;
    fn gr8_x11_sync_alarms_unregister(alarms: Handle, alarm: c_ulong) -> c_int;
    fn gr8_x11_sync_alarms_lookup(alarms: Handle, alarm: c_ulong) -> Handle;
}

fn fixture() -> CString {
    let output = Command::new("git")
        .args(["show", &format!("{REFERENCE}:src/x11/meta-x11-display.c")])
        .output()
        .expect("read the pinned C source");
    assert!(output.status.success());
    let source = std::str::from_utf8(&output.stdout).expect("UTF-8 C source");
    let (_, functions) = source
        .split_once("MetaSyncCounter *\nmeta_x11_display_lookup_sync_alarm")
        .expect("start of the pinned XSync index");
    let (functions, _) = functions
        .split_once("MetaX11AlarmFilter *\nmeta_x11_display_add_alarm_filter")
        .expect("end of the pinned XSync index");
    let util = Command::new("git")
        .args(["show", &format!("{REFERENCE}:src/core/util.c")])
        .output()
        .expect("read the pinned GLib key functions");
    assert!(util.status.success());
    let util = std::str::from_utf8(&util.stdout).expect("UTF-8 C source");
    let keys = &util[util
        .find("gint\nmeta_unsigned_long_equal")
        .expect("pinned key functions")..];
    let (keys, _) = keys
        .split_once("const char*\nmeta_gravity_to_string")
        .expect("end of the pinned key functions");
    let directory = Path::new("build/x11-sync-alarms-parity");
    fs::create_dir_all(directory).expect("create fixture directory");
    let source = directory.join("reference.c");
    let output = directory.join("reference.so");
    fs::write(
        &source,
        format!("{HEADER}{keys}MetaSyncCounter *\nmeta_x11_display_lookup_sync_alarm{functions}{ADAPTER}"),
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
    // key. Include equal low words, the zero ID and full native-width aliases.
    let mut keys =
        std::array::from_fn::<_, 32, _>(|index| (index as c_ulong) << (c_ulong::BITS / 2) | 13);
    keys[..3].copy_from_slice(&[0, c_ulong::MAX >> 1, c_ulong::MAX]);
    let mut counters = [0u8; 12];
    let counters = std::array::from_fn::<_, 12, _>(|i| (&raw mut counters[i]).cast());
    let mut seed = SEED;

    // SAFETY: The test pins the key/counter storage until both maps are freed.
    // The adapter and Rust registry are called synchronously on this thread.
    unsafe {
        assert!(gr8_x11_sync_alarms_lookup(ptr::null_mut(), 0).is_null());
        for _ in 0..LIFETIMES {
            let archived = (original.new)();
            let candidate = gr8_x11_sync_alarms_new();
            for _ in 0..ACTIONS {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                let alarm = &keys[(seed >> 8) as usize % keys.len()];
                let target = counters[(seed >> 16) as usize % counters.len()];
                match seed % 3 {
                    0 => assert_eq!(
                        (original.register)(archived, alarm, target),
                        gr8_x11_sync_alarms_register(candidate, *alarm, target),
                    ),
                    1 => assert_eq!(
                        (original.unregister)(archived, *alarm),
                        gr8_x11_sync_alarms_unregister(candidate, *alarm),
                    ),
                    _ => {}
                }
                for &alarm in &keys {
                    assert_eq!(
                        (original.lookup)(archived, alarm),
                        gr8_x11_sync_alarms_lookup(candidate, alarm),
                    );
                }
            }
            (original.free)(archived);
            gr8_x11_sync_alarms_free(candidate);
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
            lookup: mem::transmute::<Handle, Lookup>(get(c"meta_x11_display_lookup_sync_alarm")),
        };
        check(&original);
        dlclose(handle);
    }
    println!(
        "{LIFETIMES} X11 display lifetimes of {ACTIONS} alarm routing operations matched Mutter 51.1 (seed {SEED:#x})"
    );
}

const HEADER: &str = r#"
#include <glib.h>
typedef unsigned long XSyncAlarm;
typedef void MetaSyncCounter;
typedef struct {
  GHashTable *alarms;
  guint rejected;
  guint log_handler;
} MetaX11Display;
"#;

const ADAPTER: &str = r#"
static void record_critical(const gchar *domain, GLogLevelFlags level,
                            const gchar *message, gpointer data) {
  MetaX11Display *display = data;
  display->rejected++;
}

MetaX11Display *original_new(void) {
  MetaX11Display *display = g_new0(MetaX11Display, 1);
  display->alarms = g_hash_table_new(meta_unsigned_long_hash, meta_unsigned_long_equal);
  display->log_handler = g_log_set_handler(NULL, G_LOG_LEVEL_CRITICAL,
                                            record_critical, display);
  return display;
}

void original_free(MetaX11Display *display) {
  g_log_remove_handler(NULL, display->log_handler);
  g_hash_table_destroy(display->alarms);
  g_free(display);
}

gboolean original_register(MetaX11Display *display, XSyncAlarm *alarm, MetaSyncCounter *counter) {
  guint rejected = display->rejected;
  meta_x11_display_register_sync_alarm(display, alarm, counter);
  return display->rejected == rejected;
}

gboolean original_unregister(MetaX11Display *display, XSyncAlarm alarm) {
  guint rejected = display->rejected;
  meta_x11_display_unregister_sync_alarm(display, alarm);
  return display->rejected == rejected;
}
"#;
