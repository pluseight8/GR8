//! Compares Rust move/resize geometry and result masks with pinned Mutter C.
#![deny(unsafe_op_in_unsafe_fn)]

#[path = "../mutter/src/core/constraint-geometry.rs"]
mod constraint_geometry;
#[path = "../mutter/src/core/frame-conversion.rs"]
mod frame_conversion;
#[allow(dead_code)]
#[path = "../mutter/mtk/mtk/geometry.rs"]
mod geometry;
#[path = "../mutter/src/core/window-geometry.rs"]
mod window_geometry;

use frame_conversion::{FrameBorder, gr8_adjust_x11_gravity, gr8_convert_frame_geometry};
use geometry::Rectangle;
use std::ffi::{CStr, CString, c_int, c_uint, c_void};
use std::fs;
use std::path::Path;
use std::process::Command;
use std::ptr::null;
use window_geometry::{
    PUBLISH_POSITION, PUBLISH_SIZE, SAVE_UNCONSTRAINED, SYNC_COMPOSITOR, move_rect_between_rects,
    move_resize_monitor_flags, move_resize_placement, move_resize_publication, prepare_move_resize,
};

const REFERENCE: &str = "9134e3a5869ce232bf95b77519005865747ba603";
const SEED: u64 = 0x7d57_719c_fbc5_83a1;

#[repr(C)]
struct Case {
    existing: Rectangle,
    requested: Rectangle,
    constrained: Rectangle,
    flags: c_uint,
    gravity: c_uint,
    result: c_uint,
    did_placement: c_int,
    placed: c_int,
    floating: c_int,
    known: c_int,
}

#[derive(Debug, Default, PartialEq, Eq)]
#[repr(C)]
struct Snapshot {
    initial: Rectangle,
    placed: Rectangle,
    remap: c_int,
    events: c_uint,
    monitor_flags: c_uint,
}

fn definition<'a>(source: &'a str, name: &str) -> &'a str {
    let signature = format!("\n{name} (");
    let start = source.find(&signature).expect(name);
    let declaration = 1 + source[..start].rfind('\n').expect("C return type");
    let end = start + source[start..].find("\n}\n").expect("end of C definition") + 3;
    &source[declaration..end]
}

fn source_file(path: &str) -> String {
    let output = Command::new("git")
        .args(["show", &format!("{REFERENCE}:{path}")])
        .output()
        .expect("read pinned source");
    assert!(output.status.success(), "missing pinned source {path}");
    String::from_utf8(output.stdout).expect("upstream source is UTF-8")
}

fn append_frame_reference(source: &mut String, window: &str) {
    source.push_str(
        r#"
#include <limits.h>
#include <stdint.h>
#define G_MAXINT INT_MAX
#define HAVE_XWAYLAND 1
#define META_WINDOW_CLIENT_TYPE_X11 1
typedef struct { int16_t left, right, top, bottom; } MetaFrameBorder;
typedef struct { MetaFrameBorder visible, invisible, total; } MetaFrameBorders;
typedef struct {
  int client_type;
  gboolean server_decorated;
  MetaFrameBorder custom_frame_extents;
  MetaFrameBorders borders;
  MtkRectangle buffer_rect;
} MetaWindow;
static gboolean meta_window_x11_get_frame_borders (MetaWindow *window, MetaFrameBorders *borders) {
  if (!window->server_decorated)
    return FALSE;
  *borders = window->borders;
  return TRUE;
}
"#,
    );
    for symbol in [
        "meta_window_client_rect_to_frame_rect",
        "meta_window_frame_rect_to_client_rect",
        "meta_window_get_client_area_rect",
    ] {
        source.push_str(definition(window, symbol));
    }

    let x11 = source_file("src/x11/window-x11.c");
    let wayland = source_file("src/wayland/meta-window-wayland.c");
    let wayland = definition(&wayland, "meta_window_wayland_move_resize_internal");

    source.push_str(
        r#"
void frame_reference (int operation, int server_decorated, int x11, MtkRectangle rect,
                      const MetaFrameBorder *extents, MtkRectangle *out) {
  MetaWindow fixture = {
    .client_type = x11,
    .server_decorated = server_decorated,
    .custom_frame_extents = *extents,
    .borders = { .visible = *extents, .invisible = *extents, .total = *extents },
    .buffer_rect = rect,
  };
  MetaWindow *window = &fixture;
  switch (operation) {
    case 0:
      meta_window_client_rect_to_frame_rect (window, &rect, out);
      return;
    case 1:
      meta_window_frame_rect_to_client_rect (window, &rect, out);
      return;
    case 3:
      meta_window_get_client_area_rect (window, out);
      return;
    case 4:
"#,
    );
    for (symbol, target) in [
        ("meta_window_x11_surface_rect_to_frame_rect", "frame_rect"),
        ("meta_window_x11_surface_rect_to_client_rect", "client_rect"),
    ] {
        let body = definition(&x11, symbol);
        let assignment = format!("  *{target} = *surface_rect;");
        let (_, extents) = body.split_once(&assignment).expect("start of X11 inset");
        let (extents, _) = extents.rsplit_once("\n}").expect("end of X11 inset");
        let branch = if target == "frame_rect" {
            "if (x11)"
        } else {
            "else"
        };
        source.push_str(&format!(
            "    {branch} {{\n      MetaFrameBorders borders = window->borders;\n      MtkRectangle *surface_rect = &rect, *{target} = out;\n{assignment}{extents}\n    }}\n"
        ));
    }
    source.push_str(
        r#"
      return;
    default:
      break;
  }
  MtkRectangle frame_rect = rect;
  if (x11) {
    MetaFrameBorders borders = window->borders;
    int new_w, new_h, new_x, new_y;
"#,
    );
    let x11 = definition(&x11, "meta_window_x11_move_resize_internal");
    for (start, end) in [
        ("/* Compute new frame size */\n", "      if (new_w"),
        ("/* Compute new frame coords */\n", "      if (new_x"),
    ] {
        let (_, block) = x11.split_once(start).expect("start of X11 frame extents");
        let (block, _) = block.split_once(end).expect("end of X11 frame extents");
        source.push_str(block);
    }
    source.push_str(
        r#"
    *out = (MtkRectangle) { new_x, new_y, new_w, new_h };
  } else {
    int new_x = rect.x, new_y = rect.y, new_buffer_x, new_buffer_y;
"#,
    );
    for (start, end) in [
        (
            "      window->buffer_rect.width =",
            "\n\n      /* This is a commit",
        ),
        ("  new_buffer_x = new_x", "\n\n  if (new_buffer_x"),
    ] {
        let (_, block) = wayland
            .split_once(start)
            .expect("start of Wayland buffer extents");
        let (block, _) = block
            .split_once(end)
            .expect("end of Wayland buffer extents");
        source.push_str(start);
        source.push_str(block);
        source.push('\n');
    }
    source.push_str(
        r#"
    *out = window->buffer_rect;
    out->x = new_buffer_x;
    out->y = new_buffer_y;
  }
}
"#,
    );
    source.push_str(
        r#"
typedef struct { MetaFrameBorders *frame; int border_width; } MetaWindowX11Private;
typedef struct { MetaWindowX11Private priv; } MetaWindowX11;
#define META_WINDOW_X11(window) ((MetaWindowX11 *) (window))
static MetaWindowX11Private *meta_window_x11_get_instance_private (MetaWindowX11 *window) {
  return &window->priv;
}
static void meta_frame_calc_borders (MetaFrameBorders *frame, MetaFrameBorders *out) {
  *out = *frame;
}
"#,
    );
    let x11 = source_file("src/x11/window-x11.c");
    source.push_str(definition(&x11, "adjust_for_gravity"));
    source.push_str(
        r#"
void gravity_reference (MtkRectangle *rect, const MetaFrameBorder *visible,
                        int border_width, gboolean assume_border, MetaGravity gravity) {
  MetaFrameBorders borders = { .visible = *visible };
  MetaWindowX11 window = { .priv = { .frame = &borders, .border_width = border_width } };
  adjust_for_gravity ((MetaWindow *) &window, assume_border, gravity, rect);
}
"#,
    );
}

fn build_adapter() -> CString {
    let directory = Path::new("build/window-geometry-parity");
    fs::create_dir_all(directory).expect("create ignored output directory");
    let window = source_file("src/core/window.c");
    let boxes = source_file("src/core/boxes.c");
    let mtk = source_file("mtk/mtk/mtk-rectangle.c");
    let body = definition(&window, "meta_window_move_resize_internal");
    let mut source = String::from(
        r#"
#include <assert.h>
#include <float.h>
#include <stddef.h>
#define TRUE 1
#define FALSE 0
#define CLAMP(v, low, high) ((v) > (high) ? (high) : (v) < (low) ? (low) : (v))
#define g_warn_if_fail(condition) assert (condition)
#define g_assert_not_reached() assert (0)
typedef int gboolean;
typedef unsigned MetaMoveResizeFlags, MetaWindowUpdateMonitorFlags, MetaMoveResizeResultFlags;
typedef struct { int x, y, width, height; } MtkRectangle;
typedef enum {
  META_GRAVITY_NONE, META_GRAVITY_NORTH_WEST, META_GRAVITY_NORTH,
  META_GRAVITY_NORTH_EAST, META_GRAVITY_WEST, META_GRAVITY_CENTER,
  META_GRAVITY_EAST, META_GRAVITY_SOUTH_WEST, META_GRAVITY_SOUTH,
  META_GRAVITY_SOUTH_EAST, META_GRAVITY_STATIC,
} MetaGravity;
enum {
  META_MOVE_RESIZE_USER_ACTION = 1 << 1,
  META_MOVE_RESIZE_MOVE_ACTION = 1 << 2,
  META_MOVE_RESIZE_RESIZE_ACTION = 1 << 3,
  META_MOVE_RESIZE_WAYLAND_FINISH_MOVE_RESIZE = 1 << 4,
  META_MOVE_RESIZE_FORCE_UPDATE_MONITOR = 1 << 10,
  META_MOVE_RESIZE_RESULT_MOVED = 1 << 0,
  META_MOVE_RESIZE_RESULT_RESIZED = 1 << 1,
  META_MOVE_RESIZE_RESULT_STATE_CHANGED = 1 << 3,
  META_MOVE_RESIZE_RESULT_UPDATE_UNCONSTRAINED = 1 << 4,
  META_WINDOW_UPDATE_MONITOR_FLAGS_NONE = 0,
  META_WINDOW_UPDATE_MONITOR_FLAGS_USER_OP = 1 << 0,
  META_WINDOW_UPDATE_MONITOR_FLAGS_FORCE = 1 << 1,
  POSITION_CHANGED = 0,
  SIZE_CHANGED = 1,
};
"#,
    );
    source.push_str(definition(&boxes, "meta_rectangle_resize_with_gravity"));
    source.push_str(definition(&mtk, "mtk_rectangle_is_empty"));
    source.push_str(definition(&mtk, "mtk_rectangle_contains_rect"));
    source.push_str(definition(&window, "move_rect_between_rects"));
    source.push_str(
        r#"
void translate_reference (MtkRectangle *rect, const MtkRectangle *old_area,
                          const MtkRectangle *new_area) {
  move_rect_between_rects (rect, old_area, new_area);
}
typedef struct {
  MtkRectangle existing, requested, constrained;
  unsigned flags, gravity, result;
  gboolean did_placement, placed, floating, known;
} MoveCase;
typedef struct {
  MtkRectangle initial, placed;
  gboolean remap;
  unsigned events, monitor_flags;
} MoveSnapshot;
typedef struct {
  MtkRectangle unconstrained_rect, buffer_rect;
  gboolean unconstrained_rect_valid, placed, known_to_compositor;
  const MoveCase *config;
  const char *desc;
} TestWindow;
#define meta_is_topic_enabled(...) (FALSE)
#define meta_window_config_get_rect(config) ((config)->existing)
#define meta_window_config_is_floating(config) ((config)->floating)
#define meta_topic(...) ((void) 0)
#define record_event(event) (snapshot->events = (snapshot->events << 3) | (event))
#define g_signal_emit(window, signal, ...) record_event ((signal) + 1)
#define meta_compositor_sync_window_geometry(...) record_event (4)
static int window_signals[] = { POSITION_CHANGED, SIZE_CHANGED };

void move_reference (const MoveCase *input, MoveSnapshot *snapshot) {
  TestWindow fixture = {
    .config = input,
    .placed = input->placed,
    .known_to_compositor = input->known
  };
  TestWindow *window = &fixture;
  gboolean did_placement = input->did_placement;
  MtkRectangle rect = input->existing, frame_rect = input->requested;
  MtkRectangle constrained_rect = input->constrained, unconstrained_rect;
  MetaGravity gravity = input->gravity;
  MetaMoveResizeFlags flags = input->flags;
  MetaMoveResizeResultFlags result = input->result;
  MetaWindowUpdateMonitorFlags update_monitor_flags;
  gboolean moved_or_resized = FALSE;
"#,
    );
    let (_, preparation) = body
        .split_once("  rect = meta_window_config_get_rect (window->config);\n")
        .expect("pinned frame rectangle");
    let (preparation, _) = preparation
        .split_once("  constrained_rect = unconstrained_rect;")
        .expect("pinned unconstrained selection");
    source.push_str(preparation);
    source.push_str("  snapshot->initial = unconstrained_rect;\n");

    let (_, placement) = body
        .split_once("   * monitor as where it was constrained.\n   */\n")
        .expect("pinned postconstraints placement");
    let (placement, _) = placement
        .split_once("      MetaLogicalMonitor *from;")
        .expect("pinned monitor lookup");
    source.push_str(placement);
    source.push_str(
        "      snapshot->remap = TRUE;\n    }\n  snapshot->placed = unconstrained_rect;\n",
    );

    let (_, publication) = body
        .split_once("  if (result & META_MOVE_RESIZE_RESULT_MOVED)")
        .expect("pinned geometry publication");
    let (publication, _) = publication
        .split_once("  old_monitor = window->monitor;")
        .expect("pinned monitor flag translation");
    source.push_str("  if (result & META_MOVE_RESIZE_RESULT_MOVED)");
    source.push_str(&publication.replace(
        "      window->unconstrained_rect_valid = TRUE;",
        "      window->unconstrained_rect_valid = TRUE;\n      record_event (3);",
    ));
    source.push_str("  snapshot->monitor_flags = update_monitor_flags;\n}\n");
    append_frame_reference(&mut source, &window);

    let code = directory.join("move-geometry-reference.c");
    let library = directory.join("move-geometry-reference.so");
    fs::write(&code, source).expect("write native comparison adapter");
    let status = Command::new(std::env::var_os("CC").unwrap_or_else(|| "cc".into()))
        .args(["-std=c17", "-O2", "-ffp-contract=off", "-shared", "-fPIC"])
        .arg(&code)
        .arg("-o")
        .arg(&library)
        .status()
        .expect("compile pinned reference");
    assert!(status.success(), "compile pinned reference");
    CString::new(library.as_os_str().as_encoded_bytes()).expect("library path")
}

// SAFETY: Linux loader APIs with the object loaded throughout the probes.
#[link(name = "dl")]
unsafe extern "C" {
    fn dlopen(name: *const core::ffi::c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const core::ffi::c_char) -> *mut c_void;
    fn dlerror() -> *const core::ffi::c_char;
    fn dlclose(handle: *mut c_void) -> c_int;
}

type MoveReference = unsafe extern "C" fn(*const Case, *mut Snapshot);
type TranslateReference = unsafe extern "C" fn(*mut Rectangle, *const Rectangle, *const Rectangle);
type FrameReference =
    unsafe extern "C" fn(c_int, c_int, c_int, Rectangle, *const FrameBorder, *mut Rectangle);
type GravityReference =
    unsafe extern "C" fn(*mut Rectangle, *const FrameBorder, c_int, c_int, c_uint);

struct Sample(u64);

impl Sample {
    fn next(&mut self, from: c_int, to: c_int) -> c_int {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        from + (self.0 % (1 + to - from) as u64) as c_int
    }

    fn rectangle(&mut self) -> Rectangle {
        Rectangle {
            x: self.next(-30_000_000, 30_000_000),
            y: self.next(-30_000_000, 30_000_000),
            width: self.next(-4, 1_000),
            height: self.next(-4, 1_000),
        }
    }
}

fn check_move_resize(reference: MoveReference, sample: &mut Sample) {
    for index in 0..8_192 {
        let flags = (sample.next(0, 0xffff) as c_uint & !0x1c) | (((index % 7) + 1) << 2);
        let mut existing = sample.rectangle();
        let mut requested = sample.rectangle();
        if index % 17 == 0 {
            existing.width = 0;
        }
        if index % 23 == 0 {
            requested.height = 0;
        }
        let input = Case {
            existing,
            requested,
            constrained: sample.rectangle(),
            flags,
            gravity: index % 12,
            result: (index / 12) % 32,
            did_placement: ((index / 8) % 2) as c_int,
            placed: ((index / 16) % 2) as c_int,
            floating: ((index / 32) % 2) as c_int,
            known: ((index / 64) % 2) as c_int,
        };
        let mut expected = Snapshot::default();
        // SAFETY: The call reads the case and writes the initialized output.
        unsafe { reference(&input, &mut expected) };
        let initial = prepare_move_resize(input.existing, input.requested, flags, input.gravity);
        let mut placed = initial;
        let remap = move_resize_placement(
            &mut placed,
            input.constrained,
            input.did_placement != 0,
            input.placed != 0,
        ) && input.floating == 0;
        let effects = move_resize_publication(input.result, input.did_placement != 0);
        let mut events = 0;
        for (mask, event) in [
            (PUBLISH_POSITION, 1),
            (PUBLISH_SIZE, 2),
            (SAVE_UNCONSTRAINED, 3),
            (SYNC_COMPOSITOR, 4),
        ] {
            if effects & mask != 0 && (event != 4 || input.known != 0) {
                events = (events << 3) | event;
            }
        }
        assert_eq!(
            expected,
            Snapshot {
                initial,
                placed,
                remap: remap.into(),
                events,
                monitor_flags: move_resize_monitor_flags(flags),
            },
            "move/resize seed={SEED:#x} case={index} flags={flags:#x} result={:#x}",
            input.result
        );
    }
}

fn check_translations(reference: TranslateReference, sample: &mut Sample) {
    for index in 0..8_192 {
        let mut old = sample.rectangle();
        let mut new = sample.rectangle();
        let mut frame = sample.rectangle();
        if index % 4 == 0 {
            // Exercise the contained formula as well as centered transfers.
            old.width = 20;
            old.height = 25;
            new.width = 50;
            new.height = 60;
            frame = Rectangle {
                x: old.x + 5,
                y: old.y + 2,
                width: 7,
                height: 19,
            };
        }
        if old.width == 0 && frame.x - old.x + frame.width / 2 == 0 {
            frame.x += 1;
        }
        if old.height == 0 && frame.y - old.y + frame.height / 2 == 0 {
            frame.y += 1;
        }
        let from = (index % 13 != 0).then_some(old);
        let from_ptr = from
            .as_ref()
            .map_or_else(null, |old| old as *const Rectangle);
        let mut expected = frame;
        // SAFETY: The source is nullable and both other arguments are live.
        unsafe { reference(&mut expected, from_ptr, &new) };
        assert_eq!(
            expected,
            move_rect_between_rects(frame, from, new),
            "monitor transfer seed={SEED:#x} case={index} {frame:?} {from:?} {new:?}"
        );
    }

    // C does not define the integer result of a 0/0 monitor fraction.
    let old = Rectangle {
        x: 5,
        y: 7,
        width: 0,
        height: 0,
    };
    let new = Rectangle {
        x: 10,
        y: 20,
        width: 100,
        height: 200,
    };
    let frame = Rectangle {
        x: -5,
        y: -3,
        width: 20,
        height: 20,
    };
    assert_eq!(
        move_rect_between_rects(frame, Some(old), new),
        Rectangle {
            x: 50,
            y: 110,
            ..frame
        }
    );
}

fn check_frame_conversions(reference: FrameReference, sample: &mut Sample) {
    let mut cases = 0;
    for index in 0..1_024 {
        let extents = FrameBorder {
            left: sample.next(-64, 128) as i16,
            right: sample.next(-64, 128) as i16,
            top: sample.next(-64, 128) as i16,
            bottom: sample.next(-64, 128) as i16,
        };
        let input = sample.rectangle();
        for operation in 0..5 {
            for (has_frame, x11) in [(0, 0), (0, 1), (1, 1)] {
                let mut rect = input;
                if operation == 0 {
                    if index % 17 == 0 {
                        rect.width = c_int::MAX;
                    }
                    if index % 13 == 0 {
                        rect.height = c_int::MAX;
                    }
                }
                let actual_border = if operation == 3 && has_frame == 0 {
                    FrameBorder::default()
                } else {
                    extents
                };
                let mut expected = Rectangle::default();
                let mut actual = rect;
                let aliased = &raw mut actual;
                // SAFETY: All inputs and outputs are alive. Mutter's in-place
                // aliases are exercised by using the same Rust input/output.
                unsafe {
                    reference(operation, has_frame, x11, rect, &extents, &mut expected);
                    gr8_convert_frame_geometry(
                        aliased,
                        &actual_border,
                        operation,
                        has_frame,
                        aliased,
                    );
                }
                assert_eq!(
                    expected, actual,
                    "frame conversion seed={SEED:#x} case={index} operation={operation} x11={x11} has_frame={has_frame}",
                );
                cases += 1;
            }
        }
    }
    println!("{cases} frame, client and buffer conversions matched Mutter 51.1");
}

fn check_x11_gravity(reference: GravityReference, sample: &mut Sample) {
    let mut cases = 0;
    for index in 0..1_024 {
        let visible = FrameBorder {
            left: sample.next(-64, 128) as i16,
            right: sample.next(-64, 128) as i16,
            top: sample.next(-64, 128) as i16,
            bottom: sample.next(-64, 128) as i16,
        };
        let border_width = sample.next(0, 100);
        let client_rect = sample.rectangle();
        for gravity in 0..=11 {
            for assume_border in [0, 1] {
                let mut expected = client_rect;
                let mut actual = client_rect;
                // SAFETY: Both conversions read the visible extents and
                // adjust the supplied writable client rectangle in place.
                unsafe {
                    reference(
                        &mut expected,
                        &visible,
                        border_width,
                        assume_border,
                        gravity,
                    );
                    gr8_adjust_x11_gravity(
                        &mut actual,
                        &visible,
                        border_width,
                        assume_border,
                        gravity,
                    );
                }
                assert_eq!(
                    expected, actual,
                    "X11 gravity seed={SEED:#x} case={index} gravity={gravity} assume_border={assume_border}"
                );
                cases += 1;
            }
        }
    }
    println!("{cases} X11 gravity conversions matched Mutter 51.1");
}

fn main() {
    let path = build_adapter();
    // SAFETY: The path is NUL-terminated. RTLD_NOW is 2 on Linux.
    let handle = unsafe { dlopen(path.as_ptr(), 2) };
    if handle.is_null() {
        // SAFETY: dlopen supplied a loader error on this thread.
        panic!("{}", unsafe { CStr::from_ptr(dlerror()) }.to_string_lossy());
    }
    // SAFETY: Both symbol names are defined in the C fixture above.
    let (move_reference, translate_reference) = unsafe {
        (
            dlsym(handle, c"move_reference".as_ptr()),
            dlsym(handle, c"translate_reference".as_ptr()),
        )
    };
    assert!(!move_reference.is_null() && !translate_reference.is_null());
    // SAFETY: The loaded definitions have these exact signatures.
    let (move_reference, translate_reference) = unsafe {
        (
            std::mem::transmute::<*mut c_void, MoveReference>(move_reference),
            std::mem::transmute::<*mut c_void, TranslateReference>(translate_reference),
        )
    };
    let mut sample = Sample(SEED);
    check_move_resize(move_reference, &mut sample);
    check_translations(translate_reference, &mut sample);
    // SAFETY: The loaded fixture defines frame_reference with this signature.
    let frame_reference = unsafe {
        let symbol = dlsym(handle, c"frame_reference".as_ptr());
        assert!(!symbol.is_null());
        std::mem::transmute::<*mut c_void, FrameReference>(symbol)
    };
    check_frame_conversions(frame_reference, &mut sample);
    // SAFETY: The loaded fixture defines gravity_reference with this signature.
    let gravity_reference = unsafe {
        let symbol = dlsym(handle, c"gravity_reference".as_ptr());
        assert!(!symbol.is_null());
        std::mem::transmute::<*mut c_void, GravityReference>(symbol)
    };
    check_x11_gravity(gravity_reference, &mut sample);
    // SAFETY: All calls have returned and the library is no longer needed.
    assert_eq!(unsafe { dlclose(handle) }, 0);
    println!(
        "seed={SEED:#x}: 8192 move/resize preparations and result sequences, 8192 monitor rectangle transfers match Mutter 51.1; one degenerate transfer checked separately"
    );
}
