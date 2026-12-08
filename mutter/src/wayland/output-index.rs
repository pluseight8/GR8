// SPDX-License-Identifier: GPL-2.0-or-later
// Wayland output index and deferred retirement. See meta-wayland-outputs.c for upstream notices.

use std::cell::{Cell, RefCell};
use std::ffi::{c_int, c_uint, c_void};
use std::ptr;
use std::rc::{Rc, Weak};

type Object = *mut c_void;
type Table = *mut c_void;
type Source = *mut c_void;
type Hash = unsafe extern "C" fn(*const c_void) -> c_uint;
type Equals = unsafe extern "C" fn(*const c_void, *const c_void) -> c_int;
type Notify = unsafe extern "C" fn(Object);
type Visit = unsafe extern "C" fn(Object, Object, Object);
type Dispatch = unsafe extern "C" fn(Object) -> c_int;

#[repr(C)]
struct List {
    monitor: Object,
    next: *const List,
    previous: *const List,
}

// SAFETY: These signatures match GLib's hash table, GObject and main-context APIs.
unsafe extern "C" {
    fn g_hash_table_new_full(
        hash: Hash,
        equals: Equals,
        free_key: Notify,
        free_value: Notify,
    ) -> Table;
    fn g_hash_table_steal_extended(
        table: Table,
        key: *const c_void,
        old_key: *mut Object,
        value: *mut Object,
    ) -> c_int;
    fn g_hash_table_insert(table: Table, key: Object, value: Object) -> c_int;
    fn g_hash_table_foreach(table: Table, visit: Visit, data: Object);
    fn g_hash_table_destroy(table: Table);
    fn g_object_ref(object: Object) -> Object;
    fn g_object_unref(object: Object);
    fn g_main_context_ref_thread_default() -> Object;
    fn g_main_context_unref(context: Object);
    fn g_source_set_callback(source: Source, dispatch: Dispatch, data: Object, destroy: Notify);
    fn g_source_set_priority(source: Source, priority: c_int);
    fn g_source_attach(source: Source, context: Object) -> c_uint;
    fn g_source_destroy(source: Source);
    fn g_source_unref(source: Source);
}

#[repr(C)]
struct Services {
    hash: Hash,
    equals: Equals,
    free_spec: Notify,
    spec: unsafe extern "C" fn(Object) -> Object,
    is_active: unsafe extern "C" fn(Object) -> c_int,
    clone_spec: unsafe extern "C" fn(*const c_void) -> Object,
    create: unsafe extern "C" fn(Object, Object) -> Object,
    update: unsafe extern "C" fn(Object, Object),
    make_inert: Visit,
    timer: unsafe extern "C" fn(c_uint) -> Source,
}

struct Retirement {
    table: Table,
    source: Source,
}

#[repr(C)]
struct OutputIndex {
    // The private compositor header lends C readers this prefix only.
    active: Cell<Table>,
    rebuild_generation: Cell<u64>,
    retired: RefCell<Vec<Retirement>>,
}

struct TimerData {
    index: Weak<OutputIndex>,
    compositor: Object,
    source: Source,
}

/// # Safety
/// GLib owns one timer payload and returns it exactly once.
unsafe extern "C" fn destroy_timer(data: Object) {
    // SAFETY: The source is returning the Box transferred during registration.
    drop(unsafe { Box::from_raw(data.cast::<TimerData>()) });
}

/// # Safety
/// The synchronous GLib dispatch retains the source and its payload.
unsafe extern "C" fn retire_outputs(data: Object) -> c_int {
    // SAFETY: The attached source owns a live payload for this call.
    let data = unsafe { &*data.cast::<TimerData>() };
    if let Some(index) = data.index.upgrade() {
        let retirement = {
            let mut retired = index.retired.borrow_mut();
            retired
                .iter()
                .position(|entry| entry.source == data.source)
                .map(|position| retired.remove(position))
        };
        if let Some(retirement) = retirement {
            // SAFETY: Remove the exact registration before releasing its outputs,
            // which can reenter. The live registration borrows the compositor
            // and GLib retains the source throughout the call.
            unsafe {
                let compositor = g_object_ref(data.compositor);
                g_hash_table_destroy(retirement.table);
                g_source_unref(retirement.source);
                g_object_unref(compositor);
            }
        }
    }
    0
}

// SAFETY: The caller transfers the old table and the adapter returns a fresh
// GSource. The compositor cancels the source before its own finalization.
unsafe fn defer_retirement(
    index: &Rc<OutputIndex>,
    compositor: Object,
    table: Table,
    timer: unsafe extern "C" fn(c_uint) -> Source,
) {
    // SAFETY: Match MTK's one-shot priority, delay and thread-default context.
    unsafe {
        let context = g_main_context_ref_thread_default();
        let source = timer(10);
        let data = Box::new(TimerData {
            index: Rc::downgrade(index),
            compositor,
            source,
        });
        g_source_set_priority(source, 0);
        g_source_set_callback(
            source,
            retire_outputs,
            Box::into_raw(data).cast(),
            destroy_timer,
        );
        index
            .retired
            .borrow_mut()
            .push(Retirement { table, source });
        g_source_attach(source, context);
        g_main_context_unref(context);
    }
}

#[unsafe(no_mangle)]
extern "C" fn gr8_wayland_output_index_new() -> *const OutputIndex {
    Rc::into_raw(Rc::new(OutputIndex {
        active: Cell::new(ptr::null_mut()),
        rebuild_generation: Cell::new(0),
        retired: RefCell::new(Vec::new()),
    }))
}

/// # Safety
/// The native caller pins the compositor throughout the synchronous rebuild.
/// The monitor list is live during collection and services are immutable.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_output_index_update(
    index: *const OutputIndex,
    compositor: Object,
    mut monitors: *const List,
    services: &Services,
) {
    // SAFETY: The native compositor owns a live Rc while entering the update.
    let index = unsafe {
        Rc::increment_strong_count(index);
        Rc::from_raw(index)
    };
    let generation = index.rebuild_generation.get().wrapping_add(1);
    index.rebuild_generation.set(generation);
    let mut inputs = Vec::new();
    while let Some(node) = unsafe { monitors.as_ref() } {
        // SAFETY: The manager retains its monitor list during collection.
        inputs.push(unsafe { g_object_ref(node.monitor) });
        monitors = node.next;
    }

    // SAFETY: Each table owns its cloned keys and the references to its outputs.
    let next = unsafe {
        g_hash_table_new_full(
            services.hash,
            services.equals,
            services.free_spec,
            g_object_unref,
        )
    };
    let previous = index.active.replace(ptr::null_mut());
    for monitor in inputs {
        if index.rebuild_generation.get() == generation {
            // SAFETY: Each input pins its monitor. Only the current rebuild
            // consults monitor topology before running the native effects.
            unsafe {
                let spec = (services.spec)(monitor);
                if (services.is_active)(monitor) != 0 {
                    let mut key = ptr::null_mut();
                    let mut output = ptr::null_mut();
                    if previous.is_null()
                        || g_hash_table_steal_extended(previous, spec, &mut key, &mut output) == 0
                    {
                        key = (services.clone_spec)(spec);
                        output = (services.create)(compositor, monitor);
                    }
                    if index.rebuild_generation.get() == generation {
                        (services.update)(output, monitor);
                    }
                    g_hash_table_insert(next, key, output);
                }
            }
        }
        // SAFETY: This releases the reference acquired during collection.
        unsafe { g_object_unref(monitor) };
    }

    let superseded = index.rebuild_generation.get() != generation;
    if !superseded {
        index.active.set(next);
    }
    for table in [
        superseded.then_some(next),
        (!previous.is_null()).then_some(previous),
    ]
    .into_iter()
    .flatten()
    {
        // SAFETY: The current table is public before retirement. These
        // detached tables each own distinct outputs and never become active.
        unsafe { g_hash_table_foreach(table, services.make_inert, ptr::null_mut()) };
        // SAFETY: Transfer the detached table into its own one-shot source.
        unsafe { defer_retirement(&index, compositor, table, services.timer) };
    }
}

/// # Safety
/// Called once after disconnecting the monitor observer and before destroying
/// the Wayland display on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_wayland_output_index_free(index: *const OutputIndex) {
    // SAFETY: The compositor transfers its owning reference exactly once.
    let index = unsafe { Rc::from_raw(index) };
    let active = index.active.replace(ptr::null_mut());
    let retired = index.retired.take();
    for entry in &retired {
        // SAFETY: The detached registration owns its source and no timer can
        // claim its table after removal from the registry.
        unsafe {
            g_source_destroy(entry.source);
            g_source_unref(entry.source);
        }
    }
    if !active.is_null() {
        // SAFETY: The active table is no longer visible to its native readers.
        unsafe { g_hash_table_destroy(active) };
    }
    for entry in retired {
        // SAFETY: The closed compositor releases each detached table exactly once.
        unsafe { g_hash_table_destroy(entry.table) };
    }
}
