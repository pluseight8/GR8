// SPDX-License-Identifier: GPL-2.0-or-later

//! Test-only observer for the Mutter library loaded by a disposable GNOME Shell.

use std::{
    cell::Cell,
    env,
    ffi::{CStr, OsStr, c_char, c_int, c_uint, c_ulong, c_void},
    mem,
    os::unix::ffi::OsStrExt,
    path::Path,
    process::Command,
    ptr,
    sync::{
        OnceLock,
        atomic::{AtomicBool, AtomicU8, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

type Object = *mut c_void;

#[repr(C)]
struct LibraryInfo {
    name: *const c_char,
    base: Object,
    symbol: *const c_char,
    address: Object,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
struct Rect {
    x: c_int,
    y: c_int,
    width: c_int,
    height: c_int,
}

type LogHandler = unsafe extern "C" fn(*const c_char, c_uint, *const c_char, Object);

#[link(name = "dl")]
unsafe extern "C" {
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dladdr(address: *const c_void, info: *mut LibraryInfo) -> c_int;
}

#[link(name = "gobject-2.0")]
unsafe extern "C" {
    fn g_signal_connect_data(
        instance: Object,
        signal: *const c_char,
        handler: *const c_void,
        data: *const c_void,
        destroy_data: Option<unsafe extern "C" fn(Object, Object)>,
        flags: c_uint,
    ) -> c_ulong;
    fn g_param_spec_get_name(spec: Object) -> *const c_char;
    fn g_object_get(object: Object, property: *const c_char, ...);
    fn g_object_ref(object: Object) -> Object;
    fn g_object_unref(object: Object);
}

#[link(name = "glib-2.0")]
unsafe extern "C" {
    fn g_main_context_iteration(context: Object, may_block: c_int) -> c_int;
    fn g_main_current_source() -> Object;
    fn g_source_get_can_recurse(source: Object) -> c_int;
    fn g_source_get_name(source: Object) -> *const c_char;
    fn g_idle_add(callback: unsafe extern "C" fn(Object) -> c_int, data: Object) -> c_uint;
    fn g_idle_add_full(
        priority: c_int,
        callback: unsafe extern "C" fn(Object) -> c_int,
        data: Object,
        destroy: unsafe extern "C" fn(Object),
    ) -> c_uint;
    fn g_log_set_handler(
        domain: *const c_char,
        levels: c_uint,
        handler: LogHandler,
        data: Object,
    ) -> c_uint;
    fn g_log_remove_handler(domain: *const c_char, id: c_uint);
    fn g_log_default_handler(
        domain: *const c_char,
        level: c_uint,
        message: *const c_char,
        data: Object,
    );
    fn g_timeout_add_full(
        priority: c_int,
        interval: c_uint,
        callback: unsafe extern "C" fn(Object) -> c_int,
        data: Object,
        destroy: unsafe extern "C" fn(Object),
    ) -> c_uint;
}

// Resolve against the live compositor only in Shell. An inherited preload in a
// child process such as ibus may run without libmutter in its link map.
struct Mutter {
    title_filter: &'static [u8],
    display: unsafe extern "C" fn(Object) -> Object,
    title: unsafe extern "C" fn(Object) -> *const c_char,
    frame: unsafe extern "C" fn(Object, *mut Rect),
    buffer: unsafe extern "C" fn(Object, *mut Rect),
    workspace: unsafe extern "C" fn(Object) -> Object,
    change_workspace: unsafe extern "C" fn(Object, Object),
    workspace_index: unsafe extern "C" fn(Object) -> c_int,
    config_rect: unsafe extern "C" fn(Object) -> Rect,
    config_fullscreen: unsafe extern "C" fn(Object) -> c_int,
    config_maximized: unsafe extern "C" fn(Object) -> c_uint,
    axes: unsafe extern "C" fn(Object) -> c_uint,
    set_axes: unsafe extern "C" fn(Object, c_uint),
    unset_axes: unsafe extern "C" fn(Object, c_uint),
    new_config: unsafe extern "C" fn() -> Object,
    set_config_axes: unsafe extern "C" fn(Object, c_uint),
    close: unsafe extern "C" fn(Object, c_uint),
    window_display: unsafe extern "C" fn(Object) -> Object,
    time: unsafe extern "C" fn(Object) -> c_uint,
    move_frame: unsafe extern "C" fn(Object, c_int, c_int, c_int),
    move_resize_frame: unsafe extern "C" fn(Object, c_int, c_int, c_int, c_int, c_int),
    move_to_monitor: unsafe extern "C" fn(Object, c_int),
    monitor: unsafe extern "C" fn(Object) -> c_int,
    monitor_count: unsafe extern "C" fn(Object) -> c_int,
    monitor_geometry: unsafe extern "C" fn(Object, c_int, *mut Rect),
    workspace_manager: unsafe extern "C" fn(Object) -> Object,
    active_workspace: unsafe extern "C" fn(Object) -> Object,
    workspace_at: unsafe extern "C" fn(Object, c_int) -> Object,
    append_workspace: unsafe extern "C" fn(Object, c_int, c_uint) -> Object,
    remove_workspace: unsafe extern "C" fn(Object, Object, c_uint),
    activate_workspace: unsafe extern "C" fn(Object, c_uint),
    set_struts: unsafe extern "C" fn(Object, *mut StrutList),
    work_area: unsafe extern "C" fn(Object, c_int, *mut Rect),
    window_work_area: unsafe extern "C" fn(Object, *mut Rect),
}

static MUTTER: OnceLock<Mutter> = OnceLock::new();
static AXIS_PROGRESS: AtomicU8 = AtomicU8::new(0);
static GEOMETRY_PROGRESS: AtomicU8 = AtomicU8::new(0);

fn next_symbol(name: &CStr) -> *mut c_void {
    // On Linux glibc the RTLD_NEXT pseudo-handle is (void *) -1. The loader
    // receives a valid static C string and does not dereference this value.
    unsafe { dlsym(ptr::without_provenance_mut(usize::MAX), name.as_ptr()) }
}

fn load_mutter(title_filter: &'static [u8]) -> Result<Mutter, &'static CStr> {
    macro_rules! function {
        ($name:literal, $signature:ty) => {{
            let address = next_symbol($name);
            if address.is_null() {
                return Err($name);
            }
            // Each name and signature pair matches Mutter 51.1's public ABI.
            unsafe { mem::transmute::<*mut c_void, $signature>(address) }
        }};
    }

    Ok(Mutter {
        title_filter,
        display: function!(
            c"meta_context_get_display",
            unsafe extern "C" fn(Object) -> Object
        ),
        title: function!(
            c"meta_window_get_title",
            unsafe extern "C" fn(Object) -> *const c_char
        ),
        frame: function!(
            c"meta_window_get_frame_rect",
            unsafe extern "C" fn(Object, *mut Rect)
        ),
        buffer: function!(
            c"meta_window_get_buffer_rect",
            unsafe extern "C" fn(Object, *mut Rect)
        ),
        workspace: function!(
            c"meta_window_get_workspace",
            unsafe extern "C" fn(Object) -> Object
        ),
        change_workspace: function!(
            c"meta_window_change_workspace",
            unsafe extern "C" fn(Object, Object)
        ),
        workspace_index: function!(
            c"meta_workspace_index",
            unsafe extern "C" fn(Object) -> c_int
        ),
        config_rect: function!(
            c"meta_window_config_get_rect",
            unsafe extern "C" fn(Object) -> Rect
        ),
        config_fullscreen: function!(
            c"meta_window_config_get_is_fullscreen",
            unsafe extern "C" fn(Object) -> c_int
        ),
        config_maximized: function!(
            c"meta_window_config_get_maximize_flags",
            unsafe extern "C" fn(Object) -> c_uint
        ),
        axes: function!(
            c"meta_window_get_maximize_flags",
            unsafe extern "C" fn(Object) -> c_uint
        ),
        set_axes: function!(
            c"meta_window_set_maximize_flags",
            unsafe extern "C" fn(Object, c_uint)
        ),
        unset_axes: function!(
            c"meta_window_set_unmaximize_flags",
            unsafe extern "C" fn(Object, c_uint)
        ),
        new_config: function!(c"meta_window_config_new", unsafe extern "C" fn() -> Object),
        set_config_axes: function!(
            c"meta_window_config_set_maximize_flags",
            unsafe extern "C" fn(Object, c_uint)
        ),
        close: function!(c"meta_window_delete", unsafe extern "C" fn(Object, c_uint)),
        window_display: function!(
            c"meta_window_get_display",
            unsafe extern "C" fn(Object) -> Object
        ),
        time: function!(
            c"meta_display_get_current_time",
            unsafe extern "C" fn(Object) -> c_uint
        ),
        move_frame: function!(
            c"meta_window_move_frame",
            unsafe extern "C" fn(Object, c_int, c_int, c_int)
        ),
        move_resize_frame: function!(
            c"meta_window_move_resize_frame",
            unsafe extern "C" fn(Object, c_int, c_int, c_int, c_int, c_int)
        ),
        move_to_monitor: function!(
            c"meta_window_move_to_monitor",
            unsafe extern "C" fn(Object, c_int)
        ),
        monitor: function!(
            c"meta_window_get_monitor",
            unsafe extern "C" fn(Object) -> c_int
        ),
        monitor_count: function!(
            c"meta_display_get_n_monitors",
            unsafe extern "C" fn(Object) -> c_int
        ),
        monitor_geometry: function!(
            c"meta_display_get_monitor_geometry",
            unsafe extern "C" fn(Object, c_int, *mut Rect)
        ),
        workspace_manager: function!(
            c"meta_display_get_workspace_manager",
            unsafe extern "C" fn(Object) -> Object
        ),
        active_workspace: function!(
            c"meta_workspace_manager_get_active_workspace",
            unsafe extern "C" fn(Object) -> Object
        ),
        workspace_at: function!(
            c"meta_workspace_manager_get_workspace_by_index",
            unsafe extern "C" fn(Object, c_int) -> Object
        ),
        append_workspace: function!(
            c"meta_workspace_manager_append_new_workspace",
            unsafe extern "C" fn(Object, c_int, c_uint) -> Object
        ),
        remove_workspace: function!(
            c"meta_workspace_manager_remove_workspace",
            unsafe extern "C" fn(Object, Object, c_uint)
        ),
        activate_workspace: function!(
            c"meta_workspace_activate",
            unsafe extern "C" fn(Object, c_uint)
        ),
        set_struts: function!(
            c"meta_workspace_set_builtin_struts",
            unsafe extern "C" fn(Object, *mut StrutList)
        ),
        work_area: function!(
            c"meta_workspace_get_work_area_for_monitor",
            unsafe extern "C" fn(Object, c_int, *mut Rect)
        ),
        window_work_area: function!(
            c"meta_window_get_work_area_current_monitor",
            unsafe extern "C" fn(Object, *mut Rect)
        ),
    })
}

fn trace_title() -> Option<&'static [u8]> {
    let disposable = env::var("HOME").as_deref() == Ok("/home/test")
        && env::var("XDG_RUNTIME_DIR").as_deref() == Ok("/run/test")
        && env::var("GSETTINGS_BACKEND").as_deref() == Ok("memory")
        && ["/run/user", "/dev/input", "/dev/dri"]
            .into_iter()
            .all(|path| !Path::new(path).exists())
        && env::current_exe().is_ok_and(|exe| {
            exe == Path::new("/usr/bin/gnome-shell")
                || (env::var_os("GR8_WINDOW_CONFIG_NATIVE").as_deref() == Some(OsStr::new("1"))
                    && (exe == Path::new("/usr/bin/mutter")
                        || exe.ends_with(Path::new("src/mutter"))))
        });
    if disposable {
        match env::var("GR8_WINDOW_CONFIG_TRACE").as_deref() {
            Ok("1") => Some(b"GR8 Config Trace"),
            Ok("xwayland") => Some(b"GR8 XWayland geometry probe"),
            _ => None,
        }
    } else {
        None
    }
}

unsafe fn matches_window(mutter: &Mutter, window: Object) -> bool {
    // The signal borrows a live MetaWindow. Its title can be null before mapping,
    // and the borrowed string is only read synchronously in this handler.
    unsafe {
        let title = (mutter.title)(window);
        !title.is_null() && CStr::from_ptr(title).to_bytes() == mutter.title_filter
    }
}

unsafe extern "C" fn signal(window: Object, data: *const c_char) {
    // The registered zero-argument GObject signals borrow the window until the
    // callback returns. The data argument is a static C string.
    unsafe {
        let mutter = MUTTER.get().unwrap();
        if !matches_window(mutter, window) {
            return;
        }
        let name = CStr::from_ptr(data);
        if name == c"unmanaged" && AXIS_PROGRESS.load(Ordering::Relaxed) == 3 {
            AXIS_PROGRESS.store(4, Ordering::Relaxed);
            println!("axis unmanaged inside notification");
        }
        let mut frame = Rect::default();
        (mutter.frame)(window, &mut frame);
        let workspace = (mutter.workspace)(window);
        let workspace = if workspace.is_null() {
            -1
        } else {
            (mutter.workspace_index)(workspace)
        };
        println!(
            "gobject {} frame={},{} {}x{} workspace={workspace}",
            name.to_string_lossy(),
            frame.x,
            frame.y,
            frame.width,
            frame.height,
        );
        if name == c"size-changed" {
            observe_overlapping_scale_commits(&frame);
        }
        observe_geometry(window, name);
    }
}

unsafe extern "C" fn configure(window: Object, config: Object, _: Object) {
    // The configure signal borrows a MetaWindow and its MetaWindowConfig; the
    // public getters read them synchronously. Rect matches MtkRectangle.
    unsafe {
        let mutter = MUTTER.get().unwrap();
        if matches_window(mutter, window) {
            let rect = (mutter.config_rect)(config);
            let fullscreen = (mutter.config_fullscreen)(config) != 0;
            let maximized = (mutter.config_maximized)(config);
            println!(
                "gobject configure rect={},{} {}x{} fullscreen={fullscreen} maximized={maximized}",
                rect.x, rect.y, rect.width, rect.height,
            );
        }
    }
}

unsafe extern "C" fn notify(window: Object, spec: Object, _: Object) {
    // The detailed notify signals borrow the window and its property spec.
    // Every subscribed property in this callback is a GLib gboolean.
    unsafe {
        if matches_window(MUTTER.get().unwrap(), window) {
            let name = g_param_spec_get_name(spec);
            let mut value: c_int = 0;
            g_object_get(
                window,
                name,
                &mut value as *mut c_int,
                ptr::null::<c_char>(),
            );
            println!(
                "gobject notify {}={}",
                CStr::from_ptr(name).to_string_lossy(),
                value != 0,
            );
            if CStr::from_ptr(name) == c"maximized-vertically" {
                observe_axes(window, value != 0);
            }
        }
    }
}

unsafe fn observe_axes(window: Object, vertically: bool) {
    // The test is enabled only for the already sandbox-checked Wayland target.
    // The GObject signal borrows the live MetaWindow for this synchronous call.
    let Ok(mode) = env::var("GR8_WINDOW_AXIS_TEST") else {
        return;
    };
    if !matches!(mode.as_str(), "compare" | "nested" | "destroy") {
        return;
    }
    unsafe {
        let api = MUTTER.get().unwrap();
        if vertically && AXIS_PROGRESS.load(Ordering::Relaxed) == 0 && (api.axes)(window) == 3 {
            AXIS_PROGRESS.store(1, Ordering::Relaxed);
            g_idle_add_full(200, exchange_axes, g_object_ref(window), g_object_unref);
        } else if !vertically
            && AXIS_PROGRESS.load(Ordering::Relaxed) == 2
            && (api.axes)(window) == 0
        {
            AXIS_PROGRESS.store(if mode == "destroy" { 3 } else { 5 }, Ordering::Relaxed);
            println!("axis removed previous directions");
            if mode == "nested" {
                (api.set_axes)(window, 1);
                println!("axis nested result {}", (api.axes)(window));
            } else if mode == "destroy" {
                (api.close)(window, (api.time)((api.window_display)(window)));
                let deadline = Instant::now() + Duration::from_secs(3);
                while AXIS_PROGRESS.load(Ordering::Relaxed) == 3 && Instant::now() < deadline {
                    if g_main_context_iteration(ptr::null_mut(), 0) == 0 {
                        thread::sleep(Duration::from_millis(1));
                    }
                }
                println!(
                    "axis close synchronous {}",
                    AXIS_PROGRESS.load(Ordering::Relaxed) == 4
                );
            }
        }
    }
}

unsafe extern "C" fn exchange_axes(window: Object) -> c_int {
    // The idle source owns a strong reference until it calls its destroy
    // notifier. The window getter remains valid while the object is pinned.
    unsafe {
        let api = MUTTER.get().unwrap();
        (api.unset_axes)(window, 2);
        println!("axis start {}", (api.axes)(window));
        AXIS_PROGRESS.store(2, Ordering::Relaxed);
        let config = (api.new_config)();
        (api.set_config_axes)(config, 2);
        if let Some(dispatch) = axis_dispatch(api) {
            dispatch(window, config);
        } else {
            eprintln!("axis test requires an unstripped staged libmutter");
        }
        g_object_unref(config);
        println!("axis end {}", (api.axes)(window));
    }
    if let Err(error) = std::fs::write("/run/test/gr8-axis-complete", []) {
        eprintln!("axis completion marker: {error}");
    }
    0
}

fn axis_dispatch(api: &Mutter) -> Option<unsafe extern "C" fn(Object, Object)> {
    let address = private_symbol(api, "meta_window_process_config")?;
    // SAFETY: private_symbol resolved this function in the staged libmutter.
    // Its signature matches the pinned Mutter declaration.
    Some(unsafe { mem::transmute::<Object, unsafe extern "C" fn(Object, Object)>(address) })
}

fn private_symbol(api: &Mutter, target_name: &str) -> Option<Object> {
    let mut origin = LibraryInfo {
        name: ptr::null(),
        base: ptr::null_mut(),
        symbol: ptr::null(),
        address: ptr::null_mut(),
    };
    // SAFETY: Each successful dladdr initializes its output for an address
    // in the staged libmutter. Look up the private dispatch in its own symbol
    // table. The launcher checks the loaded library against the staged copy.
    unsafe {
        if dladdr(api.axes as *const c_void, &mut origin) == 0 {
            return None;
        }
        let library = OsStr::from_bytes(CStr::from_ptr(origin.name).to_bytes());
        let symbols = Command::new("nm")
            .args(["-P", "--defined-only"])
            .arg(library)
            .output()
            .ok()?;
        if !symbols.status.success() {
            return None;
        }
        let symbols = std::str::from_utf8(&symbols.stdout).ok()?;
        let offset = symbols.lines().find_map(|line| {
            let mut columns = line.split_whitespace();
            let name = columns.next()?;
            let kind = columns.next()?;
            let offset = columns.next()?;
            if name != target_name || !matches!(kind, "t" | "T") {
                return None;
            }
            usize::from_str_radix(offset, 16).ok()
        })?;
        let address = origin.base.wrapping_byte_add(offset);
        let mut target = mem::MaybeUninit::uninit();
        if dladdr(address, target.as_mut_ptr()) == 0 || target.assume_init().base != origin.base {
            return None;
        }
        Some(address)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum GeometryMode {
    Compare,
    Nested,
    ResizeNested,
    Destroy,
    Monitor,
    MonitorDestroy,
    MonitorMoveReentry,
    External,
    ExternalResize,
    ExternalScaleUp,
    ExternalScaleDown,
    ExternalScaleRemove,
    ExternalScaleNewerUp,
    ExternalScaleNewerDown,
    ExternalWorkspaceRoundTrip,
    ExternalWorkspaceReplace,
    ExternalWorkspaceMembership,
    ExternalStrut,
}

impl GeometryMode {
    fn from_env() -> Option<Self> {
        Some(
            match env::var("GR8_WINDOW_GEOMETRY_TEST").as_deref().ok()? {
                "compare" => Self::Compare,
                "nested" => Self::Nested,
                "resize-nested" => Self::ResizeNested,
                "destroy" => Self::Destroy,
                "monitor" => Self::Monitor,
                "monitor-destroy" => Self::MonitorDestroy,
                "monitor-move-reentry" => Self::MonitorMoveReentry,
                "external" => Self::External,
                "external-protocol" => Self::ExternalResize,
                "external-scale-up" => Self::ExternalScaleUp,
                "external-scale-down" => Self::ExternalScaleDown,
                "external-scale-remove" => Self::ExternalScaleRemove,
                "external-scale-newer-up" => Self::ExternalScaleNewerUp,
                "external-scale-newer-down" => Self::ExternalScaleNewerDown,
                "external-workspace-round-trip" => Self::ExternalWorkspaceRoundTrip,
                "external-workspace-replace" => Self::ExternalWorkspaceReplace,
                "external-workspace-membership" => Self::ExternalWorkspaceMembership,
                "external-strut" => Self::ExternalStrut,
                _ => return None,
            },
        )
    }

    fn signal(self) -> Option<&'static CStr> {
        Some(match self {
            Self::ResizeNested => c"size-changed",
            Self::MonitorMoveReentry
            | Self::External
            | Self::ExternalResize
            | Self::ExternalScaleUp
            | Self::ExternalScaleDown
            | Self::ExternalScaleRemove
            | Self::ExternalScaleNewerUp
            | Self::ExternalScaleNewerDown
            | Self::ExternalWorkspaceRoundTrip
            | Self::ExternalWorkspaceReplace
            | Self::ExternalWorkspaceMembership
            | Self::ExternalStrut => return None,
            Self::Monitor | Self::MonitorDestroy => c"main-monitor",
            _ => c"position-changed",
        })
    }

    fn scale_transition(self) -> Option<(c_int, c_int)> {
        match self {
            Self::ExternalScaleUp | Self::ExternalScaleNewerUp => Some((1, 2)),
            Self::ExternalScaleDown | Self::ExternalScaleRemove | Self::ExternalScaleNewerDown => {
                Some((2, 1))
            }
            _ => None,
        }
    }

    fn changes_workspace_layout(self) -> bool {
        matches!(
            self,
            Self::ExternalWorkspaceRoundTrip
                | Self::ExternalWorkspaceReplace
                | Self::ExternalWorkspaceMembership
                | Self::ExternalStrut
        )
    }

    fn external_protocol(self) -> bool {
        self == Self::ExternalResize || self.scale_transition().is_some()
    }

    fn overlapping_scale_commits(self) -> bool {
        matches!(
            self,
            Self::ExternalScaleNewerUp | Self::ExternalScaleNewerDown
        )
    }

    fn final_client_size(self) -> (c_int, c_int) {
        if self.overlapping_scale_commits() {
            NEXT_CLIENT_RESIZE
        } else {
            FIRST_CLIENT_RESIZE
        }
    }
}

unsafe extern "C" fn monitor_notify(window: Object, _: Object, _: Object) {
    // The notify signal borrows the window. The staged test only observes the
    // property name here, so it does not fetch or retain the monitor object.
    unsafe {
        let api = MUTTER.get().unwrap();
        if matches_window(api, window) {
            if monitor_trace_enabled() {
                println!("monitor notify main={}", (api.monitor)(window));
            }
            observe_geometry(window, c"main-monitor");
        }
    }
}

fn monitor_trace_enabled() -> bool {
    env::var_os("GR8_MONITOR_TRACE").as_deref() == Some(OsStr::new("1"))
}

unsafe extern "C" fn display_monitor_signal(
    _: Object,
    number: c_int,
    window: Object,
    data: *const c_char,
) {
    // SAFETY: Display signals supply a live window and borrow the static
    // label passed when connecting. No object pointers are retained.
    unsafe {
        let api = MUTTER.get().unwrap();
        if matches_window(api, window) {
            let event = CStr::from_ptr(data).to_string_lossy();
            println!(
                "monitor {event} output={number} main={}",
                (api.monitor)(window)
            );
        }
    }
}

unsafe fn observe_geometry(window: Object, signal: &CStr) {
    let Some(mode) = GeometryMode::from_env() else {
        return;
    };
    let progress = GEOMETRY_PROGRESS.load(Ordering::Relaxed);
    if signal == c"unmanaged" && progress == 3 {
        GEOMETRY_PROGRESS.store(4, Ordering::Relaxed);
        println!("geometry unmanaged inside notification");
        return;
    }
    // SAFETY: Signal emission keeps the window alive. Idle and timeout
    // sources retain their own reference until they finish.
    unsafe {
        if signal == c"focus" && progress == 0 {
            GEOMETRY_PROGRESS.store(1, Ordering::Relaxed);
            g_timeout_add_full(
                200,
                10,
                begin_geometry,
                g_object_ref(window),
                g_object_unref,
            );
            return;
        }
        if progress != 2 || Some(signal) != mode.signal() {
            return;
        }
        let api = MUTTER.get().unwrap();
        if mode == GeometryMode::ResizeNested {
            let mut frame = Rect::default();
            (api.frame)(window, &mut frame);
            if (frame.width, frame.height) != (500, 340) {
                return;
            }
        }
        GEOMETRY_PROGRESS.store(5, Ordering::Relaxed);
        println!("geometry trigger {}", signal.to_string_lossy());
        match mode {
            GeometryMode::Nested | GeometryMode::ResizeNested => {
                (api.move_frame)(window, 0, 520, 330);
                log_geometry(api, window, "nested");
            }
            GeometryMode::Destroy | GeometryMode::MonitorDestroy => {
                GEOMETRY_PROGRESS.store(3, Ordering::Relaxed);
                (api.close)(window, (api.time)((api.window_display)(window)));
                let closed =
                    pump_geometry_callbacks(|| GEOMETRY_PROGRESS.load(Ordering::Relaxed) == 4);
                println!("geometry close synchronous {closed}");
                if !closed {
                    complete_geometry("client did not unmanage inside the callback");
                    return;
                }
            }
            GeometryMode::Monitor => {
                if let Err(error) = remove_geometry_monitor() {
                    complete_geometry(&error);
                    return;
                }
                log_geometry(api, window, "reconfigured");
            }
            GeometryMode::Compare
            | GeometryMode::MonitorMoveReentry
            | GeometryMode::External
            | GeometryMode::ExternalResize
            | GeometryMode::ExternalScaleUp
            | GeometryMode::ExternalScaleDown
            | GeometryMode::ExternalScaleRemove
            | GeometryMode::ExternalScaleNewerUp
            | GeometryMode::ExternalScaleNewerDown
            | GeometryMode::ExternalWorkspaceRoundTrip
            | GeometryMode::ExternalWorkspaceReplace
            | GeometryMode::ExternalWorkspaceMembership
            | GeometryMode::ExternalStrut => {}
        }
        g_idle_add_full(200, finish_geometry, g_object_ref(window), g_object_unref);
    }
}

fn pump_geometry_callbacks(mut done: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        if done() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        // SAFETY: Called on the compositor main thread within the isolated
        // session. The default context dispatches the client or D-Bus event.
        if unsafe { g_main_context_iteration(ptr::null_mut(), 0) } == 0 {
            thread::sleep(Duration::from_millis(1));
        }
    }
}

fn remove_geometry_monitor() -> Result<(), String> {
    apply_nested_display_layout([
        "set",
        "--layout-mode",
        "logical",
        "--logical-monitor",
        "--monitor",
        "Meta-0",
        "--primary",
        "--x",
        "0",
        "--y",
        "0",
    ])
}

fn apply_nested_display_layout<const N: usize>(arguments: [&str; N]) -> Result<(), String> {
    // The process runs in the same disposable session with a private bus.
    let mut child = Command::new("gdctl")
        .args(arguments)
        .spawn()
        .map_err(|error| format!("start gdctl: {error}"))?;
    let mut status = Ok(None);
    if !pump_geometry_callbacks(|| {
        status = child.try_wait();
        !matches!(status, Ok(None))
    }) {
        let _ = child.kill();
        let _ = child.wait();
        return Err("gdctl did not finish inside the nested callback".into());
    }
    match status {
        Ok(Some(status)) if status.success() => Ok(()),
        Ok(status) => Err(format!("gdctl returned {status:?}")),
        Err(error) => Err(format!("wait for gdctl: {error}")),
    }
}

unsafe fn log_geometry(api: &Mutter, window: Object, stage: &str) {
    // SAFETY: Sources and signal handlers keep the window pinned. Both
    // getters support a window that has finished unmanaging.
    unsafe {
        let mut frame = Rect::default();
        (api.frame)(window, &mut frame);
        println!(
            "geometry {stage} frame={},{} {}x{} monitor={}",
            frame.x,
            frame.y,
            frame.width,
            frame.height,
            (api.monitor)(window),
        );
    }
}

unsafe extern "C" fn begin_geometry(window: Object) -> c_int {
    if !Path::new("/run/test/gr8-geometry-ready").exists() {
        return 1;
    }
    let Some(mode) = GeometryMode::from_env() else {
        return 0;
    };
    let api = MUTTER.get().unwrap();
    GEOMETRY_PROGRESS.store(2, Ordering::Relaxed);
    // SAFETY: This timeout source owns a strong reference to the window.
    // The client has committed its initial size and activation configure.
    unsafe {
        log_geometry(api, window, "start");
        match mode {
            GeometryMode::External
            | GeometryMode::ExternalResize
            | GeometryMode::ExternalScaleUp
            | GeometryMode::ExternalScaleDown
            | GeometryMode::ExternalScaleRemove
            | GeometryMode::ExternalScaleNewerUp
            | GeometryMode::ExternalScaleNewerDown
            | GeometryMode::ExternalWorkspaceRoundTrip
            | GeometryMode::ExternalWorkspaceReplace
            | GeometryMode::ExternalWorkspaceMembership
            | GeometryMode::ExternalStrut => {
                if mode == GeometryMode::ExternalWorkspaceMembership
                    && let Err(error) = prepare_membership_work_area(api, window)
                {
                    complete_geometry(error);
                    return 0;
                }
                start_external_constraint(api, window, mode.external_protocol());
            }
            GeometryMode::ResizeNested => (api.move_resize_frame)(window, 0, 240, 210, 500, 340),
            GeometryMode::Monitor | GeometryMode::MonitorDestroy => {
                (api.move_frame)(window, 1, 1540, 350);
            }
            GeometryMode::MonitorMoveReentry => {
                let result = run_monitor_move_reentry(api, window);
                complete_geometry(&result.err().unwrap_or_else(|| "ok".into()));
            }
            _ => (api.move_frame)(window, 0, 240, 210),
        }
    }
    0
}

unsafe extern "C" fn finish_geometry(window: Object) -> c_int {
    let api = MUTTER.get().unwrap();
    // SAFETY: This idle owns a strong reference and only reflows managed
    // test windows. The private function matches its pinned C declaration.
    unsafe {
        log_geometry(api, window, "before reflow");
        if matches!(
            GeometryMode::from_env(),
            Some(GeometryMode::Compare | GeometryMode::Nested | GeometryMode::ResizeNested)
        ) {
            let Some(reflow) = private_symbol(api, "meta_window_idle_move_resize") else {
                complete_geometry("missing private idle move/resize symbol");
                return 0;
            };
            let reflow = mem::transmute::<Object, unsafe extern "C" fn(Object)>(reflow);
            reflow(window);
        }
        log_geometry(api, window, "end");
    }
    complete_geometry("ok");
    0
}

fn complete_geometry(result: &str) {
    let path = Path::new("/run/test/gr8-geometry-complete");
    let temporary = path.with_extension("tmp");
    if let Err(error) =
        std::fs::write(&temporary, result).and_then(|()| std::fs::rename(temporary, path))
    {
        eprintln!("geometry completion marker: {error}");
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct MonitorPlacement {
    monitor: c_int,
    frame: Rect,
}

struct MonitorMoveCase<'a> {
    api: &'a Mutter,
    window: Object,
    workspace: Object,
    nested: Cell<Option<MonitorPlacement>>,
}

unsafe fn read_monitor_placement(api: &Mutter, window: Object) -> MonitorPlacement {
    let mut placement = MonitorPlacement::default();
    // SAFETY: The timeout pins a live window and the frame output is writable.
    unsafe {
        (api.frame)(window, &mut placement.frame);
        placement.monitor = (api.monitor)(window);
    }
    placement
}

unsafe extern "C" fn monitor_move_warning(
    domain: *const c_char,
    level: c_uint,
    message: *const c_char,
    data: Object,
) {
    // SAFETY: GLib supplies a NUL-terminated message and the scoped fixture
    // stays live until the warning handler is removed.
    let (case, text) = unsafe {
        (
            &*data.cast::<MonitorMoveCase<'_>>(),
            CStr::from_ptr(message),
        )
    };
    if text.to_bytes().starts_with(b"Region to merge was empty") && case.nested.get().is_none() {
        case.nested.set(Some(MonitorPlacement::default()));
        // SAFETY: The observer pins the window and workspace. Resetting the
        // test strut lets the nested move build the ordinary work area.
        unsafe {
            (case.api.set_struts)(case.workspace, ptr::null_mut());
            (case.api.move_to_monitor)(case.window, 2);
            case.nested
                .set(Some(read_monitor_placement(case.api, case.window)));
        }
    }
    // SAFETY: Forward the valid GLib arguments to the default warning handler.
    unsafe { g_log_default_handler(domain, level, message, ptr::null_mut()) };
}

unsafe fn run_monitor_move_reentry(api: &Mutter, window: Object) -> Result<(), String> {
    // SAFETY: The timeout owns the window and runs on the isolated compositor
    // thread. Temporary inputs survive all synchronous calls in this scope.
    unsafe {
        let display = (api.window_display)(window);
        if (api.monitor_count)(display) != 3 {
            return Err("monitor move fixture needs three virtual outputs".into());
        }
        let mut source = Rect::default();
        (api.monitor_geometry)(display, 0, &mut source);
        (api.move_frame)(window, 0, source.x + 70, source.y + 70);
        if (api.monitor)(window) != 0 {
            return Err("fixture window did not move to monitor 0".into());
        }
        let workspace = g_object_ref((api.workspace)(window));
        let case = MonitorMoveCase {
            api,
            window,
            workspace,
            nested: Cell::new(None),
        };
        let mut strut = Strut {
            rect: source,
            side: 1 << 2,
        };
        let mut list = StrutList {
            data: &mut strut,
            next: ptr::null_mut(),
        };
        (api.set_struts)(workspace, &mut list);
        let handler = g_log_set_handler(
            c"libmutter".as_ptr(),
            1 << 4,
            monitor_move_warning,
            ptr::from_ref(&case).cast_mut().cast(),
        );
        (api.move_to_monitor)(window, 1);
        g_log_remove_handler(c"libmutter".as_ptr(), handler);
        (api.set_struts)(workspace, ptr::null_mut());
        g_object_unref(workspace);

        let nested = case
            .nested
            .get()
            .ok_or("work area warning was not delivered")?;
        let final_placement = read_monitor_placement(api, window);
        println!("monitor move nested {nested:?} after outer {final_placement:?}");
        if nested.monitor != 2 || nested != final_placement {
            return Err("outer request superseded the nested monitor placement".into());
        }
    }
    Ok(())
}

unsafe extern "C" fn window_created(_: Object, window: Object, _: Object) {
    // The display signal borrows a fresh real MetaWindow. It may not yet have
    // its application title. All handlers therefore filter at emission time.
    // Each callback and its data use the registered C signal ABI, and neither
    // takes an object reference or stores pointers to objects.
    unsafe {
        connect(
            window,
            c"configure",
            configure as *const c_void,
            ptr::null(),
        );
        for name in [
            c"position-changed",
            c"size-changed",
            c"focus",
            c"workspace-changed",
            c"unmanaged",
        ] {
            connect(window, name, signal as *const c_void, name.as_ptr());
        }
        for name in [
            c"notify::fullscreen",
            c"notify::minimized",
            c"notify::maximized-horizontally",
            c"notify::maximized-vertically",
            c"notify::appears-focused",
        ] {
            connect(window, name, notify as *const c_void, ptr::null());
        }
        connect(
            window,
            c"notify::main-monitor",
            monitor_notify as *const c_void,
            ptr::null(),
        );
    }
}

unsafe fn connect(instance: Object, name: &CStr, handler: *const c_void, data: *const c_char) {
    // The caller supplies the signal-specific extern callback and borrows an
    // instance of the signal's registered type. Data is null or static.
    unsafe {
        g_signal_connect_data(instance, name.as_ptr(), handler, data.cast(), None, 0);
    }
}

/// # Safety
///
/// The caller must pass the same live MetaContext and GError out pointer as
/// required by Mutter's public meta_context_start.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn meta_context_start(context: Object, error: *mut Object) -> c_int {
    // RTLD_NEXT skips this observer and resolves the real Mutter start. Its
    // signature is the exact public gboolean(MetaContext *, GError **) ABI.
    unsafe {
        let start = next_symbol(c"meta_context_start");
        if start.is_null() {
            eprintln!("window-config-signals: missing Mutter meta_context_start");
            return 0;
        }
        let start = mem::transmute::<*mut c_void, unsafe extern "C" fn(Object, *mut Object) -> c_int>(
            start,
        );
        let result = start(context, error);
        if result != 0
            && let Some(title) = trace_title()
        {
            let mutter = match load_mutter(title) {
                Ok(mutter) => MUTTER.get_or_init(|| mutter),
                Err(name) => {
                    eprintln!(
                        "window-config-signals: missing Mutter {}",
                        name.to_string_lossy()
                    );
                    return result;
                }
            };
            let display = (mutter.display)(context);
            if !display.is_null() {
                connect(
                    display,
                    c"window-created",
                    window_created as *const c_void,
                    ptr::null(),
                );
                if monitor_trace_enabled() {
                    for (signal, label) in [
                        (c"window-left-monitor", c"leave"),
                        (c"window-entered-monitor", c"enter"),
                    ] {
                        connect(
                            display,
                            signal,
                            display_monitor_signal as *const c_void,
                            label.as_ptr(),
                        );
                    }
                }
            }
        }
        result
    }
}

#[repr(C)]
struct TypeQuery {
    type_id: usize,
    type_name: *const c_char,
    class_size: c_uint,
    instance_size: c_uint,
}

#[repr(C)]
struct ExternalInterface {
    interface_type: usize,
    instance_type: usize,
    constrain: Option<unsafe extern "C" fn(Object, Object, *mut ExternalInfo) -> c_int>,
}

#[repr(C)]
struct ExternalInfo {
    proposed: *mut Rect,
    flags: c_uint,
    gravity: c_uint,
}

// MetaStrut and GSList, as used by the workspace's builtin struts API.
#[repr(C)]
struct Strut {
    rect: Rect,
    side: c_uint,
}

#[repr(C)]
struct StrutList {
    data: *mut Strut,
    next: *mut StrutList,
}

#[repr(C)]
struct InterfaceInfo {
    init: Option<unsafe extern "C" fn(*mut ExternalInterface, Object)>,
    finalize: Option<unsafe extern "C" fn(Object, Object)>,
    data: Object,
}

#[link(name = "gobject-2.0")]
unsafe extern "C" {
    fn g_object_get_type() -> usize;
    fn g_type_query(type_id: usize, query: *mut TypeQuery);
    fn g_type_register_static_simple(
        parent: usize,
        name: *const c_char,
        class_size: c_uint,
        class_init: Option<unsafe extern "C" fn(Object, Object)>,
        instance_size: c_uint,
        instance_init: Option<unsafe extern "C" fn(Object, Object)>,
        flags: c_uint,
    ) -> usize;
    fn g_type_add_interface_static(type_id: usize, interface_id: usize, info: *const InterfaceInfo);
    fn g_object_new(type_id: usize, first_property_name: *const c_char, ...) -> Object;
}

static EXTERNAL_STATE: AtomicU8 = AtomicU8::new(0);
const EXTERNAL_CONSTRAINT_RESIZE: c_uint = 1 << 1;
const FIRST_CLIENT_RESIZE: (c_int, c_int) = (510, 362);
const NEXT_CLIENT_RESIZE: (c_int, c_int) = (502, 348);
static SCALE_COMMIT_PROGRESS: AtomicU8 = AtomicU8::new(0);
static SCALE_NESTED_IDLE_RAN: AtomicBool = AtomicBool::new(false);

fn observe_overlapping_scale_commits(frame: &Rect) {
    let Some((_, scale)) = GeometryMode::from_env()
        .filter(|mode| mode.overlapping_scale_commits())
        .and_then(GeometryMode::scale_transition)
    else {
        return;
    };
    let published = (frame.width, frame.height);
    let scaled = |(width, height)| (width * scale, height * scale);
    let ordinal = if published == scaled(FIRST_CLIENT_RESIZE) {
        1
    } else if published == scaled(NEXT_CLIENT_RESIZE) {
        2
    } else {
        return;
    };
    let progress = SCALE_COMMIT_PROGRESS.load(Ordering::Relaxed);
    if progress == u8::MAX {
        return;
    }
    if EXTERNAL_STATE.load(Ordering::Relaxed) != 2
        || (frame.x, frame.y) != (520, 330)
        || (progress != ordinal - 1 && progress != ordinal)
    {
        SCALE_COMMIT_PROGRESS.store(u8::MAX, Ordering::Relaxed);
        complete_geometry(&format!(
            "scale buffer {ordinal} was published out of order or at an unexpected position: {frame:?}"
        ));
        return;
    }
    if ordinal != progress {
        SCALE_COMMIT_PROGRESS.store(ordinal, Ordering::Relaxed);
        println!("geometry external published scale buffer {ordinal}");
    }
}

unsafe extern "C" fn mark_scale_nested_idle(_: Object) -> c_int {
    SCALE_NESTED_IDLE_RAN.store(true, Ordering::Relaxed);
    0
}

unsafe fn verify_pending_scale_commit(api: &Mutter, window: Object) -> Result<(), String> {
    let mut before = Rect::default();
    // SAFETY: The constraint is executing synchronously on the compositor
    // thread. GLib borrows its current source and the source's name, while
    // the constraint keeps the window live for the two frame reads.
    unsafe {
        let source = g_main_current_source();
        if source.is_null() {
            return Err("client resize was not dispatched by a GLib source".into());
        }
        let name = g_source_get_name(source);
        let recursive = g_source_get_can_recurse(source) != 0;
        if name.is_null() || CStr::from_ptr(name) != c"[mutter] Wayland events" || recursive {
            return Err(
                "client resize did not run under Mutter's non-recursive Wayland source".into(),
            );
        }
        println!("geometry external Wayland event source can-recurse={recursive}");
        (api.frame)(window, &mut before);
    }
    std::fs::write("/run/test/gr8-scale-send-next-commit", [])
        .map_err(|error| error.to_string())?;
    if !pump_geometry_callbacks(|| Path::new("/run/test/gr8-scale-next-commit-flushed").exists()) {
        return Err("second buffer was not flushed during the scale callback".into());
    }

    // Dispatch a fresh idle after the client flush, while the Wayland
    // source remains inside its previous dispatch.
    // SAFETY: The idle callback uses only static state and borrows no object.
    unsafe { g_idle_add(mark_scale_nested_idle, ptr::null_mut()) };
    if !pump_geometry_callbacks(|| SCALE_NESTED_IDLE_RAN.load(Ordering::Relaxed)) {
        return Err("nested main context did not dispatch the observer idle".into());
    }
    let mut after = Rect::default();
    // SAFETY: The callback still borrows the same live MetaWindow.
    unsafe { (api.frame)(window, &mut after) };
    if before != after || (after.x, after.y) != (520, 330) {
        return Err(format!(
            "frame changed before the scale callback returned: {before:?} to {after:?}"
        ));
    }
    println!("geometry external second buffer remained pending during scale callback");
    Ok(())
}

unsafe extern "C" fn initialize_constraint(interface: *mut ExternalInterface, _: Object) {
    // SAFETY: GObject supplies a writable MetaExternalConstraint vtable.
    unsafe { (*interface).constrain = Some(reenter_constraint) };
}

const RESERVED_HEIGHT: c_int = 270;

unsafe fn install_top_strut(
    api: &Mutter,
    workspace: Object,
    monitor: c_int,
) -> Result<(), &'static str> {
    const TOP: c_uint = 1 << 2;
    let mut area = Rect::default();
    // SAFETY: The caller supplies live workspace and monitor identities. Both
    // calls borrow the initialized local storage and do not retain its address.
    unsafe {
        (api.work_area)(workspace, monitor, &mut area);
        let mut strut = Strut {
            rect: Rect {
                x: area.x,
                y: 0,
                width: area.width,
                height: RESERVED_HEIGHT,
            },
            side: TOP,
        };
        let mut list = StrutList {
            data: &mut strut,
            next: ptr::null_mut(),
        };
        (api.set_struts)(workspace, &mut list);
        // Force cache reconstruction before the interrupted solve resumes.
        // A dirty-bit check would miss this change.
        (api.work_area)(workspace, monitor, &mut area);
    }
    if area.y != RESERVED_HEIGHT {
        return Err("the new top strut did not update the work area");
    }
    Ok(())
}

unsafe fn prepare_membership_work_area(api: &Mutter, window: Object) -> Result<(), &'static str> {
    // SAFETY: The caller owns a strong reference to a managed window and the
    // native manager keeps both workspace identities alive on this thread.
    unsafe {
        let display = (api.window_display)(window);
        let manager = (api.workspace_manager)(display);
        let active = (api.active_workspace)(manager);
        if (api.workspace)(window) != active {
            return Err("window must start on the active workspace");
        }
        let index = i32::from((api.workspace_index)(active) == 0);
        let mut other = (api.workspace_at)(manager, index);
        if other.is_null() {
            other = (api.append_workspace)(manager, 0, (api.time)(display));
        }
        if other.is_null() || other == active {
            return Err("membership probe has no alternate workspace");
        }
        // The layout is prepared before the outer configure. The callback
        // changes only the tested window's membership, even with cached areas.
        install_top_strut(api, other, (api.monitor)(window))
    }
}

unsafe fn update_constraint_workspace(
    api: &Mutter,
    window: Object,
    mode: GeometryMode,
) -> Result<(), &'static str> {
    // SAFETY: The constraint pins a live window on the compositor main
    // thread. Retain the original workspace across synchronous activation.
    unsafe {
        let display = (api.window_display)(window);
        let manager = (api.workspace_manager)(display);
        let active = (api.active_workspace)(manager);
        match mode {
            GeometryMode::ExternalWorkspaceRoundTrip | GeometryMode::ExternalWorkspaceReplace => {
                let timestamp = (api.time)(display);
                let index = i32::from((api.workspace_index)(active) == 0);
                let mut other = (api.workspace_at)(manager, index);
                if other.is_null() {
                    other = (api.append_workspace)(manager, 0, timestamp);
                }
                if other.is_null() || other == active {
                    return Err("workspace round trip has no alternate workspace");
                }
                g_object_ref(active);
                if mode == GeometryMode::ExternalWorkspaceReplace {
                    let old_index = (api.workspace_index)(active);
                    (api.remove_workspace)(manager, active, timestamp);
                    let replacement = (api.active_workspace)(manager);
                    // The held reference prevents pointer reuse. Query the
                    // manager list to confirm the previous index is reused.
                    let replaced =
                        replacement != active && (api.workspace_at)(manager, old_index) != active;
                    let recreated = (api.append_workspace)(manager, 0, timestamp);
                    g_object_unref(active);
                    if !replaced || recreated.is_null() || recreated == replacement {
                        return Err("workspace replacement did not detach and recreate");
                    }
                    println!("geometry external workspace detached and recreated");
                    return Ok(());
                }
                (api.activate_workspace)(other, timestamp);
                let switched = (api.active_workspace)(manager) == other;
                (api.activate_workspace)(active, timestamp);
                let returned = (api.active_workspace)(manager) == active;
                g_object_unref(active);
                if !switched || !returned {
                    return Err("workspace round trip did not use both workspaces");
                }
                println!("geometry external workspace round trip complete");
            }
            GeometryMode::ExternalWorkspaceMembership => {
                let index = i32::from((api.workspace_index)(active) == 0);
                let other = (api.workspace_at)(manager, index);
                if other.is_null() || other == active {
                    return Err("membership probe lost its prepared workspace");
                }
                let mut before = Rect::default();
                let mut after = Rect::default();
                (api.window_work_area)(window, &mut before);
                (api.change_workspace)(window, other);
                (api.window_work_area)(window, &mut after);
                if (api.workspace)(window) != other
                    || (api.active_workspace)(manager) != active
                    || before.y == after.y
                    || after.y != RESERVED_HEIGHT
                {
                    return Err("workspace membership did not select the prepared work area");
                }
                println!("geometry external window work area moved to y={}", after.y);
            }
            GeometryMode::ExternalStrut => {
                install_top_strut(api, active, (api.monitor)(window))?;
                println!("geometry external work area rebuilt at y={RESERVED_HEIGHT}");
            }
            _ => unreachable!(),
        }
    }
    Ok(())
}

unsafe extern "C" fn reenter_constraint(
    _: Object,
    window: Object,
    info: *mut ExternalInfo,
) -> c_int {
    // SAFETY: Mutter lends both parameters for the synchronous callback.
    // Copy the proposal before recursive entry can run the solver again.
    let (x, y, flags) = unsafe {
        let info = &*info;
        let rect = &*info.proposed;
        (rect.x, rect.y, info.flags)
    };
    let Some(mode) = GeometryMode::from_env() else {
        return 0;
    };
    let protocol = mode.external_protocol();
    let matches_request = if protocol {
        flags & EXTERNAL_CONSTRAINT_RESIZE != 0
    } else {
        (x, y) == (240, 210)
    };
    if matches_request
        && mode.changes_workspace_layout()
        && EXTERNAL_STATE.load(Ordering::Relaxed) == 2
    {
        println!("geometry external stale callback resumed");
        return 0;
    }
    if !matches_request
        || EXTERNAL_STATE
            .compare_exchange(0, 1, Ordering::Relaxed, Ordering::Relaxed)
            .is_err()
    {
        return 0;
    }
    let api = MUTTER.get().unwrap();
    println!("geometry external receives {x},{y}");
    if mode.changes_workspace_layout() {
        // SAFETY: The current constraint invocation owns the live window.
        match unsafe { update_constraint_workspace(api, window, mode) } {
            Ok(()) => EXTERNAL_STATE.store(2, Ordering::Relaxed),
            Err(error) => complete_geometry(error),
        }
        return 0;
    }
    if let Some((before, _)) = mode.scale_transition() {
        // SAFETY: The external constraint callback borrows the window.
        if let Err(error) = unsafe { check_backend_scale(api, window, before, "before callback") } {
            complete_geometry(&error);
            return 0;
        }
    }
    // SAFETY: Mutter keeps the window live throughout this callback.
    unsafe {
        (api.move_frame)(window, 0, 520, 330);
        log_geometry(api, window, "external after nested");
    }
    if let Some((_, after)) = mode.scale_transition() {
        let scale = after.to_string();
        let result = if mode == GeometryMode::ExternalScaleRemove {
            apply_nested_display_layout([
                "set",
                "--layout-mode",
                "physical",
                "--logical-monitor",
                "--monitor",
                "Meta-1",
                "--primary",
                "--scale",
                "1",
                "--x",
                "0",
                "--y",
                "0",
            ])
        } else {
            apply_nested_display_layout([
                "set",
                "--layout-mode",
                "physical",
                "--logical-monitor",
                "--monitor",
                "Meta-0",
                "--primary",
                "--scale",
                &scale,
                "--x",
                "0",
                "--y",
                "0",
                "--logical-monitor",
                "--monitor",
                "Meta-1",
                "--scale",
                "1",
                "--x",
                "1920",
                "--y",
                "0",
            ])
        };
        if let Err(error) = result {
            complete_geometry(&error);
            return 0;
        }
        // SAFETY: Mutter still keeps the same window live in this callback.
        if let Err(error) =
            unsafe { check_backend_scale(api, window, after, "after output change") }
        {
            complete_geometry(&error);
            return 0;
        }
        if mode.overlapping_scale_commits() {
            // SAFETY: The callback still borrows the same native window.
            if let Err(error) = unsafe { verify_pending_scale_commit(api, window) } {
                complete_geometry(&error);
                return 0;
            }
        }
    }
    EXTERNAL_STATE.store(2, Ordering::Relaxed);
    if protocol {
        // SAFETY: The idle owns one strong reference which its destroy
        // callback releases, independent of the constraint object.
        unsafe {
            g_idle_add_full(
                200,
                finish_external_protocol,
                g_object_ref(window),
                g_object_unref,
            );
        }
    }
    0
}

unsafe extern "C" fn finish_external_protocol(window: Object) -> c_int {
    let api = MUTTER.get().unwrap();
    // SAFETY: The idle source owns a strong reference to this window.
    unsafe { log_geometry(api, window, "external after client request") };
    if let Some((mode, scale)) = GeometryMode::from_env()
        .and_then(|mode| mode.scale_transition().map(|(_, scale)| (mode, scale)))
    {
        if mode.overlapping_scale_commits() {
            if !pump_geometry_callbacks(|| SCALE_COMMIT_PROGRESS.load(Ordering::Relaxed) >= 2) {
                complete_geometry("the compositor did not publish both scale buffers");
                return 0;
            }
            if SCALE_COMMIT_PROGRESS.load(Ordering::Relaxed) != 2 {
                return 0;
            }
        }
        // SAFETY: The idle owns the window and the timeout keeps a separate ref.
        unsafe {
            if let Err(error) = verify_scaled_geometry(
                api,
                window,
                scale,
                mode.final_client_size(),
                "after client resize",
            ) {
                complete_geometry(&error);
                return 0;
            }
            if let Err(error) = std::fs::write("/run/test/gr8-scale-frame-ready", []) {
                complete_geometry(&error.to_string());
                return 0;
            }
            g_timeout_add_full(
                200,
                10,
                finish_scale_ack,
                g_object_ref(window),
                g_object_unref,
            );
        }
        return 0;
    }
    complete_geometry("ok");
    0
}

unsafe fn check_backend_scale(
    api: &Mutter,
    window: Object,
    expected: c_int,
    stage: &str,
) -> Result<(), String> {
    let address = private_symbol(api, "meta_window_wayland_get_geometry_scale")
        .ok_or("integer scale test requires an unstripped staged libmutter")?;
    // SAFETY: The address and declaration belong to the same pinned Mutter
    // library. The caller pins a native Wayland window.
    let live_scale = unsafe {
        let scale = mem::transmute::<Object, unsafe extern "C" fn(Object) -> c_int>(address);
        scale(window)
    };
    println!("geometry external {stage} backend-scale={live_scale}");
    if live_scale != expected {
        return Err(format!(
            "{stage}: expected backend scale {expected}, got {live_scale}"
        ));
    }
    Ok(())
}

unsafe fn verify_scaled_geometry(
    api: &Mutter,
    window: Object,
    scale: c_int,
    (width, height): (c_int, c_int),
    stage: &str,
) -> Result<(), String> {
    let mut frame = Rect::default();
    let mut buffer = Rect::default();
    // SAFETY: The caller owns a strong reference to a native Wayland window
    // and both getters write to initialized rectangle storage.
    unsafe {
        check_backend_scale(api, window, scale, stage)?;
        (api.frame)(window, &mut frame);
        (api.buffer)(window, &mut buffer);
    }
    println!(
        "geometry external {stage} frame={},{} {}x{} buffer={},{} {}x{}",
        frame.x,
        frame.y,
        frame.width,
        frame.height,
        buffer.x,
        buffer.y,
        buffer.width,
        buffer.height,
    );
    let expected = (520, 330, width * scale, height * scale);
    for (name, rect) in [("frame", frame), ("buffer", buffer)] {
        let actual = (rect.x, rect.y, rect.width, rect.height);
        if actual != expected {
            return Err(format!(
                "{stage}: expected {name} {expected:?}, got {actual:?}"
            ));
        }
    }
    Ok(())
}

unsafe extern "C" fn finish_scale_ack(window: Object) -> c_int {
    if !Path::new("/run/test/gr8-scale-client-acked").exists() {
        return 1;
    }
    let mode = GeometryMode::from_env().unwrap();
    if mode.overlapping_scale_commits() && SCALE_COMMIT_PROGRESS.load(Ordering::Relaxed) != 2 {
        return 0;
    }
    let (_, scale) = mode.scale_transition().unwrap();
    let api = MUTTER.get().unwrap();
    // SAFETY: The timeout source still owns a strong reference to the window.
    match unsafe {
        verify_scaled_geometry(
            api,
            window,
            scale,
            mode.final_client_size(),
            "after configure acknowledgement",
        )
    } {
        Ok(()) => complete_geometry("ok"),
        Err(error) => complete_geometry(&error),
    }
    0
}

unsafe fn start_external_constraint(api: &Mutter, window: Object, protocol: bool) {
    type ConstraintType = unsafe extern "C" fn() -> usize;
    type ChangeConstraint = unsafe extern "C" fn(Object, Object);
    // SAFETY: These public ABI entries match Mutter's declarations. The
    // caller pins the window and GObject supplies the parent type sizes.
    unsafe {
        let type_symbol = next_symbol(c"meta_external_constraint_get_type");
        let add_symbol = next_symbol(c"meta_window_add_external_constraint");
        let remove_symbol = next_symbol(c"meta_window_remove_external_constraint");
        if type_symbol.is_null() || add_symbol.is_null() || remove_symbol.is_null() {
            complete_geometry("MetaExternalConstraint ABI unavailable");
            return;
        }
        let external_type = mem::transmute::<Object, ConstraintType>(type_symbol)();
        let add = mem::transmute::<Object, ChangeConstraint>(add_symbol);
        let remove = mem::transmute::<Object, ChangeConstraint>(remove_symbol);
        let parent = g_object_get_type();
        let mut query = mem::MaybeUninit::uninit();
        g_type_query(parent, query.as_mut_ptr());
        let query = query.assume_init();
        let child_type = g_type_register_static_simple(
            parent,
            c"Gr8ExternalConstraintAudit".as_ptr(),
            query.class_size,
            None,
            query.instance_size,
            None,
            0,
        );
        let interface = InterfaceInfo {
            init: Some(initialize_constraint),
            finalize: None,
            data: ptr::null_mut(),
        };
        g_type_add_interface_static(child_type, external_type, &interface);
        let constraint = g_object_new(child_type, ptr::null());
        add(window, constraint);
        if protocol {
            g_object_unref(constraint);
            if let Err(error) = std::fs::write("/run/test/gr8-external-armed", []) {
                complete_geometry(&format!("external constraint ready marker: {error}"));
            }
            return;
        }
        let changes_layout =
            GeometryMode::from_env().is_some_and(GeometryMode::changes_workspace_layout);
        // Either callback may be visited first. The second fixture exposes
        // stale dispatch irrespective of hash-table iteration order.
        let second = if changes_layout {
            let second = g_object_new(child_type, ptr::null());
            add(window, second);
            Some(second)
        } else {
            None
        };
        (api.move_frame)(window, 0, 240, 210);
        log_geometry(api, window, "external after outer");
        remove(window, constraint);
        g_object_unref(constraint);
        if let Some(second) = second {
            remove(window, second);
            g_object_unref(second);
        }
        if EXTERNAL_STATE.load(Ordering::Relaxed) != 2 {
            complete_geometry("external constraint did not complete");
            return;
        }
        if changes_layout {
            (api.move_frame)(window, 0, 240, 210);
            log_geometry(api, window, "external after retry");
        }
    }
    complete_geometry("ok");
}
