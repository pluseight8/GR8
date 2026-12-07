// SPDX-License-Identifier: GPL-2.0-or-later

//! Compare the archived startup sequence registry and timer against GR8.

use std::ffi::{CString, c_char, c_int, c_void};
use std::{fs, path::Path, process::Command};

const PIN: &str = "9134e3a5869ce232bf95b77519005865747ba603";
const STEPS: usize = 14;
const SEQUENCES: usize = 6;
const EVENTS: usize = 40;

const ADD: u32 = 0;
const COMPLETE: u32 = 1;
const REMOVE: u32 = 2;
const TICK: u32 = 3;
const OBSERVE: u32 = 4;

const CONNECTED: i64 = 1;
const CHANGED: i64 = 3;
const CHECKED: i64 = 4;
const EXPIRED: i64 = 5;
const TIMED_OUT: i64 = 6;
const TIMER_ADDED: i64 = 8;
const TIMER_NAMED: i64 = 9;
const TIMER_REMOVED: i64 = 10;

#[repr(C)]
#[derive(Clone, Copy, Debug)]
struct Step {
    time: u64,
    action: u32,
    slot: u32,
    flags: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Event(i64, i64, i64);

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Trace {
    events: [Event; EVENTS],
    count: u32,
    pending: u32,
    source: u32,
    order: [u32; SEQUENCES],
    lookup: [u32; SEQUENCES],
}

impl Default for Trace {
    fn default() -> Self {
        Self {
            events: [Event::default(); EVENTS],
            count: 0,
            pending: 0,
            source: 0,
            order: [0; SEQUENCES],
            lookup: [0; SEQUENCES],
        }
    }
}

// SAFETY: Linux dynamic loader signatures.
unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlclose(handle: *mut c_void) -> c_int;
}

fn block<'a>(source: &'a str, begin: &str, end: &str) -> &'a str {
    source
        .split_once(begin)
        .expect(begin)
        .1
        .split_once(end)
        .expect(end)
        .0
}

fn build_fixture() -> CString {
    let output = Command::new("git")
        .args(["show", &format!("{PIN}:src/core/startup-notification.c")])
        .output()
        .expect("read pinned startup notification code");
    assert!(output.status.success());
    let archive = String::from_utf8(output.stdout).expect("UTF-8 source");
    let timeout_ms = block(&archive, "#define STARTUP_TIMEOUT_MS ", "\n");
    let collect_data = block(&archive, "typedef struct\n{\n", "\n} CollectTimedOutData;");
    let archived = [
        (
            "gboolean",
            "meta_startup_notification_has_pending_sequences",
        ),
        ("void", "meta_startup_sequence_complete"),
        ("void", "on_sequence_completed"),
        ("void", "meta_startup_notification_add_sequence"),
        ("void", "collect_timed_out_foreach"),
        ("gboolean", "startup_sequence_timeout"),
        ("void", "meta_startup_notification_ensure_timeout"),
        ("void", "meta_startup_notification_remove_sequence"),
        (
            "MetaStartupSequence *",
            "meta_startup_notification_lookup_sequence",
        ),
    ]
    .map(|(result, name)| {
        let body = block(&archive, &format!("\n{name} ("), "\n}\n");
        format!("static {result}\n{name} ({body}\n}}\n")
    })
    .join("\n");

    let directory = Path::new("build/startup-sequence-parity");
    fs::create_dir_all(directory).expect("fixture directory");
    let source = directory.join("fixture.c");
    let library = directory.join("fixture.so");
    fs::write(
        &source,
        format!(
            "{HEADER}\n#define STARTUP_TIMEOUT_MS {timeout_ms}\n\
             typedef struct {{\n{collect_data}\n}} CollectTimedOutData;\n{archived}\n{DRIVER}"
        ),
    )
    .expect("write comparison fixture");

    let flags = Command::new("pkg-config")
        .args(["--cflags", "--libs", "gobject-2.0"])
        .output()
        .expect("GLib flags");
    assert!(flags.status.success());
    let flags = String::from_utf8(flags.stdout).expect("UTF-8 flags");
    let compiler = std::env::var_os("CC").unwrap_or_else(|| "cc".into());
    let object = std::env::var_os("GR8_PLACEMENT_OBJECT")
        .unwrap_or_else(|| "build/mutter/src/gr8-placement.o".into());
    assert!(
        Command::new(compiler)
            .args([
                "-std=c17",
                "-Wall",
                "-Wextra",
                "-Werror",
                "-fPIC",
                "-shared",
                "-Wl,-z,defs"
            ])
            .arg(&source)
            .arg(object)
            .args(flags.split_whitespace())
            .arg("-lm")
            .arg("-o")
            .arg(&library)
            .status()
            .expect("compile startup sequence fixture")
            .success()
    );
    CString::new(library.as_os_str().as_encoded_bytes()).expect("fixture path")
}

fn scenario(base: u64, offsets: [u64; 4], app_flags: [u32; 4]) -> [Step; STEPS] {
    let step = |time, action, slot, flags| Step {
        time,
        action,
        slot,
        flags,
    };
    [
        step(base + offsets[0], ADD, 0, app_flags[0]),
        step(base + offsets[1], ADD, 1, app_flags[1]),
        step(base + offsets[2], ADD, 2, app_flags[2]),
        step(base + offsets[3], ADD, 3, app_flags[3]),
        step(base + 15_000, TICK, 0, 0),
        step(0, COMPLETE, 3, 0),
        step(base + 15_001, TICK, 0, 0),
        step(base + 15_500, TICK, 0, 0),
        step(base + 16_000, ADD, 4, 1),
        step(0, REMOVE, 4, 0),
        step(base + 16_001, TICK, 0, 0),
        step(base + 16_002, ADD, 5, 1),
        step(0, COMPLETE, 5, 0),
        step(0, REMOVE, 5, 0),
    ]
}

fn main() {
    let path = build_fixture();
    // SAFETY: Keep the produced library loaded while its functions are called.
    let library = unsafe { dlopen(path.as_ptr(), 2) };
    assert!(!library.is_null());
    // SAFETY: The symbol name is NUL-terminated and the library is live.
    let symbol = unsafe { dlsym(library, c"run_startup_fixture".as_ptr()) };
    assert!(!symbol.is_null());
    type Probe = unsafe extern "C" fn(c_int, *const Step, *mut Trace);
    // SAFETY: The fixture defines this exact function signature.
    let probe = unsafe { std::mem::transmute::<*mut c_void, Probe>(symbol) };
    let run = |original, steps: &[Step; STEPS]| {
        let mut trace = [Trace::default(); STEPS];
        // SAFETY: The fixture reads and writes exactly STEPS array elements.
        unsafe { probe(original, steps.as_ptr(), trace.as_mut_ptr()) };
        trace
    };
    let compare = |steps: &[Step; STEPS]| {
        let original = run(1, steps);
        let port = run(0, steps);
        for (index, ((step, original), port)) in steps.iter().zip(&original).zip(&port).enumerate()
        {
            assert_eq!(original, port, "step {index}: {step:?}");
        }
        original
    };

    // Register the third sequence more recently than the second but give it an older timestamp.
    let trace = compare(&scenario(1_000, [0, 180, 90, 50], [1, 0, 1, 1]));
    assert_eq!(
        &trace[0].events[..4],
        &[
            Event(CONNECTED, 1, 0),
            Event(TIMER_ADDED, 0, 1),
            Event(TIMER_NAMED, 0, 1),
            Event(CHANGED, 1, 0),
        ]
    );
    assert_eq!(trace[3].order, [4, 3, 2, 1, 0, 0]);
    assert_eq!(trace[3].lookup[0], 2);
    assert!(trace[4].events.contains(&Event(CHECKED, 1, 15_000)));
    assert!(!trace[4].events.iter().any(|event| event.0 == EXPIRED));
    assert_eq!(trace[6].lookup[0], 2);
    let expired = trace[7]
        .events
        .iter()
        .filter(|event| event.0 == EXPIRED)
        .map(|event| event.1)
        .collect::<Vec<_>>();
    assert_eq!(expired, [2, 3, 4]);
    assert!(trace[7].events.contains(&Event(TIMED_OUT, 2, 0)));
    assert!(!trace[7].events.contains(&Event(TIMED_OUT, 4, 0)));
    assert_eq!(trace[7].pending, 0);
    assert_eq!(trace[7].source, 0);
    assert!(trace[9].events.contains(&Event(TIMER_REMOVED, 0, 2)));
    assert_eq!(trace[12].pending, 0);
    assert_eq!(trace[13].order, [0; SEQUENCES]);

    let mut reentry = [Step {
        time: 0,
        action: OBSERVE,
        slot: 0,
        flags: 0,
    }; STEPS];
    reentry[..4].copy_from_slice(&[
        Step {
            time: 1_000,
            action: ADD,
            slot: 0,
            flags: 1,
        },
        Step {
            time: 1_001,
            action: ADD,
            slot: 1,
            flags: 1,
        },
        Step {
            time: 16_002,
            action: TICK,
            slot: 0,
            flags: 0,
        },
        Step {
            time: 16_003,
            action: TICK,
            slot: 0,
            flags: 0,
        },
    ]);
    let trace = run(2, &reentry);
    assert!(trace[2].events.contains(&Event(TIMED_OUT, 1, 0)));
    assert!(!trace[2].events.contains(&Event(TIMED_OUT, 2, 0)));
    assert!(trace[2].events.contains(&Event(TIMER_REMOVED, 0, 1)));
    assert!(trace[2].events.contains(&Event(11, 0, 0)));
    assert_eq!(trace[2].order, [3, 0, 0, 0, 0, 0]);
    assert_eq!(trace[2].source, 2);
    assert!(trace[3].events.contains(&Event(CHECKED, 3, 1)));
    assert!(trace[3].events.contains(&Event(11, 0, 1)));
    assert_eq!(trace[3].source, 2);

    let mut seed = 0xb24a_eb35_u32;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed
    };
    for _ in 0..2048 {
        compare(&scenario(
            u64::from(next()),
            [
                0,
                1 + u64::from(next() % 450),
                1 + u64::from(next() % 450),
                1 + u64::from(next() % 450),
            ],
            std::array::from_fn(|_| next() % 4),
        ));
    }
    // SAFETY: No fixture function or data is used after closing the library.
    assert_eq!(unsafe { dlclose(library) }, 0);
    println!("2048 sequences of {STEPS} startup registry operations matched Mutter 51.1");
    println!("Reentrant Rust expiry retained its replacement timer and sequence");
}

const HEADER: &str = r#"
#include <glib-object.h>
#include <stdarg.h>
#include <stdint.h>

typedef GObject MetaStartupSequence;
typedef struct Fixture MetaStartupNotification;
typedef struct { guint64 time; guint action, slot, flags; } Step;
typedef struct { gint64 kind, sequence, value; } Event;
typedef struct { Event events[40]; guint count, pending, source, order[6], lookup[6]; } Trace;
typedef void (*CompleteSignal) (MetaStartupSequence *, MetaStartupNotification *);

typedef struct {
  char id[16];
  guint index;
  guint64 timestamp;
  const gchar *application_id;
  gboolean completed;
  CompleteSignal callback;
  MetaStartupNotification *notification;
} MetaStartupSequencePrivate;

typedef struct {
  const gchar *(*id) (MetaStartupSequence *);
  const gchar *(*application_id) (MetaStartupSequence *);
  gboolean (*completed) (MetaStartupSequence *);
  guint64 (*timestamp) (MetaStartupSequence *);
  void (*connect) (GObject *, MetaStartupSequence *);
  void (*disconnect) (GObject *, MetaStartupSequence *);
  void (*changed) (GObject *, MetaStartupSequence *);
  void (*checked) (MetaStartupSequence *, gint64, gint64);
  void (*expired) (MetaStartupSequence *);
  void (*timeout) (MetaStartupSequence *);
  void (*complete) (MetaStartupSequence *);
  guint (*start_timer) (GObject *);
  gboolean (*stop_timer) (guint);
} Services;

extern gpointer gr8_startup_sequences_new (GObject *owner, const Services *services);
extern void gr8_startup_sequences_free (gpointer state);
extern void gr8_startup_sequences_add (gpointer state, MetaStartupSequence *sequence);
extern void gr8_startup_sequences_remove (gpointer state, MetaStartupSequence *sequence);
extern MetaStartupSequence *gr8_startup_sequences_lookup (gpointer state, const gchar *id);
extern gboolean gr8_startup_sequences_has_pending (gpointer state);
extern GSList *gr8_startup_sequences_list (gpointer state);
extern gboolean gr8_startup_sequences_tick (gpointer state, gint64 now_ms);

struct Fixture {
  GSList *startup_sequences;
  guint startup_sequence_timeout_id;
  gpointer rust_state;
  GObject *owner;
  MetaStartupSequence *sequences[6];
  MetaStartupSequencePrivate sequence_data[6];
  guint source, next_source;
  GSourceFunc source_callback;
  gint64 clock_us;
  gboolean reenter_timeout;
  Trace *trace;
};

static const gchar *const lookup_ids[6] = { "shared", "beta", "gamma", "delta", "omega", "missing" };
static const guint slot_ids[6] = { 0, 0, 1, 2, 3, 4 };
static MetaStartupNotification *active;

enum { CHANGED };
enum { SEQ_COMPLETE, SEQ_TIMEOUT };
enum { SIGNAL_CHANGED = 1, SIGNAL_COMPLETE, SIGNAL_TIMEOUT };
static const guint sn_signals[] = { SIGNAL_CHANGED };
static const guint seq_signals[] = { SIGNAL_COMPLETE, SIGNAL_TIMEOUT };

static MetaStartupSequencePrivate *meta_startup_sequence_get_instance_private (MetaStartupSequence *sequence) {
  return g_object_get_data (sequence, "startup-fixture-sequence");
}

static const gchar *meta_startup_sequence_get_id (MetaStartupSequence *sequence) {
  return meta_startup_sequence_get_instance_private (sequence)->id;
}

static const gchar *meta_startup_sequence_get_application_id (MetaStartupSequence *sequence) {
  return meta_startup_sequence_get_instance_private (sequence)->application_id;
}

static gboolean meta_startup_sequence_get_completed (MetaStartupSequence *sequence) {
  return meta_startup_sequence_get_instance_private (sequence)->completed;
}

static guint64 meta_startup_sequence_get_timestamp (MetaStartupSequence *sequence) {
  return meta_startup_sequence_get_instance_private (sequence)->timestamp;
}

static guint sequence_number (MetaStartupSequence *sequence) {
  return sequence ? meta_startup_sequence_get_instance_private (sequence)->index : 0;
}

static void record (gint64 kind, guint index, gint64 value) {
  Trace *trace = active->trace;
  if (!trace)
    return;
  g_assert_cmpuint (trace->count, <, G_N_ELEMENTS (trace->events));
  trace->events[trace->count++] = (Event) { kind, index, value };
}

static void attach (MetaStartupSequence *sequence, const gchar *name, CompleteSignal callback, MetaStartupNotification *sn) {
  MetaStartupSequencePrivate *data = meta_startup_sequence_get_instance_private (sequence);
  g_assert_cmpstr (name, ==, "complete");
  g_assert_null (data->callback);
  data->callback = callback;
  data->notification = sn;
  record (1, data->index, 0);
}

static void detach (MetaStartupSequence *sequence, CompleteSignal callback, MetaStartupNotification *sn) {
  MetaStartupSequencePrivate *data = meta_startup_sequence_get_instance_private (sequence);
  g_assert_true (data->callback == callback && data->notification == sn);
  data->callback = NULL;
  data->notification = NULL;
  record (2, data->index, 0);
}

static void emit_timeout (MetaStartupSequence *sequence) {
  record (6, sequence_number (sequence), 0);
  if (active->reenter_timeout) {
    active->reenter_timeout = FALSE;
    gr8_startup_sequences_remove (active->rust_state, active->sequences[1]);
    gr8_startup_sequences_remove (active->rust_state, sequence);
    gr8_startup_sequences_add (active->rust_state, active->sequences[2]);
  }
}

static void emit_signal (gpointer object, guint signal, guint detail, ...) {
  va_list args;
  g_assert_cmpuint (detail, ==, 0);
  va_start (args, detail);
  switch (signal) {
    case SIGNAL_CHANGED:
      g_assert_true (object == active);
      record (3, sequence_number (va_arg (args, MetaStartupSequence *)), 0);
      break;
    case SIGNAL_COMPLETE: {
      MetaStartupSequencePrivate *data = meta_startup_sequence_get_instance_private (object);
      record (7, data->index, 0);
      if (data->callback)
        data->callback (object, data->notification);
      break;
    }
    case SIGNAL_TIMEOUT:
      g_assert_true (object == va_arg (args, MetaStartupSequence *));
      emit_timeout (object);
      break;
    default:
      g_assert_not_reached ();
  }
  va_end (args);
}

static guint index_for_debug_id (const gchar *id) {
  for (guint i = 0; i < G_N_ELEMENTS (active->sequence_data); i++)
    if (active->sequence_data[i].id == id)
      return active->sequence_data[i].index;
  g_assert_not_reached ();
}

static void debug_message (const gchar *format, ...) {
  va_list args;
  va_start (args, format);
  if (g_str_has_prefix (format, "Sequence used ")) {
    gint64 elapsed = va_arg (args, gint64);
    int limit = va_arg (args, int);
    g_assert_cmpint (limit, ==, 15000);
    record (4, index_for_debug_id (va_arg (args, const gchar *)), elapsed);
  } else {
    g_assert_cmpstr (format, ==, "Timed out sequence %s");
    record (5, index_for_debug_id (va_arg (args, const gchar *)), 0);
  }
  va_end (args);
}

static gint64 fixture_clock (void) { return active->clock_us; }

static guint mtk_timeout_add_seconds (guint seconds, GSourceFunc func, gpointer data) {
  g_assert_true (data == active);
  g_assert_cmpuint (active->source, ==, 0);
  record (8, 0, seconds);
  active->source = ++active->next_source;
  active->source_callback = func;
  return active->source;
}

static void mtk_source_set_name_by_id (guint id, const gchar *name) {
  g_assert_cmpuint (id, ==, active->source);
  g_assert_cmpstr (name, ==, "[mutter] startup_sequence_timeout");
  record (9, 0, id);
}

static gboolean mtk_source_remove (guint id) {
  g_assert_cmpuint (id, ==, active->source);
  record (10, 0, id);
  active->source = 0;
  active->source_callback = NULL;
  return TRUE;
}

static void meta_startup_notification_ensure_timeout (MetaStartupNotification *sn);
static void meta_startup_notification_remove_sequence (MetaStartupNotification *sn, MetaStartupSequence *sequence);

#define META_IS_STARTUP_SEQUENCE(sequence) G_IS_OBJECT (sequence)
#define meta_topic(topic, ...) debug_message (__VA_ARGS__)
#define g_get_monotonic_time fixture_clock
#define g_signal_emit emit_signal
#undef g_signal_connect
#define g_signal_connect(sequence, name, cb, sn) attach (sequence, name, (CompleteSignal) (cb), sn)
#undef g_signal_handlers_disconnect_by_func
#define g_signal_handlers_disconnect_by_func(sequence, cb, sn) detach (sequence, cb, sn)
"#;

const DRIVER: &str = r#"
static MetaStartupNotification *owner_data (GObject *owner) {
  return g_object_get_data (owner, "startup-fixture-owner");
}

static void rust_connect (GObject *owner, MetaStartupSequence *sequence) {
  attach (sequence, "complete", on_sequence_completed, owner_data (owner));
}

static void rust_disconnect (GObject *owner, MetaStartupSequence *sequence) {
  detach (sequence, on_sequence_completed, owner_data (owner));
}

static void rust_changed (GObject *owner, MetaStartupSequence *sequence) {
  g_signal_emit (owner_data (owner), sn_signals[CHANGED], 0, sequence);
}

static void rust_checked (MetaStartupSequence *sequence, gint64 elapsed, gint64 limit) {
  g_assert_cmpint (limit, ==, STARTUP_TIMEOUT_MS);
  record (4, sequence_number (sequence), elapsed);
}

static void rust_expired (MetaStartupSequence *sequence) {
  record (5, sequence_number (sequence), 0);
}

static gboolean rust_callback (gpointer data) {
  MetaStartupNotification *sn = data;
  return gr8_startup_sequences_tick (sn->rust_state, g_get_monotonic_time () / 1000);
}

static guint rust_start_timer (GObject *owner) {
  guint id = mtk_timeout_add_seconds (1, rust_callback, owner_data (owner));
  mtk_source_set_name_by_id (id, "[mutter] startup_sequence_timeout");
  return id;
}

static const Services services = {
  .id = meta_startup_sequence_get_id,
  .application_id = meta_startup_sequence_get_application_id,
  .completed = meta_startup_sequence_get_completed,
  .timestamp = meta_startup_sequence_get_timestamp,
  .connect = rust_connect,
  .disconnect = rust_disconnect,
  .changed = rust_changed,
  .checked = rust_checked,
  .expired = rust_expired,
  .timeout = emit_timeout,
  .complete = meta_startup_sequence_complete,
  .start_timer = rust_start_timer,
  .stop_timer = mtk_source_remove,
};

static MetaStartupSequence *new_sequence (MetaStartupNotification *sn, guint slot, guint64 time, guint flags) {
  MetaStartupSequencePrivate *data = &sn->sequence_data[slot];
  g_assert_null (sn->sequences[slot]);
  data->index = slot + 1;
  data->timestamp = time;
  data->completed = (flags & 2) != 0;
  data->application_id = (flags & 1) != 0 ? "org.example.Fixture" : NULL;
  g_strlcpy (data->id, lookup_ids[slot_ids[slot]], sizeof (data->id));
  sn->sequences[slot] = g_object_new (G_TYPE_OBJECT, NULL);
  g_object_set_data (sn->sequences[slot], "startup-fixture-sequence", data);
  return sn->sequences[slot];
}

static void tick (MetaStartupNotification *sn, guint64 now_ms) {
  sn->clock_us = (gint64) (now_ms * 1000 + 999);
  if (sn->source_callback) {
    guint source = sn->source;
    gboolean keep = sn->source_callback (sn);
    record (11, 0, keep);
    if (!keep && sn->source == source) {
      sn->source = 0;
      sn->source_callback = NULL;
    }
  }
}

void run_startup_fixture (gint mode, const Step steps[14], Trace traces[14]) {
  MetaStartupNotification sn = { 0 };
  gboolean original = mode == 1;
  active = &sn;
  if (!original) {
    sn.owner = g_object_new (G_TYPE_OBJECT, NULL);
    g_object_set_data (sn.owner, "startup-fixture-owner", &sn);
    sn.rust_state = gr8_startup_sequences_new (sn.owner, &services);
  }
  if (mode == 2) {
    new_sequence (&sn, 2, 16002, 1);
    sn.reenter_timeout = TRUE;
  }
  for (guint i = 0; i < 14; i++) {
    Step step = steps[i];
    sn.trace = &traces[i];
    switch (step.action) {
      case 0: {
        MetaStartupSequence *sequence = new_sequence (&sn, step.slot, step.time, step.flags);
        if (original)
          meta_startup_notification_add_sequence (&sn, sequence);
        else
          gr8_startup_sequences_add (sn.rust_state, sequence);
        break;
      }
      case 1:
        meta_startup_sequence_complete (sn.sequences[step.slot]);
        break;
      case 2:
        if (original)
          meta_startup_notification_remove_sequence (&sn, sn.sequences[step.slot]);
        else
          gr8_startup_sequences_remove (sn.rust_state, sn.sequences[step.slot]);
        break;
      case 3:
        tick (&sn, step.time);
        break;
      case 4:
        break;
      default:
        g_assert_not_reached ();
    }
    sn.trace->pending = original ? meta_startup_notification_has_pending_sequences (&sn) :
      gr8_startup_sequences_has_pending (sn.rust_state);
    sn.trace->source = sn.source;
    guint order = 0;
    for (GSList *item = original ? sn.startup_sequences : gr8_startup_sequences_list (sn.rust_state);
         item; item = item->next) {
      g_assert_cmpuint (order, <, G_N_ELEMENTS (sn.trace->order));
      sn.trace->order[order++] = sequence_number (item->data);
    }
    for (guint id = 0; id < G_N_ELEMENTS (lookup_ids); id++) {
      MetaStartupSequence *sequence = original ? meta_startup_notification_lookup_sequence (&sn, lookup_ids[id]) :
        gr8_startup_sequences_lookup (sn.rust_state, lookup_ids[id]);
      sn.trace->lookup[id] = sequence_number (sequence);
    }
  }
  sn.trace = NULL;
  if (original) {
    g_clear_handle_id (&sn.startup_sequence_timeout_id, mtk_source_remove);
    g_slist_free_full (sn.startup_sequences, g_object_unref);
  } else {
    gr8_startup_sequences_free (sn.rust_state);
    g_clear_object (&sn.owner);
  }
  for (guint i = 0; i < G_N_ELEMENTS (sn.sequences); i++)
    g_clear_object (&sn.sequences[i]);
  active = NULL;
}
"#;
