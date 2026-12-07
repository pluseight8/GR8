// SPDX-License-Identifier: GPL-2.0-or-later

//! Compares modal transient selection against the pinned Mutter C implementation.

use std::ffi::{CStr, CString, c_char, c_int, c_uint, c_void};
use std::fs;
use std::path::Path;
use std::process::Command;

const REFERENCE: &str = "9134e3a5869ce232bf95b77519005865747ba603";
const SEED: u64 = 0x7de9_ddc8_2635_6160;
const CASES: u32 = 4096;
const WINDOWS: usize = 16;

#[derive(Debug)]
#[repr(C)]
struct Input {
    parents: [c_uint; WINDOWS],
    types: [c_uint; WINDOWS],
    order: [c_uint; WINDOWS],
    root: c_uint,
    count: c_uint,
}

type Probe = unsafe extern "C" fn(*const Input) -> c_uint;

// SAFETY: Linux loader ABI. Probe symbols are used only while loaded.
#[link(name = "dl")]
unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlerror() -> *const c_char;
    fn dlclose(handle: *mut c_void) -> c_int;
}

fn write_adapter(path: &Path, source: &str, name: &str, start: &str) {
    let (_, functions) = source.split_once(start).expect("modal selector");
    let (functions, _) = functions
        .split_once("static gboolean\nmeta_window_transient_can_focus")
        .expect("backend predicate follows selector");
    fs::write(
        path,
        format!("#define run_probe {name}_probe\n{HEADER}{start}{functions}{BODY}"),
    )
    .expect("write fixture in ignored build directory");
}

struct Generator(u64);

impl Generator {
    fn next(&mut self, bound: u32) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % u64::from(bound)) as u32
    }

    fn input(&mut self) -> Input {
        let mut order = std::array::from_fn(|i| i as u32 + 1);
        for i in (1..WINDOWS).rev() {
            order.swap(i, self.next(i as u32 + 1) as usize);
        }
        Input {
            parents: std::array::from_fn(|i| self.next(i as u32 + 1)),
            types: std::array::from_fn(|_| u32::from(self.next(4) != 0)),
            order,
            root: self.next(WINDOWS as u32) + 1,
            count: self.next(WINDOWS as u32 + 1),
        }
    }
}

fn prepare() -> CString {
    let directory = Path::new("build/modal-focus-parity");
    fs::create_dir_all(directory).expect("prepare ignored build directory");
    let reference = Command::new("git")
        .args(["show", &format!("{REFERENCE}:src/core/window.c")])
        .output()
        .expect("git source");
    assert!(reference.status.success());
    write_adapter(
        &directory.join("modal-original.c"),
        &String::from_utf8(reference.stdout).expect("source"),
        "original",
        "static MetaWindow*\nget_modal_transient",
    );
    write_adapter(
        &directory.join("modal-fork.c"),
        &fs::read_to_string("mutter/src/core/window.c").expect("GR8 source"),
        "fork",
        "G_STATIC_ASSERT (sizeof (GSList) == 2 * sizeof (gpointer));",
    );
    let flags = Command::new("pkg-config")
        .args(["--cflags", "--libs", "gobject-2.0"])
        .output()
        .expect("locate GLib");
    assert!(flags.status.success());
    let flags = std::str::from_utf8(&flags.stdout).expect("GLib flags are UTF-8");
    let mtk = fs::canonicalize("build/original/mtk/mtk").expect("build pinned Mutter first");
    let object = std::env::var_os("GR8_PLACEMENT_OBJECT")
        .unwrap_or_else(|| "build/mutter/src/gr8-placement.o".into());
    let library = directory.join("fixture.so");
    let compiler = std::env::var_os("CC").unwrap_or_else(|| "cc".into());
    assert!(
        Command::new(compiler)
            .args(["-std=c17", "-O2", "-shared", "-fPIC", "-Wl,-z,defs"])
            .arg(directory.join("modal-original.c"))
            .arg(directory.join("modal-fork.c"))
            .arg(object)
            .arg(format!("-L{}", mtk.display()))
            .arg(format!("-Wl,-rpath,{}", mtk.display()))
            .args(["-lmutter-mtk-51", "-lm"])
            .args(flags.split_whitespace())
            .arg("-o")
            .arg(&library)
            .status()
            .expect("compile pin and fork")
            .success()
    );
    let symbols = Command::new("nm")
        .args(["-D", "--defined-only"])
        .arg(&library)
        .output()
        .expect("dynamic symbols");
    assert!(symbols.status.success());
    assert!(
        !String::from_utf8(symbols.stdout)
            .expect("symbols")
            .contains("gr8_modal_transient")
    );

    CString::new(library.as_os_str().as_encoded_bytes()).expect("shared library path")
}

fn main() {
    let library = prepare();
    // SAFETY: The path is NUL-terminated.
    let handle = unsafe { dlopen(library.as_ptr(), 2) };
    if handle.is_null() {
        // SAFETY: Failed dlopen leaves a diagnostic valid until the next call.
        panic!("open probe: {:?}", unsafe { CStr::from_ptr(dlerror()) });
    }
    let load = |name: &CStr| {
        // SAFETY: The loaded fixture contains a matching function.
        let symbol = unsafe { dlsym(handle, name.as_ptr()) };
        assert!(!symbol.is_null());
        // SAFETY: Both named entry points implement Probe.
        unsafe { std::mem::transmute::<*mut c_void, Probe>(symbol) }
    };
    let original = load(c"original_probe");
    let fork = load(c"fork_probe");
    let mut random = Generator(SEED);
    for _ in 0..CASES {
        let input = random.input();
        // SAFETY: The initialized input is live for both independent fixtures.
        unsafe { assert_eq!(original(&input), fork(&input), "{input:?}") };
    }
    // SAFETY: All probe calls are complete.
    assert_eq!(unsafe { dlclose(handle) }, 0);
    println!("{CASES} modal trees matched pin (seed {SEED:#x}), dispatch symbol hidden");
}

const HEADER: &str = r#"
#include <glib.h>
typedef struct {
  guint parents[16], types[16], order[16], root, count;
} Input;
typedef struct _MetaWindow MetaWindow;
struct _MetaWindow {
  gpointer display;
  MetaWindow *transient_for;
  guint type, id;
};
static inline MetaWindow *meta_window_get_transient_for (MetaWindow *window) {
  return window->transient_for;
}
enum { META_LIST_DEFAULT, META_WINDOW_MODAL_DIALOG };
static const Input *input;
static MetaWindow windows[17];
static GSList *meta_display_list_windows (gpointer display, guint kind)
{
  GSList *list = NULL;
  for (guint i = input->count; i > 0; i--)
    list = g_slist_prepend (list, &windows[input->order[i - 1]]);
  return list;
}
"#;

const BODY: &str = r#"
guint run_probe (const Input *test)
{
  input = test;
  for (guint i = 1; i < G_N_ELEMENTS (windows); i++)
    {
      guint parent = input->parents[i - 1];
      windows[i] = (MetaWindow) {
        .transient_for = parent ? &windows[parent] : NULL,
        .type = input->types[i - 1],
        .id = i,
      };
    }
  MetaWindow *target = get_modal_transient (&windows[input->root]);
  return target ? target->id : 0;
}
"#;
