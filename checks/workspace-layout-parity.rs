// SPDX-License-Identifier: GPL-2.0-or-later

//! Compares workspace layout, neighbors, motion and sound against pinned Mutter.

use std::ffi::{CStr, CString, c_char, c_int, c_uint, c_void};
use std::fs;
use std::path::Path;
use std::process::Command;

const REFERENCE: &str = "9134e3a5869ce232bf95b77519005865747ba603";
const SEED: u64 = 0xd5cc_81a1_bda4_d70a;
const CASES: u32 = 4096;
const CELLS: usize = 64;
const OVERRIDE_TRACE: usize = 40;

#[derive(Clone, Copy, Debug)]
#[repr(C)]
struct Input {
    rows: c_int,
    columns: c_int,
    count: c_int,
    from: c_int,
    to: c_int,
    corner: c_uint,
    vertical: c_int,
    text_direction: c_int,
    neighbor_direction: c_int,
    force_sound: c_int,
    fail_allocation: c_int,
}

#[derive(Debug, PartialEq, Eq)]
#[repr(C)]
struct Output {
    grid: [c_int; CELLS],
    rows: c_int,
    columns: c_int,
    area: c_int,
    row: c_int,
    column: c_int,
    neighbor: c_int,
    motion: c_int,
    sound: c_int,
}

type Probe = unsafe extern "C" fn(*const Input, *mut Output);

// SAFETY: Linux loader ABI. Probe functions are used only while loaded.
#[link(name = "dl")]
unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlerror() -> *const c_char;
    fn dlclose(handle: *mut c_void) -> c_int;
}

fn source_file(path: &str) -> String {
    let output = Command::new("git")
        .args(["show", &format!("{REFERENCE}:{path}")])
        .output()
        .expect("read pinned source");
    assert!(output.status.success(), "missing pinned source {path}");
    String::from_utf8(output.stdout).expect("upstream source is UTF-8")
}

fn section<'a>(source: &'a str, start: &str, end: &str) -> &'a str {
    let start = source.find(start).expect("find workspace function");
    let section = &source[start..];
    let end = section.find(end).expect("find workspace function end");
    &section[..end]
}

fn adapter(path: &Path, name: &str, manager: &str, workspace: &str, original: bool) {
    let manager = section(
        manager,
        "void\nmeta_workspace_manager_update_workspace_layout",
        "static void\nqueue_windows_showing",
    );
    let sound = section(
        workspace,
        "static void\nworkspace_switch_sound",
        "static void\nworkspace_a11y_notification",
    );
    let neighbor = section(
        workspace,
        "MetaWorkspace*\nmeta_workspace_get_neighbor",
        if original {
            "static MetaWindow *\nworkspace_find_focused_window"
        } else {
            "static gboolean\nworkspace_has_focused_window"
        },
    );
    let motion = if original {
        let body = section(
            workspace,
            "   direction = 0;",
            "   meta_compositor_switch_workspace",
        );
        format!("{MOTION_HEADER}{body}\n  return direction;\n}}\n")
    } else {
        "#define switch_direction(from, to) \
         meta_workspace_manager_get_switch_direction((from)->manager, (from)->index, \
         (to)->index, clutter_get_text_direction () == CLUTTER_TEXT_DIRECTION_RTL)\n"
            .into()
    };
    let remap = [
        "meta_workspace_manager_update_workspace_layout",
        "meta_workspace_manager_override_workspace_layout",
        "meta_workspace_manager_calc_workspace_layout",
        "meta_workspace_manager_free_workspace_layout",
        "meta_workspace_manager_get_neighbor_index",
        "meta_workspace_manager_get_switch_direction",
        "meta_workspace_manager_get_switch_sound_direction",
        "meta_workspace_get_neighbor",
        "run_probe",
        "run_override_probe",
    ]
    .map(|symbol| format!("#define {symbol} {name}_{symbol}\n"))
    .concat();
    let variant = if original { "" } else { "#define GR8_FORK 1\n" };
    fs::write(
        path,
        format!("{remap}{variant}{HEADER}{manager}{sound}{neighbor}{motion}{BODY}"),
    )
    .expect("write fixture in ignored build directory");
}

fn prepare() -> CString {
    let directory = Path::new("build/workspace-layout-parity");
    fs::create_dir_all(directory).expect("prepare ignored build directory");
    adapter(
        &directory.join("original.c"),
        "original",
        &source_file("src/core/meta-workspace-manager.c"),
        &source_file("src/core/workspace.c"),
        true,
    );
    adapter(
        &directory.join("fork.c"),
        "fork",
        &fs::read_to_string("mutter/src/core/meta-workspace-manager.c").expect("read GR8 manager"),
        &fs::read_to_string("mutter/src/core/workspace.c").expect("read GR8 workspace"),
        false,
    );
    let flags = Command::new("pkg-config")
        .args(["--cflags", "--libs", "gobject-2.0"])
        .output()
        .expect("locate GLib");
    assert!(flags.status.success());
    let flags = std::str::from_utf8(&flags.stdout).expect("GLib flags are UTF-8");
    let object = std::env::var_os("GR8_PLACEMENT_OBJECT")
        .unwrap_or_else(|| "build/mutter/src/gr8-placement.o".into());
    let mtk = fs::canonicalize("build/original/mtk/mtk").expect("build pinned Mutter first");
    let library = directory.join("fixture.so");
    let compiler = std::env::var_os("CC").unwrap_or_else(|| "cc".into());
    assert!(
        Command::new(compiler)
            .args(["-std=c17", "-O2", "-shared", "-fPIC", "-Wl,-z,defs"])
            .arg("-Imutter/src")
            .arg(directory.join("original.c"))
            .arg(directory.join("fork.c"))
            .arg(object)
            .arg(format!("-L{}", mtk.display()))
            .arg(format!("-Wl,-rpath,{}", mtk.display()))
            .args(["-lmutter-mtk-51", "-lm"])
            .args(flags.split_whitespace())
            .arg("-o")
            .arg(&library)
            .status()
            .expect("compile layout fixtures")
            .success()
    );
    let symbols = Command::new("nm")
        .args(["-D", "--defined-only"])
        .arg(&library)
        .output()
        .expect("read dynamic symbols");
    assert!(symbols.status.success());
    assert!(
        !std::str::from_utf8(&symbols.stdout)
            .expect("symbol names")
            .contains("gr8_workspace_layout_"),
        "workspace layout symbols must stay private"
    );
    CString::new(library.as_os_str().as_encoded_bytes()).expect("shared library path")
}

struct Generator(u64);

impl Generator {
    fn next(&mut self, bound: c_int) -> c_int {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % bound as u64) as c_int
    }

    fn input(&mut self) -> Input {
        let count = self.next(20) + 1;
        Input {
            rows: self.next(10) - 3,
            columns: self.next(10) - 3,
            count,
            from: self.next(count + 3) - 1,
            to: self.next(count + 3) - 1,
            corner: self.next(4) as c_uint,
            vertical: self.next(2),
            text_direction: self.next(3),
            neighbor_direction: self.next(12) - 10,
            force_sound: 0,
            fail_allocation: 0,
        }
    }
}

fn run(probe: Probe, input: &Input) -> Output {
    let mut output = Output {
        grid: [0; CELLS],
        rows: 0,
        columns: 0,
        area: 0,
        row: 0,
        column: 0,
        neighbor: -1,
        motion: 0,
        sound: 2,
    };
    // SAFETY: The probe reads a live Input and fills the matching Output ABI.
    unsafe { probe(input, &mut output) };
    output
}

fn main() {
    let library = prepare();
    // SAFETY: The path is a NUL-terminated string.
    let handle = unsafe { dlopen(library.as_ptr(), 2) };
    if handle.is_null() {
        // SAFETY: Failed dlopen leaves a diagnostic valid until the next call.
        panic!("open probe: {:?}", unsafe { CStr::from_ptr(dlerror()) });
    }
    let load = |name: &CStr| {
        // SAFETY: The live handle contains the named probe with the Probe ABI.
        let symbol = unsafe { dlsym(handle, name.as_ptr()) };
        assert!(!symbol.is_null(), "missing probe {name:?}");
        // SAFETY: The named symbol is the matching C function.
        unsafe { std::mem::transmute::<*mut c_void, Probe>(symbol) }
    };
    let original = load(c"original_run_probe");
    let fork = load(c"fork_run_probe");
    let run_override = |name: &CStr| {
        // SAFETY: The live handle contains the named probe with the layout trace ABI.
        let symbol = unsafe { dlsym(handle, name.as_ptr()) };
        assert!(!symbol.is_null(), "missing probe {name:?}");
        // SAFETY: The symbol has the stated C signature and the output has 40 live ints.
        let mut trace = [0; OVERRIDE_TRACE];
        unsafe {
            let probe =
                std::mem::transmute::<*mut c_void, unsafe extern "C" fn(*mut c_int)>(symbol);
            probe(trace.as_mut_ptr());
        }
        trace
    };
    let override_trace = run_override(c"fork_run_override_probe");
    assert_eq!(override_trace, run_override(c"original_run_override_probe"));
    assert_eq!(
        override_trace,
        [
            0, 2, 3, 1, 1, 1, 2, 3, 1, 1, 0, 3, 2, 2, 0, 0, 2, 4, 3, 1, 1, 2, 4, 3, 1, 1, 2, 4, 3,
            1, 0, 4, 2, 0, 0, 1, 4, 2, 0, 0,
        ]
    );
    let mut generator = Generator(SEED);
    for _ in 0..CASES {
        let input = generator.input();
        assert_eq!(run(original, &input), run(fork, &input), "{input:?}");
    }

    let mut input = Input {
        rows: 2,
        columns: 3,
        count: 6,
        from: 0,
        to: 5,
        corner: 0,
        vertical: 0,
        text_direction: 1,
        neighbor_direction: -4,
        force_sound: 1,
        fail_allocation: 0,
    };
    for (rows, columns, count, corner) in [(0, 0, 0, 0), (i32::MAX, 2, 6, 0), (2, 3, 6, u32::MAX)] {
        let result = run(
            fork,
            &Input {
                rows,
                columns,
                count,
                corner,
                from: -1,
                ..input
            },
        );
        assert_eq!(
            (result.area, result.neighbor, result.motion, result.sound),
            (0, -1, 0, 1)
        );
    }
    input.fail_allocation = 1;
    let result = run(fork, &input);
    assert_eq!(
        (result.area, result.neighbor, result.motion, result.sound),
        (0, 1, -8, -4)
    );
    let result = run(
        fork,
        &Input {
            rows: 1,
            columns: i32::MAX,
            count: i32::MAX,
            from: i32::MAX - 2,
            to: i32::MAX - 1,
            ..input
        },
    );
    assert_eq!(
        (result.area, result.neighbor, result.motion, result.sound),
        (0, i32::MAX - 1, -4, -4)
    );
    input = Input {
        rows: 1,
        columns: 1,
        fail_allocation: 0,
        ..input
    };
    let result = run(fork, &input);
    assert_eq!(
        (result.area, result.neighbor, result.motion, result.sound),
        (1, 0, 0, 1)
    );

    // SAFETY: No probe calls follow closing this live handle.
    assert_eq!(unsafe { dlclose(handle) }, 0);
    println!("{CASES} generated workspace layouts matched Mutter 51.1 (seed {SEED:#x})");
    println!("Eight layout notifications matched through a nested update during override");
    println!("GR8 guarded six invalid-grid, allocation-failure and undersized-sound cases");
}

const HEADER: &str = r#"
#include <glib.h>
#include <string.h>
#ifdef GR8_FORK
#include "core/workspace-manager-state.h"
#endif

typedef enum {
  META_DISPLAY_TOPLEFT, META_DISPLAY_TOPRIGHT,
  META_DISPLAY_BOTTOMLEFT, META_DISPLAY_BOTTOMRIGHT,
} MetaDisplayCorner;
typedef enum {
  META_MOTION_UP = -1, META_MOTION_DOWN = -2, META_MOTION_LEFT = -3, META_MOTION_RIGHT = -4,
  META_MOTION_UP_LEFT = -5, META_MOTION_UP_RIGHT = -6,
  META_MOTION_DOWN_LEFT = -7, META_MOTION_DOWN_RIGHT = -8,
} MetaMotionDirection;
enum { CLUTTER_TEXT_DIRECTION_DEFAULT, CLUTTER_TEXT_DIRECTION_LTR, CLUTTER_TEXT_DIRECTION_RTL };

typedef struct {
  int rows, columns, count, from, to;
  guint corner;
  int vertical, text_direction, neighbor_direction, force_sound, fail_allocation;
} Input;
typedef struct {
  int grid[64], rows, columns, area, row, column, neighbor, motion, sound;
} Output;
typedef struct {
  int rows, cols;
  int *grid;
  int grid_area, current_row, current_col;
} MetaWorkspaceLayout;
typedef struct {
#ifdef GR8_FORK
  Gr8WorkspaceManagerState state;
#else
  int rows_of_workspaces, columns_of_workspaces, starting_corner, vertical_workspaces;
  gboolean workspace_layout_overridden;
#endif
} MetaWorkspaceManager;
typedef struct { MetaWorkspaceManager *manager; gpointer display; int index; } MetaWorkspace;
typedef void MetaSoundPlayer;

static const Input *input;
static Output *output;
static MetaWorkspace neighbor;
static int *override_trace;
static int override_count;
static gboolean nested_update;

void meta_workspace_manager_update_workspace_layout (MetaWorkspaceManager *, MetaDisplayCorner,
                                                     gboolean, int, int);

static void layout_notify (MetaWorkspaceManager *manager, const char *property)
{
  int *entry = &override_trace[5 * override_count++];
  g_assert (override_count <= 8);
  entry[0] = strcmp (property, "layout-columns") != 0;
#ifdef GR8_FORK
  Gr8WorkspaceLayoutParameters layout = gr8_workspace_manager_get_layout (&manager->state);
  entry[1] = layout.rows;
  entry[2] = layout.columns;
  entry[3] = layout.corner;
  entry[4] = layout.vertical;
#else
  entry[1] = manager->rows_of_workspaces;
  entry[2] = manager->columns_of_workspaces;
  entry[3] = manager->starting_corner;
  entry[4] = manager->vertical_workspaces;
#endif
  if (nested_update) {
    nested_update = FALSE;
    meta_workspace_manager_update_workspace_layout (manager, META_DISPLAY_BOTTOMRIGHT, TRUE, 2, 4);
  }
}

#define _(name) (name)
#define META_IS_WORKSPACE_MANAGER(manager) ((manager) != NULL)
#define G_OBJECT(manager) (manager)
#define g_object_notify layout_notify
#define meta_topic(...) ((void) 0)
#define meta_bug(...) g_assert_not_reached ()
#undef g_warning
#define g_warning(...) (output->sound = 1)
#undef g_warn_if_reached
#define g_warn_if_reached() (output->sound = 0)
#undef g_try_new
#define g_try_new(type, count) (input->fail_allocation ? NULL : g_try_malloc_n ((count), sizeof (type)))

static int meta_workspace_index (MetaWorkspace *workspace) { return workspace->index; }
static int meta_workspace_manager_get_n_workspaces (MetaWorkspaceManager *manager) { return input->count; }
static int clutter_get_text_direction (void) { return input->text_direction; }
static MetaWorkspace *meta_workspace_manager_get_workspace_by_index (MetaWorkspaceManager *manager, int index) {
  if (index < 0 || index >= input->count)
    return NULL;
  neighbor.index = index;
  return &neighbor;
}
static MetaSoundPlayer *meta_display_get_sound_player (gpointer display) { return NULL; }
static void meta_sound_player_play_from_theme (MetaSoundPlayer *player, const char *name,
                                                const char *description, gpointer cancellable) {
  if (strcmp (name, "desktop-switch-left") == 0)
    output->sound = META_MOTION_LEFT;
  else if (strcmp (name, "desktop-switch-right") == 0)
    output->sound = META_MOTION_RIGHT;
  else if (strcmp (name, "desktop-switch-up") == 0)
    output->sound = META_MOTION_UP;
  else if (strcmp (name, "desktop-switch-down") == 0)
    output->sound = META_MOTION_DOWN;
  else
    g_assert_not_reached ();
}
"#;

const MOTION_HEADER: &str = r#"
static MetaMotionDirection switch_direction (MetaWorkspace *old, MetaWorkspace *workspace)
{
  MetaWorkspaceLayout layout1, layout2;
  int num_workspaces, current_space, new_space;
  MetaMotionDirection direction;
"#;

const BODY: &str = r#"
void run_override_probe (int *trace)
{
  MetaWorkspaceManager manager = { 0 };
#ifdef GR8_FORK
  gr8_workspace_manager_state_init (&manager.state);
#endif
  override_trace = trace;
  override_count = 0;
  nested_update = FALSE;
  meta_workspace_manager_update_workspace_layout (&manager, META_DISPLAY_TOPRIGHT, TRUE, 2, 3);
  nested_update = TRUE;
  meta_workspace_manager_override_workspace_layout (&manager, META_DISPLAY_BOTTOMLEFT, FALSE, 3, 2);
  meta_workspace_manager_update_workspace_layout (&manager, META_DISPLAY_TOPRIGHT, FALSE, 3, 2);
  meta_workspace_manager_override_workspace_layout (&manager, META_DISPLAY_TOPLEFT, FALSE, 4, 2);
  g_assert_cmpint (override_count, ==, 8);
#ifdef GR8_FORK
  gr8_workspace_manager_state_finalize (&manager.state);
#endif
}

void run_probe (const Input *test, Output *result)
{
  input = test;
  output = result;
#ifdef GR8_FORK
  MetaWorkspaceManager manager;
  gr8_workspace_manager_state_init (&manager.state);
  gr8_workspace_manager_update_layout (&manager.state, (Gr8WorkspaceLayoutParameters) {
    .rows = input->rows,
    .columns = input->columns,
    .corner = input->corner,
    .vertical = input->vertical,
  });
#else
  MetaWorkspaceManager manager = {
    .rows_of_workspaces = input->rows,
    .columns_of_workspaces = input->columns,
    .starting_corner = input->corner,
    .vertical_workspaces = input->vertical,
  };
#endif
  MetaWorkspace from = { .manager = &manager, .index = input->from };
  MetaWorkspace to = { .manager = &manager, .index = input->to };
  MetaWorkspaceLayout layout;
  meta_workspace_manager_calc_workspace_layout (&manager, input->count, input->from, &layout);
  g_assert (layout.grid_area <= G_N_ELEMENTS (result->grid));
  if (layout.grid_area > 0)
    memcpy (result->grid, layout.grid, (gsize) layout.grid_area * sizeof (int));
  result->rows = layout.rows;
  result->columns = layout.cols;
  result->area = layout.grid_area;
  result->row = layout.current_row;
  result->column = layout.current_col;

  if (input->from < input->count) {
    MetaWorkspace *target = meta_workspace_get_neighbor (&from, input->neighbor_direction);
    if (target)
      result->neighbor = target->index;
  }
  result->motion = switch_direction (&from, &to);
  /* The reference would walk beyond an undersized grid for a missing
   * destination. Force only separate GR8 safety cases through that path. */
  if (input->force_sound ||
      (input->to >= 0 && input->to < input->count && input->to < layout.grid_area))
    workspace_switch_sound (&from, &to);
  meta_workspace_manager_free_workspace_layout (&layout);
#ifdef GR8_FORK
  gr8_workspace_manager_state_finalize (&manager.state);
#endif
}
"#;
