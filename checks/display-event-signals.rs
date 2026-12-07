// SPDX-License-Identifier: GPL-2.0-or-later

//! Observe the public event clock and native filter lifetime in Mutter.

use std::{
    cell::{Cell, RefCell},
    ffi::{CStr, c_char, c_int, c_uint, c_ulong, c_void},
    fs, mem,
    path::Path,
    ptr,
    time::{Duration, Instant},
};

type Object = *mut c_void;
type Filter = unsafe extern "C" fn(Object, Object, Object) -> c_int;
type Destroy = unsafe extern "C" fn(Object);

const X_READY: &str = "/run/test/gr8-event-x11-ready";
const X_OBSERVED: &str = "/run/test/gr8-event-x11-observed";
const X_FINISHED: &str = "/run/test/gr8-event-x11-finished";

#[repr(C)]
struct List {
    data: Object,
    next: *mut List,
    prev: *mut List,
}

#[link(name = "dl")]
unsafe extern "C" {
    fn dlsym(handle: Object, name: *const c_char) -> Object;
}

#[link(name = "glib-2.0")]
unsafe extern "C" {
    fn g_get_monotonic_time() -> i64;
    fn g_list_free(list: *mut List);
    fn g_timeout_add(
        interval: c_uint,
        callback: unsafe extern "C" fn(Object) -> c_int,
        data: Object,
    ) -> c_uint;
}

#[link(name = "gobject-2.0")]
unsafe extern "C" {
    fn g_object_ref(object: Object) -> Object;
    fn g_object_unref(object: Object);
    fn g_signal_connect_data(
        object: Object,
        signal: *const c_char,
        handler: *const c_void,
        data: Object,
        destroy: Option<unsafe extern "C" fn(Object, Object)>,
        flags: c_uint,
    ) -> c_ulong;
    fn g_signal_handler_disconnect(object: Object, handler: c_ulong);
}

unsafe fn symbol(handle: Object, name: &CStr) -> Object {
    // SAFETY: The lookup takes an accessible, terminated name and dl handle.
    let address = unsafe { dlsym(handle, name.as_ptr()) };
    assert!(!address.is_null(), "missing {name:?}");
    address
}

const NEXT: Object = (-1_isize) as Object;
type AddFilter = unsafe extern "C" fn(Object, Filter, Option<Destroy>, Object) -> c_uint;
type RemoveFilter = unsafe extern "C" fn(c_uint);

std::thread_local! {
    static FILTERS: RefCell<Vec<(c_uint, Object)>> = const { RefCell::new(Vec::new()) };
    static EXPECTED_FILTER: Cell<Option<c_uint>> = const { Cell::new(None) };
    static REMOVED: Cell<bool> = const { Cell::new(false) };
}

/// # Safety
///
/// Native hook arguments match Clutter's existing event registration ABI.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn clutter_event_add_filter(
    stage: Object,
    callback: Filter,
    destroy: Option<Destroy>,
    data: Object,
) -> c_uint {
    // SAFETY: The original Clutter function accepts exactly these arguments.
    let add: AddFilter = unsafe { mem::transmute(symbol(NEXT, c"clutter_event_add_filter")) };
    // SAFETY: The hook forwards all callback arguments unchanged.
    let id = unsafe { add(stage, callback, destroy, data) };
    FILTERS.with_borrow_mut(|filters| filters.push((id, data)));
    id
}

/// # Safety
///
/// Native hook uses the existing Clutter filter ID.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn clutter_event_remove_filter(id: c_uint) {
    // SAFETY: The original Clutter function accepts the live native filter ID.
    let remove: RemoveFilter =
        unsafe { mem::transmute(symbol(NEXT, c"clutter_event_remove_filter")) };
    // SAFETY: Forward the original filter removal with unchanged inputs.
    unsafe { remove(id) };
    if EXPECTED_FILTER.get() == Some(id) {
        assert!(!REMOVED.replace(true));
        println!("display filter removed once");
    }
}

type Start = unsafe extern "C" fn(Object, *mut Object) -> c_int;
type ObjectFrom = unsafe extern "C" fn(Object) -> Object;
type ListWindows = unsafe extern "C" fn(Object) -> *mut List;
type Title = unsafe extern "C" fn(Object) -> *const c_char;
type ReadTime = unsafe extern "C" fn(Object) -> c_uint;
type GetDevice = unsafe extern "C" fn(Object, c_int) -> Object;
type Key = unsafe extern "C" fn(Object, u64, c_uint, c_int);
type Bind = unsafe extern "C" fn(Object, *const c_char, c_uint) -> c_uint;
type Unbind = unsafe extern "C" fn(Object, c_uint) -> c_int;
type Stop = unsafe extern "C" fn(Object);

macro_rules! api {
    ($($name:ident: $signature:ty),* $(,)?) => {
        struct Api { $($name: $signature),* }
        impl Api {
            /// SAFETY: The symbols use the public native Mutter and Clutter ABI.
            unsafe fn load() -> Self {
                Self {
                    $($name: {
                        let name = CStr::from_bytes_with_nul(concat!(stringify!($name), "\0").as_bytes()).unwrap();
                        // SAFETY: Each field specifies the corresponding C ABI.
                        unsafe { mem::transmute::<Object, $signature>(symbol(ptr::null_mut(), name)) }
                    }),*
                }
            }
        }
    };
}

api! {
    meta_context_get_display: ObjectFrom,
    meta_context_get_backend: ObjectFrom,
    meta_backend_get_default_seat: ObjectFrom,
    clutter_seat_create_virtual_device: GetDevice,
    clutter_virtual_input_device_notify_key: Key,
    meta_display_list_all_windows: ListWindows,
    meta_window_get_title: Title,
    meta_display_get_current_time: ReadTime,
    meta_display_grab_accelerator: Bind,
    meta_display_ungrab_accelerator: Unbind,
    meta_context_terminate: Stop,
}

enum Case {
    Clutter {
        device: Object,
        action: c_uint,
        pressed: Cell<bool>,
    },
    X11 {
        window: Cell<Object>,
    },
}

struct Probe {
    context: Object,
    api: Api,
    display: Object,
    case: Case,
    signal: Cell<c_ulong>,
    observed: Cell<bool>,
    created: Instant,
}

unsafe extern "C" fn on_accelerator(
    display: Object,
    action: c_uint,
    _: Object,
    timestamp: c_uint,
    data: Object,
) {
    // SAFETY: The accelerator signal holds the probe while the display is live.
    let probe = unsafe { &*data.cast::<Probe>() };
    let Case::Clutter {
        action: expected, ..
    } = probe.case
    else {
        unreachable!();
    };
    assert_eq!(action, expected);
    assert_ne!(timestamp, 0);
    // SAFETY: This synchronous handler received the live display itself.
    assert_eq!(
        unsafe { (probe.api.meta_display_get_current_time)(display) },
        timestamp
    );
    assert!(!probe.observed.replace(true));
    println!("Clutter active time equals accelerator time");
}

unsafe extern "C" fn on_title(_: Object, _: Object, data: Object) {
    // SAFETY: The observed window and display remain live through the probe.
    let probe = unsafe { &*data.cast::<Probe>() };
    // SAFETY: The property signal runs synchronously inside X11 dispatch.
    let timestamp = unsafe { (probe.api.meta_display_get_current_time)(probe.display) };
    assert_ne!(timestamp, 0);
    assert!(!probe.observed.replace(true));
    fs::write(X_OBSERVED, timestamp.to_string()).expect("publish active X11 time");
}

unsafe fn observe_window(probe: &Probe, data: Object) -> Object {
    // SAFETY: This is a live display. The allocated list is freed below, and
    // individual entries point to borrowed windows owned by Mutter.
    let list = unsafe { (probe.api.meta_display_list_all_windows)(probe.display) };
    let mut node = list;
    let mut window = ptr::null_mut();
    // SAFETY: The native list is well formed, and found windows are pinned.
    unsafe {
        while let Some(next) = node.as_ref() {
            let title = (probe.api.meta_window_get_title)(next.data);
            if !title.is_null() && CStr::from_ptr(title) == c"GR8 Event Probe" {
                window = g_object_ref(next.data);
                let signal = g_signal_connect_data(
                    window,
                    c"notify::title".as_ptr(),
                    on_title as *const c_void,
                    data,
                    None,
                    0,
                );
                probe.signal.set(signal);
                break;
            }
            node = next.next;
        }
        g_list_free(list);
    }
    window
}

unsafe extern "C" fn step(data: Object) -> c_int {
    // SAFETY: The main context owns the probe until this callback completes.
    let probe = unsafe { &*data.cast::<Probe>() };
    assert!(
        probe.created.elapsed() < Duration::from_secs(8),
        "missing native event"
    );
    // SAFETY: This main-loop source is outside the active event dispatch.
    assert_eq!(
        unsafe { (probe.api.meta_display_get_current_time)(probe.display) },
        0
    );

    match &probe.case {
        Case::Clutter {
            device, pressed, ..
        } if !pressed.replace(true) => {
            // SAFETY: The live virtual keyboard only belongs to this private seat.
            unsafe {
                let timestamp = g_get_monotonic_time().try_into().unwrap();
                (probe.api.clutter_virtual_input_device_notify_key)(*device, timestamp, 67, 1); // KEY_F9
                (probe.api.clutter_virtual_input_device_notify_key)(*device, timestamp, 67, 0);
            }
            return 1;
        }
        Case::X11 { window } if window.get().is_null() => {
            // SAFETY: The active display and probe remain alive through this search.
            let observed = unsafe { observe_window(probe, data) };
            if !observed.is_null() {
                window.set(observed);
                fs::write(X_READY, []).expect("publish X11 observer readiness");
            }
            return 1;
        }
        Case::X11 { .. } if !Path::new(X_FINISHED).exists() => return 1,
        _ if !probe.observed.get() => return 1,
        _ => {}
    }

    println!("outside input dispatch time=0");
    // SAFETY: Remove all probe connections and release its native references
    // before stopping the context and reclaiming callback data.
    unsafe {
        match &probe.case {
            Case::Clutter { device, action, .. } => {
                g_signal_handler_disconnect(probe.display, probe.signal.get());
                assert_ne!(
                    (probe.api.meta_display_ungrab_accelerator)(probe.display, *action),
                    0
                );
                g_object_unref(*device);
            }
            Case::X11 { window } => {
                g_signal_handler_disconnect(window.get(), probe.signal.get());
                g_object_unref(window.get());
            }
        }
        (probe.api.meta_context_terminate)(probe.context);
        drop(Box::from_raw(data.cast::<Probe>()));
    }
    0
}

/// # Safety
///
/// Called with the live Mutter context and GError result pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn meta_context_start(context: Object, error: *mut Object) -> c_int {
    // SAFETY: Forward public startup before observing its private test display.
    unsafe {
        let start: Start = mem::transmute(symbol(NEXT, c"meta_context_start"));
        let started = start(context, error);
        let Ok(mode) = std::env::var("GR8_DISPLAY_EVENT_TEST") else {
            return started;
        };
        if started == 0 {
            return started;
        }
        assert_eq!(std::env::var("XDG_RUNTIME_DIR").as_deref(), Ok("/run/test"));
        assert_eq!(std::env::var("GSETTINGS_BACKEND").as_deref(), Ok("memory"));
        assert_eq!(std::env::var("HOME").as_deref(), Ok("/home/test"));
        assert!(!Path::new("/run/user").exists());
        let api = Api::load();
        let display = (api.meta_context_get_display)(context);
        let filter = FILTERS.with_borrow(|filters| {
            filters
                .iter()
                .find(|(_, data)| *data == display)
                .map(|(id, _)| *id)
        });
        EXPECTED_FILTER.set(Some(filter.expect("registered display event filter")));
        let case = match mode.as_str() {
            "clutter" => {
                let backend = (api.meta_context_get_backend)(context);
                let seat = (api.meta_backend_get_default_seat)(backend);
                let device = (api.clutter_seat_create_virtual_device)(seat, 1); // KEYBOARD_DEVICE
                assert!(!device.is_null());
                let action = (api.meta_display_grab_accelerator)(display, c"F9".as_ptr(), 0);
                assert_ne!(action, 0);
                Case::Clutter {
                    device,
                    action,
                    pressed: Cell::new(false),
                }
            }
            "x11" => Case::X11 {
                window: Cell::new(ptr::null_mut()),
            },
            _ => panic!("unknown event probe mode"),
        };
        let probe = Box::new(Probe {
            api,
            display,
            context,
            case,
            signal: Cell::new(0),
            observed: Cell::new(false),
            created: Instant::now(),
        });
        let data = Box::into_raw(probe);
        if mode == "clutter" {
            let signal = g_signal_connect_data(
                display,
                c"accelerator-activated".as_ptr(),
                on_accelerator as *const c_void,
                data.cast(),
                None,
                0,
            );
            (*data).signal.set(signal);
        }
        g_timeout_add(20, step, data.cast());
        started
    }
}
