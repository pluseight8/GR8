//! Sample the native Rust object against the exact upstream C constraint functions.
//!
//! The generated C adapter gives the original functions scalar size hints and
//! identity frame conversion. The live session separately tests real frames,
//! constraint ordering, window state, and resize gravity.
use std::ffi::{CStr, CString, c_char, c_int, c_uint, c_void};
use std::fs;
use std::path::Path;
use std::process::Command;

const REFERENCE: &str = "9134e3a5869ce232bf95b77519005865747ba603";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
struct Size {
    width: c_int,
    height: c_int,
}

impl Size {
    const fn new(width: c_int, height: c_int) -> Self {
        Self { width, height }
    }
}

#[derive(Clone, Copy, Debug)]
#[repr(C)]
struct Probe {
    size: Size,
    min: Size,
    max: Size,
    base: Size,
    step: Size,
    min_aspect: Size,
    max_aspect: Size,
    flags: c_uint,
    gravity: c_uint,
}

type Compare = unsafe extern "C" fn(c_int, *const Probe, *mut Size, *mut Size) -> c_int;

// SAFETY: Linux dlopen/dlsym/dlclose signatures. The loaded library remains
// open while its function pointer is used below.
#[link(name = "dl")]
unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlerror() -> *const c_char;
    fn dlclose(handle: *mut c_void) -> c_int;
}

fn git_show(path: &str) -> String {
    let output = Command::new("git")
        .args(["show", &format!("{REFERENCE}:{path}")])
        .output()
        .expect("run git show");
    assert!(output.status.success(), "missing pinned reference {path}");
    String::from_utf8(output.stdout).expect("upstream source is UTF-8")
}

fn definition<'a>(source: &'a str, typ: &str, name: &str) -> &'a str {
    let signature = format!("\n{typ}\n{name} (");
    let (_, tail) = source.split_once(&signature).expect(name);
    let (_, remainder) = tail.split_once("\n}\n").expect("end of C definition");
    let start = source.len() - tail.len() - signature.len();
    let end = source.len() - remainder.len();
    &source[start..end]
}

fn build_adapter(directory: &Path) -> std::path::PathBuf {
    let constraints = git_show("src/core/constraints.c");
    let boxes = git_show("src/core/boxes.c");
    let mut source = String::from(ADAPTER_HEADER);
    source.push_str(definition(
        &boxes,
        "void",
        "meta_rectangle_find_linepoint_closest_to_point",
    ));
    for symbol in [
        "constrain_size_limits",
        "constrain_size_increments",
        "constrain_aspect_ratio",
    ] {
        source.push_str(definition(&constraints, "static gboolean", symbol));
    }
    for (symbol, probe) in [
        ("constrain_titlebar_visible", "titlebar_margin"),
        ("constrain_partially_onscreen", "partial_margin"),
    ] {
        let body = definition(&constraints, "static gboolean", symbol);
        let (_, arithmetic) = body
            .split_once("  horiz_amount_onscreen = info->current.width  / 4;")
            .expect("pinned margin arithmetic");
        let (arithmetic, _) = arithmetic
            .split_once("  vert_amount_offscreen  = MAX (vert_amount_offscreen,  0);")
            .expect("end of pinned margin arithmetic");
        source.push_str(&format!(
            "\nstatic void {probe}(ConstraintInfo *info, Size *horizontal, Size *vertical) {{\n\
             int horiz_amount_onscreen, vert_amount_onscreen, horiz_amount_offscreen, vert_amount_offscreen;\n\
             horiz_amount_onscreen = info->current.width  / 4;{arithmetic}\
             vert_amount_offscreen  = MAX (vert_amount_offscreen,  0);\n\
             *horizontal = (Size) {{ horiz_amount_onscreen, horiz_amount_offscreen }};\n\
             *vertical = (Size) {{ vert_amount_onscreen, vert_amount_offscreen }};\n}}\n"
        ));
    }
    source.push_str(ADAPTER_BODY);
    let code = directory.join("constraint-reference.c");
    let library = directory.join("constraint-reference.so");
    fs::write(&code, source).expect("write temporary C adapter");
    let cc = std::env::var_os("CC").unwrap_or_else(|| "cc".into());
    let status = Command::new(cc)
        .args([
            "-std=c17",
            "-O2",
            "-ffp-contract=off",
            "-shared",
            "-fPIC",
            "-Wl,-z,defs",
        ])
        .arg(&code)
        .arg("build/mutter/src/gr8-placement.o")
        .args(["-lgobject-2.0", "-lglib-2.0", "-lm", "-o"])
        .arg(&library)
        .status()
        .expect("run native compiler");
    assert!(status.success(), "build constraint reference adapter");
    library
}

fn main() {
    let directory = Path::new("build/constraint-parity");
    fs::create_dir_all(directory).expect("prepare ignored build directory");
    let library = build_adapter(directory);
    let path = CString::new(library.as_os_str().as_encoded_bytes()).expect("library path");
    // SAFETY: The path is NUL-terminated, and RTLD_NOW is 2 on Linux.
    let handle = unsafe { dlopen(path.as_ptr(), 2) };
    if handle.is_null() {
        // SAFETY: POSIX returns a NUL-terminated loader error string here.
        panic!("{}", unsafe { CStr::from_ptr(dlerror()) }.to_string_lossy());
    }
    // SAFETY: This library defines the symbol with the exact Compare signature.
    let symbol = unsafe { dlsym(handle, c"compare".as_ptr()) };
    assert!(!symbol.is_null(), "missing comparison adapter");
    // SAFETY: Linux represents dlsym function pointers using the same address.
    let compare: Compare = unsafe { std::mem::transmute(symbol) };
    let test = |kind, probe: Probe, count: &mut usize| {
        let mut reference = Size::default();
        let mut rust = Size::default();
        // SAFETY: The input and outputs are initialized and disjoint. The
        // library is live for all comparisons and does not retain pointers.
        let result = unsafe { compare(kind, &probe, &mut reference, &mut rust) };
        assert_eq!(
            result, 1,
            "kind={kind} case={probe:?} C={reference:?} Rust={rust:?}"
        );
        *count += 1;
    };

    let mut cases = 0;
    let template = Probe {
        size: Size::default(),
        min: Size::new(1, 1),
        max: Size::new(1000, 1000),
        base: Size::new(0, 0),
        step: Size::new(1, 1),
        min_aspect: Size::new(1, 10),
        max_aspect: Size::new(10, 1),
        flags: 0,
        gravity: 1,
    };
    for width in [1, 8, 24, 31, 100, 123, 241, 400, 768, 1024, 1920] {
        for height in [1, 10, 15, 44, 80, 119, 300, 904, 1080] {
            let size = Size::new(width, height);
            for flags in 0..4 {
                for (min, max) in [
                    (Size::new(1, 1), Size::new(300, 250)),
                    (Size::new(100, 90), Size::new(400, 300)),
                    (Size::new(301, 251), Size::new(300, 250)),
                ] {
                    test(
                        0,
                        Probe {
                            size,
                            min,
                            max,
                            flags,
                            ..template
                        },
                        &mut cases,
                    );
                }
                for base in [Size::new(0, 0), Size::new(11, 80), Size::new(99, 110)] {
                    for step in [Size::new(1, 1), Size::new(4, 7), Size::new(12, 21)] {
                        test(
                            1,
                            Probe {
                                size,
                                base,
                                step,
                                flags,
                                min: Size::new(10, 20),
                                ..template
                            },
                            &mut cases,
                        );
                    }
                }
            }
            for (min_aspect, max_aspect) in [
                (Size::new(1, 2), Size::new(2, 1)),
                (Size::new(16, 9), Size::new(16, 9)),
                (Size::new(4, 3), Size::new(16, 9)),
                (Size::new(3, 1), Size::new(3, 1)),
                (Size::new(3, 1), Size::new(2, 1)),
            ] {
                for gravity in 0..=10 {
                    test(
                        2,
                        Probe {
                            size,
                            min_aspect,
                            max_aspect,
                            gravity,
                            ..template
                        },
                        &mut cases,
                    );
                }
            }
        }
    }
    let sizes = [
        -100,
        -1,
        0,
        1,
        7,
        9,
        10,
        39,
        40,
        41,
        299,
        300,
        301,
        1000,
        i32::MAX,
    ];
    for width in sizes {
        for height in sizes {
            let probe = Probe {
                size: Size::new(width, height),
                ..template
            };
            test(3, probe, &mut cases);
            test(4, probe, &mut cases);
        }
    }
    // SAFETY: All use of the loaded function pointer is complete.
    assert_eq!(unsafe { dlclose(handle) }, 0);
    println!("{cases} window constraint cases matched Mutter 51.1");
}

const ADAPTER_HEADER: &str = r#"
typedef int gboolean;
typedef unsigned int MetaGravity;
typedef struct { int width, height; } Size;
typedef struct { int x, y, width, height; } MtkRectangle;
typedef struct { int x, y; } Aspect;
typedef struct {
  int min_width, min_height, max_width, max_height;
  int base_width, base_height, width_inc, height_inc;
  Aspect min_aspect, max_aspect;
} SizeHints;
typedef struct { int client_type; unsigned int config; SizeHints size_hints; } MetaWindow;
typedef struct { MtkRectangle current; unsigned int resize_gravity; int action_type; int flags; } ConstraintInfo;
typedef int ConstraintPriority;
#define TRUE 1
#define FALSE 0
#define MAX(a,b) (((a) > (b)) ? (a) : (b))
#define CLAMP(v,lo,hi) (((v) > (hi)) ? (hi) : (((v) < (lo)) ? (lo) : (v)))
#define PRIORITY_SIZE_HINTS_INCREMENTS 1
#define PRIORITY_SIZE_HINTS_LIMITS 1
#define PRIORITY_ASPECT_RATIO 1
#define ACTION_MOVE 1
#define META_WINDOW_CLIENT_TYPE_WAYLAND 1
#define META_MOVE_RESIZE_WAYLAND_FINISH_MOVE_RESIZE 1
enum {
  META_GRAVITY_NONE, META_GRAVITY_NORTH_WEST, META_GRAVITY_NORTH, META_GRAVITY_NORTH_EAST,
  META_GRAVITY_WEST, META_GRAVITY_CENTER, META_GRAVITY_EAST, META_GRAVITY_SOUTH_WEST,
  META_GRAVITY_SOUTH, META_GRAVITY_SOUTH_EAST, META_GRAVITY_STATIC
};
#define meta_window_is_maximized(window) (0)
#define meta_window_is_fullscreen(window) (0)
#define meta_window_is_tiled_side_by_side(window) (0)
#define meta_window_config_is_maximized_horizontally(config) ((config) & 1)
#define meta_window_config_is_maximized_vertically(config) ((config) & 2)
#define meta_window_frame_rect_to_client_rect(window, src, dest) (*(dest) = *(src))
#define meta_window_client_rect_to_frame_rect(window, src, dest) (*(dest) = *(src))
#define mtk_rectangle_is_empty(rect) ((rect)->width == 0 || (rect)->height == 0)
#define mtk_rectangle_could_fit_rect(outer, inner) ((outer)->width >= (inner)->width && (outer)->height >= (inner)->height)
#define get_start_rect_for_resize(window, info) (&(info)->current)
#define meta_rectangle_resize_with_gravity(old_rect, rect, gravity, w, h) ((rect)->width = (w), (rect)->height = (h))
static void get_size_limits(MetaWindow *window, MtkRectangle *min, MtkRectangle *max) {
  *min = (MtkRectangle) { 0, 0, window->size_hints.min_width, window->size_hints.min_height };
  *max = (MtkRectangle) { 0, 0, window->size_hints.max_width, window->size_hints.max_height };
}
"#;

const ADAPTER_BODY: &str = r#"
typedef struct {
  Size size, min, max, base, step, min_aspect, max_aspect;
  unsigned int flags, gravity;
} Probe;
extern int gr8_constrain_size_limits(Size, Size, Size, unsigned int, Size *);
extern int gr8_constrain_size_increments(Size, Size, Size, Size, unsigned int, Size *);
extern int gr8_constrain_aspect_ratio(Size, double, double, unsigned int, Size *);
extern void gr8_constraint_visibility_margin(int, int *, int *);

int compare(int kind, const Probe *p, Size *reference, Size *rust) {
  MetaWindow window = {
    .config = p->flags,
    .size_hints = {
      p->min.width, p->min.height, p->max.width, p->max.height,
      p->base.width, p->base.height, p->step.width, p->step.height,
      {p->min_aspect.width, p->min_aspect.height},
      {p->max_aspect.width, p->max_aspect.height}
    }
  };
  ConstraintInfo info = { .current = {0, 0, p->size.width, p->size.height}, .resize_gravity = p->gravity };
  *rust = p->size;
  int satisfied, adjusted;
  switch (kind) {
  case 0:
    satisfied = constrain_size_limits(&window, &info, 0, TRUE);
    constrain_size_limits(&window, &info, 0, FALSE);
    adjusted = gr8_constrain_size_limits(p->size, p->min, p->max, p->flags, rust);
    break;
  case 1:
    satisfied = constrain_size_increments(&window, &info, 0, TRUE);
    constrain_size_increments(&window, &info, 0, FALSE);
    adjusted = gr8_constrain_size_increments(p->size, p->base, p->step, p->min, p->flags, rust);
    break;
  case 2:
    satisfied = constrain_aspect_ratio(&window, &info, 0, TRUE);
    constrain_aspect_ratio(&window, &info, 0, FALSE);
    adjusted = gr8_constrain_aspect_ratio(p->size,
      p->min_aspect.width / (double)p->min_aspect.height,
      p->max_aspect.width / (double)p->max_aspect.height, p->gravity, rust);
    break;
  default: {
    Size ref_h, ref_v, rust_h, rust_v;
    if (kind == 3)
      titlebar_margin(&info, &ref_h, &ref_v);
    else
      partial_margin(&info, &ref_h, &ref_v);
    gr8_constraint_visibility_margin(p->size.width, &rust_h.width, &rust_h.height);
    gr8_constraint_visibility_margin(p->size.height, &rust_v.width, &rust_v.height);
    if (ref_h.width != rust_h.width || ref_h.height != rust_h.height) {
      *reference = ref_h;
      *rust = rust_h;
      return 0;
    }
    *reference = ref_v;
    *rust = rust_v;
    return ref_v.width == rust_v.width && ref_v.height == rust_v.height;
  }
  }
  *reference = (Size) {info.current.width, info.current.height};
  return satisfied == !adjusted && reference->width == rust->width && reference->height == rust->height;
}
"#;
