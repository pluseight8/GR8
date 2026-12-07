// SPDX-License-Identifier: GPL-2.0-or-later

//! Observe the stamp index and native lookup for real windows in private sessions.

use super::{
    CStr, Object, c_char, c_void, connect, dlsym, fs, g_main_context_iteration, g_object_ref,
    g_object_unref, mem, ptr, read_list,
};
use std::{
    cell::Cell,
    sync::OnceLock,
    thread,
    time::{Duration, Instant},
};

const FIRST_STAMP: u64 = 0x1_0000_0000;

api! {
    // Test export resolves real stack identities. The remaining APIs are public.
    display_lookup_stack_id(Object, u64) -> Object;
    window_get_description(Object) -> *const c_char;
    window_get_id(Object) -> u64;
    window_get_stable_sequence(Object) -> u32;
}

static API: OnceLock<Api> = OnceLock::new();

fn api() -> &'static Api {
    API.get().expect("stamp observer initialized")
}

#[derive(Clone, Copy)]
struct Identity {
    window: Object,
    stamp: u64,
    xid: Option<u64>,
    stable_sequence: u32,
    id: u64,
}

#[derive(Clone, Copy)]
struct Probe {
    display: Object,
    target: Identity,
}

thread_local! {
    static PROBE: Cell<Option<Probe>> = const { Cell::new(None) };
    static STAGE: Cell<u8> = const { Cell::new(0) };
}

unsafe fn identify(display: Object, window: Object) -> Identity {
    // SAFETY: The managed window and display are live on their owning thread.
    unsafe {
        let desc = CStr::from_ptr((api().window_get_description)(window));
        let prefix = desc
            .to_str()
            .unwrap()
            .split_ascii_whitespace()
            .next()
            .unwrap();
        let xid = prefix
            .strip_prefix("0x")
            .map(|xid| u64::from_str_radix(xid, 16).unwrap());
        let stamp = if let Some(serial) = prefix.strip_prefix('W') {
            FIRST_STAMP + serial.parse::<u64>().unwrap()
        } else {
            assert!(xid.is_some());
            // This process starts from the first stamp and opens just three
            // test windows. X11 descriptions expose XIDs instead of stamps.
            let mut candidates = (FIRST_STAMP..FIRST_STAMP + 4096)
                .filter(|&id| (api().display_lookup_stack_id)(display, id) == window);
            let stamp = candidates.next().expect("XWayland window has a stamp");
            assert!(candidates.next().is_none());
            stamp
        };
        Identity {
            window,
            stamp,
            xid,
            stable_sequence: (api().window_get_stable_sequence)(window),
            id: (api().window_get_id)(window),
        }
    }
}

unsafe fn listed_windows(display: Object) -> Vec<Object> {
    // SAFETY: The display is live and cleanup consumes the owned list links only.
    let listed = unsafe { read_list((super::api().display_list_all_windows)(display)) };
    assert!(
        listed
            .windows(2)
            .all(|pair| pair[0].addr() > pair[1].addr())
    );
    listed
}

unsafe extern "C" fn unmanaging(window: Object, _: Object) {
    let Some(probe) = PROBE.get() else { return };
    assert_eq!(STAGE.replace(1), 0);
    assert_eq!(window, probe.target.window);
    // SAFETY: Unmanaging runs before removal while the probe holds a reference.
    unsafe {
        assert_eq!(
            (api().display_lookup_stack_id)(probe.display, probe.target.stamp),
            window
        );
        assert!(!listed_windows(probe.display).contains(&window));
    }
}

unsafe extern "C" fn unmanaged(window: Object, _: Object) {
    let Some(probe) = PROBE.get() else { return };
    assert_eq!(STAGE.replace(2), 1);
    assert_eq!(window, probe.target.window);
    // SAFETY: The probe holds a reference even though native lookup ended.
    unsafe {
        assert!((api().display_lookup_stack_id)(probe.display, probe.target.stamp).is_null());
        assert_eq!(
            (api().window_get_stable_sequence)(window),
            probe.target.stable_sequence
        );
        assert_eq!((api().window_get_id)(window), probe.target.id);
        if let Some(xid) = probe.target.xid {
            assert!((api().display_lookup_stack_id)(probe.display, xid).is_null());
        }
    }
}

pub(super) unsafe fn run(display: Object, windows: [Object; 3], mixed: bool) {
    // SAFETY: Mutter invokes this probe on its owning thread with all windows
    // still managed. The reference around each window spans nested iteration.
    unsafe {
        API.get_or_init(|| Api::load());
        for window in windows {
            g_object_ref(window);
        }
        let identities = windows.map(|window| identify(display, window));
        let listed = listed_windows(display);
        if mixed {
            assert_eq!(
                identities.map(|entry| entry.xid.is_some()),
                [false, true, false]
            );
        } else {
            assert!(
                identities
                    .windows(2)
                    .all(|pair| pair[0].stable_sequence < pair[1].stable_sequence)
            );
            assert!(
                identities
                    .windows(2)
                    .all(|pair| pair[0].id.wrapping_add(1) == pair[1].id)
            );
            assert!(
                identities
                    .windows(2)
                    .all(|pair| pair[0].stamp < pair[1].stamp)
            );
        }
        for identity in identities {
            assert!(listed.contains(&identity.window));
            assert_eq!(
                (api().display_lookup_stack_id)(display, identity.stamp),
                identity.window
            );
            if let Some(xid) = identity.xid {
                assert_eq!(
                    (api().display_lookup_stack_id)(display, xid),
                    identity.window
                );
            }
        }
        assert!((api().display_lookup_stack_id)(display, u64::MAX).is_null());

        let target = identities[usize::from(!mixed)];
        PROBE.set(Some(Probe { display, target }));
        STAGE.set(0);
        connect(target.window, c"unmanaging", unmanaging as *const c_void);
        connect(target.window, c"unmanaged", unmanaged as *const c_void);
        let timestamp = (super::api().display_get_current_time_roundtrip)(display);
        (super::api().window_delete)(target.window, timestamp);
        let deadline = Instant::now() + Duration::from_secs(3);
        while STAGE.get() != 2 && Instant::now() < deadline {
            g_main_context_iteration(ptr::null_mut(), 0);
            thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(STAGE.get(), 2);
        PROBE.set(None);
        let listed = listed_windows(display);
        assert!(!listed.contains(&target.window));
        for identity in identities
            .into_iter()
            .filter(|entry| entry.window != target.window)
        {
            assert!(listed.contains(&identity.window));
            assert_eq!(
                (api().display_lookup_stack_id)(display, identity.stamp),
                identity.window
            );
            if let Some(xid) = identity.xid {
                assert_eq!(
                    (api().display_lookup_stack_id)(display, xid),
                    identity.window
                );
            }
        }
        for window in windows {
            g_object_unref(window);
        }
        let backend = if mixed {
            "mixed"
        } else if target.xid.is_some() {
            "xwayland"
        } else {
            "wayland"
        };
        println!("window stamps {backend} live=3 unmanaging=present unmanaged=absent");
    }
    fs::write("/run/test/gr8-focus-finished", []).expect("could not write stamp probe result");
}
