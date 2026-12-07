// SPDX-License-Identifier: GPL-2.0-or-later

//! Exercise the real XSync resize timeout using Mutter's normal interactive grab.

use std::{
    cell::Cell,
    ffi::{CStr, c_char, c_int, c_uint, c_ulong, c_void},
    fs, mem,
    path::Path,
    ptr,
    time::{Duration, Instant},
};

type Object = *mut c_void;
type Start = unsafe extern "C" fn(Object, *mut Object) -> c_int;
type ObjectFrom = unsafe extern "C" fn(Object) -> Object;
type Windows = unsafe extern "C" fn(Object) -> *mut List;
type Title = unsafe extern "C" fn(Object) -> *const c_char;
type Focus = unsafe extern "C" fn(Object, c_uint);
type Device = unsafe extern "C" fn(Object, c_int) -> Object;
type Key = unsafe extern "C" fn(Object, u64, c_uint, c_int);
type Rect = unsafe extern "C" fn(Object, *mut Rectangle);
type Resize = unsafe extern "C" fn(Object, c_int, c_int, c_int, c_int, c_int);
type Stop = unsafe extern "C" fn(Object);

const NEXT: Object = (-1_isize) as Object;
const PREFIX: &str = "/run/test/gr8-xsync-resize";

#[repr(C)]
struct Rectangle {
    x: c_int,
    y: c_int,
    width: c_int,
    height: c_int,
}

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
    fn g_main_context_ref_thread_default() -> Object;
    fn g_main_context_unref(context: Object);
    fn g_main_context_find_source_by_id(context: Object, id: c_uint) -> Object;
}

#[link(name = "gobject-2.0")]
unsafe extern "C" {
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

std::thread_local! {
    static TIMER: Cell<c_uint> = const { Cell::new(0) };
    static COUNT: Cell<u32> = const { Cell::new(0) };
}

unsafe fn symbol(handle: Object, name: &CStr) -> Object {
    // SAFETY: The lookup takes an accessible, terminated name and dl handle.
    let address = unsafe { dlsym(handle, name.as_ptr()) };
    assert!(!address.is_null(), "missing {name:?}");
    address
}

/// # Safety
///
/// Called with Mtk's native source ID and a readable, terminated source name.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mtk_source_set_name_by_id(id: c_uint, name: *const c_char) {
    type Name = unsafe extern "C" fn(c_uint, *const c_char);
    // SAFETY: Forward all arguments with the existing Mtk ABI.
    unsafe {
        let set: Name = mem::transmute(symbol(NEXT, c"mtk_source_set_name_by_id"));
        set(id, name);
        if !name.is_null() && CStr::from_ptr(name) == c"[mutter] sync_request_timeout" {
            TIMER.set(id);
            COUNT.set(COUNT.get() + 1);
        }
    }
}

fn timer_live() -> bool {
    let id = TIMER.get();
    // SAFETY: This runs on the timeout's owning compositor thread. The
    // context is retained across lookup, and the borrowed source is not used.
    unsafe {
        let context = g_main_context_ref_thread_default();
        let found = id != 0 && !g_main_context_find_source_by_id(context, id).is_null();
        g_main_context_unref(context);
        found
    }
}

macro_rules! api {
    ($($name:ident: $signature:ty),* $(,)?) => {
        struct Api { $($name: $signature),* }
        impl Api {
            unsafe fn load() -> Self {
                Self {
                    $($name: {
                        let name = CStr::from_bytes_with_nul(concat!(stringify!($name), "\0").as_bytes()).unwrap();
                        // SAFETY: The field uses the native public signature.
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
    clutter_seat_create_virtual_device: Device,
    clutter_virtual_input_device_notify_key: Key,
    meta_display_list_all_windows: Windows,
    meta_window_get_title: Title,
    meta_window_get_compositor_private: ObjectFrom,
    meta_display_get_current_time_roundtrip: FocusTime,
    meta_window_focus: Focus,
    meta_window_get_frame_rect: Rect,
    meta_window_move_resize_frame: Resize,
    meta_context_terminate: Stop,
}

type FocusTime = unsafe extern "C" fn(Object) -> c_uint;

#[derive(Clone, Copy)]
enum Phase {
    Window,
    Grab,
    Ack,
    Feedback,
    Timeout,
    Disabled,
    Recover,
    Close,
    Finish,
}

struct Probe {
    context: Object,
    display: Object,
    keyboard: Object,
    api: Api,
    signal: Cell<c_ulong>,
    grabbed: Cell<bool>,
    thaw_signal: Cell<c_ulong>,
    thaw_before_ack: Cell<bool>,
    phase: Cell<Phase>,
    since: Cell<Instant>,
}

fn read(marker: &str) -> bool {
    Path::new(&format!("{PREFIX}-{marker}")).is_file()
}

fn mark(marker: &str) {
    fs::write(format!("{PREFIX}-{marker}"), []).expect("publish resize probe observation");
}

impl Probe {
    fn phase(&self, phase: Phase) {
        self.phase.set(phase);
        self.since.set(Instant::now());
    }

    fn elapsed(&self) -> Duration {
        self.since.get().elapsed()
    }

    fn window(&self) -> Object {
        let mut window = ptr::null_mut();
        // SAFETY: The live compositor display owns all returned windows.
        // List links belong to the caller. No callback runs in the search.
        unsafe {
            let list = (self.api.meta_display_list_all_windows)(self.display);
            let mut cursor = list;
            while let Some(node) = cursor.as_ref() {
                let title = (self.api.meta_window_get_title)(node.data);
                if !title.is_null() && CStr::from_ptr(title) == c"GR8 XSync Resize" {
                    window = node.data;
                    break;
                }
                cursor = node.next;
            }
            g_list_free(list);
        }
        window
    }

    fn resize(&self, window: Object, grow: c_int) {
        let mut rect = Rectangle {
            x: 0,
            y: 0,
            width: 0,
            height: 0,
        };
        // SAFETY: The probe uses this currently managed test window and a
        // live native rectangle result. The ordinary grab has been started.
        unsafe {
            (self.api.meta_window_get_frame_rect)(window, &mut rect);
            (self.api.meta_window_move_resize_frame)(
                window,
                1,
                rect.x,
                rect.y,
                rect.width + grow,
                rect.height,
            );
        }
    }

    fn begin(&self, window: Object) {
        // SAFETY: The managed window and virtual keyboard are live on this
        // compositor thread. Alt+F8 is the standard keyboard resize action.
        unsafe {
            (self.api.meta_window_focus)(
                window,
                (self.api.meta_display_get_current_time_roundtrip)(self.display),
            );
            let time = g_get_monotonic_time().try_into().unwrap();
            let key = self.api.clutter_virtual_input_device_notify_key;
            key(self.keyboard, time, 56, 1); // KEY_LEFTALT
            key(self.keyboard, time, 66, 1); // KEY_F8
            key(self.keyboard, time, 66, 0);
            key(self.keyboard, time, 56, 0);
        }
    }
}

unsafe extern "C" fn grabbed(_: Object, _: Object, _: c_uint, _: Object, data: Object) {
    // SAFETY: The running probe owns the live connection to the display.
    unsafe { &*data.cast::<Probe>() }.grabbed.set(true);
}

unsafe extern "C" fn thawed(_: Object, data: Object) {
    // SAFETY: The managed window's actor is observed while Probe is live.
    let probe = unsafe { &*data.cast::<Probe>() };
    if matches!(probe.phase.get(), Phase::Ack) && timer_live() {
        probe.thaw_before_ack.set(true);
    }
}

unsafe extern "C" fn step(data: Object) -> c_int {
    // SAFETY: The main context keeps the fixture live through this callback.
    let probe = unsafe { &*data.cast::<Probe>() };
    assert!(
        probe.elapsed() < Duration::from_secs(8),
        "missing XSync resize transition"
    );
    let window = probe.window();

    match probe.phase.get() {
        Phase::Window if !window.is_null() => {
            probe.phase(Phase::Grab);
            probe.begin(window);
        }
        Phase::Grab if probe.grabbed.get() => {
            probe.phase(Phase::Ack);
            // SAFETY: The managed window owns its actor during the probe
            // and the signal is disconnected after its first acknowledgement.
            unsafe {
                let actor = (probe.api.meta_window_get_compositor_private)(window);
                assert!(!actor.is_null());
                let signal = g_signal_connect_data(
                    actor,
                    c"thawed".as_ptr(),
                    thawed as *const c_void,
                    data,
                    None,
                    0,
                );
                probe.thaw_signal.set(signal);
            }
            probe.resize(window, 20);
            assert!(timer_live());
            assert_eq!(COUNT.get(), 1);
        }
        Phase::Ack if read("ack") && !timer_live() => {
            assert!(probe.elapsed() < Duration::from_millis(900));
            assert!(
                probe.thaw_before_ack.get(),
                "thaw must run before cancelling the timeout"
            );
            // SAFETY: The test window is still managed and retains its actor.
            unsafe {
                let actor = (probe.api.meta_window_get_compositor_private)(window);
                g_signal_handler_disconnect(actor, probe.thaw_signal.get());
            }
            println!("XSync acknowledgement published thaw before cancelling the timeout");
            probe.phase(Phase::Feedback);
        }
        Phase::Feedback if read("frame-drawn") => {
            probe.phase(Phase::Timeout);
            probe.resize(window, 20);
            assert!(timer_live());
            assert_eq!(COUNT.get(), 2);
        }
        Phase::Timeout if read("timeout-pending") && !timer_live() => {
            assert!(probe.elapsed() >= Duration::from_millis(950));
            println!("XSync timeout released the pending resize");
            probe.phase(Phase::Disabled);
            probe.resize(window, 20);
            assert!(!timer_live());
            assert_eq!(COUNT.get(), 2);
            mark("expired");
        }
        Phase::Disabled if read("late-ack") => {
            probe.phase(Phase::Recover);
        }
        Phase::Recover if probe.elapsed() >= Duration::from_millis(100) => {
            probe.phase(Phase::Close);
            probe.resize(window, 20);
            assert!(timer_live());
            assert_eq!(COUNT.get(), 3);
            println!("XSync late acknowledgement reenabled synchronization");
        }
        Phase::Close if read("unmapped") && window.is_null() && !timer_live() => {
            assert!(probe.elapsed() < Duration::from_millis(900));
            println!("XSync pending timeout cancelled during window teardown");
            probe.phase(Phase::Finish);
            mark("finished");
        }
        Phase::Finish if read("closed") => {
            // SAFETY: Tear down the fixture before stopping the live context.
            unsafe {
                g_signal_handler_disconnect(probe.display, probe.signal.get());
                g_object_unref(probe.keyboard);
                (probe.api.meta_context_terminate)(probe.context);
                drop(Box::from_raw(data.cast::<Probe>()));
            }
            return 0;
        }
        _ => {}
    }
    1
}

/// # Safety
///
/// Called with the live Mutter context and GError result pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn meta_context_start(context: Object, error: *mut Object) -> c_int {
    // SAFETY: Forward public startup before creating a probe on the test seat.
    unsafe {
        let start: Start = mem::transmute(symbol(NEXT, c"meta_context_start"));
        let started = start(context, error);
        if started == 0 || std::env::var_os("GR8_X11_SYNC_RESIZE_TEST").is_none() {
            return started;
        }
        assert_eq!(std::env::var("XDG_RUNTIME_DIR").as_deref(), Ok("/run/test"));
        assert_eq!(std::env::var("GSETTINGS_BACKEND").as_deref(), Ok("memory"));
        assert_eq!(std::env::var("HOME").as_deref(), Ok("/home/test"));
        let api = Api::load();
        let backend = (api.meta_context_get_backend)(context);
        let seat = (api.meta_backend_get_default_seat)(backend);
        let keyboard = (api.clutter_seat_create_virtual_device)(seat, 1); // KEYBOARD_DEVICE
        assert!(!keyboard.is_null());
        let display = (api.meta_context_get_display)(context);
        let probe = Box::new(Probe {
            context,
            display,
            keyboard,
            api,
            signal: Cell::new(0),
            grabbed: Cell::new(false),
            thaw_signal: Cell::new(0),
            thaw_before_ack: Cell::new(false),
            phase: Cell::new(Phase::Window),
            since: Cell::new(Instant::now()),
        });
        let data = Box::into_raw(probe);
        let signal = g_signal_connect_data(
            display,
            c"grab-op-begin".as_ptr(),
            grabbed as *const c_void,
            data.cast(),
            None,
            0,
        );
        (*data).signal.set(signal);
        g_timeout_add(20, step, data.cast());
        started
    }
}
