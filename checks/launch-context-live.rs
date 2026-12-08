// SPDX-License-Identifier: GPL-2.0-or-later

//! Observe the GAppLaunchContext vfuncs in the paired first-show sessions.

use super::{Cell, Object, c_char, c_int, c_uint, c_ulong, c_void, dlsym, mem, ptr};
use std::ffi::CStr;

const NAME: &CStr = c"GR8 Launch Probe";
const TIMESTAMP: u32 = u32::MAX - 1;

#[link(name = "gio-2.0")]
unsafe extern "C" {
    fn g_app_info_create_from_commandline(
        command: *const c_char,
        name: *const c_char,
        flags: c_uint,
        error: *mut Object,
    ) -> Object;
    fn g_app_launch_context_get_startup_notify_id(
        context: Object,
        info: Object,
        files: Object,
    ) -> *mut c_char;
    fn g_app_launch_context_launch_failed(context: Object, id: *const c_char);
}

#[link(name = "gobject-2.0")]
unsafe extern "C" {
    fn g_signal_handler_disconnect(instance: Object, handler: c_ulong);
}

#[link(name = "glib-2.0")]
unsafe extern "C" {
    fn g_free(memory: Object);
}

#[repr(C)]
struct SequenceList {
    sequence: Object,
    next: *const SequenceList,
}

struct Trace {
    phase: Cell<u8>,
    workspace: c_int,
}

type GetObject = unsafe extern "C" fn(Object) -> Object;
type GetInt = unsafe extern "C" fn(Object) -> c_int;

unsafe extern "C" fn on_sequence(notification: Object, sequence: Object, data: Object) {
    // SAFETY: Signal arguments and the stack trace stay live for the callback.
    // Property and list reads do not emit signals or mutate the borrowed list.
    unsafe {
        let name = symbol!(
            ptr::null_mut(),
            c"meta_startup_sequence_get_name",
            unsafe extern "C" fn(Object) -> *const c_char
        )(sequence);
        if name.is_null() || CStr::from_ptr(name) != NAME {
            return;
        }
        let trace = &*data.cast::<Trace>();
        let completed = symbol!(
            ptr::null_mut(),
            c"meta_startup_sequence_get_completed",
            GetInt
        )(sequence)
            != 0;
        let mut list = symbol!(
            ptr::null_mut(),
            c"meta_startup_notification_get_sequences",
            unsafe extern "C" fn(Object) -> *const SequenceList
        )(notification);
        let mut present = false;
        while let Some(node) = list.as_ref() {
            present |= node.sequence == sequence;
            list = node.next;
        }
        let workspace = symbol!(
            ptr::null_mut(),
            c"meta_startup_sequence_get_workspace",
            GetInt
        )(sequence);
        assert_eq!(workspace, trace.workspace);
        let timestamp = symbol!(
            ptr::null_mut(),
            c"meta_startup_sequence_get_timestamp",
            unsafe extern "C" fn(Object) -> u64
        )(sequence);
        assert_eq!(timestamp, u64::from(TIMESTAMP));
        let phase = trace.phase.get();
        assert_eq!(
            (completed, present),
            [(false, true), (true, true), (true, false)][usize::from(phase)]
        );
        trace.phase.set(phase + 1);
    }
}

pub(super) fn check(display: Object) {
    // SAFETY: meta_context_start has created the live display, notification
    // registry and workspace manager. Signals are synchronous and disconnected
    // before the stack trace goes out of scope.
    unsafe {
        let notification = symbol!(
            ptr::null_mut(),
            c"meta_display_get_startup_notification",
            GetObject
        )(display);
        let manager = symbol!(
            ptr::null_mut(),
            c"meta_display_get_workspace_manager",
            GetObject
        )(display);
        let workspace = symbol!(
            ptr::null_mut(),
            c"meta_workspace_manager_get_active_workspace",
            GetObject
        )(manager);
        let trace = Trace {
            phase: Cell::new(0),
            workspace: symbol!(ptr::null_mut(), c"meta_workspace_index", GetInt)(workspace),
        };
        let launcher = symbol!(
            ptr::null_mut(),
            c"meta_startup_notification_create_launcher",
            GetObject
        )(notification);
        symbol!(
            ptr::null_mut(),
            c"meta_launch_context_set_workspace",
            unsafe extern "C" fn(Object, Object)
        )(launcher, workspace);
        symbol!(
            ptr::null_mut(),
            c"meta_launch_context_set_timestamp",
            unsafe extern "C" fn(Object, u32)
        )(launcher, TIMESTAMP);
        let handler = super::g_signal_connect_data(
            notification,
            c"changed".as_ptr(),
            on_sequence as *const c_void,
            ptr::from_ref(&trace).cast_mut().cast(),
            None,
            0,
        );
        let app = g_app_info_create_from_commandline(
            c"/usr/bin/true".as_ptr(),
            NAME.as_ptr(),
            0,
            ptr::null_mut(),
        );
        assert!(!app.is_null());
        let id = g_app_launch_context_get_startup_notify_id(launcher, app, ptr::null_mut());
        assert!(!id.is_null());
        assert_eq!(trace.phase.get(), 1);
        g_app_launch_context_launch_failed(launcher, id);
        assert_eq!(trace.phase.get(), 3);
        g_signal_handler_disconnect(notification, handler);
        g_free(id.cast());
        super::g_object_unref(app);
        super::g_object_unref(launcher);
        println!("launch context added, completed and removed the sequence in order");
    }
}
