// SPDX-License-Identifier: GPL-2.0-or-later

//! Probe a pair on a workspace that stack recomputation may skip. Keep the
//! closed partner alive until the final comparison so even a stale pointer
//! returned by the original compositor always names allocated storage.

use super::{
    Object, c_int, c_uint, c_void, connect, dlsym, fs, g_object_ref, g_object_unref, g_timeout_add,
    mem, ptr,
};
use std::{
    cell::Cell,
    sync::OnceLock,
    time::{Duration, Instant},
};

api! {
    display_get_workspace_manager(Object) -> Object;
    workspace_manager_get_workspace_by_index(Object, c_int) -> Object;
    workspace_manager_append_new_workspace(Object, c_int, u32) -> Object;
    workspace_activate_with_focus(Object, Object, u32);
    window_change_workspace(Object, Object);
    window_get_tile_match(Object) -> Object;
    window_tile(Object, c_uint);
    window_is_hidden(Object) -> c_int;
    window_get_maximize_flags(Object) -> c_uint;
    window_get_frame_rect(Object, *mut Rect);
    window_get_work_area_current_monitor(Object, *mut Rect);
}

#[repr(C)]
#[derive(Default, Debug)]
struct Rect {
    x: c_int,
    y: c_int,
    width: c_int,
    height: c_int,
}

static API: OnceLock<Api> = OnceLock::new();

fn api() -> &'static Api {
    API.get().unwrap()
}

#[derive(Clone, Copy, Debug)]
enum Stage {
    Show,
    Left,
    Pair,
    Hide,
    Close,
    Cleanup,
}

#[derive(Clone, Copy)]
struct Probe {
    display: Object,
    other: Object,
    windows: [Object; 3],
    stage: Stage,
    deadline: Instant,
}

thread_local! {
    static PROBE: Cell<Option<Probe>> = const { Cell::new(None) };
    static CLOSED: Cell<bool> = const { Cell::new(false) };
}

unsafe extern "C" fn unmanaged(_: Object, _: Object) {
    CLOSED.set(true);
}

unsafe extern "C" fn poll(_: Object) -> c_int {
    let mut p = PROBE.get().unwrap();
    let [left, right, other] = p.windows;
    // SAFETY: The single compositor thread drives this timeout. Objects
    // have independent references. The geometry getters fill four C ints
    // synchronously. No Rust borrow crosses a signal.
    unsafe {
        let mut a = Rect::default();
        let mut b = Rect::default();
        if matches!(p.stage, Stage::Show | Stage::Left | Stage::Pair) {
            (api().window_get_frame_rect)(left, &mut a);
            (api().window_get_frame_rect)(right, &mut b);
        }
        assert!(
            Instant::now() < p.deadline,
            "tiling partner timeout at {:?}, left={a:?}, right={b:?}",
            p.stage
        );
        match p.stage {
            Stage::Show => {
                if (api().window_is_hidden)(left) != 0 || (api().window_is_hidden)(right) != 0 {
                    return 1;
                }
                (api().window_tile)(left, 1);
                p.stage = Stage::Left;
            }
            Stage::Left => {
                let mut area = Rect::default();
                (api().window_get_work_area_current_monitor)(left, &mut area);
                if (api().window_get_maximize_flags)(left) != 2
                    || (a.x, a.y, a.width, a.height)
                        != (area.x, area.y, area.width / 2, area.height)
                {
                    return 1;
                }
                (api().window_tile)(right, 2);
                p.stage = Stage::Pair;
            }
            Stage::Pair => {
                if (api().window_get_tile_match)(left) != right
                    || (api().window_get_tile_match)(right) != left
                    || (a.x + a.width, a.y, a.height) != (b.x, b.y, b.height)
                {
                    return 1;
                }
                let timestamp = (super::api().display_get_current_time_roundtrip)(p.display);
                (api().workspace_activate_with_focus)(p.other, other, timestamp);
                p.stage = Stage::Hide;
            }
            Stage::Hide => {
                if (api().window_is_hidden)(left) == 0 || (api().window_is_hidden)(right) == 0 {
                    return 1;
                }
                assert_eq!((api().window_get_tile_match)(left), right);
                let timestamp = (super::api().display_get_current_time_roundtrip)(p.display);
                (super::api().window_delete)(right, timestamp);
                p.stage = Stage::Close;
            }
            Stage::Close => {
                if !CLOSED.get() {
                    return 1;
                }
                let partner = (api().window_get_tile_match)(left);
                assert!(partner.is_null() || partner == right);
                println!(
                    "tile partner after inactive close stale={}",
                    partner == right
                );
                // Destroy the owner before releasing its stale borrowed
                // partner on the reference. No freed pointer is observed.
                CLOSED.set(false);
                connect(left, c"unmanaged", unmanaged as *const c_void);
                let timestamp = (super::api().display_get_current_time_roundtrip)(p.display);
                (super::api().window_delete)(left, timestamp);
                p.stage = Stage::Cleanup;
            }
            Stage::Cleanup => {
                if !CLOSED.get() {
                    return 1;
                }
                PROBE.set(None);
                for object in [left, right, other, p.other, p.display] {
                    g_object_unref(object);
                }
                fs::write("/run/test/gr8-focus-finished", []).expect("write partner result");
                return 0;
            }
        }
    }
    PROBE.set(Some(p));
    1
}

pub(super) unsafe fn run(display: Object, windows: [Object; 3]) {
    // SAFETY: The host probe provides three ordinary windows on the initial
    // workspace. All objects needed after this call remain strongly held.
    unsafe {
        API.get_or_init(|| Api::load());
        let manager = (api().display_get_workspace_manager)(display);
        let timestamp = (super::api().display_get_current_time_roundtrip)(display);
        let mut other = (api().workspace_manager_get_workspace_by_index)(manager, 1);
        if other.is_null() {
            other = (api().workspace_manager_append_new_workspace)(manager, 0, timestamp);
        }
        assert!(!other.is_null());
        let [a, b, c] = windows;
        for object in [a, b, c, other, display] {
            g_object_ref(object);
        }
        connect(b, c"unmanaged", unmanaged as *const c_void);
        (api().window_change_workspace)(c, other);
        PROBE.set(Some(Probe {
            display,
            other,
            windows,
            stage: Stage::Show,
            deadline: Instant::now() + Duration::from_secs(5),
        }));
        g_timeout_add(20, poll, ptr::null_mut());
    }
}
