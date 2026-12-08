// SPDX-License-Identifier: GPL-2.0-or-later

//! Compare the Rust presentation feedback queue with the pinned Mutter queue.

use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::{fs, path::Path, process::Command};

const PIN: &str = "9134e3a5869ce232bf95b77519005865747ba603";
const SOURCE: &str = "src/wayland/meta-wayland-presentation-time.c";
const STEPS: usize = 96;
const EVENTS: usize = STEPS * 2 + 32;
const REQUEST: u32 = 0;
const SCHEDULE: u32 = 1;
const EMPTY_PAINT: u32 = 2;
const PRESENT: u32 = 3;
const RESET: u32 = 4;
const CLIENT_DESTROY: u32 = 5;
const RESET_ON_PRESENT: u32 = 6;
const DISCARD: u32 = 1;
const SHOWN: u32 = 2;
const LOOKUP: u32 = 4;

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

fn original() -> String {
    let output = Command::new("git")
        .args(["show", &format!("{PIN}:{SOURCE}")])
        .output()
        .expect("read archived Mutter");
    assert!(output.status.success());
    let source = String::from_utf8(output.stdout).expect("UTF-8 archive");
    let mut extracted = String::new();
    for signature in [
        "static void\ndestroy_feedback_list (",
        "static struct wl_list *\nmeta_wayland_presentation_time_ensure_feedbacks (",
        "static void\non_monitors_changed (",
        "void\nmeta_wayland_presentation_time_present_feedbacks (",
    ] {
        extracted.push_str(function(&source, signature));
    }
    extracted.push_str(ORIGINAL);
    extracted
}

fn fixture(name: &str, native: &str, port: bool) -> CString {
    let directory = Path::new("build/presentation-queue-parity");
    fs::create_dir_all(directory).expect("fixture directory");
    let source = directory.join(format!("{name}.c"));
    let library = directory.join(format!("{name}.so"));
    fs::write(&source, format!("{NATIVE}\n{native}\n{DRIVER}")).expect("write fixture");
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
    dropped_before_next_present(&original, &candidate);
    reset_during_presentation(&candidate);
    println!(
        "512 scheduled feedback traces and stale-frame discard matched Mutter 51.1; nested monitor reset passed"
    );
}

const NATIVE: &str = r#"
#include <glib.h>
#include <stdint.h>
#include <wayland-util.h>

enum { REQUEST, SCHEDULE, EMPTY_PAINT, PRESENT, RESET, CLIENT_DESTROY, RESET_ON_PRESENT };
enum { DISCARD = 1, SHOWN, CLIENT_DESTROYED, LOOKUP };
enum { SURFACES = 5, FEEDBACKS = 97, VIEWS = 3 };

typedef struct {
  uint32_t kind, surface, view, feedback;
  int64_t frame;
} Step;

typedef struct {
  uint32_t step, outcome, feedback, view;
  int64_t frame;
} Event;

typedef void ClutterStageView;
typedef void MetaMonitorManager;
typedef void MetaWaylandOutput;
typedef struct { int64_t view_frame_counter; } ClutterFrameInfo;

typedef struct {
  struct wl_list link;
  void *resource;
  void *surface;
  unsigned int id;
  gboolean live;
} MetaWaylandPresentationFeedback;

typedef struct {
  struct { GHashTable *feedbacks; } presentation_time;
} MetaWaylandCompositor;
#define MetaWaylandPresentationTime __typeof__ (((MetaWaylandCompositor *) NULL)->presentation_time)

typedef struct {
  Event *buffer;
  size_t capacity, count;
  uint32_t step;
  uint32_t view;
} Trace;

static Trace trace;

static void record (guint outcome, guint feedback, int64_t frame) {
  g_assert_cmpuint (trace.count, <, trace.capacity);
  trace.buffer[trace.count++] = (Event) { trace.step, outcome, feedback, trace.view, frame };
}

static void retire (guint outcome, MetaWaylandPresentationFeedback *feedback, int64_t frame) {
  g_assert_true (feedback->live);
  record (outcome, feedback->id, frame);
  feedback->live = FALSE;
  wl_list_remove (&feedback->link);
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
"#;

const DRIVER: &str = r#"
size_t replay (const Step *steps, size_t count, Event *events, size_t capacity) {
  Queue queue = { 0 };
  struct wl_list pending[SURFACES];
  MetaWaylandPresentationFeedback feedbacks[FEEDBACKS] = { 0 };

  trace = (Trace) { .buffer = events, .capacity = capacity };
  for (unsigned int i = 0; i < SURFACES; i++)
    wl_list_init (&pending[i]);
  init (&queue);
  for (size_t i = 0; i < count; i++) {
    const Step *step = &steps[i];
    struct wl_list *surface = &pending[step->surface];
    MetaWaylandPresentationFeedback *feedback = &feedbacks[step->feedback];
    ClutterStageView *view = (ClutterStageView *) (uintptr_t) (step->view + 1);
    trace.step = i;
    trace.view = step->view;

    switch (step->kind) {
    case REQUEST:
      g_assert_false (feedback->live);
      feedback->id = step->feedback;
      feedback->live = TRUE;
      wl_list_insert (surface, &feedback->link);
      break;
    case SCHEDULE:
      schedule (&queue, view, step->frame, surface);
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
    default:
      g_assert_not_reached ();
    }
  }
  trace.step = count;
  trace.view = VIEWS;
  fini (&queue);
  for (unsigned int i = 0; i < SURFACES; i++) {
    struct wl_list *head = &pending[i];
    while (!wl_list_empty (head)) {
      MetaWaylandPresentationFeedback *feedback = wl_container_of (head->next, feedback, link);
      meta_wayland_presentation_feedback_discard (feedback);
    }
  }
  for (unsigned int i = 0; i < FEEDBACKS; i++)
    g_assert_false (feedbacks[i].live);
  return trace.count;
}
"#;
