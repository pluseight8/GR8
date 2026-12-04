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
    let output = Command::new("git")
        .args([
            "show",
            &format!("{REFERENCE}:src/backends/meta-logical-monitor.c"),
        ])
        .output()
        .expect("run git show for monitor geometry");
    assert!(
        output.status.success(),
        "missing pinned logical monitor source"
    );
    let logical_monitor = String::from_utf8(output.stdout).expect("upstream source is UTF-8");
    append_function(
        &mut source,
        &logical_monitor,
        "meta_logical_monitor_has_neighbor",
        "gboolean",
    );
    for symbol in [
        "meta_monitor_manager_get_logical_monitor_from_rect",
        "meta_monitor_manager_get_highest_scale_monitor_from_rect",
        "meta_monitor_manager_get_logical_monitor_neighbor",
    ] {
        append_function(&mut source, &upstream, symbol, "MetaLogicalMonitor *");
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

fn append_function(source: &mut String, upstream: &str, symbol: &str, ret: &str) {
    let (_, definition) = upstream
        .split_once(&format!("\n{symbol} ("))
        .expect("start of upstream function");
    let (body, _) = definition
        .split_once("\n}\n")
        .expect("end of upstream function");
    source.push_str(&format!("\nstatic {ret}\n{symbol} ({body}\n}}\n"));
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
    let origin = output(-240, -100, 240, 560, 1.0);
    let mut neighbor_cases = 0;
    for layout in &layouts {
        for monitor in std::iter::once(&origin).chain(layout) {
            for direction in 0..4 {
                // SAFETY: The original monitor and layout are live snapshots.
                let matches =
                    unsafe { compare(&monitor.rect, layout.as_ptr(), layout.len(), direction + 2) };
                assert_ne!(matches, 0, "neighbor mismatch for direction {direction}");
                neighbor_cases += 1;
            }
        }
    }

    for width in [0, 40, 100] {
        let origin = output(-100, -100, width, 100, 1.0);
        for offset in -102..=102 {
            for direction in 0..4 {
                let (x, y) = match direction {
                    0 => (-100 + offset, -200),
                    1 => (-100 + offset, 0),
                    2 => (-200, -100 + offset),
                    _ => (-100 + width, -100 + offset),
                };
                // Each query includes a one-pixel gap, a competing neighbor,
                // an aligned edge, and a corner touch as the offset varies.
                let mut layout = [
                    output(x + 1, y + 1, 100, 100, 2.0),
                    output(x, y, 100, 100, 1.25),
                    output(x, y, 100, 100, 2.0),
                ];
                for _ in 0..layout.len() {
                    // SAFETY: All snapshots stay live while C and Rust compare.
                    let matches = unsafe {
                        compare(&origin.rect, layout.as_ptr(), layout.len(), direction + 2)
                    };
                    assert_ne!(
                        matches, 0,
                        "direction {direction} width {width} offset {offset}"
                    );
                    neighbor_cases += 1;
                    layout.rotate_left(1);
                }
            }
        }
    }
    // SAFETY: handle is live and no further calls use the loaded code.
    assert_eq!(unsafe { dlclose(handle) }, 0);
    println!("{cases} monitor selections matched Mutter 51.1");
    println!("{neighbor_cases} directional neighbor selections matched Mutter 51.1");
}

// The adapter replaces GObjects with snapshots and links the original
// geometry ABI. The selection functions themselves are taken from Git.
const ADAPTER_HEADER: &str = r#"
#include <stddef.h>
typedef int gboolean;
enum { FALSE, TRUE };
typedef enum { META_DISPLAY_UP, META_DISPLAY_DOWN, META_DISPLAY_LEFT, META_DISPLAY_RIGHT } MetaDisplayDirection;
typedef struct { int x, y, width, height; } MtkRectangle;
typedef struct { MtkRectangle rect; float scale; } MetaLogicalMonitor;
typedef struct Node { void *data; struct Node *next, *prev; } GList;
typedef struct { GList *logical_monitors; MetaLogicalMonitor *primary_logical_monitor; } MetaMonitorManager;

int mtk_rectangle_contains_point(const MtkRectangle *, int, int);
int mtk_rectangle_intersect(const MtkRectangle *, const MtkRectangle *, MtkRectangle *);
int mtk_rectangle_area(const MtkRectangle *);
int mtk_rectangle_vert_overlap(const MtkRectangle *, const MtkRectangle *);
int mtk_rectangle_horiz_overlap(const MtkRectangle *, const MtkRectangle *);
static float meta_logical_monitor_get_scale(MetaLogicalMonitor *monitor) { return monitor->scale; }
size_t gr8_choose_monitor(const MtkRectangle *, const MetaLogicalMonitor *, size_t, int);
"#;

const ADAPTER_BODY: &str = r#"
int compare(const MtkRectangle *rect, const MetaLogicalMonitor *layout, size_t count, int query) {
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
    MetaLogicalMonitor origin = {.rect = *rect};
    MetaLogicalMonitor *expected;
    if (query == 0)
        expected = meta_monitor_manager_get_logical_monitor_from_rect(&manager, &window);
    else if (query == 1)
        expected = meta_monitor_manager_get_highest_scale_monitor_from_rect(&manager, &window);
    else
        expected = meta_monitor_manager_get_logical_monitor_neighbor(&manager, &origin, query - 2);
    size_t index = expected ? (size_t)(expected - data) : count;
    return index == gr8_choose_monitor(rect, layout, count, query);
}
"#;
