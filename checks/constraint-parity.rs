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

const RULES: [&CStr; 13] = [
    c"constrain_custom_rule",
    c"constrain_modal_dialog",
    c"constrain_maximization",
    c"constrain_tiling",
    c"constrain_fullscreen",
    c"constrain_size_increments",
    c"constrain_size_limits",
    c"constrain_aspect_ratio",
    c"constrain_to_single_monitor",
    c"constrain_fully_onscreen",
    c"constrain_titlebar_visible",
    c"constrain_partially_onscreen",
    c"constrain_external",
];

type Apply = unsafe extern "C" fn(*mut SolverCase, usize, c_uint, c_int, *mut Rect) -> c_int;
type Log = unsafe extern "C" fn(*mut SolverCase, *const c_char, c_int, *const Rect);
type Solve = unsafe extern "C" fn(c_int, *mut SolverCase, *mut Rect, Apply, Log);
type SolveMode = unsafe extern "C" fn(c_uint, *const ModeProbe, c_int, *mut ModeResult);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
struct Rect {
    x: c_int,
    y: c_int,
    width: c_int,
    height: c_int,
}

#[derive(Clone, Copy, Debug)]
#[repr(C)]
struct ModeProbe {
    current: Rect,
    monitor: Rect,
    work_area: Rect,
    tile: Rect,
    strut_horizontal: Rect,
    strut_vertical: Rect,
    min: Rect,
    max: Rect,
    max_flags: c_uint,
    tile_mode: c_uint,
    fullscreen: c_int,
    x11: c_int,
    priority: c_uint,
}

#[derive(Debug, Default, PartialEq, Eq)]
#[repr(C)]
struct ModeResult {
    rect: Rect,
    reference_satisfied: c_int,
    port_satisfied: c_int,
    reference_events: c_uint,
    port_events: c_uint,
    matches: c_int,
}

fn compare_modes(solve: SolveMode) {
    let mut cases = 0;
    for seed in 0u32..=2047 {
        let mut state = seed;
        let mut next = || {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 16) as c_int
        };
        let mut rectangle = || Rect {
            x: next() % 161 - 80,
            y: next() % 161 - 80,
            width: next() % 41 - 2,
            height: next() % 41 - 2,
        };
        let mut probe = ModeProbe {
            current: rectangle(),
            monitor: rectangle(),
            work_area: rectangle(),
            tile: rectangle(),
            strut_horizontal: rectangle(),
            strut_vertical: rectangle(),
            min: rectangle(),
            max: rectangle(),
            max_flags: next() as c_uint % 8,
            tile_mode: next() as c_uint % 5,
            fullscreen: next() % 2,
            x11: next() % 2,
            priority: next() as c_uint % 6,
        };
        for kind in 0..=2 {
            if seed % 4 == 0 {
                probe.current = match kind {
                    0 => probe.work_area,
                    1 => probe.tile,
                    _ => probe.monitor,
                };
            }
            for check_only in [0, 1] {
                let mut result = ModeResult::default();
                // SAFETY: The adapter reads the initialized probe, writes the
                // distinct result and retains neither pointer.
                unsafe { solve(kind, &probe, check_only, &mut result) };
                assert_eq!(
                    result.matches, 1,
                    "mode seed={seed} kind={kind} check_only={check_only} {probe:?} result={result:?}"
                );
                cases += 1;
            }
        }
    }
    println!("{cases} window mode constraint cases matched Mutter 51.1 (seeds 0..=2047)");
}

#[derive(Clone, Copy, Debug, Default)]
struct Rule {
    priority: c_uint,
    adjustment: c_int,
    rejects_apply: bool,
    rejects_check: bool,
}

#[derive(Debug, PartialEq, Eq)]
enum Event {
    Invoke(usize, c_uint, bool, Rect),
    Log(usize, bool, Rect),
}

struct SolverCase {
    rules: [Rule; RULES.len()],
    events: Vec<Event>,
}

unsafe extern "C" fn apply_rule(
    case: *mut SolverCase,
    index: usize,
    priority: c_uint,
    check_only: c_int,
    current: *mut Rect,
) -> c_int {
    // SAFETY: The synchronous fixture keeps the state and geometry alive
    // and exclusively accessible to this callback.
    let (case, current) = unsafe { (&mut *case, &mut *current) };
    let check_only = check_only != 0;
    case.events
        .push(Event::Invoke(index, priority, check_only, *current));
    let rule = case.rules[index];
    if priority > rule.priority {
        return 1;
    }
    if check_only {
        c_int::from(!rule.rejects_check)
    } else {
        current.x += rule.adjustment;
        current.width -= rule.adjustment;
        c_int::from(!rule.rejects_apply)
    }
}

unsafe extern "C" fn log_rule(
    case: *mut SolverCase,
    name: *const c_char,
    check_only: c_int,
    current: *const Rect,
) {
    // SAFETY: The callback sees an exclusive live case, a static C string,
    // and the live rectangle, which is copied into the trace.
    let (case, name, current) = unsafe { (&mut *case, CStr::from_ptr(name), current.read()) };
    let index = RULES.iter().position(|&rule| rule == name).expect("rule");
    case.events
        .push(Event::Log(index, check_only != 0, current));
}

fn compare_solver(solve: Solve) {
    let run = |port, rules, mut rect: Rect| {
        let mut case = SolverCase {
            rules,
            events: Vec::new(),
        };
        // SAFETY: The adapter invokes the callbacks synchronously using the
        // live case and its own temporary geometry.
        unsafe { solve(port, &mut case, &mut rect, apply_rule, log_rule) };
        (rect, case.events)
    };
    let template = Rect {
        x: -210,
        y: 180,
        width: 0,
        height: -30,
    };
    let compare = |seed, rules, rect| {
        let expected = run(0, rules, rect);
        assert_eq!(run(1, rules, rect), expected, "constraint seed={seed}");
        expected.1
    };

    // Application short circuits calls but still logs every constraint.
    // Verification ignores the application result and starts at rule zero.
    let mut rules = [Rule::default(); RULES.len()];
    rules[1].rejects_apply = true;
    let trace = compare(0, rules, template);
    assert_eq!(
        trace
            .iter()
            .filter(|event| matches!(event, Event::Invoke(_, 0, false, _)))
            .count(),
        2
    );
    assert_eq!(
        trace
            .iter()
            .filter(|event| matches!(event, Event::Log(_, false, _)))
            .count(),
        RULES.len()
    );
    assert_eq!(
        trace
            .iter()
            .filter(|event| matches!(event, Event::Invoke(_, 0, true, _)))
            .count(),
        RULES.len()
    );

    // A check failure stops that pass, including the final possible
    // priority. The pass that follows starts at the next priority.
    rules[0] = Rule {
        priority: 5,
        rejects_check: true,
        ..Rule::default()
    };
    let trace = compare(1, rules, template);
    let failed_checks: Vec<_> = trace
        .iter()
        .filter_map(|event| match event {
            Event::Invoke(index, priority, true, _) => Some((*index, *priority)),
            _ => None,
        })
        .collect();
    assert_eq!(
        failed_checks,
        (0..=5).map(|priority| (0, priority)).collect::<Vec<_>>()
    );
    assert!(matches!(trace.last(), Some(Event::Log(0, true, _))));

    // Reproducible, dependency-free generation of assignments and
    // conflicting priorities. Print the initial seed on any mismatch.
    for seed in 2u32..=1025 {
        let mut state = seed;
        let mut sample = || {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            state >> 16
        };
        let rules = std::array::from_fn(|_| Rule {
            priority: sample() % 6,
            adjustment: sample() as c_int % 121 - 60,
            rejects_apply: sample() % 3 == 0,
            rejects_check: sample() % 4 == 0,
        });
        let rect = Rect {
            width: sample() as c_int % 301 - 100,
            height: sample() as c_int % 301 - 100,
            ..template
        };
        compare(seed, rules, rect);
    }
    println!("1026 constraint solver traces matched Mutter 51.1 (seeds 0..=1025)");
}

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
    source.push_str(MODE_HEADER);
    for symbol in [
        "constrain_maximization",
        "constrain_tiling",
        "constrain_fullscreen",
    ] {
        source.push_str(definition(&constraints, "static gboolean", symbol));
    }
    source.push_str(MODE_BODY);
    let (_, table) = constraints
        .split_once("static const Constraint all_constraints[] = {")
        .expect("pinned constraint table");
    let (table, _) = table.split_once("\n};").expect("end of constraint table");
    source.push_str(SOLVER_HEADER);
    for (index, name) in RULES.iter().enumerate() {
        source.push_str(&format!(
            "\nstatic gboolean {}(MetaWindow *window, ConstraintInfo *info, ConstraintPriority priority, gboolean check_only) {{\n\
             return window->apply(window->solver_case, {index}, priority, check_only, &info->current);\n}}\n",
            name.to_str().expect("rule name")
        ));
    }
    source.push_str("static const Constraint all_constraints[] = {");
    source.push_str(table);
    source.push_str("\n};\n");
    source.push_str(definition(
        &constraints,
        "static gboolean",
        "do_all_constraints",
    ));
    let driver = definition(&constraints, "void", "meta_window_constrain");
    let (_, loop_body) = driver
        .split_once("  while (!satisfied && priority <= PRIORITY_MAXIMUM)")
        .expect("pinned solver loop");
    let (loop_body, _) = loop_body
        .split_once("  /* Make sure we use the constrained position */")
        .expect("end of pinned solver loop");
    source.push_str(SOLVER_BODY);
    source.push_str("  while (!satisfied && priority <= PRIORITY_MAXIMUM)");
    source.push_str(loop_body);
    source.push_str("  *rect = info.current;\n}\n");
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
    // SAFETY: The adapter exports this exact Solve signature.
    let symbol = unsafe { dlsym(handle, c"solve".as_ptr()) };
    assert!(!symbol.is_null(), "missing solver adapter");
    // SAFETY: The pointer remains valid until dlclose below.
    let solve: Solve = unsafe { std::mem::transmute(symbol) };
    compare_solver(solve);
    // SAFETY: The adapter exports this exact SolveMode signature.
    let symbol = unsafe { dlsym(handle, c"compare_mode".as_ptr()) };
    assert!(!symbol.is_null(), "missing mode comparison adapter");
    // SAFETY: The pointer remains valid until dlclose below.
    let solve: SolveMode = unsafe { std::mem::transmute(symbol) };
    compare_modes(solve);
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
#include <stddef.h>
#include <stdarg.h>
typedef int gboolean;
typedef unsigned int MetaGravity;
typedef struct { int width, height; } Size;
typedef struct { int x, y, width, height; } MtkRectangle;
typedef struct { int x, y; } Aspect;
typedef struct {
  int min_width, min_height, max_width, max_height;
  int base_width, base_height, width_inc, height_inc;
  Aspect min_aspect, max_aspect;
} MetaSizeHints;
typedef struct ModeProbe ModeProbe;
typedef struct Display Display;
typedef gboolean (*Apply)(void *, size_t, unsigned int, gboolean, MtkRectangle *);
typedef void (*Log)(void *, const char *, gboolean, const MtkRectangle *);
typedef struct {
  int client_type;
  unsigned int config;
  MetaSizeHints size_hints;
  void *solver_case;
  Apply apply;
  Log log;
  const ModeProbe *mode;
  Display *display;
  unsigned int events;
} MetaWindow;
#define meta_window_get_normal_hints(window) ((window)->size_hints)
typedef struct {
  MtkRectangle current;
  unsigned int resize_gravity;
  int action_type;
  int flags;
  MtkRectangle entire_monitor, work_area_monitor;
} ConstraintInfo;
typedef unsigned int ConstraintPriority;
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

const SOLVER_HEADER: &str = r#"
typedef gboolean (*ConstraintFunc)(MetaWindow *, ConstraintInfo *, ConstraintPriority, gboolean);
typedef struct { ConstraintFunc func; const char *name; } Constraint;

#define constrain_size_increments solver_size_increments
#define constrain_size_limits solver_size_limits
#define constrain_aspect_ratio solver_aspect_ratio
#define constrain_maximization solver_maximization
#define constrain_tiling solver_tiling
#define constrain_fullscreen solver_fullscreen

#define PRIORITY_MINIMUM 0
#define PRIORITY_MAXIMUM 5

static void report_constraint(MetaWindow *window, ConstraintInfo *info, const char *name, gboolean check_only) {
  window->log(window->solver_case, name, check_only, &info->current);
}

static void report_reference(MetaWindow *window, ConstraintInfo *info, gboolean check_only, const char *format, ...) {
  va_list args;
  va_start(args, format);
  if (!check_only)
    for (int i = 0; i < 4; i++)
      (void)va_arg(args, int);
  const char *name = va_arg(args, const char *);
  report_constraint(window, info, name, check_only);
  va_end(args);
}

#undef meta_topic
#define meta_topic(topic, ...) report_reference(window, info, check_only, __VA_ARGS__)
"#;

const MODE_HEADER: &str = r#"
struct ModeProbe {
  MtkRectangle current, monitor, work_area, tile, strut_horizontal, strut_vertical, min, max;
  unsigned int max_flags, tile_mode;
  gboolean fullscreen, x11;
  ConstraintPriority priority;
};
typedef struct {
  MtkRectangle rect;
  gboolean reference_satisfied, port_satisfied;
  unsigned int reference_events, port_events;
  gboolean matches;
} ModeResult;
typedef unsigned int MetaTileMode;
typedef unsigned int MetaDirection;
typedef struct { MetaWindow *all_struts; } Workspace;
typedef struct { Workspace *active_workspace; } MetaWorkspaceManager;
struct Display { MetaWorkspaceManager *workspace_manager; };
typedef MetaWindow GSList;

/* Fixture-only display and workspace access via the same window. */
#define PRIORITY_MAXIMIZATION 2
#define PRIORITY_TILING 2
#define PRIORITY_FULLSCREEN 2
#define META_DIRECTION_HORIZONTAL 1
#define META_DIRECTION_VERTICAL 2
#define META_TILE_MAXIMIZED 3
#define META_WINDOW_CLIENT_TYPE_X11 2
#define HAVE_XWAYLAND 1
#undef meta_window_is_maximized
#undef meta_window_is_fullscreen
#undef meta_window_is_tiled_side_by_side
#define meta_window_is_maximized(w) ((w)->config == 3)
#define meta_window_is_fullscreen(w) ((w)->mode->fullscreen)
#define meta_window_is_tiled_side_by_side(w) (((w)->config & 3) == 2 && (w)->mode->tile_mode != 0)
#define meta_window_config_is_any_maximized(config) ((config) != 0)
#define meta_window_config_get_tile_mode(config) ((window)->mode->tile_mode)
static int mtk_rectangle_equal(const MtkRectangle *a, const MtkRectangle *b) {
  return a->x == b->x && a->y == b->y && a->width == b->width && a->height == b->height;
}
static void meta_window_get_tile_area(MetaWindow *window, MetaTileMode mode, MtkRectangle *out) {
  window->events = window->events * 7 + 1;
  *out = window->mode->tile;
}
static void meta_rectangle_expand_to_avoiding_struts(MtkRectangle *out, const MtkRectangle *area,
                                                       MetaDirection direction, GSList *struts) {
  struts->events = struts->events * 7 + (direction == META_DIRECTION_HORIZONTAL ? 2 : 3);
  *out = direction == META_DIRECTION_HORIZONTAL ? struts->mode->strut_horizontal : struts->mode->strut_vertical;
}
static void mode_size_limits(MetaWindow *window, MtkRectangle *min, MtkRectangle *max) {
  window->events = window->events * 7 + 4;
  *min = window->mode->min;
  *max = window->mode->max;
}
#define get_size_limits mode_size_limits
"#;

const MODE_BODY: &str = r#"
typedef struct {
  unsigned int kind, priority, threshold, max_flags, tile_mode;
  gboolean fullscreen, x11;
} ModeConstraint;
typedef struct { MtkRectangle rect, min, max; } ModeTarget;
extern int gr8_constrain_window_mode(MetaWindow *, ConstraintInfo *, MtkRectangle *,
                                     const ModeConstraint *, gboolean,
                                     void (*)(MetaWindow *, ConstraintInfo *, unsigned int, ModeTarget *));

static void mode_target(MetaWindow *window, ConstraintInfo *info, unsigned int source, ModeTarget *target) {
  switch (source) {
    case 0: meta_window_get_tile_area(window, window->mode->tile_mode, &target->rect); break;
    case 1: target->rect = info->work_area_monitor; break;
    case 2: case 3:
      target->rect = info->current;
      meta_rectangle_expand_to_avoiding_struts(&target->rect, &info->entire_monitor,
                                                source == 2 ? META_DIRECTION_HORIZONTAL : META_DIRECTION_VERTICAL,
                                                window);
      break;
    case 4: case 5: target->rect = info->entire_monitor; break;
  }
  if (source != 4)
    mode_size_limits(window, &target->min, &target->max);
}

void compare_mode(unsigned int kind, const ModeProbe *probe, gboolean check_only, ModeResult *result) {
  MetaWindow window = { .config = probe->max_flags, .mode = probe,
                        .client_type = probe->x11 ? META_WINDOW_CLIENT_TYPE_X11 : 0 };
  Workspace workspace = { .all_struts = &window };
  MetaWorkspaceManager manager = { .active_workspace = &workspace };
  Display display = { .workspace_manager = &manager };
  window.display = &display;
  ConstraintInfo info = { .current = probe->current, .entire_monitor = probe->monitor,
                          .work_area_monitor = probe->work_area };
  switch (kind) {
    case 0: result->reference_satisfied = constrain_maximization(&window, &info, probe->priority, check_only); break;
    case 1: result->reference_satisfied = constrain_tiling(&window, &info, probe->priority, check_only); break;
    case 2: result->reference_satisfied = constrain_fullscreen(&window, &info, probe->priority, check_only); break;
  }
  result->rect = info.current;
  result->reference_events = window.events;
  window.events = 0;
  info.current = probe->current;
  ModeConstraint constraint = { kind, probe->priority, 2, probe->max_flags, probe->tile_mode,
                                 probe->fullscreen, probe->x11 };
  result->port_satisfied = gr8_constrain_window_mode(&window, &info, &info.current,
                                                    &constraint, check_only, mode_target);
  result->port_events = window.events;
  result->matches = mtk_rectangle_equal(&result->rect, &info.current)
                    && result->reference_satisfied == result->port_satisfied
                    && result->reference_events == result->port_events;
}
#undef get_size_limits
"#;

const SOLVER_BODY: &str = r#"
extern gboolean gr8_solve_constraints(MetaWindow *, ConstraintInfo *, const Constraint *, size_t,
                                      ConstraintPriority, ConstraintPriority,
                                      void (*)(MetaWindow *, ConstraintInfo *, const char *, gboolean),
                                      gboolean (*)(MetaWindow *, ConstraintInfo *));

void solve(gboolean port, void *case_data, MtkRectangle *rect, Apply apply, Log log) {
  MetaWindow fixture = { .solver_case = case_data, .apply = apply, .log = log };
  MetaWindow *window = &fixture;
  ConstraintInfo info = { .current = *rect };
  ConstraintPriority priority = PRIORITY_MINIMUM;
  gboolean satisfied = FALSE;
  if (port) {
    gr8_solve_constraints(window, &info, all_constraints, sizeof all_constraints / sizeof *all_constraints - 1,
                          PRIORITY_MINIMUM, PRIORITY_MAXIMUM, report_constraint, NULL);
    *rect = info.current;
    return;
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
