// SPDX-License-Identifier: GPL-2.0-or-later

//! Compares display repaint registration with the pinned Mutter C implementation.

use std::{
    ffi::{CString, c_char, c_int, c_uint, c_void},
    fs, mem,
    path::Path,
    process::Command,
};

#[path = "../mutter/src/core/display-repaint-laters.rs"]
mod owner;

const REFERENCE: &str = "9134e3a5869ce232bf95b77519005865747ba603";
const SEED: u64 = 0x7d04_4c1b_1736_c3e9;
const SEQUENCES: usize = 1_024;
const ACTIONS: usize = 48;

#[repr(C)]
struct Display {
    workarea: u32,
    fullscreen: u32,
    trace: [u32; 128],
    length: u32,
    id: u32,
    nested: u32,
}

impl Display {
    fn new() -> Self {
        Self {
            workarea: 0,
            fullscreen: 0,
            trace: [0; 128],
            length: 0,
            id: 1,
            nested: 0,
        }
    }

    fn emit(&mut self, step: u32) {
        self.trace[self.length as usize] = step;
        self.length += 1;
    }
}

#[link(name = "dl")]
unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlclose(handle: *mut c_void) -> c_int;
    fn gr8_display_repaint_laters_init(storage: *mut [u32; 2]);
    fn gr8_display_repaint_laters_finalize(storage: *mut [u32; 2]);
    fn gr8_display_repaint_laters_queue(
        storage: *const [u32; 2],
        phase: c_int,
        data: *mut Display,
        schedule: unsafe extern "C" fn(*mut Display) -> c_uint,
    ) -> c_int;
    fn gr8_display_repaint_laters_consume(storage: *const [u32; 2], phase: c_int);
    fn gr8_display_repaint_laters_cancel(
        storage: *const [u32; 2],
        data: *mut Display,
        remove: unsafe extern "C" fn(*mut Display, c_uint),
    );
}

fn grab<'a>(s: &'a str, begin: &str, end: &str) -> &'a str {
    let a = s.find(begin).unwrap();
    let b = s[a..].find(end).unwrap();
    &s[a..a + b]
}

fn fixture() -> CString {
    let source = Command::new("git")
        .args(["show", &format!("{REFERENCE}:src/core/display.c")])
        .output()
        .expect("read pinned Mutter sources");
    assert!(source.status.success(), "find pinned Mutter display.c");
    let source = std::str::from_utf8(&source.stdout).expect("UTF-8 C source");
    let workarea = grab(
        source,
        "static gboolean\nset_work_area_later_func",
        "static void\nclassify_window_monitor_coverage",
    );
    let fullscreen = grab(
        source,
        "void\nmeta_display_queue_check_fullscreen",
        "int\nmeta_display_get_monitor_index_for_rect",
    );
    let close = grab(
        source,
        "  if (display->work_area_later != 0)",
        "  /* Stop caring about events */",
    );
    let fullscreen_dispatch = grab(
        source,
        "  display->check_fullscreen_later = 0;\n\n  logical_monitors",
        "\n\n  logical_monitors",
    );
    let src = format!(
        r#"
#include <stdint.h>
typedef unsigned int guint;
typedef int gboolean;
typedef struct Display {{ guint work_area_later, check_fullscreen_later, trace[128], length, id, nested; }} Display;
typedef Display MetaDisplay;
typedef Display MetaLaters;
typedef gboolean (*GSourceFunc) (MetaDisplay *);
#define FALSE 0
#define NULL 0
#define WORKAREAS_CHANGED 1
#define META_LATER_BEFORE_REDRAW 0
#define META_LATER_CHECK_FULLSCREEN 1
#define meta_topic(...) do {{}} while (0)
#define meta_compositor_get_laters(id) display
#define display_signals (&signals[0])
static guint signals[] = {{0, 0}};
static void write_trace(Display *d, guint item) {{ d->trace[d->length++] = item; }}
static guint meta_laters_add (MetaLaters *d, int when, GSourceFunc f, Display *data, void *cleanup) {{
  write_trace(d, 0x10000 | (when << 12) | d->id);
  return d->id++;
}}
static void meta_laters_remove (MetaLaters *d, guint id) {{ write_trace(d, 0x30000 | id); }}
void meta_display_queue_workarea_recalc(MetaDisplay *display);
static void g_signal_emit(Display *d, guint signal, guint detail) {{
  write_trace(d, 0x20000);
  if (d->nested) meta_display_queue_workarea_recalc(d);
}}
static gboolean check_fullscreen_func(MetaDisplay *display) {{
{fullscreen_dispatch}
  write_trace(display, 0x21000);
  return FALSE;
}}
{workarea}
{fullscreen}
void reference(Display *display, guint action) {{
  MetaLaters *laters = display;
  switch (action) {{
    case 0: meta_display_queue_workarea_recalc(display); break;
    case 1: meta_display_queue_check_fullscreen(display); break;
    case 2:
      display->nested = 1;
      if (display->work_area_later) set_work_area_later_func(display);
      break;
    case 3: if (display->check_fullscreen_later) check_fullscreen_func(display); break;
    case 4:
{close}
      display->work_area_later = 0;
      display->check_fullscreen_later = 0;
      break;
  }}
}}
"#
    );
    let directory = Path::new("build/display-repaint-laters-parity");
    fs::create_dir_all(directory).expect("create the fixture build directory");
    let adapter = directory.join("reference.c");
    let library = directory.join("reference.so");
    fs::write(&adapter, src).expect("write the extracted reference adapter");
    let cc = std::env::var_os("CC").unwrap_or_else(|| "cc".into());
    let status = Command::new(cc)
        .args(["-std=c17", "-shared", "-fPIC", "-Wl,-z,defs"])
        .arg(adapter)
        .arg("-o")
        .arg(&library)
        .status()
        .expect("compile the extracted reference adapter");
    assert!(status.success());
    CString::new(library.as_os_str().as_encoded_bytes()).expect("write a C pathname")
}

unsafe extern "C" fn schedule_workarea(d: *mut Display) -> u32 {
    // SAFETY: The FFI caller passes this case's live display.
    unsafe { schedule(d, 0) }
}

unsafe extern "C" fn schedule_fullscreen(d: *mut Display) -> u32 {
    // SAFETY: The FFI caller passes this case's live display.
    unsafe { schedule(d, 1) }
}

unsafe fn schedule(d: *mut Display, phase: u32) -> u32 {
    // SAFETY: The schedule callback's pointer identifies the current case.
    let d = unsafe { &mut *d };
    let id = d.id;
    d.emit(0x10000 | (phase << 12) | id);
    d.id += 1;
    id
}

unsafe extern "C" fn remove(d: *mut Display, id: u32) {
    // SAFETY: The teardown callback's pointer identifies the current case.
    unsafe { &mut *d }.emit(0x30000 | id);
}

fn main() {
    let path = fixture();
    // SAFETY: The freshly compiled trusted fixture matches the declared ABI.
    unsafe {
        let handle = dlopen(path.as_ptr(), 2);
        assert!(!handle.is_null());
        let symbol = dlsym(handle, c"reference".as_ptr());
        assert!(!symbol.is_null());
        let reference: unsafe extern "C" fn(*mut Display, u32) = mem::transmute(symbol);
        let mut seed = SEED;
        for _ in 0..SEQUENCES {
            let mut original = Display::new();
            let mut rust = Display::new();
            let mut state = [0; 2];
            gr8_display_repaint_laters_init(&mut state);
            for _ in 0..ACTIONS {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                let action = (seed % 4) as u32;
                let work_pending = original.workarea != 0;
                let fullscreen_pending = original.fullscreen != 0;
                reference(&mut original, action);
                match action {
                    0 => assert_eq!(
                        gr8_display_repaint_laters_queue(&state, 0, &mut rust, schedule_workarea),
                        c_int::from(!work_pending)
                    ),
                    1 => assert_eq!(
                        gr8_display_repaint_laters_queue(&state, 1, &mut rust, schedule_fullscreen),
                        c_int::from(!fullscreen_pending)
                    ),
                    2 if work_pending => {
                        gr8_display_repaint_laters_consume(&state, 0);
                        rust.emit(0x20000);
                        assert_eq!(
                            gr8_display_repaint_laters_queue(
                                &state,
                                0,
                                &mut rust,
                                schedule_workarea
                            ),
                            1
                        );
                    }
                    3 if fullscreen_pending => {
                        gr8_display_repaint_laters_consume(&state, 1);
                        rust.emit(0x21000);
                    }
                    _ => {}
                }
                assert_eq!(original.length, rust.length);
                assert_eq!(original.trace, rust.trace);
            }
            reference(&mut original, 4);
            gr8_display_repaint_laters_cancel(&state, &mut rust, remove);
            assert_eq!(original.length, rust.length);
            assert_eq!(original.trace, rust.trace);
            gr8_display_repaint_laters_finalize(&mut state);
        }
        dlclose(handle);
    }
    println!(
        "{SEQUENCES} sequences of {ACTIONS} actions matched Mutter 51.1 repaint registration, nested publication and close (seed {SEED:#x})"
    );
}
