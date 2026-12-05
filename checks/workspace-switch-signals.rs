// SPDX-License-Identifier: GPL-2.0-or-later

use super::{
    Object, UNMANAGED, c_int, c_void, connect, dlsym, fs, g_main_context_iteration, g_object_ref,
    g_object_unref, g_timeout_add, label, mem, ptr,
};
use std::{
    cell::Cell,
    sync::OnceLock,
    thread,
    time::{Duration, Instant},
};

api! {
    display_get_workspace_manager(Object) -> Object;
    workspace_manager_get_active_workspace(Object) -> Object;
    workspace_manager_get_workspace_by_index(Object, c_int) -> Object;
    workspace_manager_append_new_workspace(Object, c_int, u32) -> Object;
    workspace_manager_remove_workspace(Object, Object, u32);
    workspace_activate_with_focus(Object, Object, u32);
    workspace_index(Object) -> c_int;
    window_change_workspace(Object, Object);
    window_is_hidden(Object) -> c_int;
}

static API: OnceLock<Api> = OnceLock::new();

fn api() -> &'static Api {
    API.get().expect("workspace test API initialized")
}

#[derive(Clone, Copy)]
struct Pending {
    display: Object,
    manager: Object,
    workspaces: [Object; 3],
    windows: [Object; 3],
    timestamp: u32,
    scenario: &'static str,
    deadline: Instant,
}

thread_local! {
    static PENDING: Cell<Option<Pending>> = const { Cell::new(None) };
    static TRIGGERED: Cell<bool> = const { Cell::new(false) };
}

fn workspace_label(probe: Pending, workspace: Object) -> &'static str {
    match probe
        .workspaces
        .iter()
        .position(|known| *known == workspace)
    {
        Some(0) => "A",
        Some(1) => "B",
        Some(2) => "C",
        _ => "-",
    }
}

unsafe extern "C" fn active_changed(manager: Object, _: Object) {
    let Some(probe) = PENDING.get() else {
        return;
    };
    unsafe {
        let current = (api().workspace_manager_get_active_workspace)(manager);
        println!("workspace active {}", workspace_label(probe, current));
        if current != probe.workspaces[1] || TRIGGERED.replace(true) {
            return;
        }
        match probe.scenario {
            "normal" => {}
            "nested" => {
                println!("workspace nested C");
                (api().workspace_activate_with_focus)(
                    probe.workspaces[2],
                    probe.windows[2],
                    probe.timestamp,
                );
            }
            "remove" => {
                println!("workspace remove B");
                (api().workspace_manager_remove_workspace)(manager, current, probe.timestamp);
            }
            "destroy" => {
                println!("workspace close B");
                (super::api().window_delete)(probe.windows[1], probe.timestamp);
                let deadline = Instant::now() + Duration::from_secs(3);
                while !UNMANAGED.get() && Instant::now() < deadline {
                    g_main_context_iteration(ptr::null_mut(), 0);
                    thread::sleep(Duration::from_millis(1));
                }
                assert!(UNMANAGED.get(), "workspace probe did not close the client");
            }
            _ => panic!("unknown workspace scenario {}", probe.scenario),
        }
    }
}

unsafe extern "C" fn active_property(workspace: Object, _: Object, _: Object) {
    if let Some(probe) = PENDING.get() {
        let active = unsafe { (api().workspace_manager_get_active_workspace)(probe.manager) };
        println!(
            "workspace notify {} {}",
            workspace_label(probe, workspace),
            workspace == active
        );
    }
}

unsafe extern "C" fn switched(_: Object, from: c_int, to: c_int, direction: c_int, _: Object) {
    if PENDING.get().is_some() {
        println!("workspace switched {from} {to} {direction}");
    }
}

unsafe extern "C" fn unmanaged(_: Object, _: Object) {
    if PENDING.get().is_some() {
        UNMANAGED.set(true);
        println!("workspace unmanaged B");
    }
}

unsafe extern "C" fn complete(_: Object) -> c_int {
    let probe = PENDING.get().expect("switch probe pending");
    let current = unsafe { (api().workspace_manager_get_active_workspace)(probe.manager) };
    let expected_hidden = probe
        .windows
        .map(|window| (unsafe { (super::api().window_get_workspace)(window) }) != current);
    let hidden = probe
        .windows
        .map(|window| unsafe { (api().window_is_hidden)(window) != 0 });
    let removed = UNMANAGED.get();
    if hidden
        .iter()
        .zip(expected_hidden)
        .enumerate()
        .any(|(index, (hidden, expected))| !(removed && index == 1) && *hidden != expected)
        && Instant::now() < probe.deadline
    {
        return 1;
    }
    unsafe {
        let focus = (super::api().display_get_focus_window)(probe.display);
        let flags = probe
            .windows
            .map(|window| (super::api().window_has_focus)(window) != 0);
        let mru = super::read_list((super::api().display_get_tab_list)(
            probe.display,
            4,
            current,
        ))
        .into_iter()
        .map(|window| label(window))
        .collect::<Vec<_>>()
        .join("");
        println!(
            "workspace final active={} focus={} flags={flags:?} hidden={hidden:?} mru={mru}",
            workspace_label(probe, current),
            label(focus)
        );
        PENDING.set(None);
        for object in probe.windows.into_iter().chain(probe.workspaces) {
            g_object_unref(object);
        }
    }
    fs::write("/run/test/gr8-focus-finished", []).expect("write workspace result");
    0
}

pub(super) unsafe fn run(display: Object, windows: [Object; 3], scenario: &'static str) {
    unsafe {
        API.get_or_init(|| Api::load());
        let manager = (api().display_get_workspace_manager)(display);
        let timestamp = (super::api().display_get_current_time_roundtrip)(display);
        let workspaces = [0, 1, 2].map(|index| {
            let existing = (api().workspace_manager_get_workspace_by_index)(manager, index);
            let workspace = if existing.is_null() {
                (api().workspace_manager_append_new_workspace)(manager, 0, timestamp)
            } else {
                existing
            };
            assert!(!workspace.is_null());
            assert_eq!((api().workspace_index)(workspace), index);
            g_object_ref(workspace)
        });
        for (index, window) in windows.into_iter().enumerate() {
            let workspace = workspaces[if scenario == "destroy" && index == 2 {
                1
            } else {
                index
            }];
            g_object_ref(window);
            (api().window_change_workspace)(window, workspace);
            connect(
                workspace,
                c"notify::active",
                active_property as *const c_void,
            );
        }
        (api().workspace_activate_with_focus)(workspaces[0], windows[0], timestamp);
        connect(
            manager,
            c"active-workspace-changed",
            active_changed as *const c_void,
        );
        connect(manager, c"workspace-switched", switched as *const c_void);
        connect(windows[1], c"unmanaged", unmanaged as *const c_void);
        PENDING.set(Some(Pending {
            display,
            manager,
            workspaces,
            windows,
            timestamp,
            scenario,
            deadline: Instant::now() + Duration::from_secs(2),
        }));
        println!("workspace begin {scenario}");
        (api().workspace_activate_with_focus)(workspaces[1], windows[1], timestamp);
        g_timeout_add(50, complete, ptr::null_mut());
    }
}
