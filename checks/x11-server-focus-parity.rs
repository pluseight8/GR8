// SPDX-License-Identifier: GPL-2.0-or-later

//! Compare the X11 focus handshake with archived Mutter C.

use std::{
    cell::Cell,
    ffi::{CStr, CString, c_int, c_ulong, c_void},
    fs, mem,
    path::Path,
    process::Command,
    ptr,
};

mod focus {
    include!("../mutter/src/x11/server-focus.rs");

    pub fn snapshot(state_owner: &X11Focus) -> [c_ulong; 6] {
        let state = state_owner.state.get();
        [
            // SAFETY: This fixture owns the initialized backend state.
            unsafe { gr8_x11_focus_window(state_owner) },
            state.requested_serial,
            state.observed_window,
            state.observed_serial,
            state.requested_by_us.into(),
            state.dispatching_observation.into(),
        ]
    }
}

type Object = *mut c_void;
type Reserve = unsafe extern "C" fn(Object, c_ulong, u32) -> c_ulong;
type Apply = unsafe extern "C" fn(Object, Object);
type Request = unsafe extern "C" fn(Object, c_ulong, u32, Reserve) -> c_ulong;
type Observe = unsafe extern "C" fn(Object, c_ulong, c_ulong, Apply) -> c_int;
type Recovery = unsafe extern "C" fn(Object, c_ulong, *mut c_ulong) -> c_int;

#[link(name = "dl")]
unsafe extern "C" {
    fn dlopen(name: *const std::ffi::c_char, flags: c_int) -> Object;
    fn dlsym(handle: Object, name: *const std::ffi::c_char) -> Object;
    fn dlclose(handle: Object) -> c_int;
}

const PIN: &str = "9134e3a5869ce232bf95b77519005865747ba603";
const STEPS: usize = 4096;

fn source(path: &str) -> String {
    let output = Command::new("git")
        .args(["show", &format!("{PIN}:{path}")])
        .output()
        .expect("read archived Mutter");
    assert!(output.status.success());
    String::from_utf8(output.stdout).expect("UTF-8 C source")
}

fn extract<'a>(source: &'a str, begin: &str, end: &str) -> &'a str {
    let start = source.find(begin).expect("start of archived C function");
    let finish = source[start..]
        .find(end)
        .expect("end of archived C function");
    &source[start..start + finish]
}

fn original() -> CString {
    let display = source("src/x11/meta-x11-display.c");
    let events = source("src/x11/events.c");
    let record = extract(
        &display,
        "void\nmeta_x11_display_update_focus_window (",
        "\nstatic void\nmeta_x11_display_set_input_focus_internal",
    );
    let choose = extract(
        &display,
        "  if (x11_display->is_server_focus)\n",
        "\n}\n\nstatic MetaX11DisplayLogicalMonitorData",
    );
    let observe = extract(
        &events,
        "  if (event->evtype == XI_FocusIn)\n",
        "\n}\n\nstatic gboolean",
    );
    let recover = extract(
        &events,
        "x11_display->focused_by_us &&\n      event->xany.serial > x11_display->focus_serial",
        " &&\n      display->focus_window",
    );

    let directory = Path::new("build/x11-server-focus-parity");
    fs::create_dir_all(directory).expect("create fixture directory");
    let source = directory.join("reference.c");
    let loaded = directory.join("reference.so");

    fs::write(&source, format!(r#"
#include <assert.h>
#include <stddef.h>
#include <stdint.h>
typedef unsigned long Window, gulong;
typedef int gboolean;
typedef struct Display {{
    gulong focus_xwindow, focus_serial, server_focus_window, server_focus_serial;
    gulong focused_by_us, is_server_focus;
}} MetaX11Display;
typedef struct {{ int evtype, detail; gulong event; }} FocusEvent;
typedef struct {{ struct {{ gulong serial; }} xany; }} XEvent;
typedef gulong (*Reserve)(void *, Window, uint32_t);
typedef void (*Apply)(void *, void *);
static gulong wire_serial;
static Apply apply;
#define None 0
#define TRUE 1
#define FALSE 0
#define XI_FocusIn 1
#define XI_FocusOut 2
#define XINotifyInferior 3
#define g_assert_not_reached() assert(0)
#define meta_topic(...)
#define mtk_x11_error_trap_push(...)
#define mtk_x11_error_trap_pop(...)
#define XNextRequest(display) wire_serial
#define meta_x11_display_set_input_focus_internal(display, xwindow, timestamp) wire_serial = reserve(display, xwindow, timestamp)
#define meta_display_get_current_time_roundtrip(...) 0
static void meta_x11_display_update_active_window_hint(MetaX11Display *display) {{}}
static void meta_display_set_input_focus(MetaX11Display *display, void *target, uint32_t timestamp) {{ apply(display, target); }}
{record}
gulong request(MetaX11Display *x11_display, Window xwindow, uint32_t timestamp, Reserve reserve) {{
    gulong previous = x11_display->focus_xwindow;
    gulong serial;
{choose}
    return previous;
}}
gboolean observe(MetaX11Display *x11_display, Window xwindow, gulong serial, Apply callback) {{
    FocusEvent storage = {{ xwindow ? XI_FocusIn : XI_FocusOut, 0, xwindow }};
    FocusEvent *event = &storage;
    MetaX11Display *display = x11_display;
    void *window = (void *)xwindow;
    void *focus_window;
    apply = callback;
{observe}
}}
gboolean recover(MetaX11Display *x11_display, gulong serial, Window *observed) {{
    XEvent storage = {{ .xany.serial = serial }};
    XEvent *event = &storage;
    if ({recover}) {{
        *observed = x11_display->server_focus_window;
        return TRUE;
    }}
    return FALSE;
}}
"#)).expect("write fixture");
    let status = Command::new(std::env::var_os("CC").unwrap_or_else(|| "cc".into()))
        .args(["-std=c17", "-shared", "-fPIC", "-Wl,-z,defs"])
        .arg(&source)
        .arg("-o")
        .arg(&loaded)
        .status()
        .expect("compile archived source");
    assert!(status.success());
    CString::new(loaded.as_os_str().as_encoded_bytes()).expect("fixture pathname")
}

#[derive(Clone, Copy)]
struct Api {
    request: Request,
    observe: Observe,
    recovery: Recovery,
}

std::thread_local! {
    static API: Cell<Option<Api>> = const { Cell::new(None) };
    static WIRE_SERIAL: Cell<c_ulong> = const { Cell::new(0) };
    static NATIVE_REQUESTS: Cell<u32> = const { Cell::new(0) };
    static APPLICATIONS: Cell<u32> = const { Cell::new(0) };
}

unsafe extern "C" fn reserve(_: Object, _: c_ulong, _: u32) -> c_ulong {
    NATIVE_REQUESTS.set(NATIVE_REQUESTS.get() + 1);
    WIRE_SERIAL.get()
}

unsafe extern "C" fn apply(display: Object, target: Object) {
    APPLICATIONS.set(APPLICATIONS.get() + 1);
    let api = API.get().expect("active fixture");
    // SAFETY: The tested display and callbacks stay pinned through this
    // synchronous simulated native focus publication.
    unsafe {
        // Nest a server notification before issuing the outer request.
        // Its callback uses a different XID and cannot recurse again.
        if target.addr() == 17 {
            (api.observe)(display, 7, WIRE_SERIAL.get(), apply);
        }
        (api.request)(display, target.addr() as c_ulong, 0, reserve);
    }
}

unsafe extern "C" fn request(
    display: Object,
    window: c_ulong,
    timestamp: u32,
    native: Reserve,
) -> c_ulong {
    // SAFETY: The fixture owns the initialized state and its native mock.
    unsafe { focus::gr8_x11_focus_request(display.cast(), display, window, timestamp, native) }
}

unsafe extern "C" fn observe(
    display: Object,
    window: c_ulong,
    serial: c_ulong,
    callback: Apply,
) -> c_int {
    // SAFETY: The fixture pins the state across this mocked native effect.
    unsafe {
        let state = display.cast();
        let accepted = focus::gr8_x11_focus_observe(state, window, serial);
        if accepted != 0 {
            focus::gr8_x11_focus_apply_observed(state, display, window as Object, callback);
        }
        accepted
    }
}

unsafe extern "C" fn recover(display: Object, serial: c_ulong, observed: *mut c_ulong) -> c_int {
    // SAFETY: The state is live and the output is a writable XID.
    unsafe { focus::gr8_x11_focus_try_recovery(display.cast(), serial, observed) }
}

#[derive(Debug, PartialEq, Eq)]
struct Trace {
    state: [c_ulong; 6],
    result: c_ulong,
    recovery: c_ulong,
    native_requests: u32,
    applications: u32,
}

fn exercise(api: Api, display: Object, snapshot: impl Fn() -> [c_ulong; 6]) -> Vec<Trace> {
    API.set(Some(api));
    NATIVE_REQUESTS.set(0);
    APPLICATIONS.set(0);
    let mut trace = Vec::new();
    let mut seed = 0x37a5_014d_u32;
    for index in 0..STEPS {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let xid = c_ulong::from(seed % 19);
        let serial = match index % 7 {
            0 => c_ulong::MAX,
            1 => 0,
            2 => snapshot()[1],
            3 => snapshot()[1].wrapping_add(1),
            _ => c_ulong::from(seed >> 18),
        };
        WIRE_SERIAL.set(serial);
        let mut recovery = 0;
        // SAFETY: The native-shaped fixture callbacks and display remain live
        // inside this deterministic dispatch sequence.
        let result = unsafe {
            match seed >> 27 {
                0..=9 => (api.request)(display, xid, seed, reserve),
                10..=25 => (api.observe)(display, xid, serial, apply) as c_ulong,
                _ => (api.recovery)(display, serial, &mut recovery) as c_ulong,
            }
        };
        trace.push(Trace {
            state: snapshot(),
            result,
            recovery,
            native_requests: NATIVE_REQUESTS.get(),
            applications: APPLICATIONS.get(),
        });
    }
    API.set(None);
    trace
}

fn main() {
    let native = original();
    // SAFETY: Each generated C symbol has the fixture ABI and its handle is
    // retained until the sequence finishes. Rust's state is initialized.
    let (expected, actual) = unsafe {
        let library = dlopen(native.as_ptr(), 2);
        assert!(!library.is_null());
        let symbol = |name: &CStr| {
            let address = dlsym(library, name.as_ptr());
            assert!(!address.is_null(), "missing {name:?}");
            address
        };
        let mut archived = [0 as c_ulong; 6];
        let display = ptr::from_mut(&mut archived).cast();
        let expected = exercise(
            Api {
                request: mem::transmute::<Object, Request>(symbol(c"request")),
                observe: mem::transmute::<Object, Observe>(symbol(c"observe")),
                recovery: mem::transmute::<Object, Recovery>(symbol(c"recover")),
            },
            display,
            || *display.cast::<[c_ulong; 6]>(),
        );
        assert_eq!(dlclose(library), 0);
        let mut rust = mem::MaybeUninit::uninit();
        focus::gr8_x11_focus_init(rust.as_mut_ptr());
        let state = rust.assume_init();
        let actual = exercise(
            Api {
                request,
                observe,
                recovery: recover,
            },
            ptr::from_ref(&state).cast_mut().cast(),
            || focus::snapshot(&state),
        );
        (expected, actual)
    };
    for (index, (expected, actual)) in expected.iter().zip(actual).enumerate() {
        assert_eq!(*expected, actual, "transaction {index}");
    }
    let final_state = expected.last().unwrap();
    println!(
        "{STEPS} archived focus transactions, {} native requests and {} server notifications",
        final_state.native_requests, final_state.applications
    );
}
