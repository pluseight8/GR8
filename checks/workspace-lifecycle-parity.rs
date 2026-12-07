// SPDX-License-Identifier: GPL-2.0-or-later

//! Compares sequences of workspace lifecycle effects against pinned Mutter.

use std::ffi::{CStr, CString, c_char, c_int, c_uint, c_void};
use std::fs;
use std::path::Path;
use std::process::Command;

const REFERENCE: &str = "9134e3a5869ce232bf95b77519005865747ba603";
const SEED: u64 = 0xca81_9345_e6d3_062e;
const SEQUENCES: usize = 128;
const STEPS: usize = 40;
const EVENTS: usize = 4096;

#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
struct Step {
    action: c_uint,
    subject: c_uint,
    argument: c_uint,
}

#[derive(Debug)]
#[repr(C)]
struct Input {
    initial_count: c_uint,
    initial_active: c_uint,
    dynamic: c_uint,
    nested: c_uint,
    count: c_uint,
    steps: [Step; STEPS],
}

#[derive(Debug, PartialEq, Eq)]
#[repr(C)]
struct Output {
    events: [c_uint; EVENTS],
    count: c_uint,
    stale_added: c_uint,
    final_count: c_uint,
    final_active: c_uint,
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

fn adapter(path: &Path, name: &str, source: &str, start: &str) {
    let (_, functions) = source.split_once(start).expect("workspace lifecycle entry");
    let (functions, _) = functions
        .split_once("void\nmeta_workspace_manager_update_workspace_layout")
        .expect("workspace lifecycle end");
    let remap = [
        "meta_workspace_manager_append_new_workspace",
        "meta_workspace_manager_remove_workspace",
        "meta_workspace_manager_reorder_workspace",
        "meta_workspace_manager_update_num_workspaces",
        "run_probe",
    ]
    .map(|symbol| format!("#define {symbol} {name}_{symbol}\n"))
    .concat();
    let variant = if name == "fork" {
        "#define GR8_FORK 1\n"
    } else {
        ""
    };
    fs::write(
        path,
        format!("{remap}{variant}{HEADER}{start}{functions}{BODY}"),
    )
    .expect("write fixture in ignored build directory");
}

fn prepare() -> CString {
    let directory = Path::new("build/workspace-lifecycle-parity");
    fs::create_dir_all(directory).expect("prepare ignored build directory");
    let original = Command::new("git")
        .args([
            "show",
            &format!("{REFERENCE}:src/core/meta-workspace-manager.c"),
        ])
        .output()
        .expect("read pinned source");
    assert!(original.status.success());
    adapter(
        &directory.join("original.c"),
        "original",
        &String::from_utf8(original.stdout).expect("source is UTF-8"),
        "void\nmeta_workspace_manager_remove_workspace",
    );
    adapter(
        &directory.join("fork.c"),
        "fork",
        &fs::read_to_string("mutter/src/core/meta-workspace-manager.c").expect("read GR8 source"),
        "typedef enum\n{\n  GR8_WORKSPACE_LIFECYCLE_INSPECT",
    );
    let flags = Command::new("pkg-config")
        .args(["--cflags", "--libs", "gobject-2.0"])
        .output()
        .expect("locate GLib");
    assert!(flags.status.success());
    let flags = std::str::from_utf8(&flags.stdout).expect("GLib flags are UTF-8");
    let mtk = fs::canonicalize("build/original/mtk/mtk").expect("build pinned Mutter first");
    let object = std::env::var_os("GR8_PLACEMENT_OBJECT")
        .unwrap_or_else(|| "build/mutter/src/gr8-placement.o".into());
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
            .expect("compile lifecycle adapters")
            .success()
    );
    let symbols = Command::new("nm")
        .args(["-D", "--defined-only"])
        .arg(&library)
        .output()
        .expect("read dynamic symbols");
    assert!(symbols.status.success());
    let symbols = std::str::from_utf8(&symbols.stdout).expect("symbol names");
    assert!(!symbols.contains("gr8_workspace_lifecycle"));
    assert!(!symbols.contains("gr8_reorder_workspaces"));
    assert!(!symbols.contains("gr8_workspace_collection_"));
    CString::new(library.as_os_str().as_encoded_bytes()).expect("shared library path")
}

struct Generator(u64);

impl Generator {
    fn next(&mut self, bound: u32) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % u64::from(bound)) as u32
    }

    fn input(&mut self) -> Input {
        let initial_count = self.next(6) + 1;
        Input {
            initial_count,
            initial_active: self.next(initial_count),
            dynamic: self.next(2),
            nested: 0,
            count: STEPS as c_uint,
            steps: std::array::from_fn(|_| Step {
                action: self.next(4),
                subject: self.next(16),
                argument: self.next(8),
            }),
        }
    }
}

fn run(probe: Probe, input: &Input) -> Output {
    let mut output = Output {
        events: [0; EVENTS],
        count: 0,
        stale_added: 0,
        final_count: 0,
        final_active: 0,
    };
    // SAFETY: C reads this initialized input and fills one live output.
    unsafe { probe(input, &mut output) };
    output
}

fn main() {
    let library = prepare();
    // SAFETY: The library path is a NUL-terminated string.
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
    let mut generator = Generator(SEED);
    for sequence in 0..SEQUENCES {
        let input = generator.input();
        assert_eq!(
            run(original, &input),
            run(fork, &input),
            "sequence {sequence}: {input:?}"
        );
    }

    let mut input = Input {
        initial_count: 3,
        initial_active: 1,
        dynamic: 1,
        nested: 1,
        count: 1,
        steps: [Step::default(); STEPS],
    };
    // The pinned implementation would access a removed link on these paths.
    input.steps[0] = Step {
        action: 1,
        subject: 1,
        argument: 0,
    };
    let removed = run(fork, &input);
    assert_eq!((removed.final_count, removed.final_active), (1, 1));
    input.steps[0] = Step {
        action: 3,
        subject: 1,
        argument: 2,
    };
    let reordered = run(fork, &input);
    assert_eq!((reordered.final_count, reordered.final_active), (2, 2));
    input.nested = 2;
    input.steps[0] = Step {
        action: 2,
        subject: 0,
        argument: 5,
    };
    let upstream = run(original, &input);
    let resized = run(fork, &input);
    assert_eq!((upstream.final_count, resized.final_count), (1, 1));
    assert_eq!((upstream.stale_added, resized.stale_added), (2, 0));
    // SAFETY: No probe calls follow closing this live handle.
    assert_eq!(unsafe { dlclose(handle) }, 0);
    println!(
        "{SEQUENCES} workspace lifecycle sequences ({STEPS} actions each) matched Mutter 51.1 (seed {SEED:#x})"
    );
    println!(
        "GR8 guarded nested removal in remove and reorder and suppressed two stale workspace-added signals"
    );
}

const HEADER: &str = r#"
#include <glib-object.h>
#ifdef GR8_FORK
#include "core/workspace-manager-state.h"
#endif
#include <stdarg.h>
typedef struct { guint action, subject, argument; } Step;
typedef struct { guint initial_count, initial_active, dynamic, nested, count; Step steps[40]; } Input;
typedef struct { guint events[4096], count, stale_added, final_count, final_active; } Output;
typedef struct _MetaWorkspace MetaWorkspace;
typedef struct _MetaWorkspaceManager MetaWorkspaceManager;
typedef struct { int closing; } MetaDisplay;
typedef struct { MetaWorkspace *workspace; gboolean on_all_workspaces; } MetaWindow;
struct _MetaWorkspaceManager {
  MetaDisplay *display;
#ifdef GR8_FORK
  Gr8WorkspaceManagerState state;
#else
  GList *workspaces;
  MetaWorkspace *active_workspace;
  guint64 activation_generation;
#endif
};
struct _MetaWorkspace {
  MetaWorkspaceManager *manager;
  GList *windows;
  guint id;
};

static void discard_ref (void *object) {}
G_DEFINE_AUTOPTR_CLEANUP_FUNC (MetaWorkspaceManager, discard_ref)
static void discard_gobject_ref (GObject **object) { *object = NULL; }
static void discard_gobject_list (GList **list) { g_list_free (*list); }
#undef G_OBJECT
#define G_OBJECT(object) ((GObject *) (object))
#define META_DISPLAY(object) ((MetaDisplay *) (object))
#define META_IS_WORKSPACE_MANAGER(object) ((object) != NULL)
#define glib_autoptr_cleanup_GObject discard_gobject_ref
#define glib_listautoptr_cleanup_GObject discard_gobject_list
#undef g_set_object
#define g_set_object(dest, src) (*(dest) = (src))
#undef g_clear_object
#define g_clear_object(dest) (*(dest) = NULL)
#undef g_object_ref
#define g_object_ref(object) (object)
#define g_object_unref discard_ref
static GList *meta_workspace_ref_member_snapshot (MetaWorkspace *workspace) {
  return g_list_copy (workspace->windows);
}

enum { ACTIVE_WORKSPACE_CHANGED, WORKSPACE_ADDED, WORKSPACE_REMOVED, WORKSPACES_REORDERED };
static guint workspace_manager_signals[] = { 1, 2, 3, 4 };
enum {
  CREATE = 1, ACTIVATE, RELOCATE, DETACH, PREFS, WORKAREA, INDEX,
  ACTIVE_SIGNAL, ADDED_SIGNAL, REMOVED_SIGNAL, REORDERED_SIGNAL, COUNT, RESULT, CHECKPOINT,
};
static const Input *input;
static Output *output;
static MetaWorkspace workspaces[256];
static MetaWindow windows[6];
static guint created, next_window;
static gboolean nested_fired;

void meta_workspace_manager_remove_workspace (MetaWorkspaceManager *, MetaWorkspace *, guint32);
void meta_workspace_manager_update_num_workspaces (MetaWorkspaceManager *, guint32, int);

static void record (guint event, guint first, guint second) {
  g_assert (output->count < G_N_ELEMENTS (output->events));
  output->events[output->count++] = (event << 24) | (first << 12) | second;
}
static GList *meta_workspace_manager_get_workspaces (MetaWorkspaceManager *manager) {
#ifdef GR8_FORK
  return gr8_workspace_collection_list (&manager->state);
#else
  return manager->workspaces;
#endif
}
static MetaWorkspace *meta_workspace_manager_get_active_workspace (MetaWorkspaceManager *manager) {
#ifdef GR8_FORK
  return gr8_workspace_collection_active (&manager->state);
#else
  return manager->active_workspace;
#endif
}
static void set_active_workspace (MetaWorkspaceManager *manager, MetaWorkspace *workspace) {
#ifdef GR8_FORK
  gboolean installed = gr8_workspace_collection_set_active (&manager->state, workspace);
  g_assert (installed);
#else
  manager->active_workspace = workspace;
#endif
}
static int meta_workspace_index (MetaWorkspace *workspace) {
#ifdef GR8_FORK
  return gr8_workspace_collection_index (&workspace->manager->state, workspace);
#else
  return g_list_index (workspace->manager->workspaces, workspace);
#endif
}
static gboolean meta_workspace_manager_has_workspace (MetaWorkspaceManager *manager, MetaWorkspace *workspace) {
#ifdef GR8_FORK
  return gr8_workspace_collection_index (&manager->state, workspace) >= 0;
#else
  return g_list_find (meta_workspace_manager_get_workspaces (manager), workspace) != NULL;
#endif
}
static int meta_workspace_manager_get_active_workspace_index (MetaWorkspaceManager *manager) {
  MetaWorkspace *workspace = meta_workspace_manager_get_active_workspace (manager);
  return workspace ? meta_workspace_index (workspace) : -1;
}
static int meta_workspace_manager_get_n_workspaces (MetaWorkspaceManager *manager) {
#ifdef GR8_FORK
  return gr8_workspace_collection_count (&manager->state);
#else
  return g_list_length (manager->workspaces);
#endif
}
static MetaWorkspace *meta_workspace_manager_get_workspace_by_index (MetaWorkspaceManager *manager, int index) {
#ifdef GR8_FORK
  return gr8_workspace_collection_at (&manager->state, index);
#else
  return g_list_nth_data (manager->workspaces, index);
#endif
}
static guint64 meta_workspace_get_switch_generation (MetaWorkspaceManager *manager) {
#ifdef GR8_FORK
  return gr8_workspace_manager_get_generations (&manager->state).activation;
#else
  return manager->activation_generation;
#endif
}
static void emit_signal (MetaWorkspaceManager *manager, guint signal, guint detail, ...) {
  if (signal == workspace_manager_signals[ACTIVE_WORKSPACE_CHANGED]) {
    record (ACTIVE_SIGNAL, meta_workspace_manager_get_active_workspace (manager)->id,
            meta_workspace_manager_get_active_workspace_index (manager));
    if (input->nested == 1 && !nested_fired) {
      nested_fired = TRUE;
      meta_workspace_manager_remove_workspace (manager, &workspaces[2], 17);
    }
  } else if (signal == workspace_manager_signals[WORKSPACE_ADDED] ||
             signal == workspace_manager_signals[WORKSPACE_REMOVED]) {
    va_list args;
    va_start (args, detail);
    int index = va_arg (args, int);
    va_end (args);
    if (signal == workspace_manager_signals[WORKSPACE_ADDED]) {
      if (index >= meta_workspace_manager_get_n_workspaces (manager))
        output->stale_added++;
      record (ADDED_SIGNAL, index, 0);
      if (input->nested == 2 && !nested_fired) {
        nested_fired = TRUE;
        meta_workspace_manager_update_num_workspaces (manager, 17, 1);
      }
    } else {
      record (REMOVED_SIGNAL, index, 0);
    }
  } else {
    g_assert (signal == workspace_manager_signals[WORKSPACES_REORDERED]);
    record (REORDERED_SIGNAL, 0, 0);
  }
}
#define g_signal_emit emit_signal
static void notify_count (GObject *object, const char *name) {
  g_assert (strcmp (name, "n-workspaces") == 0);
  record (COUNT, meta_workspace_manager_get_n_workspaces ((MetaWorkspaceManager *) object), 0);
}
#define g_object_notify notify_count
static MetaWorkspace *meta_workspace_new (MetaWorkspaceManager *manager) {
  g_assert (created < G_N_ELEMENTS (workspaces));
  MetaWorkspace *workspace = &workspaces[created++];
  *workspace = (MetaWorkspace) { .manager = manager, .id = created };
#ifdef GR8_FORK
  gr8_workspace_collection_append (&manager->state, g_list_prepend (NULL, workspace));
#else
  manager->workspaces = g_list_append (manager->workspaces, workspace);
#endif
  record (CREATE, workspace->id, 0);
  return workspace;
}
static void meta_workspace_activate (MetaWorkspace *workspace, guint32 timestamp) {
  MetaWorkspaceManager *manager = workspace->manager;
  g_assert (meta_workspace_manager_has_workspace (manager, workspace));
  set_active_workspace (manager, workspace);
#ifdef GR8_FORK
  gr8_workspace_manager_advance_activation (&manager->state);
#else
  manager->activation_generation++;
#endif
  record (ACTIVATE, workspace->id, timestamp);
  emit_signal (manager, workspace_manager_signals[ACTIVE_WORKSPACE_CHANGED], 0);
}
static void meta_workspace_index_changed (MetaWorkspace *workspace) {
  g_assert (meta_workspace_index (workspace) >= 0);
  record (INDEX, workspace->id, meta_workspace_index (workspace));
}
static void meta_workspace_relocate_windows (MetaWorkspace *workspace, MetaWorkspace *replacement) {
  g_assert (workspace != replacement && meta_workspace_index (replacement) >= 0);
  record (RELOCATE, workspace->id, replacement->id);
  for (GList *link = workspace->windows; link; link = link->next) {
    MetaWindow *window = link->data;
    window->workspace = replacement;
  }
  replacement->windows = g_list_concat (replacement->windows, workspace->windows);
  workspace->windows = NULL;
}
static void meta_workspace_remove (MetaWorkspace *workspace) {
  MetaWorkspaceManager *manager = workspace->manager;
  g_assert (workspace != meta_workspace_manager_get_active_workspace (manager) && workspace->windows == NULL);
  record (DETACH, workspace->id, 0);
#ifdef GR8_FORK
  GList *detached = gr8_workspace_collection_detach (&manager->state, workspace);
  g_assert (detached && !detached->next && !detached->prev);
  g_list_free_1 (detached);
#else
  manager->workspaces = g_list_remove (manager->workspaces, workspace);
#endif
}
static gboolean meta_prefs_get_dynamic_workspaces (void) { return input->dynamic; }
static void meta_prefs_set_num_workspaces (int count) { record (PREFS, count, 0); }
static void meta_display_queue_workarea_recalc (MetaDisplay *display) { record (WORKAREA, 0, 0); }
"#;

const BODY: &str = r#"
static void checkpoint (MetaWorkspaceManager *manager, guint number)
{
  GList *workspaces = meta_workspace_manager_get_workspaces (manager);
  MetaWorkspace *active = meta_workspace_manager_get_active_workspace (manager);
  guint count = meta_workspace_manager_get_n_workspaces (manager);
  g_assert (count > 0 && g_list_length (workspaces) == count && g_list_find (workspaces, active));
  record (CHECKPOINT, number, count);
  record (CHECKPOINT, active->id, meta_workspace_manager_get_active_workspace_index (manager));
  GList *previous = NULL;
  guint position = 0;
  for (GList *link = workspaces; link; link = link->next) {
    MetaWorkspace *workspace = link->data;
    g_assert (link->prev == previous && workspace == meta_workspace_manager_get_workspace_by_index (manager, position++));
    g_assert (!g_list_find (link->next, workspace));
    record (CHECKPOINT, workspace->id, g_list_length (workspace->windows));
    previous = link;
  }
  for (guint index = 0; index < next_window; index++) {
    MetaWindow *window = &windows[index];
    g_assert (g_list_find (workspaces, window->workspace));
    GList *link = g_list_find (window->workspace->windows, window);
    g_assert (link && !g_list_find (link->next, window));
    record (CHECKPOINT, index, window->workspace->id);
  }
}

void run_probe (const Input *test, Output *result)
{
  input = test;
  output = result;
  created = next_window = 0;
  nested_fired = FALSE;
  MetaDisplay display = { 0 };
  MetaWorkspaceManager manager = { .display = &display };
#ifdef GR8_FORK
  gr8_workspace_manager_state_init (&manager.state);
#endif
  for (guint index = 0; index < input->initial_count; index++) {
    MetaWorkspace *workspace = meta_workspace_new (&manager);
    MetaWindow *window = &windows[next_window++];
    *window = (MetaWindow) { .workspace = workspace };
    workspace->windows = g_list_prepend (workspace->windows, window);
  }
  set_active_workspace (&manager, meta_workspace_manager_get_workspace_by_index (&manager, input->initial_active));
  for (guint index = 0; index < input->count; index++) {
    const Step *step = &input->steps[index];
    guint count = meta_workspace_manager_get_n_workspaces (&manager);
    MetaWorkspace *subject = meta_workspace_manager_get_workspace_by_index (&manager, step->subject % count);
    guint32 timestamp = index + 17;
    switch (step->action) {
    case 0: {
      MetaWorkspace *result = meta_workspace_manager_append_new_workspace (&manager, step->argument & 1, timestamp);
      record (RESULT, result ? result->id : 0, 0);
      break;
    }
    case 1:
      meta_workspace_manager_remove_workspace (&manager, subject, timestamp);
      break;
    case 2:
      meta_workspace_manager_update_num_workspaces (&manager, timestamp, step->argument + 1);
      break;
    case 3:
      meta_workspace_manager_reorder_workspace (&manager, subject, step->argument % count);
      break;
    }
    checkpoint (&manager, index);
  }
  result->final_count = meta_workspace_manager_get_n_workspaces (&manager);
  result->final_active = meta_workspace_manager_get_active_workspace (&manager)->id;
  for (GList *link = meta_workspace_manager_get_workspaces (&manager); link; link = link->next)
    g_list_free (((MetaWorkspace *) link->data)->windows);
#ifdef GR8_FORK
  set_active_workspace (&manager, NULL);
  while (meta_workspace_manager_get_workspaces (&manager)) {
    MetaWorkspace *workspace = meta_workspace_manager_get_workspace_by_index (&manager, 0);
    GList *detached = gr8_workspace_collection_detach (&manager.state, workspace);
    g_list_free_1 (detached);
  }
  gr8_workspace_manager_state_finalize (&manager.state);
#else
  g_list_free (manager.workspaces);
#endif
}
"#;
