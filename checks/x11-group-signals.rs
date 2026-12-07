// SPDX-License-Identifier: GPL-2.0-or-later

//! Observe native XWayland group membership through Mutter's borrowed APIs.

use std::{
    cell::Cell,
    ffi::{CStr, c_char, c_int, c_void},
    fs, mem, ptr,
    time::{Duration, Instant},
};

type Object = *mut c_void;
type Start = unsafe extern "C" fn(Object, *mut Object) -> c_int;
type ObjectFrom = unsafe extern "C" fn(Object) -> Object;
type WindowList = unsafe extern "C" fn(Object) -> *mut List;
type MemberList = unsafe extern "C" fn(Object) -> *mut SList;
type Title = unsafe extern "C" fn(Object) -> *const c_char;
type Terminate = unsafe extern "C" fn(Object);

#[repr(C)]
struct List {
    data: Object,
    next: *mut List,
    prev: *mut List,
}

#[repr(C)]
struct SList {
    data: Object,
    next: *mut SList,
}

#[link(name = "dl")]
unsafe extern "C" {
    fn dlsym(handle: Object, name: *const c_char) -> Object;
}

#[link(name = "glib-2.0")]
unsafe extern "C" {
    fn g_list_free(list: *mut List);
    fn g_slist_free(list: *mut SList);
    fn g_timeout_add(
        interval: u32,
        callback: unsafe extern "C" fn(Object) -> c_int,
        data: Object,
    ) -> u32;
}

unsafe fn symbol(handle: Object, name: &CStr) -> Object {
    // SAFETY: The lookup takes an accessible, terminated name and dl handle.
    let address = unsafe { dlsym(handle, name.as_ptr()) };
    assert!(!address.is_null(), "missing {name:?}");
    address
}

struct Api {
    windows: WindowList,
    group: ObjectFrom,
    members: MemberList,
    title: Title,
    terminate: Terminate,
}

impl Api {
    unsafe fn load() -> Self {
        let handle = ptr::null_mut();
        // SAFETY: All symbols have the public ABI specified by each type.
        unsafe {
            Self {
                windows: mem::transmute::<Object, WindowList>(symbol(
                    handle,
                    c"meta_display_list_all_windows",
                )),
                group: mem::transmute::<Object, ObjectFrom>(symbol(
                    handle,
                    c"meta_window_x11_get_group",
                )),
                members: mem::transmute::<Object, MemberList>(symbol(
                    handle,
                    c"meta_group_list_windows",
                )),
                title: mem::transmute::<Object, Title>(symbol(handle, c"meta_window_get_title")),
                terminate: mem::transmute::<Object, Terminate>(symbol(
                    handle,
                    c"meta_context_terminate",
                )),
            }
        }
    }

    fn group_members(&self, group: Object, expected: &[Object]) -> bool {
        if group.is_null() {
            return false;
        }
        // SAFETY: The caller holds a currently managed group. Only the
        // list links returned by Mutter are owned by this probe.
        unsafe {
            let list = (self.members)(group);
            let mut cursor = list;
            let mut actual = Vec::new();
            while let Some(node) = cursor.as_ref() {
                actual.push(node.data);
                cursor = node.next;
            }
            g_slist_free(list);
            actual.len() == expected.len() && expected.iter().all(|member| actual.contains(member))
        }
    }
}

#[derive(Clone, Copy)]
enum Phase {
    Initial,
    Move,
    Remove,
    Reuse,
    Done,
    Finish,
}

struct Probe {
    context: Object,
    display: Object,
    api: Api,
    phase: Cell<Phase>,
    start: Instant,
}

const MARKERS: [&str; 5] = [
    "/run/test/gr8-x11-groups-initial",
    "/run/test/gr8-x11-groups-moved",
    "/run/test/gr8-x11-groups-leader-retired",
    "/run/test/gr8-x11-groups-leader-reused",
    "/run/test/gr8-x11-groups-done",
];

impl Probe {
    fn windows(&self) -> [Object; 4] {
        let mut result: [Object; 4] = [ptr::null_mut(); 4];
        // SAFETY: The compositor thread owns the live display and the
        // borrowed windows. No callback or asynchronous work runs here.
        unsafe {
            let list = (self.api.windows)(self.display);
            let mut cursor = list;
            while let Some(node) = cursor.as_ref() {
                let name = (self.api.title)(node.data);
                if !name.is_null() {
                    let slot = match CStr::from_ptr(name).to_bytes() {
                        b"GR8 Group A" => Some(0),
                        b"GR8 Group B" => Some(1),
                        b"GR8 Group C" => Some(2),
                        b"GR8 Group D" => Some(3),
                        _ => None,
                    };
                    if let Some(slot) = slot {
                        assert!(result[slot].is_null());
                        result[slot] = node.data;
                    }
                }
                cursor = node.next;
            }
            g_list_free(list);
        }
        result
    }

    fn publish(&self, marker: usize, message: &str, phase: Phase) {
        println!("{message}");
        fs::write(MARKERS[marker], []).expect("publish compositor observation");
        self.phase.set(phase);
    }
}

unsafe extern "C" fn step(data: Object) -> c_int {
    // SAFETY: The main context owns the probe for the duration of this timer.
    let probe = unsafe { &*data.cast::<Probe>() };
    assert!(
        probe.start.elapsed() < Duration::from_secs(8),
        "missing X11 group transition"
    );
    let [a, b, c, d] = probe.windows();

    let [ga, gb, gc, gd] = [a, b, c, d].map(|window| {
        if window.is_null() {
            ptr::null_mut()
        } else {
            // SAFETY: Each name identifies a still-managed test X11 window.
            unsafe { (probe.api.group)(window) }
        }
    });
    let group = |owner, members: &[Object]| probe.api.group_members(owner, members);

    match probe.phase.get() {
        Phase::Initial if ga == gb && ga != gc && group(ga, &[a, b]) && group(gc, &[c]) => probe
            .publish(
                0,
                "X11 groups share a leader and retain separate membership",
                Phase::Move,
            ),
        Phase::Move if gb == gc && ga != gb && group(ga, &[a]) && group(gb, &[b, c]) => probe
            .publish(
                1,
                "X11 group changed leader through WM_HINTS",
                Phase::Remove,
            ),
        Phase::Remove if a.is_null() && gb == gc && group(gb, &[b, c]) => {
            probe.publish(2, "X11 last member retired its group", Phase::Reuse)
        }
        Phase::Reuse if gd != gb && group(gd, &[d]) && group(gb, &[b, c]) => probe.publish(
            3,
            "X11 former group leader accepted a new group",
            Phase::Done,
        ),
        Phase::Done if [a, b, c, d].iter().all(|window| window.is_null()) => {
            probe.publish(4, "X11 group windows removed cleanly", Phase::Finish);
        }
        Phase::Finish
            if std::path::Path::new("/run/test/gr8-x11-groups-client-closed").is_file() =>
        {
            // SAFETY: Terminate the isolated compositor and reclaim the
            // probe before returning without keeping any native borrow.
            unsafe {
                (probe.api.terminate)(probe.context);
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
/// Called with a live Mutter context and GError result pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn meta_context_start(context: Object, error: *mut Object) -> c_int {
    // SAFETY: Forward startup before observing the live test display.
    unsafe {
        let start: Start = mem::transmute(symbol((-1_isize) as Object, c"meta_context_start"));
        let started = start(context, error);
        if started == 0 || std::env::var_os("GR8_X11_GROUP_TEST").is_none() {
            return started;
        }
        assert_eq!(std::env::var("XDG_RUNTIME_DIR").as_deref(), Ok("/run/test"));
        assert_eq!(std::env::var("GSETTINGS_BACKEND").as_deref(), Ok("memory"));
        assert_eq!(std::env::var("HOME").as_deref(), Ok("/home/test"));
        let get_display: ObjectFrom =
            mem::transmute(symbol(ptr::null_mut(), c"meta_context_get_display"));
        let probe = Box::new(Probe {
            context,
            display: get_display(context),
            api: Api::load(),
            phase: Cell::new(Phase::Initial),
            start: Instant::now(),
        });
        g_timeout_add(20, step, Box::into_raw(probe).cast());
        started
    }
}
