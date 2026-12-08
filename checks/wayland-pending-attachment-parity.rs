// SPDX-License-Identifier: GPL-2.0-or-later

//! Compare pending attachment requests and reference lifetimes with Mutter 51.1.

use std::ffi::{CString, c_char, c_int, c_void};
use std::{fs, path::Path, process::Command};

const PIN: &str = "9134e3a5869ce232bf95b77519005865747ba603";
const SURFACE: &str = "src/wayland/meta-wayland-surface.c";

#[derive(Clone, Copy, Debug)]
#[repr(C)]
struct Step {
    action: u32,
    argument: u32,
    dx: i32,
    dy: i32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
struct Trace {
    state: [[i32; 4]; 2],
    texture_taken: u32,
    errors: u32,
    observed_resources: u32,
    effects: u64,
}

const LEGACY_ATTACH: u32 = 0;
const MODERN_ATTACH: u32 = 1;
const OFFSET: u32 = 2;
const DESTROY_RESOURCE: u32 = 3;
const COMMIT: u32 = 4;
const MERGE: u32 = 5;
const RESET_PENDING: u32 = 6;
const TAKE_TEXTURE: u32 = 7;
const RESET_QUEUED: u32 = 8;

type Replay = unsafe extern "C" fn(*const Step, usize, *mut Trace);

// SAFETY: Linux dynamic loader signatures.
unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlclose(handle: *mut c_void) -> c_int;
}

fn function<'a>(source: &'a str, name: &str) -> &'a str {
    let position = source.find(&format!("\n{name} (")).expect(name);
    let end = position + source[position..].find("\n}\n").expect(name) + 3;
    &source[position..end]
}

fn between<'a>(source: &'a str, begin: &str, end: &str) -> &'a str {
    source
        .split_once(begin)
        .expect(begin)
        .1
        .split_once(end)
        .expect(end)
        .0
}

fn line_starting<'a>(source: &'a str, prefix: &str) -> &'a str {
    source
        .lines()
        .find(|line| line.trim_start().starts_with(prefix))
        .expect(prefix)
}

fn fixture(source: &str, port: bool) -> CString {
    let mut capsule = HEADER.to_owned();

    if port {
        let header = fs::read_to_string("mutter/src/wayland/meta-wayland-surface-private.h")
            .expect("read attachment declarations");
        capsule.push_str("void gr8_pending_attachment_reset (");
        capsule.push_str(between(
            &header,
            "void gr8_pending_attachment_reset (",
            "#pragma GCC visibility pop",
        ));
    } else {
        capsule.push_str("\nstatic void");
        capsule.push_str(function(source, "pending_buffer_resource_destroyed"));
    }

    for name in ["wl_surface_attach", "wl_surface_offset"] {
        capsule.push_str("\nstatic void");
        capsule.push_str(function(source, name));
    }

    let default = function(source, "meta_wayland_surface_state_set_default");
    let clear = function(source, "meta_wayland_surface_state_clear");
    let merge = function(source, "meta_wayland_surface_state_merge_into");
    let commit = function(source, "meta_wayland_surface_commit");
    let apply = function(source, "meta_wayland_surface_apply_state");
    let (default_end, merge_end, unobserve, set_texture, clear_texture, clear_buffer) = if port {
        (
            "  gr8_pending_buffer_mapping_reset",
            "meta_wayland_buffer_dec_use_count);",
            line_starting(commit, "gr8_pending_attachment_unobserve"),
            between(commit, "      gr8_pending_attachment_set_texture (", ");"),
            line_starting(clear, "gr8_pending_attachment_set_texture"),
            line_starting(clear, "gr8_pending_attachment_clear_buffer"),
        )
    } else {
        (
            "  state->scale",
            "  to->dy += from->dy;",
            "g_clear_signal_handler (&pending->buffer_destroy_handler_id, buffer);",
            between(commit, "      pending->texture = g_object_ref (", ");"),
            line_starting(clear, "g_clear_object (&state->texture"),
            between(
                clear,
                "  g_clear_signal_handler (&state->buffer_destroy_handler_id, state->buffer);",
                "\n\n",
            ),
        )
    };
    let take_texture = between(apply, "surface->applied_state.texture =", ";");
    let default_body = between(default, "\n{\n", default_end);
    let merge_body = between(merge, "\n{\n", merge_end);
    let clear_buffer = if port {
        clear_buffer.to_owned()
    } else {
        format!(
            "g_clear_signal_handler (&state->buffer_destroy_handler_id, state->buffer);{clear_buffer}"
        )
    };
    let texture_value = set_texture.replace("surface->committed_state.texture", "texture");
    let commit_texture = if port {
        format!("gr8_pending_attachment_set_texture ({texture_value});")
    } else {
        format!("pending->texture = g_object_ref ({texture_value});")
    };
    capsule.push_str(&format!(
        "\nstatic void reset (MetaWaylandSurfaceState *state) {{\n\
         {clear_texture}\n{clear_buffer}\n{default_body}}}\n\
         static void merge (MetaWaylandSurfaceState *from, MetaWaylandSurfaceState *to) {{\n\
         {merge_body}{merge_end}\n}}\n\
         static void commit (MetaWaylandSurfaceState *pending, MetaMultiTexture *texture) {{\n\
         MetaWaylandBuffer *buffer = state_buffer (pending);\n\
         if (!buffer) return;\n{unobserve}\n{commit_texture}\n  buffer->uses++;\n}}\n\
         static MetaMultiTexture *take_texture (MetaWaylandSurfaceState *state) {{\n\
         return {take_texture};\n}}\n"
    ));
    capsule.push_str(DRIVER);

    let dir = Path::new("build/wayland-pending-attachment-parity");
    fs::create_dir_all(dir).expect("fixture directory");
    let name = if port { "gr8" } else { "mutter" };
    let source_path = dir.join(format!("{name}.c"));
    let library_path = dir.join(format!("{name}.so"));
    fs::write(&source_path, capsule).expect("write fixture");
    let flags = Command::new("pkg-config")
        .args(["--cflags", "--libs", "gobject-2.0"])
        .output()
        .expect("GLib flags");
    assert!(flags.status.success());
    let mut compiler = Command::new(std::env::var_os("CC").unwrap_or_else(|| "cc".into()));
    compiler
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
        .arg(&source_path);
    if port {
        compiler.arg("-DPORT").arg(
            std::env::var_os("GR8_WORKAREA_ARCHIVE")
                .unwrap_or_else(|| "build/mutter/src/libgr8-workarea.a".into()),
        );
    }
    assert!(
        compiler
            .args(
                std::str::from_utf8(&flags.stdout)
                    .unwrap()
                    .split_whitespace()
            )
            .args(["-lm", "-o"])
            .arg(&library_path)
            .status()
            .expect("compile attachment fixture")
            .success()
    );
    CString::new(library_path.as_os_str().as_encoded_bytes()).expect("fixture path")
}

struct Fixture {
    library: *mut c_void,
    replay: Replay,
}

impl Fixture {
    fn load(path: &CString) -> Self {
        // SAFETY: The path is terminated and the fixture remains loaded until drop.
        let library = unsafe { dlopen(path.as_ptr(), 2) };
        assert!(!library.is_null());
        // SAFETY: Lookup uses a terminated name and the live library.
        let function = unsafe { dlsym(library, c"replay".as_ptr()) };
        assert!(!function.is_null());
        // SAFETY: The fixture defines replay with this exact signature.
        let replay = unsafe { std::mem::transmute::<*mut c_void, Replay>(function) };
        Self { library, replay }
    }

    fn trace(&self, steps: &[Step]) -> Vec<Trace> {
        let mut trace = vec![Trace::default(); steps.len()];
        // SAFETY: The fixture receives equally sized, live input and output buffers.
        unsafe { (self.replay)(steps.as_ptr(), steps.len(), trace.as_mut_ptr()) };
        trace
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        // SAFETY: This fixture owns one handle. No further callbacks run.
        assert_eq!(unsafe { dlclose(self.library) }, 0);
    }
}

fn cases(seed: u32) -> Vec<Step> {
    let dx = i32::try_from(seed % 23).unwrap() - 11;
    let dy = i32::try_from((seed >> 8) % 29).unwrap() - 14;
    let mut steps = Vec::new();
    let mut push = |action, argument, dx, dy| {
        steps.push(Step {
            action,
            argument,
            dx,
            dy,
        });
    };

    push(LEGACY_ATTACH, 4, dy, dx);
    if seed & 4 != 0 {
        push(RESET_PENDING, 0, 0, 0);
    }
    push(LEGACY_ATTACH, 1, dx, dy);
    push(DESTROY_RESOURCE, 4, 0, 0);
    push(MODERN_ATTACH, 1, 0, 0);
    push(DESTROY_RESOURCE, 1, 0, 0);
    push(COMMIT, 0, 0, 0);
    push(MERGE, 0, 0, 0);
    push(RESET_PENDING, 0, 0, 0);

    push(OFFSET, 0, dy, dx);
    push(MODERN_ATTACH, 2, 0, 0);
    if seed & 1 == 0 {
        // Invalid modern offset disconnects the previous observer before
        // reporting the error. A subsequent resource destroy leaves its ref.
        push(MODERN_ATTACH, 3, 1, 0);
        push(DESTROY_RESOURCE, 2, 0, 0);
    }
    push(COMMIT, 0, 0, 0);
    if seed & 1 != 0 {
        push(DESTROY_RESOURCE, 2, 0, 0);
    }
    push(MERGE, 0, 0, 0);
    push(RESET_PENDING, 0, 0, 0);

    push(OFFSET, 0, -dx, -dy);
    push(MERGE, 0, 0, 0);
    push(RESET_PENDING, 0, 0, 0);

    push(MODERN_ATTACH, 3, 0, 0);
    if seed & 2 != 0 {
        // Replacing an uncommitted attachment drops only its strong ref.
        push(MODERN_ATTACH, 0, 0, 0);
        push(DESTROY_RESOURCE, 3, 0, 0);
    }
    push(COMMIT, 0, 0, 0);
    push(MERGE, 0, 0, 0);
    push(RESET_PENDING, 0, 0, 0);
    push(TAKE_TEXTURE, 0, 0, 0);
    push(RESET_QUEUED, 0, 0, 0);
    if seed & 2 == 0 {
        push(DESTROY_RESOURCE, 3, 0, 0);
    }
    steps
}

fn main() {
    let archived = Command::new("git")
        .args(["show", &format!("{PIN}:{SURFACE}")])
        .output()
        .expect("read archived Mutter");
    assert!(archived.status.success());
    let original = Fixture::load(&fixture(
        std::str::from_utf8(&archived.stdout).unwrap(),
        false,
    ));
    let port = Fixture::load(&fixture(
        &fs::read_to_string(format!("mutter/{SURFACE}")).unwrap(),
        true,
    ));
    let mut seed = 0x7142_17e9_u32;
    for _ in 0..256 {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let steps = cases(seed);
        let a = original.trace(&steps);
        let b = port.trace(&steps);
        for (index, (a, b)) in a.iter().zip(&b).enumerate() {
            assert_eq!(a, b, "seed {seed:#x}, step {index}: {:?}", steps[index]);
        }
    }
    println!("pending attachment parity: 256 deterministic sequences");
}

const HEADER: &str = r#"
#include <glib-object.h>
#include <stdint.h>

typedef struct _MetaWaylandBuffer {
  GObject parent;
  unsigned id;
  unsigned uses;
  uint64_t *effects;
} MetaWaylandBuffer;
typedef MetaWaylandBuffer MetaMultiTexture;

static void probe_buffer_class_init (gpointer klass, gpointer data) {
  g_signal_new ("resource-destroyed", G_TYPE_FROM_CLASS (klass),
                G_SIGNAL_RUN_LAST, 0, NULL, NULL, NULL, G_TYPE_NONE, 0);
}

static GType probe_buffer_type (void) {
  static GType type;
  if (!type)
    type = g_type_register_static_simple (
      G_TYPE_OBJECT,
#ifdef PORT
      "Gr8AttachmentProbe",
#else
      "MutterAttachmentProbe",
#endif
      sizeof (GObjectClass), probe_buffer_class_init, sizeof (MetaWaylandBuffer), NULL, 0);
  return type;
}

static void meta_wayland_buffer_dec_use_count (MetaWaylandBuffer *buffer) {
  g_assert_cmpuint (buffer->uses, >, 0);
  buffer->uses--;
  *buffer->effects = *buffer->effects * 33 + buffer->id;
}

typedef struct { uintptr_t storage[6]; } Gr8PendingAttachment;
typedef struct { int32_t dx, dy; } Gr8PendingAttachmentOffset;
typedef struct {
#ifdef PORT
  Gr8PendingAttachment attachment;
#else
  gboolean newly_attached;
  MetaWaylandBuffer *buffer;
  MetaMultiTexture *texture;
  gulong buffer_destroy_handler_id;
  int32_t dx, dy;
#endif
} MetaWaylandSurfaceState;
typedef struct { unsigned errors; } MetaWaylandCompositor;
typedef struct {
  MetaWaylandSurfaceState *pending_state;
  MetaWaylandCompositor *compositor;
} MetaWaylandSurface;
struct wl_client;
struct wl_resource { void *data; unsigned version; };

#define WL_SURFACE_OFFSET_SINCE_VERSION 5u
#define WL_SURFACE_ERROR_INVALID_OFFSET 3u
static void *wl_resource_get_user_data (struct wl_resource *resource) {
  return resource->data;
}
static unsigned wl_resource_get_version (struct wl_resource *resource) {
  return resource->version;
}
static void wl_resource_post_error (struct wl_resource *resource, unsigned code,
                                    const char *message) {
  MetaWaylandSurface *surface = resource->data;
  g_assert_cmpuint (code, ==, WL_SURFACE_ERROR_INVALID_OFFSET);
  surface->compositor->errors++;
}
static MetaWaylandBuffer *meta_wayland_buffer_from_resource (MetaWaylandCompositor *compositor,
                                                            struct wl_resource *resource) {
  return resource->data;
}

static MetaWaylandBuffer *state_buffer (MetaWaylandSurfaceState *state);
"#;

const DRIVER: &str = r#"
typedef struct { uint32_t action, argument; int32_t dx, dy; } Step;
typedef struct {
  int32_t state[2][4];
  uint32_t texture_taken, errors, observed_resources;
  uint64_t effects;
} Trace;

static MetaWaylandBuffer *state_buffer (MetaWaylandSurfaceState *state) {
#ifdef PORT
  return gr8_pending_attachment_buffer (&state->attachment);
#else
  return state->buffer;
#endif
}

static void snapshot (MetaWaylandSurfaceState *state, int32_t *record) {
  MetaWaylandBuffer *buffer = state_buffer (state);
#ifdef PORT
  Gr8PendingAttachmentOffset offset = gr8_pending_attachment_offset (&state->attachment);
  record[0] = gr8_pending_attachment_attached (&state->attachment);
  record[1] = offset.dx;
  record[2] = offset.dy;
#else
  record[0] = state->newly_attached;
  record[1] = state->dx;
  record[2] = state->dy;
#endif
  record[3] = buffer ? buffer->id : 0;
}

typedef struct { uint64_t *effects; unsigned id; } Watch;

static void finalized (void *data, GObject *object) {
  Watch *watch = data;
  *watch->effects = *watch->effects * 33 + watch->id + 8;
}

static MetaWaylandBuffer *new_object (unsigned id, uint64_t *effects, Watch *watches) {
  MetaWaylandBuffer *buffer = g_object_new (probe_buffer_type (), NULL);
  buffer->id = id;
  buffer->effects = effects;
  watches[id] = (Watch) { effects, id };
  g_object_weak_ref (G_OBJECT (buffer), finalized, &watches[id]);
  return buffer;
}

void replay (const Step *steps, size_t count, Trace *trace) {
  MetaWaylandSurfaceState states[2] = { 0 };
  MetaWaylandCompositor compositor = { 0 };
  MetaWaylandSurface surface = { &states[0], &compositor };
  struct wl_resource surface_resource = { &surface, 6 };
  uint64_t effects = 0;
  Watch watches[9] = { 0 };
  struct wl_resource buffer_resources[] = {
    { NULL, 0 },
    { new_object (1, &effects, watches), 0 },
    { new_object (2, &effects, watches), 0 },
    { new_object (3, &effects, watches), 0 },
    { new_object (4, &effects, watches), 0 },
  };
  const guint signal = g_signal_lookup ("resource-destroyed", probe_buffer_type ());
  reset (&states[0]);
  reset (&states[1]);

  for (size_t i = 0; i < count; i++) {
    const Step step = steps[i];
    Trace *event = &trace[i];
    switch (step.action) {
      case 0:
      case 1:
        surface_resource.version = step.action == 0 ? 4 : 6;
        wl_surface_attach (NULL, &surface_resource,
                           step.argument ? &buffer_resources[step.argument] : NULL,
                           step.dx, step.dy);
        break;
      case 2:
        wl_surface_offset (NULL, &surface_resource, step.dx, step.dy);
        break;
      case 3: {
        struct wl_resource *resource = &buffer_resources[step.argument];
        g_signal_emit_by_name (resource->data, "resource-destroyed");
        g_clear_object (&resource->data);
        break;
      }
      case 4: {
        MetaWaylandBuffer *buffer = state_buffer (&states[0]);
        MetaMultiTexture *texture = buffer ? new_object (buffer->id + 4, &effects, watches) : NULL;
        commit (&states[0], texture);
        g_clear_object (&texture);
        break;
      }
      case 5:
        merge (&states[0], &states[1]);
        break;
      case 6:
        reset (&states[0]);
        break;
      case 7: {
        MetaMultiTexture *texture = take_texture (&states[1]);
        event->texture_taken = texture ? texture->id : 0;
        g_clear_object (&texture);
        break;
      }
      case 8: {
        MetaWaylandBuffer *buffer = state_buffer (&states[1]);
        if (buffer)
          meta_wayland_buffer_dec_use_count (buffer);
        reset (&states[1]);
        break;
      }
      default:
        g_assert_not_reached ();
    }
    snapshot (&states[0], event->state[0]);
    snapshot (&states[1], event->state[1]);
    event->errors = compositor.errors;
    for (unsigned j = 1; j < G_N_ELEMENTS (buffer_resources); j++) {
      if (buffer_resources[j].data &&
          g_signal_has_handler_pending (buffer_resources[j].data, signal, 0, FALSE))
        event->observed_resources |= 1u << j;
    }
    event->effects = effects;
  }
  for (unsigned i = 1; i < G_N_ELEMENTS (buffer_resources); i++)
    g_assert_null (buffer_resources[i].data);
}
"#;
