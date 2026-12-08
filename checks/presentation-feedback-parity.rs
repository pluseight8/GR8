// SPDX-License-Identifier: GPL-2.0-or-later

//! Compare the archived and current native presentation event adapters.

use std::{
    ffi::{CString, c_char, c_int, c_void},
    fs,
    path::Path,
    process::Command,
};

const PIN: &str = "9134e3a5869ce232bf95b77519005865747ba603";
const SOURCE: &str = "src/wayland/meta-wayland-presentation-time.c";

unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlclose(handle: *mut c_void) -> c_int;
}

fn block<'a>(source: &'a str, begin: &str) -> &'a str {
    let start = source.find(begin).expect("first presentation function");
    let present = source[start..]
        .find("\nvoid\nmeta_wayland_presentation_feedback_present (")
        .expect("presentation function");
    let last = source[start + present..]
        .find("\n}\n")
        .expect("presentation function end");
    &source[start..start + present + last + 3]
}

fn build_fixture() -> CString {
    let output = Command::new("git")
        .args(["show", &format!("{PIN}:{SOURCE}")])
        .output()
        .unwrap();
    assert!(output.status.success());
    let original = String::from_utf8(output.stdout).unwrap();
    let current = fs::read_to_string(format!("mutter/{SOURCE}")).unwrap();
    let old = block(
        &original,
        "static void\nmaybe_update_presentation_sequence (",
    );
    let port = block(
        &current,
        "typedef struct\n{\n  const MetaWaylandOutput *output;",
    );
    let dir = Path::new("build/presentation-feedback-parity");
    fs::create_dir_all(dir).unwrap();
    let fixture = dir.join("fixture.c");
    let library = dir.join("fixture.so");
    fs::write(
        &fixture,
        format!(
            "{NATIVE}\n#define presentation_time legacy_presentation_time\n\
             #define meta_wayland_presentation_feedback_present archived_feedback_present\n{old}\n\
             #undef presentation_time\n#undef meta_wayland_presentation_feedback_present\n\
             {port}\n{DRIVER}"
        ),
    )
    .unwrap();
    let flags = Command::new("pkg-config")
        .args(["--cflags", "--libs", "gobject-2.0"])
        .output()
        .unwrap();
    assert!(flags.status.success());
    let flags = String::from_utf8(flags.stdout).unwrap();
    assert!(
        Command::new("cc")
            .args([
                "-std=c17",
                "-Wall",
                "-Wextra",
                "-Werror",
                "-fPIC",
                "-shared",
                "-Wl,-z,defs"
            ])
            .arg(fixture)
            .arg("build/mutter/src/gr8-placement.o")
            .args(flags.split_whitespace())
            .args(["-lm", "-o"])
            .arg(&library)
            .status()
            .unwrap()
            .success()
    );
    CString::new(library.as_os_str().as_encoded_bytes()).unwrap()
}

fn main() {
    let path = build_fixture();
    // SAFETY: The produced library remains loaded while calling its exports.
    let library = unsafe { dlopen(path.as_ptr(), 2) };
    assert!(!library.is_null());
    // SAFETY: The exported symbol name is NUL-terminated.
    let entry = unsafe { dlsym(library, c"run_cases".as_ptr()) };
    assert!(!entry.is_null());
    // SAFETY: The fixture defines an argument-free C entry point.
    let run: unsafe extern "C" fn() = unsafe { std::mem::transmute(entry) };
    // SAFETY: The fixture constructs all inputs and owns them until return.
    unsafe { run() };
    // SAFETY: The code pointer is not used after closing the library.
    assert_eq!(unsafe { dlclose(library) }, 0);
    println!("1,024 seeded presentation feedback sequences matched Mutter 51.1");
}

const NATIVE: &str = r#"
#include <glib.h>
#include <limits.h>
#include <stdint.h>

enum { CLUTTER_FRAME_INFO_FLAG_HW_CLOCK = 1, CLUTTER_FRAME_INFO_FLAG_ZERO_COPY = 2,
       CLUTTER_FRAME_INFO_FLAG_VSYNC = 4 };
enum { WP_PRESENTATION_FEEDBACK_KIND_VSYNC = 1, WP_PRESENTATION_FEEDBACK_KIND_HW_CLOCK = 2,
       WP_PRESENTATION_FEEDBACK_KIND_HW_COMPLETION = 4, WP_PRESENTATION_FEEDBACK_KIND_ZERO_COPY = 8 };
enum { META_CRTC_REFRESH_RATE_MODE_VARIABLE = 1 };

typedef struct wl_resource { guint client; int version; guint id; } WlResource;
typedef struct { int vrr; } MetaMonitorMode;
typedef struct { MetaMonitorMode mode; GList *resources; } MetaWaylandOutput;
typedef struct {
  struct {
    MetaWaylandOutput *last_output;
    unsigned int last_output_sequence;
    gboolean is_last_output_sequence_valid;
    int64_t last_view_frame_counter;
    uint64_t sequence;
  } legacy_presentation_time;
  struct { uint64_t sequence[4]; } presentation_time;
} MetaWaylandSurface;
typedef struct { MetaWaylandSurface *surface; WlResource *resource; } MetaWaylandPresentationFeedback;
typedef struct {
  int64_t view_frame_counter;
  union { int64_t presentation_time; int64_t legacy_presentation_time; };
  guint sequence, flags;
  float refresh_rate;
} ClutterFrameInfo;

typedef struct { guint type; uint32_t args[7]; } Event;
typedef struct { Event events[8]; guint count; } Trace;
static Trace *trace;

static void record (Event event) {
  g_assert_cmpuint (trace->count, <, G_N_ELEMENTS (trace->events));
  trace->events[trace->count++] = event;
}

#undef g_warning
#undef g_warning_once
#define g_warning(...) record((Event) {1, {0}})
#define g_warning_once(...) record((Event) {2, {0}})

extern void gr8_presentation_sequence_init (void *state);

static int64_t us2s (int64_t us) { return us / G_USEC_PER_SEC; }
static int64_t us2ns (int64_t us) { return us * 1000; }
static int64_t s2us (int64_t s) { return s * G_USEC_PER_SEC; }
static int64_t s2ns (int64_t s) { return us2ns (s2us (s)); }
static MetaMonitorMode *meta_wayland_output_get_monitor_mode (MetaWaylandOutput *output) { return &output->mode; }
static int meta_monitor_mode_get_refresh_rate_mode (MetaMonitorMode *mode) { return mode->vrr; }
static int wl_resource_get_version (WlResource *resource) { return resource->version; }
static const GList *meta_wayland_output_get_resources (MetaWaylandOutput *output) { return output->resources; }

static void meta_wayland_presentation_feedback_discard (MetaWaylandPresentationFeedback *feedback) {
  record ((Event) {3, {feedback->resource->id}});
}

static void wp_presentation_feedback_send_sync_output (WlResource *feedback, WlResource *output) {
  record ((Event) {4, {feedback->id, output->id}});
}

static void wp_presentation_feedback_send_presented (WlResource *feedback, uint32_t seconds_hi, uint32_t seconds_lo,
                                                     uint32_t ns, uint32_t refresh, uint32_t seq_hi, uint32_t seq_lo,
                                                     uint32_t flags) {
  g_assert_cmpuint (feedback->id, ==, 4);
  record ((Event) {5, {seconds_hi, seconds_lo, ns, refresh, seq_hi, seq_lo, flags}});
}

static void wl_resource_destroy (WlResource *resource) { record ((Event) {6, {resource->id}}); }
"#;

const DRIVER: &str = r#"
static uint32_t next (uint32_t *seed) {
  *seed = *seed * UINT32_C (1664525) + UINT32_C (1013904223);
  return *seed;
}

void run_cases (void) {
  const float refresh[] = {23.976f, 60.f, 59.94f, 143.985f, 360.f};
  const guint sequences[] = {0, 0, UINT_MAX, UINT_MAX, 0, 0, 2, 20};
  uint32_t seed = UINT32_C (0x4ab91731);
  WlResource output_resources[3] = {{1, 4, 1}, {2, 4, 2}, {1, 2, 3}};
  GList third = {&output_resources[2], NULL, NULL};
  GList second = {&output_resources[1], &third, NULL};
  GList first = {&output_resources[0], &second, NULL};
  MetaWaylandOutput outputs[2] = {{{0}, &first}, {{1}, &second}};
  for (guint sample = 0; sample < 1024; sample++) {
    MetaWaylandSurface old_surface = {0}, new_surface = {0};
    gr8_presentation_sequence_init (new_surface.presentation_time.sequence);
    for (guint step = 0; step < 32; step++) {
      uint32_t bits = next (&seed) >> 16;
      WlResource feedback = {1, 1 + (bits & 1), 4};
      MetaWaylandPresentationFeedback old_frame = {&old_surface, &feedback}, new_frame = {&new_surface, &feedback};
      MetaWaylandOutput *output = bits & 2 ? &outputs[0] : &outputs[1];
      if (step < 6)
        output = &outputs[0];
      else if ((bits & 12) == 12)
        output = NULL;
      ClutterFrameInfo frame = {
        .view_frame_counter = step / 2,
        .presentation_time = (int64_t) next (&seed) * INT64_C (1000003) +
                             (sample & 1 ? INT64_C (10000000000000000) : 0),
        .sequence = sequences[step % G_N_ELEMENTS (sequences)],
        .flags = step < 6 ? CLUTTER_FRAME_INFO_FLAG_VSYNC : (bits >> 4) % 8,
        .refresh_rate = refresh[(bits >> 7) % G_N_ELEMENTS (refresh)],
      };
      Trace expected = {0}, actual = {0};
      trace = &expected;
      archived_feedback_present (&old_frame, &frame, output);
      trace = &actual;
      meta_wayland_presentation_feedback_present (&new_frame, &frame, output);
      g_assert_cmpuint (expected.count, ==, actual.count);
      for (guint event = 0; event < expected.count; event++) {
        g_assert_cmpuint (expected.events[event].type, ==, actual.events[event].type);
        for (guint arg = 0; arg < G_N_ELEMENTS (expected.events[event].args); arg++)
          g_assert_cmpuint (expected.events[event].args[arg], ==, actual.events[event].args[arg]);
      }
    }
  }
}
"#;
