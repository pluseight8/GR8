// SPDX-License-Identifier: GPL-2.0-or-later

//! Compare the order of Mutter 51.1's committed xdg_toplevel size hints.

use std::collections::BTreeMap;
use std::ffi::{CString, c_char, c_int, c_uint, c_void};
use std::fs;
use std::path::Path;
use std::process::Command;

const PIN: &str = "9134e3a5869ce232bf95b77519005865747ba603";
const STEPS: usize = 8;
const EVENTS: usize = 6;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
struct Size {
    width: c_int,
    height: c_int,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
struct Step {
    changes: c_uint,
    minimum: Size,
    maximum: Size,
    effective_minimum: Size,
    effective_maximum: Size,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Event {
    kind: c_int,
    width: c_int,
    height: c_int,
}

// SAFETY: Linux dynamic loader signatures.
unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlclose(handle: *mut c_void) -> c_int;
}

fn pinned_source(path: &str) -> String {
    let upstream = Command::new("git")
        .args(["show", &format!("{PIN}:{path}")])
        .output()
        .expect("read pinned source");
    assert!(upstream.status.success());
    String::from_utf8(upstream.stdout).expect("upstream source UTF-8")
}

fn build_fixture() -> CString {
    let path = "src/wayland/meta-wayland-xdg-shell.c";
    let upstream = pinned_source(path);
    let upstream_surface = pinned_source("src/wayland/meta-wayland-surface.c");
    let (_, reference_reset) = upstream_surface
        .split_once("  state->has_new_min_size = FALSE;\n")
        .expect("old reset begins");
    let (reference_reset, _) = reference_reset
        .split_once("\n\n  state->has_new_buffer_transform")
        .expect("old reset ends");
    let (_, reference_merge) = upstream_surface
        .split_once("  if (from->has_new_min_size)\n")
        .expect("old merge begins");
    let (reference_merge, _) = reference_merge
        .split_once("\n  if (from->scale > 0)")
        .expect("old merge ends");
    let reference_set = |bound| {
        let boundary = format!("  pending->has_new_{bound}_size = TRUE;\n");
        let (_, set) = upstream.split_once(&boundary).expect("old setter begins");
        let (set, _) = set.split_once("\n}").expect("old setter ends");
        format!(
            "static void reference_set_{bound} (MetaWaylandSurfaceState *pending, int width, int height) {{\n{boundary}{set}\n}}\n"
        )
    };
    let (_, original_validation) = upstream
        .split_once("static gboolean\nis_new_size_hints_valid (")
        .expect("original validation");
    let (original_validation, _) = original_validation
        .split_once("\nstatic void\nmeta_wayland_xdg_toplevel_apply_state (")
        .expect("original validation ends");
    let (_, original_apply) = upstream
        .split_once("  /* When we get to this point, we ought to have valid size hints */\n")
        .expect("original size hint dispatch");
    let (original_apply, _) = original_apply
        .split_once("\nstatic MetaWaylandSurface *\nmeta_wayland_xdg_toplevel_get_toplevel (")
        .expect("original hint dispatch ends");
    let port = fs::read_to_string(format!("mutter/{path}")).expect("read GR8 source");
    let (_, port_apply) = port
        .split_once("static void\napply_toplevel_size_hints (")
        .expect("ported size hint dispatch");
    let (port_apply, _) = port_apply
        .split_once("\nstatic void\nmeta_wayland_xdg_toplevel_apply_state (")
        .expect("ported hint dispatch ends");
    let (_, port_types) = port
        .split_once("/* Rust xdg_toplevel size hints boundary. */\n")
        .expect("C boundary starts");
    let (port_types, _) = port_types
        .split_once("\nstruct _MetaWaylandXdgToplevel\n")
        .expect("C boundary ends");
    let port_surface = fs::read_to_string("mutter/src/wayland/meta-wayland-surface-private.h")
        .expect("read GR8 pending state boundary");
    let (_, pending_types) = port_surface
        .split_once("/* Rust pending xdg_toplevel size hints boundary. */\n")
        .expect("pending boundary starts");
    let (pending_types, _) = pending_types
        .split_once("\n#pragma GCC visibility pop")
        .expect("pending boundary ends");
    let (_, geometry_types) = port_surface
        .split_once("/* Rust pending XDG geometry boundary. */\n")
        .expect("geometry boundary starts");
    let (geometry_types, _) = geometry_types
        .split_once("\n#pragma GCC visibility pop")
        .expect("geometry boundary ends");

    let dir = Path::new("build/xdg-toplevel-size-hints-parity");
    fs::create_dir_all(dir).expect("fixture directory");
    let fixture = dir.join("fixture.c");
    let library_path = dir.join("fixture.so");
    fs::write(
        &fixture,
        format!(
            "{HEADER}{pending_types}\n#pragma GCC visibility pop\n{geometry_types}\n#pragma GCC visibility pop\n\
             {STATE}{port_types}{MOCK}\nstatic gboolean\nis_new_size_hints_valid ({original_validation}\n\
             static void reference_apply (MetaWaylandXdgToplevel *xdg_toplevel, MetaWindow *window, MetaWaylandSurfaceState *pending)\n\
             {{\n gboolean update_min_size = FALSE;\n gboolean update_max_size = FALSE;\n{original_apply}\n\
             static void\napply_toplevel_size_hints ({port_apply}\n\
             static void reference_reset (MetaWaylandSurfaceState *state) {{\n  state->has_new_min_size = FALSE;\n{reference_reset}\n}}\n\
             static void reference_merge (MetaWaylandSurfaceState *from, MetaWaylandSurfaceState *to) {{\n  if (from->has_new_min_size)\n{reference_merge}\n}}\n\
             {}{}{DRIVER}",
            reference_set("min"), reference_set("max"),
        ),
    )
    .expect("write comparison fixture");

    let flags = Command::new("pkg-config")
        .args(["--cflags", "--libs", "gobject-2.0"])
        .output()
        .expect("GLib flags");
    assert!(flags.status.success());
    let flags = String::from_utf8(flags.stdout).expect("GLib flags UTF-8");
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
            .arg(fixture)
            .arg(object)
            .args(flags.split_whitespace())
            .arg("-lm")
            .arg("-o")
            .arg(&library_path)
            .status()
            .expect("compile xdg_toplevel size fixture")
            .success()
    );
    CString::new(library_path.as_os_str().as_encoded_bytes()).expect("fixture library path")
}

#[cfg(test)]
mod wire_tests {
    use super::compare_wire_logs;

    const APPLIED: &str = "\
ok 1 /wayland/toplevel/apply-limits
[0] {Default Queue} -> xdg_wm_base#8.get_xdg_surface(new id xdg_surface#21, wl_surface#20)
[0] {Default Queue} -> xdg_surface#21.get_toplevel(new id xdg_toplevel#22)
[0] {Default Queue} -> wl_surface#23.commit()
[0] {Default Queue} -> xdg_toplevel#22.set_min_size(700, 500)
[0] {Default Queue} -> xdg_toplevel#22.set_max_size(700, 500)
[0] {Default Queue} -> wl_surface#20.commit()
[0] {Default Queue} xdg_toplevel#22.configure(0, 0, array[0])
[0] {Default Queue} xdg_surface#21.configure(11)
[0] {Default Queue} -> xdg_surface#21.ack_configure(11)
[0] {Default Queue} -> wl_surface#20.commit()
[0] {Default Queue} xdg_toplevel#22.configure(700, 500, array[4])
[0] {Default Queue} xdg_surface#21.configure(12)
[0] {Default Queue} -> wl_surface#20.commit()
[0] {Default Queue} -> wl_surface#20.commit()
[0] {Default Queue} xdg_toplevel#22.configure(0, 0, array[0])
[0] {Default Queue} xdg_surface#21.configure(13)
[0] {Default Queue} -> xdg_surface#21.ack_configure(13)
[0] {Default Queue} -> wl_surface#20.commit()
";

    const UNACKED: &str = "\
[0] {Default Queue} xdg_toplevel#22.configure(700, 500, array[8])
[0] {Default Queue} xdg_surface#21.configure(14)
";

    #[test]
    fn apply_limits_allows_and_counts_unacked_configure_pairs() {
        assert_eq!(
            compare_wire_logs(APPLIED, &format!("{APPLIED}{UNACKED}")),
            (16, [0, 2])
        );
    }

    #[test]
    #[should_panic(expected = "tested Wayland size trace differs")]
    fn applied_configure_payload_must_match() {
        let changed = APPLIED.replace(
            "configure(700, 500, array[4])",
            "configure(701, 500, array[4])",
        );
        compare_wire_logs(APPLIED, &format!("{changed}{UNACKED}"));
    }

    #[test]
    #[should_panic(expected = "incomplete trailing configure pair")]
    fn tail_must_contain_both_configure_events() {
        let trailing_toplevel = UNACKED.lines().next().unwrap();
        compare_wire_logs(APPLIED, &format!("{APPLIED}{trailing_toplevel}"));
    }

    #[test]
    #[should_panic(expected = "unexpected event after the second client commit")]
    fn tail_must_be_for_the_target_toplevel() {
        let wrong_target = UNACKED.replace("xdg_surface#21", "xdg_surface#24");
        compare_wire_logs(APPLIED, &format!("{APPLIED}{wrong_target}"));
    }

    #[test]
    #[should_panic(expected = "two target ack/commit rounds")]
    fn other_surface_commit_does_not_finish_the_second_round() {
        let (prefix, _) = APPLIED.rsplit_once("wl_surface#20.commit()").unwrap();
        let wrong_surface = format!("{prefix}wl_surface#23.commit()\n{UNACKED}");
        compare_wire_logs(APPLIED, &wrong_surface);
    }

    #[test]
    #[should_panic(expected = "tested Wayland size trace differs")]
    fn invalid_limits_comparison_remains_strict() {
        let original = APPLIED.replace("/apply-limits", "/invalid-limits");
        compare_wire_logs(&original, &format!("{original}{UNACKED}"));
    }
}

#[derive(Debug, PartialEq, Eq)]
struct WireEvent<'a> {
    outbound: bool,
    interface: &'a str,
    object: usize,
    method: &'a str,
    arguments: String,
}

impl WireEvent<'_> {
    fn is(&self, outbound: bool, interface: &str, object: usize, method: &str) -> bool {
        (self.outbound, self.interface, self.object, self.method)
            == (outbound, interface, object, method)
    }
}

fn apply_limits_end(trace: &[WireEvent<'_>], toplevel: usize, xdg: usize, surface: usize) -> usize {
    // The test client maps, unmaps and remaps this surface. It only acks the
    // initial configure of each mapping and ignores later ones while waiting
    // for a frame. Receipt of those ignored events before exit can vary.
    let acks: Vec<_> = trace
        .iter()
        .enumerate()
        .filter_map(|(index, event)| {
            event
                .is(true, "xdg_surface", xdg, "ack_configure")
                .then_some(index)
        })
        .collect();
    assert_eq!(acks.len(), 2, "expected two target ack/commit rounds");
    for ack in &acks {
        assert!(
            trace
                .get(ack + 1)
                .is_some_and(|event| event.is(true, "wl_surface", surface, "commit")),
            "expected two target ack/commit rounds"
        );
    }
    let end = acks[1] + 2;
    let (pairs, remainder) = trace[end..].as_chunks::<2>();
    assert!(remainder.is_empty(), "incomplete trailing configure pair");
    for pair @ [toplevel_event, shell_event] in pairs {
        assert!(
            toplevel_event.is(false, "xdg_toplevel", toplevel, "configure")
                && shell_event.is(false, "xdg_surface", xdg, "configure"),
            "unexpected event after the second client commit: {pair:?}"
        );
    }
    end
}

fn read_wire(log: &str, apply_limits: bool) -> (Vec<WireEvent<'_>>, usize) {
    let mut objects = BTreeMap::new();
    let mut serials = BTreeMap::new();
    let mut shell_to_surface = BTreeMap::new();
    let mut toplevel_to_shell = BTreeMap::new();
    let mut limits_toplevel = None;
    let mut trace = Vec::new();
    for line in log.lines() {
        let Some((_, message)) = line.split_once(" Queue}") else {
            continue;
        };
        let message = message.trim_start();
        let (outbound, message) = message
            .strip_prefix("-> ")
            .map_or((false, message), |request| (true, request));
        let Some((interface, object)) = message.split_once('#') else {
            continue;
        };
        let Some((id, event)) = object.split_once('.') else {
            continue;
        };
        let Some((method, arguments)) = event.trim_end_matches(')').split_once('(') else {
            continue;
        };
        let arguments = match (interface, method) {
            ("xdg_wm_base", "get_xdg_surface") => {
                let (shell, surface) = arguments
                    .strip_prefix("new id xdg_surface#")
                    .and_then(|arguments| arguments.split_once(", wl_surface#"))
                    .expect("xdg_surface constructor arguments");
                shell_to_surface.insert(shell, surface);
                continue;
            }
            ("xdg_surface", "get_toplevel") => {
                let toplevel = arguments
                    .strip_prefix("new id xdg_toplevel#")
                    .expect("xdg_toplevel constructor argument");
                toplevel_to_shell.insert(toplevel, id);
                continue;
            }
            ("xdg_surface", "configure") => {
                let index = serials.len();
                serials.insert(arguments, index);
                index.to_string()
            }
            ("xdg_surface", "ack_configure") => serials[arguments].to_string(),
            ("xdg_toplevel", "set_min_size") => {
                limits_toplevel = Some(id);
                arguments.to_owned()
            }
            ("xdg_toplevel", "configure" | "set_max_size") | ("wl_surface", "commit") => {
                arguments.to_owned()
            }
            _ => continue,
        };
        let next_object = objects.len();
        let object = *objects.entry((interface, id)).or_insert(next_object);
        trace.push(WireEvent {
            outbound,
            interface,
            object,
            method,
            arguments,
        });
    }
    let toplevel = limits_toplevel.expect("set_min_size request in the trace");
    let toplevel_object = objects[&("xdg_toplevel", toplevel)];
    assert!(trace.iter().any(|event| event.is(
        true,
        "xdg_toplevel",
        toplevel_object,
        "set_max_size"
    )));
    assert!(trace.iter().any(|event| event.method == "ack_configure"));
    let end = if apply_limits {
        let xdg = toplevel_to_shell[toplevel];
        let surface = shell_to_surface[xdg];
        apply_limits_end(
            &trace,
            toplevel_object,
            objects[&("xdg_surface", xdg)],
            objects[&("wl_surface", surface)],
        )
    } else {
        trace.len()
    };
    let trailing = trace.len() - end;
    trace.truncate(end);
    (trace, trailing)
}

fn compare_wire_logs(original: &str, port: &str) -> (usize, [usize; 2]) {
    let submitted_apply_limits = |log: &str| {
        log.lines()
            .any(|line| line == "ok 1 /wayland/toplevel/apply-limits")
    };
    let use_apply_limits_boundary = submitted_apply_limits(original);
    assert_eq!(
        use_apply_limits_boundary,
        submitted_apply_limits(port),
        "both logs must come from the same size-hint test"
    );
    let (original, original_trailing) = read_wire(original, use_apply_limits_boundary);
    let (port, port_trailing) = read_wire(port, use_apply_limits_boundary);
    assert_eq!(original, port, "tested Wayland size trace differs");
    (original.len(), [original_trailing, port_trailing])
}

fn compare_wire(original: &Path, port: &Path) {
    let original = fs::read_to_string(original).expect("read original Wayland client trace");
    let port = fs::read_to_string(port).expect("read GR8 Wayland client trace");
    let (applied, [original_trailing, port_trailing]) = compare_wire_logs(&original, &port);
    println!(
        "{applied} Wayland size, configure, ack and commit events matched; \
         trailing unacked configure events: original {original_trailing}, GR8 {port_trailing}"
    );
}

fn main() {
    let arguments = std::env::args_os().skip(1).collect::<Vec<_>>();
    if let [original, port] = arguments.as_slice() {
        compare_wire(Path::new(original), Path::new(port));
        return;
    }
    assert!(
        arguments.is_empty(),
        "expected original and GR8 Wayland client logs"
    );
    let path = build_fixture();
    // SAFETY: The produced library remains loaded during fixture calls.
    let library = unsafe { dlopen(path.as_ptr(), 2) };
    assert!(!library.is_null());
    // SAFETY: The symbol name is NUL-terminated and the library is live.
    let symbol = unsafe { dlsym(library, c"run_size_hint_fixture".as_ptr()) };
    assert!(!symbol.is_null());
    type Probe = unsafe extern "C" fn(c_int, *const Step, *mut [Event; EVENTS]);
    // SAFETY: The fixture defines this exact function signature.
    let probe = unsafe { std::mem::transmute::<*mut c_void, Probe>(symbol) };
    let run = |original, steps: &[Step; STEPS]| {
        let mut events = [[Event::default(); EVENTS]; STEPS];
        // SAFETY: The fixture reads eight steps and writes six events per step.
        unsafe { probe(original, steps.as_ptr(), events.as_mut_ptr()) };
        events
    };

    let mut explicit = [Step::default(); STEPS];
    explicit[0] = Step {
        changes: 1,
        minimum: Size {
            width: 200,
            height: 160,
        },
        ..Step::default()
    };
    explicit[1].changes = 2;
    explicit[2].changes = 4 | 16;
    explicit[3].changes = 16;
    let expected = run(1, &explicit);
    assert_eq!(
        expected[1][0],
        Event {
            kind: 4,
            width: 200,
            height: 160
        }
    );
    assert_eq!(
        expected[1][1],
        Event {
            kind: 5,
            width: 0,
            height: 0
        }
    );
    assert_eq!(expected[2], expected[1]);
    assert_eq!(expected[3], [Event::default(); EVENTS]);
    assert_eq!(run(0, &explicit), expected);

    let mut random = 0x9fad_11d5_c83a_569du64;
    const CASES: usize = 2048;
    for sequence in 0..CASES {
        let steps = std::array::from_fn(|_| {
            let mut next = || {
                random ^= random << 13;
                random ^= random >> 7;
                random ^= random << 17;
                random as u32
            };
            let changes = next() & 31;
            let mut size = || Size {
                width: ((next() % 5) * 100) as c_int,
                height: ((next() % 5) * 80) as c_int,
            };
            Step {
                changes,
                minimum: size(),
                maximum: size(),
                effective_minimum: size(),
                effective_maximum: size(),
            }
        });
        assert_eq!(
            run(0, &steps),
            run(1, &steps),
            "xdg size sequence {sequence}"
        );
    }
    // SAFETY: All fixture calls have ended.
    assert_eq!(unsafe { dlclose(library) }, 0);
    println!(
        "{CASES} sequences of {STEPS} xdg_toplevel size requests, merges, and commits matched Mutter 51.1"
    );
}

const HEADER: &str = r#"
#include <glib.h>
#include <string.h>
typedef struct { int x, y, width, height; } MtkRectangle;
typedef struct { int kind, width, height; } Event;
typedef struct { int width, height; } Size;
typedef struct { unsigned int changes; Size minimum, maximum, effective_minimum, effective_maximum; } Step;
typedef struct { Step step; Event *events; unsigned int count; } MetaWindow;
"#;

const STATE: &str = r#"
typedef struct {
  gboolean has_new_min_size, has_new_max_size, has_new_geometry;
  int new_min_width, new_min_height, new_max_width, new_max_height;
  Gr8PendingSizeHints pending_size_hints;
  Gr8PendingXdgGeometry xdg_geometry;
} MetaWaylandSurfaceState;
"#;

const MOCK: &str = r#"
typedef struct {
  MetaWindow *resource;
  gboolean has_min_size, has_max_size;
  int min_width, min_height, max_width, max_height;
  Gr8XdgToplevelSizeHints size_hints;
} MetaWaylandXdgToplevel;

static void record (MetaWindow *window, int kind, int width, int height) {
  g_assert_cmpuint (window->count, <, 6);
  window->events[window->count++] = (Event) { kind, width, height };
}
static void meta_window_wayland_get_min_size (MetaWindow *window, int *width, int *height) {
  *width = window->step.effective_minimum.width;
  *height = window->step.effective_minimum.height;
  record (window, 1, *width, *height);
}
static void meta_window_wayland_get_max_size (MetaWindow *window, int *width, int *height) {
  *width = window->step.effective_maximum.width;
  *height = window->step.effective_maximum.height;
  record (window, 2, *width, *height);
}
enum { XDG_TOPLEVEL_ERROR_INVALID_SIZE = 2 };
static void wl_resource_post_error (MetaWindow *window, int error, const char *message) {
  g_assert_cmpint (error, ==, XDG_TOPLEVEL_ERROR_INVALID_SIZE);
  g_assert_cmpstr (message, ==, "Invalid min/max size");
  record (window, 3, 0, 0);
}
static void meta_window_wayland_set_min_size (MetaWindow *window, int width, int height) {
  record (window, 4, width, height);
}
static void meta_window_wayland_set_max_size (MetaWindow *window, int width, int height) {
  record (window, 5, width, height);
}
static void meta_window_recalc_features (MetaWindow *window) {
  record (window, 6, 0, 0);
}
"#;

const DRIVER: &str = r#"
void run_size_hint_fixture (gboolean original, const Step steps[8], Event events[8][6]) {
  MetaWaylandXdgToplevel xdg_toplevel = { 0 };
  MetaWindow window = { 0 };
  MetaWaylandSurfaceState queued = { 0 };
  void (*apply) (MetaWaylandXdgToplevel *, MetaWindow *, MetaWaylandSurfaceState *) =
    original ? reference_apply : apply_toplevel_size_hints;

  if (!original) {
    gr8_xdg_toplevel_size_hints_init (&xdg_toplevel.size_hints);
    gr8_pending_size_hints_reset (&queued.pending_size_hints);
    gr8_pending_xdg_geometry_init (&queued.xdg_geometry);
  }
  for (int step = 0; step < 8; step++) {
    const Step input = steps[step];
    MetaWaylandSurfaceState pending = { 0 };

    if (original) {
      if (input.changes & 16)
        reference_reset (&queued);
      if (input.changes & 1)
        reference_set_min (&pending, input.minimum.width, input.minimum.height);
      if (input.changes & 2)
        reference_set_max (&pending, input.maximum.width, input.maximum.height);
      reference_merge (&pending, &queued);
      queued.has_new_geometry = (input.changes & 4) != 0;
    } else {
      if (input.changes & 16)
        gr8_pending_size_hints_reset (&queued.pending_size_hints);
      gr8_pending_size_hints_reset (&pending.pending_size_hints);
      if (input.changes & 1)
        gr8_pending_size_hints_set (&pending.pending_size_hints, GR8_XDG_SIZE_HINTS_MINIMUM,
                                    (Gr8XdgClientSize) { input.minimum.width, input.minimum.height });
      if (input.changes & 2)
        gr8_pending_size_hints_set (&pending.pending_size_hints, GR8_XDG_SIZE_HINTS_MAXIMUM,
                                    (Gr8XdgClientSize) { input.maximum.width, input.maximum.height });
      gr8_pending_size_hints_merge (&pending.pending_size_hints, &queued.pending_size_hints);
      if (input.changes & 4)
        gr8_pending_xdg_geometry_store (&queued.xdg_geometry, (MtkRectangle) { 0 });
      else
        gr8_pending_xdg_geometry_clear (&queued.xdg_geometry);
    }
    window = (MetaWindow) { input, events[step], 0 };
    xdg_toplevel.resource = (input.changes & 8) ? &window : NULL;
    apply (&xdg_toplevel, &window, &queued);
  }
}
"#;
