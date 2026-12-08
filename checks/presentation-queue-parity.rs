// SPDX-License-Identifier: GPL-2.0-or-later

//! Compare the Rust presentation feedback queue with the pinned Mutter queue.

use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::{fs, path::Path, process::Command};

const PIN: &str = "9134e3a5869ce232bf95b77519005865747ba603";
const SOURCE: &str = "src/wayland/meta-wayland-presentation-time.c";
const STEPS: usize = 96;
const EVENTS: usize = STEPS * 7 + 32;
const REQUEST: u32 = 0;
const SCHEDULE: u32 = 1;
const EMPTY_PAINT: u32 = 2;
const PRESENT: u32 = 3;
const RESET: u32 = 4;
const CLIENT_DESTROY: u32 = 5;
const RESET_ON_PRESENT: u32 = 6;
const ADD_SURFACE: u32 = 7;
const REMOVE_SURFACE: u32 = 8;
const SET_PRIMARY_VIEW: u32 = 9;
const AFTER_PAINT: u32 = 10;
const REPLACE_ON_QUERY: u32 = 11;
const RESET_ON_QUERY: u32 = 12;
const REQUEST_PENDING: u32 = 13;
const MERGE_PENDING: u32 = 14;
const APPLY_PENDING: u32 = 15;
const RESET_PENDING: u32 = 16;
const RESET_APPLIED: u32 = 17;
const DISCARD: u32 = 1;
const SHOWN: u32 = 2;
const LOOKUP: u32 = 4;
const QUERY: u32 = 5;

#[derive(Clone, Copy)]
#[repr(C)]
struct Step {
    kind: u32,
    surface: u32,
    view: u32,
    feedback: u32,
    frame: i64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
struct Event {
    step: u32,
    outcome: u32,
    feedback: u32,
    view: u32,
    frame: i64,
}

type Replay = unsafe extern "C" fn(*const Step, usize, *mut Event, usize) -> usize;

// SAFETY: Linux dynamic loader signatures.
unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlerror() -> *const c_char;
    fn dlclose(handle: *mut c_void) -> c_int;
}

fn function<'a>(source: &'a str, signature: &str) -> &'a str {
    let tail = &source[source.rfind(signature).expect("function definition")..];
    &tail[..tail.find("\n}\n").expect("function end") + 3]
}

fn archive(file: &str) -> String {
    let output = Command::new("git")
        .args(["show", &format!("{PIN}:{file}")])
        .output()
        .expect("read archived Mutter");
    assert!(output.status.success());
    String::from_utf8(output.stdout).expect("UTF-8 archive")
}

fn original() -> String {
    let source = archive(SOURCE);
    let compositor = archive("src/wayland/meta-wayland.c");
    let mut extracted = String::new();
    for signature in [
        "static void\ndestroy_feedback_list (",
        "static struct wl_list *\nmeta_wayland_presentation_time_ensure_feedbacks (",
        "static void\non_monitors_changed (",
        "static void\non_after_paint (",
        "void\nmeta_wayland_presentation_time_present_feedbacks (",
    ] {
        extracted.push_str(function(&source, signature));
    }
    for signature in [
        "void\nmeta_wayland_compositor_add_presentation_feedback_surface (",
        "void\nmeta_wayland_compositor_remove_presentation_feedback_surface (",
    ] {
        extracted.push_str(function(&compositor, signature));
    }
    extracted.push_str(ORIGINAL);
    extracted
}

fn section<'a>(source: &'a str, begin: &str, end: &str) -> &'a str {
    let source = &source[source.find(begin).expect(begin)..];
    &source[..source.find(end).expect(end)]
}

fn matching_line<'a>(source: &'a str, text: &str) -> &'a str {
    source.lines().find(|line| line.contains(text)).expect(text)
}

fn lifecycle(port: bool) -> String {
    let source = |file: &str| {
        if port {
            fs::read_to_string(format!("mutter/{file}")).expect("read GR8 source")
        } else {
            archive(file)
        }
    };
    let presentation = source(SOURCE);
    let surface = source("src/wayland/meta-wayland-surface.c");
    let request = function(&presentation, "static void\nwp_presentation_feedback (");
    let destructor = function(
        &presentation,
        "static void\nwp_presentation_feedback_destructor (",
    );
    let reset = function(&surface, "static void\nmeta_wayland_surface_state_clear (");
    let dispose = function(&surface, "static void\nmeta_wayland_surface_dispose (");
    let merge = function(&surface, "void\nmeta_wayland_surface_state_merge_into (");
    let apply = function(&surface, "void\nmeta_wayland_surface_apply_state (");
    let mut code = if port {
        let header =
            fs::read_to_string("mutter/src/wayland/meta-wayland-presentation-time-private.h")
                .expect("read GR8 feedback declarations");
        section(
            &header,
            "void gr8_presentation_feedback_init",
            "#pragma GCC visibility pop",
        )
        .to_owned()
    } else {
        format!(
            "{}{}",
            function(
                &surface,
                "static void\nmeta_wayland_surface_state_discard_presentation_feedback ("
            ),
            function(
                &surface,
                "static void\nmeta_wayland_surface_discard_presentation_feedback ("
            )
        )
    };
    let (pending_clear, surface_clear, merge_begin, apply_begin) = if port {
        (
            section(reset, "  gr8_presentation_feedback_discard_all", "\n}"),
            section(dispose, "  gr8_presentation_feedback_discard_all", "\n\n"),
            "  gr8_presentation_feedback_replace",
            "  if (gr8_presentation_feedback_replace",
        )
    } else {
        (
            matching_line(
                reset,
                "meta_wayland_surface_state_discard_presentation_feedback (state)",
            ),
            matching_line(
                dispose,
                "meta_wayland_surface_discard_presentation_feedback (surface)",
            ),
            "  meta_wayland_surface_state_discard_presentation_feedback (to)",
            "  meta_wayland_surface_discard_presentation_feedback (surface)",
        )
    };
    let remove = matching_line(
        destructor,
        if port {
            "gr8_presentation_feedback_unlink"
        } else {
            "wl_list_remove"
        },
    );
    let head_init = |field: &str| {
        let helper = if port {
            "gr8_presentation_feedback_init"
        } else {
            "wl_list_init"
        };
        matching_line(&surface, &format!("{helper} (&{field});"))
    };
    code.push_str(&format!(
        "\nstatic void init_feedback (MetaWaylandSurface *surface, MetaWaylandSurfaceState *state) {{\n{}\n{}\n}}\n\
         static void request_feedback (MetaWaylandSurfaceState *pending, MetaWaylandPresentationFeedback *feedback) {{\n{}\n{}\n}}\n\
         static void unlink_feedback (MetaWaylandPresentationFeedback *feedback) {{\n{remove}\n}}\n\
         static void clear_pending_feedback (MetaWaylandSurfaceState *state) {{\n{pending_clear}\n}}\n\
         static void clear_applied_feedback (MetaWaylandSurface *surface) {{\n{surface_clear}\n}}\n\
         static void merge_feedback (MetaWaylandSurfaceState *from, MetaWaylandSurfaceState *to) {{\n{}\n}}\n\
         #define meta_wayland_compositor_add_presentation_feedback_surface add_surface\n\
         static void apply_feedback (MetaWaylandSurface *surface, MetaWaylandSurfaceState *state) {{\n{}\n}}\n",
        head_init("surface->presentation_time.feedback_list"),
        head_init("state->presentation_feedback_list"),
        matching_line(request, " (&feedback->link);"),
        matching_line(request, "&pending->presentation_feedback_list"),
        section(merge, merge_begin, "\n\n"),
        section(apply, apply_begin, "\n  if (surface->role)"),
    ));
    code
}

fn fixture(name: &str, native: &str, port: bool) -> CString {
    let directory = Path::new("build/presentation-queue-parity");
    fs::create_dir_all(directory).expect("fixture directory");
    let source = directory.join(format!("{name}.c"));
    let library = directory.join(format!("{name}.so"));
    fs::write(
        &source,
        format!(
            "#define PORT {}\n{NATIVE}\n{native}\n{}\n{DRIVER}",
            u8::from(port),
            lifecycle(port)
        ),
    )
    .expect("write fixture");
    let flags = Command::new("pkg-config")
        .args(["--cflags", "--libs", "gobject-2.0", "wayland-server"])
        .output()
        .expect("native flags");
    assert!(flags.status.success());
    let flags = String::from_utf8(flags.stdout).expect("UTF-8 native flags");
    let mut cc = Command::new(std::env::var_os("CC").unwrap_or_else(|| "cc".into()));
    cc.args([
        "-std=c17",
        "-Wall",
        "-Wextra",
        "-Werror",
        "-Wno-unused-parameter",
        "-fPIC",
        "-shared",
        "-Wl,--exclude-libs,ALL,--gc-sections,-z,defs",
    ])
    .arg(source);
    if port {
        cc.arg(
            std::env::var_os("GR8_WORKAREA_ARCHIVE")
                .unwrap_or_else(|| "build/mutter/src/libgr8-workarea.a".into()),
        );
    }
    assert!(
        cc.args(flags.split_whitespace())
            .args(["-lm", "-o"])
            .arg(&library)
            .status()
            .expect("compile presentation queue fixture")
            .success()
    );
    CString::new(library.as_os_str().as_encoded_bytes()).expect("fixture pathname")
}

struct Library(*mut c_void);

impl Library {
    fn open(path: &CStr) -> Self {
        // SAFETY: The pathname is terminated and points to the built fixture.
        unsafe {
            let handle = dlopen(path.as_ptr(), 2);
            if handle.is_null() {
                let error = dlerror();
                assert!(!error.is_null());
                panic!("{}", CStr::from_ptr(error).to_string_lossy());
            }
            Self(handle)
        }
    }

    fn replay(&self, steps: &[Step]) -> Vec<Event> {
        let mut events = vec![Event::default(); EVENTS];
        // SAFETY: The live library exports replay with these C layouts. The
        // slices remain allocated for the duration and C checks the output bound.
        let count = unsafe {
            let address = dlsym(self.0, c"replay".as_ptr());
            assert!(!address.is_null());
            let run: Replay = std::mem::transmute(address);
            run(
                steps.as_ptr(),
                steps.len(),
                events.as_mut_ptr(),
                events.len(),
            )
        };
        assert!(count <= events.len());
        events.truncate(count);
        events
    }
}

impl Drop for Library {
    fn drop(&mut self) {
        // SAFETY: The wrapper owns one handle and does not expose symbols.
        assert_eq!(unsafe { dlclose(self.0) }, 0);
    }
}

fn step(kind: u32, surface: u32, view: u32, feedback: u32, frame: i64) -> Step {
    Step {
        kind,
        surface,
        view,
        feedback,
        frame,
    }
}

fn generated(seed: u32) -> Vec<Step> {
    let mut random = seed;
    let mut next = || {
        random = random.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        random >> 12
    };
    let mut next_feedback = 1;
    let mut operations = Vec::with_capacity(STEPS);
    for _ in 0..STEPS {
        let kind = match next() % 16 {
            0..=5 => REQUEST,
            6..=9 => SCHEDULE,
            10 => EMPTY_PAINT,
            11..=13 => PRESENT,
            14 => CLIENT_DESTROY,
            _ => RESET,
        };
        let feedback = if kind == REQUEST {
            let id = next_feedback;
            next_feedback += 1;
            id
        } else {
            next() % next_feedback
        };
        operations.push(step(
            kind,
            next() % 5,
            next() % 3,
            feedback,
            i64::from(next() % 13) - 3,
        ));
    }
    operations
}

fn pending_lifecycle(original: &Library, candidate: &Library) {
    for seed in 0..512 {
        let mut operations = generated(seed);
        for (index, operation) in operations.iter_mut().enumerate() {
            operation.kind = match operation.kind {
                REQUEST => REQUEST_PENDING,
                SCHEDULE if index % 2 == 0 => APPLY_PENDING,
                SCHEDULE => {
                    let distance = 1 + operation.frame.rem_euclid(4) as u32;
                    operation.frame = i64::from((operation.surface + distance) % 5);
                    MERGE_PENDING
                }
                EMPTY_PAINT => AFTER_PAINT,
                RESET if index % 2 == 0 => RESET_PENDING,
                RESET => RESET_APPLIED,
                kind => kind,
            };
        }
        assert_eq!(
            candidate.replay(&operations),
            original.replay(&operations),
            "pending seed {seed}"
        );
    }

    let operations = [
        step(REQUEST_PENDING, 0, 0, 1, 0),
        step(REQUEST_PENDING, 0, 0, 2, 0),
        step(APPLY_PENDING, 0, 0, 0, 0),
        step(REQUEST_PENDING, 0, 0, 3, 0),
        step(REQUEST_PENDING, 1, 0, 4, 0),
        step(REQUEST_PENDING, 1, 0, 5, 0),
        step(CLIENT_DESTROY, 1, 0, 4, 0),
        step(MERGE_PENDING, 1, 0, 0, 0),
        step(APPLY_PENDING, 0, 0, 0, 0),
        step(AFTER_PAINT, 0, 0, 0, 2),
        step(PRESENT, 0, 0, 0, 2),
        step(REQUEST_PENDING, 0, 0, 6, 0),
        step(MERGE_PENDING, 2, 0, 0, 0),
        step(REQUEST_PENDING, 0, 0, 7, 0),
        step(RESET_PENDING, 0, 0, 0, 0),
    ];
    let actual = candidate.replay(&operations);
    assert_eq!(actual, original.replay(&operations));
    let terminal: Vec<_> = actual
        .iter()
        .filter(|event| matches!(event.outcome, DISCARD | SHOWN))
        .map(|event| (event.step, event.feedback, event.outcome))
        .collect();
    assert_eq!(
        terminal,
        [
            (7, 3, DISCARD),
            (8, 2, DISCARD),
            (8, 1, DISCARD),
            (10, 5, SHOWN),
            (12, 6, DISCARD),
            (14, 7, DISCARD),
        ],
    );
}

fn dropped_before_next_present(original: &Library, candidate: &Library) {
    let scenario = [
        step(REQUEST, 0, 0, 1, 0),
        step(SCHEDULE, 0, 0, 0, 10),
        step(REQUEST, 0, 0, 2, 0),
        step(SCHEDULE, 0, 0, 0, 11),
        step(REQUEST, 0, 0, 3, 0),
        step(SCHEDULE, 0, 0, 0, 12),
        step(REQUEST, 0, 0, 4, 0),
        step(SCHEDULE, 0, 1, 0, 4),
        step(PRESENT, 0, 0, 0, 11),
        step(PRESENT, 0, 0, 0, 12),
        step(PRESENT, 0, 1, 0, 4),
    ];
    let expected = original.replay(&scenario);
    let actual = candidate.replay(&scenario);
    assert_eq!(actual, expected);
    for (outcome, feedback, step_index) in [
        (DISCARD, 1, 8),
        (SHOWN, 2, 8),
        (SHOWN, 3, 9),
        (SHOWN, 4, 10),
    ] {
        assert!(actual.iter().any(|event| event.outcome == outcome
            && event.feedback == feedback
            && event.step == step_index));
    }
}

fn reset_during_presentation(candidate: &Library) {
    let actual = candidate.replay(&[
        step(REQUEST, 0, 0, 1, 0),
        step(REQUEST, 0, 0, 2, 0),
        step(SCHEDULE, 0, 0, 0, 2),
        step(REQUEST, 0, 0, 3, 0),
        step(SCHEDULE, 0, 0, 0, 3),
        step(RESET_ON_PRESENT, 0, 0, 0, 2),
        step(PRESENT, 0, 0, 0, 3),
    ]);
    let mut terminal: Vec<_> = actual
        .iter()
        .filter(|event| event.outcome != LOOKUP)
        .map(|event| (event.feedback, event.outcome, event.step))
        .collect();
    terminal.sort_unstable();
    assert_eq!(terminal, [(1, DISCARD, 5), (2, SHOWN, 5), (3, DISCARD, 5)]);
}

fn waiting_membership(original: &Library, candidate: &Library) {
    let operations = [
        step(REQUEST, 0, 0, 1, 0),
        step(ADD_SURFACE, 0, 0, 0, 0),
        step(SET_PRIMARY_VIEW, 1, 0, 0, 0),
        step(REQUEST, 1, 0, 2, 0),
        step(ADD_SURFACE, 1, 0, 0, 0),
        step(SET_PRIMARY_VIEW, 2, 1, 0, 0),
        step(REQUEST, 2, 0, 3, 0),
        step(ADD_SURFACE, 2, 0, 0, 0),
        step(REQUEST, 4, 0, 4, 0),
        step(ADD_SURFACE, 4, 0, 0, 0),
        step(ADD_SURFACE, 3, 0, 0, 0),
        step(ADD_SURFACE, 0, 0, 0, 0),
        step(AFTER_PAINT, 0, 0, 0, 10),
        step(PRESENT, 0, 0, 0, 10),
        step(AFTER_PAINT, 0, 0, 0, 11),
        step(PRESENT, 0, 0, 0, 11),
        step(AFTER_PAINT, 0, 1, 0, 12),
        step(PRESENT, 0, 1, 0, 12),
        step(SET_PRIMARY_VIEW, 4, 0, 0, 0),
        step(AFTER_PAINT, 0, 0, 0, 13),
        step(PRESENT, 0, 0, 0, 13),
        step(ADD_SURFACE, 1, 0, 0, 0),
    ];
    let actual = candidate.replay(&operations);
    assert_eq!(actual, original.replay(&operations));
    let queries: Vec<_> = actual
        .iter()
        .filter(|event| event.outcome == QUERY)
        .map(|event| (event.step, event.feedback))
        .collect();
    assert_eq!(
        queries,
        [
            (12, 3),
            (12, 4),
            (12, 2),
            (12, 1),
            (12, 0),
            (14, 4),
            (14, 2),
            (16, 4),
            (16, 2),
            (19, 4),
        ]
    );
    let shown: Vec<_> = actual
        .iter()
        .filter(|event| event.outcome == SHOWN)
        .map(|event| (event.feedback, event.frame))
        .collect();
    assert_eq!(shown, [(1, 10), (2, 10), (3, 12), (4, 13)]);
}

fn obsolete_view_query(candidate: &Library) {
    for reenter in [REPLACE_ON_QUERY, RESET_ON_QUERY] {
        let actual = candidate.replay(&[
            step(REQUEST, 0, 0, 1, 0),
            step(ADD_SURFACE, 0, 0, 0, 0),
            step(reenter, 0, 0, 0, 10),
            step(PRESENT, 0, 0, 0, 10),
            step(AFTER_PAINT, 0, 0, 0, 11),
            step(PRESENT, 0, 0, 0, 11),
        ]);
        let terminal: Vec<_> = actual
            .iter()
            .filter(|event| matches!(event.outcome, SHOWN | DISCARD))
            .map(|event| (event.feedback, event.outcome, event.frame))
            .collect();
        assert_eq!(terminal, [(1, SHOWN, 11)], "reentry operation {reenter}");
    }
}

fn main() {
    let original = Library::open(&fixture("original", &original(), false));
    let candidate = Library::open(&fixture("rust", CANDIDATE, true));
    for seed in 0..512 {
        let scenario = generated(seed);
        assert_eq!(
            candidate.replay(&scenario),
            original.replay(&scenario),
            "queue seed {seed}"
        );
    }
    for seed in 0..256 {
        let mut scenario = generated(seed);
        for (index, operation) in scenario.iter_mut().enumerate() {
            operation.kind = match operation.kind {
                SCHEDULE if index % 4 == 0 => AFTER_PAINT,
                SCHEDULE => ADD_SURFACE,
                EMPTY_PAINT => AFTER_PAINT,
                CLIENT_DESTROY if index % 2 == 0 => REMOVE_SURFACE,
                CLIENT_DESTROY => SET_PRIMARY_VIEW,
                kind => kind,
            };
        }
        assert_eq!(
            candidate.replay(&scenario),
            original.replay(&scenario),
            "waiting seed {seed}"
        );
    }
    pending_lifecycle(&original, &candidate);
    println!("512 pending feedback traces and directed retirement matched Mutter 51.1");
    waiting_membership(&original, &candidate);
    obsolete_view_query(&candidate);
    println!(
        "256 waiting-surface traces matched Mutter 51.1; replacement and monitor reset during paint passed"
    );
    dropped_before_next_present(&original, &candidate);
    reset_during_presentation(&candidate);
    println!(
        "512 scheduled feedback traces and stale-frame discard matched Mutter 51.1; nested monitor reset passed"
    );
}

const NATIVE: &str = r#"
#include <glib-object.h>
#include <stdint.h>
#include <wayland-util.h>

enum { REQUEST, SCHEDULE, EMPTY_PAINT, PRESENT, RESET, CLIENT_DESTROY, RESET_ON_PRESENT,
       ADD_SURFACE, REMOVE_SURFACE, SET_PRIMARY_VIEW, AFTER_PAINT, REPLACE_ON_QUERY, RESET_ON_QUERY,
       REQUEST_PENDING, MERGE_PENDING, APPLY_PENDING, RESET_PENDING, RESET_APPLIED };
enum { DISCARD = 1, SHOWN, CLIENT_DESTROYED, LOOKUP, QUERY };
enum { SURFACES = 5, FEEDBACKS = 97, VIEWS = 3 };

typedef struct {
  uint32_t kind, surface, view, feedback;
  int64_t frame;
} Step;

typedef struct {
  uint32_t step, outcome, feedback, view;
  int64_t frame;
} Event;

typedef void ClutterStage;
typedef void ClutterStageView;
typedef void MetaMonitorManager;
typedef void MetaWaylandOutput;
typedef struct { int64_t view_frame_counter; } ClutterFrameInfo;
typedef struct { int64_t frame_count; } ClutterFrame;

typedef struct {
  struct wl_list presentation_feedback_list;
} MetaWaylandSurfaceState;
typedef struct {
  GObject parent;
  struct { struct wl_list feedback_list; } presentation_time;
  MetaWaylandSurfaceState pending;
  gpointer compositor;
  ClutterStageView *primary_view;
  guint slot;
} MetaWaylandSurface;
typedef MetaWaylandSurface MetaSurfaceActor;

typedef struct {
  struct wl_list link;
  void *resource;
  void *surface;
  unsigned int id;
  gboolean live;
} MetaWaylandPresentationFeedback;

typedef struct {
  struct { GHashTable *feedbacks; GList *feedback_surfaces; } presentation_time;
} MetaWaylandCompositor;
#define MetaWaylandPresentationTime __typeof__ (((MetaWaylandCompositor *) NULL)->presentation_time)

typedef struct {
  Event *buffer;
  size_t capacity, count;
  uint32_t step;
  uint32_t view;
} Trace;

static Trace trace;

static GType surface_type (void) {
  static GType type;
  if (!type)
    type = g_type_register_static_simple (G_TYPE_OBJECT,
      PORT ? "Gr8CandidateFeedbackSurface" : "Gr8ArchivedFeedbackSurface",
      sizeof (GObjectClass), NULL, sizeof (MetaWaylandSurface), NULL, 0);
  return type;
}

static void on_surface_finalized (gpointer data, GObject *unused) {
  (*((guint *) data))--;
}

static void record (guint outcome, guint feedback, int64_t frame) {
  g_assert_cmpuint (trace.count, <, trace.capacity);
  trace.buffer[trace.count++] = (Event) { trace.step, outcome, feedback, trace.view, frame };
}

static MetaSurfaceActor *meta_wayland_surface_get_actor (MetaWaylandSurface *surface) {
  record (QUERY, surface->slot, 0);
  return surface->primary_view ? surface : NULL;
}

static gboolean meta_surface_actor_wayland_is_view_primary (MetaSurfaceActor *actor,
                                                            ClutterStageView *view) {
  return view == actor->primary_view;
}

static void unlink_feedback (MetaWaylandPresentationFeedback *feedback);

static void retire (guint outcome, MetaWaylandPresentationFeedback *feedback, int64_t frame) {
  g_assert_true (feedback->live);
  record (outcome, feedback->id, frame);
  feedback->live = FALSE;
  unlink_feedback (feedback);
  wl_list_init (&feedback->link);
}

static void meta_wayland_presentation_feedback_discard (MetaWaylandPresentationFeedback *feedback) {
  retire (DISCARD, feedback, 0);
}

static void meta_wayland_presentation_feedback_present (MetaWaylandPresentationFeedback *feedback,
                                                        ClutterFrameInfo *frame, MetaWaylandOutput *output) {
  if (output)
    retire (SHOWN, feedback, frame->view_frame_counter);
  else
    meta_wayland_presentation_feedback_discard (feedback);
}

static MetaWaylandOutput *get_output_for_stage_view (MetaWaylandCompositor *compositor,
                                                      ClutterStageView *view) {
  record (LOOKUP, 0, 0);
  return (uintptr_t) view == VIEWS ? NULL : view;
}
"#;

const ORIGINAL: &str = r#"
typedef MetaWaylandCompositor Queue;

static void init (Queue *queue) {
  queue->presentation_time.feedbacks =
    g_hash_table_new_full (NULL, NULL, NULL, (GDestroyNotify) g_hash_table_destroy);
}

static void fini (Queue *queue) {
  g_hash_table_destroy (queue->presentation_time.feedbacks);
  g_list_free (queue->presentation_time.feedback_surfaces);
}

static void reset (Queue *queue) {
  on_monitors_changed (NULL, queue);
}

static void schedule (Queue *queue, ClutterStageView *view, int64_t frame, struct wl_list *pending) {
  struct wl_list *target =
    meta_wayland_presentation_time_ensure_feedbacks (&queue->presentation_time, view, frame);
  if (pending && !wl_list_empty (pending)) {
    wl_list_insert_list (target, pending);
    wl_list_init (pending);
  }
}

static void present (Queue *queue, ClutterStageView *view, int64_t frame, gboolean reset_on_present) {
  ClutterFrameInfo info = { frame };
  g_assert_false (reset_on_present);
  meta_wayland_presentation_time_present_feedbacks (queue, view, &info);
}

static void add_surface (Queue *queue, MetaWaylandSurface *surface) {
  meta_wayland_compositor_add_presentation_feedback_surface (queue, surface);
}

static void remove_surface (Queue *queue, MetaWaylandSurface *surface) {
  meta_wayland_compositor_remove_presentation_feedback_surface (queue, surface);
}

static void after_paint (Queue *queue, ClutterStageView *view, int64_t frame, guint kind) {
  ClutterFrame painted = { frame };
  g_assert_cmpuint (kind, ==, AFTER_PAINT);
  on_after_paint (NULL, view, &painted, queue);
}
"#;

const CANDIDATE: &str = r#"
typedef struct Gr8PresentationQueue Gr8PresentationQueue;
typedef Gr8PresentationQueue *Queue;
extern Gr8PresentationQueue *gr8_presentation_queue_new (void (*discard) (MetaWaylandPresentationFeedback *));
extern void gr8_presentation_queue_take (Gr8PresentationQueue *, ClutterStageView *, int64_t, struct wl_list *);
extern void gr8_presentation_queue_present (Gr8PresentationQueue *, ClutterStageView *, int64_t, gpointer,
                                            void (*prepare) (gpointer),
                                            void (*present) (gpointer, MetaWaylandPresentationFeedback *));
extern void gr8_presentation_queue_clear (Gr8PresentationQueue *);
extern void gr8_presentation_queue_free (Gr8PresentationQueue *);
extern void gr8_presentation_queue_add_surface (Gr8PresentationQueue *, MetaWaylandSurface *);
extern void gr8_presentation_queue_remove_surface (Gr8PresentationQueue *, MetaWaylandSurface *);
extern void gr8_presentation_queue_after_paint (Gr8PresentationQueue *, ClutterStageView *, int64_t,
                                                struct wl_list *(*pending_for_view) (MetaWaylandSurface *, ClutterStageView *));

static void init (Queue *queue) {
  *queue = gr8_presentation_queue_new (meta_wayland_presentation_feedback_discard);
}

static void fini (Queue *queue) {
  gr8_presentation_queue_free (*queue);
}

static void reset (Queue *queue) {
  gr8_presentation_queue_clear (*queue);
}

static void schedule (Queue *queue, ClutterStageView *view, int64_t frame, struct wl_list *pending) {
  gr8_presentation_queue_take (*queue, view, frame, pending);
}

typedef struct {
  Queue *queue;
  ClutterStageView *view;
  ClutterFrameInfo info;
  MetaWaylandOutput *output;
  gboolean reset_on_present;
} Presentation;

static void prepare (gpointer data) {
  Presentation *p = data;
  p->output = get_output_for_stage_view (NULL, p->view);
}

static void send_presented (gpointer data, MetaWaylandPresentationFeedback *feedback) {
  Presentation *p = data;
  meta_wayland_presentation_feedback_present (feedback, &p->info, p->output);
  if (p->reset_on_present) {
    p->reset_on_present = FALSE;
    reset (p->queue);
  }
}

static void present (Queue *queue, ClutterStageView *view, int64_t frame, gboolean reset_on_present) {
  Presentation p = { .queue = queue, .view = view, .info = { frame }, .reset_on_present = reset_on_present };
  gr8_presentation_queue_present (*queue, view, frame, &p, prepare, send_presented);
}

static void add_surface (Queue *queue, MetaWaylandSurface *surface) {
  gr8_presentation_queue_add_surface (*queue, surface);
}

static void remove_surface (Queue *queue, MetaWaylandSurface *surface) {
  gr8_presentation_queue_remove_surface (*queue, surface);
}

static Queue *query_queue;
static guint query_reentry;

static struct wl_list *pending_for_view (MetaWaylandSurface *surface, ClutterStageView *view) {
  MetaSurfaceActor *actor = meta_wayland_surface_get_actor (surface);
  if (!actor || !meta_surface_actor_wayland_is_view_primary (actor, view))
    return NULL;

  if (query_reentry == REPLACE_ON_QUERY) {
    remove_surface (query_queue, surface);
    add_surface (query_queue, surface);
  } else if (query_reentry == RESET_ON_QUERY) {
    reset (query_queue);
  }
  query_reentry = AFTER_PAINT;
  return &surface->presentation_time.feedback_list;
}

static void after_paint (Queue *queue, ClutterStageView *view, int64_t frame, guint kind) {
  query_queue = queue;
  query_reentry = kind;
  gr8_presentation_queue_after_paint (*queue, view, frame, pending_for_view);
  query_queue = NULL;
}
"#;

const DRIVER: &str = r#"
size_t replay (const Step *steps, size_t count, Event *events, size_t capacity) {
  Queue queue = { 0 };
  MetaWaylandSurface *surfaces[SURFACES];
  guint live_surfaces = SURFACES;
  MetaWaylandPresentationFeedback feedbacks[FEEDBACKS] = { 0 };

  trace = (Trace) { .buffer = events, .capacity = capacity };
  for (unsigned int i = 0; i < SURFACES; i++) {
    MetaWaylandSurface *surface = g_object_new (surface_type (), NULL);
    surfaces[i] = surface;
    surface->slot = i;
    surface->primary_view = i == SURFACES - 1 ? NULL : (ClutterStageView *) (uintptr_t) (i % VIEWS + 1);
    surface->compositor = &queue;
    init_feedback (surface, &surface->pending);
    g_object_weak_ref (G_OBJECT (surface), on_surface_finalized, &live_surfaces);
  }
  init (&queue);
  for (size_t i = 0; i < count; i++) {
    const Step *step = &steps[i];
    MetaWaylandSurface *surface = surfaces[step->surface];
    struct wl_list *pending = &surface->presentation_time.feedback_list;
    MetaWaylandPresentationFeedback *feedback = &feedbacks[step->feedback];
    ClutterStageView *view = (ClutterStageView *) (uintptr_t) (step->view + 1);
    trace.step = i;
    trace.view = step->view;

    switch (step->kind) {
    case REQUEST:
    case REQUEST_PENDING:
      g_assert_false (feedback->live);
      feedback->id = step->feedback;
      feedback->live = TRUE;
      feedback->surface = surface;
      if (step->kind == REQUEST_PENDING)
        request_feedback (&surface->pending, feedback);
      else
        wl_list_insert (pending, &feedback->link);
      break;
    case MERGE_PENDING:
      merge_feedback (&surface->pending, &surfaces[step->frame]->pending);
      break;
    case APPLY_PENDING:
      apply_feedback (surface, &surface->pending);
      break;
    case RESET_PENDING:
      clear_pending_feedback (&surface->pending);
      break;
    case RESET_APPLIED:
      remove_surface (&queue, surface);
      clear_applied_feedback (surface);
      break;
    case SCHEDULE:
      schedule (&queue, view, step->frame, pending);
      break;
    case EMPTY_PAINT:
      schedule (&queue, view, step->frame, NULL);
      break;
    case PRESENT:
    case RESET_ON_PRESENT:
      present (&queue, view, step->frame, step->kind == RESET_ON_PRESENT);
      break;
    case RESET:
      reset (&queue);
      break;
    case CLIENT_DESTROY:
      if (feedback->live)
        retire (CLIENT_DESTROYED, feedback, 0);
      break;
    case ADD_SURFACE:
      add_surface (&queue, surface);
      break;
    case REMOVE_SURFACE:
      remove_surface (&queue, surface);
      break;
    case SET_PRIMARY_VIEW:
      surface->primary_view = view;
      break;
    case AFTER_PAINT:
    case REPLACE_ON_QUERY:
    case RESET_ON_QUERY:
      after_paint (&queue, view, step->frame, step->kind);
      break;
    default:
      g_assert_not_reached ();
    }
  }
  trace.step = count;
  trace.view = VIEWS;
  fini (&queue);
  for (unsigned int i = 0; i < SURFACES; i++) {
    clear_pending_feedback (&surfaces[i]->pending);
    clear_applied_feedback (surfaces[i]);
    g_object_unref (surfaces[i]);
  }
  g_assert_cmpuint (live_surfaces, ==, 0);
  for (unsigned int i = 0; i < FEEDBACKS; i++)
    g_assert_false (feedbacks[i].live);
  return trace.count;
}
"#;
