// SPDX-License-Identifier: GPL-2.0-or-later
// Mutter 51.1 pending and scheduled presentation feedback. See meta-wayland-presentation-time.c.

use super::wayland_frame_callback_surfaces::ReadySurfaces;
use std::cell::Cell;
use std::ffi::{c_int, c_uint, c_void};
use std::mem::MaybeUninit;
use std::ptr::{self, addr_of_mut};
#[path = "intrusive-list.rs"]
mod intrusive_list;
use intrusive_list::{Link as List, detach, initialize, splice_after};

type Handle = *mut c_void;
type Hash = unsafe extern "C" fn(*const c_void) -> c_uint;
type Equal = unsafe extern "C" fn(*const c_void, *const c_void) -> c_int;
type Notify = unsafe extern "C" fn(Handle);
type Present = unsafe extern "C" fn(Handle, Handle);
type FeedbackForView = unsafe extern "C" fn(Handle, Handle) -> *mut List;

// GLib specifies these storage fields in ghash.h and initializes them itself.
#[repr(C)]
struct Iter {
    table: Handle,
    dummy2: Handle,
    dummy3: Handle,
    position: c_int,
    dummy5: c_int,
    dummy6: Handle,
}

const _: () = {
    assert!(size_of::<Iter>() == 4 * size_of::<Handle>() + 2 * size_of::<c_int>());
    assert!(align_of::<Iter>() == align_of::<Handle>());
};

// SAFETY: The declarations match GLib's hash table ABI.
unsafe extern "C" {
    fn g_direct_hash(key: *const c_void) -> c_uint;
    fn g_direct_equal(a: *const c_void, b: *const c_void) -> c_int;
    fn g_int64_hash(key: *const c_void) -> c_uint;
    fn g_int64_equal(a: *const c_void, b: *const c_void) -> c_int;
    fn g_hash_table_new_full(
        hash: Hash,
        equal: Equal,
        destroy_key: Option<Notify>,
        destroy_value: Option<Notify>,
    ) -> Handle;
    fn g_hash_table_destroy(table: Handle);
    fn g_hash_table_lookup(table: Handle, key: *const c_void) -> Handle;
    fn g_hash_table_insert(table: Handle, key: Handle, value: Handle) -> c_int;
    fn g_hash_table_iter_init(iter: *mut Iter, table: Handle);
    fn g_hash_table_iter_next(iter: *mut Iter, key: *mut Handle, value: *mut Handle) -> c_int;
    fn g_hash_table_iter_steal(iter: *mut Iter);
}

/// # Safety
/// Caller provides stable, writable storage for an empty head or a new node.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_presentation_feedback_init(link: *mut List) {
    // SAFETY: The head or node stays at this address until it is retired.
    unsafe { initialize(link) };
}

/// # Safety
/// Head is a live list on the compositor thread; feedback is a detached record.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_presentation_feedback_push(head: *mut List, feedback: Handle) {
    // SAFETY: A feedback record starts with its intrusive Wayland node. The
    // head and its successor are live and this insertion calls no native code.
    unsafe {
        let link = feedback.cast::<List>();
        let next = (*head).next;
        (*link).prev = head;
        (*link).next = next;
        (*head).next = link;
        (*next).prev = link;
    }
}

/// # Safety
/// Feedback starts with a live node in an owned list or is already detached.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_presentation_feedback_unlink(feedback: Handle) {
    // SAFETY: Resource destruction happens on the compositor thread while the
    // node and both neighbours are live.
    unsafe { detach(feedback.cast()) };
}

/// # Safety
/// Caller lends a live, initialized list head on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_presentation_feedback_empty(head: *const List) -> c_int {
    // SAFETY: Read the stable head only during this pure query.
    i32::from(unsafe { ptr::eq((*head).next, head) })
}

/// # Safety
/// Caller keeps the list owner live across discard; the effect retires each
/// detached record synchronously and may unlink other records.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_presentation_feedback_discard_all(head: *mut List, discard: Notify) {
    // SAFETY: Reload the next record after each native effect. No references
    // into the list or detached record are borrowed across the callback.
    unsafe {
        while (*head).next != head {
            let feedback = (*head).next;
            detach(feedback);
            discard(feedback.cast());
        }
    }
}

/// # Safety
/// The caller lends distinct initialized owners and pins both across discard.
/// The effect retires each detached record synchronously.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_presentation_feedback_replace(
    from: *mut List,
    to: *mut List,
    discard: Notify,
) -> c_int {
    // SAFETY: Both owners survive native discard effects. Read the source
    // only after those effects, and transfer its complete current list.
    unsafe {
        gr8_presentation_feedback_discard_all(to, discard);
        if (*from).next == from {
            return 0;
        }
        splice_after(to, from);
    }
    1
}

struct PresentationQueue {
    views: Cell<Handle>,
    epoch: Cell<u64>,
    surfaces: ReadySurfaces,
    discard: Notify,
}

struct Frame {
    list: List,
    discard: Notify,
}

struct Delivery<'a> {
    epoch: &'a Cell<u64>,
    expected: u64,
    context: Handle,
    present: Present,
}

impl Delivery<'_> {
    fn current(&self) -> bool {
        self.epoch.get() == self.expected
    }
}

// SAFETY: The view table exclusively owns this detached frame until drain ends.
unsafe fn drain(frame: *mut Frame, delivery: Option<&Delivery<'_>>) {
    // SAFETY: The frame stays allocated while native effects can unlink other
    // feedback records. Each record starts with its intrusive Wayland node.
    unsafe {
        let head = addr_of_mut!((*frame).list);
        let discard = (*frame).discard;
        while (*head).next != head {
            let record = (*head).next;
            detach(record);
            if let Some(delivery) = delivery.filter(|delivery| delivery.current()) {
                (delivery.present)(delivery.context, record.cast());
            } else {
                discard(record.cast());
            }
        }
        drop(Box::from_raw(frame));
    }
}

unsafe extern "C" fn destroy_frame(frame: Handle) {
    // SAFETY: GLib transfers its unique frame allocation and every queued node.
    unsafe { drain(frame.cast(), None) };
}

unsafe extern "C" fn destroy_counter(key: Handle) {
    // SAFETY: The enclosing table owns this Box<i64> key.
    drop(unsafe { Box::from_raw(key.cast::<i64>()) });
}

unsafe extern "C" fn destroy_view(table: Handle) {
    // SAFETY: The enclosing table transfers its owned per-view table.
    unsafe { g_hash_table_destroy(table) };
}

fn new_views() -> Handle {
    // SAFETY: View keys are identities. Each value owns its frame table.
    unsafe { g_hash_table_new_full(g_direct_hash, g_direct_equal, None, Some(destroy_view)) }
}

/// # Safety
/// The discard effect must accept a detached native feedback and retire it.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_presentation_queue_new(discard: Notify) -> *mut PresentationQueue {
    Box::into_raw(Box::new(PresentationQueue {
        views: Cell::new(new_views()),
        epoch: Cell::new(0),
        surfaces: ReadySurfaces::default(),
        discard,
    }))
}

/// # Safety
/// The live surface unregisters before disposal on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_presentation_queue_add_surface(
    queue: &PresentationQueue,
    surface: Handle,
) {
    queue.surfaces.add(surface);
}

/// # Safety
/// The compositor lends its live queue on the owning thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_presentation_queue_remove_surface(
    queue: &PresentationQueue,
    surface: Handle,
) {
    queue.surfaces.remove(surface);
}

/// # Safety
/// The caller pins the compositor and stage view until this paint returns.
/// The callback returns an exclusive pending list borrowed from its pinned
/// surface, or null when the view is ineligible.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_presentation_queue_after_paint(
    queue: &PresentationQueue,
    view: Handle,
    counter: i64,
    pending_for_view: FeedbackForView,
) {
    let epoch = queue.epoch.get();
    // SAFETY: Create the inherited empty frame before testing surfaces. The
    // dispatcher pins each surface and revalidates its membership before splice.
    unsafe {
        gr8_presentation_queue_take(queue, view, counter, ptr::null_mut());
        queue.surfaces.dispatch(
            |surface| {
                if queue.epoch.get() != epoch {
                    return None;
                }
                let pending = pending_for_view(surface, view);
                (queue.epoch.get() == epoch && !pending.is_null()).then_some(pending)
            },
            |_, pending| gr8_presentation_queue_take(queue, view, counter, pending),
        );
    }
}

/// # Safety
/// The compositor owns a live queue. A non-null pending head transfers its
/// complete native list at this render phase. View identities are borrowed.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_presentation_queue_take(
    queue: &PresentationQueue,
    view: Handle,
    counter: i64,
    pending: *mut List,
) {
    // SAFETY: Map operations have no foreign destruction effects on insertion
    // because each new key was checked for absence.
    unsafe {
        let views = queue.views.get();
        let mut frames = g_hash_table_lookup(views, view);
        if frames.is_null() {
            frames = g_hash_table_new_full(
                g_int64_hash,
                g_int64_equal,
                Some(destroy_counter),
                Some(destroy_frame),
            );
            g_hash_table_insert(views, view, frames);
        }

        let mut frame: *mut Frame =
            g_hash_table_lookup(frames, ptr::from_ref(&counter).cast()).cast();
        if frame.is_null() {
            frame = Box::into_raw(Box::new(Frame {
                list: List {
                    prev: ptr::null_mut(),
                    next: ptr::null_mut(),
                },
                discard: queue.discard,
            }));
            initialize(addr_of_mut!((*frame).list));
            let key = Box::into_raw(Box::new(counter));
            g_hash_table_insert(frames, key.cast(), frame.cast());
        }

        if !pending.is_null() && (*pending).next != pending {
            splice_after(addr_of_mut!((*frame).list), pending);
        }
    }
}

/// # Safety
/// The caller pins the compositor and delivery context throughout dispatch.
/// Effects accept detached feedback records and retire them synchronously.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_presentation_queue_present(
    queue: &PresentationQueue,
    view: Handle,
    counter: i64,
    context: Handle,
    prepare: Notify,
    present: Present,
) {
    // SAFETY: The owner and view table are live until an effect can reenter.
    let frames = unsafe { g_hash_table_lookup(queue.views.get(), view) };
    if frames.is_null() {
        return;
    }

    let mut due = Vec::new();
    // SAFETY: Detach all due frames in GLib traversal order. No map iterator
    // or borrowed frame list crosses a native effect.
    unsafe {
        let mut iter = MaybeUninit::<Iter>::uninit();
        g_hash_table_iter_init(iter.as_mut_ptr(), frames);
        let mut key = ptr::null_mut();
        let mut frame = ptr::null_mut();
        while g_hash_table_iter_next(iter.as_mut_ptr(), &mut key, &mut frame) != 0 {
            let frame_counter = *key.cast::<i64>();
            if frame_counter <= counter {
                g_hash_table_iter_steal(iter.as_mut_ptr());
                destroy_counter(key);
                due.push((frame_counter, frame.cast::<Frame>()));
            }
        }
    }

    let delivery = Delivery {
        epoch: &queue.epoch,
        expected: queue.epoch.get(),
        context,
        present,
    };
    for (frame_counter, frame) in due {
        let matched = frame_counter == counter && delivery.current();
        // SAFETY: This batch owns the detached frames. Check the epoch again
        // before each event since the output lookup and effects can reenter.
        unsafe {
            if matched {
                prepare(context);
            }
            drain(frame, matched.then_some(&delivery));
        }
    }
}

/// # Safety
/// The caller pins the compositor while releasing the old view tables.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_presentation_queue_clear(queue: &PresentationQueue) {
    queue.epoch.set(queue.epoch.get().wrapping_add(1));
    let old = queue.views.replace(new_views());
    // SAFETY: The map was detached before any feedback retirement callbacks.
    unsafe { g_hash_table_destroy(old) };
}

/// # Safety
/// Transfers the single owner after disconnecting its callbacks.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_presentation_queue_free(queue: *mut PresentationQueue) {
    // SAFETY: The compositor has detached the owner and no caller uses it.
    let queue = unsafe { Box::from_raw(queue) };
    // SAFETY: This is the last live table and its values own their frame lists.
    unsafe { g_hash_table_destroy(queue.views.get()) };
}
