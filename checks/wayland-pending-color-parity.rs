// SPDX-License-Identifier: GPL-2.0-or-later

//! Compare the archived Wayland color payload lifecycle with Rust ownership.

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

fn between<'a>(source: &'a str, begin: &str, end: &str) -> &'a str {
    let (_, rest) = source.split_once(begin).expect(begin);
    let length = rest.find(end).expect(end);
    let start = source.len() - rest.len() - begin.len();
    &source[start..start + begin.len() + length]
}

fn function<'a>(source: &'a str, name: &str) -> &'a str {
    between(source, &format!("\n{name} ("), "\n}\n")
}

fn add_phases(code: &mut String, prefix: &str, reference: bool) {
    let surface = source("surface", reference);
    let management = source("color-management", reference);
    let representation = source("color-representation", reference);
    let default = function(&surface, "meta_wayland_surface_state_set_default");
    let clear = function(&surface, "meta_wayland_surface_state_clear");
    let merge = function(&surface, "meta_wayland_surface_state_merge_into");
    let apply = function(&surface, "meta_wayland_surface_apply_state");
    let commit = function(&surface, "meta_wayland_surface_commit");
    let desc = function(&management, "set_image_description");
    let mut phase = |name: &str, arguments: &str, body: &str| {
        code.push_str(&format!(
            "\nstatic void {prefix}_{name} ({arguments}) {{\n{body}\n}}\n"
        ));
    };
    let owner = "State *state";
    let color = "State *pending, GObject *new_color_state";
    let src_dst = "State *from, State *to";
    let apply_args = "State *state, Surface *surface";
    let commit_args = "State *pending, Surface *surface";
    if reference {
        let representation = between(default, "  state->has_new_premult", "\n\n");
        let description = between(default, "  state->has_new_color_state", "\n\n");
        let release = between(clear, "  g_clear_object (&state->color_state);", "\n");
        phase(
            "reset",
            owner,
            &format!("{release}\n{representation}\n{description}"),
        );
        let rep = between(merge, "  if (from->has_new_premult)", "\n\n  /*");
        let (_, merged) = merge
            .split_once("  if (from->has_new_color_state)")
            .unwrap();
        phase(
            "merge",
            src_dst,
            &format!("{rep}\n  if (from->has_new_color_state){merged}"),
        );
        phase(
            "apply",
            apply_args,
            &format!(
                "{}\n{}",
                between(
                    apply,
                    "  if (state->has_new_premult)",
                    "\n\n  if (state->has_new_buffer_transform)"
                ),
                between(apply, "  if (state->has_new_color_state)", "\n\n"),
            ),
        );
        phase(
            "commit",
            commit_args,
            between(
                commit,
                "  if (pending->has_new_premult)",
                "\n\n  if (!meta_wayland_color_representation_commit_check",
            ),
        );
        let begin = "  pending->has_new_color_state";
        let (_, tail) = desc.split_once(begin).expect(begin);
        phase("describe", color, &format!("{begin}{tail}"));
    } else {
        phase(
            "reset",
            owner,
            between(clear, "  gr8_pending_color_clear", "\n"),
        );
        phase(
            "merge",
            src_dst,
            &format!(
                "{}\n{};",
                between(merge, "  gr8_pending_color_merge_representation", "\n"),
                between(merge, "  gr8_pending_color_merge_description", ";"),
            ),
        );
        phase(
            "apply",
            apply_args,
            &format!(
                "{}\n{}",
                between(apply, "  gr8_pending_color_apply_representation", "\n\n"),
                between(apply, "  gr8_pending_color_apply_description", "\n"),
            ),
        );
        phase(
            "commit",
            commit_args,
            between(commit, "  gr8_pending_color_apply_representation", "\n\n"),
        );
        let begin = "  gr8_pending_color_set_description";
        let (_, tail) = desc.split_once(begin).expect(begin);
        phase("describe", color, &format!("{begin}{tail}"));
    }
    for (name, value, start) in [
        ("set_alpha_mode", "premult", "  pending->premult = premult;"),
        (
            "set_coefficients_and_range",
            "surface_coeffs",
            "  pending->coeffs = surface_coeffs;",
        ),
        ("set_chroma_location", "loc", "  pending->chroma_loc = loc;"),
    ] {
        let request = function(
            &representation,
            &format!("color_representation_surface_{name}"),
        );
        let start = if reference {
            start
        } else {
            "  gr8_pending_color_set_field"
        };
        let (_, tail) = request.split_once(start).expect(start);
        phase(
            name,
            &format!("State *pending, unsigned {value}"),
            &format!("{start}{tail}"),
        );
    }
    let unset = function(&representation, "unset_pending_color_representation");
    let start = if reference {
        "  pending->premult = META"
    } else {
        "  gr8_pending_color_unset_representation"
    };
    let (_, tail) = unset.split_once(start).expect(start);
    phase("unset", "State *pending", &format!("{start}{tail}"));
}

fn fixture() -> CString {
    let mut code = HEADER.to_owned();
    add_phases(&mut code, "reference", true);
    add_phases(&mut code, "port", false);
    code.push_str(DRIVER);
    let dir = Path::new("build/wayland-pending-color-parity");
    fs::create_dir_all(dir).expect("fixture directory");
    let source = dir.join("fixture.c");
    let library = dir.join("fixture.so");
    fs::write(&source, code).expect("write fixture");
    let flags = Command::new("pkg-config")
        .args(["--cflags", "--libs", "gobject-2.0"])
        .output()
        .expect("GLib flags");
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
            .expect("compile color fixture")
            .success()
    );
    CString::new(library.as_os_str().as_encoded_bytes()).expect("fixture path")
}

fn main() {
    type Step = unsafe extern "C" fn(c_uint, c_uint, c_uint) -> c_int;
    // SAFETY: The just-built fixture exports probe_step with the signature above.
    unsafe {
        let handle = dlopen(fixture().as_ptr(), 2);
        if handle.is_null() {
            panic!("{}", CStr::from_ptr(dlerror()).to_string_lossy());
        }
        let step = dlsym(handle, c"probe_step".as_ptr());
        assert!(!step.is_null());
        let step = std::mem::transmute::<*mut c_void, Step>(step);
        for seed in 0..256_u32 {
            assert_eq!(step(0, 0, 0), 0);
            let mut rng = seed ^ 0xd175_0af3;
            for index in 1..=64 {
                rng ^= rng << 13;
                rng ^= rng >> 17;
                rng ^= rng << 5;
                let operation = 1 + (rng >> 1) % 9;
                assert_eq!(
                    step(operation, rng & 1, index),
                    0,
                    "color seed {seed}, step {index}, operation {operation}",
                );
            }
        }
        assert_eq!(step(0, 0, 0), 0);
        assert_eq!(dlclose(handle), 0);
    }
    println!("256 pending color sequences matched Mutter 51.1");
}

const HEADER: &str = r#"
#include <glib-object.h>
#include <stdint.h>
typedef struct { void *slot; uint32_t values[4]; } Gr8PendingColor;
enum { GR8_COLOR_PREMULT, GR8_COLOR_COEFFICIENTS, GR8_COLOR_CHROMA };
enum { META_MULTI_TEXTURE_ALPHA_MODE_NONE = 0, META_MULTI_TEXTURE_COEFFICIENTS_NONE = 0,
       META_MULTI_TEXTURE_CHROMA_LOC_NONE = 0 };
typedef struct {
  int has_new_premult, has_new_coeffs, has_new_chroma_loc, has_new_color_state;
  unsigned premult, coeffs, chroma_loc;
  GObject *color_state;
  Gr8PendingColor color;
} State;
typedef struct { unsigned premult, coeffs, chroma_loc; } Representation;
typedef struct {
  Representation committed_state, applied_state;
  GObject *color_state;
} Surface;
extern void gr8_pending_color_init (Gr8PendingColor *);
extern void gr8_pending_color_clear (Gr8PendingColor *);
extern void gr8_pending_color_set_field (Gr8PendingColor *, unsigned, unsigned);
extern void gr8_pending_color_unset_representation (Gr8PendingColor *);
extern void gr8_pending_color_merge_representation (const Gr8PendingColor *, Gr8PendingColor *);
extern void gr8_pending_color_apply_representation (const Gr8PendingColor *, unsigned *, unsigned *, unsigned *);
extern void gr8_pending_color_set_description (Gr8PendingColor *, GObject *);
extern void gr8_pending_color_merge_description (Gr8PendingColor *, Gr8PendingColor *);
extern void gr8_pending_color_apply_description (const Gr8PendingColor *, GObject **);
"#;

const DRIVER: &str = r#"
typedef struct { State state[2]; Surface surface; uint64_t retirements; } Machine;
typedef struct { Machine *machine; unsigned id; } Retirement;
static void on_retire (gpointer data, GObject *object)
{
  Retirement *tag = data;
  Machine *machine = tag->machine;
  (void) object;
  machine->retirements = (machine->retirements * 131) ^ tag->id;
  g_free (tag);
}
static unsigned identity (GObject *object)
{
  return object ? GPOINTER_TO_UINT (g_object_get_data (object, "id")) : 0;
}
#define RUN(prefix, m, op, index, input) do { \
  State *state = &(m)->state[index]; \
  Surface *surface = &(m)->surface; \
  switch (op) { \
  case 0: prefix##_reset (&(m)->state[0]); prefix##_reset (&(m)->state[1]); \
          g_clear_object (&surface->color_state); \
          break; \
  case 1: prefix##_set_alpha_mode (state, input % 3); break; \
  case 2: prefix##_set_coefficients_and_range (state, input % 9); break; \
  case 3: prefix##_set_chroma_location (state, input % 2); break; \
  case 4: prefix##_unset (state); break; \
  case 5: { GObject *object = g_object_new (G_TYPE_OBJECT, NULL); \
            Retirement *tag = g_new (Retirement, 1); \
            *tag = (Retirement) { (m), input }; \
            g_object_set_data (object, "id", GUINT_TO_POINTER (input)); \
            g_object_weak_ref (object, on_retire, tag); \
            prefix##_describe (state, object); g_object_unref (object); break; } \
  case 6: prefix##_merge (state, &(m)->state[1-index]); break; \
  case 7: prefix##_apply (state, surface); break; \
  case 8: prefix##_commit (state, surface); break; \
  case 9: prefix##_reset (state); break; \
  } \
} while (0)
static int equal (Representation a, Representation b)
{
  return a.premult == b.premult && a.coeffs == b.coeffs && a.chroma_loc == b.chroma_loc;
}
int probe_step (unsigned operation, unsigned index, unsigned input)
{
  static Machine reference, port;
  static int initialized;
  if (!initialized)
    {
      gr8_pending_color_init (&port.state[0].color);
      gr8_pending_color_init (&port.state[1].color);
      initialized = 1;
    }
  RUN (reference, &reference, operation, index, input);
  RUN (port, &port, operation, index, input);
  if (!equal (reference.surface.committed_state, port.surface.committed_state))
    return 1;
  if (!equal (reference.surface.applied_state, port.surface.applied_state))
    return 2;
  if (identity (reference.surface.color_state) != identity (port.surface.color_state))
    return 3;
  if (reference.retirements != port.retirements)
    return 4;
  return 0;
}
"#;
