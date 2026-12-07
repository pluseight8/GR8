// SPDX-License-Identifier: GPL-2.0-or-later

//! Compare the archived tile preview source and compositor-effect ordering with GR8.

use std::ffi::{CString, c_char, c_int, c_void};
use std::{fs, path::Path, process::Command};

const PIN: &str = "9134e3a5869ce232bf95b77519005865747ba603";
const STEPS: usize = 8;

#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
struct Step {
    action: u32,
    mode: u32,
    flags: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
struct Event(u32, u32);

#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
struct Trace {
    mode: u32,
    events: [Event; 10],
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
    let path = "src/compositor/meta-window-drag.c";
    let original = Command::new("git")
        .args(["show", &format!("{PIN}:{path}")])
        .output()
        .expect("read pin");
    assert!(original.status.success());
    let original = String::from_utf8(original.stdout).expect("UTF-8 source");
    let port = fs::read_to_string(format!("mutter/{path}")).expect("read port source");
    let old_timeout = block(&original, "\nupdate_tile_preview_timeout (", "\n}\n");
    let old_update = block(&original, "\nupdate_tile_preview (", "\n}\n");
    let old_hide = block(&original, "\nhide_tile_preview (", "\n}\n");
    let timeout_ms = block(&original, "#define TILE_PREVIEW_TIMEOUT_MS ", "\n");
    let ffi = block(
        &port,
        "/* Rust drag tile preview boundary. */\n",
        "\nstruct _MetaWindowDrag",
    );
    let adapters = block(
        &port,
        "\nstatic void\nshow_tile_preview (",
        "\nstatic void\nmeta_window_drag_dispose (",
    );

    let directory = Path::new("build/drag-tile-preview-parity");
    fs::create_dir_all(directory).expect("fixture directory");
    let source = directory.join("fixture.c");
    let library = directory.join("fixture.so");
    fs::write(
        &source,
        format!(
            "{HEADER}{ffi}{MOCK}\n#define TILE_PREVIEW_TIMEOUT_MS {timeout_ms}\n\
         static gboolean reference_timeout ({old_timeout}\n}}\n\
         #define update_tile_preview_timeout reference_timeout\n\
         static void reference_update ({old_update}\n}}\n\
         #undef update_tile_preview_timeout\n\
         static void reference_hide ({old_hide}\n}}\n\
         static void show_tile_preview ({adapters}\n{DRIVER}"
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
            .expect("compile tile preview fixture")
            .success()
    );
    CString::new(library.as_os_str().as_encoded_bytes()).expect("fixture path")
}

fn main() {
    let fixture = build_fixture();
    // SAFETY: The produced library remains loaded during fixture calls.
    let library = unsafe { dlopen(fixture.as_ptr(), 2) };
    assert!(!library.is_null());
    // SAFETY: The symbol name is NUL-terminated and the library is live.
    let symbol = unsafe { dlsym(library, c"run_tile_preview".as_ptr()) };
    assert!(!symbol.is_null());
    type Probe = unsafe extern "C" fn(c_int, *const Step, *mut Trace);
    // SAFETY: The fixture defines this exact function signature.
    let probe = unsafe { std::mem::transmute::<*mut c_void, Probe>(symbol) };
    let compare = |steps: &[Step; STEPS]| {
        let run = |original| {
            let mut trace = [Trace::default(); STEPS];
            // SAFETY: The fixture reads eight steps and writes eight traces.
            unsafe { probe(original, steps.as_ptr(), trace.as_mut_ptr()) };
            trace
        };
        let reference = run(1);
        assert_eq!(reference, run(0), "steps: {steps:?}");
        reference
    };
    let directed = [
        (0, 1, 0),
        (0, 2, 0),
        (2, 3, 4 | 16),
        (3, 0, 8),
        (1, 1, 1),
        (0, 2, 0),
        (1, 2, 0),
        (3, 0, 0),
    ];
    let trace = compare(&directed.map(|(action, mode, flags)| Step {
        action,
        mode,
        flags,
    }));
    assert_eq!(trace[0].events[..2], [Event(8, 200), Event(9, 1)]);
    assert_eq!(trace[1].events, [Event::default(); 10]);
    assert_eq!(
        trace[2].events[..7],
        [
            Event(1, 1),
            Event(3, 0),
            Event(4, 2),
            Event(5, 1),
            Event(6, 2),
            Event(8, 200),
            Event(9, 2)
        ]
    );
    assert_eq!(trace[3].events[..2], [Event(10, 2), Event(1, 0)]);
    assert_eq!(
        trace[4].events[..3],
        [Event(1, 1), Event(2, 1), Event(7, 0)]
    );
    assert_eq!(trace[6].events[0], Event(10, 3));
    assert_eq!(trace[7].mode, 0);

    let mut seed = 0xfe87d5ea_u32;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed
    };
    for _ in 0..2048 {
        compare(&std::array::from_fn(|_| Step {
            action: next() % 5,
            mode: next() % 5,
            flags: (next() % 8) | ((next() % 2) << 4),
        }));
    }
    // SAFETY: No fixture function or data is used after closing the library.
    assert_eq!(unsafe { dlclose(library) }, 0);
    println!("2048 sequences of {STEPS} tile preview operations matched Mutter 51.1");
}

const HEADER: &str = r#"
#include <glib.h>
typedef enum { META_TILE_NONE, META_TILE_LEFT, META_TILE_RIGHT, META_TILE_MAXIMIZED } MetaTileMode;
typedef struct MetaWindowDrag MetaWindowDrag;
typedef MetaWindowDrag MetaCompositor;
typedef struct { MetaCompositor *compositor; } MetaDisplay;
typedef struct { MetaDisplay *display; MetaWindowDrag *drag; } MetaWindow;
typedef struct { int x, y, width, height; } MtkRectangle;
typedef struct { guint action, mode, flags; } Step;
typedef struct { guint kind, value; } Event;
typedef struct { guint mode; Event events[10]; } Trace;
"#;

const MOCK: &str = r#"
struct MetaWindowDrag {
  guint tile_preview_timeout_id;
  MetaTileMode preview_tile_mode;
  Gr8DragTilePreview tile_preview;
  MetaWindow window;
  gboolean original;
  guint flags, next_id, native_source, index;
  GSourceFunc callback;
  Event *events;
};

static MetaWindowDrag *active;
static void reference_update (MetaWindowDrag *drag, gboolean delay);
static void update_tile_preview (MetaWindowDrag *drag, gboolean delay);

static void record (guint kind, guint value) {
  g_assert_cmpuint (active->index, <, 10);
  active->events[active->index++] = (Event) { kind, value };
}

static MetaWindow *meta_window_drag_get_window (MetaWindowDrag *drag) {
  gboolean available = (drag->flags & 8) == 0;
  record (1, available);
  return available ? &drag->window : NULL;
}

static gboolean meta_window_is_tiled_side_by_side (MetaWindow *window) {
  gboolean tiled = (window->drag->flags & 1) != 0;
  record (2, tiled);
  return tiled;
}

static gboolean meta_window_is_maximized (MetaWindow *window) {
  gboolean maximized = (window->drag->flags & 2) != 0;
  record (3, maximized);
  return maximized;
}

static int meta_window_get_current_tile_monitor_number (MetaWindow *window) {
  g_assert_true (window->drag == active);
  record (4, 2);
  if (active->flags & 16) {
    if (active->original)
      active->preview_tile_mode = META_TILE_LEFT;
    else
      gr8_drag_tile_preview_set (&active->tile_preview, META_TILE_LEFT);
  }
  return 2;
}

static void meta_window_get_tile_area (MetaWindow *window, MetaTileMode mode, MtkRectangle *area) {
  g_assert_true (window->drag == active);
  record (5, mode);
  *area = (MtkRectangle) { mode, 11, 400, 600 };
}

static void maybe_rearm (MetaCompositor *compositor) {
  if (compositor->flags & 4) {
    compositor->flags &= ~4u;
    if (compositor->original)
      reference_update (compositor, TRUE);
    else
      update_tile_preview (compositor, TRUE);
  }
}

static void meta_compositor_show_tile_preview (MetaCompositor *compositor, MetaWindow *window, MtkRectangle *area, int monitor) {
  g_assert_true (window->drag == compositor);
  g_assert_cmpint (area->width, ==, 400);
  record (6, monitor);
  maybe_rearm (compositor);
}

static void meta_compositor_hide_tile_preview (MetaCompositor *compositor) {
  record (7, 0);
  maybe_rearm (compositor);
}

static guint mtk_timeout_add (guint interval, GSourceFunc callback, gpointer data) {
  g_assert_true (data == active);
  g_assert_cmpuint (active->native_source, ==, 0);
  record (8, interval);
  active->callback = callback;
  active->native_source = ++active->next_id;
  return active->native_source;
}

static void mtk_source_set_name_by_id (guint id, const char *name) {
  g_assert_cmpstr (name, ==, "[mutter] meta_display_update_tile_preview_timeout");
  g_assert_cmpuint (active->native_source, ==, id);
  record (9, id);
}

static gboolean mtk_source_remove (guint id) {
  g_assert_cmpuint (active->native_source, ==, id);
  active->callback = NULL;
  active->native_source = 0;
  record (10, id);
  return TRUE;
}
"#;

const DRIVER: &str = r#"
void run_tile_preview (gboolean original, const Step steps[8], Trace traces[8]) {
  MetaWindowDrag drag = { .original = original };
  MetaDisplay display = { .compositor = &drag };
  void (*update) (MetaWindowDrag *, gboolean) = original ? reference_update : update_tile_preview;
  void (*hide) (MetaWindowDrag *) = original ? reference_hide : hide_tile_preview;
  drag.window = (MetaWindow) { &display, &drag };
  active = &drag;
  if (!original)
    gr8_drag_tile_preview_init (&drag.tile_preview);
  for (guint i = 0; i < 8; i++) {
    drag.flags = steps[i].flags;
    drag.events = traces[i].events;
    drag.index = 0;
    if (original)
      drag.preview_tile_mode = steps[i].mode;
    else
      gr8_drag_tile_preview_set (&drag.tile_preview, steps[i].mode);
    switch (steps[i].action) {
    case 0: update (&drag, TRUE); break;
    case 1: update (&drag, FALSE); break;
    case 2:
      if (drag.callback) {
        GSourceFunc callback = drag.callback;
        drag.callback = NULL;
        drag.native_source = 0;
        g_assert_false (callback (&drag));
      }
      break;
    case 3: hide (&drag); break;
    case 4: break;
    }
    traces[i].mode = original ? drag.preview_tile_mode : gr8_drag_tile_preview_get (&drag.tile_preview);
  }
  active = NULL;
}
"#;
