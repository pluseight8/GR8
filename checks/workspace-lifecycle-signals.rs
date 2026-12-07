// SPDX-License-Identifier: GPL-2.0-or-later

//! Exercise workspace removal and reordering in a disposable Mutter process.

use std::{
    cell::{Cell, RefCell},
    env,
    ffi::{c_char, c_int, c_uint, c_ulong, c_void},
    mem,
    path::Path,
    ptr,
};

type Object = *mut c_void;

#[repr(C)]
struct List {
    data: Object,
    next: *const List,
    prev: *const List,
}

#[link(name = "dl")]
unsafe extern "C" {
    fn dlsym(handle: Object, name: *const c_char) -> Object;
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
    fn g_signal_handler_disconnect(object: Object, id: c_ulong);
}

macro_rules! api {
    ($($name:ident($($arg:ty),*) $(-> $ret:ty)?;)*) => {
        struct Api { $($name: unsafe extern "C" fn($($arg),*) $(-> $ret)?,)* }
        impl Api {
            unsafe fn load() -> Self {
                Self { $($name: {
                    let name = concat!("meta_", stringify!($name), "\0");
                    let symbol = unsafe { dlsym(ptr::null_mut(), name.as_ptr().cast()) };
                    assert!(!symbol.is_null(), "missing {name}");
                    unsafe { mem::transmute::<Object, unsafe extern "C" fn($($arg),*) $(-> $ret)?>(symbol) }
                },)* }
            }
        }
    };
}

api! {
    context_get_display(Object) -> Object;
    display_get_workspace_manager(Object) -> Object;
    display_get_current_time_roundtrip(Object) -> u32;
    workspace_manager_get_workspace_by_index(Object, c_int) -> Object;
    workspace_manager_get_workspaces(Object) -> *const List;
    workspace_manager_get_n_workspaces(Object) -> c_int;
    workspace_manager_get_active_workspace(Object) -> Object;
    workspace_index(Object) -> c_int;
    workspace_manager_append_new_workspace(Object, c_int, u32) -> Object;
    workspace_manager_remove_workspace(Object, Object, u32);
    workspace_manager_reorder_workspace(Object, Object, c_int);
    workspace_manager_update_num_workspaces(Object, u32, c_int);
    workspace_activate(Object, u32);
}

unsafe fn check_collection(api: &Api, manager: Object) -> Vec<Object> {
    // SAFETY: These synchronous getters have no effects. The manager owns all
    // returned links and workspaces, and this function borrows links only here.
    unsafe {
        let head = (api.workspace_manager_get_workspaces)(manager);
        assert_eq!(head, (api.workspace_manager_get_workspaces)(manager));
        let count = (api.workspace_manager_get_n_workspaces)(manager);
        let active = (api.workspace_manager_get_active_workspace)(manager);
        let mut order = Vec::new();
        let mut node = head;
        let mut previous = ptr::null();
        for index in 0..count {
            let link = node.as_ref().expect("collection ended before its count");
            assert_eq!(link.prev, previous);
            assert_eq!(
                link.data,
                (api.workspace_manager_get_workspace_by_index)(manager, index)
            );
            assert_eq!((api.workspace_index)(link.data), index);
            assert!(!order.contains(&link.data));
            order.push(link.data);
            previous = node;
            node = link.next;
        }
        assert!(node.is_null());
        assert!((api.workspace_manager_get_workspace_by_index)(manager, -1).is_null());
        assert!((api.workspace_manager_get_workspace_by_index)(manager, count).is_null());
        assert!(order.contains(&active));
        order
    }
}

struct Scenario {
    api: Api,
    target: Object,
    timestamp: u32,
    fired: Cell<bool>,
}

#[derive(Debug, PartialEq, Eq)]
enum Event {
    Active(c_int),
    Index(char, c_int),
    Reordered,
    Added(c_int),
    Removed(c_int),
    Count(c_int),
}

struct Trace<'a> {
    api: &'a Api,
    workspaces: [Object; 3],
    events: RefCell<Vec<Event>>,
}

unsafe extern "C" fn trace_active(manager: Object, data: Object) {
    // SAFETY: Hooks are active only while the trace and observed objects live.
    unsafe {
        let trace = &*data.cast::<Trace>();
        check_collection(trace.api, manager);
        let active = (trace.api.workspace_manager_get_active_workspace)(manager);
        trace
            .events
            .borrow_mut()
            .push(Event::Active((trace.api.workspace_index)(active)));
    }
}

unsafe extern "C" fn trace_index(workspace: Object, _property: Object, data: Object) {
    // SAFETY: The trace owns stable identities throughout these synchronous hooks.
    unsafe {
        let trace = &*data.cast::<Trace>();
        let position = trace
            .workspaces
            .iter()
            .position(|&w| w == workspace)
            .unwrap();
        trace.events.borrow_mut().push(Event::Index(
            ['A', 'B', 'C'][position],
            (trace.api.workspace_index)(workspace),
        ));
    }
}

unsafe extern "C" fn trace_reordered(_manager: Object, data: Object) {
    // SAFETY: Hooks are active only while the trace lives.
    unsafe { &*data.cast::<Trace>() }
        .events
        .borrow_mut()
        .push(Event::Reordered);
}

unsafe extern "C" fn trace_added(_manager: Object, index: c_int, data: Object) {
    // SAFETY: Signal delivery is confined to the scope of the live trace.
    unsafe { &*data.cast::<Trace>() }
        .events
        .borrow_mut()
        .push(Event::Added(index));
}

unsafe extern "C" fn trace_removed(_manager: Object, index: c_int, data: Object) {
    // SAFETY: Signal delivery is confined to the scope of the live trace.
    unsafe { &*data.cast::<Trace>() }
        .events
        .borrow_mut()
        .push(Event::Removed(index));
}

unsafe extern "C" fn trace_count(manager: Object, _property: Object, data: Object) {
    // SAFETY: The trace's API table and manager live throughout signal delivery.
    unsafe {
        let trace = &*data.cast::<Trace>();
        trace.events.borrow_mut().push(Event::Count((trace
            .api
            .workspace_manager_get_n_workspaces)(
            manager
        )));
    }
}

unsafe fn ordinary_lifecycle(
    api: &Api,
    manager: Object,
    workspaces: [Object; 3],
    timestamp: u32,
    reorder_only: bool,
) {
    let trace = Trace {
        api,
        workspaces,
        events: RefCell::new(Vec::new()),
    };
    let data = (&raw const trace).cast_mut().cast();
    let mut connections = Vec::new();
    // SAFETY: The manager, held workspaces and trace remain live until disconnect.
    unsafe {
        for (signal, callback) in [
            (c"active-workspace-changed", trace_active as *const c_void),
            (c"workspaces-reordered", trace_reordered as *const c_void),
            (c"workspace-added", trace_added as *const c_void),
            (c"workspace-removed", trace_removed as *const c_void),
            (c"notify::n-workspaces", trace_count as *const c_void),
        ] {
            connections.push((
                manager,
                g_signal_connect_data(manager, signal.as_ptr(), callback, data, None, 0),
            ));
        }
        for workspace in workspaces {
            g_object_ref(workspace);
            connections.push((
                workspace,
                g_signal_connect_data(
                    workspace,
                    c"notify::workspace-index".as_ptr(),
                    trace_index as *const c_void,
                    data,
                    None,
                    0,
                ),
            ));
        }
        (api.workspace_manager_reorder_workspace)(manager, workspaces[1], 2);
        assert_eq!(
            check_collection(api, manager),
            [workspaces[0], workspaces[2], workspaces[1]]
        );
        assert_eq!(
            (api.workspace_manager_get_workspace_by_index)(manager, 1),
            workspaces[2]
        );
        assert_eq!(
            (api.workspace_manager_get_workspace_by_index)(manager, 2),
            workspaces[1]
        );
        if !reorder_only {
            let created = (api.workspace_manager_append_new_workspace)(manager, 0, timestamp);
            assert_eq!((api.workspace_index)(created), 3);
            (api.workspace_manager_remove_workspace)(manager, workspaces[0], timestamp);
            assert_eq!(
                check_collection(api, manager),
                [workspaces[2], workspaces[1], created]
            );
            assert_eq!(
                (api.workspace_manager_get_active_workspace)(manager),
                workspaces[1]
            );
            (api.workspace_manager_update_num_workspaces)(manager, timestamp, 5);
            assert_eq!((api.workspace_manager_get_n_workspaces)(manager), 5);
            (api.workspace_manager_update_num_workspaces)(manager, timestamp, 1);
            assert_eq!(check_collection(api, manager), [workspaces[2]]);
            assert_eq!((api.workspace_manager_get_n_workspaces)(manager), 1);
            assert_eq!(
                (api.workspace_manager_get_active_workspace)(manager),
                workspaces[2]
            );
        }
        for (object, id) in connections {
            g_signal_handler_disconnect(object, id);
        }
        for workspace in workspaces {
            g_object_unref(workspace);
        }
    }
    let trace = trace.events.into_inner();
    let mut expected = vec![
        Event::Active(2),
        Event::Index('C', 1),
        Event::Index('B', 2),
        Event::Reordered,
    ];
    if !reorder_only {
        expected.extend([
            Event::Added(3),
            Event::Count(4),
            Event::Active(1),
            Event::Index('C', 0),
            Event::Index('B', 1),
            Event::Removed(0),
            Event::Count(3),
            Event::Added(3),
            Event::Added(4),
            Event::Count(5),
            Event::Active(0),
            Event::Count(1),
        ]);
    }
    assert_eq!(trace, expected);
    println!("workspace ordinary lifecycle {trace:?}");
}

struct CountChange<'a> {
    api: &'a Api,
    timestamp: u32,
    additions: RefCell<Vec<c_int>>,
    fired: Cell<bool>,
}

unsafe extern "C" fn change_count_in_added(manager: Object, index: c_int, data: Object) {
    // SAFETY: The observer and its API table live until signal disconnection.
    let trace = unsafe { &*data.cast::<CountChange>() };
    trace.additions.borrow_mut().push(index);
    if !trace.fired.replace(true) {
        // SAFETY: The same manager is still live during the synchronous signal.
        unsafe { (trace.api.workspace_manager_update_num_workspaces)(manager, trace.timestamp, 1) };
    }
}

unsafe fn count_change_in_notification(api: &Api, manager: Object, first: Object, timestamp: u32) {
    let trace = CountChange {
        api,
        timestamp,
        additions: RefCell::new(Vec::new()),
        fired: Cell::new(false),
    };
    // SAFETY: The manager and observer remain live until disconnection.
    unsafe {
        let connection = g_signal_connect_data(
            manager,
            c"workspace-added".as_ptr(),
            change_count_in_added as *const c_void,
            (&raw const trace).cast_mut().cast(),
            None,
            0,
        );
        (api.workspace_manager_update_num_workspaces)(manager, timestamp, 6);
        g_signal_handler_disconnect(manager, connection);
        assert_eq!(check_collection(api, manager), [first]);
        assert_eq!((api.workspace_manager_get_n_workspaces)(manager), 1);
        assert_eq!((api.workspace_manager_get_active_workspace)(manager), first);
    }
    let additions = trace.additions.into_inner();
    assert!(matches!(additions.as_slice(), [3] | [3, 4, 5]));
    println!("workspace reentrant count additions {additions:?} final 1");
}
unsafe extern "C" fn remove_during_active_change(manager: Object, data: Object) {
    // SAFETY: The signal handler stays connected only during run, which keeps
    // the scenario, manager and target live. Cells permit nested callbacks.
    let scenario = unsafe { &*data.cast::<Scenario>() };
    if !scenario.fired.replace(true) {
        println!("workspace callback removes third identity");
        unsafe {
            check_collection(&scenario.api, manager);
            (scenario.api.workspace_manager_remove_workspace)(
                manager,
                scenario.target,
                scenario.timestamp,
            )
        };
    }
}

unsafe fn run(context: Object, scenario_name: &str) {
    // SAFETY: Mutter passes its started, live context on its owning thread.
    // Signal closures receive the same live borrowed objects and run synchronously.
    unsafe {
        let api = Api::load();
        let display = (api.context_get_display)(context);
        let manager = (api.display_get_workspace_manager)(display);
        let timestamp = (api.display_get_current_time_roundtrip)(display);
        let first = (api.workspace_manager_get_workspace_by_index)(manager, 0);
        (api.workspace_activate)(first, timestamp);
        let current = (api.workspace_manager_get_n_workspaces)(manager);
        for index in (3..current).rev() {
            let extra = (api.workspace_manager_get_workspace_by_index)(manager, index);
            (api.workspace_manager_remove_workspace)(manager, extra, timestamp);
        }
        for _ in current..3 {
            (api.workspace_manager_append_new_workspace)(manager, 0, timestamp);
        }
        assert_eq!((api.workspace_manager_get_n_workspaces)(manager), 3);
        let second = g_object_ref((api.workspace_manager_get_workspace_by_index)(manager, 1));
        let third = g_object_ref((api.workspace_manager_get_workspace_by_index)(manager, 2));
        (api.workspace_activate)(second, timestamp);
        assert_eq!(check_collection(&api, manager), [first, second, third]);
        assert_eq!(
            (api.workspace_manager_get_active_workspace)(manager),
            second
        );
        if matches!(
            scenario_name,
            "normal-reorder" | "normal-lifecycle" | "resize-notification"
        ) {
            if scenario_name == "resize-notification" {
                count_change_in_notification(&api, manager, first, timestamp);
            } else {
                ordinary_lifecycle(
                    &api,
                    manager,
                    [first, second, third],
                    timestamp,
                    scenario_name == "normal-reorder",
                );
            }
            g_object_unref(third);
            g_object_unref(second);
            return;
        }

        let scenario = Scenario {
            api,
            target: third,
            timestamp,
            fired: Cell::new(false),
        };
        let connection = g_signal_connect_data(
            manager,
            c"active-workspace-changed".as_ptr(),
            remove_during_active_change as *const c_void,
            (&raw const scenario).cast_mut().cast(),
            None,
            0,
        );
        let api = &scenario.api;
        let (expected_active, expected_count) = match scenario_name {
            "remove-next" => {
                (api.workspace_manager_remove_workspace)(manager, second, timestamp);
                (first, 1)
            }
            "reorder-end" => {
                (api.workspace_manager_reorder_workspace)(manager, second, 2);
                (second, 2)
            }
            _ => panic!("unknown workspace lifecycle scenario: {scenario_name}"),
        };
        g_signal_handler_disconnect(manager, connection);
        let order = check_collection(api, manager);
        assert_eq!(
            order,
            if expected_count == 2 {
                vec![first, second]
            } else {
                vec![first]
            }
        );
        assert!(scenario.fired.get());
        assert_eq!(
            (api.workspace_manager_get_active_workspace)(manager),
            expected_active
        );
        assert_eq!(
            (api.workspace_manager_get_n_workspaces)(manager),
            expected_count
        );
        assert_eq!(
            (api.workspace_manager_get_workspace_by_index)(manager, 0),
            first
        );
        assert!((api.workspace_manager_get_workspace_by_index)(manager, expected_count).is_null());
        if expected_count == 2 {
            assert_eq!(
                (api.workspace_manager_get_workspace_by_index)(manager, 1),
                second
            );
        }
        g_object_unref(third);
        g_object_unref(second);
        println!("workspace {scenario_name} completed with {expected_count} live identities");
    }
}

/// # Safety
/// Only Mutter's native executable calls this hook with its live main context.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn meta_context_run_main_loop(context: Object, _error: Object) -> c_int {
    assert_eq!(env::var("XDG_RUNTIME_DIR").as_deref(), Ok("/run/test"));
    assert_eq!(env::var("GSETTINGS_BACKEND").as_deref(), Ok("memory"));
    assert_eq!(env::var("HOME").as_deref(), Ok("/home/test"));
    for path in ["/run/user", "/dev/input", "/dev/dri"] {
        assert!(!Path::new(path).exists());
    }
    let scenario = env::var("GR8_WORKSPACE_LIFECYCLE_TEST").expect("workspace scenario");
    // SAFETY: The interposition happens after meta_context_start has succeeded.
    unsafe { run(context, &scenario) };
    1
}
