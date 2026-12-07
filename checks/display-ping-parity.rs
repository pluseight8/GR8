// SPDX-License-Identifier: GPL-2.0-or-later

//! Compare pending ping selection and timer ordering with archived Mutter C.

use std::{
    cell::RefCell,
    collections::BTreeMap,
    ffi::{CString, c_char, c_int, c_uint, c_void},
    fs, mem,
    path::Path,
    process::Command,
    ptr,
};

#[path = "../mutter/src/core/display-pings.rs"]
mod pings;

use pings::{
    PingConflict, PingServices, gr8_display_pings_begin, gr8_display_pings_free,
    gr8_display_pings_new, gr8_display_pings_pong, gr8_display_pings_remove_window,
};

const REFERENCE: &str = "9134e3a5869ce232bf95b77519005865747ba603";
const STEPS: usize = 4096;
type Object = *mut c_void;
type Timer = (unsafe extern "C" fn(Object) -> c_int, Object);
type Register = unsafe extern "C" fn(Object, u32);
type Pong = unsafe extern "C" fn(Object, u32);
type Remove = unsafe extern "C" fn(Object, Object);

#[link(name = "dl")]
unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> Object;
    fn dlsym(handle: Object, name: *const c_char) -> Object;
    fn dlclose(handle: Object) -> c_int;
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Window {
    display: Object,
    desc: *const c_char,
    events_during_ping: c_uint,
    identity: c_uint,
}

#[derive(Debug, PartialEq, Eq)]
enum Effect {
    Schedule(u32, u32),
    Remove(u32),
    Send(u32, u32),
    Alive(u32, bool),
    Dialog(u32),
}

#[derive(Default)]
struct Fixture {
    clock: u32,
    timers: BTreeMap<u32, Timer>,
    effects: Vec<Effect>,
}

std::thread_local! {
    static FIXTURE: RefCell<Fixture> = RefCell::new(Fixture::default());
}

unsafe extern "C" fn schedule(
    interval: c_uint,
    callback: unsafe extern "C" fn(Object) -> c_int,
    data: Object,
) -> c_uint {
    FIXTURE.with_borrow_mut(|fixture| {
        fixture.clock += 1;
        fixture.timers.insert(fixture.clock, (callback, data));
        fixture
            .effects
            .push(Effect::Schedule(fixture.clock, interval));
        fixture.clock
    })
}

unsafe extern "C" fn remove(id: c_uint) -> c_int {
    FIXTURE.with_borrow_mut(|fixture| {
        assert!(fixture.timers.remove(&id).is_some());
        fixture.effects.push(Effect::Remove(id));
    });
    1
}

unsafe extern "C" fn retain(object: Object) -> Object {
    object
}
unsafe extern "C" fn release(_: Object) {}

unsafe extern "C" fn observe(window: Object, kind: c_uint, value: c_uint) {
    // SAFETY: Both implementations pass a pointer to a live fixture Window.
    let identity = unsafe { (*window.cast::<Window>()).identity };
    let effect = match kind {
        0 => Effect::Send(identity, value),
        1 => Effect::Alive(identity, value != 0),
        2 => Effect::Dialog(identity),
        _ => unreachable!(),
    };
    FIXTURE.with_borrow_mut(|fixture| fixture.effects.push(effect));
}

unsafe extern "C" fn finish(window: Object, serial: c_uint, alive: c_int) {
    // SAFETY: The owner holds the fixture window through publication.
    unsafe { observe(window, 1, (alive != 0).into()) };
    if alive == 0 {
        // SAFETY: The fixture windows are live for the complete transaction.
        unsafe { observe(window, 2, serial) };
    }
}

static SERVICES: PingServices = PingServices {
    schedule,
    remove,
    retain,
    release,
    finish,
};

fn section<'a>(source: &'a str, start: &str, end: &str) -> &'a str {
    let from = source.find(start).expect("start of archived C section");
    let length = source[from..].find(end).expect("end of archived C section");
    &source[from..from + length]
}

fn reference() -> CString {
    let archive = Command::new("git")
        .args(["show", &format!("{REFERENCE}:src/core/display.c")])
        .output()
        .expect("read archived Mutter");
    assert!(archive.status.success());
    let archive = String::from_utf8(archive.stdout).expect("UTF-8 C source");
    let registration = section(
        &archive,
        "typedef struct\n{\n  MetaWindow *window;\n  guint32     serial;",
        "} MetaPingData;",
    );
    let cancel = section(
        &archive,
        "static void\nping_data_free (",
        "\nstatic MetaCompositor *",
    );
    let transactions = section(
        &archive,
        "static gboolean\nmeta_display_ping_timeout (",
        "\nstatic gboolean\nin_tab_chain",
    );
    let directory = Path::new("build/display-ping-parity");
    fs::create_dir_all(directory).expect("create fixture directory");
    let source = directory.join("reference.c");
    let output = directory.join("reference.so");

    fs::write(&source, format!(r#"
#include <glib.h>
#include <stdint.h>
typedef struct {{ GSList *pending_pings; }} MetaDisplay;
typedef struct {{
    MetaDisplay *display;
    const char *desc;
    unsigned events_during_ping;
    unsigned identity;
}} MetaWindow;
static guint (*mtk_timeout_add)(guint, GSourceFunc, gpointer);
static gboolean (*mtk_source_remove)(guint);
static void (*observe)(MetaWindow *, guint, guint);
static void mtk_source_set_name_by_id(guint id, const char *name) {{}}
static guint meta_prefs_get_check_alive_timeout(void) {{ return 19; }}
static gboolean meta_window_can_ping(MetaWindow *window) {{ return TRUE; }}
static void meta_window_set_alive(MetaWindow *window, gboolean alive) {{ observe(window, 1, alive); }}
static void meta_window_show_close_dialog(MetaWindow *window) {{ observe(window, 2, 0); }}
static void send_ping(MetaWindow *window, guint32 serial) {{ observe(window, 0, serial); }}
static struct {{ void (*ping)(MetaWindow *, guint32); }} klass = {{ send_ping }};
#define META_WINDOW_GET_CLASS(window) (&klass)
#define meta_topic(...)
{registration}}} MetaPingData;
{cancel}
{transactions}
void init(guint (*schedule)(guint, GSourceFunc, gpointer), gboolean (*remove)(guint), void (*log)(MetaWindow *, guint, guint)) {{
    mtk_timeout_add = schedule;
    mtk_source_remove = remove;
    observe = log;
}}
"#)).expect("write fixture");

    let flags = Command::new("pkg-config")
        .args(["--cflags", "--libs", "glib-2.0"])
        .output()
        .expect("query GLib");
    assert!(flags.status.success());
    let flags = std::str::from_utf8(&flags.stdout).expect("UTF-8 pkg-config output");

    let status = Command::new(std::env::var_os("CC").unwrap_or_else(|| "cc".into()))
        .args(["-std=c17", "-shared", "-fPIC", "-Wl,-z,defs"])
        .arg(&source)
        .arg("-o")
        .arg(&output)
        .args(flags.split_whitespace())
        .status()
        .expect("compile original C");
    assert!(status.success());
    CString::new(output.as_os_str().as_encoded_bytes()).expect("fixture pathname")
}

fn run(
    mut register: impl FnMut(Object, u32),
    mut pong: impl FnMut(u32),
    mut cancel: impl FnMut(Object),
    display: Object,
) -> Vec<Effect> {
    FIXTURE.with_borrow_mut(|fixture| *fixture = Fixture::default());
    let mut windows = [Window {
        display,
        desc: c"fixture window".as_ptr(),
        events_during_ping: 0,
        identity: 0,
    }; 9];
    for (index, window) in windows.iter_mut().enumerate() {
        window.identity = index as u32;
    }

    let mut seed = 0xc535_babd_u32;
    for _ in 0..STEPS {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let serial = 1 + ((seed >> 14) % 17);
        let window = ptr::from_mut(&mut windows[((seed >> 8) as usize) % 9]).cast();
        match seed % 7 {
            0 | 1 | 2 | 3 => register(window, serial),
            4 => pong(serial),
            5 => cancel(window),
            6 => {
                let active = FIXTURE.with_borrow(|fixture| {
                    let count = fixture.timers.len();
                    fixture
                        .timers
                        .iter()
                        .nth(((seed >> 16) as usize) % count.max(1))
                        .map(|(&id, &timer)| (id, timer))
                });
                if let Some((id, (callback, data))) = active {
                    // SAFETY: The fixture timer remains attached until its callback runs.
                    unsafe { assert_eq!(callback(data), 0) };
                    FIXTURE
                        .with_borrow_mut(|fixture| assert!(fixture.timers.remove(&id).is_some()));
                }
            }
            _ => unreachable!(),
        }
    }
    for window in &mut windows {
        cancel(ptr::from_mut(window).cast());
    }
    FIXTURE.with_borrow_mut(|fixture| {
        assert!(fixture.timers.is_empty());
        mem::take(&mut fixture.effects)
    })
}

fn main() {
    let reference = reference();
    // SAFETY: The generated shared object has the exact fixture ABI below and
    // remains loaded through all callback executions. Fixture pointers are live.
    let (expected, actual) = unsafe {
        let handle = dlopen(reference.as_ptr(), 2);
        assert!(!handle.is_null());
        let symbol = |name: &std::ffi::CStr| {
            let address = dlsym(handle, name.as_ptr());
            assert!(!address.is_null(), "missing {name:?}");
            address
        };
        let init: unsafe extern "C" fn(
            unsafe extern "C" fn(c_uint, unsafe extern "C" fn(Object) -> c_int, Object) -> c_uint,
            unsafe extern "C" fn(c_uint) -> c_int,
            unsafe extern "C" fn(Object, c_uint, c_uint),
        ) = mem::transmute(symbol(c"init"));
        let register: Register = mem::transmute(symbol(c"meta_display_ping_window"));
        let pong: Pong = mem::transmute(symbol(c"meta_display_pong_for_serial"));
        let cancel: Remove =
            mem::transmute(symbol(c"meta_display_remove_pending_pings_for_window"));
        init(schedule, remove, observe);

        let mut list: Object = ptr::null_mut();
        let display = ptr::from_mut(&mut list).cast();
        let expected = run(
            |window, serial| register(window, serial),
            |serial| pong(display, serial),
            |window| cancel(display, window),
            display,
        );
        assert!(list.is_null());
        assert_eq!(dlclose(handle), 0);

        let owner = gr8_display_pings_new(display, &SERVICES);
        let actual = run(
            |window, serial| {
                let conflict = gr8_display_pings_begin(owner, window, serial, 19);
                if conflict == PingConflict::default() {
                    observe(window, 0, serial);
                }
            },
            |serial| gr8_display_pings_pong(owner, serial),
            |window| gr8_display_pings_remove_window(owner, window),
            display,
        );
        gr8_display_pings_free(owner);
        (expected, actual)
    };
    assert_eq!(expected.len(), actual.len());
    for (index, (expected, actual)) in expected.iter().zip(actual).enumerate() {
        assert_eq!(*expected, actual, "effect {index}");
    }
    println!(
        "{STEPS} pinned C ping operations, {} matching timer and publication effects",
        expected.len()
    );
}
