// SPDX-License-Identifier: GPL-2.0-or-later

//! Compare the archived compositor's deferred associations with the Rust owner.

use std::ffi::{CString, c_char, c_int, c_void};
use std::{fs, path::Path, process::Command};

const PIN: &str = "9134e3a5869ce232bf95b77519005865747ba603";
const SOURCE: &str = "src/wayland/meta-wayland.c";
const STEPS: usize = 96;
type Replay = unsafe extern "C" fn(c_int, *const u8, usize, *mut u32);

// SAFETY: Linux dynamic loader signatures.
unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlclose(handle: *mut c_void) -> c_int;
}

fn function<'a>(source: &'a str, name: &str) -> &'a str {
    let body = source.find(&format!("\n{name} (")).expect("function name");
    let start = source[..body].rfind('\n').expect("return type");
    let end = body + source[body..].find("\n}\n").expect("function end") + 3;
    &source[start..end]
}

fn fixture() -> CString {
    let original = Command::new("git")
        .args(["show", &format!("{PIN}:{SOURCE}")])
        .output()
        .expect("read archived compositor");
    assert!(original.status.success());
    let original = String::from_utf8(original.stdout).expect("archived source UTF-8");
    let current = fs::read_to_string(format!("mutter/{SOURCE}")).expect("current compositor");
    let interfaces = [
        "meta_wayland_compositor_schedule_surface_association",
        "meta_wayland_compositor_notify_surface_id",
    ];
    let mut capsule = HEADER.to_owned();
    capsule.push_str("\n#define scheduled_surface_associations archived_associations\n");
    for name in [
        "meta_wayland_compositor_remove_surface_association",
        "on_scheduled_association_unmanaged",
    ] {
        capsule.push_str(function(&original, name));
    }
    for name in interfaces {
        capsule.push_str(&function(&original, name).replace(name, &format!("legacy_{name}")));
    }
    capsule.push_str("\n#undef scheduled_surface_associations\n");
    let declarations = current
        .split_once("#pragma GCC visibility push(hidden)\nGr8XWaylandAssociations")
        .expect("Rust association declarations")
        .1
        .split_once("#pragma GCC visibility pop")
        .expect("end of Rust association declarations")
        .0;
    capsule.push_str("\nGr8XWaylandAssociations");
    capsule.push_str(declarations);
    for name in interfaces {
        capsule.push_str(function(&current, name));
    }
    capsule.push_str(DRIVER);

    let dir = Path::new("build/xwayland-associations-parity");
    fs::create_dir_all(dir).expect("fixture directory");
    let source = dir.join("fixture.c");
    let library = dir.join("fixture.so");
    fs::write(&source, capsule).expect("write fixture");
    let flags = Command::new("pkg-config")
        .args(["--cflags", "--libs", "gobject-2.0"])
        .output()
        .expect("query GObject flags");
    assert!(flags.status.success());
    let archive = std::env::var_os("GR8_WORKAREA_ARCHIVE")
        .unwrap_or_else(|| "build/mutter/src/libgr8-workarea.a".into());
    assert!(
        Command::new(std::env::var_os("CC").unwrap_or_else(|| "cc".into()))
            .args([
                "-std=c17",
                "-Wall",
                "-Wextra",
                "-Werror",
                "-Wno-unused-parameter",
                "-fPIC",
                "-shared",
                "-Wl,--exclude-libs,ALL,--gc-sections,-z,defs",
            ])
            .arg(source)
            .arg(archive)
            .args(
                std::str::from_utf8(&flags.stdout)
                    .unwrap()
                    .split_whitespace()
            )
            .args(["-lm", "-o"])
            .arg(&library)
            .status()
            .expect("compile association comparison fixture")
            .success()
    );
    CString::new(library.as_os_str().as_encoded_bytes()).expect("fixture pathname")
}

fn main() {
    let path = fixture();
    // SAFETY: The produced library remains loaded while calling its exports.
    let library = unsafe { dlopen(path.as_ptr(), 2) };
    assert!(!library.is_null());
    // SAFETY: Both exported symbol names are NUL-terminated.
    let (replay, verify_lifetime) = unsafe {
        (
            dlsym(library, c"replay".as_ptr()),
            dlsym(library, c"verify_lifetime".as_ptr()),
        )
    };
    assert!(!replay.is_null() && !verify_lifetime.is_null());
    // SAFETY: The fixture defines both exports with these exact signatures.
    let (replay, verify_lifetime): (Replay, unsafe extern "C" fn()) = unsafe {
        (
            std::mem::transmute(replay),
            std::mem::transmute(verify_lifetime),
        )
    };
    let mut seed = 0xc502_ddd1u32;
    for case in 0..512 {
        let mut steps = [0u8; STEPS];
        for step in &mut steps {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            *step = (seed >> 24) as u8;
        }
        let mut expected = [0; STEPS];
        let mut actual = [0; STEPS];
        // SAFETY: The fixture writes one trace record per supplied step.
        unsafe {
            replay(0, steps.as_ptr(), steps.len(), expected.as_mut_ptr());
            replay(1, steps.as_ptr(), steps.len(), actual.as_mut_ptr());
        }
        assert_eq!(expected, actual, "case {case}");
    }
    // SAFETY: The modeled effects are contained in the native fixture.
    unsafe { verify_lifetime() };
    // SAFETY: Neither entry point is used after closing the library.
    assert_eq!(unsafe { dlclose(library) }, 0);
    println!("512 XWayland association traces matched Mutter 51.1; lifetime cases passed");
}

const HEADER: &str = r#"
#include <glib-object.h>
#include <stdint.h>

#define HAVE_XWAYLAND 1
typedef struct _Gr8XWaylandAssociations Gr8XWaylandAssociations;
typedef struct {
  GHashTable *archived_associations;
  Gr8XWaylandAssociations *scheduled_surface_associations;
} MetaWaylandCompositor;
typedef MetaWaylandCompositor MetaDisplay;
typedef MetaWaylandCompositor MetaContext;
typedef GObject MetaWindow;
typedef struct {
  MetaWaylandCompositor *compositor;
  MetaWindow *successor;
  int id;
  unsigned int seen;
} MetaWaylandSurface;
typedef struct { GObject parent; } TestWindow;
typedef struct { GObjectClass parent; } TestWindowClass;

G_DEFINE_TYPE (TestWindow, test_window, G_TYPE_OBJECT)
static guint unmanaged_signal;
static void test_window_class_init (TestWindowClass *klass) {
  unmanaged_signal = g_signal_new ("unmanaged", G_TYPE_FROM_CLASS (klass),
                                  G_SIGNAL_RUN_LAST, 0, NULL, NULL, NULL, G_TYPE_NONE, 0);
}
static void test_window_init (TestWindow *window) {}

static MetaDisplay *meta_window_get_display (MetaWindow *window) {
  return g_object_get_data (window, "display");
}
static MetaContext *meta_display_get_context (MetaDisplay *display) { return display; }
static MetaWaylandCompositor *meta_context_get_wayland_compositor (MetaContext *context) {
  return context;
}
static void on_scheduled_association_unmanaged (MetaWindow *window, gpointer data);
void meta_wayland_compositor_schedule_surface_association (MetaWaylandCompositor *compositor,
                                                            int id, MetaWindow *window);
void meta_wayland_compositor_notify_surface_id (MetaWaylandCompositor *compositor,
                                                 int id, MetaWaylandSurface *surface);

static void meta_xwayland_associate_window_with_surface (MetaWindow *window, MetaWaylandSurface *surface) {
  g_assert_cmpuint (surface->seen, ==, 0);
  surface->seen = GPOINTER_TO_UINT (g_object_get_data (window, "slot"));
  if (surface->successor) {
    MetaWindow *next = g_steal_pointer (&surface->successor);
    meta_wayland_compositor_notify_surface_id (surface->compositor, surface->id, surface);
    meta_wayland_compositor_schedule_surface_association (surface->compositor, surface->id, next);
  }
}
"#;

const DRIVER: &str = r#"
static MetaWindow *new_window (MetaWaylandCompositor *compositor, unsigned int slot) {
  MetaWindow *window = g_object_new (test_window_get_type (), NULL);
  g_object_set_data (window, "slot", GUINT_TO_POINTER (slot));
  g_object_set_data (window, "display", compositor);
  return window;
}

static gboolean watching (MetaWindow *window) {
  return g_signal_has_handler_pending (window, unmanaged_signal, 0, FALSE);
}

void replay (int port, const uint8_t *steps, size_t count, uint32_t *trace) {
  const int ids[] = {0, 1, 21, -1, G_MININT, G_MAXINT, 54, 72};
  unsigned int pending[G_N_ELEMENTS (ids)] = {0};
  MetaWaylandCompositor compositor = {0};
  MetaWindow *windows[4];
  if (port)
    compositor.scheduled_surface_associations = gr8_xwayland_associations_new ();
  else
    compositor.archived_associations = g_hash_table_new (NULL, NULL);
  void (*schedule) (MetaWaylandCompositor *, int, MetaWindow *) = port ?
    meta_wayland_compositor_schedule_surface_association :
    legacy_meta_wayland_compositor_schedule_surface_association;
  void (*notify) (MetaWaylandCompositor *, int, MetaWaylandSurface *) = port ?
    meta_wayland_compositor_notify_surface_id :
    legacy_meta_wayland_compositor_notify_surface_id;

  for (unsigned int i = 0; i < G_N_ELEMENTS (windows); i++)
    windows[i] = new_window (&compositor, i + 1);
  for (size_t step = 0; step < count; step++) {
    unsigned int key = steps[step] & 7;
    unsigned int slot = (steps[step] >> 3) & 3;
    MetaWaylandSurface surface = { .compositor = &compositor, .id = ids[key] };
    switch (steps[step] >> 6) {
    case 0:
    case 1:
      if (!pending[key]) {
        schedule (&compositor, ids[key], windows[slot]);
        pending[key] = slot + 1;
      }
      break;
    case 2:
      notify (&compositor, ids[key], &surface);
      g_assert_cmpuint (surface.seen, ==, pending[key]);
      pending[key] = 0;
      break;
    case 3:
      g_signal_emit (windows[slot], unmanaged_signal, 0);
      for (unsigned int i = 0; i < G_N_ELEMENTS (ids); i++)
        if (pending[i] == slot + 1)
          pending[i] = 0;
      g_assert_false (watching (windows[slot]));
      g_object_unref (windows[slot]);
      windows[slot] = new_window (&compositor, slot + 1);
      break;
    }
    trace[step] = surface.seen;
    for (unsigned int i = 0; i < G_N_ELEMENTS (windows); i++)
      trace[step] |= (uint32_t) watching (windows[i]) << (8 + i);
  }
  for (unsigned int i = 0; i < G_N_ELEMENTS (windows); i++)
    g_signal_emit (windows[i], unmanaged_signal, 0);
  if (port)
    gr8_xwayland_associations_free (compositor.scheduled_surface_associations);
  else
    g_hash_table_destroy (compositor.archived_associations);
  for (unsigned int i = 0; i < G_N_ELEMENTS (windows); i++)
    g_object_unref (windows[i]);
}

void verify_lifetime (void) {
  MetaWaylandCompositor compositor = { .scheduled_surface_associations = gr8_xwayland_associations_new () };
  MetaWindow *first = new_window (&compositor, 1);
  MetaWindow *second = new_window (&compositor, 2);
  MetaWaylandSurface surface = { .compositor = &compositor, .id = 17 };

  meta_wayland_compositor_schedule_surface_association (&compositor, 17, first);
  meta_wayland_compositor_schedule_surface_association (&compositor, 17, second);
  g_assert_false (watching (first));
  g_signal_emit (first, unmanaged_signal, 0);
  meta_wayland_compositor_notify_surface_id (&compositor, 17, &surface);
  g_assert_cmpuint (surface.seen, ==, 2);
  g_clear_object (&first);
  first = new_window (&compositor, 1);

  meta_wayland_compositor_schedule_surface_association (&compositor, 17, first);
  surface.seen = 0;
  surface.successor = second;
  meta_wayland_compositor_notify_surface_id (&compositor, 17, &surface);
  g_assert_cmpuint (surface.seen, ==, 1);
  surface.seen = 0;
  meta_wayland_compositor_notify_surface_id (&compositor, 17, &surface);
  g_assert_cmpuint (surface.seen, ==, 2);

  meta_wayland_compositor_schedule_surface_association (&compositor, 17, first);
  g_clear_object (&first);
  surface.seen = 0;
  meta_wayland_compositor_notify_surface_id (&compositor, 17, &surface);
  g_assert_cmpuint (surface.seen, ==, 0);

  meta_wayland_compositor_schedule_surface_association (&compositor, 17, second);
  g_clear_pointer (&compositor.scheduled_surface_associations, gr8_xwayland_associations_free);
  g_assert_false (watching (second));
  g_object_unref (second);
}
"#;
