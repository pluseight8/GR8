// SPDX-License-Identifier: GPL-2.0-or-later
// Mutter 51.1 frame callback source ownership. See meta-wayland.c for upstream notices.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::{c_int, c_uint, c_ulong, c_void};

type Object = *mut c_void;
type Source = *mut c_void;
type Create = unsafe extern "C" fn(Object, Object, *mut c_ulong) -> Source;
type Emit = unsafe extern "C" fn(Object, Object);

const DISARMED: i64 = -1;

// SAFETY: These signatures match GLib's GSignal, GMainContext and GSource ABI.
unsafe extern "C" {
    fn g_signal_handler_disconnect(object: Object, handler: c_ulong);
    fn g_main_context_ref_thread_default() -> Object;
    fn g_main_context_unref(context: Object);
    fn g_get_monotonic_time() -> i64;
    fn g_source_attach(source: Source, context: Object) -> c_uint;
    fn g_source_destroy(source: Source);
    fn g_source_unref(source: Source);
    fn g_source_is_destroyed(source: Source) -> c_int;
    fn g_source_get_ready_time(source: Source) -> i64;
    fn g_source_set_ready_time(source: Source, ready_time: i64);
}

struct Watch {
    source: Source,
    destroy_handler: c_ulong,
}

// SAFETY: The caller has detached this owned registration from its registry.
// The observed view is live until its destroy handler returns.
unsafe fn retire(view: Object, watch: Watch) {
    // SAFETY: Disconnect before destroying or releasing the source. Its
    // finalization may be delayed by a running dispatch.
    unsafe {
        g_signal_handler_disconnect(view, watch.destroy_handler);
        g_source_destroy(watch.source);
        g_source_unref(watch.source);
    }
}

#[derive(Default)]
struct FrameSources {
    by_view: RefCell<HashMap<Object, Watch>>,
}

impl FrameSources {
    // SAFETY: A live compositor and view lend their identities on the main
    // thread. Creation returns an owned source and its live destroy handler.
    unsafe fn ensure(&self, compositor: Object, view: Object, create: Create) -> Source {
        if let Some(watch) = self.by_view.borrow().get(&view) {
            return watch.source;
        }

        let mut handler = 0;
        // SAFETY: The adapter creates a source and observer without dispatching
        // either. The registry takes the returned source reference.
        unsafe {
            let context = g_main_context_ref_thread_default();
            let source = create(compositor, view, &mut handler);
            self.by_view.borrow_mut().insert(
                view,
                Watch {
                    source,
                    destroy_handler: handler,
                },
            );
            g_source_attach(source, context);
            g_main_context_unref(context);
            source
        }
    }
}

#[unsafe(no_mangle)]
extern "C" fn gr8_frame_sources_new() -> *mut FrameSources {
    Box::into_raw(Box::new(FrameSources::default()))
}

/// # Safety
/// The compositor lends its registry on the owning thread during view destruction.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_frame_sources_remove(
    sources: &FrameSources,
    view: Object,
    expected: Source,
) {
    let removed = {
        let mut by_view = sources.by_view.borrow_mut();
        if by_view
            .get(&view)
            .is_some_and(|watch| watch.source == expected)
        {
            by_view.remove(&view)
        } else {
            None
        }
    };
    if let Some(watch) = removed {
        // SAFETY: The running destroy observer keeps the view valid here.
        unsafe { retire(view, watch) };
    }
}

/// # Safety
/// Transfer the registry after disconnecting frame updates. Every registered
/// view remains live until its synchronous removal or the end of this call.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_frame_sources_free(sources: *mut FrameSources) {
    // SAFETY: The compositor transfers the unique owner.
    let sources = unsafe { Box::from_raw(sources) };
    for (view, watch) in sources.by_view.into_inner() {
        // SAFETY: Each detached watch owns a source and observes a live view.
        unsafe { retire(view, watch) };
    }
}

/// # Safety
/// The compositor and active view are pinned throughout this update. Native
/// emission may change either registry, so no registration is used after it.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_frame_sources_update(
    sources: &FrameSources,
    compositor: Object,
    view: Object,
    native_backend: c_int,
    has_future_candidate: c_int,
    deadline: i64,
    create: Create,
    emit: Emit,
) {
    // SAFETY: The caller pins the objects. The native adapters accept these
    // exact objects, and a source remains registered until an effect can reenter.
    unsafe {
        if native_backend == 0 {
            emit(compositor, view);
            return;
        }

        let source = sources.ensure(compositor, view, create);
        if has_future_candidate == 0 || deadline <= g_get_monotonic_time() {
            g_source_set_ready_time(source, DISARMED);
            emit(compositor, view);
        } else if g_source_get_ready_time(source) == DISARMED {
            g_source_set_ready_time(source, deadline);
        }
    }
}

/// # Safety
/// GLib keeps the source live during dispatch. A current source has a live
/// compositor and view until the native emitter takes its own references.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_frame_sources_dispatch(
    source: Source,
    compositor: Object,
    view: Object,
    emit: Emit,
) {
    // SAFETY: Clear the elapsed deadline before reentering. A nested update can
    // arm the next deadline, or retire the source entirely.
    unsafe {
        if g_source_is_destroyed(source) == 0 {
            g_source_set_ready_time(source, DISARMED);
            emit(compositor, view);
        }
    }
}
