// SPDX-License-Identifier: GPL-2.0-or-later

//! Compare synchronized mode and the cached transaction against Mutter 51.1.

use std::ffi::{CStr, CString, c_char, c_int, c_uint, c_void};
use std::{fs, path::Path, process::Command};

const PIN: &str = "9134e3a5869ce232bf95b77519005865747ba603";

// SAFETY: Linux dynamic loader signatures.
unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlerror() -> *const c_char;
    fn dlclose(handle: *mut c_void) -> c_int;
}

fn source(label: &str, reference: bool) -> String {
    let path = format!("src/wayland/meta-wayland-{label}.c");
    if reference {
        let output = Command::new("git")
            .args(["show", &format!("{PIN}:{path}")])
            .output()
            .expect("read Mutter pin");
        assert!(output.status.success());
        return String::from_utf8(output.stdout).expect("archived source");
    }
    fs::read_to_string(format!("mutter/{path}")).expect("GR8 source")
}

fn body<'a>(source: &'a str, name: &str) -> &'a str {
    source
        .split_once(&format!("\n{name} ("))
        .expect(name)
        .1
        .split_once("\n{\n")
        .expect("function body")
        .1
        .split_once("\n}\n")
        .expect("function end")
        .0
}

fn fixture() -> CString {
    let mut code = HEADER.to_owned();
    for (prefix, reference) in [("reference", true), ("port", false)] {
        let surface = source("surface", reference);
        let sub = source("subsurface", reference);
        let mut phase = |returns: &str, label: &str, argument: &str, body: &str| {
            code.push_str(&format!(
                "\nstatic {returns} {prefix}_{label} ({argument}) {{\n{body}\n}}\n"
            ));
        };
        phase(
            "MetaWaylandTransaction *",
            "ensure",
            "MetaWaylandSurface *surface",
            body(&surface, "meta_wayland_surface_ensure_transaction"),
        );
        phase(
            "gboolean",
            "query",
            "MetaWaylandSurfaceRole *surface_role",
            body(&sub, "meta_wayland_subsurface_is_synchronized"),
        );
        for request in ["set_sync", "set_desync"] {
            let code = body(&sub, &format!("wl_subsurface_{request}")).replace(
                "meta_wayland_subsurface_parent_desynced",
                &format!("{prefix}_flush"),
            );
            if request == "set_desync" {
                let flush = body(&sub, "meta_wayland_subsurface_parent_desynced")
                    .split_once("  META_WAYLAND_SURFACE_FOREACH_SUBSURFACE")
                    .expect("desync traversal")
                    .0
                    .replace("  MetaWaylandSurface *subsurface_surface;\n", "");
                phase("void", "flush", "MetaWaylandSurface *surface", &flush);
            }
            phase("void", request, "struct wl_resource *resource", &code);
        }
        let (_, child) = body(&surface, "meta_wayland_surface_commit")
            .split_once("META_WAYLAND_SURFACE_FOREACH_SUBSURFACE (&surface->committed_state,")
            .expect("child transaction handoff");
        let (_, child) = child.split_once("\n    {\n").expect("child loop body");
        let (child, _) = child.split_once("\n    }").expect("child loop end");
        let child = child.replace("continue;", "return;");
        phase(
            "void",
            "parent",
            "MetaWaylandSurface *subsurface_surface, MetaWaylandTransaction *transaction",
            &child,
        );
    }
    code.push_str(DRIVER);
    let dir = Path::new("build/wayland-subsurface-commit-parity");
    fs::create_dir_all(dir).expect("fixture directory");
    let source = dir.join("fixture.c");
    let library = dir.join("fixture.so");
    fs::write(&source, code).expect("write fixture");
    let flags = Command::new("pkg-config")
        .args(["--libs", "gobject-2.0"])
        .output()
        .expect("GLib flags");
    assert!(flags.status.success());
    let archive = std::env::var_os("GR8_WORKAREA_ARCHIVE")
        .unwrap_or_else(|| "build/mutter/src/libgr8-workarea.a".into());
    assert!(
        Command::new(std::env::var_os("CC").unwrap_or_else(|| "cc".into()))
            .args([
                "-std=gnu17",
                "-Wall",
                "-Wextra",
                "-Werror",
                "-fPIC",
                "-shared",
                "-Wl,--exclude-libs,ALL,--gc-sections,-z,defs"
            ])
            .arg(source)
            .arg(archive)
            .args(
                std::str::from_utf8(&flags.stdout)
                    .expect("GLib flags UTF-8")
                    .split_whitespace()
            )
            .args(["-lm", "-o"])
            .arg(&library)
            .status()
            .expect("compile cached commit fixture")
            .success()
    );
    CString::new(library.as_os_str().as_encoded_bytes()).expect("fixture path")
}

fn main() {
    type Run = unsafe extern "C" fn(c_uint, c_uint) -> c_int;
    // SAFETY: These signatures match the functions in the just-built fixture.
    unsafe {
        let handle = dlopen(fixture().as_ptr(), 2);
        if handle.is_null() {
            panic!("{}", CStr::from_ptr(dlerror()).to_string_lossy());
        }
        let step = dlsym(handle, c"probe_step".as_ptr());
        assert!(!step.is_null());
        let step = std::mem::transmute::<*mut c_void, Run>(step);
        for seed in 0..256_u32 {
            assert_eq!(step(0, 0), 0);
            let mut rng = seed ^ 0x1af6_aad5;
            for index in 0..64 {
                rng ^= rng << 13;
                rng ^= rng >> 17;
                rng ^= rng << 5;
                assert_eq!(
                    step(1 + rng % 6, (rng >> 8) % 3),
                    0,
                    "subsurface commit seed {seed}, step {index}",
                );
            }
        }
        assert_eq!(step(7, 0), 0, "a nested commit survives parent handoff");
        assert_eq!(dlclose(handle), 0);
    }
    println!("256 cached subsurface commit sequences matched Mutter 51.1");
}

const HEADER: &str = r#"
#include <stddef.h>
#include <stdint.h>
#define FALSE 0
#define TRUE 1
#define g_steal_pointer(p) ({ __auto_type slot = (p); __auto_type value = *slot; *slot = NULL; value; })
typedef int gboolean;
typedef struct Surface MetaWaylandSurface, MetaWaylandSurfaceRole;
typedef struct Compositor MetaWaylandCompositor;
typedef struct { MetaWaylandCompositor *compositor; unsigned sequence; } MetaWaylandTransaction;
typedef struct { void *storage[2]; } Gr8SubsurfaceCommit;
struct Surface {
  MetaWaylandCompositor *compositor;
  struct { MetaWaylandSurface *parent; } committed_state;
  struct { MetaWaylandTransaction *transaction; gboolean synchronous; Gr8SubsurfaceCommit commit; } sub;
  gboolean parent_sync;
};
struct wl_resource { MetaWaylandSurface *surface; };
#define wl_resource_get_user_data(resource) ((resource)->surface)
#define meta_wayland_surface_role_get_surface(role) (role)
extern void gr8_subsurface_commit_init (Gr8SubsurfaceCommit *);
extern gboolean gr8_subsurface_commit_set_sync (Gr8SubsurfaceCommit *, gboolean);
extern gboolean gr8_subsurface_commit_is_synchronized (const Gr8SubsurfaceCommit *, MetaWaylandSurface *, gboolean (*) (MetaWaylandSurface *));
extern MetaWaylandTransaction *gr8_subsurface_commit_ensure (Gr8SubsurfaceCommit *, MetaWaylandCompositor *, MetaWaylandTransaction *(*) (MetaWaylandCompositor *));
extern MetaWaylandTransaction *gr8_subsurface_commit_take (Gr8SubsurfaceCommit *);
extern gboolean gr8_subsurface_commit_flush (Gr8SubsurfaceCommit *, void (*) (MetaWaylandTransaction *));
static MetaWaylandTransaction *meta_wayland_transaction_new (MetaWaylandCompositor *);
static gboolean meta_wayland_surface_is_synchronized (MetaWaylandSurface *);
static void meta_wayland_transaction_commit (MetaWaylandTransaction *);
static void meta_wayland_transaction_merge_into (MetaWaylandTransaction *, MetaWaylandTransaction *);
"#;

const DRIVER: &str = r#"
struct Compositor {
  MetaWaylandTransaction transactions[65];
  MetaWaylandSurface child, parent;
  unsigned allocated;
  uint64_t effects;
  int rust, reenter;
};

static MetaWaylandTransaction *meta_wayland_transaction_new (MetaWaylandCompositor *compositor)
{
  unsigned sequence = ++compositor->allocated;
  MetaWaylandTransaction *result = &compositor->transactions[sequence - 1];
  *result = (MetaWaylandTransaction) { compositor, sequence };
  return result;
}
static gboolean meta_wayland_surface_is_synchronized (MetaWaylandSurface *surface)
{
  if (surface == &surface->compositor->parent)
    return surface->parent_sync;
  return surface->compositor->rust ? port_query (surface) : reference_query (surface);
}
static void meta_wayland_transaction_commit (MetaWaylandTransaction *transaction)
{
  MetaWaylandCompositor *c = transaction->compositor;
  c->effects = c->effects * 131 + 2 * transaction->sequence;
}
static void meta_wayland_transaction_merge_into (MetaWaylandTransaction *from, MetaWaylandTransaction *to)
{
  MetaWaylandCompositor *c = from->compositor;
  c->effects = c->effects * 131 + 2 * from->sequence + 1;
  if (c->reenter)
    c->rust ? port_ensure (&c->child) : reference_ensure (&c->child);
  (void) to;
}
static void init (MetaWaylandCompositor *c, int rust)
{
  *c = (MetaWaylandCompositor) { .rust = rust };
  c->child.compositor = c;
  c->parent.compositor = c;
  gr8_subsurface_commit_init (&c->child.sub.commit);
}
#define STEP(prefix, c, op, relation) do { \
  MetaWaylandSurface *s = &(c)->child; \
  struct wl_resource resource = { s }; \
  switch (op) { \
    case 1: prefix##_set_sync (&resource); break; \
    case 2: prefix##_set_desync (&resource); break; \
    case 3: prefix##_ensure (s); break; \
    case 4: prefix##_parent (s, NULL); break; \
    case 5: prefix##_flush (s); break; \
    case 6: s->committed_state.parent = relation ? &(c)->parent : NULL; \
            (c)->parent.parent_sync = relation == 2; break; \
  } \
} while (0)
int probe_step (unsigned operation, unsigned relation)
{
  static MetaWaylandCompositor old, new;
  if (operation == 0 || operation == 7)
    {
      init (&old, 0);
      init (&new, 1);
    }
  if (operation == 7)
    {
      old.reenter = new.reenter = 1;
      reference_ensure (&old.child);
      port_ensure (&new.child);
      reference_parent (&old.child, NULL);
      port_parent (&new.child, NULL);
      MetaWaylandTransaction *nested = gr8_subsurface_commit_take (&new.child.sub.commit);
      return old.child.sub.transaction != NULL || old.allocated != 1 ||
             !nested || nested->sequence != 2 || new.allocated != 2;
    }
  STEP (reference, &old, operation, relation);
  STEP (port, &new, operation, relation);
  return old.allocated != new.allocated || old.effects != new.effects ||
         reference_query (&old.child) != port_query (&new.child);
}
"#;
