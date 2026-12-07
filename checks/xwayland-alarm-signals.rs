// SPDX-License-Identifier: GPL-2.0-or-later

//! Trace native XSync resources in the isolated compositor process.

use std::ffi::{CStr, c_char, c_int, c_uint, c_ulong, c_void};
use std::fmt;
use std::fs::OpenOptions;
use std::io::Write;
use std::{mem, ptr};

type Object = *mut c_void;

// SAFETY: Linux dynamic loader ABI. The Xlib symbols remain loaded.
#[link(name = "dl")]
unsafe extern "C" {
    fn dlsym(handle: Object, name: *const c_char) -> Object;
}

// SAFETY: Use the public GObject API with a live MetaDisplay instance.
#[link(name = "gobject-2.0")]
unsafe extern "C" {
    fn g_signal_connect_data(
        instance: Object,
        signal: *const c_char,
        callback: unsafe extern "C" fn(Object, Object),
        data: Object,
        destroy: Option<unsafe extern "C" fn(Object, Object)>,
        flags: c_uint,
    ) -> c_ulong;
}

// SAFETY: Xlib supplies a live connection on the compositor thread.
#[link(name = "Xext")]
unsafe extern "C" {
    fn XSyncQueryExtension(display: Object, event: *mut c_int, error: *mut c_int) -> c_int;
}

#[repr(C)]
struct SyncValue {
    hi: i32,
    lo: u32,
}

#[repr(C)]
struct AlarmEvent {
    kind: c_int,
    serial: c_ulong,
    send_event: c_int,
    display: Object,
    alarm: c_ulong,
    counter_value: SyncValue,
    alarm_value: SyncValue,
    time: c_ulong,
    state: c_int,
}

fn trace(message: fmt::Arguments<'_>) {
    println!("xsync {message}");
    let mut output = OpenOptions::new()
        .create(true)
        .append(true)
        .open("/run/test/gr8-xsync-native")
        .expect("open trace in private XDG runtime directory");
    writeln!(output, "{message}").expect("append native trace");
}

// SAFETY: The first field of XEvent is its type. Only read an alarm payload
// once it matches the Sync event type supplied by the owning X11 connection.
unsafe extern "C" fn before_dispatch(_display: Object, event: Object, kind: Object) {
    unsafe {
        if *event.cast::<c_int>() != kind.addr() as c_int {
            return;
        }
        log_alarm_event("event", &*event.cast::<AlarmEvent>());
    }
}

// SAFETY: Mutter calls this hook with a live XSyncAlarmNotifyEvent on misses.
unsafe extern "C" fn fallback(_display: Object, event: *const AlarmEvent, _data: Object) -> c_int {
    log_alarm_event("fallback", unsafe { &*event });
    0
}

fn log_alarm_event(stage: &str, event: &AlarmEvent) {
    if event.state == 0 {
        let value =
            u64::from(event.counter_value.hi as u32) << 32 | u64::from(event.counter_value.lo);
        trace(format_args!("{stage} {} {value}", event.alarm));
    }
}

fn symbol(handle: Object, name: &CStr) -> Object {
    // SAFETY: The symbol name is NUL-terminated and the caller selects the ABI.
    let address = unsafe { dlsym(handle, name.as_ptr()) };
    assert!(!address.is_null());
    address
}

type Get = unsafe extern "C" fn(Object) -> Object;
type EventFunc = unsafe extern "C" fn(Object, Object, Object);
type AddEvent =
    unsafe extern "C" fn(Object, EventFunc, Object, Option<unsafe extern "C" fn(Object)>) -> c_uint;
type AlarmFilter = unsafe extern "C" fn(Object, *const AlarmEvent, Object) -> c_int;
type AddAlarm = unsafe extern "C" fn(Object, AlarmFilter, Object) -> Object;
type Create = unsafe extern "C" fn(Object, c_ulong, Object) -> c_ulong;
type Destroy = unsafe extern "C" fn(Object, c_ulong) -> c_int;

unsafe extern "C" fn observe_x11(display: Object, _data: Object) {
    // SAFETY: This handler is invoked while Mutter exposes a started display.
    unsafe {
        let get_x11 =
            mem::transmute::<Object, Get>(symbol(ptr::null_mut(), c"meta_display_get_x11_display"));
        let x11 = get_x11(display);
        if x11.is_null() {
            return;
        }
        let get_xlib = mem::transmute::<Object, Get>(symbol(
            ptr::null_mut(),
            c"meta_x11_display_get_xdisplay",
        ));
        let add_event = mem::transmute::<Object, AddEvent>(symbol(
            ptr::null_mut(),
            c"meta_x11_display_add_event_func",
        ));
        let add_alarm = mem::transmute::<Object, AddAlarm>(symbol(
            ptr::null_mut(),
            c"meta_x11_display_add_alarm_filter",
        ));
        let mut base = 0;
        let mut error = 0;
        assert_ne!(
            XSyncQueryExtension(get_xlib(x11), &raw mut base, &raw mut error),
            0
        );
        let event_kind = ptr::without_provenance_mut::<c_void>((base + 1) as usize);
        add_event(x11, before_dispatch, event_kind, None);
        add_alarm(x11, fallback, ptr::null_mut());
    }
}

/// # Safety
/// Only Mutter's native executable calls this hook with its live context.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn meta_context_start(context: Object, error: Object) -> c_int {
    type Start = unsafe extern "C" fn(Object, Object) -> c_int;
    // SAFETY: RTLD_NEXT resolves the real Mutter start function. Hook the
    // public X11-opened signal to attach to an on-demand XWayland display.
    unsafe {
        let next = (-1_isize) as Object;
        let start = mem::transmute::<Object, Start>(symbol(next, c"meta_context_start"));
        let started = start(context, error);
        if started != 0 {
            let get_display =
                mem::transmute::<Object, Get>(symbol(ptr::null_mut(), c"meta_context_get_display"));
            let display = get_display(context);
            observe_x11(display, ptr::null_mut());
            g_signal_connect_data(
                display,
                c"x11-display-opened".as_ptr(),
                observe_x11,
                ptr::null_mut(),
                None,
                0,
            );
        }
        started
    }
}

/// # Safety
/// The native caller uses a live Xlib display and its XSyncAlarmAttributes ABI.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn XSyncCreateAlarm(
    display: *mut c_void,
    mask: c_ulong,
    attributes: *mut c_void,
) -> c_ulong {
    // SAFETY: RTLD_NEXT resolves the real Xlib entry point with this signature.
    unsafe {
        let next = dlsym((-1_isize) as *mut c_void, c"XSyncCreateAlarm".as_ptr());
        assert!(!next.is_null());
        let create = mem::transmute::<*mut c_void, Create>(next);
        let alarm = create(display, mask, attributes);
        // XSyncCACounter enables the trigger's counter, the first field.
        if alarm != 0 && mask & 1 != 0 && !attributes.is_null() {
            trace(format_args!(
                "create {} {alarm}",
                *attributes.cast::<c_ulong>()
            ));
        }
        alarm
    }
}

/// # Safety
/// The native caller provides the owning Xlib display and an alarm resource ID.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn XSyncDestroyAlarm(display: *mut c_void, alarm: c_ulong) -> c_int {
    // SAFETY: RTLD_NEXT resolves the real Xlib entry point with this signature.
    unsafe {
        let next = dlsym((-1_isize) as *mut c_void, c"XSyncDestroyAlarm".as_ptr());
        assert!(!next.is_null());
        let destroy = mem::transmute::<*mut c_void, Destroy>(next);
        let status = destroy(display, alarm);
        trace(format_args!("destroy {alarm}"));
        status
    }
}
