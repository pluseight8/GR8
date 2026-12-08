// SPDX-License-Identifier: GPL-2.0-or-later
// Private MetaWorkspace cache ABI. All handles are used on the Mutter main
// thread. The GObject owns one Box; each returned snapshot owns one Rc.
// C consumers receive independent GLib lists, never addresses in a Vec.
#![deny(unsafe_op_in_unsafe_fn, clippy::undocumented_unsafe_blocks)]

#[path = "work-area-cache.rs"]
mod cache;
#[path = "../x11/delayed-focus.rs"]
mod delayed_focus;
#[path = "display-pings.rs"]
mod display_pings;
#[path = "display-wayland-windows.rs"]
mod display_wayland_windows;
#[path = "display-window-stamps.rs"]
mod display_window_stamps;
#[allow(dead_code)]
#[path = "../../mtk/mtk/geometry.rs"]
mod geometry;
#[path = "../wayland/activation-queue.rs"]
mod activation_queue;
#[path = "../wayland/activation-registry.rs"]
mod activation_registry;
#[path = "../wayland/frame-callback-surfaces.rs"]
mod wayland_frame_callback_surfaces;
#[path = "../wayland/frame-callback-sources.rs"]
mod wayland_frame_callback_sources;
#[path = "../wayland/gtk-shell-resources.rs"]
mod gtk_shell_resources;
#[path = "../wayland/output-bindings.rs"]
mod wayland_output_bindings;
#[path = "../wayland/output-index.rs"]
mod wayland_output_index;
#[path = "../wayland/pending-attachment.rs"]
mod pending_attachment;
#[path = "../wayland/pending-color.rs"]
mod pending_color;
#[path = "../wayland/pending-configurations.rs"]
mod pending_configurations;
#[path = "../wayland/pending-subsurface-placements.rs"]
mod pending_subsurface_placements;
#[path = "../wayland/pending-sync-points.rs"]
mod pending_sync_points;
#[path = "../wayland/presentation-queue.rs"]
mod presentation_queue;
#[path = "../wayland/timed-transactions.rs"]
mod timed_transactions;
#[path = "../wayland/surface-transactions.rs"]
mod surface_transactions;
#[path = "../wayland/surface-pending.rs"]
mod surface_pending;
#[path = "../wayland/subsurface-commit.rs"]
mod subsurface_commit;
#[path = "../wayland/transaction-apply-order.rs"]
mod transaction_apply_order;
#[path = "../wayland/transaction-buffer-sources.rs"]
mod transaction_buffer_sources;
#[path = "../wayland/transaction-commit.rs"]
mod transaction_commit;
#[path = "../wayland/transaction-lifetime.rs"]
mod transaction_lifetime;
#[path = "../wayland/transaction-entry.rs"]
mod transaction_entry;
#[path = "../wayland/transaction-entries.rs"]
mod transaction_entries;
#[path = "../wayland/transaction-readiness.rs"]
mod transaction_readiness;
#[path = "../wayland/committed-transactions.rs"]
pub(crate) mod committed_transactions;
#[path = "../wayland/xdg-foreign-exports.rs"]
mod xdg_foreign_exports;
#[path = "../wayland/xdg-foreign-imports.rs"]
mod xdg_foreign_imports;
#[path = "../wayland/xwayland-associations.rs"]
mod xwayland_associations;
#[path = "../x11/group-registry.rs"]
mod group_registry;
#[path = "../x11/managed-xids.rs"]
mod managed_xids;
#[path = "../x11/sync-alarms.rs"]
mod sync_alarms;
#[path = "../x11/sync-request.rs"]
mod sync_request;
#[path = "window-identity.rs"]
mod window_identity;
#[path = "window-struts.rs"]
mod window_struts;
#[path = "workspace-members.rs"]
mod workspace_members;
use cache as work_area_cache;
use cache::{Cache, Edge, Strut, Warning};
use geometry::Rectangle as Rect;
use std::{
    ffi::{c_int, c_uint, c_void},
    ptr,
    rc::Rc,
    slice,
};

#[repr(C)]
struct List {
    data: *mut c_void,
    next: *mut List,
    prev: *mut List,
}
#[repr(C)]
struct SList {
    data: *mut c_void,
    next: *mut SList,
}
#[repr(C)]
#[derive(Clone, Copy)]
struct Input {
    object: *mut c_void,
    rect: Rect,
    scale: f32,
    transform: c_uint,
}

struct Monitor {
    object: *mut c_void,
    bounds: Rect,
    area: Rect,
    region: Vec<Rect>,
}
impl Drop for Monitor {
    fn drop(&mut self) {
        // SAFETY: Each element owns one reference. This snapshot was
        // detached before its last release; no cache borrow spans unref.
        unsafe { g_object_unref(self.object) };
    }
}

struct Snapshot {
    monitors: Vec<Monitor>,
    screen: Rect,
    region: Vec<Rect>,
    struts: Vec<Strut>,
    screen_edges: Vec<Edge>,
    monitor_edges: Vec<Edge>,
}
impl Snapshot {
    fn rect(&self, monitor: *mut c_void) -> Option<Rect> {
        if monitor.is_null() {
            Some(self.screen)
        } else {
            self.monitors
                .iter()
                .find(|entry| entry.object == monitor)
                .map(|entry| entry.area)
        }
    }
}
type Owner = Cache<Snapshot>;

unsafe extern "C" {
    fn g_memdup2(p: *const c_void, len: usize) -> *mut c_void;
    fn g_list_prepend(list: *mut List, data: *mut c_void) -> *mut List;
    fn g_slist_prepend(list: *mut SList, data: *mut c_void) -> *mut SList;
    fn g_list_free(list: *mut List);
    fn g_slist_free(list: *mut SList);
    fn g_object_ref(o: *mut c_void) -> *mut c_void;
    fn g_object_unref(o: *mut c_void);
    fn gr8_work_area_warning(kind: c_uint, value: c_int);
    fn meta_rectangle_find_onscreen_edges(rect: *const Rect, struts: *const SList) -> *mut List;
    fn meta_rectangle_find_nonintersected_monitor_edges(
        rects: *const List,
        struts: *const SList,
    ) -> *mut List;
    fn meta_rectangle_free_list_and_elements(list: *mut List);
}

// SAFETY contract: C passes stable lists of initialized MetaStrut values
// for the duration of a call. No borrowed link or item is retained.
unsafe fn read_struts(mut list: *const SList) -> Vec<Strut> {
    let mut result = Vec::new();
    // SAFETY: The caller guarantees readable, null-terminated links.
    unsafe {
        while let Some(node) = list.as_ref() {
            result.push(node.data.cast::<Strut>().read());
            list = node.next;
        }
    }
    result
}

fn copy_list<T: Copy>(values: &[T]) -> *mut List {
    let mut list = ptr::null_mut();
    for x in values.iter().rev() {
        // SAFETY: x is an initialized C-layout value. The caller owns the
        // resulting links and GLib-allocated copies.
        unsafe {
            list = g_list_prepend(list, g_memdup2(ptr::from_ref(x).cast(), size_of::<T>()));
        }
    }
    list
}
fn copy_struts(values: &[Strut]) -> *mut SList {
    let mut list = ptr::null_mut();
    for x in values.iter().rev() {
        // SAFETY: Same transfer-full contract as copy_list, using GSList.
        unsafe {
            list = g_slist_prepend(list, g_memdup2(ptr::from_ref(x).cast(), size_of::<Strut>()));
        }
    }
    list
}
fn warn(w: Warning) {
    let (kind, value) = match w {
        Warning::Empty => (0, 0),
        Warning::Clip => (1, 0),
        Warning::Width(n) => (2, n),
        Warning::Height(n) => (3, n),
    };
    // SAFETY: Logging may synchronously invalidate or retire a cache.
    // Only private build values remain borrowed here.
    unsafe {
        gr8_work_area_warning(kind, value);
    }
}

fn edges(screen: Rect, monitors: &[Monitor], struts: &[Strut]) -> (Vec<Edge>, Vec<Edge>) {
    fn take(mut node: *mut List) -> Vec<Edge> {
        let head = node;
        let mut edges = Vec::new();
        // SAFETY: The two inherited edge algorithms return fresh lists of
        // owned MetaEdges. Copy their order before releasing each list.
        unsafe {
            while let Some(link) = node.as_ref() {
                edges.push(link.data.cast::<Edge>().read());
                node = link.next;
            }
            meta_rectangle_free_list_and_elements(head);
        }
        edges
    }
    let mut rects = ptr::null_mut();
    let mut reserved = ptr::null_mut();
    // SAFETY: These temporary list nodes borrow the immutable snapshot
    // inputs during the C geometry calls. C never mutates the elements.
    // Upstream prepended monitors but retained strut order.
    unsafe {
        for m in monitors {
            rects = g_list_prepend(rects, ptr::from_ref(&m.bounds).cast_mut().cast());
        }
        for s in struts.iter().rev() {
            reserved = g_slist_prepend(reserved, ptr::from_ref(s).cast_mut().cast());
        }
        let a = take(meta_rectangle_find_onscreen_edges(&screen, reserved));
        let b = take(meta_rectangle_find_nonintersected_monitor_edges(
            rects, reserved,
        ));
        g_list_free(rects);
        g_slist_free(reserved);
        (a, b)
    }
}

#[unsafe(no_mangle)]
extern "C" fn gr8_work_area_cache_new() -> *mut Owner {
    Box::into_raw(Box::new(Owner::new()))
}

#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_work_area_cache_free(owner: *mut Owner) {
    // SAFETY: GObject finalize transfers its sole Box.
    unsafe {
        drop(Box::from_raw(owner));
    }
}

#[unsafe(no_mangle)]
extern "C" fn gr8_work_area_cache_invalidate(owner: &mut Owner, retire: c_int) -> *const Snapshot {
    owner.retired |= retire != 0;
    if owner.retired {
        owner.builtin.clear();
    }
    // C owns the detached reference until it finishes notifying dependents.
    owner.invalidate().map_or(ptr::null(), Rc::into_raw)
}

#[unsafe(no_mangle)]
extern "C" fn gr8_work_area_cache_retired(owner: &Owner) -> c_int {
    owner.retired.into()
}

#[unsafe(no_mangle)]
extern "C" fn gr8_work_area_cache_current(owner: &Owner) -> *const Snapshot {
    owner
        .current
        .as_ref()
        .map_or(ptr::null(), |s| Rc::into_raw(s.clone()))
}

#[unsafe(no_mangle)]
extern "C" fn gr8_work_area_cache_begin(owner: &mut Owner) -> u64 {
    owner.begin().unwrap_or(0)
}

#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_work_area_snapshot_unref(snapshot: *const Snapshot) {
    if !snapshot.is_null() {
        // SAFETY: Release exactly one Rc handle previously transferred to C.
        unsafe {
            drop(Rc::from_raw(snapshot));
        }
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_work_area_build(
    owner: *const Owner,
    screen: Rect,
    monitors: *const Input,
    n_monitors: usize,
    windows: *const Strut,
    n_struts: usize,
) -> *const Snapshot {
    // SAFETY: GArray snapshots in the C adapter are immutable and live
    // until return. Empty GLib arrays may have null data pointers.
    let mut struts = if n_struts == 0 {
        Vec::new()
    } else {
        // SAFETY: The caller supplies n_struts contiguous MetaStrut values.
        unsafe { slice::from_raw_parts(windows, n_struts) }
            .iter()
            .rev()
            .copied()
            .collect()
    };
    // SAFETY: No foreign call runs while copying the owning cache's input.
    unsafe {
        struts.extend_from_slice(&(*owner).builtin);
    }
    let inputs = if n_monitors == 0 {
        &[][..]
    } else {
        // SAFETY: The caller supplies n_monitors live identities and rects.
        unsafe { slice::from_raw_parts(monitors, n_monitors) }
    };
    let mut warnings = Vec::new();
    let mut monitors = Vec::with_capacity(inputs.len());
    for input in inputs {
        // SAFETY: The monitor manager holds ordinary strong references to
        // every input. Capturing a reference cannot produce a toggle callback.
        let object = unsafe { g_object_ref(input.object) };
        let region = cache::spanning(input.rect, &struts);
        if region.is_empty() {
            warnings.push(Warning::Empty);
        }
        monitors.push(Monitor {
            object,
            bounds: input.rect,
            area: Rect::default(),
            region,
        });
    }
    let mut region = cache::spanning(screen, &struts);
    if region.is_empty() {
        warnings.push(Warning::Empty);
    }
    let mut area = cache::work_area(screen, &region, &mut warnings);
    area = cache::sane_area(area, screen, &mut warnings);
    for m in &mut monitors {
        m.area = cache::work_area(m.bounds, &m.region, &mut warnings);
    }
    if region.is_empty() {
        region.push(area);
    }
    for w in warnings {
        warn(w);
    }
    let (screen_edges, monitor_edges) = edges(screen, &monitors, &struts);
    Rc::into_raw(Rc::new(Snapshot {
        monitors,
        screen: area,
        region,
        struts,
        screen_edges,
        monitor_edges,
    }))
}

#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_work_area_cache_finish(
    owner: *mut Owner,
    ticket: u64,
    snapshot: *const Snapshot,
    valid: c_int,
) {
    // SAFETY: The C adapter transfers one build result. Finish clones it
    // only for a current ticket. Drop stale results after the borrow ends.
    let s = unsafe { Rc::from_raw(snapshot) };
    // SAFETY: The initiating C operation pins the owning workspace.
    unsafe {
        (*owner).finish(ticket, (valid != 0).then_some(&s));
    }
    drop(s);
}

#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_work_area_cache_set_builtin(
    owner: &mut Owner,
    struts: *const SList,
) -> c_int {
    // SAFETY: Setter caller provides a readable list; no callbacks here.
    let next = unsafe { read_struts(struts) };
    if owner.retired || owner.builtin == next {
        return 0;
    }
    owner.builtin = next;
    1
}
#[unsafe(no_mangle)]
extern "C" fn gr8_work_area_cache_copy_builtin(owner: &Owner) -> *mut SList {
    copy_struts(&owner.builtin)
}

#[unsafe(no_mangle)]
extern "C" fn gr8_work_area_extend_strut(s: &mut Strut, screen: Rect) {
    cache::extend_strut(s, screen);
}

// C supplies an initialized cache main-thread borrow and writable
// rectangle. Only values are copied and no callbacks run here.
#[unsafe(no_mangle)]
extern "C" fn gr8_work_area_cache_read_rect(
    owner: &Owner,
    monitor: *mut c_void,
    out: &mut Rect,
) -> c_int {
    let Some(snapshot) = owner.current.as_deref() else {
        return 0;
    };
    *out = snapshot.rect(monitor).unwrap_or_default();
    1
}

#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_work_area_snapshot_rect(
    s: *const Snapshot,
    m: *mut c_void,
    out: &mut Rect,
) -> c_int {
    // SAFETY: Borrow the caller's owned snapshot for this leaf query only.
    let result = unsafe { s.as_ref() }.and_then(|s| s.rect(m));
    *out = result.unwrap_or_default();
    result.is_some().into()
}
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_work_area_snapshot_copy_region(
    s: *const Snapshot,
    m: *mut c_void,
) -> *mut List {
    // SAFETY: The snapshot remains retained for the whole conversion.
    let Some(s) = (unsafe { s.as_ref() }) else {
        return ptr::null_mut();
    };
    let values = if m.is_null() {
        &s.region[..]
    } else {
        s.monitors
            .iter()
            .find(|x| x.object == m)
            .map_or(&[][..], |x| x.region.as_slice())
    };
    copy_list(values)
}
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_work_area_snapshot_copy_edges(
    s: *const Snapshot,
    monitor: c_int,
) -> *mut List {
    // SAFETY: The snapshot remains retained for the whole conversion.
    let Some(s) = (unsafe { s.as_ref() }) else {
        return ptr::null_mut();
    };
    copy_list(if monitor != 0 {
        &s.monitor_edges
    } else {
        &s.screen_edges
    })
}
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_work_area_snapshot_copy_struts(s: *const Snapshot) -> *mut SList {
    // SAFETY: The snapshot remains retained for the whole conversion.
    unsafe { s.as_ref() }.map_or(ptr::null_mut(), |s| copy_struts(&s.struts))
}

#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_work_area_spanning(base: *const Rect, struts: *const SList) -> *mut List {
    // SAFETY: Snapshot the call's read-only C arguments before any warning.
    let (base, struts) = unsafe { (base.read(), read_struts(struts)) };
    let region = cache::spanning(base, &struts);
    if region.is_empty() {
        warn(Warning::Empty);
    }
    copy_list(&region)
}
