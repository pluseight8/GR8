// SPDX-License-Identifier: GPL-2.0-or-later

//! Compare computed features and native effect ordering with Mutter 51.1.

#[path = "../mutter/src/core/window-feature-policy.rs"]
mod features;

use features::{Facts, Step};
use std::{
    ffi::{CString, c_char, c_int, c_void},
    fs, mem,
    path::Path,
    process::Command,
};

const CASES: u32 = 16_384;
const SEED: u32 = 0xc802_54e7;

#[derive(Clone, Copy, Debug)]
#[repr(C)]
struct Input {
    flags: u32,
    motif: u32,
    input: u32,
    kind: i32,
    min: [i32; 2],
    max: [i32; 2],
    screen: [i32; 2],
    work_area: [i32; 2],
    skip_hints: u32,
    nested_changes: u32,
}

#[derive(Default, Debug, PartialEq, Eq)]
#[repr(C)]
struct Output {
    flags: u32,
    count: usize,
    trace: [u32; 12],
}

impl Output {
    fn record(&mut self, step: Step) {
        self.trace[self.count] = step as u32 | self.flags << 8;
        self.count += 1;
    }
}

fn candidate(input: Input) -> Output {
    let mut output = Output {
        flags: input.flags,
        ..Output::default()
    };
    let mut facts = Facts {
        flags: input.flags,
        motif: input.motif,
        input: input.input,
        kind: input.kind,
        min: input.min,
        max: input.max,
        available: [0; 2],
        skip_hints: input.skip_hints,
    };
    features::recalculate(|step, flags| {
        match step {
            Step::Read => {}
            Step::ReadSkipInputs | Step::Publish => output.flags = flags,
            Step::ReportResizeHint | Step::QueryScreen | Step::QueryWorkArea => {
                output.flags = flags;
                output.record(step);
                facts.available = if matches!(step, Step::QueryScreen) {
                    input.screen
                } else {
                    input.work_area
                };
            }
            _ => {
                output.record(step);
                match step {
                    Step::NotifySkipTaskbar => {
                        if input.nested_changes & 1 != 0 {
                            output.flags ^= 1 << 8;
                        }
                        if input.nested_changes & 8 != 0 {
                            facts.input |= 1 << 8;
                        }
                    }
                    Step::UpdateSticky if input.nested_changes & 2 != 0 => output.flags ^= 1 << 6,
                    Step::SetAllowedActions if input.nested_changes & 4 != 0 => {
                        output.flags ^= 1 << 6;
                    }
                    _ => {}
                }
            }
        }
        facts.flags = output.flags;
        facts
    });
    output
}

// SAFETY: Linux loader APIs with a live local shared library and C strings.
#[link(name = "dl")]
unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(library: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlclose(library: *mut c_void) -> c_int;
}

fn compile_archive() -> CString {
    let archived = Command::new("git")
        .args(["show", "9134e3a58:src/core/window.c"])
        .output()
        .expect("read archived Mutter source");
    assert!(archived.status.success());
    let original = String::from_utf8(archived.stdout).unwrap();
    let (_, original) = original
        .split_once("static void\nmeta_window_recalc_skip_features (")
        .unwrap();
    let (original, _) = original
        .split_once("void\nmeta_window_show_menu (")
        .unwrap();
    let dir = Path::new("build/window-feature-policy-parity");
    fs::create_dir_all(dir).unwrap();
    let source = dir.join("original.c");
    let library = dir.join("original.so");
    fs::write(
        &source,
        format!("{HEADER}static void\nmeta_window_recalc_skip_features ({original}{ADAPTER}"),
    )
    .unwrap();
    assert!(
        Command::new(std::env::var_os("CC").unwrap_or_else(|| "cc".into()))
            .args([
                "-std=c17", "-shared", "-fPIC", "-Wall", "-Wextra", "-Werror"
            ])
            .arg(source)
            .arg("-o")
            .arg(&library)
            .status()
            .unwrap()
            .success()
    );
    CString::new(library.as_os_str().as_encoded_bytes()).unwrap()
}

fn main() {
    let path = compile_archive();
    // SAFETY: The compiled fixture provides the C representation declared here.
    unsafe {
        let library = dlopen(path.as_ptr(), 2);
        assert!(!library.is_null());
        let symbol = dlsym(library, c"archived_features".as_ptr());
        assert!(!symbol.is_null());
        let original: unsafe extern "C" fn(*const Input, *mut Output) = mem::transmute(symbol);
        let mut seed = SEED;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed
        };
        for case in 0..CASES {
            let min = [100 + (next() % 1200) as i32, 100 + (next() % 900) as i32];
            let input = Input {
                flags: next() & 0x7ff,
                motif: next() & 0x7f,
                input: next() & 0xff,
                kind: (case % 16) as i32,
                min,
                max: if case & 16 == 0 { min } else { [i32::MAX; 2] },
                screen: if case & 32 == 0 { min } else { [800, 600] },
                work_area: [704, 537],
                skip_hints: next() & 0x600,
                nested_changes: next() & 7,
            };
            let mut reference = Output::default();
            original(&input, &mut reference);
            assert_eq!(candidate(input), reference, "case {case}, {input:?}");
        }
        assert_eq!(dlclose(library), 0);
    }
    let retired = candidate(Input {
        flags: 0,
        motif: 0x7f,
        input: 0x40,
        kind: 0,
        min: [100, 100],
        max: [700, 600],
        screen: [800, 600],
        work_area: [704, 537],
        skip_hints: 0,
        nested_changes: 8,
    });
    assert_eq!(retired.count, 2);
    assert_eq!(retired.trace[1] & 0xff, Step::NotifySkipTaskbar as u32);
    println!("{CASES} window feature traces matched Mutter 51.1 (seed {SEED:#x})");
}

const HEADER: &str = r#"
#include <stddef.h>
#include <stdint.h>
typedef int gboolean;
#define FALSE 0
#define TRUE 1
#define G_OBJECT(window) (window)
#define FEATURE_FIELDS(F) F(decorated,0) F(border_only,1) F(has_close_func,2) \
  F(has_minimize_func,3) F(has_maximize_func,4) F(has_move_func,5) F(has_resize_func,6) \
  F(has_fullscreen_func,7) F(always_sticky,8) F(skip_taskbar,9) F(skip_pager,10)
#define MOTIF_FIELDS(F) F(mwm_decorated,0) F(mwm_border_only,1) F(mwm_has_close_func,2) \
  F(mwm_has_minimize_func,3) F(mwm_has_maximize_func,4) F(mwm_has_move_func,5) F(mwm_has_resize_func,6)
enum {
  META_WINDOW_NORMAL, META_WINDOW_DESKTOP, META_WINDOW_DOCK, META_WINDOW_DIALOG,
  META_WINDOW_MODAL_DIALOG, META_WINDOW_TOOLBAR, META_WINDOW_MENU, META_WINDOW_UTILITY,
  META_WINDOW_SPLASHSCREEN, META_WINDOW_DROPDOWN_MENU, META_WINDOW_POPUP_MENU,
  META_WINDOW_TOOLTIP, META_WINDOW_NOTIFICATION, META_WINDOW_COMBO, META_WINDOW_DND,
  META_WINDOW_OVERRIDE_OTHER
};
enum { META_WINDOW_CLIENT_TYPE_X11 = 1, META_FRAME_TYPE_LAST = 1, META_DEBUG_X11 = 1,
       META_DEBUG_WINDOW_OPS = 2, PROP_SKIP_TASKBAR = 7, PROP_RESIZEABLE = 10 };
enum { WARN = 1, SCREEN = 2, WORK = 3, SKIP_HINTS = 5, STICKY = 8, ACTIONS = 9, FRAME = 11 };
typedef struct { uint32_t flags, motif, input; int kind, min[2], max[2], screen[2], work_area[2];
                 uint32_t skip_hints, nested_changes; } Input;
typedef struct { uint32_t flags; size_t count; uint32_t trace[12]; } Output;
typedef struct { int x, y, width, height; } MtkRectangle;
typedef struct Window MetaWindow;
struct Window {
#define FIELD(name,bit) gboolean name;
  FEATURE_FIELDS(FIELD) MOTIF_FIELDS(FIELD)
#undef FIELD
  int client_type, type;
  gboolean constructing, override_redirect, skip_from_window_list;
  struct { int min_width,min_height,max_width,max_height; } size_hints;
  const Input *input;
  Output *output;
  void *monitor;
  MetaWindow *transient_for;
  MetaWindow *display;
};
static uint32_t window_flags(const MetaWindow *window) {
#define FLAG(name,bit) | ((uint32_t)window->name << (bit))
  return 0 FEATURE_FIELDS(FLAG);
#undef FLAG
}
static void record(MetaWindow *window, uint32_t step) {
  window->output->trace[window->output->count++] = window_flags(window) << 8 | step;
}
#define meta_topic(topic, ...) do { if ((topic) == META_DEBUG_X11) record(window, WARN); } while (0)
static int meta_window_get_frame_type(MetaWindow *window) { return !!(window->input->input & 4); }
static int meta_window_is_fullscreen(MetaWindow *window) { return !!(window->input->input & 8); }
static void meta_display_get_size(MetaWindow *window, int *width, int *height) {
  record(window, SCREEN);
  *width = window->input->screen[0]; *height = window->input->screen[1];
}
static void meta_window_get_work_area_current_monitor(MetaWindow *window, MtkRectangle *area) {
  record(window, WORK);
  *area = (MtkRectangle) { .width = window->input->work_area[0], .height = window->input->work_area[1] };
}
static void meta_window_frame_rect_to_client_rect(MetaWindow *window, const MtkRectangle *area, MtkRectangle *client) {
  (void) window; *client = *area;
}
static void meta_window_get_default_skip_hints(MetaWindow *window, gboolean *taskbar, gboolean *pager) {
  record(window, SKIP_HINTS);
  *taskbar = !!(window->input->skip_hints & 0x200);
  *pager = !!(window->input->skip_hints & 0x400);
}
static const int obj_props[] = { [PROP_SKIP_TASKBAR] = PROP_SKIP_TASKBAR, [PROP_RESIZEABLE] = PROP_RESIZEABLE };
static void g_object_notify_by_pspec(MetaWindow *window, int property) {
  record(window, property);
  if (property == PROP_SKIP_TASKBAR && (window->input->nested_changes & 1))
    window->always_sticky ^= TRUE;
}
static void meta_window_on_all_workspaces_changed(MetaWindow *window) {
  record(window, STICKY);
  if (window->input->nested_changes & 2) window->has_resize_func ^= TRUE;
}
static void set_allowed_actions_hint(MetaWindow *window) {
  record(window, ACTIONS);
  if (window->input->nested_changes & 4) window->has_resize_func ^= TRUE;
}
static void meta_window_frame_size_changed(MetaWindow *window) { record(window, FRAME); }
"#;

const ADAPTER: &str = r#"
void archived_features(const Input *input, Output *output)
{
  MetaWindow window = { .input = input, .output = output, .type = input->kind,
    .client_type = !!(input->input & 1), .override_redirect = !!(input->input & 2),
    .skip_from_window_list = !!(input->input & 64), .constructing = !!(input->input & 128),
    .size_hints = { input->min[0], input->min[1], input->max[0], input->max[1] },
    .display = &window, .monitor = (input->input & 16) ? &window : NULL,
    .transient_for = (input->input & 32) ? &window : NULL };
#define INITIAL_FEATURE(name,bit) window.name = !!(input->flags & (1u << (bit)));
  FEATURE_FIELDS(INITIAL_FEATURE)
#undef INITIAL_FEATURE
#define INITIAL_MOTIF(name,bit) window.name = !!(input->motif & (1u << (bit)));
  MOTIF_FIELDS(INITIAL_MOTIF)
#undef INITIAL_MOTIF
  meta_window_recalc_features(&window);
  output->flags = window_flags(&window);
}
"#;
