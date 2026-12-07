// SPDX-License-Identifier: GPL-2.0-or-later
// Port of workspace.c and boxes.c from Mutter 51.1.
// Copyright (C) 2005, 2006 Elijah Newren
// Copyright (C) 1995-2000 GTK+ Team
// Copyright (C) 2001 Havoc Pennington
// Copyright (C) 2002 Red Hat, Inc.
// Original notices remain in the corresponding C files.

extern crate alloc;

use self::alloc::{rc::Rc, vec, vec::Vec};
use crate::geometry::Rectangle as Rect;
use core::{cmp::Reverse, ffi::c_uint};

pub(super) const LEFT: u32 = 1;
pub(super) const RIGHT: u32 = 2;
pub(super) const TOP: u32 = 4;
pub(super) const BOTTOM: u32 = 8;

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Strut {
    pub rect: Rect,
    pub side: c_uint,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct Edge {
    pub rect: Rect,
    pub side: c_uint,
    pub kind: c_uint,
}

#[derive(Default)]
pub(super) struct Cache<S> {
    pub builtin: Vec<Strut>,
    pub current: Option<Rc<S>>,
    revision: u64,
    building: Option<u64>,
    pub retired: bool,
}

impl<S> Cache<S> {
    pub fn new() -> Self {
        Self {
            builtin: vec![],
            current: None,
            revision: 1,
            building: None,
            retired: false,
        }
    }

    pub fn begin(&mut self) -> Option<u64> {
        if self.retired || self.current.is_some() || self.building.is_some() {
            return None;
        }
        self.building = Some(self.revision);
        Some(self.revision)
    }

    // Even when there is no published snapshot, supersede an in-flight build.
    // The caller releases the old snapshot after the mutable borrow ends.
    pub fn invalidate(&mut self) -> Option<Rc<S>> {
        self.revision = self.revision.wrapping_add(1).max(1);
        self.building = None;
        self.current.take()
    }

    pub fn finish(&mut self, ticket: u64, result: Option<&Rc<S>>) {
        if self.building == Some(ticket) && !self.retired {
            self.building = None;
            self.current = result.cloned();
        }
    }
}

fn extent(value: i64) -> i32 {
    value.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
}

pub(super) fn extend_strut(s: &mut Strut, display: Rect) {
    match s.side {
        LEFT => {
            s.rect.width = extent(s.rect.right());
            s.rect.x = 0;
        }
        RIGHT => s.rect.width = display.width.saturating_sub(s.rect.x),
        TOP => {
            s.rect.height = extent(s.rect.bottom());
            s.rect.y = 0;
        }
        BOTTOM => s.rect.height = display.height.saturating_sub(s.rect.y),
        _ => {}
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Warning {
    Empty,
    Clip,
    Width(i32),
    Height(i32),
}

pub(super) fn spanning(base: Rect, struts: &[Strut]) -> Vec<Rect> {
    let mut region = vec![base];
    for s in struts {
        let q = s.rect;
        let aligned = match s.side {
            LEFT => q.x <= base.x,
            RIGHT => q.right() >= base.right(),
            TOP => q.y <= base.y,
            BOTTOM => q.bottom() >= base.bottom(),
            _ => false,
        };
        let mut pieces = Vec::new();
        for r in region {
            if !aligned || !q.overlaps(r) {
                pieces.push(r);
                continue;
            }
            if r.x < q.x {
                pieces.push(Rect {
                    width: q.x.saturating_sub(r.x),
                    ..r
                });
            }
            if r.right() > q.right() {
                pieces.push(Rect {
                    x: extent(q.right()),
                    width: extent(r.right() - q.right()),
                    ..r
                });
            }
            if r.y < q.y {
                pieces.push(Rect {
                    height: q.y.saturating_sub(r.y),
                    ..r
                });
            }
            if r.bottom() > q.bottom() {
                pieces.push(Rect {
                    y: extent(q.bottom()),
                    height: extent(r.bottom() - q.bottom()),
                    ..r
                });
            }
        }
        // Each split used g_list_prepend, including unsplit rectangles.
        pieces.reverse();
        region = pieces;
    }
    // Preserve insertion order on ties. The old comparator used signed int
    // rectangle areas. Widening avoids overflow on large logical layouts.
    region.sort_by_key(|r| Reverse(i64::from(r.width) * i64::from(r.height)));
    let mut i = 0;
    while i + 1 < region.len() {
        let mut j = i + 1;
        while j < region.len() {
            let (a, b) = (region[i], region[j]);
            if a.contains(b) {
                region.remove(j);
            } else if b.contains(a) {
                region.remove(i);
                j = i + 1;
            } else if (a.y == b.y
                && a.height == b.height
                && a.right() >= i64::from(b.x)
                && b.right() >= i64::from(a.x))
                || (a.x == b.x
                    && a.width == b.width
                    && a.bottom() >= i64::from(b.y)
                    && b.bottom() >= i64::from(a.y))
            {
                region[i] = a.union(b);
                region.remove(j);
            } else {
                j += 1;
            }
        }
        i += 1;
    }
    region
}

pub(super) fn work_area(base: Rect, region: &[Rect], warnings: &mut Vec<Warning>) -> Rect {
    if region.is_empty() {
        return Rect {
            width: -1,
            height: -1,
            ..base
        };
    }
    // Every span is contained in base. The first span with the largest
    // positive intersection is precisely clipping with neither axis fixed.
    let mut best = base;
    let mut best_area = 0;
    for &r in region {
        let area = i64::from(r.width) * i64::from(r.height);
        if area > best_area {
            best = r;
            best_area = area;
        }
    }
    if best_area == 0 {
        warnings.push(Warning::Clip);
    }
    best
}

pub(super) fn sane_area(mut area: Rect, base: Rect, warnings: &mut Vec<Warning>) -> Rect {
    let mut adjust = |origin: &mut i32, size: &mut i32, limit: i32, warning: fn(i32) -> Warning| {
        if *size >= 100 || *size == limit {
            return;
        }
        warnings.push(warning(*size));
        if *size < 1 {
            *origin = (limit - 100) / 2;
            *size = 100;
        } else {
            let amount = (100 - *size) / 2;
            *origin = origin.saturating_sub(amount);
            *size += 2 * amount;
        }
    };
    adjust(&mut area.x, &mut area.width, base.width, Warning::Width);
    adjust(&mut area.y, &mut area.height, base.height, Warning::Height);
    area
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn nested_build_and_retained_reader() {
        let mut cache = Cache::new();
        let a = cache.begin().unwrap();
        assert_eq!(cache.begin(), None);
        cache.invalidate();
        let b = cache.begin().unwrap();
        cache.finish(a, Some(&Rc::new(1)));
        assert!(cache.current.is_none());
        cache.finish(b, Some(&Rc::new(2)));
        let retained = cache.invalidate().unwrap();
        let c = cache.begin().unwrap();
        cache.finish(c, Some(&Rc::new(3)));
        assert_eq!((*retained, **cache.current.as_ref().unwrap()), (2, 3));
    }

    #[test]
    fn ordered_spans_and_fully_covered_screen() {
        let base = Rect {
            x: 0,
            y: 0,
            width: 400,
            height: 300,
        };
        let mut strut = Strut {
            rect: Rect {
                width: 80,
                height: 40,
                ..base
            },
            side: TOP,
        };
        let r = spanning(base, &[strut]);
        assert_eq!(
            r,
            [
                Rect {
                    y: 40,
                    height: 260,
                    ..base
                },
                Rect {
                    x: 80,
                    width: 320,
                    ..base
                }
            ]
        );
        strut.rect = base;
        let empty = spanning(base, &[strut]);
        let mut warnings = Vec::new();
        assert!(empty.is_empty());
        let clipped = work_area(base, &empty, &mut warnings);
        assert_eq!(
            sane_area(clipped, base, &mut warnings),
            Rect {
                x: 150,
                y: 100,
                width: 100,
                height: 100
            }
        );
        assert_eq!(warnings, [Warning::Width(-1), Warning::Height(-1)]);
    }
}
