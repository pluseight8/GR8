// SPDX-License-Identifier: GPL-2.0-or-later

//! Compare archived surface and role frame-callback queues with GR8.

use std::ffi::{CString, c_char, c_int, c_void};
use std::{fs, path::Path, process::Command};

const PIN: &str = "9134e3a5869ce232bf95b77519005865747ba603";
const STEPS: usize = 64;
const EVENTS: usize = 256;
type Replay = unsafe extern "C" fn(c_int, *const u8, usize, *mut u64) -> usize;

// SAFETY: Linux dynamic loader signatures.
unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlclose(handle: *mut c_void) -> c_int;
}

fn archive(file: &str) -> String {
    let source = Command::new("git")
        .args(["show", &format!("{PIN}:src/wayland/{file}")])
        .output()
        .expect("read archived Mutter");
    assert!(source.status.success());
    String::from_utf8(source.stdout).expect("UTF-8 archive")
}

fn block<'a>(source: &'a str, function: &str, begin: &str, end: &str) -> &'a str {
    let (_, body) = source
        .split_once(&format!("\n{function} ("))
        .expect("function definition");
    let body = body.split_once("\n}\n").expect("function end").0;
    let offset = body.find(begin).expect("queue operation");
    if end.is_empty() {
        &body[offset..]
    } else {
        body[offset..].split_once(end).expect("operation end").0
    }
}

fn build_fixture(code: &str, port: bool) -> CString {
    let directory = Path::new("build/wayland-frame-callbacks-parity");
    fs::create_dir_all(directory).expect("fixture directory");
    let tree = if port { "current" } else { "original" };
    let source = directory.join(format!("{tree}.c"));
    let library = directory.join(format!("{tree}.so"));
    fs::write(
        &source,
        format!(
            "#define PORT {}\n{HEADER}\n{code}\n{DRIVER}",
            u8::from(port)
        ),
    )
    .expect("write comparison fixture");
    let flags = Command::new("pkg-config")
        .args(["--cflags", "--libs", "gobject-2.0", "wayland-server"])
        .output()
        .expect("query native dependencies");
    assert!(flags.status.success());
    let flags = std::str::from_utf8(&flags.stdout).expect("UTF-8 native flags");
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
            "-Wl,-z,defs",
            "-Imutter/src/wayland",
        ])
        .arg(source);
    if port {
        compiler.arg(
            std::env::var_os("GR8_PLACEMENT_OBJECT")
                .unwrap_or_else(|| "build/mutter/src/gr8-placement.o".into()),
        );
    }
    assert!(
        compiler
            .args(flags.split_whitespace())
            .arg("-lm")
            .arg("-o")
            .arg(&library)
            .status()
            .expect("compile frame callback fixtures")
            .success()
    );
    CString::new(library.as_os_str().as_encoded_bytes()).expect("fixture pathname")
}

fn operations(actor: &str, cursor: &str, port: bool) -> String {
    [
        ("actor_assign", actor, "meta_wayland_actor_surface_assigned", "  if (wl_list_empty", "  if (gr8_wayland_frame_callbacks_take", ""),
        ("actor_queue", actor, "meta_wayland_actor_surface_queue_frame_callbacks", "  if (wl_list_empty", "  if (gr8_wayland_frame_callbacks_take", ""),
        ("actor_emit", actor, "meta_wayland_actor_surface_emit_frame_callbacks", "  while (!wl_list_empty", "  gr8_wayland_frame_callbacks_drain", ""),
        ("actor_dispose", actor, "meta_wayland_actor_surface_dispose", "  wl_list_for_each_safe", "  gr8_wayland_frame_callbacks_drain", "\n\n  G_OBJECT_CLASS"),
        ("cursor_assign", cursor, "meta_wayland_cursor_surface_assigned", "  wl_list_insert_list", "  gr8_wayland_frame_callbacks_take", ""),
        ("cursor_queue", cursor, "meta_wayland_cursor_surface_apply_state", "  if (!wl_list_empty (&pending->frame_callback_list))", "  if (gr8_wayland_frame_callbacks_take", "\n\n  if ("),
        ("cursor_emit", cursor, "on_cursor_painted", "  while (!wl_list_empty", "  gr8_wayland_frame_callbacks_drain", "\n\n  meta_wayland_presentation_time"),
        ("cursor_dispose", cursor, "meta_wayland_cursor_surface_dispose", "  wl_list_for_each_safe", "  gr8_wayland_frame_callbacks_drain", "\n\n  meta_wayland_cursor_surface_set_renderer"),
    ]
    .map(|(name, source, function, original, current, end)| {
        let body = block(source, function, if port { current } else { original }, end);
        let locals = if !port && name.ends_with("dispose") {
            "  MetaWaylandFrameCallback *cb, *next;\n"
        } else {
            ""
        };
        format!(
            "static void {name}(Ready *priv, Surface *surface, Pending *pending, uint32_t timestamp_ms) {{\n\
             {locals}  void *surface_role = surface;\n  uint32_t time = timestamp_ms;\n  (void) surface_role; (void) time;\n{body}\n}}\n"
        )
    })
    .join("\n")
}

fn surface_operations(surface: &str, port: bool) -> String {
    [
        ("pending_init", "Pending *state", "meta_wayland_surface_state_set_default", "  wl_list_init (&state->frame_callback_list);", "  gr8_wayland_frame_callbacks_init (&state->frame_callback_list);", "\n\n"),
        ("pending_dispose", "Pending *state", "meta_wayland_surface_state_clear", "  wl_list_for_each_safe (cb, next, &state->frame_callback_list", "  gr8_wayland_frame_callbacks_drain (&state->frame_callback_list", "\n\n"),
        ("pending_merge", "Pending *from, Pending *to", "meta_wayland_surface_state_merge_into", "  wl_list_insert_list (&to->frame_callback_list", "  gr8_wayland_frame_callbacks_take (&to->frame_callback_list", "\n\n"),
        ("assert_pending_empty", "Pending *state", "meta_wayland_surface_apply_state", "      g_assert (wl_list_empty (&state->frame_callback_list", "      g_assert (gr8_wayland_frame_callbacks_is_empty (&state->frame_callback_list", "\n    }"),
        ("unassigned_apply", "Surface *surface, Pending *state", "meta_wayland_surface_apply_state", "      wl_list_insert_list (surface->unassigned.pending_frame_callback_list.prev", "      gr8_wayland_frame_callbacks_take (&surface->unassigned.pending_frame_callback_list", "\n\n"),
        ("unassigned_dispose", "Surface *surface", "meta_wayland_surface_dispose", "  wl_list_for_each_safe (cb, next,\n                         &surface->unassigned.pending_frame_callback_list", "  gr8_wayland_frame_callbacks_drain (&surface->unassigned.pending_frame_callback_list", "\n\n"),
        ("unassigned_init", "Surface *surface", "meta_wayland_surface_create", "  wl_list_init (&surface->unassigned.pending_frame_callback_list);", "  gr8_wayland_frame_callbacks_init (&surface->unassigned.pending_frame_callback_list);", "\n\n"),
        ("request_callback", "Pending *pending, MetaWaylandFrameCallback *callback", "wl_surface_frame", "  wl_list_insert (pending->frame_callback_list.prev", "  gr8_wayland_frame_callbacks_push (&pending->frame_callback_list", ""),
        ("callback_unlink", "MetaWaylandFrameCallback *callback", "destroy_frame_callback", "  wl_list_remove (&callback->link);", "  gr8_wayland_frame_callbacks_remove (&callback->link);", "\n  g_free"),
    ]
    .map(|(name, args, function, original, current, end)| {
        let body = block(surface, function, if port { current } else { original }, end);
        let locals = if !port && name.ends_with("dispose") {
            "  MetaWaylandFrameCallback *cb, *next;\n"
        } else {
            ""
        };
        format!("static void {name}({args}) {{\n{locals}{body}\n}}\n")
    })
    .join("\n")
}

fn main() {
    let files = [
        "meta-wayland-actor-surface.c",
        "meta-wayland-cursor-surface.c",
        "meta-wayland-surface.c",
    ];
    let archived = files.map(archive);
    let current = files.map(|file| {
        fs::read_to_string(format!("mutter/src/wayland/{file}")).expect("read current adapter")
    });
    let fixture = |[actor, cursor, surface]: [String; 3], port| {
        let code = operations(&actor, &cursor, port) + &surface_operations(&surface, port);
        build_fixture(&code, port)
    };
    let libraries = [fixture(archived, false), fixture(current, true)];
    // SAFETY: Both libraries expose replay with this ABI. Each trace array
    // is writable throughout the call and no symbol outlives its library.
    unsafe {
        let handles = libraries.map(|path| dlopen(path.as_ptr(), 2));
        let replay = handles.map(|handle| {
            assert!(!handle.is_null());
            let symbol = dlsym(handle, c"replay".as_ptr());
            assert!(!symbol.is_null());
            std::mem::transmute::<*mut c_void, Replay>(symbol)
        });
        let compare = |steps: &[u8]| {
            let traces = replay.map(|run| {
                let mut events = [0; EVENTS];
                let len = run(0, steps.as_ptr(), steps.len(), events.as_mut_ptr());
                events[..len].to_vec()
            });
            assert_eq!(traces[0], traces[1], "steps={steps:?}");
        };
        let mut seed = 0xc27a_2f8d_u32;
        for _ in 0..512 {
            let steps = std::array::from_fn::<_, STEPS, _>(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (seed >> 24) as u8
            });
            compare(&steps);
        }
        compare(&[0, 0, 3, 0, 3, 1, 2, 4, 8, 8, 11, 8, 11, 9, 0, 3, 6]);
        compare(&[0, 0, 12, 0, 12, 0, 1, 13, 1, 2, 4, 0, 14, 0, 1, 16]);
        for mode in 1..=2 {
            let mut events = [0; EVENTS];
            replay[1](mode, [].as_ptr(), 0, events.as_mut_ptr());
        }
        for handle in handles {
            assert_eq!(dlclose(handle), 0);
        }
    }
    println!(
        "514 archived frame callback traces and two modeled resource-retirement cases matched"
    );
}

const HEADER: &str = r#"
#include <glib.h>
#include <stdint.h>
#include <wayland-server-core.h>
#if PORT
#include "meta-wayland-frame-callbacks-private.h"
typedef Gr8WaylandFrameCallbacks Queue;
#else
typedef struct wl_list Queue;
#endif

typedef struct {
    struct wl_list link;
    struct wl_resource *resource;
} MetaWaylandFrameCallback;
typedef struct { union { Queue frame_callback_list; Queue frame_callbacks; }; } Ready;
typedef struct { Queue frame_callback_list; } Pending;
typedef struct {
    void *compositor;
    struct { Queue pending_frame_callback_list; } unassigned;
} Surface;
typedef struct {
    struct wl_signal destroy_signal;
    MetaWaylandFrameCallback callback;
    uint32_t id;
    gboolean live;
} Resource;

enum { ACTOR = 1, CURSOR, DONE, DESTROY };
static struct {
    uint64_t *events;
    size_t count;
    int mode;
    Resource *other;
} fixture;

static void record(uint64_t effect, uint64_t id, uint32_t time)
{
    g_assert(fixture.count < 256);
    fixture.events[fixture.count++] = effect << 56 | id << 32 | time;
}

static void meta_wayland_compositor_add_frame_callback_surface(void *compositor, Surface *surface)
{
    record(ACTOR, 0, 0);
}
static void meta_wayland_cursor_schedule_update(void *role) { record(CURSOR, 0, 0); }

static void callback_unlink(MetaWaylandFrameCallback *callback);

static void destroy(struct wl_resource *raw)
{
    Resource *resource = (Resource *) raw;
    g_assert_true(resource->live);
    resource->live = FALSE;
    record(DESTROY, resource->id, 0);
    wl_signal_emit_mutable(&resource->destroy_signal, resource);
    g_assert_true(wl_list_empty(&resource->destroy_signal.listener_list));
    callback_unlink(&resource->callback);
}

static void done(struct wl_resource *raw, uint32_t time)
{
    Resource *resource = (Resource *) raw;
    g_assert_true(resource->live);
    record(DONE, resource->id, time);
    if (resource->id == 1) {
        if (fixture.mode == 1)
            destroy(raw);
        else if (fixture.mode == 2)
            destroy((struct wl_resource *) fixture.other);
    }
}

#if PORT
static void watch_destroy(struct wl_resource *raw, struct wl_listener *listener)
{
    Resource *resource = (Resource *) raw;
    wl_signal_add(&resource->destroy_signal, listener);
}
#endif

#define wl_callback_send_done done
#define wl_resource_add_destroy_listener watch_destroy
#define wl_resource_destroy destroy
"#;

const DRIVER: &str = r#"
static void add(Resource *resource, uint32_t id, Pending *pending)
{
    resource->live = TRUE;
    resource->id = id;
    resource->callback.resource = (struct wl_resource *) resource;
    wl_signal_init(&resource->destroy_signal);
    request_callback(pending, &resource->callback);
}

size_t replay(int mode, const uint8_t *steps, size_t count, uint64_t events[256])
{
    fixture.events = events;
    fixture.count = 0;
    fixture.mode = mode;
    Ready actor, cursor;
    Pending pending, cached;
    Surface surface;
    Resource resources[64] = { 0 };
    uint32_t used = 0;
#if PORT
    gr8_wayland_frame_callbacks_init(&actor.frame_callback_list);
    gr8_wayland_frame_callbacks_init(&cursor.frame_callbacks);
#else
    wl_list_init(&actor.frame_callback_list);
    wl_list_init(&cursor.frame_callbacks);
#endif
    surface.compositor = &surface;
    pending_init(&pending);
    pending_init(&cached);
    unassigned_init(&surface);
    if (mode != 0) {
        add(&resources[0], 1, &pending);
        add(&resources[1], 2, &pending);
        fixture.other = &resources[1];
        actor_queue(&actor, &surface, &pending, 0);
        actor_emit(&actor, &surface, &pending, UINT32_MAX);
        g_assert_false(resources[0].live);
        g_assert_false(resources[1].live);
        g_assert_cmpuint(fixture.count, ==, mode == 1 ? 5 : 4);
        return fixture.count;
    }
    for (size_t i = 0; i < count; i++) {
        uint8_t step = steps[i];
        uint32_t stamp = step & 16 ? UINT32_MAX : i;
        switch (step % 17) {
            case 0: case 8:
                add(&resources[used], used + 1, &pending);
                used++;
                break;
            case 1:
                unassigned_apply(&surface, &pending);
                assert_pending_empty(&pending);
                break;
            case 2: actor_assign(&actor, &surface, &pending, stamp); break;
            case 3:
                actor_queue(&actor, &surface, &pending, stamp);
                assert_pending_empty(&pending);
                break;
            case 4: actor_emit(&actor, &surface, &pending, stamp); break;
            case 5: actor_dispose(&actor, &surface, &pending, stamp); break;
            case 6: cursor_assign(&cursor, &surface, &pending, stamp); break;
            case 7:
                cursor_queue(&cursor, &surface, &pending, stamp);
                assert_pending_empty(&pending);
                break;
            case 9: cursor_emit(&cursor, &surface, &pending, stamp); break;
            case 10: cursor_dispose(&cursor, &surface, &pending, stamp); break;
            case 11:
                if (used && resources[(step >> 4) % used].live)
                    destroy((struct wl_resource *) &resources[(step >> 4) % used]);
                break;
            case 12: pending_merge(&pending, &cached); break;
            case 13: pending_merge(&cached, &pending); break;
            case 14: pending_dispose(&pending); break;
            case 15: unassigned_apply(&surface, &cached); break;
            case 16: unassigned_dispose(&surface); break;
        }
    }
    actor_dispose(&actor, &surface, &pending, 0);
    cursor_dispose(&cursor, &surface, &pending, 0);
    pending_dispose(&pending);
    pending_dispose(&cached);
    unassigned_dispose(&surface);
    for (uint32_t i = 0; i < used; i++)
        g_assert_false(resources[i].live);
    return fixture.count;
}
"#;
