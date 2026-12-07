// SPDX-License-Identifier: GPL-2.0-or-later

//! Compare sticky-focus idle replacement and shutdown against Mutter 51.1.

use std::ffi::{CString, c_int, c_uint, c_void};
use std::fs;
use std::path::Path;
use std::process::Command;

const REFERENCE: &str = "9134e3a5869ce232bf95b77519005865747ba603:src/core/display.c";
const HEADER: &str = r#"
#include <glib.h>

#define META_DISPLAY(data) ((MetaDisplay *) (data))
#define META_CURRENT_TIME 0

typedef struct { gsize storage[2]; } Gr8ObservedWindow;
typedef struct { gsize storage[5]; } Gr8StickyMouseFocus;
typedef struct { gpointer window; gulong handler; } Gr8ObservedTarget;
typedef struct {
  gpointer pointer_window;
  struct { gpointer sticky_focus; guint idle_handle_id; } mouse_focus;
} MetaDisplayPrivate;

typedef struct {
  MetaDisplayPrivate native;
  Gr8StickyMouseFocus sticky;
  GMainContext *context;
  guint callbacks;
  gboolean reference;
} MetaDisplay;

static MetaDisplayPrivate *meta_display_get_instance_private (MetaDisplay *display) {
  return &display->native;
}

typedef void (*OnceFunc) (gpointer);
typedef struct { OnceFunc callback; gpointer data; } Once;

static gboolean dispatch_once (gpointer data) {
  Once *once = data;
  once->callback (once->data);
  return G_SOURCE_REMOVE;
}

static guint mtk_idle_add_once (OnceFunc callback, gpointer data) {
  g_autoptr (GSource) source = g_idle_source_new ();
  Once *once = g_new (Once, 1);
  *once = (Once) { callback, data };
  g_source_set_callback (source, dispatch_once, once, g_free);
  return g_source_attach (source, g_main_context_get_thread_default ());
}

static void mtk_source_set_name_by_id (guint id, const char *name) {
  GSource *source = g_main_context_find_source_by_id (g_main_context_get_thread_default (), id);
  g_assert_nonnull (source);
  g_source_set_name (source, name);
}

static gboolean mtk_source_remove (guint id) {
  GSource *source = g_main_context_find_source_by_id (g_main_context_get_thread_default (), id);
  g_assert_nonnull (source);
  g_source_destroy (source);
  return TRUE;
}

static void clear_sticky_mouse_focus (MetaDisplay *display) {
  display->native.mouse_focus.sticky_focus = NULL;
}

static void focus_mouse_mode (MetaDisplay *display, gpointer window, guint timestamp);
"#;

const DRIVER: &str = r#"
void gr8_sticky_mouse_focus_init (Gr8StickyMouseFocus *);
void gr8_sticky_mouse_focus_finalize (Gr8StickyMouseFocus *);
Gr8ObservedWindow *gr8_sticky_mouse_focus_target (Gr8StickyMouseFocus *);
void gr8_sticky_mouse_focus_queue_idle (const Gr8StickyMouseFocus *, GSourceFunc, gpointer);
void gr8_sticky_mouse_focus_cancel_idle (const Gr8StickyMouseFocus *);
void gr8_sticky_mouse_focus_finish_idle (const Gr8StickyMouseFocus *);
void gr8_sticky_mouse_focus_shutdown (const Gr8StickyMouseFocus *);
void gr8_observed_window_set (const Gr8ObservedWindow *, gpointer, gulong);
Gr8ObservedTarget gr8_observed_window_take (const Gr8ObservedWindow *);

static gboolean port_callback (gpointer data) {
  MetaDisplay *display = data;
  focus_mouse_mode (display, display->native.pointer_window, META_CURRENT_TIME);
  gr8_sticky_mouse_focus_finish_idle (&display->sticky);
  return G_SOURCE_REMOVE;
}

static void schedule (MetaDisplay *display) {
  if (display->reference) {
    display->native.mouse_focus.sticky_focus = display;
    invalidate_sticky_mouse_focus (display);
    return;
  }
  Gr8ObservedWindow *observer = gr8_sticky_mouse_focus_target (&display->sticky);
  gr8_observed_window_set (observer, display, 1);
  gr8_sticky_mouse_focus_queue_idle (&display->sticky, port_callback, display);
  gr8_observed_window_take (observer);
}

static void cancel (MetaDisplay *display) {
  if (display->reference)
    g_clear_handle_id (&display->native.mouse_focus.idle_handle_id, mtk_source_remove);
  else
    gr8_sticky_mouse_focus_cancel_idle (&display->sticky);
}

static void focus_mouse_mode (MetaDisplay *display, gpointer window, guint timestamp) {
  g_assert_null (window);
  g_assert_cmpuint (timestamp, ==, META_CURRENT_TIME);
  display->callbacks++;
  if (display->callbacks == 1) {
    /* A focus operation cancels its own idle before a synchronous effect
     * causes a new sticky unstick and queues a replacement. */
    cancel (display);
    schedule (display);
  }
}

guint run_sticky_fixture (gboolean reference, guint scenario) {
  MetaDisplay display = { 0 };
  display.reference = reference;
  display.context = g_main_context_new ();
  g_main_context_push_thread_default (display.context);
  if (!reference)
    gr8_sticky_mouse_focus_init (&display.sticky);

  schedule (&display);
  if (scenario == 1) {
    /* Pinned close has no sticky idle cancellation. Keep this synthetic
     * display live so the difference is a stale effect, not a UAF. */
    if (!reference) {
      gr8_sticky_mouse_focus_shutdown (&display.sticky);
      schedule (&display);
    }
  } else if (scenario == 2) {
    g_assert_false (reference);
    g_autoptr (GMainContext) nested = g_main_context_new ();
    g_main_context_push_thread_default (nested);
    cancel (&display);
    g_main_context_pop_thread_default (nested);
  } else {
    g_assert_true (g_main_context_iteration (display.context, FALSE));
    g_assert_cmpuint (display.callbacks, ==, 1);
    cancel (&display);
  }
  while (g_main_context_iteration (display.context, FALSE))
    ;

  if (!reference)
    gr8_sticky_mouse_focus_finalize (&display.sticky);
  g_main_context_pop_thread_default (display.context);
  g_main_context_unref (display.context);
  return display.callbacks;
}
"#;

// SAFETY: Linux dynamic loader functions.
unsafe extern "C" {
    fn dlopen(name: *const std::ffi::c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const std::ffi::c_char) -> *mut c_void;
    fn dlclose(handle: *mut c_void) -> c_int;
}

fn main() {
    let source = Command::new("git")
        .args(["show", REFERENCE])
        .output()
        .expect("read archived display.c");
    assert!(source.status.success());
    let archived = String::from_utf8(source.stdout).expect("archived source UTF-8");
    const BEGIN: &str = "static void\ninvalidate_mouse_focus_cb (";
    let (_, tail) = archived.split_once(BEGIN).expect("sticky idle callback");
    let (callbacks, _) = tail
        .split_once("\nstatic void\non_mouse_focus_sticky_focus_unmanaged (")
        .expect("sticky idle callbacks end");
    let directory = Path::new("build/sticky-focus-parity");
    fs::create_dir_all(directory).expect("create fixture directory");
    let fixture = directory.join("fixture.c");
    let library_path = directory.join("fixture.so");
    fs::write(&fixture, format!("{HEADER}{BEGIN}{callbacks}{DRIVER}")).expect("write fixture");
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
            .expect("compile sticky fixture")
            .success()
    );

    let path = CString::new(library_path.as_os_str().as_encoded_bytes()).expect("fixture path");
    // SAFETY: The produced fixture is retained until all calls complete.
    let library = unsafe { dlopen(path.as_ptr(), 2) };
    assert!(!library.is_null());
    // SAFETY: Look up a NUL-terminated symbol in the loaded fixture.
    let symbol = unsafe { dlsym(library, c"run_sticky_fixture".as_ptr()) };
    assert!(!symbol.is_null());
    // SAFETY: The fixture defines this exact function signature.
    let run = unsafe {
        std::mem::transmute::<*mut c_void, unsafe extern "C" fn(c_int, c_uint) -> c_uint>(symbol)
    };
    // SAFETY: Each run synchronously owns its separate GLib main context.
    unsafe {
        assert_eq!(
            run(1, 0),
            2,
            "pinned callback loses the replacement identity"
        );
        assert_eq!(
            run(0, 0),
            1,
            "the current replacement must remain cancellable"
        );
        assert_eq!(run(1, 1), 2, "pinned close leaves the idle pending");
        assert_eq!(run(0, 1), 0, "retired owner cannot publish focus");
        assert_eq!(
            run(0, 2),
            0,
            "cancel removes the source from its own context"
        );
        assert_eq!(dlclose(library), 0);
    }
    println!("Verified real GLib sticky-focus idle replacement and retirement");
}
