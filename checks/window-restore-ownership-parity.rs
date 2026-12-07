// SPDX-License-Identifier: GPL-2.0-or-later
// Compare the saved geometry owner with the Mutter 51.1 native capture paths.

#[allow(dead_code)]
#[path = "../mutter/mtk/mtk/geometry.rs"]
mod geometry;
#[path = "../mutter/src/core/window-state.rs"]
mod window_state;

use geometry::Rectangle;
use std::ffi::{CStr, CString, c_char, c_int, c_uint, c_void};
use std::process::Command;

#[repr(C)]
struct Case {
    before: Rectangle,
    frame: Rectangle,
    ack: Rectangle,
    axes: c_uint,
    mode: c_uint,
    floating: c_int,
    dragging: c_int,
    position: c_int,
    size: c_int,
    scale: f32,
}

type Save = unsafe extern "C" fn(*const Case, *mut c_void, Update, *mut Rectangle) -> c_int;
type Update = unsafe extern "C" fn(*const c_void, Rectangle, c_uint, c_uint);

unsafe extern "C" {
    fn gr8_window_restore_geometry_init(state: *mut c_void);
    fn gr8_window_restore_geometry_finalize(state: *mut c_void);
    fn gr8_window_restore_geometry_read(state: *const c_void, fullscreen: c_int) -> Rectangle;
    fn gr8_window_restore_geometry_store(state: *const c_void, fullscreen: c_int, rect: Rectangle);
    fn gr8_window_restore_geometry_update_maximize(
        state: *const c_void,
        rect: Rectangle,
        axes: c_uint,
        fields: c_uint,
    );
    fn gr8_window_restore_geometry_scale_maximize(state: *const c_void, scale: f32);

    fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
}

fn pinned(path: &str) -> String {
    let output = Command::new("git")
        .args([
            "show",
            &format!("9134e3a5869ce232bf95b77519005865747ba603:{path}"),
        ])
        .output()
        .unwrap();
    assert!(output.status.success());
    String::from_utf8(output.stdout).unwrap()
}

fn extract<'a>(source: &'a str, header: &str) -> &'a str {
    let start = source.find(header).unwrap();
    let tail = &source[start..];
    let end = tail.find("\n}\n").unwrap() + 2;
    &tail[..end]
}

fn main() {
    std::fs::create_dir_all("build/restore-owner-parity")
        .expect("prepare the comparison directory");
    let wayland = "src/wayland/meta-window-wayland.c";
    let x11 = "src/x11/window-x11.c";
    let wayland_fn = "static gboolean\nmaybe_save_rect (";
    let x11_fn = "static void\nmeta_window_x11_save_rect (";
    let original_wayland = pinned(wayland);
    let original_x11 = pinned(x11);
    let current_wayland = std::fs::read_to_string(format!("mutter/{wayland}")).unwrap();
    let current_x11 = std::fs::read_to_string(format!("mutter/{x11}")).unwrap();
    let library_path = "build/restore-owner-parity/comparison.so";
    std::fs::write(
        "build/restore-owner-parity/comparison.c",
        format!(
            "{HEADER}\n{}\n{}\n{}\n{}\n{}\n{BODY}",
            extract(&original_wayland, wayland_fn),
            extract(&original_x11, x11_fn),
            extract(&original_wayland, "static void\nscale_size ("),
            extract(&current_wayland, wayland_fn).replace("maybe_save_rect", "port_save_wayland"),
            extract(&current_x11, x11_fn).replace("meta_window_x11_save_rect", "port_save_x11"),
        ),
    )
    .unwrap();
    assert!(
        Command::new("cc")
            .args([
                "-std=c17",
                "-O2",
                "-fPIC",
                "-shared",
                "build/restore-owner-parity/comparison.c",
                "-o",
                library_path
            ])
            .status()
            .unwrap()
            .success()
    );

    let path = CString::new(library_path).unwrap();
    // SAFETY: Load the generated library for the lifetime of the test.
    let handle = unsafe { dlopen(path.as_ptr(), 2) };
    assert!(!handle.is_null());
    let load = |name: &CStr| {
        // SAFETY: The live adapter defines both functions with the Save ABI.
        let symbol = unsafe { dlsym(handle, name.as_ptr()) };
        assert!(!symbol.is_null());
        // SAFETY: The loaded fixture exports a function with the Save signature.
        unsafe { std::mem::transmute::<*mut c_void, Save>(symbol) }
    };
    let original = load(c"evaluate_original");
    let port = load(c"evaluate_port");
    let mut random = 0x98172baa71ff749bu64;
    let mut sample = || {
        random ^= random << 13;
        random ^= random >> 7;
        random ^= random << 17;
        random as u32
    };
    let scales = [0.25, 0.5, 1.0, 1.25, 1.5, 2.0, 3.0];
    for index in 0..8192 {
        let mut rect = || Rectangle {
            x: (sample() % 6000) as i32 - 2000,
            y: (sample() % 5000) as i32 - 1000,
            width: (sample() % 4096) as i32,
            height: (sample() % 2048) as i32,
        };
        let mut before = rect();
        if index % 17 == 0 {
            before.height = i32::MAX;
        }
        let frame = rect();
        let ack = rect();
        let fullscreen = rect();
        let input = Case {
            before,
            frame,
            ack,
            axes: sample() % 4,
            mode: sample() % 3,
            floating: (sample() % 2) as c_int,
            dragging: (sample() % 2) as c_int,
            position: (sample() % 2) as c_int,
            size: (sample() % 2) as c_int,
            scale: scales[sample() as usize % scales.len()],
        };
        let mut owner = core::mem::MaybeUninit::<[c_int; 8]>::uninit();
        let owner = owner.as_mut_ptr().cast();
        let mut expected = Rectangle::default();
        let mut unused = Rectangle::default();
        // SAFETY: The initialized storage, generated adapter and windows are
        // live for all calls. The port callback never retains a pointer.
        unsafe {
            gr8_window_restore_geometry_init(owner);
            gr8_window_restore_geometry_store(owner, 0, before);
            gr8_window_restore_geometry_store(owner, 1, fullscreen);
            let accepted = original(
                &input,
                owner,
                gr8_window_restore_geometry_update_maximize,
                &mut expected,
            );
            assert_eq!(
                port(
                    &input,
                    owner,
                    gr8_window_restore_geometry_update_maximize,
                    &mut unused
                ),
                accepted
            );
            gr8_window_restore_geometry_scale_maximize(owner, input.scale);
            assert_eq!(
                gr8_window_restore_geometry_read(owner, 0),
                expected,
                "case {index}"
            );
            assert_eq!(
                gr8_window_restore_geometry_read(owner, 1),
                fullscreen,
                "case {index}"
            );
            gr8_window_restore_geometry_finalize(owner);
        }
    }
    println!(
        "8192 native save decisions, partial-axis captures and rescaled restore rectangles matched Mutter 51.1"
    );
}

const HEADER: &str = r#"
#include <limits.h>
#include <stddef.h>
#define G_MAXINT INT_MAX
#define TRUE 1
#define FALSE 0
#define META_MAXIMIZE_BOTH 3u
#define META_WINDOW_RESTORE_POSITION 1u
#define META_WINDOW_RESTORE_SIZE 2u
typedef int gboolean;
typedef unsigned MetaMaximizeFlags, MetaWindowRestoreFields;
typedef struct { int x,y,width,height; } MtkRectangle;
typedef struct { MtkRectangle frame; unsigned axes; int floating; } MetaWindowConfig;
typedef struct { int has_position, has_size, x,y,width,height; } MetaWaylandWindowConfiguration;
typedef void (*Update)(const void *, MtkRectangle, unsigned, unsigned);
typedef struct _MetaWindow MetaWindow;
typedef struct { MetaWindow *window; } MetaWindowDrag;
typedef struct { MetaWindowDrag *compositor; } MetaDisplay;
struct _MetaWindow { MetaWindowConfig *config; MetaDisplay *display; MtkRectangle saved_rect; void *owner; Update update; };
static int meta_window_config_is_floating(MetaWindowConfig *config) { return config->floating; }
static int meta_window_config_is_maximized_horizontally(MetaWindowConfig *config) { return config->axes & 1; }
static int meta_window_config_is_maximized_vertically(MetaWindowConfig *config) { return config->axes & 2; }
static unsigned meta_window_config_get_maximize_flags(MetaWindowConfig *config) { return config->axes; }
static MtkRectangle meta_window_config_get_rect(MetaWindowConfig *config) { return config->frame; }
static MetaWindowDrag *meta_compositor_get_current_window_drag(MetaWindowDrag *drag) { return drag; }
static MetaWindow *meta_window_drag_get_window(MetaWindowDrag *drag) { return drag->window; }
static void meta_window_update_maximize_restore_rect(MetaWindow *window, MtkRectangle rect, unsigned axes, unsigned fields) {
  window->update(window->owner, rect, axes, fields);
}
typedef struct { MtkRectangle before, frame, ack; unsigned axes, mode; int floating, dragging, position, size; float scale; } Case;
"#;

const BODY: &str = r#"
static int evaluate(const Case *input, void *owner, Update update, MtkRectangle *out, gboolean port) {
  MetaWindowConfig config = {input->frame, input->axes, input->floating};
  MetaWindowDrag drag = {0};
  MetaDisplay display = {input->dragging ? &drag : NULL};
  MetaWindow window = {&config, &display, input->before, owner, update};
  MetaWaylandWindowConfiguration ack = {input->position, input->size, input->ack.x, input->ack.y, input->ack.width, input->ack.height};
  drag.window = &window;
  int accepted = 1;
  if (input->mode == 0) {
    if (port) port_save_x11(&window);
    else meta_window_x11_save_rect(&window);
  } else {
    MetaWaylandWindowConfiguration *request = input->mode == 1 ? NULL : &ack;
    accepted = port ? port_save_wayland(&window, &config, request) : maybe_save_rect(&window, &config, request);
  }
  if (!port) {
    *out = window.saved_rect;
    scale_size(&out->width, &out->height, input->scale);
  }
  return accepted;
}
int evaluate_original(const Case *in, void *owner, Update update, MtkRectangle *out) { return evaluate(in, owner, update, out, FALSE); }
int evaluate_port(const Case *in, void *owner, Update update, MtkRectangle *out) { return evaluate(in, owner, update, out, TRUE); }
"#;
