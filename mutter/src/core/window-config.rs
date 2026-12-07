// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2024 Red Hat Inc.
// Port of meta-window-config.c from Mutter 51.1.

//! Private ABI for the final MetaWindowConfig GObject. It holds one opaque
//! allocation from init through finalize. All calls on it run on the
//! compositor thread. Every &Config is non-null, live, and shared. No
//! Rust borrow spans a GObject reference or toggle notification.

use super::WindowMode;
use crate::geometry::Rectangle;
use core::{
    cell::{Cell, UnsafeCell},
    ffi::{c_int, c_uint, c_void},
    mem::MaybeUninit,
    ptr,
};

#[derive(Clone, Copy)]
struct Values {
    rect: Rectangle,
    mode: WindowMode,
    monitor: c_int,
    fraction: f64,
    saved: Rectangle,
    has_saved: bool,
    initial: bool,
    positioned: bool,
}

impl Default for Values {
    fn default() -> Self {
        Self {
            rect: Rectangle::default(),
            mode: WindowMode::default(),
            monitor: -1,
            fraction: -1.0,
            saved: Rectangle::default(),
            has_saved: false,
            initial: false,
            positioned: false,
        }
    }
}

impl Values {
    // Initial and position hints and the current partner do not describe a
    // change of geometry. Keep IEEE comparison, including NaN != NaN.
    fn equivalent(self, other: Self) -> bool {
        self.rect == other.rect
            && self.mode == other.mode
            && self.monitor == other.monitor
            && self.fraction == other.fraction
            && self.has_saved == other.has_saved
            && (!self.has_saved || self.saved == other.saved)
    }
}

// GWeakRef is opaque. The C adapter checks its size and alignment.
type WeakSlot = MaybeUninit<*mut c_void>;

unsafe extern "C" {
    fn g_malloc(size: usize) -> *mut c_void;
    fn g_free(memory: *mut c_void);
    fn g_weak_ref_init(slot: *mut WeakSlot, object: *mut c_void);
    fn g_weak_ref_clear(slot: *mut WeakSlot);
    fn g_weak_ref_get(slot: *mut WeakSlot) -> *mut c_void;
    fn g_weak_ref_set(slot: *mut WeakSlot, object: *mut c_void);
    fn g_object_unref(object: *mut c_void);
}

pub(crate) struct Config {
    values: Cell<Values>,
    partner: UnsafeCell<WeakSlot>,
}

impl Config {
    pub(crate) fn tile_and_fullscreen(&self) -> (c_uint, bool) {
        let mode = self.values.get().mode;
        (mode.tile, mode.fullscreen != 0)
    }

    #[cfg(test)]
    pub(crate) fn test_mode(fullscreen: c_int, tile: c_uint) -> Self {
        Self {
            values: Cell::new(Values {
                mode: WindowMode {
                    fullscreen,
                    tile,
                    ..WindowMode::default()
                },
                ..Values::default()
            }),
            partner: UnsafeCell::new(MaybeUninit::uninit()),
        }
    }

    #[cfg(test)]
    pub(crate) fn replace_test_mode(&self, fullscreen: c_int, tile: c_uint) {
        gr8_config_set_fullscreen(self, fullscreen);
        gr8_config_set_tile(self, tile);
    }

    fn update(&self, edit: impl FnOnce(&mut Values)) {
        let mut values = self.values.get();
        edit(&mut values);
        self.values.set(values);
    }
}

#[unsafe(no_mangle)]
extern "C" fn gr8_config_new() -> *mut Config {
    // SAFETY: g_malloc returns storage aligned for fundamental C types or
    // aborts. No field requires extended alignment. Initialize the weak
    // reference only at its permanent address.
    unsafe {
        let config = g_malloc(size_of::<Config>()).cast::<Config>();
        config.write(Config {
            values: Cell::new(Values::default()),
            partner: UnsafeCell::new(MaybeUninit::uninit()),
        });
        g_weak_ref_init((*config).partner.get(), ptr::null_mut());
        config
    }
}

/// # Safety
/// The finalizing GObject exclusively owns this live allocation. All
/// borrowed saved rectangles expire with it.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_config_free(config: *mut Config) {
    // SAFETY: Pair one clear with init before releasing the stationary slot.
    unsafe {
        g_weak_ref_clear((*config).partner.get());
        config.drop_in_place();
        g_free(config.cast());
    }
}

/// # Safety
/// The owner is live. A non-null result transfers one reference.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_config_ref_partner(config: *const Config) -> *mut c_void {
    // SAFETY: GLib exclusively manages the initialized slot. The caller
    // must release the returned strong reference when non-null.
    unsafe { g_weak_ref_get((*config).partner.get()) }
}

/// # Safety
/// The owner is live and the partner is null or a referenced GObject.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_config_set_partner(config: *mut Config, partner: *mut c_void) {
    // SAFETY: The slot stays in place through clear, even after replacement.
    unsafe { g_weak_ref_set((*config).partner.get(), partner) };
}

/// # Safety
/// The caller supplies two live owners and pins the destination.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_config_copy(config: *mut Config, source: *const Config) {
    if ptr::eq(config, source) {
        return;
    }
    // SAFETY: Snapshot source values before any toggle callbacks. No
    // source access follows the upgrade. Pin the partner until the
    // independent weak slot is installed and release it as the last step.
    unsafe {
        let values = (*source).values.get();
        let partner = gr8_config_ref_partner(source);
        (*config).values.set(values);
        gr8_config_set_partner(config, partner);
        if !partner.is_null() {
            g_object_unref(partner);
        }
    }
}

#[unsafe(no_mangle)]
extern "C" fn gr8_config_equivalent(a: &Config, b: &Config) -> c_int {
    a.values.get().equivalent(b.values.get()).into()
}

#[unsafe(no_mangle)]
extern "C" fn gr8_config_rect(config: &Config) -> Rectangle {
    config.values.get().rect
}

#[unsafe(no_mangle)]
extern "C" fn gr8_config_set_rect(config: &Config, rect: Rectangle, position: c_int) {
    config.update(|v| {
        v.rect = rect;
        v.positioned |= position != 0;
    });
}

#[unsafe(no_mangle)]
extern "C" fn gr8_config_set_position(config: &Config, x: c_int, y: c_int) {
    config.update(|v| {
        v.rect.x = x;
        v.rect.y = y;
        v.positioned = true;
    });
}

#[unsafe(no_mangle)]
extern "C" fn gr8_config_set_size(config: &Config, width: c_int, height: c_int) {
    config.update(|v| {
        v.rect.width = width;
        v.rect.height = height;
    });
}

#[unsafe(no_mangle)]
extern "C" fn gr8_config_saved_rect(config: &Config) -> *const Rectangle {
    if !config.values.get().has_saved {
        return ptr::null();
    }
    // SAFETY: The allocation remains stationary through finalize. The slot
    // always exists, even after copying an absent saved rectangle. Derive
    // the pointer from the cell itself so in-place updates remain visible.
    unsafe { &raw const (*config.values.as_ptr()).saved }
}

#[unsafe(no_mangle)]
extern "C" fn gr8_config_save_rect(config: &Config, rect: Rectangle) {
    config.update(|v| {
        v.saved = rect;
        v.has_saved = true;
    });
}

#[unsafe(no_mangle)]
extern "C" fn gr8_config_initial(config: &Config) -> c_int {
    config.values.get().initial.into()
}

#[unsafe(no_mangle)]
extern "C" fn gr8_config_set_initial(config: &Config) {
    config.update(|v| v.initial = true);
}

#[unsafe(no_mangle)]
extern "C" fn gr8_config_positioned(config: &Config) -> c_int {
    config.values.get().positioned.into()
}

#[unsafe(no_mangle)]
extern "C" fn gr8_config_set_positioned(config: &Config) {
    config.update(|v| v.positioned = true);
}

#[unsafe(no_mangle)]
extern "C" fn gr8_config_fullscreen(config: &Config) -> c_int {
    config.values.get().mode.fullscreen
}

#[unsafe(no_mangle)]
extern "C" fn gr8_config_set_fullscreen(config: &Config, fullscreen: c_int) {
    config.update(|v| v.mode.fullscreen = fullscreen);
}

#[unsafe(no_mangle)]
extern "C" fn gr8_config_axes(config: &Config) -> c_uint {
    config.values.get().mode.maximized
}

#[unsafe(no_mangle)]
extern "C" fn gr8_config_update_axes(config: &Config, set: c_uint, clear: c_uint) {
    config.update(|v| v.mode.update_axes(set, clear));
}

#[unsafe(no_mangle)]
extern "C" fn gr8_config_status(config: &Config) -> c_uint {
    config.values.get().mode.status()
}

#[unsafe(no_mangle)]
extern "C" fn gr8_config_tile(config: &Config) -> c_uint {
    config.values.get().mode.tile
}

#[unsafe(no_mangle)]
extern "C" fn gr8_config_set_tile(config: &Config, tile: c_uint) {
    config.update(|v| v.mode.tile = tile);
}

#[unsafe(no_mangle)]
extern "C" fn gr8_config_monitor(config: &Config) -> c_int {
    config.values.get().monitor
}

#[unsafe(no_mangle)]
extern "C" fn gr8_config_set_monitor(config: &Config, monitor: c_int) {
    config.update(|v| v.monitor = monitor);
}

#[unsafe(no_mangle)]
extern "C" fn gr8_config_fraction(config: &Config) -> f64 {
    config.values.get().fraction
}

#[unsafe(no_mangle)]
extern "C" fn gr8_config_set_fraction(config: &Config, fraction: f64) {
    config.update(|v| v.fraction = fraction);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comparison_skips_hints_and_absent_saved_geometry() {
        let mut a = Values::default();
        let mut b = a;
        b.initial = true;
        b.positioned = true;
        b.saved.x = -1;
        assert!(a.equivalent(b));
        b.has_saved = true;
        assert!(!a.equivalent(b));
        a.has_saved = true;
        assert!(!a.equivalent(b));
        a.saved = b.saved;
        assert!(a.equivalent(b));
    }
}
