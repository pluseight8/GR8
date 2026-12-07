// SPDX-License-Identifier: GPL-2.0-or-later
// Mutter 51.1 close-dialog ownership. Upstream notices remain in delete.c and window.c.

use core::{
    cell::Cell,
    ffi::{c_char, c_int, c_uint, c_ulong, c_void},
    mem::{align_of, size_of},
    ptr,
};

type Object = *mut c_void;

// SAFETY: These signatures match the GLib and GObject APIs.
unsafe extern "C" {
    fn g_object_ref(object: Object) -> Object;
    fn g_object_unref(object: Object);
    fn g_signal_connect_data(
        object: Object,
        signal: *const c_char,
        callback: unsafe extern "C" fn(Object, c_int, Object),
        data: Object,
        destroy: Option<unsafe extern "C" fn(Object, Object)>,
        flags: c_uint,
    ) -> c_ulong;
    fn g_signal_handler_disconnect(object: Object, handler: c_ulong);
    fn g_timeout_source_new(interval: c_uint) -> Object;
    fn g_source_set_name(source: Object, name: *const c_char);
    fn g_source_set_callback(
        source: Object,
        callback: unsafe extern "C" fn(Object) -> c_int,
        data: Object,
        destroy: Option<unsafe extern "C" fn(Object)>,
    );
    fn g_source_attach(source: Object, context: Object) -> c_uint;
    fn g_source_destroy(source: Object);
    fn g_source_unref(source: Object);
    fn g_main_context_get_thread_default() -> Object;
    fn g_main_current_source() -> Object;
}

#[repr(C)]
struct Services {
    create: unsafe extern "C" fn(Object) -> Object,
    can_focus: unsafe extern "C" fn(Object) -> c_int,
    retry_interval: unsafe extern "C" fn(Object) -> c_uint,
    kill: unsafe extern "C" fn(Object),
    show: unsafe extern "C" fn(Object),
    hide: unsafe extern "C" fn(Object),
    focus: unsafe extern "C" fn(Object),
    is_visible: unsafe extern "C" fn(Object) -> c_int,
}

#[derive(Clone, Copy)]
enum Dialog {
    Empty,
    Creating,
    Connected { object: Object, handler: c_ulong },
    Retired,
}

struct CloseDialog {
    window: Object,
    services: &'static Services,
    dialog: Cell<Dialog>,
    retry: Cell<Object>,
}

const _: () = {
    assert!(size_of::<CloseDialog>() <= size_of::<[usize; 6]>());
    assert!(align_of::<CloseDialog>() <= align_of::<[usize; 6]>());
};

struct ObjectRef(Object);

impl Drop for ObjectRef {
    #[inline(always)]
    fn drop(&mut self) {
        // SAFETY: This pin owns one GObject reference.
        unsafe { g_object_unref(self.0) };
    }
}

impl CloseDialog {
    fn current(&self) -> Object {
        match self.dialog.get() {
            Dialog::Connected { object, .. } => object,
            _ => ptr::null_mut(),
        }
    }
}

/// SAFETY: Initialization provides aligned storage, a live owner window
/// and a static table of native services.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_close_dialog_init(
    state: *mut CloseDialog,
    window: Object,
    services: &'static Services,
) {
    // SAFETY: GObject initialization provides uniquely writable storage.
    unsafe {
        state.write(CloseDialog {
            window,
            services,
            dialog: Cell::new(Dialog::Empty),
            retry: Cell::new(ptr::null_mut()),
        });
    }
}

/// SAFETY: The caller keeps the initialized owner live on its compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_close_dialog_ref(state: *const CloseDialog) -> Object {
    // SAFETY: The owner holds the current dialog's reference, if present.
    let dialog = unsafe { &*state }.current();
    if dialog.is_null() {
        dialog
    } else {
        // SAFETY: The caller receives a full reference to the current object.
        unsafe { g_object_ref(dialog) }
    }
}

/// SAFETY: The caller keeps the initialized owner live on its compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_close_dialog_matches(
    state: *const CloseDialog,
    dialog: Object,
) -> c_int {
    // SAFETY: Read the current identity without invoking native effects.
    c_int::from(unsafe { &*state }.current() == dialog)
}

/// SAFETY: The source, if any, belongs to this live owner on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_close_dialog_cancel_retry(state: *const CloseDialog) {
    // SAFETY: Detach the exact source first, including across nested callbacks.
    let source = unsafe { &*state }.retry.replace(ptr::null_mut());
    if !source.is_null() {
        // SAFETY: The detached slot transferred one live source reference.
        unsafe {
            g_source_destroy(source);
            g_source_unref(source);
        }
    }
}

/// SAFETY: GLib dispatches on the window's thread; unmanage destroys the
/// source before the window can be released.
unsafe extern "C" fn retry_dispatch(data: Object) -> c_int {
    let state = data.cast::<CloseDialog>();
    // SAFETY: Only the current registration may claim this dispatch.
    if unsafe { &*state }.retry.get() == unsafe { g_main_current_source() } {
        // SAFETY: The current source keeps a dispatch reference. Retire our
        // registration before plugin show so a response can schedule again.
        unsafe {
            gr8_window_close_dialog_cancel_retry(state);
            gr8_window_close_dialog_show(state);
        }
    }
    0
}

/// SAFETY: The owned handler is connected only while its initialized window
/// owner lives; the dialog signal and source share the compositor thread.
unsafe extern "C" fn respond(dialog: Object, response: c_int, data: Object) {
    let state = data.cast::<CloseDialog>();
    // SAFETY: The signal handler's data is live until disconnection.
    let (window, current, services) =
        unsafe { ((*state).window, (*state).current(), (*state).services) };
    if current != dialog {
        return;
    }
    // SAFETY: Pin the receiving window through native response effects.
    let window = ObjectRef(unsafe { g_object_ref(window) });
    // META_CLOSE_DIALOG_RESPONSE_FORCE_CLOSE. Other responses wait.
    if response == 1 {
        // SAFETY: The signal has supplied the current dialog for this window.
        unsafe { (services.kill)(window.0) };
        return;
    }
    // SAFETY: The pinned window and owner remain live. Native code only reads
    // liveness, management and the timeout preference.
    let (interval, pending) = unsafe {
        (
            (services.retry_interval)(window.0),
            !(*state).retry.get().is_null(),
        )
    };
    if interval == 0 || pending {
        return;
    }
    // SAFETY: GLib attaches without dispatching here. The owner retains the
    // source's initial reference, and cancels before its own storage is freed.
    unsafe {
        let source = g_timeout_source_new(interval);
        g_source_set_name(
            source,
            c"[mutter] meta_window_close_dialog_timeout".as_ptr(),
        );
        g_source_set_callback(source, retry_dispatch, data, None);
        (*state).retry.set(source);
        g_source_attach(source, g_main_context_get_thread_default());
    }
}

/// SAFETY: The caller owns an initialized window on its compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_close_dialog_show(state: *const CloseDialog) {
    // SAFETY: The caller holds a window reference; pin it for native reentry.
    let (window, dialog, services) = unsafe {
        (
            ObjectRef(g_object_ref((*state).window)),
            (*state).dialog.get(),
            (*state).services,
        )
    };
    if matches!(dialog, Dialog::Empty) {
        // SAFETY: Reserve creation across the plugin call, which may reenter
        // or unmanage the window before returning its full reference.
        let object = unsafe {
            (*state).dialog.set(Dialog::Creating);
            (services.create)(window.0)
        };
        // SAFETY: The window pin keeps its owner readable after plugin creation.
        if !matches!(unsafe { &*state }.dialog.get(), Dialog::Creating) {
            if !object.is_null() {
                // SAFETY: The native constructor transferred a reference.
                unsafe { g_object_unref(object) };
            }
            return;
        }
        if object.is_null() {
            // SAFETY: The window is pinned and still owns the creation reservation.
            unsafe { &*state }.dialog.set(Dialog::Empty);
            return;
        }
        // SAFETY: Connection does not dispatch the signal. State retirement
        // disconnects it before releasing the owning dialog reference.
        unsafe {
            let handler = g_signal_connect_data(
                object,
                c"response".as_ptr(),
                respond,
                state.cast_mut().cast(),
                None,
                0,
            );
            (*state).dialog.set(Dialog::Connected { object, handler });
        }
    }

    // SAFETY: Take a separate pin across the plugin's show and focus calls.
    let dialog = unsafe { gr8_window_close_dialog_ref(state) };
    if dialog.is_null() {
        return;
    }
    let dialog = ObjectRef(dialog);
    // SAFETY: The dialog and window are pinned. The plugin may retire the
    // dialog during show, so check the current identity before focusing.
    unsafe {
        (services.show)(dialog.0);
        if (*state).current() == dialog.0 && (services.can_focus)(window.0) != 0 {
            (services.focus)(dialog.0);
        }
    }
}

/// SAFETY: The caller pins the window during liveness publication and recovery.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_close_dialog_dismiss(state: *const CloseDialog) {
    // SAFETY: Retire any retry before calling the dialog's hide hook.
    let dialog = unsafe {
        gr8_window_close_dialog_cancel_retry(state);
        gr8_window_close_dialog_ref(state)
    };
    if !dialog.is_null() {
        let dialog = ObjectRef(dialog);
        // SAFETY: A local reference keeps the object alive through hide.
        unsafe { ((*state).services.hide)(dialog.0) };
    }
}

/// SAFETY: The owner is live on the compositor thread. Unmanage passes true
/// while the native plugin can still hide its window actor; finalization passes false.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_close_dialog_retire(state: *const CloseDialog, hide: c_int) {
    // SAFETY: Detach the source and handler owner before any plugin effects.
    let old = unsafe {
        gr8_window_close_dialog_cancel_retry(state);
        (*state).dialog.replace(Dialog::Retired)
    };
    let Dialog::Connected { object, handler } = old else {
        return;
    };
    let dialog = ObjectRef(object);
    // SAFETY: This is the connection owned by this exact dialog. A retained
    // dialog cannot issue responses once its window owner has retired.
    unsafe {
        g_signal_handler_disconnect(dialog.0, handler);
        let services = (*state).services;
        if hide != 0 && (services.is_visible)(dialog.0) != 0 {
            (services.hide)(dialog.0);
        }
    }
}
