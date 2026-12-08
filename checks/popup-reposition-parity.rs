// SPDX-License-Identifier: GPL-2.0-or-later

//! Compare the archived popup transaction and receipt ordering against GR8.

use std::ffi::{CString, c_char, c_int, c_void};
use std::{fs, path::Path, process::Command};

const PIN: &str = "9134e3a5869ce232bf95b77519005865747ba603";
const STEPS: usize = 8;
const EVENTS: usize = 4;

#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
struct Step {
    operation: u32,
    placement: u32,
    token: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
struct Event(u32, u32);

// SAFETY: Linux dynamic loader signatures.
unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlclose(handle: *mut c_void) -> c_int;
}

fn pinned_source(path: &str) -> String {
    let output = Command::new("git")
        .args(["show", &format!("{PIN}:{path}")])
        .output()
        .expect("read pinned source");
    assert!(output.status.success());
    String::from_utf8(output.stdout).expect("UTF-8 source")
}

fn block<'a>(source: &'a str, begin: &str, end: &str) -> &'a str {
    source
        .split_once(begin)
        .expect(begin)
        .1
        .split_once(end)
        .expect(end)
        .0
}

fn build_fixture() -> CString {
    let transaction = "src/wayland/meta-wayland-transaction.c";
    let state = "src/wayland/meta-wayland-surface.c";
    let shell = "src/wayland/meta-wayland-xdg-shell.c";
    let read = |file| fs::read_to_string(format!("mutter/{file}")).expect("read GR8 source");
    let original_transaction = pinned_source(transaction);
    let original_state = pinned_source(state);
    let original_shell = pinned_source(shell);
    let port_transaction = read(transaction);
    let port_state = read(state);
    let port_shell = read(shell);
    let private = read("src/wayland/meta-wayland-surface-private.h");
    let store = "\nmeta_wayland_transaction_add_xdg_popup_reposition (";
    let original_store = block(&original_transaction, store, "\n}\n");
    let port_store = block(&port_transaction, store, "\n}\n");
    let original_clear = block(
        &original_state,
        "  g_clear_pointer (&state->xdg_positioner",
        "\n",
    );
    let port_clear = block(&port_state, "  gr8_pending_popup_reposition_clear", "\n");
    let original_merge = block(
        &original_state,
        "  if (from->xdg_positioner)",
        "\n\n  g_set_object",
    );
    let port_merge = block(&port_state, "  gr8_pending_popup_reposition_merge", "\n");
    let apply_end = "\n  if (!surface->buffer && xdg_surface_priv->first_buffer_attached)";
    let original_apply = block(&original_shell, "  if (pending->xdg_positioner)", apply_end);
    let port_apply = block(
        &port_shell,
        "  if (gr8_pending_popup_reposition_get",
        apply_end,
    );
    let original_send = block(
        &original_shell,
        "  if (xdg_popup->pending_repositioned)",
        "\n}\n",
    );
    let port_send = block(
        &port_shell,
        "  if (gr8_popup_reposition_receipt_get (&xdg_popup->reposition_receipt, &reposition_token))",
        "\n}\n",
    );
    let pending_ffi = block(
        &private,
        "/* Rust pending popup reposition boundary. */\n",
        "/* Rust pending xdg_toplevel size hints boundary. */",
    );
    let receipt_ffi = block(
        &port_shell,
        "/* Rust popup reposition receipt boundary. */\n",
        "\nstruct _MetaWaylandXdgPopup",
    );

    let directory = Path::new("build/popup-reposition-parity");
    fs::create_dir_all(directory).expect("fixture directory");
    let source = directory.join("fixture.c");
    let library = directory.join("fixture.so");
    fs::write(&source, format!(
        "#include <glib.h>\n#include <stdint.h>\ntypedef uint32_t MetaWaylandXdgPositioner;\n{pending_ffi}{receipt_ffi}{HEADER}\n\
         static void reference_store ({original_store}\n}}\n\
         static void port_store ({port_store}\n}}\n\
         static void reference_clear (MetaWaylandSurfaceState *state) {{ g_clear_pointer (&state->xdg_positioner{original_clear}\n}}\n\
         static void port_clear (MetaWaylandSurfaceState *state) {{ gr8_pending_popup_reposition_clear{port_clear}\n}}\n\
         static void reference_merge (MetaWaylandSurfaceState *from, MetaWaylandSurfaceState *to) {{ if (from->xdg_positioner){original_merge}\n}}\n\
         static void port_merge (MetaWaylandSurfaceState *from, MetaWaylandSurfaceState *to) {{ gr8_pending_popup_reposition_merge{port_merge}\n}}\n\
         static void reference_apply (Fixture *xdg_popup, MetaWaylandSurfaceState *pending) {{ Fixture *window = xdg_popup; Fixture *surface = xdg_popup;\nif (pending->xdg_positioner){original_apply}\n}}\n\
         static void port_apply (Fixture *xdg_popup, MetaWaylandSurfaceState *pending) {{ Fixture *window = xdg_popup; Fixture *surface = xdg_popup;\nMetaWaylandXdgPositioner *requested_positioner; uint32_t reposition_token;\nif (gr8_pending_popup_reposition_get{port_apply}\n}}\n\
         static void reference_send (Fixture *xdg_popup, Configuration *configuration, int x, int y) {{ Fixture *xdg_surface = xdg_popup;\nif (xdg_popup->pending_repositioned){original_send}\n}}\n\
         static void port_send (Fixture *xdg_popup, Configuration *configuration, int x, int y) {{ Fixture *xdg_surface = xdg_popup; uint32_t reposition_token;\nif (gr8_popup_reposition_receipt_get (&xdg_popup->reposition_receipt, &reposition_token)){port_send}\n}}\n{DRIVER}"
    )).expect("write comparison fixture");

    let flags = Command::new("pkg-config")
        .args(["--cflags", "--libs", "gobject-2.0"])
        .output()
        .expect("GLib flags");
    assert!(flags.status.success());
    let flags = String::from_utf8(flags.stdout).expect("UTF-8 flags");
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
                "-Wno-unused-parameter",
                "-fPIC",
                "-shared",
                "-Wl,-z,defs",
                "-Wl,--wrap=g_free"
            ])
            .arg(&source)
            .arg(object)
            .args(flags.split_whitespace())
            .arg("-lm")
            .arg("-o")
            .arg(&library)
            .status()
            .expect("compile reposition fixture")
            .success()
    );
    CString::new(library.as_os_str().as_encoded_bytes()).expect("fixture path")
}

fn main() {
    let fixture = build_fixture();
    // SAFETY: The produced library remains loaded during fixture calls.
    let library = unsafe { dlopen(fixture.as_ptr(), 2) };
    assert!(!library.is_null());
    // SAFETY: The symbol name is NUL-terminated and the library is live.
    let symbol = unsafe { dlsym(library, c"run_reposition_fixture".as_ptr()) };
    assert!(!symbol.is_null());
    type Probe = unsafe extern "C" fn(c_int, *const Step, *mut [Event; EVENTS]);
    // SAFETY: The fixture defines this exact function signature.
    let probe = unsafe { std::mem::transmute::<*mut c_void, Probe>(symbol) };
    let compare = |steps: &[Step; STEPS]| {
        let run = |original| {
            let mut trace = [[Event::default(); EVENTS]; STEPS];
            // SAFETY: The fixture reads eight steps and writes up to four events per step.
            unsafe { probe(original, steps.as_ptr(), trace.as_mut_ptr()) };
            trace
        };
        let reference = run(1);
        assert_eq!(reference, run(0), "steps: {steps:?}");
        reference
    };

    let directed = std::array::from_fn(|index| Step {
        operation: index as u32,
        placement: 11 + index as u32,
        token: if index == 0 { 0 } else { u32::MAX },
    });
    let trace = compare(&directed);
    assert_eq!(trace[2][0], Event(1, 12));
    assert_eq!(trace[3][0], Event::default());
    assert_eq!(trace[4][..3], [Event(2, 11), Event(3, 11), Event(4, 11)]);
    assert_eq!(trace[5][..3], [Event(5, 0), Event(6, 11), Event(7, 0)]);
    assert_eq!(trace[7][0], Event(1, 11));

    let mut seed = 0xce1123a9_u32;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed
    };
    for _ in 0..2048 {
        compare(&std::array::from_fn(|_| Step {
            operation: next() % 8,
            placement: next() % 512,
            token: next(),
        }));
    }
    // SAFETY: No fixture function or data is used after closing the library.
    assert_eq!(unsafe { dlclose(library) }, 0);
    println!(
        "2048 sequences of {STEPS} popup reposition requests, merges, placement and sends matched Mutter 51.1"
    );
}

const HEADER: &str = r#"
typedef struct Fixture Fixture;
typedef Fixture MetaWindow;
typedef Fixture MetaWaylandSurface;
typedef struct { uint32_t offset; } MetaPlacementRule;
typedef struct { uint32_t operation, placement, token; } Step;
typedef struct { uint32_t kind, value; } Event;
typedef struct { int width, height, scale; } Configuration;
typedef struct {
  MetaWaylandXdgPositioner *xdg_positioner;
  uint32_t xdg_popup_reposition_token;
  Gr8PendingPopupReposition popup_reposition;
} MetaWaylandSurfaceState;
typedef struct { MetaWaylandSurfaceState *state, storage; } MetaWaylandTransactionEntry;
typedef MetaWaylandTransactionEntry MetaWaylandTransaction;

struct Fixture {
  MetaWaylandTransaction from, to;
  gboolean original, pending_repositioned;
  uint32_t pending_reposition_token, placement;
  Gr8PopupRepositionReceipt reposition_receipt;
  Fixture *parent_surface, *resource;
  Event *events;
  guint index;
};

static Fixture *active;
static MetaWaylandSurfaceState *allocating;

static void record (Fixture *fixture, uint32_t kind, uint32_t value) {
  if (!fixture->events)
    return;
  g_assert_cmpuint (fixture->index, <, 4);
  fixture->events[fixture->index++] = (Event) { kind, value };
}

static MetaWaylandXdgPositioner *positioner (MetaWaylandSurfaceState *state) {
  if (active->original)
    return state->xdg_positioner;
  MetaWaylandXdgPositioner *result;
  uint32_t token;
  if (gr8_pending_popup_reposition_get (&state->popup_reposition, &result, &token))
    return result;
  return NULL;
}

void __real_g_free (gpointer memory);
void __wrap_g_free (gpointer memory) {
  g_assert_true (memory != positioner (&active->from.storage));
  g_assert_true (memory != positioner (&active->to.storage));
  record (active, 1, *(MetaWaylandXdgPositioner *) memory);
  __real_g_free (memory);
}

static MetaWaylandTransactionEntry *meta_wayland_transaction_ensure_entry (MetaWaylandTransaction *transaction, MetaWaylandSurface *surface) {
  allocating = &transaction->storage;
  return transaction;
}

static MetaWaylandSurfaceState *meta_wayland_surface_state_new (void) { return allocating; }
#define gr8_transaction_entry_ensure_state(entry, create) \
  ((entry)->state ? (entry)->state : ((entry)->state = (create) ()))
static MetaWindow *meta_wayland_surface_get_window (MetaWaylandSurface *surface) { return surface; }

static MetaPlacementRule meta_wayland_xdg_positioner_to_placement (MetaWaylandXdgPositioner *positioner, MetaWindow *parent) {
  record (parent, 2, *positioner);
  return (MetaPlacementRule) { *positioner };
}

static void scale_placement_rule (MetaPlacementRule *rule, MetaWaylandSurface *surface) {
  record (surface, 3, rule->offset);
}

static void meta_window_update_placement_rule (MetaWindow *window, MetaPlacementRule *rule) {
  window->placement = rule->offset;
  record (window, 4, rule->offset);
}

static gboolean has_receipt (Fixture *fixture) {
  return fixture->original ? fixture->pending_repositioned :
    gr8_popup_reposition_receipt_get (&fixture->reposition_receipt, NULL);
}

static void xdg_popup_send_repositioned (Fixture *resource, uint32_t token) {
  g_assert_true (has_receipt (resource));
  record (resource, 5, token);
  if (resource->original) {
    resource->pending_reposition_token = 42;
    resource->pending_repositioned = TRUE;
  } else {
    gr8_popup_reposition_receipt_store (&resource->reposition_receipt, 42);
  }
}

static void xdg_popup_send_configure (Fixture *resource, int x, int y, int width, int height) {
  g_assert_false (has_receipt (resource));
  record (resource, 6, x);
}

static void meta_wayland_xdg_surface_send_configure (Fixture *surface, Configuration *configuration) {
  record (surface, 7, 0);
}
"#;

const DRIVER: &str = r#"
void run_reposition_fixture (int original, const Step steps[8], Event traces[8][4]) {
  Fixture fixture = { .original = original };
  Configuration configuration = { 72, 56, 1 };
  void (*store) (MetaWaylandTransaction *, MetaWaylandSurface *, void *, uint32_t) = original ? reference_store : port_store;
  void (*clear) (MetaWaylandSurfaceState *) = original ? reference_clear : port_clear;
  void (*merge) (MetaWaylandSurfaceState *, MetaWaylandSurfaceState *) = original ? reference_merge : port_merge;
  void (*apply) (Fixture *, MetaWaylandSurfaceState *) = original ? reference_apply : port_apply;
  void (*send) (Fixture *, Configuration *, int, int) = original ? reference_send : port_send;
  active = &fixture;
  fixture.parent_surface = &fixture;
  fixture.resource = &fixture;
  if (!original) {
    gr8_pending_popup_reposition_init (&fixture.from.storage.popup_reposition);
    gr8_pending_popup_reposition_init (&fixture.to.storage.popup_reposition);
    gr8_popup_reposition_receipt_init (&fixture.reposition_receipt);
  }
  for (guint i = 0; i < 8; i++) {
    Step step = steps[i];
    fixture.events = traces[i];
    fixture.index = 0;
    switch (step.operation) {
    case 0:
    case 1: {
      MetaWaylandXdgPositioner *new_positioner = g_new (MetaWaylandXdgPositioner, 1);
      *new_positioner = step.placement;
      store (step.operation == 0 ? &fixture.from : &fixture.to,
             &fixture, new_positioner, step.token);
      break;
    }
    case 2:
      fixture.from.state = &fixture.from.storage;
      fixture.to.state = &fixture.to.storage;
      merge (fixture.from.state, fixture.to.state);
      break;
    case 3: apply (&fixture, &fixture.from.storage); break;
    case 4: apply (&fixture, &fixture.to.storage); break;
    case 5: send (&fixture, &configuration, fixture.placement, 0); break;
    case 6: clear (&fixture.from.storage); break;
    case 7: clear (&fixture.to.storage); break;
    }
  }
  fixture.events = NULL;
  clear (&fixture.from.storage);
  clear (&fixture.to.storage);
  active = NULL;
}
"#;
