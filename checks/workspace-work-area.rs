// SPDX-License-Identifier: GPL-2.0-or-later

//! Observes the same public work-area APIs in both headless compositors.

use std::{
    cell::Cell,
    env,
    ffi::{CStr, OsStr, c_char, c_int, c_uint, c_ulong, c_void},
    mem,
    path::Path,
    ptr, thread,
    time::{Duration, Instant},
};

type Object = *mut c_void;
type Areas = (Rect, [Rect; 4]);
type LogHandler = unsafe extern "C" fn(*const c_char, c_uint, *const c_char, Object);

// These types mirror MtkRectangle, MetaStrut, MetaSide and GLib's GSList.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
struct Rect(c_int, c_int, c_int, c_int);

#[derive(Clone, Copy)]
#[repr(u32)]
enum Side {
    Left = 1,
    Top = 4,
}

#[derive(Clone, Copy)]
#[repr(C)]
struct Strut {
    rect: Rect,
    side: Side,
}

#[repr(C)]
struct List {
    data: *mut Strut,
    next: *mut List,
}

// SAFETY: Linux dynamic loader ABI. The compositor remains loaded for the probe.
#[link(name = "dl")]
unsafe extern "C" {
    fn dlsym(handle: Object, name: *const c_char) -> Object;
}

// SAFETY: GLib invokes the declared GLogFunc synchronously for this handler.
#[link(name = "glib-2.0")]
unsafe extern "C" {
    fn g_log_set_handler(
        domain: *const c_char,
        levels: c_uint,
        callback: LogHandler,
        data: Object,
    ) -> c_uint;
    fn g_log_remove_handler(domain: *const c_char, id: c_uint);
    fn g_log_default_handler(
        domain: *const c_char,
        level: c_uint,
        message: *const c_char,
        data: Object,
    );
    fn g_main_context_iteration(context: Object, may_block: c_int) -> c_int;
}

// SAFETY: The signal connection uses the native GObject callback and ID ABI.
#[link(name = "gobject-2.0")]
unsafe extern "C" {
    fn g_signal_connect_data(
        object: Object,
        signal: *const c_char,
        handler: unsafe extern "C" fn(Object, Object),
        data: Object,
        destroy: Option<unsafe extern "C" fn(Object, Object)>,
        flags: c_uint,
    ) -> c_ulong;
    fn g_signal_handler_disconnect(object: Object, id: c_ulong);
}

macro_rules! api {
    ($($name:ident($($arg:ty),*) $(-> $ret:ty)?;)*) => {
        #[derive(Clone, Copy)]
        struct Api { $($name: unsafe extern "C" fn($($arg),*) $(-> $ret)?,)* }
        impl Api {
            fn load() -> Self {
                Self { $($name: {
                    let name = concat!("meta_", stringify!($name), "\0");
                    // SAFETY: The symbol name is NUL-terminated.
                    let symbol = unsafe { dlsym(ptr::null_mut(), name.as_ptr().cast()) };
                    assert!(!symbol.is_null(), "missing {name}");
                    // SAFETY: The original public headers declare this signature.
                    unsafe { mem::transmute::<Object, unsafe extern "C" fn($($arg),*) $(-> $ret)?>(symbol) }
                },)* }
            }
        }
    };
}

api! {
    context_get_display(Object) -> Object;
    display_get_n_monitors(Object) -> c_int;
    display_get_monitor_geometry(Object, c_int, *mut Rect);
    display_get_monitor_scale(Object, c_int) -> f32;
    display_get_workspace_manager(Object) -> Object;
    workspace_manager_get_active_workspace(Object) -> Object;
    workspace_manager_append_new_workspace(Object, c_int, u32) -> Object;
    workspace_set_builtin_struts(Object, *mut List);
    workspace_get_work_area_for_monitor(Object, c_int, *mut Rect);
    workspace_get_work_area_all_monitors(Object, *mut Rect);
}

fn strut(side: Side, rect: Rect) -> Strut {
    Strut { rect, side }
}

fn set_struts(api: &Api, workspace: Object, struts: &[Strut]) {
    let mut struts = struts.to_vec();
    let mut nodes = struts
        .iter_mut()
        .map(|strut| List {
            data: strut,
            next: ptr::null_mut(),
        })
        .collect::<Vec<_>>();
    let mut head = ptr::null_mut();
    for node in nodes.iter_mut().rev() {
        node.next = head;
        head = node;
    }

    // SAFETY: The manager owns the workspace on this thread. The setter may
    // modify strut rectangles and copies the list before returning.
    unsafe { (api.workspace_set_builtin_struts)(workspace, head) };
}

fn read_areas(api: &Api, workspace: Object) -> Areas {
    let mut screen = Rect::default();
    let mut monitors = [Rect::default(); 4];
    // SAFETY: The workspace is live, monitor indices have already been
    // checked against the immutable fixture, and all out pointers are valid.
    unsafe {
        (api.workspace_get_work_area_all_monitors)(workspace, &mut screen);
        for (index, rect) in monitors.iter_mut().enumerate() {
            (api.workspace_get_work_area_for_monitor)(workspace, index as c_int, rect);
        }
    }
    (screen, monitors)
}

fn check(api: &Api, workspace: Object, label: &str, struts: &[Strut], expected: Areas) {
    set_struts(api, workspace, struts);
    // Read twice to exercise validation and the cached result.
    for _ in 0..2 {
        assert_eq!(read_areas(api, workspace), expected, "{label}");
    }
    println!("work-area {label} {expected:?}");
}

struct Reentry {
    api: Api,
    workspace: Object,
}

thread_local! {
    static REENTRY: Cell<Option<Reentry>> = const { Cell::new(None) };
    static INNER_AREAS: Cell<Option<Areas>> = const { Cell::new(None) };
}

unsafe extern "C" fn on_warning(
    domain: *const c_char,
    level: c_uint,
    message: *const c_char,
    _data: Object,
) {
    // SAFETY: GLib provides the live NUL-terminated message for this callback.
    let text = unsafe { CStr::from_ptr(message) }.to_bytes();
    if text.starts_with(b"Region to merge was empty")
        && let Some(state) = REENTRY.take()
    {
        println!("work-area reentry callback");
        set_struts(&state.api, state.workspace, &[]);
        INNER_AREAS.set(Some(read_areas(&state.api, state.workspace)));
    }
    // SAFETY: Forward the valid GLib arguments to the default warning handler.
    unsafe { g_log_default_handler(domain, level, message, ptr::null_mut()) };
}

fn check_reentry(api: &Api, workspace: Object, expected: Areas) {
    // G_LOG_LEVEL_WARNING. Install only while this main-thread query runs.
    let warning = 1 << 4;
    set_struts(api, workspace, &[strut(Side::Top, expected.0)]);
    REENTRY.set(Some(Reentry {
        api: *api,
        workspace,
    }));
    // SAFETY: The callback is a GLogFunc. Its thread-local data is armed
    // only on the main thread while that thread owns the workspace.
    let handler =
        unsafe { g_log_set_handler(c"libmutter".as_ptr(), warning, on_warning, ptr::null_mut()) };
    let outer = read_areas(api, workspace);
    // SAFETY: This ID was registered above on the same log domain.
    unsafe { g_log_remove_handler(c"libmutter".as_ptr(), handler) };
    REENTRY.set(None);
    assert_eq!(INNER_AREAS.take(), Some(expected), "nested work area");
    assert_eq!(outer, expected, "outer work area");
    assert_eq!(read_areas(api, workspace), expected, "cached work area");
    println!("work-area reentry succeeded {outer:?}");
}

struct WorkAreaRepaints {
    api: Api,
    workspace: Object,
    reserved: Rect,
    restored: Rect,
    emitted: Cell<u32>,
}

unsafe extern "C" fn on_work_area_changed(_display: Object, data: Object) {
    // SAFETY: The owner, state, and workspace remain live until disconnection.
    let repaint = unsafe { &*data.cast::<WorkAreaRepaints>() };
    let emitted = repaint.emitted.get() + 1;
    repaint.emitted.set(emitted);

    let area = read_areas(&repaint.api, repaint.workspace).0;
    match emitted {
        1 => {
            assert_eq!(area, repaint.reserved);
            set_struts(&repaint.api, repaint.workspace, &[]);
        }
        2 => assert_eq!(area, repaint.restored),
        _ => panic!("work-area signal was duplicated after the queue drained"),
    }
}

fn check_repaint_coalescing(api: &Api, display: Object, workspace: Object, screen: Rect) {
    let repaint = WorkAreaRepaints {
        api: *api,
        workspace,
        reserved: Rect(0, 27, screen.2, screen.3 - 27),
        restored: screen,
        emitted: Cell::new(0),
    };
    // SAFETY: The signal delivers synchronously on the compositor main thread.
    // The local state will outlive the connection and every iteration below.
    let connection = unsafe {
        g_signal_connect_data(
            display,
            c"workareas-changed".as_ptr(),
            on_work_area_changed,
            (&raw const repaint).cast_mut().cast(),
            None,
            0,
        )
    };
    for height in [17, 22, 27] {
        set_struts(
            api,
            workspace,
            &[strut(Side::Top, Rect(0, 0, screen.2, height))],
        );
        assert_eq!(
            read_areas(api, workspace).0,
            Rect(0, height, screen.2, screen.3 - height)
        );
    }
    assert_eq!(repaint.emitted.get(), 0);

    let deadline = Instant::now() + Duration::from_secs(2);
    while repaint.emitted.get() < 2 && Instant::now() < deadline {
        // SAFETY: Iterate the default context on the compositor's owning thread.
        if unsafe { g_main_context_iteration(ptr::null_mut(), 0) } == 0 {
            thread::sleep(Duration::from_millis(2));
        }
    }
    // SAFETY: This connection belongs to the same live display.
    unsafe { g_signal_handler_disconnect(display, connection) };
    assert_eq!(repaint.emitted.get(), 2);
    println!("display repaints coalesced three updates and published a reentrant update");
}

fn run(context: Object) {
    let api = &Api::load();
    let full = [
        Rect(0, 0, 800, 600),
        Rect(800, 0, 1280, 960),
        Rect(2080, 0, 1200, 800),
        Rect(3280, 0, 800, 600),
    ];
    let screen = Rect(0, 0, 4080, 960);

    // SAFETY: The loop hook runs on the main thread of the started
    // compositor. Display and workspace objects are owned by that context.
    let (active, inactive) = unsafe {
        let display = (api.context_get_display)(context);
        assert_eq!((api.display_get_n_monitors)(display), 4);
        for (index, scale) in [1.0, 1.25, 1.5, 2.0].into_iter().enumerate() {
            let mut geometry = Rect::default();
            (api.display_get_monitor_geometry)(display, index as c_int, &mut geometry);
            assert_eq!(geometry, full[index]);
            assert_eq!(
                (api.display_get_monitor_scale)(display, index as c_int),
                scale
            );
            println!("work-area monitor {index} scale={scale} {geometry:?}");
        }
        let manager = (api.display_get_workspace_manager)(display);
        let active = (api.workspace_manager_get_active_workspace)(manager);
        let inactive = (api.workspace_manager_append_new_workspace)(manager, 0, 0);
        assert!(!active.is_null() && !inactive.is_null() && active != inactive);
        (active, inactive)
    };

    check(api, active, "unreserved", &[], (screen, full));
    if env::var("GR8_WORK_AREA_REENTRY").as_deref() == Ok("1") {
        check_reentry(api, active, (screen, full));
        return;
    }
    let panel = strut(Side::Top, Rect(0, 8, 4080, 24));
    let overlapping = [
        panel,
        strut(Side::Top, Rect(800, 0, 1280, 72)),
        strut(Side::Left, Rect(0, 72, 48, 178)),
    ];
    let partial = (
        Rect(48, 72, 4032, 888),
        [
            Rect(48, 32, 752, 568),
            Rect(800, 72, 1280, 888),
            Rect(2080, 32, 1200, 768),
            Rect(3280, 32, 800, 568),
        ],
    );
    check(
        api,
        active,
        "panel",
        &[panel],
        (
            Rect(0, 32, 4080, 928),
            full.map(|Rect(x, _, width, height)| Rect(x, 32, width, height - 32)),
        ),
    );
    check(api, active, "overlap", &overlapping, partial);
    check(api, active, "unchanged", &overlapping, partial);
    check(api, inactive, "inactive", &[], (screen, full));
    check(
        api,
        active,
        "covered-monitor",
        &[strut(Side::Top, full[1])],
        (
            Rect(2080, 0, 2000, 960),
            [full[0], Rect(800, 0, -1, -1), full[2], full[3]],
        ),
    );
    check(
        api,
        active,
        "covered-screen",
        &[strut(Side::Top, screen)],
        (
            Rect(1990, 430, 100, 100),
            full.map(|Rect(x, y, _, _)| Rect(x, y, -1, -1)),
        ),
    );
    check(api, active, "restored", &[], (screen, full));
    // SAFETY: The started context owns this display throughout the native check.
    let display = unsafe { (api.context_get_display)(context) };
    check_repaint_coalescing(api, display, active, screen);
}

fn enabled() -> bool {
    env::var("GR8_WORK_AREA_TRACE").as_deref() == Ok("1")
        && env::var("HOME").as_deref() == Ok("/home/test")
        && env::var("GSETTINGS_BACKEND").as_deref() == Ok("memory")
        && env::var_os("XDG_RUNTIME_DIR").is_some_and(|path| {
            Path::new(&path)
                .canonicalize()
                .is_ok_and(|dir| dir.starts_with("/run/test"))
        })
        && ["/run/user", "/dev/input", "/dev/dri"]
            .into_iter()
            .all(|path| !Path::new(path).exists())
        && env::current_exe().is_ok_and(|exe| exe.file_name() == Some(OsStr::new("mutter")))
}

/// # Safety
///
/// The native caller supplies the started Mutter context and the GError out pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn meta_context_run_main_loop(context: Object, error: *mut Object) -> c_int {
    if enabled() {
        run(context);
        return 1;
    }

    // SAFETY: RTLD_NEXT with the NUL-terminated name searches the compositor library.
    let next = unsafe { dlsym((-1_isize) as Object, c"meta_context_run_main_loop".as_ptr()) };
    assert!(!next.is_null(), "missing meta_context_run_main_loop");
    // SAFETY: The resolved function and the exported wrapper have the same signature.
    let run_main_loop = unsafe {
        mem::transmute::<Object, unsafe extern "C" fn(Object, *mut Object) -> c_int>(next)
    };
    // SAFETY: The caller guarantees the live context and GError out pointer.
    unsafe { run_main_loop(context, error) }
}
