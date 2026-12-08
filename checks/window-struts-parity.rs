// SPDX-License-Identifier: GPL-2.0-or-later

//! Compare the archived X11 strut decoder, order and invalidation result.

use std::ffi::{CString, c_char, c_int, c_uint, c_void};
use std::fs;
use std::path::Path;
use std::process::Command;

const PIN: &str = "9134e3a5869ce232bf95b77519005865747ba603:src/x11/window-x11.c";
const STEPS: usize = 24;
const CASES: usize = 512;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
struct Input {
    partial: [c_uint; 12],
    legacy: [c_uint; 4],
    partial_count: c_int,
    legacy_count: c_int,
    scale: c_int,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Observation {
    struts: [[c_int; 5]; 4],
    count: c_uint,
    changed: c_int,
    effects: u64,
}

// SAFETY: Linux dynamic loader signatures.
unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlclose(handle: *mut c_void) -> c_int;
}

fn decoder(source: &str, name: &str) -> String {
    let start = "static gboolean\nmeta_window_x11_update_struts (";
    let tail = &source[source.find(start).expect("find native strut decoder")..];
    let end = tail.find("\n}\n").expect("find decoder end") + 3;
    tail[..end].replace("meta_window_x11_update_struts", name)
}

fn prepare() -> CString {
    let original = Command::new("git")
        .args(["show", PIN])
        .output()
        .expect("read pin");
    assert!(original.status.success());
    let original = String::from_utf8(original.stdout).expect("UTF-8 source");
    let port = fs::read_to_string("mutter/src/x11/window-x11.c").expect("GR8 source");
    let directory = Path::new("build/window-struts-parity");
    fs::create_dir_all(directory).expect("prepare discarded fixture directory");
    let fixture = directory.join("fixture.c");
    let library = directory.join("fixture.so");
    fs::write(
        &fixture,
        format!(
            "{HEADER}{}{}{DRIVER}",
            decoder(&original, "reference_update"),
            decoder(&port, "port_update")
        ),
    )
    .expect("write source-backed fixture");
    let flags = Command::new("pkg-config")
        .args(["--cflags", "--libs", "gobject-2.0"])
        .output()
        .expect("find GLib flags");
    assert!(flags.status.success());
    let flags = String::from_utf8(flags.stdout).expect("UTF-8 build flags");
    let mtk = fs::canonicalize("build/original/mtk/mtk").expect("build pinned Mutter first");
    let compiler = std::env::var_os("CC").unwrap_or_else(|| "cc".into());
    assert!(
        Command::new(compiler)
            .args([
                "-std=c17",
                "-Wall",
                "-Wextra",
                "-Werror",
                "-fPIC",
                "-shared",
                "-Wl,--exclude-libs,ALL,--gc-sections,-z,defs"
            ])
            .arg(fixture)
            .arg("build/mutter/src/libgr8-workarea.a")
            .arg("build/original/src/libmutter-51.so.0.0.0.p/core_boxes.c.o")
            .arg(format!("-L{}", mtk.display()))
            .arg(format!("-Wl,-rpath,{}", mtk.display()))
            .args(flags.split_whitespace())
            .args(["-lmutter-mtk-51", "-lm", "-o"])
            .arg(&library)
            .status()
            .expect("compile source comparison")
            .success()
    );
    CString::new(library.as_os_str().as_encoded_bytes()).expect("binary path")
}

fn main() {
    let library = prepare();
    // SAFETY: The fixture path has a terminating NUL.
    let handle = unsafe { dlopen(library.as_ptr(), 2) };
    assert!(!handle.is_null());
    // SAFETY: The opened fixture contains this exact entry point.
    let address = unsafe { dlsym(handle, c"run_strut_fixture".as_ptr()) };
    assert!(!address.is_null());
    type Run = unsafe extern "C" fn(c_int, *const Input, c_uint, *mut Observation);
    // SAFETY: The symbol has the signature exported by DRIVER.
    let run = unsafe { std::mem::transmute::<*mut c_void, Run>(address) };
    let mut random = 0x9523_6742_8205_40fc_u64;
    let mut next = |limit: c_uint| {
        random ^= random << 13;
        random ^= random >> 7;
        random ^= random << 17;
        (random % u64::from(limit)) as c_uint
    };
    for _ in 0..CASES {
        let mut operations = [Input::default(); STEPS];
        for pair in operations.chunks_exact_mut(2) {
            let sides = std::array::from_fn::<_, 4, _>(|_| next(3) * next(50));
            let mut partial = [0; 12];
            partial[..4].copy_from_slice(&sides);
            for range in partial[4..].chunks_exact_mut(2) {
                range[0] = next(800);
                range[1] = range[0] + next(800);
            }
            let operation = Input {
                partial,
                legacy: std::array::from_fn(|_| next(3) * next(200)),
                partial_count: [-1, 0, 9, 12, 12][next(5) as usize],
                legacy_count: [-1, 2, 4, 4][next(4) as usize],
                scale: next(4) as c_int + 1,
            };
            pair.fill(operation);
        }
        let mut original = [Observation::default(); STEPS];
        let mut port = [Observation::default(); STEPS];
        // SAFETY: Each run reads and writes fully initialized slices of length STEPS.
        unsafe {
            run(
                1,
                operations.as_ptr(),
                STEPS as c_uint,
                original.as_mut_ptr(),
            );
            run(0, operations.as_ptr(), STEPS as c_uint, port.as_mut_ptr());
        }
        for (index, (original, port)) in original.iter().zip(&port).enumerate() {
            assert_eq!(original, port, "step {index}: {operations:?}");
            if index % 2 == 1 {
                assert_eq!(port.changed, 0, "an identical update must not invalidate");
            }
        }
    }
    println!("{CASES} sequences of {STEPS} X11 window strut updates matched Mutter 51.1");
    // SAFETY: No fixture functions remain in use.
    assert_eq!(unsafe { dlclose(handle) }, 0);
}

const HEADER: &str = r#"
#include <glib.h>
#include <stdint.h>
typedef unsigned long Window;
typedef struct { guint partial[12], legacy[4]; int partial_count, legacy_count, scale; } Input;
typedef struct { int x, y, width, height; } MtkRectangle;
typedef struct { MtkRectangle rect; guint side; } MetaStrut;
typedef struct { int struts[4][5]; guint count; gboolean changed; guint64 effects; } Observation;
typedef struct { guint64 storage[3]; } StrutOwner;
typedef struct { int atom__NET_WM_STRUT_PARTIAL, atom__NET_WM_STRUT; } MetaX11Display;
typedef struct { MetaX11Display *x11_display; gboolean closing; } MetaDisplay;
typedef struct {
  MetaDisplay *display;
  gboolean override_redirect, unmanaging;
  const char *desc;
  GSList *struts;
  StrutOwner owner;
} MetaWindow;
void gr8_window_struts_init (StrutOwner *);
void gr8_window_struts_finalize (StrutOwner *);
guint64 gr8_window_struts_begin (StrutOwner *);
gboolean gr8_window_struts_finish (StrutOwner *, guint64, const MetaStrut *, gsize);
gsize gr8_window_struts_copy (const StrutOwner *, MetaStrut output[4]);
void gr8_work_area_warning (guint kind, int value) {
  g_error ("Unexpected work-area warning %u: %d", kind, value);
}
G_DEFINE_AUTOPTR_CLEANUP_FUNC (MetaStrut, g_free)
enum { META_SIDE_LEFT = 1, META_SIDE_RIGHT = 2, META_SIDE_TOP = 4, META_SIDE_BOTTOM = 8 };
enum { MTK_ROUNDING_STRATEGY_SHRINK, MTK_ROUNDING_STRATEGY_GROW };
#define META_WINDOW_MAX_STRUTS 4
#define BOX_RIGHT(rect) ((rect).x + (rect).width)
#define BOX_BOTTOM(rect) ((rect).y + (rect).height)
#define meta_topic(...) ((void) 0)
static const Input *input;
static Observation *trace;
static void record (guint event) { trace->effects = trace->effects * 7 + event; }
static Window meta_window_x11_get_xwindow (MetaWindow *window) {
  g_assert_nonnull (window);
  return 42;
}
static gboolean meta_prop_get_cardinal_list (MetaX11Display *display, Window xwindow, int atom,
                                             guint **values, int *length) {
  g_assert_cmpuint (xwindow, ==, 42);
  gboolean partial = atom == display->atom__NET_WM_STRUT_PARTIAL;
  *length = partial ? input->partial_count : input->legacy_count;
  record (partial ? 1 : 2);
  if (*length < 0)
    return FALSE;
  *values = g_memdup2 (partial ? input->partial : input->legacy, *length * sizeof (guint));
  return TRUE;
}
static void meta_window_protocol_to_stage_point (MetaWindow *window, int x, int y,
                                                int *out_x, int *out_y, int rounding) {
  g_assert_nonnull (window);
  record (rounding == MTK_ROUNDING_STRATEGY_GROW ? 3 : 4);
  int bias = rounding == MTK_ROUNDING_STRATEGY_GROW ? input->scale - 1 : 0;
  *out_x = (x + bias) / input->scale;
  if (out_y) *out_y = (y + bias) / input->scale;
}
static void meta_display_get_size (MetaDisplay *display, int *width, int *height) {
  g_assert_nonnull (display);
  record (5);
  *width = 1780;
  *height = 900;
}
static gboolean mtk_rectangle_equal (const MtkRectangle *a, const MtkRectangle *b) {
  return a->x == b->x && a->y == b->y && a->width == b->width && a->height == b->height;
}
static guint64 meta_window_begin_struts (MetaWindow *window) {
  return gr8_window_struts_begin (&window->owner);
}
static gboolean meta_window_finish_struts (MetaWindow *window, guint64 ticket,
                                            const MetaStrut *struts, gsize length) {
  return gr8_window_struts_finish (&window->owner, ticket, struts, length);
}
"#;

const DRIVER: &str = r#"
static void append (const MetaStrut *strut) {
  int *dest = trace->struts[trace->count++];
  dest[0] = strut->rect.x;
  dest[1] = strut->rect.y;
  dest[2] = strut->rect.width;
  dest[3] = strut->rect.height;
  dest[4] = strut->side;
}
void run_strut_fixture (gboolean original, const Input *operations, guint len, Observation *out) {
  MetaX11Display x11 = { 1, 2 };
  MetaDisplay display = { .x11_display = &x11 };
  MetaWindow window = { .display = &display, .desc = "fixture dock" };
  gr8_window_struts_init (&window.owner);
  for (guint i = 0; i < len; i++) {
    input = &operations[i];
    trace = &out[i];
    *trace = (Observation) { 0 };
    trace->changed = original ? reference_update (&window) : port_update (&window);
    if (original) {
      for (GSList *strut = window.struts; strut; strut = strut->next) append (strut->data);
    } else {
      MetaStrut struts[4];
      gsize count = gr8_window_struts_copy (&window.owner, struts);
      for (gsize j = 0; j < count; j++) append (&struts[j]);
    }
  }
  g_slist_free_full (window.struts, g_free);
  gr8_window_struts_finalize (&window.owner);
}
"#;
