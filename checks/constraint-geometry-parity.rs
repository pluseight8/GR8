//! Compares the native constraint helpers with exact pinned Mutter C.
use std::ffi::{CStr, CString, c_int, c_uint, c_void};
use std::fs;
use std::path::Path;
use std::process::Command;
use std::ptr::null;

const REFERENCE: &str = "9134e3a5869ce232bf95b77519005865747ba603";
const SEED: u64 = 0xc13f_571c_64b2_9abd;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
struct Rect {
    x: c_int,
    y: c_int,
    width: c_int,
    height: c_int,
}

impl Rect {
    const fn new(x: c_int, y: c_int, width: c_int, height: c_int) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }
}

#[repr(C)]
struct RegionNode {
    data: *const Rect,
    next: *const RegionNode,
    prev: *const RegionNode,
}

// Neither implementation modifies the list links or reorders the spans.
fn region_nodes(rects: &[Rect]) -> Vec<RegionNode> {
    let mut nodes: Vec<_> = rects
        .iter()
        .map(|data| RegionNode {
            data,
            next: null(),
            prev: null(),
        })
        .collect();
    for index in 1..nodes.len() {
        nodes[index - 1].next = &raw const nodes[index];
        nodes[index].prev = &raw const nodes[index - 1];
    }
    nodes
}

fn writable_region_nodes(rects: &mut [Rect]) -> Vec<RegionNode> {
    let mut nodes: Vec<_> = rects
        .iter_mut()
        .map(|data| RegionNode {
            data: data as *mut Rect,
            next: null(),
            prev: null(),
        })
        .collect();
    for index in 1..nodes.len() {
        nodes[index - 1].next = &raw const nodes[index];
        nodes[index].prev = &raw const nodes[index - 1];
    }
    nodes
}

fn source_file(path: &str) -> String {
    let output = Command::new("git")
        .args(["show", &format!("{REFERENCE}:{path}")])
        .output()
        .expect("read pinned source");
    assert!(output.status.success(), "missing pinned source {path}");
    String::from_utf8(output.stdout).expect("upstream source is UTF-8")
}

fn definition<'a>(source: &'a str, name: &str) -> &'a str {
    let signature = format!("\n{name} (");
    let start = source.find(&signature).expect(name);
    let declaration = 1 + source[..start].rfind('\n').expect("C return type");
    let end = start + source[start..].find("\n}\n").expect("end of C definition") + 3;
    &source[declaration..end]
}

fn build_adapter() -> CString {
    let directory = Path::new("build/constraint-geometry-parity");
    fs::create_dir_all(directory).expect("create ignored output directory");
    let boxes = source_file("src/core/boxes.c");
    let place = source_file("src/core/place.c");
    let constraints = source_file("src/core/constraints.c");
    let mut source = String::from(
        r#"
#include <limits.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#define MIN(a, b) ((a) < (b) ? (a) : (b))
#define MAX(a, b) ((a) > (b) ? (a) : (b))
#define G_MAXINT INT_MAX
#define TRUE 1
#define FALSE 0
#define g_assert_not_reached() abort()
#define g_warning(message) record_warning(message)
typedef int gboolean;
typedef struct _GList { void *data; struct _GList *next, *prev; } GList;
typedef struct { int x, y, width, height; } MtkRectangle;
typedef struct _MetaWindow MetaWindow;
typedef struct {
  MtkRectangle anchor_rect;
  unsigned gravity, anchor, constraint_adjustment;
  int offset_x, offset_y, width, height;
  gboolean is_reactive;
  MtkRectangle parent_rect;
} MetaPlacementRule;
typedef struct { int x, y, rel_x, rel_y; } PopupPosition;
struct _MetaWindow {
  MetaWindow *parent;
  MtkRectangle frame, minimum;
  MtkRectangle *config;
  unsigned type, client_type;
  gboolean fullscreen, decorated, has_frame, placed, minimized, maximized;
  gboolean require_fully_onscreen, require_on_single_monitor, require_titlebar_visible;
  void *target_monitor;
  struct {
    MetaPlacementRule *rule;
    unsigned state;
    PopupPosition pending;
    struct { int rel_x, rel_y; } current;
  } placement;
};
typedef unsigned MetaPlacementConstraintAdjustment;
typedef unsigned FixedDirections;
enum { FIXED_DIRECTION_X = 1, FIXED_DIRECTION_Y = 2 };
typedef enum {
  META_GRAVITY_NONE, META_GRAVITY_NORTH_WEST, META_GRAVITY_NORTH,
  META_GRAVITY_NORTH_EAST, META_GRAVITY_WEST, META_GRAVITY_CENTER,
  META_GRAVITY_EAST, META_GRAVITY_SOUTH_WEST, META_GRAVITY_SOUTH,
  META_GRAVITY_SOUTH_EAST, META_GRAVITY_STATIC,
} MetaGravity;
enum {
  META_PLACEMENT_ANCHOR_TOP = 1, META_PLACEMENT_ANCHOR_BOTTOM = 2,
  META_PLACEMENT_ANCHOR_LEFT = 4, META_PLACEMENT_ANCHOR_RIGHT = 8,
  META_PLACEMENT_GRAVITY_TOP = 1, META_PLACEMENT_GRAVITY_BOTTOM = 2,
  META_PLACEMENT_GRAVITY_LEFT = 4, META_PLACEMENT_GRAVITY_RIGHT = 8,
};
enum {
  META_PLACEMENT_CONSTRAINT_ADJUSTMENT_SLIDE_X = 1,
  META_PLACEMENT_CONSTRAINT_ADJUSTMENT_SLIDE_Y = 2,
  META_PLACEMENT_CONSTRAINT_ADJUSTMENT_FLIP_X = 4,
  META_PLACEMENT_CONSTRAINT_ADJUSTMENT_FLIP_Y = 8,
  META_PLACEMENT_CONSTRAINT_ADJUSTMENT_RESIZE_X = 16,
  META_PLACEMENT_CONSTRAINT_ADJUSTMENT_RESIZE_Y = 32,
};
extern int mtk_rectangle_area (const MtkRectangle *);
extern gboolean mtk_rectangle_equal (const MtkRectangle *, const MtkRectangle *);
extern gboolean mtk_rectangle_could_fit_rect (const MtkRectangle *, const MtkRectangle *);
extern gboolean mtk_rectangle_contains_rect (const MtkRectangle *, const MtkRectangle *);
extern gboolean mtk_rectangle_overlap (const MtkRectangle *, const MtkRectangle *);
extern gboolean mtk_rectangle_intersect (const MtkRectangle *, const MtkRectangle *, MtkRectangle *);
static unsigned warning_count;
static unsigned warning_sequence;
static void record_warning (const char *message) {
  unsigned kind =
    strstr (message, "clamp") ? 1 : strstr (message, "clip") ? 2 : 3;
  ++warning_count;
  warning_sequence = (warning_sequence << 2) | kind;
}
unsigned take_reference_warnings (void) {
  unsigned old = warning_count;
  warning_count = warning_sequence = 0;
  return old;
}
unsigned take_reference_warning_sequence (void) {
  unsigned old = warning_sequence;
  warning_count = warning_sequence = 0;
  return old;
}
"#,
    );
    for symbol in [
        "meta_rectangle_resize_with_gravity",
        "meta_rectangle_could_fit_in_region",
        "meta_rectangle_contained_in_region",
        "meta_rectangle_overlaps_with_region",
        "meta_rectangle_clamp_to_fit_into_region",
        "meta_rectangle_clip_to_region",
        "meta_rectangle_shove_into_region",
        "meta_rectangle_expand_region_conditionally",
    ] {
        source.push_str(definition(&boxes, symbol));
    }
    source.push_str(definition(&place, "meta_window_process_placement"));
    source.push_str(
        r#"
typedef int ConstraintPriority;
typedef enum { ACTION_MOVE, ACTION_RESIZE, ACTION_MOVE_AND_RESIZE } ActionType;
typedef struct {
  MtkRectangle current;
  GList *usable_screen_region;
  FixedDirections fixed_directions;
  ActionType action_type;
  gboolean is_user_action;
  MtkRectangle work_area_monitor;
  int rel_x, rel_y;
  MtkRectangle temporary;
  GList *usable_monitor_region;
} ConstraintInfo;
static MetaWindow *meta_window_get_transient_for (MetaWindow *window) { return window->parent; }
static gboolean meta_window_is_attached_dialog (MetaWindow *window) { return TRUE; }
static MetaPlacementRule *meta_window_get_placement_rule (MetaWindow *window) { return window->placement.rule; }
static MtkRectangle meta_window_config_get_rect (MtkRectangle *rect) { return *rect; }
static gboolean meta_window_is_fullscreen (MetaWindow *window) { return window->fullscreen; }
static void meta_window_get_frame_rect (MetaWindow *window, MtkRectangle *frame) { *frame = window->frame; }
static void get_size_limits (MetaWindow *window, MtkRectangle *min, MtkRectangle *max) { *min = window->minimum; }
"#,
    );
    for symbol in [
        "do_screen_and_monitor_relative_constraints",
        "constrain_modal_dialog",
    ] {
        source.push_str(definition(&constraints, symbol));
    }
    source.push_str(
        r#"
gboolean constrain_region_reference (GList *region,
                                     FixedDirections fixed,
                                     ActionType action,
                                     gboolean is_user_action,
                                     gboolean check_only,
                                     const MtkRectangle *minimum,
                                     MtkRectangle *current,
                                     const MtkRectangle *parent_frame) {
  ConstraintInfo info = { *current, region, fixed, action, is_user_action };
  MetaWindow parent = { .frame = parent_frame ? *parent_frame : (MtkRectangle) { 0 } };
  MetaWindow child = { &parent, *current, *minimum };
  gboolean result = parent_frame
    ? constrain_modal_dialog (&child, &info, 0, check_only)
    : do_screen_and_monitor_relative_constraints (&child, region, &info, check_only);
  *current = info.current;
  return result;
}
"#,
    );
    append_anchored_reference(&mut source, &constraints);
    append_context_reference(&mut source, &constraints);
    let code = directory.join("constraint-geometry-reference.c");
    let library = directory.join("constraint-geometry-reference.so");
    let mtk = fs::canonicalize("build/original/mtk/mtk").expect("built original Mtk");
    fs::write(&code, source).expect("write temporary C adapter");
    let status = Command::new(std::env::var_os("CC").unwrap_or_else(|| "cc".into()))
        .args([
            "-std=c17",
            "-O2",
            "-fPIC",
            "-shared",
            "-Wl,-z,defs",
            "-include",
            "stddef.h",
        ])
        .arg(&code)
        .arg(
            std::env::var_os("GR8_CONSTRAINT_GEOMETRY_OBJECT")
                .unwrap_or_else(|| "build/mutter/src/gr8-placement.o".into()),
        )
        .arg(format!("-L{}", mtk.display()))
        .arg(format!("-Wl,-rpath,{}", mtk.display()))
        .arg("-lmutter-mtk-51")
        .args(["-lgobject-2.0", "-lglib-2.0", "-lm", "-o"])
        .arg(&library)
        .status()
        .expect("compile reference comparison");
    assert!(status.success(), "compile reference comparison");
    CString::new(library.as_os_str().as_encoded_bytes()).expect("library path")
}

fn append_context_reference(source: &mut String, constraints: &str) {
    let setup = definition(constraints, "setup_constraint_info");
    let (_, setup) = setup
        .split_once("  info->backend = backend;")
        .expect("pinned setup start");
    let (setup, _) = setup
        .split_once("  meta_window_get_work_area_for_logical_monitor")
        .expect("pinned setup ends with monitor and geometry selected");
    source.push_str(
        r#"
#define HAVE_XWAYLAND 1
#define meta_topic(topic, ...) ((void) 0)
#define META_WINDOW_TITLEBAR_HEIGHT 32
typedef unsigned MetaPlaceFlag;
typedef void MetaFrame;
enum {
  META_WINDOW_DESKTOP = 1, META_WINDOW_DOCK = 2,
  META_WINDOW_CLIENT_TYPE_X11 = 1,
  META_MOVE_RESIZE_USER_ACTION = 1 << 1,
  META_MOVE_RESIZE_MOVE_ACTION = 1 << 2,
  META_MOVE_RESIZE_RESIZE_ACTION = 1 << 3,
  META_MOVE_RESIZE_WAYLAND_FINISH_MOVE_RESIZE = 1 << 4,
  META_MOVE_RESIZE_RECT_INVALID = 1 << 14,
  META_PLACE_FLAG_CALCULATE = 1 << 2,
  FIXED_DIRECTION_NONE = 0,
};
static gboolean meta_window_config_is_any_maximized (MtkRectangle *rect) { return rect != NULL; }
static MetaFrame *meta_window_x11_get_frame (MetaWindow *window) { return window->has_frame ? window : NULL; }
static gboolean mtk_rectangle_is_empty (const MtkRectangle *rect) { return !rect->width || !rect->height; }
typedef struct {
  MtkRectangle original, requested, current, anchor, parent;
  unsigned flags;
  gboolean x11, has_rule;
  unsigned action;
  gboolean user_action;
  unsigned fixed_axes;
} Setup;
typedef struct {
  MtkRectangle rects[3];
  unsigned steps[3];
  unsigned len, available;
  gboolean anchored;
} SetupLookup;
typedef void MetaLogicalMonitor;
static void *setup_lookup (void *context, unsigned source, const MtkRectangle *rect) {
  SetupLookup *trace = context;
  if (source != 3) {
    trace->rects[trace->len] = *rect;
    trace->steps[trace->len++] = source;
  }
  return trace->available & (1u << source) ? (void *)(uintptr_t)(source + 1u) : NULL;
}
static void *meta_monitor_manager_get_logical_monitor_from_rect (SetupLookup *lookup, const MtkRectangle *rect) {
  return setup_lookup (lookup, lookup->anchored ? lookup->len : 2, rect);
}
static void *meta_monitor_manager_get_primary_logical_monitor (SetupLookup *lookup) {
  return setup_lookup (lookup, 4, &(MtkRectangle) { 0 });
}
extern void *gr8_prepare_constraint_geometry (Setup *, void *, void * (*)(void *, unsigned, const MtkRectangle *));
void *prepare_candidate (Setup *case_data, SetupLookup *lookup) {
  return gr8_prepare_constraint_geometry (case_data, lookup, setup_lookup);
}
void *prepare_reference (Setup *case_data, SetupLookup *monitor_manager) {
  MetaPlacementRule rule = { .anchor_rect = case_data->anchor, .parent_rect = case_data->parent };
  MetaWindow fixture = {
    .placement.rule = case_data->has_rule ? &rule : NULL,
    .client_type = case_data->x11 ? META_WINDOW_CLIENT_TYPE_X11 : 0,
    .target_monitor = monitor_manager->available & 8u ? (void *)(uintptr_t)4 : NULL,
  };
  MetaWindow *window = &fixture;
  MetaLogicalMonitor *logical_monitor = NULL;
  MetaPlacementRule *placement_rule;
  const MtkRectangle *orig = &case_data->original, *new = &case_data->requested;
  unsigned flags = case_data->flags, resize_gravity = 0;
  struct {
    MtkRectangle orig, current, temporary;
    int rel_x, rel_y;
    unsigned flags, action_type, resize_gravity, fixed_directions;
    gboolean is_user_action;
  } state, *info = &state;
"#,
    );
    source.push_str(setup);
    source.push_str(
        r#"
  case_data->current = state.current;
  case_data->action = state.action_type;
  case_data->user_action = state.is_user_action;
  case_data->fixed_axes = state.fixed_directions;
  return logical_monitor;
}
"#,
    );
    source.push_str(definition(constraints, "window_needs_placement"));
    source.push_str(definition(constraints, "update_onscreen_requirements"));
    source.push_str(
        r#"
gboolean needs_placement_reference (unsigned state, MetaPlaceFlag flags, const MtkRectangle *rect) {
  MetaWindow window = {
    .placed = (state & 1u) != 0,
    .config = (state & 2u) ? (MtkRectangle *)rect : NULL,
    .fullscreen = (state & 4u) != 0,
    .minimized = (state & 8u) != 0,
  };
  ConstraintInfo info = { .current = *rect };
  return window_needs_placement (&window, flags, &info);
}
unsigned requirements_reference (unsigned type, gboolean fullscreen, MtkRectangle rect,
                                  GList *screen, GList *monitor, MtkRectangle *titlebar) {
  MetaWindow window = {
    .type = type, .fullscreen = fullscreen, .client_type = META_WINDOW_CLIENT_TYPE_X11,
    .decorated = titlebar != NULL, .has_frame = titlebar != NULL,
    .frame = titlebar ? *titlebar : (MtkRectangle) { 0 },
  };
  ConstraintInfo info = {
    .current = rect, .usable_screen_region = screen, .usable_monitor_region = monitor,
  };
  update_onscreen_requirements (&window, &info);
  if (type == META_WINDOW_DESKTOP || type == META_WINDOW_DOCK || fullscreen)
    return 0;
  return 1 | (window.require_fully_onscreen << 1) | (window.require_on_single_monitor << 2)
    | ((titlebar != NULL) << 3) | (window.require_titlebar_visible << 4);
}
"#,
    );
}

fn append_anchored_reference(source: &mut String, constraints: &str) {
    for symbol in [
        "placement_rule_flip_horizontally",
        "placement_rule_flip_vertically",
        "try_flip_window_position",
        "is_custom_rule_satisfied",
    ] {
        source.push_str(definition(constraints, symbol));
    }

    // Track otherwise uninitialized intersection coordinates with a sentinel.
    // A matching sentinel in output identifies a case without upstream
    // semantics, which is checked against the Rust fallback separately.
    let rule = definition(constraints, "constrain_custom_rule");
    let (_, tail) = rule
        .split_once("  if (constraint_satisfied)\n    goto done;")
        .expect("pinned anchored placement processing");
    let (tail, _) = tail
        .split_once("\ndone:\n")
        .expect("pinned pending placement commit");
    let tail = tail.replace(
        "MtkRectangle flipped_rect, flipped_intersection;",
        "MtkRectangle flipped_rect, flipped_intersection = { -1000001, -1000002 };",
    );
    let tail = tail.replace(
        "  if (current_rule.constraint_adjustment &\n      META_PLACEMENT_CONSTRAINT_ADJUSTMENT_RESIZE_X)",
        "  *before_resize = (AnchoredFrame) { info->current, info->rel_x, info->rel_y };\n\n  if (current_rule.constraint_adjustment &\n      META_PLACEMENT_CONSTRAINT_ADJUSTMENT_RESIZE_X)",
    );
    source.push_str(
        r#"
typedef struct { MtkRectangle rect; int rel_x, rel_y; } AnchoredFrame;

extern gboolean gr8_constrain_anchored_position (const MetaPlacementRule *rule,
                                                const MtkRectangle *area,
                                                int parent_x, int parent_y,
                                                const MtkRectangle *original,
                                                AnchoredFrame *candidate,
                                                gboolean adjust);

gboolean constrain_anchor_candidate (const MetaPlacementRule *rule,
                                     const MtkRectangle *area,
                                     int parent_x, int parent_y,
                                     const MtkRectangle *original,
                                     AnchoredFrame *candidate,
                                     gboolean adjust) {
  return gr8_constrain_anchored_position (rule, area, parent_x, parent_y, original,
                                          candidate, adjust);
}

gboolean constrain_anchor_reference (MetaPlacementRule *placement_rule,
                                      const MtkRectangle *area,
                                      int parent_x, int parent_y,
                                      const MtkRectangle *original,
                                      AnchoredFrame *candidate,
                                      gboolean adjust,
                                      AnchoredFrame *before_resize) {
  MetaWindow *window = NULL;
  ConstraintInfo snapshot = {
    .current = candidate->rect,
    .work_area_monitor = *area,
    .rel_x = candidate->rel_x,
    .rel_y = candidate->rel_y,
  };
  ConstraintInfo *info = &snapshot;
  MtkRectangle intersection = { -1000001, -1000002 };
  MetaPlacementRule current_rule;
  gboolean constraint_satisfied;

  mtk_rectangle_intersect (&info->current, area, &intersection);
  constraint_satisfied = mtk_rectangle_equal (&info->current, original) &&
    is_custom_rule_satisfied (&info->current, placement_rule, &intersection);
  if (!adjust || constraint_satisfied)
    return constraint_satisfied;
"#,
    );
    source.push_str(&tail);
    source.push_str(
        r#"
done:
  *candidate = (AnchoredFrame) { info->current, info->rel_x, info->rel_y };
  return TRUE;
}
"#,
    );
    source.push_str(
        r#"
enum {
  META_PLACEMENT_STATE_UNCONSTRAINED,
  META_PLACEMENT_STATE_CONSTRAINED_PENDING,
  META_PLACEMENT_STATE_CONSTRAINED_CONFIGURED,
  META_PLACEMENT_STATE_CONSTRAINED_FINISHED,
  META_PLACEMENT_STATE_INVALIDATED,
  PRIORITY_CUSTOM_RULE = 4,
};
typedef struct {
  AnchoredFrame frame;
  MtkRectangle temporary, parent, area;
  PopupPosition pending;
  int rel_x, rel_y;
  unsigned state;
} PopupConstraint;
"#,
    );
    source.push_str(rule);
    source.push_str(
        r#"
gboolean constrain_popup_reference (MetaPlacementRule *rule, PopupConstraint *input,
                                    gboolean check_only) {
  MetaWindow parent = { .config = &input->parent };
  MetaWindow child = {
    .parent = &parent,
    .placement = { rule, input->state, input->pending, { input->rel_x, input->rel_y } },
  };
  ConstraintInfo info = {
    .current = input->frame.rect,
    .temporary = input->temporary,
    .work_area_monitor = input->area,
    .rel_x = input->frame.rel_x,
    .rel_y = input->frame.rel_y,
  };
  gboolean satisfied = constrain_custom_rule (&child, &info, PRIORITY_CUSTOM_RULE, check_only);
  input->frame = (AnchoredFrame) { info.current, info.rel_x, info.rel_y };
  input->temporary = info.temporary;
  input->state = child.placement.state;
  input->pending = child.placement.pending;
  return satisfied;
}
"#,
    );
}

// SAFETY: Linux loader APIs with the object loaded throughout the probes.
#[link(name = "dl")]
unsafe extern "C" {
    fn dlopen(name: *const core::ffi::c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const core::ffi::c_char) -> *mut c_void;
    fn dlerror() -> *const core::ffi::c_char;
    fn dlclose(handle: *mut c_void) -> c_int;
}

struct Library(*mut c_void);

impl Library {
    fn open(path: &CStr) -> Self {
        // SAFETY: The path is NUL-terminated. RTLD_NOW is 2 on Linux.
        let handle = unsafe { dlopen(path.as_ptr(), 2) };
        if handle.is_null() {
            // SAFETY: dlopen supplied a loader error on this thread.
            panic!("{}", unsafe { CStr::from_ptr(dlerror()) }.to_string_lossy());
        }
        Self(handle)
    }

    fn symbol(&self, name: &CStr) -> *mut c_void {
        // SAFETY: The handle is live and name is NUL-terminated.
        let symbol = unsafe { dlsym(self.0, name.as_ptr()) };
        assert!(!symbol.is_null(), "missing {name:?}");
        symbol
    }
}

impl Drop for Library {
    fn drop(&mut self) {
        // SAFETY: Only this value owns the handle and the calls have returned.
        assert_eq!(unsafe { dlclose(self.0) }, 0);
    }
}

macro_rules! symbol {
    ($lib:expr, $name:literal, $typ:ty) => {
        // SAFETY: The C or Rust definition has this exact native signature.
        unsafe { std::mem::transmute::<*mut c_void, $typ>($lib.symbol($name)) }
    };
}

#[derive(Clone, Copy)]
#[repr(C)]
struct PlacementRule {
    rect: Rect,
    gravity: c_uint,
    anchor: c_uint,
    constraint_adjustment: c_uint,
    offset_x: c_int,
    offset_y: c_int,
    width: c_int,
    height: c_int,
    is_reactive: c_int,
    parent_rect: Rect,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
struct AnchoredFrame {
    rect: Rect,
    rel_x: c_int,
    rel_y: c_int,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
struct PopupConstraint {
    frame: AnchoredFrame,
    temporary: Rect,
    parent: Rect,
    area: Rect,
    pending: [c_int; 4],
    rel_x: c_int,
    rel_y: c_int,
    state: c_uint,
}

type Popup = unsafe extern "C" fn(*mut PlacementRule, *mut PopupConstraint, c_int) -> c_int;

type Gravity = unsafe extern "C" fn(*const Rect, *mut Rect, c_uint, c_int, c_int);
type AnchorReference =
    unsafe extern "C" fn(*const c_void, *mut PlacementRule, *mut c_int, *mut c_int);
type Anchor = unsafe extern "C" fn(
    *const Rect,
    c_uint,
    c_uint,
    c_int,
    c_int,
    c_int,
    c_int,
    *mut c_int,
    *mut c_int,
);
type RegionQuery = unsafe extern "C" fn(*const RegionNode, *const Rect) -> c_int;
type RegionClamp =
    unsafe extern "C" fn(*const RegionNode, c_uint, *const Rect, *const Rect, *mut Rect) -> c_int;
type RegionClampReference = unsafe extern "C" fn(*const RegionNode, c_uint, *mut Rect, *const Rect);
type RegionAdjustment = unsafe extern "C" fn(*const RegionNode, c_uint, *mut Rect) -> c_int;
type RegionAdjustmentReference = unsafe extern "C" fn(*const RegionNode, c_uint, *mut Rect);
type Warnings = unsafe extern "C" fn() -> c_uint;
type RegionConstraintReference = unsafe extern "C" fn(
    *const RegionNode,
    c_uint,
    c_uint,
    c_int,
    c_int,
    *const Rect,
    *mut Rect,
    *const Rect,
) -> c_int;
type RegionConstraint = unsafe extern "C" fn(
    *const RegionNode,
    c_uint,
    c_uint,
    c_int,
    c_int,
    *const Rect,
    *mut Rect,
    extern "C" fn(c_uint),
) -> c_int;
type CenterModal = unsafe extern "C" fn(*const Rect, *mut Rect, c_int) -> c_int;
type ExpandRegion = unsafe extern "C" fn(
    *const RegionNode,
    c_int,
    c_int,
    c_int,
    c_int,
    c_int,
    c_int,
) -> *const RegionNode;
type SolveVisibility =
    unsafe extern "C" fn(*mut c_void, *const RegionNode, *mut VisibilityProbe, c_int) -> c_int;
type ConstrainVisibility = unsafe extern "C" fn(
    *mut c_void,
    *const RegionNode,
    *mut VisibilityProbe,
    c_int,
    *const VisibilityMargin,
    SolveVisibility,
) -> c_int;

#[derive(Clone, Copy, Debug)]
#[repr(C)]
struct VisibilityMargin {
    horizontal: c_int,
    top: c_int,
    bottom: c_int,
    min_width: c_int,
    min_height: c_int,
}

struct VisibilityProbe {
    region_solver: RegionConstraint,
    current: Rect,
    minimum: Rect,
    fixed: c_uint,
    action: c_uint,
    user: c_int,
    expanded: Vec<Rect>,
    calls: usize,
}

// SAFETY: Each node and its rectangle are readable for this traversal.
unsafe fn snapshot_region(mut region: *const RegionNode) -> Vec<Rect> {
    let mut snapshot = Vec::new();
    // SAFETY: The caller guarantees readable initialized nodes and spans.
    unsafe {
        while let Some(node) = region.as_ref() {
            snapshot.push(node.data.read());
            region = node.next;
        }
    }
    snapshot
}

unsafe extern "C" fn visibility_solver(
    _: *mut c_void,
    region: *const RegionNode,
    probe: *mut VisibilityProbe,
    check_only: c_int,
) -> c_int {
    // SAFETY: The synchronous probe owns the live context and mutable
    // region. Each node and its rectangle can be read during this call.
    unsafe {
        let probe = &mut *probe;
        probe.calls += 1;
        probe.expanded = snapshot_region(region);
        (probe.region_solver)(
            region,
            probe.fixed,
            probe.action,
            probe.user,
            check_only,
            &probe.minimum,
            &mut probe.current,
            warn_region,
        )
    }
}
type AnchorConstraint = unsafe extern "C" fn(
    *const PlacementRule,
    *const Rect,
    c_int,
    c_int,
    *const Rect,
    *mut AnchoredFrame,
    c_int,
) -> c_int;
type AnchorConstraintReference = unsafe extern "C" fn(
    *mut PlacementRule,
    *const Rect,
    c_int,
    c_int,
    *const Rect,
    *mut AnchoredFrame,
    c_int,
    *mut AnchoredFrame,
) -> c_int;

struct Sample {
    state: u64,
}

impl Sample {
    fn new() -> Self {
        Self { state: SEED }
    }

    fn integer(&mut self, from: c_int, to: c_int) -> c_int {
        self.state ^= self.state << 13;
        self.state ^= self.state >> 7;
        self.state ^= self.state << 17;
        from + (self.state % (1 + to - from) as u64) as c_int
    }

    fn rect(&mut self) -> Rect {
        Rect::new(
            self.integer(-1_500, 1_500),
            self.integer(-1_500, 1_500),
            self.integer(-5, 1_500),
            self.integer(-5, 1_500),
        )
    }
}

fn check_gravity_and_anchor(lib: &Library, sample: &mut Sample) {
    let gravity_before = symbol!(lib, c"meta_rectangle_resize_with_gravity", Gravity);
    let gravity_after = symbol!(lib, c"gr8_rectangle_resize_with_gravity", Gravity);
    let anchor_before = symbol!(lib, c"meta_window_process_placement", AnchorReference);
    let anchor_after = symbol!(lib, c"gr8_anchored_position", Anchor);
    for index in 0..4_096 {
        let rect = sample.rect();
        let mode = (index % 12) as c_uint;
        let width = sample.integer(-5, 1_500);
        let height = sample.integer(-5, 1_500);
        let (mut reference, mut rust) = (rect, rect);
        let mut rule = PlacementRule {
            rect,
            gravity: (index % 16) as c_uint,
            anchor: ((index / 16) % 16) as c_uint,
            constraint_adjustment: 0,
            offset_x: sample.integer(-127, 128),
            offset_y: sample.integer(-128, 127),
            width,
            height,
            is_reactive: 0,
            parent_rect: Rect::default(),
        };
        let (mut expected_x, mut expected_y, mut actual_x, mut actual_y) = (0, 0, 0, 0);
        // SAFETY: The loaded helpers borrow initialized native storage. Both
        // in-place cases deliberately alias the input and output rectangle.
        unsafe {
            gravity_before(
                &raw const reference,
                &raw mut reference,
                mode,
                width,
                height,
            );
            gravity_after(&raw const rust, &raw mut rust, mode, width, height);
            anchor_before(null(), &mut rule, &mut expected_x, &mut expected_y);
            anchor_after(
                &rule.rect,
                rule.anchor,
                rule.gravity,
                rule.width,
                rule.height,
                rule.offset_x,
                rule.offset_y,
                &mut actual_x,
                &mut actual_y,
            );
        }
        assert_eq!(
            reference, rust,
            "gravity seed={SEED:#x} case={index} old={rect:?} mode={mode} size=({width},{height})"
        );
        assert_eq!(
            (expected_x, expected_y),
            (actual_x, actual_y),
            "anchor seed={SEED:#x} case={index}"
        );
    }
}

fn check_regions(lib: &Library, sample: &mut Sample) {
    let queries = [
        (
            symbol!(lib, c"meta_rectangle_could_fit_in_region", RegionQuery),
            symbol!(lib, c"gr8_region_could_fit", RegionQuery),
        ),
        (
            symbol!(lib, c"meta_rectangle_contained_in_region", RegionQuery),
            symbol!(lib, c"gr8_region_contains", RegionQuery),
        ),
        (
            symbol!(lib, c"meta_rectangle_overlaps_with_region", RegionQuery),
            symbol!(lib, c"gr8_region_overlaps", RegionQuery),
        ),
    ];
    let clamp_before = symbol!(
        lib,
        c"meta_rectangle_clamp_to_fit_into_region",
        RegionClampReference
    );
    let clamp_after = symbol!(lib, c"gr8_region_clamp", RegionClamp);
    let adjustments = [
        (
            symbol!(
                lib,
                c"meta_rectangle_clip_to_region",
                RegionAdjustmentReference
            ),
            symbol!(lib, c"gr8_region_clip", RegionAdjustment),
        ),
        (
            symbol!(
                lib,
                c"meta_rectangle_shove_into_region",
                RegionAdjustmentReference
            ),
            symbol!(lib, c"gr8_region_shove", RegionAdjustment),
        ),
    ];
    let warnings = symbol!(lib, c"take_reference_warnings", Warnings);
    for index in 0..8_192 {
        let mut rects = [sample.rect(), sample.rect(), sample.rect(), sample.rect()];
        let mut rect = sample.rect();
        let min_size = Rect::new(0, 0, sample.integer(1, 400), sample.integer(1, 400));
        if index % 17 == 0 {
            rect.width = 0;
        }
        if index % 19 == 0 {
            rect.height = -1;
        }
        let mut region_size = (index / 4) % 5;
        if index % 20 == 0 {
            // Equal-area overlaps in opposing directions select the first
            // span; alternating the order makes that choice observable.
            rects[0] = Rect::new(rect.x, rect.y - 20, rect.width, rect.height);
            rects[1] = Rect::new(rect.x, rect.y + 20, rect.width, rect.height);
            if index % 40 == 0 {
                rects.swap(0, 1);
            }
            region_size = 2;
        }
        let nodes = region_nodes(&rects[..region_size]);
        let region = if nodes.is_empty() {
            null()
        } else {
            nodes.as_ptr()
        };
        let fixed = (index % 4) as c_uint;
        for (query, (before, after)) in queries.iter().enumerate() {
            // SAFETY: The spans, visited nodes and input are live. Neither
            // helper holds a reference after returning.
            let (expected, actual) = unsafe { (before(region, &rect), after(region, &rect)) };
            assert_eq!(
                expected, actual,
                "region query {query} seed={SEED:#x} case={index}"
            );
        }
        let (mut expected, mut actual) = (rect, rect);
        // SAFETY: The input and outputs are initialized and all list elements
        // are stable. The Rust operation reports when C must issue its warning.
        unsafe {
            clamp_before(region, fixed, &mut expected, &min_size);
            let found = clamp_after(region, fixed, &rect, &min_size, &mut actual);
            assert_eq!(
                warnings(),
                u32::from(found == 0),
                "clamp warning seed={SEED:#x} case={index}"
            );
        }
        assert_eq!(expected, actual, "clamp seed={SEED:#x} case={index}");
        for (op, (before, after)) in adjustments.iter().enumerate() {
            let (mut expected, mut actual) = (rect, rect);
            // SAFETY: Both helpers borrow the stable list for this call and
            // receive independent writable copies of the input rectangle.
            unsafe {
                before(region, fixed, &mut expected);
                let found = after(region, fixed, &mut actual);
                assert_eq!(
                    warnings(),
                    u32::from(found == 0),
                    "region operation {op} warning seed={SEED:#x} case={index}"
                );
            }
            assert_eq!(
                expected, actual,
                "region operation {op} seed={SEED:#x} case={index}"
            );
        }
    }
}

thread_local! {
    static WARN_SEQUENCE: std::cell::Cell<c_uint> = const { std::cell::Cell::new(0) };
}

extern "C" fn warn_region(kind: c_uint) {
    WARN_SEQUENCE.with(|sequence| sequence.set((sequence.get() << 2) | (kind + 1)));
}

fn check_visibility(lib: &Library, sample: &mut Sample) {
    let expand = symbol!(
        lib,
        c"meta_rectangle_expand_region_conditionally",
        ExpandRegion
    );
    let reference = symbol!(
        lib,
        c"constrain_region_reference",
        RegionConstraintReference
    );
    let port = symbol!(lib, c"gr8_constrain_visibility", ConstrainVisibility);
    let solver = symbol!(lib, c"gr8_constrain_to_region", RegionConstraint);
    let warnings = symbol!(lib, c"take_reference_warning_sequence", Warnings);
    for index in 0..4_096 {
        let current = sample.rect();
        let minimum = Rect::new(0, 0, sample.integer(1, 200), sample.integer(1, 200));
        let fixed = (index % 4) as c_uint;
        let action = ((index / 4) % 3) as c_uint;
        let user = ((index / 12) % 2) as c_int;
        let check_only = ((index / 24) % 2) as c_int;
        let mut dims = [sample.rect(), sample.rect(), sample.rect(), sample.rect()];
        let mut margin = VisibilityMargin {
            horizontal: sample.integer(0, 100),
            top: if index % 2 == 0 {
                0
            } else {
                sample.integer(0, 100)
            },
            bottom: sample.integer(-100, 100),
            min_width: sample.integer(0, 100),
            min_height: sample.integer(0, 100),
        };
        if index % 17 == 0 {
            // A frame whose titlebar is higher than the window can shrink
            // a span below the minimum, changing eligibility on reversal.
            dims[0].height = 40;
            margin.min_height = 40;
            margin.top = 0;
            margin.bottom = -1;
        }
        let count = if index % 17 == 0 { 1 } else { index % 5 };
        let (mut original, mut rust) = (dims, dims);
        let original_nodes = writable_region_nodes(&mut original[..count]);
        let rust_nodes = writable_region_nodes(&mut rust[..count]);
        let nodes = |list: &[RegionNode]| {
            if list.is_empty() {
                null()
            } else {
                list.as_ptr()
            }
        };
        let original_region = nodes(&original_nodes);
        let rust_region = nodes(&rust_nodes);
        let mut original_current = current;
        let mut probe = VisibilityProbe {
            region_solver: solver,
            current,
            minimum,
            fixed,
            action,
            user,
            expanded: Vec::new(),
            calls: 0,
        };
        // SAFETY: The two lists have disjoint writable rectangles that
        // outlive both solvers. The synchronous callback borrows the probe.
        let (expected, actual, expanded, reference_warnings) = unsafe {
            expand(
                original_region,
                margin.horizontal,
                margin.horizontal,
                margin.top,
                margin.bottom,
                margin.min_width,
                margin.min_height,
            );
            let expanded = snapshot_region(original_region);
            let expected = reference(
                original_region,
                fixed,
                action,
                user,
                check_only,
                &minimum,
                &mut original_current,
                null(),
            );
            expand(
                original_region,
                -margin.horizontal,
                -margin.horizontal,
                -margin.top,
                -margin.bottom,
                margin.min_width,
                margin.min_height,
            );
            let reference_warnings = warnings();
            let actual = port(
                std::ptr::null_mut(),
                rust_region,
                &mut probe,
                check_only,
                &margin,
                visibility_solver,
            );
            (expected, actual, expanded, reference_warnings)
        };
        let actual_warnings = WARN_SEQUENCE.with(|sequence| sequence.replace(0));
        assert_eq!(
            (
                expected,
                original_current,
                expanded,
                original,
                reference_warnings,
                1
            ),
            (
                actual,
                probe.current,
                probe.expanded,
                rust,
                actual_warnings,
                probe.calls
            ),
            "visibility seed={SEED:#x} case={index} margin={margin:?}"
        );
    }
    println!("seed={SEED:#x}: 4096 visibility region phases match Mutter 51.1");
}

fn check_region_constraints(lib: &Library, sample: &mut Sample) {
    let reference = symbol!(
        lib,
        c"constrain_region_reference",
        RegionConstraintReference
    );
    let region = symbol!(lib, c"gr8_constrain_to_region", RegionConstraint);
    let center_modal = symbol!(lib, c"gr8_center_modal", CenterModal);
    let warnings = symbol!(lib, c"take_reference_warning_sequence", Warnings);
    let mut warnings_observed = [false; 3];
    for index in 0..8_192 {
        let parent = sample.rect();
        let mut current = sample.rect();
        let minimum = Rect::new(0, 0, sample.integer(1, 200), sample.integer(1, 200));
        let mut rects = [sample.rect(), sample.rect(), sample.rect(), sample.rect()];
        let fixed = ((index / 5) % 4) as c_uint;
        let action = ((index / 20) % 3) as c_uint;
        let is_user = ((index / 60) % 2) as c_int;
        let check_only = ((index / 120) % 2) as c_int;
        let is_modal = index / 240 % 2 == 0;
        if index % 20 == 6 {
            // Partially overlapping window with a fixed axis obstructed by a
            // span that could otherwise contain its minimum dimensions.
            current = Rect::new(0, 0, 70, 60);
            rects[0] = Rect::new(40, -20, 200, 200);
        }
        let nodes = region_nodes(&rects[..(index % 5)]);
        let spans = if nodes.is_empty() {
            null()
        } else {
            nodes.as_ptr()
        };
        let parent_ptr = if is_modal { &raw const parent } else { null() };
        let (mut expected, mut actual) = (current, current);
        // SAFETY: All pointers refer to the current case. The C and Rust
        // implementations borrow the list and update separate rectangles.
        let (expected_state, actual_state, expected_warnings) = unsafe {
            let expected_state = reference(
                spans,
                fixed,
                action,
                is_user,
                check_only,
                &minimum,
                &mut expected,
                parent_ptr,
            );
            let modal_state = if is_modal {
                center_modal(&parent, &mut actual, check_only)
            } else {
                -1
            };
            let actual_state = if modal_state >= 0 {
                modal_state
            } else {
                region(
                    spans,
                    fixed,
                    action,
                    is_user,
                    check_only,
                    &minimum,
                    &mut actual,
                    warn_region,
                )
            };
            (expected_state, actual_state, warnings())
        };
        let actual_warnings = WARN_SEQUENCE.with(|sequence| sequence.replace(0));
        assert_eq!(
            (expected, expected_state, expected_warnings),
            (actual, actual_state, actual_warnings),
            "region enforcement seed={SEED:#x} case={index} current={current:?} fixed={fixed} action={action} user={is_user} check={check_only} modal={is_modal}"
        );
        let mut warning_codes = actual_warnings;
        while warning_codes != 0 {
            warnings_observed[((warning_codes & 3) - 1) as usize] = true;
            warning_codes >>= 2;
        }
    }
    assert_eq!(warnings_observed, [true; 3]);
}

fn check_anchor_constraints(lib: &Library, sample: &mut Sample) {
    let before = symbol!(
        lib,
        c"constrain_anchor_reference",
        AnchorConstraintReference
    );
    let after = symbol!(lib, c"constrain_anchor_candidate", AnchorConstraint);
    let mut without_origin = 0;
    for index in 0..8_192 {
        let parent_x = sample.integer(-1_500, 1_500);
        let parent_y = sample.integer(-1_500, 1_500);
        let area = sample.rect();
        let mut frame = AnchoredFrame {
            rect: sample.rect(),
            rel_x: sample.integer(-1_500, 1_500),
            rel_y: sample.integer(-1_500, 1_500),
        };
        if index % 17 == 0 {
            frame.rect.width = 0;
        }
        if index % 19 == 0 {
            frame.rect.height = -1;
        }
        let original = if index % 3 == 0 {
            sample.rect()
        } else {
            frame.rect
        };
        let mut rule = PlacementRule {
            rect: sample.rect(),
            gravity: (index % 16) as c_uint,
            anchor: ((index / 16) % 16) as c_uint,
            constraint_adjustment: ((index / 5) % 64) as c_uint,
            offset_x: sample.integer(-300, 300),
            offset_y: sample.integer(-300, 300),
            width: sample.integer(-4, 600),
            height: sample.integer(-4, 600),
            is_reactive: 0,
            parent_rect: Rect::default(),
        };
        for adjust in [0, 1] {
            let (mut reference, mut rust) = (frame, frame);
            let mut last_position = frame;
            // SAFETY: All native inputs and outputs are initialized and live
            // for the calls. The reference adapter retains no access.
            let (expected, actual) = unsafe {
                let expected = before(
                    &mut rule,
                    &area,
                    parent_x,
                    parent_y,
                    &original,
                    &mut reference,
                    adjust,
                    &mut last_position,
                );
                let actual = after(
                    &rule, &area, parent_x, parent_y, &original, &mut rust, adjust,
                );
                (expected, actual)
            };
            if reference.rect.x == -1_000_001 || reference.rect.y == -1_000_002 {
                without_origin += 1;
                if reference.rect.x == -1_000_001 {
                    assert_eq!(reference.rect.width, 0);
                    reference.rect.x = last_position.rect.x;
                    reference.rel_x = last_position.rel_x;
                }
                if reference.rect.y == -1_000_002 {
                    assert_eq!(reference.rect.height, 0);
                    reference.rect.y = last_position.rect.y;
                    reference.rel_y = last_position.rel_y;
                }
            }
            assert_eq!(
                (expected, reference),
                (actual, rust),
                "anchored constraint seed={SEED:#x} case={index} adjustment={:#b} apply={adjust} area={area:?} frame={frame:?}",
                rule.constraint_adjustment
            );
        }
    }
    assert!(without_origin > 0);
    println!(
        "seed={SEED:#x}: {} anchored constraint phases match Mutter 51.1, {without_origin} empty-intersection fallbacks checked separately",
        16_384 - without_origin
    );
}

fn check_popup_states(lib: &Library, sample: &mut Sample) {
    let before = symbol!(lib, c"constrain_popup_reference", Popup);
    let after = symbol!(lib, c"gr8_constrain_popup", Popup);
    for index in 0..4096 {
        let enclosed = index % 2 == 0;
        let mut rule = PlacementRule {
            rect: Rect::new(sample.integer(-25, 30), sample.integer(-25, 30), 50, 40),
            gravity: index % 16,
            anchor: (index / 16) % 16,
            constraint_adjustment: (index / 3) % if enclosed { 64 } else { 16 },
            offset_x: sample.integer(-90, 90),
            offset_y: sample.integer(-90, 90),
            width: sample.integer(20, 200),
            height: sample.integer(20, 200),
            is_reactive: ((index / 7) % 2) as c_int,
            parent_rect: Rect::new(sample.integer(-70, 80), sample.integer(-70, 80), 90, 120),
        };
        let initial = PopupConstraint {
            frame: AnchoredFrame {
                rect: Rect::new(-48, 71, rule.width, rule.height),
                rel_x: 7,
                rel_y: 82,
            },
            temporary: Rect::new(1, 2, 3, 4),
            parent: Rect::new(sample.integer(-61, 110), sample.integer(-61, 110), 150, 100),
            area: if enclosed {
                Rect::new(-500, -500, 1000, 1000)
            } else {
                Rect::new(-75, -45, 230, 180)
            },
            pending: [13, -65, 33, -85],
            rel_x: sample.integer(-100, 110),
            rel_y: sample.integer(-100, 110),
            state: index % 5,
        };
        for check in [1, 0] {
            let mut reference = initial;
            let mut rust = initial;
            let mut source_rule = rule;
            // SAFETY: Both implementations receive distinct initialized
            // rule and geometry snapshots for this synchronous evaluation.
            let (expected, actual) = unsafe {
                (
                    before(&mut source_rule, &mut reference, check),
                    after(&mut rule, &mut rust, check),
                )
            };
            assert_eq!(
                (actual, rust, rule.parent_rect),
                (expected, reference, source_rule.parent_rect),
                "popup state seed={SEED:#x} case={index} check_only={check}"
            );
        }
    }
    println!("seed={SEED:#x}: 8192 anchored popup state phases match Mutter 51.1");
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
struct ContextSetup {
    original: Rect,
    requested: Rect,
    current: Rect,
    anchor: Rect,
    parent: Rect,
    flags: c_uint,
    x11: c_int,
    has_rule: c_int,
    action: c_uint,
    user_action: c_int,
    fixed_axes: c_uint,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
struct SetupLookup {
    rects: [Rect; 3],
    steps: [c_uint; 3],
    len: c_uint,
    available: c_uint,
    anchored: c_int,
}

type Prepare = unsafe extern "C" fn(*mut ContextSetup, *mut SetupLookup) -> *mut c_void;
type Requirements = unsafe extern "C" fn(
    c_uint,
    c_int,
    Rect,
    *const RegionNode,
    *const RegionNode,
    *const Rect,
) -> c_uint;
type NeedsPlacement = unsafe extern "C" fn(c_uint, c_uint, *const Rect) -> c_int;
type Place = unsafe extern "C" fn(
    c_uint,
    c_uint,
    *const c_void,
    *mut PlacePosition,
    *mut c_void,
    unsafe extern "C" fn(*mut c_void, c_uint, *mut PlacePosition) -> c_int,
);

#[repr(C)]
struct PlacePosition {
    rect: Rect,
    parent: Rect,
    rel_x: c_int,
    rel_y: c_int,
}

unsafe extern "C" fn remember_placement(
    context: *mut c_void,
    effect: c_uint,
    _: *mut PlacePosition,
) -> c_int {
    if effect == 0 {
        // SAFETY: The caller lends a bool for the duration of this call.
        unsafe { context.cast::<bool>().write(true) };
    }
    0
}

fn check_constraint_context(lib: &Library, sample: &mut Sample) {
    let before = symbol!(lib, c"prepare_reference", Prepare);
    let after = symbol!(lib, c"prepare_candidate", Prepare);
    let require_before = symbol!(lib, c"requirements_reference", Requirements);
    let require_after = symbol!(lib, c"gr8_onscreen_requirements", Requirements);
    let needs = symbol!(lib, c"needs_placement_reference", NeedsPlacement);
    let place = symbol!(lib, c"gr8_place_window_for_constraints", Place);
    for index in 0..8192 {
        let original = sample.rect();
        let requested = match index % 4 {
            0 => Rect::new(original.x, original.y, original.width, index % 600 - 3),
            1 => Rect::new(original.x, original.y, index % 600 - 3, original.height),
            2 => original,
            _ => sample.rect(),
        };
        let mut reference = ContextSetup {
            original,
            requested,
            anchor: sample.rect(),
            parent: sample.rect(),
            flags: [1 << 2, 1 << 3, (1 << 2) | (1 << 3), 1 << 4][index as usize / 4 % 4]
                | if index & 16 != 0 { 1 << 1 } else { 0 }
                | if index & 32 != 0 { 1 << 14 } else { 0 },
            x11: c_int::from(index & 64 != 0),
            has_rule: c_int::from(index & 128 != 0),
            ..ContextSetup::default()
        };
        let mut rust = reference;
        let mut reference_lookup = SetupLookup {
            anchored: reference.has_rule,
            available: (index as c_uint / 256) % 32,
            ..SetupLookup::default()
        };
        let mut rust_lookup = reference_lookup;
        // SAFETY: Both synchronous models receive initialized state and
        // their monitor fixtures hold the returned identities.
        let (expected, actual) = unsafe {
            (
                before(&mut reference, &mut reference_lookup),
                after(&mut rust, &mut rust_lookup),
            )
        };
        assert_eq!(
            (actual, rust, rust_lookup),
            (expected, reference, reference_lookup),
            "constraint setup seed={SEED:#x} case={index}"
        );

        let screen = [sample.rect(), original];
        let monitor = [sample.rect()];
        let screen = region_nodes(if index & 1 == 0 {
            &screen
        } else {
            &screen[..1]
        });
        let monitor = region_nodes(if index & 2 == 0 {
            &monitor
        } else {
            &monitor[..0]
        });
        let title_rect = Rect::new(original.x, original.y, original.width, 32);
        let titlebar = if index & 4 == 0 {
            &title_rect
        } else {
            std::ptr::null()
        };
        let kind = (index as c_uint / 8) % 5;
        let fullscreen = c_int::from(index & 64 != 0);
        let screen = screen.first().map_or(std::ptr::null(), std::ptr::from_ref);
        let monitor = monitor.first().map_or(std::ptr::null(), std::ptr::from_ref);
        // SAFETY: The test owns the linked lists and the possible titlebar.
        let (expected, actual) = unsafe {
            (
                require_before(kind, fullscreen, requested, screen, monitor, titlebar),
                require_after(kind, fullscreen, requested, screen, monitor, titlebar),
            )
        };
        assert_eq!(
            actual, expected,
            "onscreen requirements seed={SEED:#x} case={index}"
        );

        let state = index as c_uint % 16;
        let flags = (index as c_uint / 16) % 8;
        let mut called = false;
        let mut position = PlacePosition {
            rect: requested,
            parent: original,
            rel_x: 0,
            rel_y: 0,
        };
        // SAFETY: Place uses a live position and a bool for its synchronous
        // callback. The null rule selects ordinary placement.
        let expected = unsafe {
            place(
                state,
                flags,
                std::ptr::null(),
                &mut position,
                std::ptr::from_mut(&mut called).cast(),
                remember_placement,
            );
            needs(state, flags, &requested) != 0
        };
        assert_eq!(
            called, expected,
            "placement eligibility seed={SEED:#x} case={index}"
        );
    }
    println!(
        "seed={SEED:#x}: 8192 each constraint setup, requirement and placement applicability phases match Mutter 51.1"
    );
}

fn main() {
    let library = Library::open(&build_adapter());
    let mut sample = Sample::new();
    check_gravity_and_anchor(&library, &mut sample);
    check_regions(&library, &mut sample);
    check_region_constraints(&library, &mut sample);
    println!(
        "seed={SEED:#x}: 4096 gravity cases, 4096 anchored positions, 49152 region operations and 8192 screen, monitor and modal constraints match Mutter 51.1"
    );
    check_anchor_constraints(&library, &mut sample);
    check_popup_states(&library, &mut sample);
    check_visibility(&library, &mut sample);
    check_constraint_context(&library, &mut sample);
}
