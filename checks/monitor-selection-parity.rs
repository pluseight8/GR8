//! Sample the native Rust monitor selector against the pinned C functions.
use std::ffi::{CStr, CString, c_char, c_float, c_int, c_void};
use std::{fs, path::Path, process::Command};

const REFERENCE: &str = "9134e3a5869ce232bf95b77519005865747ba603";

#[derive(Clone, Copy, Debug)]
#[repr(C)]
struct Rect {
    x: c_int,
    y: c_int,
    width: c_int,
    height: c_int,
}

#[derive(Clone, Copy)]
#[repr(C)]
struct Monitor {
    rect: Rect,
    scale: c_float,
}

type Compare = unsafe extern "C" fn(*const Rect, *const Monitor, usize, c_int) -> c_int;

// SAFETY: Linux loader API. The comparison function is used with the
// generated library still loaded.
#[link(name = "dl")]
unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlerror() -> *const c_char;
    fn dlclose(handle: *mut c_void) -> c_int;
}

fn build_adapter() -> CString {
    let output = Command::new("git")
        .args([
            "show",
            &format!("{REFERENCE}:src/backends/meta-monitor-manager.c"),
        ])
        .output()
        .expect("run git show");
    assert!(output.status.success(), "missing pinned Mutter sources");
    let upstream = String::from_utf8(output.stdout).expect("upstream source is UTF-8");
    let mut source = String::from(ADAPTER_HEADER);
    for symbol in [
        "meta_monitor_manager_get_logical_monitor_from_rect",
        "meta_monitor_manager_get_highest_scale_monitor_from_rect",
    ] {
        let (_, definition) = upstream
            .split_once(&format!("\n{symbol} ("))
            .expect("start of upstream function");
        let (body, _) = definition
            .split_once("\n}\n")
            .expect("end of upstream function");
        source.push_str(&format!(
            "\nstatic MetaLogicalMonitor *\n{symbol} ({body}\n}}\n"
        ));
    }
    source.push_str(ADAPTER_BODY);

    let directory = Path::new("build/monitor-selection-parity");
    fs::create_dir_all(directory).expect("prepare ignored build directory");
    let code = directory.join("reference.c");
    let library = directory.join("reference.so");
    fs::write(&code, source).expect("write reference adapter");
    let mtk = fs::canonicalize("build/original/mtk/mtk").expect("build original Mtk first");
    let cc = std::env::var_os("CC").unwrap_or_else(|| "cc".into());
    let result = Command::new(cc)
        .args(["-std=c17", "-O2", "-shared", "-fPIC", "-Wl,-z,defs"])
        .arg(&code)
        .arg("build/mutter/src/gr8-placement.o")
        .arg(format!("-L{}", mtk.display()))
        .arg(format!("-Wl,-rpath,{}", mtk.display()))
        .arg("-lmutter-mtk-51")
        .args(["-lgobject-2.0", "-lglib-2.0", "-lm", "-o"])
        .arg(&library)
        .status()
        .expect("run native compiler");
    assert!(result.success(), "build monitor reference adapter");
    CString::new(library.as_os_str().as_encoded_bytes()).expect("library path")
}

fn main() {
    let library = build_adapter();
    // SAFETY: Linux dlopen takes a NUL-terminated path and RTLD_NOW is 2.
    let handle = unsafe { dlopen(library.as_ptr(), 2) };
    if handle.is_null() {
        // SAFETY: dlopen failed and dlerror returns a NUL-terminated message.
        panic!("{}", unsafe { CStr::from_ptr(dlerror()) }.to_string_lossy());
    }
    // SAFETY: The adapter defines this symbol using the Compare signature.
    let symbol = unsafe { dlsym(handle, c"compare".as_ptr()) };
    assert!(!symbol.is_null(), "missing comparison adapter");
    // SAFETY: Linux dlsym yields the function address with the matching ABI.
    let compare: Compare = unsafe { std::mem::transmute(symbol) };

    let output = |x, y, width, height, scale| Monitor {
        rect: Rect {
            x,
            y,
            width,
            height,
        },
        scale,
    };
    let layouts = [
        vec![],
        vec![output(0, 0, 1440, 900, 1.0)],
        vec![
            output(-1024, -100, 1024, 768, 1.0),
            output(0, 0, 1920, 1080, 1.5),
        ],
        vec![
            output(0, 0, 1440, 900, 1.0),
            output(1440, 200, 800, 1280, 1.25),
        ],
        vec![
            output(0, 40, 640, 480, 1.25),
            output(820, 120, 600, 900, 1.25),
        ],
        (0..12)
            .map(|i| {
                output(
                    i * 240,
                    (i % 2) * 100,
                    240,
                    560,
                    if i % 2 == 0 { 1.25 } else { 1.0 },
                )
            })
            .collect(),
    ];
    let mut cases = 0;
    for layout in &layouts {
        for x in (-1500..=3000).step_by(101) {
            for y in (-405..=1600).step_by(119) {
                for (width, height) in [
                    (0, 0),
                    (1, 1),
                    (250, 250),
                    (1000, 900),
                    (4300, 800),
                    (400, 2600),
                    (-1, 40),
                ] {
                    let rect = Rect {
                        x,
                        y,
                        width,
                        height,
                    };
                    for scale in [0, 1] {
                        // SAFETY: Both inputs are initialized and live across
                        // the call. The adapter copies the records it needs.
                        let matches =
                            unsafe { compare(&rect, layout.as_ptr(), layout.len(), scale) };
                        assert_ne!(
                            matches, 0,
                            "selection mismatch for {rect:?}, scale mode {scale}"
                        );
                        cases += 1;
                    }
                }
            }
        }
    }
    // SAFETY: handle is live and no further calls use the loaded code.
    assert_eq!(unsafe { dlclose(handle) }, 0);
    println!("{cases} monitor selections matched Mutter 51.1");
}

// The adapter replaces GObjects with snapshots and links the original
// geometry ABI. The selection functions themselves are taken from Git.
const ADAPTER_HEADER: &str = r#"
#include <stddef.h>
typedef struct { int x, y, width, height; } MtkRectangle;
typedef struct { MtkRectangle rect; float scale; } MetaLogicalMonitor;
typedef struct Node { void *data; struct Node *next, *prev; } GList;
typedef struct { GList *logical_monitors; MetaLogicalMonitor *primary_logical_monitor; } MetaMonitorManager;

int mtk_rectangle_contains_point(const MtkRectangle *, int, int);
int mtk_rectangle_intersect(const MtkRectangle *, const MtkRectangle *, MtkRectangle *);
int mtk_rectangle_area(const MtkRectangle *);
static float meta_logical_monitor_get_scale(MetaLogicalMonitor *monitor) { return monitor->scale; }
size_t gr8_choose_monitor(const MtkRectangle *, const MetaLogicalMonitor *, size_t, int);
"#;

const ADAPTER_BODY: &str = r#"
int compare(const MtkRectangle *rect, const MetaLogicalMonitor *layout, size_t count, int by_scale) {
    MetaLogicalMonitor data[16];
    GList nodes[16] = {0};
    if (count > 16) return 0;
    for (size_t i = 0; i < count; ++i) {
        data[i] = layout[i];
        nodes[i].data = &data[i];
        nodes[i].next = i + 1 == count ? NULL : &nodes[i + 1];
    }
    MetaMonitorManager manager = {count ? nodes : NULL, NULL};
    MtkRectangle window = *rect;
    MetaLogicalMonitor *expected = by_scale
        ? meta_monitor_manager_get_highest_scale_monitor_from_rect(&manager, &window)
        : meta_monitor_manager_get_logical_monitor_from_rect(&manager, &window);
    size_t index = expected ? (size_t)(expected - data) : count;
    return index == gr8_choose_monitor(rect, layout, count, by_scale);
}
"#;
