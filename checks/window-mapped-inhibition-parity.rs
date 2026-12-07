// SPDX-License-Identifier: GPL-2.0-or-later

//! Compare nested mapping inhibition and visibility requests with Mutter 51.1.

use std::ffi::{CString, c_int, c_uint, c_void};
use std::fs;
use std::path::Path;
use std::process::Command;

const REFERENCE: &str = "9134e3a5869ce232bf95b77519005865747ba603:src/core/window.c";
const STEPS: usize = 64;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
struct Observation {
    blocked: c_int,
    queued: c_uint,
    rejected: c_uint,
    blocked_at_queue: c_int,
}

// SAFETY: These are the Linux loader functions.
unsafe extern "C" {
    fn dlopen(name: *const std::ffi::c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const std::ffi::c_char) -> *mut c_void;
    fn dlclose(handle: *mut c_void) -> c_int;
}

fn wrappers(source: &str, prefix: &str) -> String {
    [
        ("void", "meta_window_inhibit_mapped", "inhibit"),
        ("void", "meta_window_uninhibit_mapped", "release"),
        ("gboolean", "meta_window_is_mapped_inhibited", "blocked"),
    ]
    .map(|(result, name, suffix)| {
        let start = format!("{result}\n{name} (");
        let body = &source[source.find(&start).expect("find original wrapper")..];
        let end = body.find("\n}\n").expect("find wrapper end") + 3;
        body[..end].replace(name, &format!("{prefix}_{suffix}"))
    })
    .concat()
}

fn compare_library() -> CString {
    let output = Command::new("git")
        .args(["show", REFERENCE])
        .output()
        .expect("read pinned source");
    assert!(output.status.success());
    let original = String::from_utf8(output.stdout).expect("reference source UTF-8");
    let port = fs::read_to_string("mutter/src/core/window.c").expect("read Rust-backed wrappers");
    let directory = Path::new("build/window-mapped-inhibition-parity");
    fs::create_dir_all(directory).expect("create fixture directory");
    let fixture = directory.join("fixture.c");
    let library = directory.join("fixture.so");
    fs::write(
        &fixture,
        format!(
            "{HEADER}{}{}{DRIVER}",
            wrappers(&original, "reference"),
            wrappers(&port, "port")
        ),
    )
    .expect("write fixture");

    let flags = Command::new("pkg-config")
        .args(["--cflags", "--libs", "gobject-2.0"])
        .output()
        .expect("GLib flags");
    assert!(flags.status.success());
    let flags = String::from_utf8(flags.stdout).expect("GLib flags UTF-8");
    let compiler = std::env::var_os("CC").unwrap_or_else(|| "cc".into());
    let object = std::env::var_os("GR8_PLACEMENT_OBJECT")
        .unwrap_or_else(|| "build/mutter/src/gr8-placement.o".into());
    assert!(
        Command::new(compiler)
            .args([
                "-std=c17",
                "-Wall",
                "-Wextra",
                "-Werror",
                "-fPIC",
                "-shared",
                "-Wl,-z,defs"
            ])
            .arg(fixture)
            .arg(object)
            .args(flags.split_whitespace())
            .arg("-lm")
            .arg("-o")
            .arg(&library)
            .status()
            .expect("compile mapping fixture")
            .success()
    );
    CString::new(library.as_os_str().as_encoded_bytes()).expect("fixture library path")
}

fn main() {
    let path = compare_library();
    // SAFETY: The produced library remains loaded throughout all fixture calls.
    let library = unsafe { dlopen(path.as_ptr(), 2) };
    assert!(!library.is_null());
    // SAFETY: The fixture defines the requested NUL-terminated symbol.
    let symbol = unsafe { dlsym(library, c"run_mapping_fixture".as_ptr()) };
    assert!(!symbol.is_null());
    type Probe = unsafe extern "C" fn(c_int, *const u8, c_uint, *mut Observation);
    // SAFETY: The fixture implements the exact Probe signature.
    let probe = unsafe { std::mem::transmute::<*mut c_void, Probe>(symbol) };
    let run = |original, operations: &[u8; STEPS]| {
        let mut output = [Observation::default(); STEPS];
        // SAFETY: Both slices are live and contain STEPS elements.
        unsafe {
            probe(
                original,
                operations.as_ptr(),
                STEPS as c_uint,
                output.as_mut_ptr(),
            )
        };
        output
    };

    let mut random = 0xffc4_a5bf_b985_328du64;
    const CASES: usize = 2048;
    for sequence in 0..CASES {
        let mut operations = std::array::from_fn(|_| {
            random ^= random << 13;
            random ^= random >> 7;
            random ^= random << 17;
            (random % 12) as u8
        });
        // Release without a hold, then observe the first and final nested
        // transitions. Window 1 is queried before and after the latter.
        operations[..9].copy_from_slice(&[4, 0, 0, 4, 9, 4, 9, 8, 4]);
        let reference = run(1, &operations);
        assert_eq!(reference[0].rejected, 1);
        assert_eq!(reference[1].blocked_at_queue, 1);
        assert_eq!(reference[3].queued, 0);
        assert_eq!(reference[4].blocked, 0);
        assert_eq!(reference[5].queued, 1);
        assert_eq!(reference[5].blocked_at_queue, 0);
        assert_eq!(reference[8].rejected, 1);
        assert_eq!(
            run(0, &operations),
            reference,
            "mapping sequence {sequence}"
        );
    }

    // SAFETY: No fixture functions will be called after this point.
    assert_eq!(unsafe { dlclose(library) }, 0);
    println!("{CASES} sequences of {STEPS} mapping and queue operations matched Mutter 51.1");
}

const HEADER: &str = r#"
#include <glib.h>
typedef struct { guint storage; } Gr8MappedInhibition;
enum {
  GR8_MAPPED_RELEASE_INVALID = -1,
  GR8_MAPPED_RELEASE_QUEUE = 1,
};
typedef struct {
  guint mapped_inhibit_count;
  Gr8MappedInhibition mapped_inhibition;
} MetaWindowPrivate;
typedef struct { MetaWindowPrivate priv; } MetaWindow;
typedef struct {
  gboolean blocked;
  guint queued, rejected;
  gboolean blocked_at_queue;
} Observation;
typedef gboolean (*Blocked) (MetaWindow *);
enum { META_QUEUE_CALC_SHOWING = 1 };

void gr8_window_mapped_inhibition_init (Gr8MappedInhibition *);
gboolean gr8_window_mapped_inhibition_acquire (const Gr8MappedInhibition *);
int gr8_window_mapped_inhibition_release (const Gr8MappedInhibition *);
gboolean gr8_window_mapped_inhibition_blocked (const Gr8MappedInhibition *);

static Blocked blocked;
static Observation *current;

static MetaWindowPrivate *meta_window_get_instance_private (MetaWindow *window) {
  return &window->priv;
}

static void meta_window_queue (MetaWindow *window, int kind) {
  g_assert (kind == META_QUEUE_CALC_SHOWING);
  current->queued++;
  current->blocked_at_queue = blocked (window);
}

#undef g_return_if_fail
#define g_return_if_fail(condition) G_STMT_START { if (!(condition)) { current->rejected++; return; } } G_STMT_END
"#;

const DRIVER: &str = r#"
typedef void (*Update) (MetaWindow *);

void run_mapping_fixture (gboolean original, const guint8 *operations, guint len,
                          Observation *observations) {
  MetaWindow windows[4] = { 0 };
  Update acquire = original ? reference_inhibit : port_inhibit;
  Update release = original ? reference_release : port_release;
  blocked = original ? reference_blocked : port_blocked;
  if (!original) {
    for (guint i = 0; i < G_N_ELEMENTS (windows); i++)
      gr8_window_mapped_inhibition_init (&windows[i].priv.mapped_inhibition);
  }
  for (guint i = 0; i < len; i++) {
    MetaWindow *window = &windows[operations[i] % 4];
    current = &observations[i];
    if (operations[i] / 4 == 0)
      acquire (window);
    else if (operations[i] / 4 == 1)
      release (window);
    current->blocked = blocked (window);
  }
}
"#;
