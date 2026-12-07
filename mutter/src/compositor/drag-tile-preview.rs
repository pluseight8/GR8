// SPDX-License-Identifier: GPL-2.0-or-later
// Port of Mutter 51.1's interactive tile preview.
// Original license notices remain in meta-window-drag.c.

use core::ffi::{c_char, c_int, c_uint, c_void};
use core::mem::{align_of, size_of};

const TILE_NONE: c_uint = 0;
const TILE_LEFT: c_uint = 1;
const TILE_RIGHT: c_uint = 2;
const TILE_MAXIMIZED: c_uint = 3;
const PREVIEW_TIMEOUT_MS: c_uint = 200;

type Handle = *mut c_void;
type Timeout = unsafe extern "C" fn(Handle) -> c_int;

#[repr(C)]
struct TilePreviewHooks {
    get_window: unsafe extern "C" fn(Handle) -> Handle,
    is_tiled: unsafe extern "C" fn(Handle) -> c_int,
    is_maximized: unsafe extern "C" fn(Handle) -> c_int,
    show: unsafe extern "C" fn(Handle, *const TilePreview),
    hide: unsafe extern "C" fn(Handle),
    add_timeout: unsafe extern "C" fn(c_uint, Timeout, Handle) -> c_uint,
    name_source: unsafe extern "C" fn(c_uint, *const c_char),
    remove_source: unsafe extern "C" fn(c_uint) -> c_int,
    timeout: Timeout,
}

#[derive(Default)]
struct TilePreview {
    mode: c_uint,
    source_id: c_uint,
}

const _: () = {
    assert!(size_of::<TilePreview>() <= size_of::<[c_uint; 2]>());
    assert!(align_of::<TilePreview>() <= align_of::<[c_uint; 2]>());
    assert!(!core::mem::needs_drop::<TilePreview>());
};

fn needs_preview(
    mode: c_uint,
    is_tiled: impl FnOnce() -> bool,
    is_maximized: impl FnOnce() -> bool,
) -> bool {
    match mode {
        TILE_LEFT | TILE_RIGHT => !is_tiled(),
        TILE_MAXIMIZED => !is_maximized(),
        _ => false,
    }
}

// SAFETY: The compositor thread owns the live preview and an immutable adapter table.
unsafe fn cancel(state: *mut TilePreview, hooks: &TilePreviewHooks) {
    // SAFETY: Detach the source ID before letting native code remove the source.
    let source = unsafe { core::ptr::replace(&raw mut (*state).source_id, 0) };
    if source != 0 {
        // SAFETY: The outstanding source was created on the compositor's thread-default context.
        unsafe { (hooks.remove_source)(source) };
    }
}

/// # Safety
/// The drag constructor owns this aligned, uninitialized storage.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_drag_tile_preview_init(state: *mut TilePreview) {
    // SAFETY: Construction owns the uninitialized storage.
    unsafe { state.write(TilePreview::default()) };
}

/// # Safety
/// The live drag owns its initialized preview on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_drag_tile_preview_get(state: *const TilePreview) -> c_uint {
    // SAFETY: No foreign effect occurs during this read.
    unsafe { (*state).mode }
}

/// # Safety
/// The live drag owns its initialized preview on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_drag_tile_preview_set(state: *mut TilePreview, mode: c_uint) {
    // SAFETY: No foreign effect occurs during this write.
    unsafe { (*state).mode = mode };
}

/// # Safety
/// The live drag owns the initialized preview. Its window and the immutable
/// adapter table are available on the compositor thread while preparing the effect.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_drag_tile_preview_refresh(
    state: *mut TilePreview,
    drag: Handle,
    hooks: *const TilePreviewHooks,
) {
    // SAFETY: Obtain the live window, then clear the source before delivering the compositor effect.
    unsafe {
        let hooks = &*hooks;
        let window = (hooks.get_window)(drag);
        (*state).source_id = 0;
        if window.is_null() {
            return;
        }
        let mode = (*state).mode;
        if needs_preview(
            mode,
            || (hooks.is_tiled)(window) != 0,
            || (hooks.is_maximized)(window) != 0,
        ) {
            (hooks.show)(window, state);
        } else {
            (hooks.hide)(window);
        }
    }
}

/// # Safety
/// The live drag owns the initialized preview on the compositor thread. The
/// timeout borrows the drag and its native dispose cancels any outstanding source.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_drag_tile_preview_update(
    state: *mut TilePreview,
    drag: Handle,
    delay: c_int,
    hooks: *const TilePreviewHooks,
) {
    // SAFETY: MTK attaches the source without dispatching it on this thread. The immutable adapter table outlives all calls.
    unsafe {
        if delay != 0 {
            if (*state).source_id == 0 {
                let id = ((*hooks).add_timeout)(PREVIEW_TIMEOUT_MS, (*hooks).timeout, drag);
                (*state).source_id = id;
                ((*hooks).name_source)(
                    id,
                    c"[mutter] meta_display_update_tile_preview_timeout".as_ptr(),
                );
            }
        } else {
            cancel(state, &*hooks);
            gr8_drag_tile_preview_refresh(state, drag, hooks);
        }
    }
}

/// # Safety
/// The live drag owns the initialized preview and the immutable adapter table
/// is available on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_drag_tile_preview_hide(
    state: *mut TilePreview,
    drag: Handle,
    hooks: *const TilePreviewHooks,
) {
    // SAFETY: Cancel before changing the mode, then hide with no later access to the drag.
    unsafe {
        let hooks = &*hooks;
        cancel(state, hooks);
        (*state).mode = TILE_NONE;
        let window = (hooks.get_window)(drag);
        if !window.is_null() {
            (hooks.hide)(window);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_queries_only_the_requested_layout() {
        assert!(needs_preview(TILE_LEFT, || false, || unreachable!()));
        assert!(!needs_preview(TILE_RIGHT, || true, || unreachable!()));
        assert!(needs_preview(TILE_MAXIMIZED, || unreachable!(), || false));
        assert!(!needs_preview(TILE_MAXIMIZED, || unreachable!(), || true));
        assert!(!needs_preview(
            TILE_NONE,
            || unreachable!(),
            || unreachable!()
        ));
    }
}
