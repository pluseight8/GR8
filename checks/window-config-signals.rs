// SPDX-License-Identifier: GPL-2.0-or-later

//! Test-only observer for the Mutter library loaded by a disposable GNOME Shell.

use std::{
    env,
    ffi::{CStr, OsStr, c_char, c_int, c_uint, c_ulong, c_void},
    mem,
    os::unix::ffi::OsStrExt,
    path::Path,
    process::Command,
    ptr,
    sync::{
        OnceLock,
        atomic::{AtomicU8, Ordering},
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

#[derive(Default)]
#[repr(C)]
struct Rect {
    x: c_int,
    y: c_int,
    width: c_int,
    height: c_int,
}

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
    fn g_idle_add_full(
        priority: c_int,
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
    workspace: unsafe extern "C" fn(Object) -> Object,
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
}

static MUTTER: OnceLock<Mutter> = OnceLock::new();
static AXIS_PROGRESS: AtomicU8 = AtomicU8::new(0);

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
        workspace: function!(
            c"meta_window_get_workspace",
            unsafe extern "C" fn(Object) -> Object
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
    })
}

fn trace_title() -> Option<&'static [u8]> {
    let disposable = env::var("HOME").as_deref() == Ok("/home/test")
        && env::var("XDG_RUNTIME_DIR").as_deref() == Ok("/run/test")
        && env::var("GSETTINGS_BACKEND").as_deref() == Ok("memory")
        && ["/run/user", "/dev/input", "/dev/dri"]
            .into_iter()
            .all(|path| !Path::new(path).exists())
        && env::current_exe().is_ok_and(|exe| exe == Path::new("/usr/bin/gnome-shell"));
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
        let name = CStr::from_ptr(data).to_string_lossy();
        if name == "unmanaged" && AXIS_PROGRESS.load(Ordering::Relaxed) == 3 {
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
            "gobject {name} frame={},{} {}x{} workspace={workspace}",
            frame.x, frame.y, frame.width, frame.height,
        );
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
            if name != "meta_window_process_config" || !matches!(kind, "t" | "T") {
                return None;
            }
            usize::from_str_radix(offset, 16).ok()
        })?;
        let address = origin.base.wrapping_byte_add(offset);
        let mut target = mem::MaybeUninit::uninit();
        if dladdr(address, target.as_mut_ptr()) == 0 || target.assume_init().base != origin.base {
            return None;
        }
        Some(mem::transmute::<Object, unsafe extern "C" fn(Object, Object)>(address))
    }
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
            }
        }
        result
    }
}
