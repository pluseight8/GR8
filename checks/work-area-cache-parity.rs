// SPDX-License-Identifier: GPL-2.0-or-later
//! Link the original boxes.c object and the candidate workspace archive in
//! one process. Compare each element, including order and duplicates.
#![deny(unsafe_op_in_unsafe_fn, clippy::undocumented_unsafe_blocks)]
use std::{
    cell::Cell,
    ffi::{c_char, c_int, c_uint, c_void},
    ptr,
};
type Object = *mut c_void;
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Rect {
    x: i32,
    y: i32,
    width: i32,
    height: i32,
}
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Strut {
    rect: Rect,
    side: u32,
}
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Edge {
    rect: Rect,
    side: u32,
    kind: u32,
}
#[repr(C)]
struct List {
    data: Object,
    next: *mut List,
    prev: *mut List,
}
#[repr(C)]
struct SList {
    data: Object,
    next: *mut SList,
}
#[repr(C)]
struct Monitor {
    object: Object,
    bounds: Rect,
    scale: f32,
    transform: u32,
}

unsafe extern "C" {
    fn g_object_get_type() -> usize;
    fn g_object_new(ty: usize, first: *const c_char, ...) -> Object;
    fn g_object_unref(object: Object);
    fn g_object_add_weak_pointer(object: Object, slot: *mut Object);
    fn g_list_prepend(list: *mut List, data: Object) -> *mut List;
    fn g_list_free(list: *mut List);
    fn g_slist_prepend(list: *mut SList, data: Object) -> *mut SList;
    fn g_slist_free(list: *mut SList);
    fn g_slist_free_full(list: *mut SList, destroy: unsafe extern "C" fn(Object));
    fn g_free(p: Object);
    fn meta_rectangle_get_minimal_spanning_set_for_region(
        base: *const Rect,
        struts: *const SList,
    ) -> *mut List;
    fn meta_rectangle_free_list_and_elements(list: *mut List);
    fn meta_rectangle_clip_to_region(region: *const List, fixed: c_uint, area: *mut Rect);
    fn meta_rectangle_find_onscreen_edges(rect: *const Rect, struts: *const SList) -> *mut List;
    fn meta_rectangle_find_nonintersected_monitor_edges(
        rects: *const List,
        struts: *const SList,
    ) -> *mut List;
    fn gr8_work_area_cache_new() -> Object;
    fn gr8_work_area_cache_free(c: Object);
    fn gr8_work_area_cache_set_builtin(c: Object, list: *const SList) -> c_int;
    fn gr8_work_area_cache_begin(c: Object) -> u64;
    fn gr8_work_area_cache_invalidate(c: Object, retire: c_int) -> Object;
    fn gr8_work_area_build(
        c: Object,
        screen: Rect,
        monitors: *const Monitor,
        nmon: usize,
        windows: *const Strut,
        nwin: usize,
    ) -> Object;
    fn gr8_work_area_cache_finish(c: Object, ticket: u64, s: Object, valid: c_int);
    fn gr8_work_area_cache_current(c: Object) -> Object;
    fn gr8_work_area_cache_read_rect(c: Object, m: Object, out: *mut Rect) -> c_int;
    fn gr8_work_area_snapshot_unref(s: Object);
    fn gr8_work_area_snapshot_rect(s: Object, m: Object, out: *mut Rect) -> c_int;
    fn gr8_work_area_snapshot_copy_region(s: Object, m: Object) -> *mut List;
    fn gr8_work_area_snapshot_copy_edges(s: Object, monitor: c_int) -> *mut List;
    fn gr8_work_area_snapshot_copy_struts(s: Object) -> *mut SList;
}

fn raw<T>(x: &T) -> Object {
    ptr::from_ref(x).cast_mut().cast()
}
unsafe fn take<T: Copy>(head: *mut List) -> Vec<T> {
    let mut result = Vec::new();
    let mut next = head;
    // SAFETY: Each input comes from a transfer-full API with the chosen
    // element type. Free its GList and contents after copying.
    unsafe {
        while let Some(node) = next.as_ref() {
            result.push(*node.data.cast::<T>());
            next = node.next;
        }
        meta_rectangle_free_list_and_elements(head);
    }
    result
}
fn slist(struts: &[Strut]) -> *mut SList {
    let mut list = ptr::null_mut();
    for s in struts.iter().rev() {
        // SAFETY: The caller keeps struts alive until it frees the temporary nodes.
        unsafe {
            list = g_slist_prepend(list, raw(s));
        }
    }
    list
}
const BASE: Rect = Rect {
    x: 0,
    y: 0,
    width: 1200,
    height: 800,
};
const LEFT: Rect = Rect {
    x: 0,
    y: 0,
    width: 530,
    height: 800,
};
const RIGHT: Rect = Rect {
    x: 530,
    y: 125,
    width: 670,
    height: 675,
};

// Reenter the candidate once from the same warning boundary as g_warning.
// Both outer and nested functions retain their own input data.
thread_local! {static REENTER:Cell<Object>=const{Cell::new(ptr::null_mut())};}
#[unsafe(no_mangle)]
extern "C" fn gr8_work_area_warning(kind: c_uint, _: c_int) {
    assert!(kind <= 3);
    let owner = REENTER.replace(ptr::null_mut());
    if !owner.is_null() {
        // SAFETY: The outer fixture pins owner, installs this callback once
        // and has a live build ticket but no published snapshot.
        unsafe {
            assert!(gr8_work_area_cache_invalidate(owner, 0).is_null());
            assert_ne!(gr8_work_area_cache_set_builtin(owner, ptr::null()), 0);
            let ticket = gr8_work_area_cache_begin(owner);
            assert_ne!(ticket, 0);
            let s = gr8_work_area_build(owner, BASE, ptr::null(), 0, ptr::null(), 0);
            gr8_work_area_cache_finish(owner, ticket, s, 1);
        }
    }
}

fn generated() {
    let mut rng = 713643_u32;
    let mut next = |n: i32| {
        rng ^= rng << 13;
        rng ^= rng >> 17;
        rng ^= rng << 5;
        (rng % n as u32) as i32
    };
    // SAFETY: All inputs and independently owned references live for the
    // relevant FFI calls. Comparisons consume only newly allocated copies.
    unsafe {
        let a = g_object_new(g_object_get_type(), ptr::null());
        let b = g_object_new(g_object_get_type(), ptr::null());
        let monitors = [
            Monitor {
                object: a,
                bounds: LEFT,
                scale: 1.0,
                transform: 0,
            },
            Monitor {
                object: b,
                bounds: RIGHT,
                scale: 1.25,
                transform: 1,
            },
        ];
        let mut monitor_nodes = ptr::null_mut();
        for m in &monitors {
            monitor_nodes = g_list_prepend(monitor_nodes, raw(&m.bounds));
        }
        let owner = gr8_work_area_cache_new();
        for i in 0..512 {
            let mut struts = Vec::new();
            for j in 0..(i % 9) {
                let side = 1 << next(4);
                let mut rect = Rect {
                    x: next(1100),
                    y: next(710),
                    width: 25 + next(45),
                    height: 30 + next(60),
                };
                match side {
                    1 => rect.x = if j % 3 == 0 { 530 } else { 0 },
                    2 => rect.x = 1200 - rect.width,
                    4 => rect.y = if j % 3 == 0 { 125 } else { 0 },
                    8 => rect.y = 800 - rect.height,
                    _ => unreachable!(),
                };
                struts.push(Strut { rect, side });
            }
            let split = struts.len() / 2;
            let (windows, builtin) = struts.split_at(split);
            let built = slist(builtin);
            gr8_work_area_cache_set_builtin(owner, built);
            g_slist_free(built);
            let expected_struts: Vec<_> = windows.iter().rev().chain(builtin).copied().collect();
            let all = slist(&expected_struts);
            let ticket = gr8_work_area_cache_begin(owner);
            assert_ne!(ticket, 0);
            let s = gr8_work_area_build(
                owner,
                BASE,
                monitors.as_ptr(),
                2,
                windows.as_ptr(),
                windows.len(),
            );
            gr8_work_area_cache_finish(owner, ticket, s, 1);
            let s = gr8_work_area_cache_current(owner);
            let list = gr8_work_area_snapshot_copy_struts(s);
            let mut iter = list;
            for expected in &expected_struts {
                assert!(!iter.is_null());
                assert_eq!((*iter).data.cast::<Strut>().read(), *expected);
                iter = (*iter).next;
            }
            assert!(iter.is_null());
            g_slist_free_full(list, g_free);
            for (m, base) in [(ptr::null_mut(), BASE), (a, LEFT), (b, RIGHT)] {
                let reference = meta_rectangle_get_minimal_spanning_set_for_region(&base, all);
                let mut area = base;
                meta_rectangle_clip_to_region(reference, 0, &mut area);
                assert_eq!(
                    take::<Rect>(gr8_work_area_snapshot_copy_region(s, m)),
                    take::<Rect>(reference)
                );
                let mut got = Rect::default();
                assert_eq!(gr8_work_area_snapshot_rect(s, m, &mut got), 1);
                let mut cached = Rect::default();
                assert_eq!(gr8_work_area_cache_read_rect(owner, m, &mut cached), 1);
                assert_eq!(cached, got);
                assert_eq!(got, area);
            }
            assert_eq!(
                take::<Edge>(gr8_work_area_snapshot_copy_edges(s, 0)),
                take::<Edge>(meta_rectangle_find_onscreen_edges(&BASE, all))
            );
            assert_eq!(
                take::<Edge>(gr8_work_area_snapshot_copy_edges(s, 1)),
                take::<Edge>(meta_rectangle_find_nonintersected_monitor_edges(
                    monitor_nodes,
                    all
                ))
            );
            g_slist_free(all);
            gr8_work_area_snapshot_unref(gr8_work_area_cache_invalidate(owner, 0));
            gr8_work_area_snapshot_unref(s);
        }
        g_list_free(monitor_nodes);
        gr8_work_area_cache_free(owner);
        g_object_unref(a);
        g_object_unref(b);
    }
    println!("512 ordered workspace cache comparisons passed");
}

fn reentry() {
    // SAFETY: The fixture owns the cache plus an independent reference to
    // its original snapshot and an initialized weak pointer to the monitor.
    unsafe {
        let owner = gr8_work_area_cache_new();
        let object = g_object_new(g_object_get_type(), ptr::null());
        let mut weak = object;
        g_object_add_weak_pointer(object, &raw mut weak);
        let monitor = Monitor {
            object,
            bounds: BASE,
            scale: 1.0,
            transform: 0,
        };
        let ticket = gr8_work_area_cache_begin(owner);
        let s = gr8_work_area_build(owner, BASE, &monitor, 1, ptr::null(), 0);
        gr8_work_area_cache_finish(owner, ticket, s, 1);
        let old = gr8_work_area_cache_invalidate(owner, 0);
        g_object_unref(object);
        assert_eq!(weak, monitor.object);
        let reserved = [Strut {
            rect: BASE,
            side: 4,
        }];
        let covered = slist(&reserved);
        gr8_work_area_cache_set_builtin(owner, covered);
        g_slist_free(covered);
        let ticket = gr8_work_area_cache_begin(owner);
        REENTER.set(owner);
        let stale = gr8_work_area_build(owner, BASE, ptr::null(), 0, ptr::null(), 0);
        gr8_work_area_cache_finish(owner, ticket, stale, 1);
        let current = gr8_work_area_cache_current(owner);
        assert_ne!(old, current);
        let mut rect = Rect::default();
        assert_eq!(
            gr8_work_area_snapshot_rect(current, ptr::null_mut(), &mut rect),
            1
        );
        assert_eq!(rect, BASE);
        gr8_work_area_snapshot_unref(gr8_work_area_cache_invalidate(owner, 1));
        assert_eq!(gr8_work_area_cache_begin(owner), 0);
        gr8_work_area_cache_free(owner);
        assert_eq!(
            gr8_work_area_snapshot_rect(old, monitor.object, &mut rect),
            1
        );
        assert_eq!(rect, BASE);
        gr8_work_area_snapshot_unref(old);
        assert!(weak.is_null());
        gr8_work_area_snapshot_unref(current);
    }
    println!("nested invalidation and retained snapshots survived retirement");
}
fn main() {
    generated();
    reentry();
}
