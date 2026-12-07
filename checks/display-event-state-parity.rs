// SPDX-License-Identifier: GPL-2.0-or-later

//! Compare event time publication and filter ownership with archived Mutter C.

use std::{
    cell::{Cell, RefCell},
    ffi::{CStr, CString, c_char, c_int, c_uint, c_void},
    fs, mem,
    path::Path,
    process::Command,
    ptr,
};

#[path = "../mutter/src/core/display-event-state.rs"]
mod events;

use events::{
    DisplayEventState, gr8_display_event_dispatch, gr8_display_event_filter_clear,
    gr8_display_event_filter_install, gr8_display_event_state_init, gr8_display_event_time,
    gr8_display_event_time_set,
};

type Object = *mut c_void;
type Read = unsafe extern "C" fn(Object) -> u32;
type Dispatch = unsafe extern "C" fn(Object, u32) -> c_int;
type Install = unsafe extern "C" fn(Object);
type Remove = unsafe extern "C" fn(Object);
type Handle = unsafe extern "C" fn(Object, Object, Object) -> c_int;

#[link(name = "dl")]
unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> Object;
    fn dlsym(handle: Object, name: *const c_char) -> Object;
    fn dlclose(handle: Object) -> c_int;
}

const PIN: &str = "9134e3a5869ce232bf95b77519005865747ba603";
const STEPS: usize = 2048;

fn pinned(path: &str) -> String {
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
    let clutter = pinned("src/core/events.c");
    let x11 = pinned("src/x11/events.c");
    let core = pinned("src/core/display.c");
    let filter = extract(
        &clutter,
        "static gboolean\nevent_callback (",
        "\n}\n\nvoid\nmeta_display_init_events",
    );
    let lifecycle = clutter
        .split_once("void\nmeta_display_init_events (")
        .unwrap()
        .1;
    let get_time = extract(
        &core,
        "guint32\nmeta_display_get_current_time (",
        "\nguint32\nmeta_display_get_current_time_roundtrip",
    );
    let entry = extract(
        &x11,
        "display->current_time = event_get_time (x11_display, event);",
        "\n\n",
    );
    let exit = extract(&x11, "display->current_time = META_CURRENT_TIME;", "\n\n");

    let directory = Path::new("build/display-event-state-parity");
    fs::create_dir_all(directory).expect("create fixture directory");
    let source = directory.join("reference.c");
    let output = directory.join("reference.so");

    fs::write(&source, format!(r#"
#include <stddef.h>
#include <stdint.h>
typedef uint32_t guint32;
typedef int gboolean;
typedef void *gpointer;
typedef struct {{ unsigned current_time; int clutter_event_filter; }} MetaDisplay;
typedef struct {{ uint32_t time; }} ClutterEvent;
typedef void ClutterActor;
#define META_CURRENT_TIME 0
static unsigned (*install)(MetaDisplay *);
static void (*remove_filter)(unsigned);
static int (*handle)(MetaDisplay *, const ClutterEvent *, ClutterActor *);
void init(unsigned (*schedule)(MetaDisplay *), void (*remove)(unsigned),
          int (*callback)(MetaDisplay *, const ClutterEvent *, ClutterActor *)) {{
    install = schedule;
    remove_filter = remove;
    handle = callback;
}}
static uint32_t clutter_event_get_time(const ClutterEvent *event) {{ return event->time; }}
static unsigned clutter_event_add_filter(void *stage, gboolean (*callback)(const ClutterEvent *, ClutterActor *, gpointer), void *notify, MetaDisplay *display) {{ return install(display); }}
static void clutter_event_remove_filter(unsigned id) {{ remove_filter(id); }}
static int meta_display_handle_event(MetaDisplay *display, const ClutterEvent *event, ClutterActor *actor) {{ return handle(display, event, actor); }}
{get_time}
{filter}
}}
void
meta_display_init_events ({lifecycle}
int clutter_input(MetaDisplay *display, uint32_t time) {{
    ClutterEvent event = {{ time }};
    return event_callback(&event, (void *)0x1, display);
}}
#define event_get_time(ignored, event) ((event)->time)
int x11_input(MetaDisplay *display, uint32_t time) {{
    ClutterEvent source = {{ time }};
    const ClutterEvent *event = &source;
    int result = 0;
    if (time == 0)
        goto out;
    {entry}
    result = handle(display, event, (void *)0x2);
  out:
    {exit}
    return result;
}}
"#)).expect("write fixture");

    let status = Command::new(std::env::var_os("CC").unwrap_or_else(|| "cc".into()))
        .args(["-std=c17", "-shared", "-fPIC", "-Wl,-z,defs"])
        .arg(&source)
        .arg("-o")
        .arg(&output)
        .status()
        .expect("compile original C");
    assert!(status.success());
    CString::new(output.as_os_str().as_encoded_bytes()).expect("fixture pathname")
}

#[derive(Debug, PartialEq, Eq)]
enum Effect {
    Install(c_uint),
    Remove(c_uint),
    Read(u32),
    Input {
        protocol: usize,
        event: u32,
        active: u32,
    },
}

#[derive(Clone, Copy)]
struct Api {
    display: Object,
    read: Read,
    clutter: Dispatch,
    x11: Dispatch,
}

std::thread_local! {
    static API: Cell<Option<Api>> = const { Cell::new(None) };
    static NEXT: Cell<c_uint> = const { Cell::new(c_uint::MAX) };
    static EFFECTS: RefCell<Vec<Effect>> = const { RefCell::new(Vec::new()) };
}

unsafe extern "C" fn install(_: Object) -> c_uint {
    let id = NEXT.replace(NEXT.get().wrapping_add(1));
    EFFECTS.with_borrow_mut(|effects| effects.push(Effect::Install(id)));
    id
}

unsafe extern "C" fn remove(id: c_uint) {
    EFFECTS.with_borrow_mut(|effects| effects.push(Effect::Remove(id)));
}

unsafe extern "C" fn handle(display: Object, event: Object, protocol: Object) -> c_int {
    // SAFETY: Both callers pass one readable u32 and the active fixture
    // display. The original C first member is the sample timestamp.
    let time = unsafe { *event.cast::<u32>() };
    let api = API.get().expect("active fixture");
    assert_eq!(api.display, display);
    // SAFETY: The installed API belongs to this live fixture.
    let active = unsafe { (api.read)(display) };
    let protocol = protocol.addr();
    EFFECTS.with_borrow_mut(|effects| {
        effects.push(Effect::Input {
            protocol,
            event: time,
            active,
        })
    });
    if time == 13 {
        // SAFETY: Simulate an existing nested main-loop dispatch, using an
        // ordinary X11 early exit or a delivered Clutter event.
        let result = unsafe {
            if protocol == 1 {
                (api.x11)(display, 0)
            } else {
                (api.clutter)(display, 29)
            }
        };
        // SAFETY: Both event sequences both keep the display live.
        let active = unsafe { (api.read)(display) };
        EFFECTS.with_borrow_mut(|effects| effects.push(Effect::Read(active)));
        return result;
    }
    (time % 2).try_into().unwrap()
}

unsafe extern "C" fn rust_read(display: Object) -> u32 {
    // SAFETY: The fixture owns the initialized aligned Rust store.
    unsafe { gr8_display_event_time(display.cast()) }
}

unsafe extern "C" fn rust_clutter(display: Object, time: u32) -> c_int {
    let mut time = time;
    // SAFETY: Event dispatch has one live display and one u32 event with
    // the same layout as the C fixture's synthetic ClutterEvent.
    unsafe {
        gr8_display_event_dispatch(
            display.cast(),
            time,
            display,
            ptr::from_mut(&mut time).cast(),
            1_usize as Object,
            handle,
        )
    }
}

unsafe extern "C" fn rust_x11(display: Object, time: u32) -> c_int {
    let mut time = time;
    let mut result = 0;
    // SAFETY: This fixture replicates ordinary or early X11 dispatch using
    // the pinned display and borrowed synthetic timestamp.
    unsafe {
        if time != 0 {
            gr8_display_event_time_set(display.cast(), time);
            result = handle(display, ptr::from_mut(&mut time).cast(), 2_usize as Object);
        }
        gr8_display_event_time_set(display.cast(), 0);
    }
    result
}

fn run(api: Api, mut add: impl FnMut(), mut cancel: impl FnMut()) -> Vec<Effect> {
    API.set(Some(api));
    NEXT.set(c_uint::MAX);
    let mut seed = 0x857a_09b9_u32;
    add();
    for index in 0..STEPS {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let time = match index % 8 {
            0 => 0,
            1 => 13,
            2 => u32::MAX,
            _ => seed,
        };
        // SAFETY: The fixture retains and owns the active store and dispatcher.
        let clutter = seed & (1 << 23) == 0;
        let result = unsafe {
            if clutter {
                (api.clutter)(api.display, time)
            } else {
                (api.x11)(api.display, time)
            }
        };
        assert_eq!(
            result,
            if time == 13 {
                if clutter { 0 } else { 1 }
            } else {
                (time & 1) as c_int
            }
        );
        // SAFETY: The display remains live between events.
        let active = unsafe { (api.read)(api.display) };
        EFFECTS.with_borrow_mut(|effects| effects.push(Effect::Read(active)));
        if index % 17 == 0 {
            cancel();
            add();
        }
    }
    cancel();
    API.set(None);
    EFFECTS.with_borrow_mut(mem::take)
}

fn main() {
    let original = original();
    // SAFETY: The generated shared object has the exact fixture ABI. Its
    // handle remains open until all archived C callbacks have returned.
    let (expected, actual) = unsafe {
        let handle = dlopen(original.as_ptr(), 2);
        assert!(!handle.is_null());
        let symbol = |name: &CStr| {
            let address = dlsym(handle, name.as_ptr());
            assert!(!address.is_null(), "missing {name:?}");
            address
        };
        let init: unsafe extern "C" fn(
            unsafe extern "C" fn(Object) -> c_uint,
            unsafe extern "C" fn(c_uint),
            Handle,
        ) = mem::transmute(symbol(c"init"));
        let add: Install = mem::transmute(symbol(c"meta_display_init_events"));
        let cancel: Remove = mem::transmute(symbol(c"meta_display_free_events"));
        init(install, remove, self::handle);
        let mut state = [0_u32; 2];
        let display = ptr::from_mut(&mut state).cast();
        let expected = run(
            Api {
                display,
                read: mem::transmute::<Object, Read>(symbol(c"meta_display_get_current_time")),
                clutter: mem::transmute::<Object, Dispatch>(symbol(c"clutter_input")),
                x11: mem::transmute::<Object, Dispatch>(symbol(c"x11_input")),
            },
            || add(display),
            || cancel(display),
        );
        assert_eq!(dlclose(handle), 0);

        let mut rust_state = mem::MaybeUninit::<DisplayEventState>::uninit();
        let rust = rust_state.as_mut_ptr();
        gr8_display_event_state_init(rust);
        let display = rust.cast();
        let actual = run(
            Api {
                display,
                read: rust_read,
                clutter: rust_clutter,
                x11: rust_x11,
            },
            || gr8_display_event_filter_install(rust, display, install),
            || gr8_display_event_filter_clear(rust, remove),
        );
        (expected, actual)
    };
    assert_eq!(expected.len(), actual.len());
    for (index, (expected, actual)) in expected.iter().zip(actual).enumerate() {
        assert_eq!(*expected, actual, "effect {index}");
    }
    println!(
        "{STEPS} archived input dispatches, {} matching event and filter effects",
        expected.len()
    );
}
