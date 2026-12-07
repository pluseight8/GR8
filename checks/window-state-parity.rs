//! Compare the Rust window state decisions with extracted Mutter 51.1 C code.
use std::ffi::{CStr, CString, c_char, c_int, c_uint, c_void};
use std::{fs, path::Path, process::Command};

const REFERENCE: &str = "9134e3a5869ce232bf95b77519005865747ba603";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
struct Rect {
    x: c_int,
    y: c_int,
    width: c_int,
    height: c_int,
}

const fn rect(x: c_int, y: c_int, width: c_int, height: c_int) -> Rect {
    Rect {
        x,
        y,
        width,
        height,
    }
}

#[derive(Clone, Copy, Debug)]
#[repr(C)]
struct Probe {
    frame: Rect,
    saved: Rect,
    work_area: Rect,
    unconstrained: Rect,
    min_width: c_int,
    min_height: c_int,
    placed: c_int,
    axes: c_uint,
    old_maximize: c_uint,
    new_maximize: c_uint,
    tile_mode: c_uint,
    old_tile_mode: c_uint,
    has_match: c_int,
    was_tiled: c_int,
    tile_fraction: f64,
    match_fraction: f64,
}

#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
struct Decisions {
    restore: Rect,
    restore_target: Rect,
    fullscreen_target: Rect,
    tile_area: Rect,
    uses_unconstrained: c_int,
    restore_flags: c_uint,
    fullscreen_flags: c_uint,
    maximize_actions: c_uint,
    tile_fraction: f64,
    edges: [[c_uint; 4]; 2],
}

type Evaluate = unsafe extern "C" fn(*const Probe, *mut Decisions);

// SAFETY: Linux loader API with function pointers called only while the
// generated evaluation library remains loaded.
#[link(name = "dl")]
unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlerror() -> *const c_char;
    fn dlclose(handle: *mut c_void) -> c_int;
}

fn git_show(path: &str) -> String {
    let result = Command::new("git")
        .args(["show", &format!("{REFERENCE}:{path}")])
        .output()
        .expect("run git show");
    assert!(result.status.success(), "missing pinned reference {path}");
    String::from_utf8(result.stdout).expect("upstream source is UTF-8")
}

fn definition<'a>(source: &'a str, signature: &str) -> &'a str {
    let (_, body) = source.split_once(signature).expect(signature);
    let (definition, _) = body.split_once("\n}\n").expect("end of C definition");
    let start = source.len() - body.len() - signature.len();
    &source[start..start + signature.len() + definition.len() + 2]
}

fn original_source() -> String {
    let window = git_show("src/core/window.c");
    let window_private = git_show("src/core/window-private.h");
    let rectangles = git_show("mtk/mtk/mtk-rectangle.c");
    let limit = window_private
        .lines()
        .find(|line| line.starts_with("#define MAX_UNMAXIMIZED_WINDOW_AREA "))
        .expect("pinned restore limit");
    let unmaximize = definition(&window, "static void\nunmaximize_window (");
    let unfullscreen = definition(&window, "static void\nunfullscreen_window (");
    let restore_condition = |body: &str| -> String {
        let (_, tail) = body
            .split_once("if (!window->placed")
            .expect("restore condition");
        let (condition, _) = tail.split_once(")\n").expect("end of restore condition");
        format!("!window->placed{condition}")
    };
    let use_unconstrained = restore_condition(unmaximize);
    assert_eq!(use_unconstrained, restore_condition(unfullscreen));
    let (_, tail) = unmaximize
        .split_once("      /* Avoid unmaximizing")
        .expect("start of restore arithmetic");
    let (restore, _) = tail
        .split_once("      /* Window's size hints")
        .expect("end of restore arithmetic");
    let tile_area = definition(&window, "\nvoid\nmeta_window_get_tile_area (");
    let (_, tail) = tile_area
        .split_once("  *tile_area = work_area;")
        .expect("tile area calculation");
    let (tile_tail, _) = tail
        .split_once("\n}")
        .expect("end of tile area calculation");

    format!(
        "{ADAPTER_HEADER}\n{limit}\n{}\n{}\n{}\n{}\n\
         static gboolean uses_unconstrained(MetaWindow *window) {{ return {use_unconstrained}; }}\n\
         static void restore_frame(MetaWindow *window, const Probe *input, MtkRectangle *output) {{\n\
           MtkRectangle work_area = input->work_area;\n\
           MtkRectangle target_rect = input->frame;\n\
           MtkRectangle desired_rect = input->saved;\n\
           gboolean has_desired_rect = 1;\n\
           gboolean unmaximize_horizontally = input->axes & META_MAXIMIZE_HORIZONTAL;\n\
           gboolean unmaximize_vertically = input->axes & META_MAXIMIZE_VERTICAL;\n\
             /* Avoid unmaximizing{restore}\n\
           *output = target_rect;\n\
         }}\n\
         static void tile_frame(MtkRectangle work_area, double fraction, MetaTileMode tile_mode, MtkRectangle *tile_area) {{\n\
           *tile_area = work_area;{tile_tail}\n\
         }}\n\
         {ADAPTER_BODY}",
        definition(&rectangles, "\ngboolean\nmtk_rectangle_is_empty ("),
        definition(&window, "static void\napply_maximize_config ("),
        definition(
            &window,
            "static void\nmeta_window_get_tile_fraction_with_mode ("
        ),
        definition(&window, "static void\nupdate_edge_constraints ("),
    )
}

fn build_adapter(reference_only: bool) -> CString {
    let directory = Path::new("build/window-state-parity");
    fs::create_dir_all(directory).expect("prepare ignored build directory");
    let code = directory.join("reference.c");
    let library = directory.join(if reference_only {
        "original-only.so"
    } else {
        "comparison.so"
    });
    fs::write(&code, original_source()).expect("write reference adapter");
    let cc = std::env::var_os("CC").unwrap_or_else(|| "cc".into());
    let mut command = Command::new(cc);
    command.args([
        "-std=c17",
        "-O2",
        "-ffp-contract=off",
        "-shared",
        "-fPIC",
        "-Wl,-z,defs",
    ]);
    command.arg(&code);
    if reference_only {
        command.arg("-DREFERENCE_ONLY");
    } else {
        command
            .arg("build/mutter/src/gr8-placement.o")
            .args(["-lgobject-2.0", "-lglib-2.0"]);
    }
    let result = command
        .args(["-lm", "-o"])
        .arg(&library)
        .status()
        .expect("run native compiler");
    assert!(result.success(), "build window state reference adapter");
    CString::new(library.as_os_str().as_encoded_bytes()).expect("library path")
}

fn main() {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let reference_only = match args.as_slice() {
        [] => false,
        [arg] if arg == "--reference-only" => true,
        _ => panic!("expected no argument or --reference-only"),
    };
    let library = build_adapter(reference_only);
    // SAFETY: The library path is NUL-terminated. RTLD_NOW is 2 on Linux.
    let handle = unsafe { dlopen(library.as_ptr(), 2) };
    if handle.is_null() {
        // SAFETY: A failed dlopen supplies a NUL-terminated error.
        panic!("{}", unsafe { CStr::from_ptr(dlerror()) }.to_string_lossy());
    }
    let evaluator = |name: &CStr| {
        // SAFETY: handle is live and name is NUL-terminated.
        let symbol = unsafe { dlsym(handle, name.as_ptr()) };
        assert!(!symbol.is_null(), "missing {name:?}");
        // SAFETY: The generated adapter defines both symbols with this ABI.
        unsafe { std::mem::transmute::<*mut c_void, Evaluate>(symbol) }
    };
    let original = evaluator(c"eval_reference");
    let port = (!reference_only).then(|| evaluator(c"eval_port"));
    let mut cases = 0;
    let mut check = |input: Probe| {
        let mut expected = Decisions::default();
        // SAFETY: The input and output are initialized, disjoint, live
        // storage. Neither evaluator retains pointers.
        unsafe { original(&input, &mut expected) };
        if let Some(port) = port {
            let mut actual = Decisions::default();
            // SAFETY: As above. The evaluation function's library is live.
            unsafe { port(&input, &mut actual) };
            assert!(
                actual.restore == expected.restore
                    && actual.restore_target == expected.restore_target
                    && actual.fullscreen_target == expected.fullscreen_target
                    && actual.restore_flags == expected.restore_flags
                    && actual.fullscreen_flags == expected.fullscreen_flags
                    && actual.tile_area == expected.tile_area
                    && actual.uses_unconstrained == expected.uses_unconstrained
                    && actual.maximize_actions == expected.maximize_actions
                    && actual.edges == expected.edges
                    && actual.tile_fraction.to_bits() == expected.tile_fraction.to_bits(),
                "{input:?}\n  C: {expected:?}\n  Rust: {actual:?}"
            );
        }
        cases += 1;
        expected
    };
    let sample = Probe {
        frame: rect(0, 0, 1000, 500),
        saved: rect(50, 25, 800, 500),
        work_area: rect(0, 0, 1000, 500),
        unconstrained: rect(-5, 6, 70, 90),
        min_width: 1,
        min_height: 1,
        placed: 0,
        axes: 3,
        old_maximize: 1,
        new_maximize: 2,
        tile_mode: 2,
        old_tile_mode: 1,
        has_match: 0,
        was_tiled: 0,
        tile_fraction: 0.25,
        match_fraction: 0.75,
    };
    let boundary = check(sample);
    assert_eq!(
        boundary.restore, sample.saved,
        "exactly 80% does not shrink"
    );
    assert_eq!(
        boundary.maximize_actions, 3,
        "switching H to V removes and adds"
    );
    assert_eq!(
        boundary.uses_unconstrained, 1,
        "unplaced case keeps usable request"
    );
    assert_eq!(boundary.tile_area, rect(500, 0, 500, 500));
    assert_eq!(boundary.edges, [[2, 2, 2, 2], [2, 2, 2, 0]]);

    for work_area in [
        rect(0, 0, 1000, 500),
        rect(-351, 53, 1441, 868),
        rect(1440, 200, 800, 1281),
        rect(-48, -5, 1, 1),
    ] {
        for saved in [
            rect(63, 94, 0, 0),
            rect(80, 48, 640, 480),
            rect(50, 25, 800, 500),
            rect(-300, 58, 801, 500),
            rect(201, -72, 1799, 1003),
            rect(1601, 5, 513, 1575),
            rect(28, 57, 811, 811),
        ] {
            for axes in 1..=3 {
                for (min_width, min_height) in [(1, 1), (577, 321), (1501, 1801)] {
                    for placed in [0, 1] {
                        for unconstrained in [
                            rect(0, 0, 0, 0),
                            rect(12, 4, 0, 120),
                            rect(12, 4, 120, 0),
                            rect(-300, 60, 127, 581),
                            rect(-3, 5, -12, 11),
                        ] {
                            check(Probe {
                                work_area,
                                saved,
                                axes,
                                min_width,
                                min_height,
                                placed,
                                unconstrained,
                                ..sample
                            });
                        }
                    }
                }
            }
        }
    }
    for old_maximize in 0..=3 {
        for new_maximize in 0..=3 {
            for tile_mode in 0..=3 {
                for old_tile_mode in 0..=3 {
                    for tile_fraction in [0.0, 0.25, 0.5, 0.73, 1.0] {
                        for match_fraction in [0.0, 0.25, 0.5, 0.73, 1.0] {
                            for has_match in [0, 1] {
                                for was_tiled in [0, 1] {
                                    for width in [101, 1440, 1441] {
                                        check(Probe {
                                            old_maximize,
                                            new_maximize,
                                            tile_mode,
                                            old_tile_mode,
                                            tile_fraction,
                                            match_fraction,
                                            has_match,
                                            was_tiled,
                                            work_area: rect(-351, 53, width, 868),
                                            ..sample
                                        });
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    // SAFETY: The adapter is live and no later call uses its code.
    assert_eq!(unsafe { dlclose(handle) }, 0);
    if reference_only {
        println!("{cases} original Mutter 51.1 window state cases exercised");
    } else {
        println!("{cases} window state cases matched Mutter 51.1");
    }
}

const ADAPTER_HEADER: &str = r#"
#include <assert.h>
#include <math.h>
#include <stddef.h>
typedef int gboolean;
typedef unsigned int MetaMaximizeFlags, MetaTileMode;
typedef struct { int x, y, width, height; } MtkRectangle;
typedef struct { MetaMaximizeFlags maximize; MetaTileMode mode; double fraction; gboolean matched; } MetaWindowConfig;
typedef struct { unsigned int top, right, bottom, left; } EdgeConstraints;
typedef struct { int min_width, min_height; } MetaSizeHints;
typedef struct MetaWindow {
    MetaWindowConfig *config;
    struct MetaWindow *tile_match;
    unsigned int actions;
    int was_tiled;
    int placed;
    MtkRectangle unconstrained_rect;
    MetaSizeHints size_hints;
    EdgeConstraints edge_constraints;
} MetaWindow;
#define meta_window_get_normal_hints(window) ((window)->size_hints)
typedef struct {
    MtkRectangle frame, saved, work_area, unconstrained;
    int min_width, min_height, placed;
    unsigned int axes, old_maximize, new_maximize, tile_mode, old_tile_mode;
    int has_match, was_tiled;
    double tile_fraction, match_fraction;
} Probe;
typedef struct {
    MtkRectangle restore, restore_target, fullscreen_target, tile_area;
    int uses_unconstrained;
    unsigned int restore_flags, fullscreen_flags;
    unsigned int maximize_actions;
    double tile_fraction;
    EdgeConstraints edges[2];
} Decisions;
#define MAX(a, b) ((a) > (b) ? (a) : (b))
#define META_MAXIMIZE_NONE 0u
#define META_MAXIMIZE_HORIZONTAL 1u
#define META_MAXIMIZE_VERTICAL 2u
#define META_TILE_NONE 0u
#define META_TILE_LEFT 1u
#define META_TILE_RIGHT 2u
#define META_TILE_MAXIMIZED 3u
#define META_EDGE_CONSTRAINT_NONE 0u
#define META_EDGE_CONSTRAINT_WINDOW 1u
#define META_EDGE_CONSTRAINT_MONITOR 2u
static MetaMaximizeFlags meta_window_config_get_maximize_flags(MetaWindowConfig *config) { return config->maximize; }
static gboolean meta_window_config_is_maximized_horizontally(MetaWindowConfig *config) { return config->maximize & META_MAXIMIZE_HORIZONTAL; }
static gboolean meta_window_config_is_maximized_vertically(MetaWindowConfig *config) { return config->maximize & META_MAXIMIZE_VERTICAL; }
static gboolean meta_window_config_get_tile_match(MetaWindowConfig *config) { return config->matched; }
static double meta_window_config_get_tile_hfraction(MetaWindowConfig *config) { return config->fraction; }
static MetaTileMode meta_window_config_get_tile_mode(MetaWindowConfig *config) { return config->mode; }
static MetaWindow *meta_window_find_tile_match(MetaWindow *window, MetaTileMode tile_mode) {
    (void) tile_mode;
    return window->tile_match;
}
static gboolean meta_window_is_tiled_side_by_side(MetaWindow *window) { return window->was_tiled; }
static void unmaximize_window(MetaWindow *window, MetaWindowConfig *config) {
    (void) config;
    window->actions |= 1u;
}
static void maximize_window(MetaWindow *window, MetaWindowConfig *config) {
    (void) config;
    window->actions |= 2u;
}
"#;

const ADAPTER_BODY: &str = r#"
void eval_reference(const Probe *input, Decisions *output) {
    MetaWindowConfig old_config = {input->old_maximize, input->old_tile_mode, input->tile_fraction, input->has_match};
    MetaWindowConfig new_config = {input->new_maximize, input->tile_mode, input->tile_fraction, input->has_match};
    MetaWindowConfig match_config = {0, 0, input->match_fraction, 0};
    MetaWindow match = {.config = &match_config};
    MetaWindow window = {
        .config = &old_config,
        .tile_match = input->has_match ? &match : NULL,
        .was_tiled = input->was_tiled,
        .placed = input->placed,
        .unconstrained_rect = input->unconstrained,
        .size_hints = {input->min_width, input->min_height},
    };
    restore_frame(&window, input, &output->restore);
    output->uses_unconstrained = uses_unconstrained(&window);
    output->restore_target = output->uses_unconstrained ? input->unconstrained : output->restore;
    output->fullscreen_target = output->uses_unconstrained ? input->unconstrained : input->saved;
    unsigned placement_flags = 0;
    if (output->uses_unconstrained) {
        placement_flags |= 1;
        if (!(input->old_maximize & META_MAXIMIZE_HORIZONTAL))
            placement_flags |= 2;
    }
    output->restore_flags = placement_flags;
    if (output->restore_target.width > 0 && output->restore_target.height > 0)
        output->restore_flags |= 4;
    output->fullscreen_flags = placement_flags;
    if (output->fullscreen_target.width > 0 && output->fullscreen_target.height > 0)
        output->fullscreen_flags |= 4;
    apply_maximize_config(&window, &new_config);
    output->maximize_actions = window.actions;
    meta_window_get_tile_fraction_with_mode(&window, &new_config, input->tile_mode, &output->tile_fraction);
    if (input->tile_mode != META_TILE_NONE)
        tile_frame(input->work_area, output->tile_fraction, input->tile_mode, &output->tile_area);
    update_edge_constraints(&window);
    output->edges[0] = window.edge_constraints;
    window.config = &new_config;
    update_edge_constraints(&window);
    output->edges[1] = window.edge_constraints;
}

#ifndef REFERENCE_ONLY
typedef struct {
    MtkRectangle frame, saved, work_area, unconstrained;
    int min_width, min_height;
    unsigned int axes;
    int placed, unconstrained_valid, restore_fullscreen;
} Gr8RestoreGeometry;
unsigned int gr8_plan_restore_geometry(const Gr8RestoreGeometry *, MtkRectangle *);
typedef struct { unsigned current, requested; int blocked, defer; } Gr8MaximizeTransition;
typedef struct { Gr8MaximizeTransition state; unsigned actions; } MaximizeProbe;
void gr8_apply_maximize_transition(void *, Gr8MaximizeTransition (*)(void *),
                                   void (*)(void *, unsigned));
void gr8_tile_window_area(const MtkRectangle *, double, unsigned int, MtkRectangle *);
double gr8_tile_fraction(unsigned int, unsigned int, double, int, double, int);
typedef struct { unsigned int storage[4]; } Gr8WindowEdgeConstraints;
void gr8_window_edge_constraints_init(Gr8WindowEdgeConstraints *);
void gr8_window_edge_constraints_update(Gr8WindowEdgeConstraints *, unsigned int, unsigned int, int);
EdgeConstraints gr8_window_edge_constraints_read(const Gr8WindowEdgeConstraints *);

static Gr8MaximizeTransition read_axes(void *context) {
    return ((MaximizeProbe *)context)->state;
}

static void apply_axes(void *context, unsigned action) {
    MaximizeProbe *probe = context;
    switch (action) {
    case 0:
        probe->actions |= 1;
        probe->state.current &= probe->state.requested;
        break;
    case 1:
        probe->actions |= 2;
        probe->state.current |= probe->state.requested;
        break;
    case 3: case 4: case 5:
        break;
    default:
        assert(0);
    }
}

void eval_port(const Probe *input, Decisions *output) {
    Gr8RestoreGeometry restore = {
        input->frame, input->saved, input->work_area, input->unconstrained,
        input->min_width, input->min_height, input->axes, 1,
        !!(input->old_maximize & META_MAXIMIZE_HORIZONTAL), 0
    };
    gr8_plan_restore_geometry(&restore, &output->restore);
    restore.placed = input->placed;
    output->restore_flags = gr8_plan_restore_geometry(&restore, &output->restore_target);
    output->uses_unconstrained = (output->restore_flags & 1) != 0;
    restore.restore_fullscreen = 1;
    output->fullscreen_flags = gr8_plan_restore_geometry(&restore, &output->fullscreen_target);
    MaximizeProbe maximize = { .state = { input->old_maximize, input->new_maximize, 0, 0 } };
    gr8_apply_maximize_transition(&maximize, read_axes, apply_axes);
    output->maximize_actions = maximize.actions;
    output->tile_fraction = gr8_tile_fraction(input->tile_mode, input->old_tile_mode, input->tile_fraction,
                                              input->has_match, input->match_fraction, input->was_tiled);
    if (input->tile_mode != META_TILE_NONE)
        gr8_tile_window_area(&input->work_area, output->tile_fraction, input->tile_mode, &output->tile_area);
    Gr8WindowEdgeConstraints edges;
    gr8_window_edge_constraints_init(&edges);
    gr8_window_edge_constraints_update(&edges, input->old_tile_mode, input->old_maximize, input->has_match);
    output->edges[0] = gr8_window_edge_constraints_read(&edges);
    gr8_window_edge_constraints_update(&edges, input->tile_mode, input->new_maximize, input->has_match);
    output->edges[1] = gr8_window_edge_constraints_read(&edges);
}
#endif
"#;
