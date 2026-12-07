// SPDX-License-Identifier: GPL-2.0-or-later

//! Probe synchronous membership changes of three ordinary windows. The
//! compositor and client profiles are private to the headless test runner.

use super::{
    List, Object, c_char, c_int, c_void, connect, dlsym, fs, g_main_context_iteration,
    g_object_ref, g_object_unref, mem, ptr, read_list,
};
use std::{
    cell::Cell,
    sync::OnceLock,
    thread,
    time::{Duration, Instant},
};

api! {
    display_get_workspace_manager(Object) -> Object;
    workspace_manager_get_n_workspaces(Object) -> c_int;
    workspace_manager_get_workspace_by_index(Object, c_int) -> Object;
    workspace_manager_append_new_workspace(Object, c_int, u32) -> Object;
    workspace_index(Object) -> c_int;
    workspace_list_windows(Object) -> *mut List;
    window_change_workspace(Object, Object);
    window_stick(Object);
    window_unstick(Object);
    window_is_on_all_workspaces(Object) -> c_int;
    window_located_on_workspace(Object, Object) -> c_int;
}

// SAFETY: g_object_get uses a typed result pointer for each property and a
// terminating null property name. Only n-windows (guint) is read below.
unsafe extern "C" {
    fn g_object_get(object: Object, property: *const c_char, ...);
}

static API: OnceLock<Api> = OnceLock::new();

fn api() -> &'static Api {
    API.get().unwrap()
}

#[derive(Clone, Copy)]
struct Probe {
    display: Object,
    manager: Object,
    windows: [Object; 3],
    timestamp: u32,
    scenario: &'static str,
}

thread_local! {
    static PROBE: Cell<Option<Probe>> = const { Cell::new(None) };
    static TRIGGERED: Cell<bool> = const { Cell::new(false) };
    static CLOSED: Cell<bool> = const { Cell::new(false) };
    static OBSERVED: Cell<bool> = const { Cell::new(true) };
}

unsafe fn consistent(probe: Probe) -> bool {
    // SAFETY: The probe runs on the Mutter thread. Public queries do not
    // invoke subscribers, and read_list consumes each returned container.
    unsafe {
        for i in 0..(api().workspace_manager_get_n_workspaces)(probe.manager) {
            let ws = (api().workspace_manager_get_workspace_by_index)(probe.manager, i);
            let mut count = 0u32;
            g_object_get(
                ws,
                c"n-windows".as_ptr(),
                &raw mut count,
                ptr::null::<c_char>(),
            );
            // The count comes from workspace->windows, the public list
            // from window state, and NORMAL_ALL_MRU from workspace->mru_list.
            let listed = read_list((api().workspace_list_windows)(ws));
            let mru = read_list((super::api().display_get_tab_list)(probe.display, 4, ws));
            if listed.len() != count as usize {
                return false;
            }
            for window in probe.windows {
                let expected = usize::from((api().window_located_on_workspace)(window, ws) != 0);
                for list in [&listed, &mru] {
                    if list.iter().filter(|w| **w == window).count() != expected {
                        return false;
                    }
                }
            }
        }
    }
    true
}

unsafe fn mru_orders(probe: Probe) -> Vec<Vec<Object>> {
    // SAFETY: The probe owns the live workspaces and windows on the compositor
    // thread. read_list frees only the returned container.
    unsafe {
        (0..(api().workspace_manager_get_n_workspaces)(probe.manager))
            .map(|index| {
                let workspace =
                    (api().workspace_manager_get_workspace_by_index)(probe.manager, index);
                read_list((super::api().display_get_tab_list)(
                    probe.display,
                    4,
                    workspace,
                ))
                .into_iter()
                .filter(|window| probe.windows.contains(window))
                .collect()
            })
            .collect()
    }
}

unsafe fn event(kind: &str, workspace: Object, window: Object) {
    let Some(probe) = PROBE.get() else {
        return;
    };
    // SAFETY: Probe owns the client references even through unmanage.
    // Nested main-loop iteration is confined to the destroy scenario.
    unsafe {
        let coherent = consistent(probe);
        OBSERVED.set(OBSERVED.get() && coherent);
        if probe.scenario == "generated" || window != probe.windows[1] {
            return;
        }
        let index = if workspace.is_null() {
            -1
        } else {
            (api().workspace_index)(workspace)
        };
        println!("membership {kind} {index}");
        let destroy = probe.scenario == "destroy" && kind == "removed";
        if (!destroy && probe.scenario != kind) || TRIGGERED.replace(true) {
            return;
        }
        if destroy {
            (super::api().window_delete)(window, probe.timestamp);
            let deadline = Instant::now() + Duration::from_secs(3);
            while !CLOSED.get() && Instant::now() < deadline {
                g_main_context_iteration(ptr::null_mut(), 0);
                thread::sleep(Duration::from_millis(1));
            }
            assert!(CLOSED.get(), "membership probe did not close window B");
        } else {
            let target = (api().workspace_manager_get_workspace_by_index)(probe.manager, 2);
            (api().window_change_workspace)(window, target);
        }
    }
}

unsafe extern "C" fn removed(ws: Object, window: Object, _: Object) {
    // SAFETY: window-removed supplies both live signal arguments.
    unsafe { event("removed", ws, window) };
}

unsafe extern "C" fn added(ws: Object, window: Object, _: Object) {
    // SAFETY: window-added supplies both live signal arguments.
    unsafe { event("added", ws, window) };
}

unsafe extern "C" fn changed(window: Object, _: Object) {
    // SAFETY: The signal instance remains live. Its workspace may be null.
    unsafe {
        event(
            "changed",
            (super::api().window_get_workspace)(window),
            window,
        )
    };
}

unsafe extern "C" fn unmanaged(_: Object, _: Object) {
    CLOSED.set(true);
}

pub(super) unsafe fn run(display: Object, windows: [Object; 3], scenario: &'static str) {
    // SAFETY: The host probe supplies three mapped ordinary windows on the
    // compositor thread. No scenario removes workspaces. Windows are held
    // until PROBE is cleared, so reentrant callbacks can inspect them.
    unsafe {
        API.get_or_init(|| Api::load());
        let manager = (api().display_get_workspace_manager)(display);
        let timestamp = (super::api().display_get_current_time_roundtrip)(display);
        for _ in (api().workspace_manager_get_n_workspaces)(manager)..3 {
            (api().workspace_manager_append_new_workspace)(manager, 0, timestamp);
        }
        let workspace = |i| (api().workspace_manager_get_workspace_by_index)(manager, i);
        for w in windows {
            g_object_ref(w);
            (api().window_change_workspace)(w, workspace(0));
            connect(w, c"workspace-changed", changed as *const c_void);
        }
        for i in 0..(api().workspace_manager_get_n_workspaces)(manager) {
            connect(workspace(i), c"window-removed", removed as *const c_void);
            connect(workspace(i), c"window-added", added as *const c_void);
        }
        let subject = windows[1];
        connect(subject, c"unmanaged", unmanaged as *const c_void);
        let probe = Probe {
            display,
            manager,
            windows,
            timestamp,
            scenario,
        };
        assert!(consistent(probe), "invalid initial membership");
        PROBE.set(Some(probe));
        println!("membership begin {scenario}");
        let mut valid = true;
        if scenario == "generated" {
            let mut seed = 51u32;
            for _ in 0..128 {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                let w = windows[(seed as usize >> 8) % windows.len()];
                let choice = (seed >> 16) % 5;
                let was_sticky = (api().window_is_on_all_workspaces)(w) != 0;
                let previous = (super::api().window_get_workspace)(w);
                let mut expected = mru_orders(probe);
                match choice {
                    3 => (api().window_stick)(w),
                    4 => (api().window_unstick)(w),
                    _ => (api().window_change_workspace)(w, workspace(choice as i32)),
                }
                let sticky = (api().window_is_on_all_workspaces)(w) != 0;
                let current = (super::api().window_get_workspace)(w);
                valid &= sticky == (choice == 3) && consistent(probe);
                if choice < 3 {
                    valid &= current == workspace(choice as i32);
                }

                if was_sticky != sticky || previous != current {
                    for (index, order) in expected.iter_mut().enumerate() {
                        order.retain(|&window| window != w);
                        if sticky || workspace(index as c_int) == current {
                            order.insert(0, w);
                        }
                    }
                }
                assert_eq!(
                    mru_orders(probe),
                    expected,
                    "membership MRU sequence seed {seed}"
                );
            }
            println!("membership generated exact MRU order");
            (api().window_change_workspace)(subject, workspace(0));
        } else {
            (api().window_change_workspace)(subject, workspace(1));
            assert!(
                scenario == "normal" || TRIGGERED.get(),
                "missing {scenario} callback"
            );
        }
        let current = (super::api().window_get_workspace)(subject);
        let index = if current.is_null() {
            -1
        } else {
            (api().workspace_index)(current)
        };
        valid &= consistent(probe);
        println!(
            "membership final target={index} consistent={valid} callbacks={}",
            OBSERVED.get()
        );
        PROBE.set(None);
        for window in windows {
            g_object_unref(window);
        }
        fs::write("/run/test/gr8-focus-finished", []).expect("write membership result");
    }
}
