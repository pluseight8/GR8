// SPDX-License-Identifier: GPL-2.0-or-later

//! Compare a close-dialog lifecycle with the exact archived Mutter functions.

#[path = "../mutter/src/core/window-close-dialog.rs"]
mod owner;

use std::{
    cell::{Cell, RefCell},
    ffi::{CString, c_char, c_int, c_void},
    fs, mem,
    path::Path,
    process::Command,
    ptr,
};

type Object = *mut c_void;

// SAFETY: Linux loader, GLib and GObject APIs and the private Rust owner ABI.
#[link(name = "dl")]
#[link(name = "gobject-2.0")]
#[link(name = "glib-2.0")]
unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> Object;
    fn dlsym(handle: Object, name: *const c_char) -> Object;
    fn dlclose(handle: Object) -> c_int;
    fn g_object_new(object_type: usize, first: *const c_char, ...) -> Object;
    fn g_object_ref(object: Object) -> Object;
    fn g_object_unref(object: Object);
    fn g_object_add_weak_pointer(object: Object, location: *mut Object);
    fn g_object_remove_weak_pointer(object: Object, location: *mut Object);
    fn g_signal_newv(
        name: *const c_char,
        object_type: usize,
        flags: u32,
        closure: Object,
        accumulator: Object,
        data: Object,
        marshal: Object,
        return_type: usize,
        n_parameters: u32,
        parameter_types: *mut usize,
    ) -> u32;
    fn g_signal_emit_by_name(object: Object, signal: *const c_char, ...);
    fn g_main_context_new() -> Object;
    fn g_main_context_push_thread_default(context: Object);
    fn g_main_context_pop_thread_default(context: Object);
    fn g_main_context_iteration(context: Object, block: c_int) -> c_int;
    fn g_main_context_find_source_by_user_data(context: Object, data: Object) -> Object;
    fn g_main_context_unref(context: Object);
    fn g_main_current_source() -> Object;
    fn g_source_is_destroyed(source: Object) -> c_int;
    fn gr8_window_close_dialog_init(state: Object, window: Object, services: &CandidateServices);
    fn gr8_window_close_dialog_show(state: Object);
    fn gr8_window_close_dialog_dismiss(state: Object);
    fn gr8_window_close_dialog_retire(state: Object, hide: c_int);
}

const G_TYPE_OBJECT: usize = 20 << 2;
const G_TYPE_NONE: usize = 1 << 2;
const G_TYPE_INT: usize = 6 << 2;

thread_local! {
    static TRACE: RefCell<Vec<&'static str>> = const { RefCell::new(Vec::new()) };
    static DIALOG: Cell<Object> = const { Cell::new(ptr::null_mut()) };
    static VISIBLE: Cell<bool> = const { Cell::new(false) };
    static NESTED: Cell<bool> = const { Cell::new(false) };
    static RETIRE_ON_SHOW: Cell<Object> = const { Cell::new(ptr::null_mut()) };
}

fn record(effect: &'static str) {
    TRACE.with_borrow_mut(|trace| trace.push(effect));
}

extern "C" fn gr8_close_dialog_create(_: Object) -> Object {
    record("create");
    // SAFETY: The base GObject type is initialized before running the fixture.
    let dialog = unsafe { g_object_new(G_TYPE_OBJECT, ptr::null()) };
    DIALOG.set(dialog);
    dialog
}

extern "C" fn gr8_close_dialog_can_focus(_: Object) -> c_int {
    1
}

extern "C" fn gr8_close_dialog_retry_interval(_: Object) -> u32 {
    1
}

extern "C" fn meta_window_kill(_: Object) {
    record("force-close");
}

extern "C" fn meta_close_dialog_show(dialog: Object) {
    VISIBLE.set(true);
    record("show");
    if NESTED.replace(false) {
        // SAFETY: This test invokes reentrant Wait only from a running retry.
        unsafe {
            assert_ne!(g_source_is_destroyed(g_main_current_source()), 0);
            g_signal_emit_by_name(dialog, c"response".as_ptr(), 0 as c_int);
        }
    }
    let owner = RETIRE_ON_SHOW.replace(ptr::null_mut());
    if !owner.is_null() {
        let mut weak_dialog = dialog;
        // SAFETY: The first show pins the dialog even if plugin code retires
        // the owner. Remove the stack slot before the dispatch returns.
        unsafe {
            g_object_add_weak_pointer(dialog, &mut weak_dialog);
            gr8_window_close_dialog_retire(owner, 1);
            assert_eq!(weak_dialog, dialog);
            g_object_remove_weak_pointer(dialog, &mut weak_dialog);
        }
    }
}

extern "C" fn meta_close_dialog_hide(_: Object) {
    VISIBLE.set(false);
    record("hide");
}

extern "C" fn meta_close_dialog_focus(_: Object) {
    record("focus");
}

extern "C" fn meta_close_dialog_is_visible(_: Object) -> c_int {
    c_int::from(VISIBLE.get())
}

#[repr(C)]
struct CandidateServices {
    create: extern "C" fn(Object) -> Object,
    can_focus: extern "C" fn(Object) -> c_int,
    retry_interval: extern "C" fn(Object) -> u32,
    kill: extern "C" fn(Object),
    show: extern "C" fn(Object),
    hide: extern "C" fn(Object),
    focus: extern "C" fn(Object),
    is_visible: extern "C" fn(Object) -> c_int,
}

static SERVICES: CandidateServices = CandidateServices {
    create: gr8_close_dialog_create,
    can_focus: gr8_close_dialog_can_focus,
    retry_interval: gr8_close_dialog_retry_interval,
    kill: meta_window_kill,
    show: meta_close_dialog_show,
    hide: meta_close_dialog_hide,
    focus: meta_close_dialog_focus,
    is_visible: meta_close_dialog_is_visible,
};

#[repr(C)]
struct Hooks {
    create: extern "C" fn(Object) -> Object,
    force_close: extern "C" fn(Object),
    show: extern "C" fn(Object),
    hide: extern "C" fn(Object),
    focus: extern "C" fn(Object),
    visible: extern "C" fn(Object) -> c_int,
}

fn archived(path: &str, from: &str, to: &str) -> String {
    let output = Command::new("git")
        .args(["show", &format!("9134e3a58:{path}")])
        .output()
        .expect("read pinned Mutter source");
    assert!(output.status.success());
    let original = String::from_utf8(output.stdout).expect("archived source encoding");
    let (_, part) = original.split_once(from).expect("original start");
    let (part, _) = part.split_once(to).expect("original end");
    format!("{from}{part}")
}

fn fixture() -> CString {
    let directory = Path::new("build/window-close-dialog-parity");
    fs::create_dir_all(directory).unwrap();
    let source = directory.join("original.c");
    let library = directory.join("original.so");
    let dialogs = archived(
        "src/core/delete.c",
        "static void\nclose_dialog_response_cb (",
        "void\nmeta_window_check_alive (",
    );
    let release = archived(
        "src/core/delete.c",
        "void\nmeta_window_free_delete_dialog (",
        "\n}\n",
    );
    let timing = archived(
        "src/core/window.c",
        "static void\nmeta_window_close_dialog_timeout (",
        "gboolean\nmeta_window_get_alive (",
    );
    fs::write(
        &source,
        format!("{HEADER}{dialogs}{release}\n}}\n{timing}{ADAPTER}"),
    )
    .unwrap();
    let pkg = Command::new("pkg-config")
        .args(["--cflags", "--libs", "gobject-2.0"])
        .output()
        .unwrap();
    assert!(pkg.status.success());
    assert!(
        Command::new(std::env::var_os("CC").unwrap_or_else(|| "cc".into()))
            .args(["-std=c17", "-shared", "-fPIC", "-Wl,-z,defs"])
            .arg(source)
            .args(std::str::from_utf8(&pkg.stdout).unwrap().split_whitespace())
            .arg("-o")
            .arg(&library)
            .status()
            .unwrap()
            .success()
    );
    CString::new(library.as_os_str().as_encoded_bytes()).unwrap()
}

const HEADER: &str = r#"
#include <glib-object.h>
typedef struct Window MetaWindow;
typedef GObject MetaCloseDialog;
typedef struct { MetaWindow *focus_window; gpointer compositor; } MetaDisplay;
struct Window { MetaDisplay *display; MetaCloseDialog *close_dialog;
                gboolean is_alive; guint close_dialog_timeout_id; };
typedef int MetaCloseDialogResponse;
enum { META_CLOSE_DIALOG_RESPONSE_FORCE_CLOSE = 1 };
static struct {
  MetaCloseDialog *(*create)(gpointer);
  void (*kill)(gpointer);
  void (*show)(MetaCloseDialog *);
  void (*hide)(MetaCloseDialog *);
  void (*focus)(MetaCloseDialog *);
  gboolean (*visible)(MetaCloseDialog *);
} hooks;
#define meta_window_kill hooks.kill
#define meta_close_dialog_show hooks.show
#define meta_close_dialog_hide hooks.hide
#define meta_close_dialog_focus hooks.focus
#define meta_close_dialog_is_visible hooks.visible
#define meta_compositor_create_close_dialog(compositor, window) hooks.create (window)
#define meta_compositor_get_current_window_drag(compositor) NULL
#define meta_prefs_get_check_alive_timeout() 1
#undef g_object_notify_by_pspec
#define g_object_notify_by_pspec(object, pspec)
#define mtk_timeout_add_once g_timeout_add_once
#define mtk_source_remove g_source_remove
#define mtk_source_set_name_by_id g_source_set_name_by_id
void meta_window_ensure_close_dialog_timeout (MetaWindow *window);
"#;

const ADAPTER: &str = r#"
MetaWindow *fixture_init (const void *setup)
{
  MetaWindow *window = g_new0 (MetaWindow, 1);
  window->display = g_new0 (MetaDisplay, 1);
  window->display->focus_window = window;
  memcpy (&hooks, setup, sizeof hooks);
  return window;
}
void fixture_retire (MetaWindow *window)
{
  g_clear_handle_id (&window->close_dialog_timeout_id, mtk_source_remove);
  meta_window_free_delete_dialog (window);
  g_free (window->display);
  g_free (window);
}
"#;

fn main() {
    let path = fixture();
    // SAFETY: Throughout both runs, the saved pointer names a pinned GObject;
    // the callbacks use the exact response signal and parallel fixture ABI.
    unsafe {
        let context = g_main_context_new();
        let window = g_object_new(G_TYPE_OBJECT, ptr::null());
        assert_ne!(
            g_signal_newv(
                c"response".as_ptr(),
                G_TYPE_OBJECT,
                2,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                G_TYPE_NONE,
                1,
                &mut { G_TYPE_INT },
            ),
            0
        );
        let library = dlopen(path.as_ptr(), 2);
        assert!(!library.is_null());
        let symbol = |name: &std::ffi::CStr| {
            let address = dlsym(library, name.as_ptr());
            assert!(!address.is_null(), "missing {name:?}");
            address
        };
        let original_init: unsafe extern "C" fn(*const Hooks) -> Object =
            mem::transmute(symbol(c"fixture_init"));
        let original_show: unsafe extern "C" fn(Object) =
            mem::transmute(symbol(c"meta_window_show_close_dialog"));
        let original_alive: unsafe extern "C" fn(Object, c_int) =
            mem::transmute(symbol(c"meta_window_set_alive"));
        let original_retire: unsafe extern "C" fn(Object) =
            mem::transmute(symbol(c"fixture_retire"));
        let hooks = Hooks {
            create: gr8_close_dialog_create,
            force_close: meta_window_kill,
            show: meta_close_dialog_show,
            hide: meta_close_dialog_hide,
            focus: meta_close_dialog_focus,
            visible: meta_close_dialog_is_visible,
        };
        let original = original_init(&hooks);
        let mut storage = [0usize; 6];
        let candidate = storage.as_mut_ptr().cast();
        gr8_window_close_dialog_init(candidate, window, &SERVICES);

        let run = |show: unsafe extern "C" fn(Object), state, original| {
            show(state);
            let dialog = DIALOG.get();
            g_signal_emit_by_name(dialog, c"response".as_ptr(), 0 as c_int);
            g_signal_emit_by_name(dialog, c"response".as_ptr(), 0 as c_int);
            // The archive uses an ID on the default context; the port owns
            // a source on a private context to exercise exact retirement.
            assert_ne!(
                g_main_context_iteration(if original { ptr::null_mut() } else { context }, 1),
                0
            );
            g_signal_emit_by_name(dialog, c"response".as_ptr(), 1 as c_int);
            g_signal_emit_by_name(dialog, c"response".as_ptr(), 0 as c_int);
            if original {
                original_alive(state, 1);
                original_retire(state);
            } else {
                gr8_window_close_dialog_dismiss(state);
                gr8_window_close_dialog_retire(state, 1);
                assert!(g_main_context_find_source_by_user_data(context, state).is_null());
            }
            TRACE.with_borrow_mut(mem::take)
        };
        let expected = run(original_show, original, true);
        g_main_context_push_thread_default(context);
        assert_eq!(
            expected,
            run(gr8_window_close_dialog_show, candidate, false)
        );
        assert_eq!(
            expected,
            [
                "create",
                "show",
                "focus",
                "show",
                "focus",
                "force-close",
                "hide"
            ]
        );

        gr8_window_close_dialog_init(candidate, window, &SERVICES);
        gr8_window_close_dialog_show(candidate);
        let retained = g_object_ref(DIALOG.get());
        g_signal_emit_by_name(retained, c"response".as_ptr(), 0 as c_int);
        NESTED.set(true);
        assert_ne!(g_main_context_iteration(context, 1), 0);
        assert!(!g_main_context_find_source_by_user_data(context, candidate).is_null());
        gr8_window_close_dialog_retire(candidate, 1);
        assert!(g_main_context_find_source_by_user_data(context, candidate).is_null());
        g_signal_emit_by_name(retained, c"response".as_ptr(), 1 as c_int);
        assert_eq!(
            TRACE.with_borrow_mut(mem::take),
            ["create", "show", "focus", "show", "focus", "hide"]
        );
        g_object_unref(retained);

        gr8_window_close_dialog_init(candidate, window, &SERVICES);
        RETIRE_ON_SHOW.set(candidate);
        gr8_window_close_dialog_show(candidate);
        assert_eq!(TRACE.with_borrow_mut(mem::take), ["create", "show", "hide"]);
        g_object_unref(window);
        g_main_context_pop_thread_default(context);
        g_main_context_unref(context);
        assert_eq!(dlclose(library), 0);
    }
    println!("Pinned dialog effects match; replacement retries and stale responses verified");
}
