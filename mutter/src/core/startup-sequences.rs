// SPDX-License-Identifier: GPL-2.0-or-later
// Mutter 51.1 startup sequence ownership. Upstream notices remain in startup-notification.c.

use core::{
    cell::Cell,
    ffi::{CStr, c_char, c_int, c_uint, c_void},
    mem::size_of,
    ptr,
};

type Object = *mut c_void;
const STARTUP_TIMEOUT_MS: i64 = 15_000;

#[repr(C)]
struct List {
    data: Object,
    next: *mut List,
}

// SAFETY: The object, allocator and singly-linked list signatures match GLib.
unsafe extern "C" {
    fn g_malloc(size: usize) -> *mut c_void;
    fn g_free(memory: *mut c_void);
    fn g_object_ref(object: Object) -> Object;
    fn g_object_unref(object: Object);
    fn g_slist_prepend(list: Object, data: Object) -> Object;
    fn g_slist_find(list: *mut List, data: *const c_void) -> *mut List;
    fn g_slist_delete_link(list: *mut List, link: *mut List) -> *mut List;
    fn g_slist_copy_deep(
        list: *mut List,
        copy: unsafe extern "C" fn(*const c_void, Object) -> Object,
        data: Object,
    ) -> *mut List;
    fn g_slist_free(list: Object);
    fn g_slist_free_full(list: *mut List, release: unsafe extern "C" fn(Object));
}

#[repr(C)]
struct Services {
    id: unsafe extern "C" fn(Object) -> *const c_char,
    application_id: unsafe extern "C" fn(Object) -> *const c_char,
    completed: unsafe extern "C" fn(Object) -> c_int,
    timestamp: unsafe extern "C" fn(Object) -> u64,
    connect: unsafe extern "C" fn(Object, Object),
    disconnect: unsafe extern "C" fn(Object, Object),
    changed: unsafe extern "C" fn(Object, Object),
    checked: unsafe extern "C" fn(Object, i64, i64),
    expired: unsafe extern "C" fn(Object),
    timeout: unsafe extern "C" fn(Object),
    complete: unsafe extern "C" fn(Object),
    start_timer: unsafe extern "C" fn(Object) -> c_uint,
    stop_timer: unsafe extern "C" fn(c_uint) -> c_int,
}

struct StartupSequences {
    notification: Object,
    services: &'static Services,
    list: Cell<*mut List>,
    timer: Cell<c_uint>,
}

struct ObjectRef(Object);

impl Drop for ObjectRef {
    #[inline(always)]
    fn drop(&mut self) {
        // SAFETY: The guard owns this GObject reference.
        unsafe { g_object_unref(self.0) };
    }
}

/// SAFETY: The caller keeps all list nodes live and immutable during iteration.
unsafe fn entries(mut head: *mut List) -> impl Iterator<Item = Object> {
    core::iter::from_fn(move || {
        // SAFETY: Non-null nodes remain live for this iterator's traversal.
        let node = unsafe { head.as_ref()? };
        head = node.next;
        Some(node.data)
    })
}

/// SAFETY: The source list owns a live GObject reference to each item.
unsafe extern "C" fn retain_sequence(sequence: *const c_void, _: Object) -> Object {
    // SAFETY: GObject refcounting does not modify the source GSList.
    unsafe { g_object_ref(sequence.cast_mut()) }
}

impl StartupSequences {
    // SAFETY: A nonzero source belongs to this notification and has no destroy callback.
    unsafe fn cancel_timer(&self) {
        let timer = self.timer.replace(0);
        if timer != 0 {
            // SAFETY: The source was detached from the owner before cancellation.
            unsafe { (self.services.stop_timer)(timer) };
        }
    }

    // SAFETY: The registry stays live on its compositor thread; `sequence` is only
    // used as a lookup key until an owning list entry has been found.
    unsafe fn remove(&self, sequence: Object) {
        // SAFETY: The live list is unchanged during its non-emitting lookup.
        let link = unsafe { g_slist_find(self.list.get(), sequence) };
        if link.is_null() {
            return;
        }
        let reference = ObjectRef(sequence);
        // SAFETY: We own this exact link. Move its GObject reference to the guard.
        let remaining = unsafe { g_slist_delete_link(self.list.get(), link) };
        self.list.set(remaining);
        // SAFETY: Detach the completion handler before notifying observers of removal.
        unsafe { (self.services.disconnect)(self.notification, reference.0) };
        if self.list.get().is_null() {
            // SAFETY: Only this registry owns the polling source.
            unsafe { self.cancel_timer() };
        }
        // SAFETY: Both GObjects are held live through the synchronous signal.
        unsafe { (self.services.changed)(self.notification, reference.0) };
    }
}

/// SAFETY: Initialization provides a live notification and an immutable static service table.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_startup_sequences_new(
    notification: Object,
    services: &'static Services,
) -> *mut StartupSequences {
    // SAFETY: GLib returns uniquely owned, suitably aligned storage or aborts.
    unsafe {
        let state = g_malloc(size_of::<StartupSequences>()).cast::<StartupSequences>();
        state.write(StartupSequences {
            notification,
            services,
            list: Cell::new(ptr::null_mut()),
            timer: Cell::new(0),
        });
        state
    }
}

/// SAFETY: The native finalizer supplies this allocation once, with no pending dispatch.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_startup_sequences_free(state: *mut StartupSequences) {
    // SAFETY: This finalizer exclusively retires the Rust state and borrowed list.
    unsafe {
        let owner = &*state;
        owner.cancel_timer();
        let list = owner.list.replace(ptr::null_mut());
        for sequence in entries(list) {
            (owner.services.disconnect)(owner.notification, sequence);
        }
        g_slist_free_full(list, g_object_unref);
        g_free(state.cast());
    }
}

/// SAFETY: The owner and sequence are live GObjects on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_startup_sequences_add(state: *const StartupSequences, sequence: Object) {
    // SAFETY: Preserve both GObjects and the Rust owner across signal delivery. The
    // list separately retains the sequence until removal or finalization.
    unsafe {
        let owner = &*state;
        let _notification = ObjectRef(g_object_ref(owner.notification));
        let _sequence = ObjectRef(g_object_ref(sequence));
        owner
            .list
            .set(g_slist_prepend(owner.list.get().cast(), g_object_ref(sequence)).cast());
        (owner.services.connect)(owner.notification, sequence);
        if owner.timer.get() == 0 {
            owner
                .timer
                .set((owner.services.start_timer)(owner.notification));
        }
        (owner.services.changed)(owner.notification, sequence);
    }
}

/// SAFETY: A live notification calls this on its compositor thread. The registry
/// only dereferences `sequence` if it owns a reference to the object.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_startup_sequences_remove(
    state: *const StartupSequences,
    sequence: Object,
) {
    // SAFETY: Pin the notification until all synchronous removal effects finish.
    unsafe {
        let owner = &*state;
        let _notification = ObjectRef(g_object_ref(owner.notification));
        owner.remove(sequence);
    }
}

/// SAFETY: The caller borrows the live owner on the compositor thread. It may read
/// the returned GLib list only until the next registry mutation.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_startup_sequences_list(state: *const StartupSequences) -> *mut List {
    // SAFETY: The live owner contains the canonical GSList head.
    unsafe { &*state }.list.get()
}

/// SAFETY: The owner and the NUL-terminated lookup key are live throughout this call.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_startup_sequences_lookup(
    state: *const StartupSequences,
    id: *const c_char,
) -> Object {
    // SAFETY: Sequence ID getters do not reenter and return live, immutable strings.
    unsafe {
        let owner = &*state;
        if id.is_null() {
            return ptr::null_mut();
        }
        let id = CStr::from_ptr(id);
        entries(owner.list.get())
            .find(|sequence| {
                let candidate = (owner.services.id)(*sequence);
                !candidate.is_null() && CStr::from_ptr(candidate) == id
            })
            .unwrap_or(ptr::null_mut())
    }
}

/// SAFETY: The caller borrows the live owner on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_startup_sequences_has_pending(state: *const StartupSequences) -> c_int {
    // SAFETY: Both property getters are non-emitting and the list owns its sequences.
    unsafe {
        let owner = &*state;
        entries(owner.list.get()).any(|sequence| {
            !(owner.services.application_id)(sequence).is_null()
                && (owner.services.completed)(sequence) == 0
        }) as c_int
    }
}

/// SAFETY: The active polling source calls this on the compositor thread while
/// its notification lives. It supplies the current monotonic time in milliseconds.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_startup_sequences_tick(
    state: *const StartupSequences,
    now_ms: i64,
) -> c_int {
    // SAFETY: The local reference keeps the owner alive through emissions. The
    // independent snapshot owns its references even if signals remove sequences.
    unsafe {
        let owner = &*state;
        let _notification = ObjectRef(g_object_ref(owner.notification));
        let source = owner.timer.get();
        let snapshot = g_slist_copy_deep(owner.list.get(), retain_sequence, ptr::null_mut());
        let mut expired: Object = ptr::null_mut();
        for sequence in entries(snapshot) {
            let elapsed = now_ms.wrapping_sub((owner.services.timestamp)(sequence) as i64);
            (owner.services.checked)(sequence, elapsed, STARTUP_TIMEOUT_MS);
            if elapsed > STARTUP_TIMEOUT_MS {
                expired = g_slist_prepend(expired, g_object_ref(sequence));
            }
        }
        g_slist_free_full(snapshot, g_object_unref);

        // Process oldest first. Reentrant removals may already have retired a
        // later entry or removed the current sequence during completion.
        for sequence in entries(expired.cast()) {
            let _sequence = ObjectRef(sequence);
            if owner.timer.get() != source || g_slist_find(owner.list.get(), sequence).is_null() {
                continue;
            }
            (owner.services.expired)(sequence);
            if (owner.services.completed)(sequence) == 0 {
                (owner.services.timeout)(sequence);
                (owner.services.complete)(sequence);
            }
            if owner.timer.get() == source {
                owner.remove(sequence);
            }
        }
        g_slist_free(expired);

        // A nested removal of the last entry may have installed a new source.
        if owner.timer.get() != source {
            return 0;
        }
        if owner.list.get().is_null() {
            owner.timer.set(0);
            return 0;
        }
        1
    }
}
