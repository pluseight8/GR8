// SPDX-License-Identifier: GPL-2.0-or-later

//! Compare the Rust focus state with the exact former GR8 C storage operations.
//! The Mutter 51.1 display has no focus generation or pending publication slot.

#[path = "../mutter/src/core/display-focus-state.rs"]
mod display_focus_state;

use std::cell::{RefCell, UnsafeCell};
use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::fs;
use std::mem::MaybeUninit;
use std::path::Path;
use std::process::Command;
use std::ptr;

const REFERENCE: &str = "abae1fee673d2125f624f41a1075b347e450de9b:mutter/src/core/display.c";
const SEQUENCES: usize = 512;
const STEPS: usize = 32;

#[repr(C)]
struct Storage([u64; 3]);

type Callback = unsafe extern "C" fn(*mut c_void);

#[derive(Clone, Copy)]
#[repr(C)]
struct Port {
    init: unsafe extern "C" fn(*mut Storage),
    finalize: unsafe extern "C" fn(*mut Storage),
    generation: unsafe extern "C" fn(*const Storage) -> u64,
    begin: unsafe extern "C" fn(*const Storage, *mut u64, *mut c_void, Callback) -> c_int,
    emit: unsafe extern "C" fn(*const Storage, *mut c_void, Callback),
    changed: unsafe extern "C" fn(*const Storage),
    take: unsafe extern "C" fn(*const Storage) -> c_int,
}

// SAFETY: Linux loader ABI and the Rust owner's private C ABI. The probe
// supplies aligned inline storage initialized by the matching implementation.
#[link(name = "dl")]
unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlerror() -> *const c_char;
    fn dlclose(handle: *mut c_void) -> c_int;

    fn gr8_display_focus_state_init(state: *mut Storage);
    fn gr8_display_focus_state_finalize(state: *mut Storage);
    fn gr8_display_focus_state_generation(state: *const Storage) -> u64;
    fn gr8_display_focus_state_begin(
        state: *const Storage,
        generation: *mut u64,
        context: *mut c_void,
        stop: Callback,
    ) -> c_int;
    fn gr8_display_focus_state_set_window(state: *const Storage, window: *mut c_void);
    fn gr8_display_focus_state_take_notification(state: *const Storage) -> c_int;
}

unsafe extern "C" fn rust_emit(state: *const Storage, context: *mut c_void, emit: Callback) {
    // SAFETY: The caller keeps the initialized owner and callback context
    // alive throughout synchronous emission, including nested emissions.
    unsafe { display_focus_state::with_emission(state.cast(), || emit(context)) };
}

unsafe extern "C" fn rust_changed(state: *const Storage) {
    // SAFETY: The probe pins initialized storage. Its owner observes no real windows.
    unsafe { gr8_display_focus_state_set_window(state, ptr::null_mut()) };
}

const RUST: Port = Port {
    init: gr8_display_focus_state_init,
    finalize: gr8_display_focus_state_finalize,
    generation: gr8_display_focus_state_generation,
    begin: gr8_display_focus_state_begin,
    emit: rust_emit,
    changed: rust_changed,
    take: gr8_display_focus_state_take_notification,
};

fn section<'a>(source: &'a str, start: &str, end: &str) -> &'a str {
    let tail = &source[source.find(start).expect(start)..];
    let end = tail[start.len()..].find(end).expect(end) + start.len();
    &tail[..end]
}

fn build_reference() -> CString {
    let output = Command::new("git")
        .args(["show", REFERENCE])
        .output()
        .expect("read reference display state");
    assert!(output.status.success(), "missing {REFERENCE}");
    let source = String::from_utf8(output.stdout).expect("reference UTF-8");
    let effects = source
        .split_once("static guint\napply_display_focus_effect")
        .expect("focus effect application")
        .1;
    let fields = section(
        &source,
        "  guint64 focus_operation;",
        "\n\n  MetaWindow *pointer_window;",
    );
    let read = section(&source, "  return priv->focus_operation;", "\n}");
    let current = section(effects, "focus->generation != priv->focus_operation", " ||");
    let begin = section(
        effects,
        "        if (priv->emitting_focus_window)",
        "\n        display->last_focus_time",
    );
    let emit = section(effects, "        gboolean was_emitting", "\n        break;");
    let changed = section(
        effects,
        "          priv->focus_window_needs_notify = TRUE;",
        "\n",
    );
    let take = section(
        effects,
        "      if (priv->focus_window_needs_notify)",
        "\n          finish_previous_focus",
    );

    let directory = Path::new("build/display-focus-state-parity");
    fs::create_dir_all(directory).expect("create fixture directory");
    let fixture = directory.join("reference.c");
    let library = directory.join("reference.so");
    // Keep callbacks and the aligned storage adapter in the fixture. The
    // private declarations and state transitions come from the old adapter.
    fs::write(
        &fixture,
        format!(
            r#"
#include <stdint.h>

typedef int gboolean;
typedef uint64_t guint64;
#define TRUE 1
#define FALSE 0

typedef struct {{
{fields}
}} State;

typedef void (*Callback) (void *);
_Static_assert (sizeof (State) == 16 && _Alignof (State) == _Alignof (uint64_t),
                "matching inline storage");

static void init (State *priv) {{ *priv = (State) {{ 0 }}; }}
static void finalize (State *priv) {{ (void) priv; }}
static guint64 generation (State *priv) {{ {read} }}

static int
begin (State *priv, guint64 *io, void *display, Callback stop)
{{
  struct {{ guint64 generation; }} local = {{ *io }}, *focus = &local;
  if ({current})
    return FALSE;
#define g_signal_stop_emission(display, ...) stop (display)
{begin}
#undef g_signal_stop_emission
  *io = focus->generation;
  return TRUE;
}}

static void
emit_focus (State *priv, void *display, Callback emit)
{{
#define g_signal_emit(display, ...) emit (display)
{emit}
#undef g_signal_emit
}}

static void changed (State *priv) {{ {changed} }}

static int
take (State *priv)
{{
{take}
          return TRUE;
        }}
  return FALSE;
}}

const struct {{
  void (*init) (State *);
  void (*finalize) (State *);
  guint64 (*generation) (State *);
  int (*begin) (State *, guint64 *, void *, Callback);
  void (*emit) (State *, void *, Callback);
  void (*changed) (State *);
  int (*take) (State *);
}} display_focus_state_reference = {{
  init, finalize, generation, begin, emit_focus, changed, take
}};
"#,
        ),
    )
    .expect("write fixture");
    let compiler = std::env::var_os("CC").unwrap_or_else(|| "cc".into());
    assert!(
        Command::new(compiler)
            .args([
                "-std=c17", "-Wall", "-Wextra", "-Werror", "-fPIC", "-shared"
            ])
            .arg(fixture)
            .arg("-o")
            .arg(&library)
            .status()
            .expect("compile reference fixture")
            .success()
    );
    CString::new(library.as_os_str().as_encoded_bytes()).expect("fixture library path")
}

#[derive(Debug)]
enum Step {
    Begin { stale: bool },
    Emit(Vec<Step>),
    Changed,
    Take,
}

#[derive(Debug, PartialEq, Eq)]
enum Event {
    Begin(bool, u64),
    Enter(u64),
    Stop(u64),
    Take(bool),
}

struct Run {
    state: UnsafeCell<MaybeUninit<Storage>>,
    trace: RefCell<Vec<Event>>,
    port: Port,
}

struct Scope<'a> {
    run: &'a Run,
    steps: &'a [Step],
}

impl Run {
    fn new(port: Port) -> Self {
        let run = Self {
            state: UnsafeCell::new(MaybeUninit::uninit()),
            trace: RefCell::new(Vec::new()),
            port,
        };
        // SAFETY: No existing owner occupies the aligned inline storage.
        unsafe { (port.init)(run.state()) };
        run
    }

    fn state(&self) -> *mut Storage {
        self.state.get().cast()
    }

    fn generation(&self) -> u64 {
        // SAFETY: The owner stays initialized until this run returns.
        unsafe { (self.port.generation)(self.state()) }
    }

    fn execute(&self, steps: &[Step]) {
        for step in steps {
            // SAFETY: The owner and callback scope remain live for each
            // synchronous call. The state and trace use interior mutability.
            unsafe {
                match step {
                    Step::Begin { stale } => {
                        let mut generation = self.generation().wrapping_sub(u64::from(*stale));
                        let current = (self.port.begin)(
                            self.state(),
                            &mut generation,
                            ptr::from_ref(self).cast_mut().cast(),
                            on_stop_emission,
                        );
                        self.trace
                            .borrow_mut()
                            .push(Event::Begin(current != 0, generation));
                    }
                    Step::Emit(steps) => {
                        let scope = Scope { run: self, steps };
                        (self.port.emit)(
                            self.state(),
                            ptr::from_ref(&scope).cast_mut().cast(),
                            emit_enter,
                        );
                    }
                    Step::Changed => (self.port.changed)(self.state()),
                    Step::Take => self
                        .trace
                        .borrow_mut()
                        .push(Event::Take((self.port.take)(self.state()) != 0)),
                }
            }
        }
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        // SAFETY: Finalize the one initialized inline owner exactly once.
        unsafe { (self.port.finalize)(self.state()) };
    }
}

unsafe extern "C" fn emit_enter(data: *mut c_void) {
    // SAFETY: The caller retains the scope until this callback returns.
    let scope = unsafe { &*data.cast::<Scope<'_>>() };
    let run = scope.run;
    run.trace.borrow_mut().push(Event::Enter(run.generation()));
    run.execute(scope.steps);
}

unsafe extern "C" fn on_stop_emission(data: *mut c_void) {
    // SAFETY: The caller retains the active run until this callback returns.
    let run = unsafe { &*data.cast::<Run>() };
    run.trace.borrow_mut().push(Event::Stop(run.generation()));
}

fn run(port: Port, steps: &[Step]) -> (u64, Vec<Event>) {
    let run = Run::new(port);
    run.execute(steps);
    (run.generation(), run.trace.take())
}

struct Generator(u64);

impl Generator {
    fn step(&mut self, depth: usize) -> Step {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        match self.0 % if depth == 0 { 4 } else { 5 } {
            0 => Step::Begin { stale: false },
            1 => Step::Begin { stale: true },
            2 => Step::Changed,
            3 => Step::Take,
            _ => Step::Emit((0..4).map(|_| self.step(depth - 1)).collect()),
        }
    }
}

fn main() {
    let library = build_reference();
    // SAFETY: Open a NUL-terminated library path and retain it through all calls.
    let handle = unsafe { dlopen(library.as_ptr(), 2) };
    if handle.is_null() {
        // SAFETY: Failed dlopen leaves a diagnostic valid until the next call.
        panic!("{}", unsafe { CStr::from_ptr(dlerror()) }.to_string_lossy());
    }
    // SAFETY: Look up a NUL-terminated symbol in the loaded fixture.
    let symbol = unsafe { dlsym(handle, c"display_focus_state_reference".as_ptr()) };
    assert!(!symbol.is_null(), "missing C reference API");
    // SAFETY: The fixture defines this object with the exact C layout of Port.
    let reference = unsafe { *symbol.cast::<Port>() };

    let coalescing = [
        Step::Take,
        Step::Changed,
        Step::Emit(vec![
            Step::Begin { stale: false },
            Step::Changed,
            Step::Take,
        ]),
        Step::Take,
        Step::Begin { stale: false },
    ];
    let expected = vec![
        Event::Take(false),
        Event::Enter(0),
        Event::Stop(0),
        Event::Begin(true, 1),
        Event::Take(true),
        Event::Take(false),
        Event::Begin(true, 2),
    ];
    assert_eq!(run(reference, &coalescing), (2, expected));
    assert_eq!(run(RUST, &coalescing), run(reference, &coalescing));

    let mut random = Generator(0x263e_f54b_92d1_8c37);
    for sequence in 0..SEQUENCES {
        let steps: Vec<_> = (0..STEPS).map(|_| random.step(2)).collect();
        assert_eq!(
            run(RUST, &steps),
            run(reference, &steps),
            "focus state sequence {sequence}: {steps:#?}"
        );
    }
    println!("{SEQUENCES} generated focus-state traces matched the former C owner");

    // SAFETY: All owners and calls have finished before closing the fixture.
    assert_eq!(unsafe { dlclose(handle) }, 0);
}
