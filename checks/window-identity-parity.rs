// SPDX-License-Identifier: GPL-2.0-or-later

//! Compare the independent window allocators with Mutter's archived C code.

use std::{
    cell::UnsafeCell,
    ffi::{CStr, CString, c_int, c_void},
    fs, mem,
    path::Path,
    process::Command,
    sync::atomic::{AtomicU32, Ordering},
};

mod allocator {
    include!("../mutter/src/core/window-identity.rs");

    pub fn from_checkpoint(stamp: u64, base: u64, ordinal: u64, draw: u32) -> (u64, u64) {
        let mut identities = ProcessIdentities {
            next_stamp: stamp,
            capture_base: base,
            next_capture_ordinal: ordinal,
        };
        (
            identities.allocate_stamp(),
            identities.allocate_capture(|| draw),
        )
    }
}

const REFERENCE: &str = "9134e3a5869ce232bf95b77519005865747ba603";
const SEED: u64 = 0x79f0_b6d5_1b8c_4f79;
const STEPS: usize = 4096;
static ENTROPY: AtomicU32 = AtomicU32::new(0);
static DRAWS: AtomicU32 = AtomicU32::new(0);

type Handle = *mut c_void;
type Stamp = unsafe extern "C" fn() -> u64;
type DisplayNext = unsafe extern "C" fn(*mut u32) -> u32;
type Capture = unsafe extern "C" fn(Handle) -> u64;
type SetDraw = unsafe extern "C" fn(u32);
type DrawCount = unsafe extern "C" fn() -> u32;
type StampAt = unsafe extern "C" fn(u64) -> u64;
type CaptureAt = unsafe extern "C" fn(u64, u64) -> u64;

// SAFETY: Linux dynamic loader and the private Rust fixture ABI.
#[link(name = "dl")]
unsafe extern "C" {
    fn dlopen(name: *const std::ffi::c_char, flags: c_int) -> Handle;
    fn dlsym(handle: Handle, name: *const std::ffi::c_char) -> Handle;
    fn dlclose(handle: Handle) -> c_int;

    fn gr8_display_window_sequence_init(sequence: *mut u32);
    fn gr8_display_window_sequence_allocate(sequence: *const u32) -> u32;
    fn gr8_window_stamp_allocate() -> u64;
    fn gr8_capture_window_id_allocate(random: unsafe extern "C" fn() -> u32) -> u64;
}

unsafe extern "C" fn draw() -> u32 {
    DRAWS.fetch_add(1, Ordering::Relaxed);
    ENTROPY.load(Ordering::Relaxed)
}

fn pinned(path: &str) -> String {
    let output = Command::new("git")
        .args(["show", &format!("{REFERENCE}:{path}")])
        .output()
        .expect("read the pinned C source");
    assert!(output.status.success());
    String::from_utf8(output.stdout).expect("UTF-8 C source")
}

fn statement<'a>(source: &'a str, prefix: &str) -> &'a str {
    let from = source.find(prefix).expect("start of pinned statement");
    let length = source[from..].find(';').expect("end of pinned statement");
    &source[from..=from + length]
}

fn fixture() -> CString {
    let window = pinned("src/core/window.c");
    let display = pinned("src/core/display.c");
    let stamp_state = statement(&window, "static guint64 next_window_stamp =");
    let stamp = statement(&window, "window->stamp = next_window_stamp");
    let stable = statement(
        &window,
        "window->stable_sequence = ++display->window_sequence_counter",
    );
    let marker = "uint64_t\nmeta_display_generate_window_id";
    let (_, capture) = display
        .split_once(marker)
        .expect("archived capture allocator");
    let (capture, _) = capture
        .split_once("\n/**")
        .expect("end of capture allocator");
    let (_, capture_arithmetic) = capture
        .split_once("static uint64_t last_window_id;")
        .expect("archived capture state");

    let directory = Path::new("build/window-identity-parity");
    fs::create_dir_all(directory).expect("create fixture directory");
    let source = directory.join("reference.c");
    let output = directory.join("reference.so");
    fs::write(
        &source,
        format!(
            r#"
#include <stdint.h>
#define G_GUINT64_CONSTANT(value) UINT64_C(value)
typedef uint64_t guint64;
typedef struct {{ uint32_t window_sequence_counter; }} MetaDisplay;
typedef struct {{ uint32_t stable_sequence; uint64_t stamp; }} MetaWindow;
static uint32_t entropy, draws;
static uint32_t g_random_int(void) {{ draws++; return entropy; }}
void set_draw(uint32_t value) {{ entropy = value; }}
uint32_t draw_count(void) {{ return draws; }}
{stamp_state}
{marker}{capture}
uint64_t capture_at(uint64_t base_window_id, uint64_t last_window_id) {{ {capture_arithmetic}
uint32_t display_next(MetaDisplay *display) {{
    MetaWindow storage = {{0}};
    MetaWindow *window = &storage;
    {stable}
    return window->stable_sequence;
}}
uint64_t stamp_next(void) {{
    MetaWindow storage = {{0}};
    MetaWindow *window = &storage;
    {stamp}
    return window->stamp;
}}
uint64_t stamp_at(uint64_t next_window_stamp) {{
    MetaWindow storage = {{0}};
    MetaWindow *window = &storage;
    {stamp}
    return window->stamp;
}}
"#
        ),
    )
    .expect("write the pinned allocator adapter");
    let status = Command::new(std::env::var_os("CC").unwrap_or_else(|| "cc".into()))
        .args(["-std=c17", "-shared", "-fPIC", "-Wl,-z,defs"])
        .arg(&source)
        .arg("-o")
        .arg(&output)
        .status()
        .expect("compile the pinned allocator");
    assert!(status.success());
    CString::new(output.as_os_str().as_encoded_bytes()).expect("C fixture pathname")
}

fn main() {
    let path = fixture();
    // SAFETY: This process loads only the freshly compiled authoritative C
    // fixture. Both allocators are called synchronously on this thread.
    unsafe {
        let handle = dlopen(path.as_ptr(), 2);
        assert!(!handle.is_null());
        let get = |symbol: &CStr| {
            let address = dlsym(handle, symbol.as_ptr());
            assert!(!address.is_null());
            address
        };
        let stamp = mem::transmute::<Handle, Stamp>(get(c"stamp_next"));
        let capture = mem::transmute::<Handle, Capture>(get(c"meta_display_generate_window_id"));
        let stable = mem::transmute::<Handle, DisplayNext>(get(c"display_next"));
        let set_draw = mem::transmute::<Handle, SetDraw>(get(c"set_draw"));
        let draw_count = mem::transmute::<Handle, DrawCount>(get(c"draw_count"));
        let stamp_at = mem::transmute::<Handle, StampAt>(get(c"stamp_at"));
        let capture_at = mem::transmute::<Handle, CaptureAt>(get(c"capture_at"));

        let mut seed = SEED;
        let mut native = [0; 2];
        let rust = [UnsafeCell::new(0), UnsafeCell::new(0)];
        for state in &rust {
            gr8_display_window_sequence_init(state.get());
        }
        for step in 0..STEPS {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            let display = (seed & 1) as usize;
            let draw_value = match step {
                0 | 1 => u32::MAX,
                2 => 0,
                _ => seed as u32,
            };
            set_draw(draw_value);
            ENTROPY.store(draw_value, Ordering::Relaxed);
            assert_eq!(gr8_window_stamp_allocate(), stamp());
            assert_eq!(
                gr8_display_window_sequence_allocate(rust[display].get()),
                stable(&mut native[display])
            );
            let old_draws = draw_count();
            let new_draws = DRAWS.load(Ordering::Relaxed);
            assert_eq!(
                gr8_capture_window_id_allocate(draw),
                capture((&raw mut native[display]).cast())
            );
            assert_eq!(
                draw_count() - old_draws,
                DRAWS.load(Ordering::Relaxed) - new_draws
            );
            let ordinal = u64::MAX - (seed % 8);
            let base = if seed & 4 == 0 {
                0
            } else {
                u64::from(seed as u32)
            };
            assert_eq!(
                allocator::from_checkpoint(ordinal, base, ordinal, draw_value),
                (stamp_at(ordinal), capture_at(base, ordinal))
            );

            let mut native_checkpoint = u32::MAX - (seed % 4) as u32;
            let rust_checkpoint = UnsafeCell::new(native_checkpoint);
            assert_eq!(
                gr8_display_window_sequence_allocate(rust_checkpoint.get()),
                stable(&mut native_checkpoint)
            );
        }
        assert_eq!(DRAWS.load(Ordering::Relaxed), 3);
        dlclose(handle);
    }
    println!(
        "{STEPS} allocator sequences and wrap checkpoints matched Mutter 51.1 (seed {SEED:#x})"
    );
}
