// SPDX-License-Identifier: GPL-2.0-or-later

//! Compare managed XID routing and the X11 display's teardown enumeration.

use std::{
    ffi::{CString, c_char, c_int, c_ulong, c_void},
    fs, mem,
    path::Path,
    process::Command,
    ptr,
};

const PIN: &str = "9134e3a5869ce232bf95b77519005865747ba603";
const SEED: u64 = 0xb36a_230f_7e82_1e19;
const STEPS: usize = 4096;
type Handle = *mut c_void;

#[repr(C)]
struct List {
    data: Handle,
    next: *mut List,
    previous: *mut List,
}

// SAFETY: Linux dynamic loader and GLib GList ABI.
#[link(name = "dl")]
#[link(name = "glib-2.0")]
unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> Handle;
    fn dlsym(handle: Handle, name: *const c_char) -> Handle;
    fn dlclose(handle: Handle) -> c_int;
    fn g_list_free(list: *mut List);
}

struct Registry {
    new: unsafe extern "C" fn() -> Handle,
    free: unsafe extern "C" fn(Handle),
    register: unsafe extern "C" fn(Handle, *const c_ulong, Handle) -> c_int,
    unregister: unsafe extern "C" fn(Handle, c_ulong) -> c_int,
    lookup: unsafe extern "C" fn(Handle, c_ulong) -> Handle,
    values: unsafe extern "C" fn(Handle) -> *mut List,
}

fn archive(path: &str) -> String {
    let output = Command::new("git")
        .args(["show", &format!("{PIN}:{path}")])
        .output()
        .expect("read pinned Mutter sources");
    assert!(output.status.success());
    String::from_utf8(output.stdout).expect("UTF-8 C source")
}

fn fixture() -> CString {
    let original = archive("src/x11/meta-x11-display.c");
    let (_, operations) = original
        .split_once("MetaWindow *\nmeta_x11_display_lookup_x_window")
        .unwrap();
    let (operations, _) = operations
        .split_once("MetaSyncCounter *\nmeta_x11_display_lookup_sync_alarm")
        .unwrap();
    let utility = archive("src/core/util.c");
    let (_, keys) = utility
        .split_once("gint\nmeta_unsigned_long_equal")
        .unwrap();
    let (keys, _) = keys
        .split_once("const char*\nmeta_gravity_to_string")
        .unwrap();
    let dir = Path::new("build/x11-managed-xids-parity");
    fs::create_dir_all(dir).expect("create fixture directory");
    let source = dir.join("fixture.c");
    let library = dir.join("fixture.so");
    fs::write(
        &source,
        format!("{HEADER}gint\nmeta_unsigned_long_equal{keys}MetaWindow *\nmeta_x11_display_lookup_x_window{operations}{ADAPTER}"),
    )
    .expect("write fixture");
    let flags = Command::new("pkg-config")
        .args(["--cflags", "--libs", "glib-2.0"])
        .output()
        .expect("find GLib flags");
    assert!(flags.status.success());
    let flags = std::str::from_utf8(&flags.stdout).expect("UTF-8 GLib flags");
    assert!(
        Command::new(std::env::var_os("CC").unwrap_or_else(|| "cc".into()))
            .args([
                "-std=c17",
                "-fPIC",
                "-shared",
                "-Wall",
                "-Wextra",
                "-Werror",
                "-fvisibility=hidden",
                "-Wl,--exclude-libs,ALL",
                "-Wl,--gc-sections",
                "-Wl,-z,defs"
            ])
            .arg(source)
            .arg("build/mutter/src/libgr8-workarea.a")
            .args(flags.split_whitespace())
            .arg("-o")
            .arg(&library)
            .status()
            .expect("link pinned fixture with the production archive")
            .success()
    );
    CString::new(library.as_os_str().as_encoded_bytes()).expect("fixture pathname")
}

unsafe fn values(head: *mut List) -> Vec<Handle> {
    let mut out = Vec::new();
    let mut node = head;
    // SAFETY: Each node belongs to this freshly allocated GLib list.
    while let Some(entry) = unsafe { node.as_ref() } {
        out.push(entry.data);
        node = entry.next;
    }
    // SAFETY: Free the nodes only. The test owns the borrowed window values.
    unsafe { g_list_free(head) };
    out
}

fn compare(original: Registry, port: Registry) {
    let mut storage = [0u8; 12];
    let windows = std::array::from_fn::<_, 12, _>(|i| ptr::from_mut(&mut storage[i]).cast());
    let mut keys = std::array::from_fn::<_, 96, _>(|i| {
        let word = i as c_ulong;
        if i < 48 && c_ulong::BITS > 32 {
            // These distinct XIDs collide under Mutter's LP64 hash.
            word | word.wrapping_shl(32)
        } else {
            word.wrapping_mul(0x9e37_79b9)
        }
    });
    keys[..3].copy_from_slice(&[0, c_ulong::MAX - 1, c_ulong::MAX]);
    let mut seed = SEED;

    // SAFETY: The keys and mock windows have stable storage until both maps
    // are destroyed. The production registry sees ordinary non-null values.
    unsafe {
        let archived = (original.new)();
        let candidate = (port.new)();
        assert!(!archived.is_null() && !candidate.is_null());

        // Three client/frame/user-time aliases survive ordered enumeration.
        for key in &keys[..3] {
            assert_ne!((original.register)(archived, key, windows[0]), 0);
            assert_ne!((port.register)(candidate, key, windows[0]), 0);
        }
        assert_eq!(values((original.values)(archived)), [windows[0]; 3]);
        assert_eq!(values((port.values)(candidate)), [windows[0]; 3]);
        assert_eq!((original.register)(archived, &keys[0], windows[1]), 0);
        assert_eq!((port.register)(candidate, &keys[0], windows[1]), 0);
        assert_eq!((original.unregister)(archived, keys[3]), 0);
        assert_eq!((port.unregister)(candidate, keys[3]), 0);
        assert_eq!((port.lookup)(candidate, keys[0]), windows[0]);
        for step in 0..STEPS {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            let key = &keys[(seed >> 8) as usize % keys.len()];
            let window = windows[(seed >> 16) as usize % windows.len()];
            if step % 128 == 0 {
                // Grow through several GLib bucket sizes and shrink again.
                for (i, key) in keys.iter().enumerate() {
                    let window = windows[i % windows.len()];
                    assert_eq!(
                        (original.register)(archived, key, window),
                        (port.register)(candidate, key, window)
                    );
                }
            }
            if step % 128 == 64 {
                for &key in keys.iter().rev() {
                    assert_eq!(
                        (original.unregister)(archived, key),
                        (port.unregister)(candidate, key)
                    );
                }
            }
            match seed % 3 {
                0 => assert_eq!(
                    (original.register)(archived, key, window),
                    (port.register)(candidate, key, window)
                ),
                1 => assert_eq!(
                    (original.unregister)(archived, *key),
                    (port.unregister)(candidate, *key)
                ),
                _ => {}
            }
            for &key in &keys {
                assert_eq!(
                    (original.lookup)(archived, key),
                    (port.lookup)(candidate, key),
                    "step {step}, XID {key:#x}"
                );
            }
            assert_eq!(
                values((original.values)(archived)),
                values((port.values)(candidate)),
                "enumeration order at step {step}"
            );
        }
        (original.free)(archived);
        (port.free)(candidate);
    }
}

fn main() {
    let path = fixture();
    // SAFETY: Both sets of symbols implement the same fixture ABI. Nothing
    // inside either registry remains live after returning from compare.
    unsafe {
        let library = dlopen(path.as_ptr(), 2);
        assert!(!library.is_null());
        let load = |name| {
            let symbol = |suffix| {
                let name = CString::new(format!("{name}_{suffix}")).unwrap();
                let address = dlsym(library, name.as_ptr());
                assert!(!address.is_null(), "missing {}", name.to_string_lossy());
                address
            };
            Registry {
                new: mem::transmute::<Handle, unsafe extern "C" fn() -> Handle>(symbol("new")),
                free: mem::transmute::<Handle, unsafe extern "C" fn(Handle)>(symbol("free")),
                register: mem::transmute::<
                    Handle,
                    unsafe extern "C" fn(Handle, *const c_ulong, Handle) -> c_int,
                >(symbol("register")),
                unregister: mem::transmute::<Handle, unsafe extern "C" fn(Handle, c_ulong) -> c_int>(
                    symbol("unregister"),
                ),
                lookup: mem::transmute::<Handle, unsafe extern "C" fn(Handle, c_ulong) -> Handle>(
                    symbol("lookup"),
                ),
                values: mem::transmute::<Handle, unsafe extern "C" fn(Handle) -> *mut List>(
                    symbol("values"),
                ),
            }
        };
        compare(load("original"), load("port"));
        assert_eq!(dlclose(library), 0);
    }
    println!("{STEPS} X11 managed XID traces matched Mutter 51.1 (seed {SEED:#x})");
}

const HEADER: &str = r#"
#include <glib.h>
typedef gulong Window;
typedef void MetaWindow;
typedef struct { GHashTable *xids; } MetaX11Display;
static gboolean rejected;
#undef g_return_if_fail
#define g_return_if_fail(condition) G_STMT_START { if (!(condition)) { rejected = TRUE; return; } } G_STMT_END
#define EXPORT __attribute__((visibility("default")))
"#;

const ADAPTER: &str = r#"
gpointer gr8_x11_xids_new(GHashFunc hash, GEqualFunc equal);
void gr8_x11_xids_free(gpointer registry);
gboolean gr8_x11_xids_register(gpointer registry, Window xid, MetaWindow *window);
gboolean gr8_x11_xids_unregister(gpointer registry, Window xid);
MetaWindow *gr8_x11_xids_lookup(gpointer registry, Window xid);
GList *gr8_x11_xids_values(gpointer registry);

EXPORT MetaX11Display *original_new(void) {
  MetaX11Display *display = g_new (MetaX11Display, 1);
  display->xids = g_hash_table_new (meta_unsigned_long_hash, meta_unsigned_long_equal);
  return display;
}
EXPORT void original_free(MetaX11Display *display) {
  g_hash_table_destroy (display->xids);
  g_free (display);
}
EXPORT gboolean original_register(MetaX11Display *display, Window *xid, MetaWindow *window) {
  rejected = FALSE;
  meta_x11_display_register_x_window (display, xid, window);
  return !rejected;
}
EXPORT gboolean original_unregister(MetaX11Display *display, Window xid) {
  rejected = FALSE;
  meta_x11_display_unregister_x_window (display, xid);
  return !rejected;
}
EXPORT MetaWindow *original_lookup(MetaX11Display *display, Window xid) {
  return meta_x11_display_lookup_x_window (display, xid);
}
EXPORT GList *original_values(MetaX11Display *display) { return g_hash_table_get_values (display->xids); }

EXPORT gpointer port_new(void) { return gr8_x11_xids_new (meta_unsigned_long_hash, meta_unsigned_long_equal); }
EXPORT void port_free(gpointer registry) { gr8_x11_xids_free (registry); }
EXPORT gboolean port_register(gpointer registry, const Window *xid, MetaWindow *window) {
  return gr8_x11_xids_register (registry, *xid, window);
}
EXPORT gboolean port_unregister(gpointer registry, Window xid) { return gr8_x11_xids_unregister (registry, xid); }
EXPORT MetaWindow *port_lookup(gpointer registry, Window xid) { return gr8_x11_xids_lookup (registry, xid); }
EXPORT GList *port_values(gpointer registry) { return gr8_x11_xids_values (registry); }
"#;
