// SPDX-License-Identifier: GPL-2.0-or-later
// Port of Mutter 51.1 normal hints. See window.c and meta-window-wayland.c
// for the upstream copyright notices.

use crate::frame_conversion::FrameBorder;
use crate::window_state::window_restore_geometry::scale_dimension;
use core::ffi::{c_char, c_float, c_int, c_long};

const MIN_SIZE: c_long = 1 << 4;
const MAX_SIZE: c_long = 1 << 5;
const RESIZE_INCREMENTS: c_long = 1 << 6;
const ASPECT: c_long = 1 << 7;
const BASE_SIZE: c_long = 1 << 8;
const WIN_GRAVITY: c_long = 1 << 9;
const NORTH_WEST: c_int = 1;
const UNBOUNDED: c_int = c_int::MAX;

/// XSizeHints layout, also used by MetaSizeHints. Position and size are only
/// present for ABI compatibility. ConfigureRequest geometry is a separate owner.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
struct SizeHints {
    flags: c_long,
    requested: [c_int; 4],
    min: [c_int; 2],
    max: [c_int; 2],
    increment: [c_int; 2],
    min_aspect: [c_int; 2],
    max_aspect: [c_int; 2],
    base: [c_int; 2],
    gravity: c_int,
}

#[repr(C)]
enum Topic {
    Base,
    Min,
    Max,
    Increment,
    Aspect,
    Gravity,
    DefaultGravity,
    InvalidLimit,
    InvalidIncrement,
    AlignLimit,
    InvertedLimits,
    InvertedAspect,
    ImpossibleMinAspect,
    ImpossibleMaxAspect,
}

#[repr(C)]
struct Diagnostic {
    topic: Topic,
    axis: c_int,
    maximum: c_int,
    values: [c_int; 4],
}

impl Diagnostic {
    fn new(topic: Topic, values: [c_int; 4]) -> Self {
        Self {
            topic,
            axis: 0,
            maximum: 0,
            values,
        }
    }

    fn at(mut self, axis: usize, maximum: bool) -> Self {
        self.axis = axis as c_int;
        self.maximum = maximum.into();
        self
    }
}

type Describe = unsafe extern "C" fn(*const c_char, *const Diagnostic);

fn align_limit(
    value: &mut c_int,
    base: c_int,
    increment: c_int,
    axis: usize,
    maximum: bool,
    note: &mut impl FnMut(Diagnostic),
) {
    let delta = i64::from(*value) - i64::from(base);
    let step = i64::from(increment);
    if (maximum && *value == UNBOUNDED) || delta.checked_rem(step).unwrap_or(0) == 0 {
        return;
    }

    let quotient = delta.checked_div(step).unwrap_or(0);
    let aligned = i64::from(base) + (quotient + i64::from(!maximum)) * step;
    let aligned = aligned.clamp(i64::from(c_int::MIN), i64::from(UNBOUNDED)) as c_int;
    note(Diagnostic::new(Topic::AlignLimit, [increment, *value, base, aligned]).at(axis, maximum));
    *value = aligned;
}

impl SizeHints {
    fn normalize(mut self, mut note: impl FnMut(Diagnostic)) -> Self {
        self.requested = [0; 4];

        if self.flags & BASE_SIZE != 0 {
            let [w, h] = self.base;
            note(Diagnostic::new(Topic::Base, [w, h, 0, 0]));
        } else if self.flags & MIN_SIZE != 0 {
            self.base = self.min;
        } else {
            self.base = [0; 2];
        }

        if self.flags & MIN_SIZE != 0 {
            let [w, h] = self.min;
            note(Diagnostic::new(Topic::Min, [w, h, 0, 0]));
        } else {
            self.min = self.base;
        }

        if self.flags & MAX_SIZE != 0 {
            let [w, h] = self.max;
            note(Diagnostic::new(Topic::Max, [w, h, 0, 0]));
        } else {
            self.max = [UNBOUNDED; 2];
        }

        if self.flags & RESIZE_INCREMENTS != 0 {
            let [w, h] = self.increment;
            note(Diagnostic::new(Topic::Increment, [w, h, 0, 0]));
        } else {
            self.increment = [1; 2];
        }

        const MIN_ASPECT: [c_int; 2] = [1, UNBOUNDED];
        const MAX_ASPECT: [c_int; 2] = [UNBOUNDED, 1];
        if self.flags & ASPECT != 0 {
            let [min_num, min_den] = self.min_aspect;
            let [max_num, max_den] = self.max_aspect;
            note(Diagnostic::new(
                Topic::Aspect,
                [min_num, min_den, max_num, max_den],
            ));
        } else {
            self.min_aspect = MIN_ASPECT;
            self.max_aspect = MAX_ASPECT;
        }

        if self.flags & WIN_GRAVITY != 0 {
            note(Diagnostic::new(Topic::Gravity, [self.gravity, 0, 0, 0]));
        } else {
            note(Diagnostic::new(Topic::DefaultGravity, [0; 4]));
            self.gravity = NORTH_WEST;
        }
        self.flags |= BASE_SIZE | MIN_SIZE | MAX_SIZE | RESIZE_INCREMENTS | ASPECT | WIN_GRAVITY;

        for (axis, (min, max)) in self.min.iter_mut().zip(&mut self.max).enumerate() {
            for (limit, maximum) in [(min, false), (max, true)] {
                if *limit < 1 {
                    note(Diagnostic::new(Topic::InvalidLimit, [0; 4]).at(axis, maximum));
                    *limit = 1;
                }
            }
        }
        for (axis, increment) in self.increment.iter_mut().enumerate() {
            if *increment < 1 {
                *increment = 1;
                note(Diagnostic::new(Topic::InvalidIncrement, [0; 4]).at(axis, false));
            }
        }
        self.min_aspect[1] = self.min_aspect[1].max(1);
        self.max_aspect[1] = self.max_aspect[1].max(1);

        for (axis, ((min, max), (base, step))) in self
            .min
            .iter_mut()
            .zip(&mut self.max)
            .zip(self.base.into_iter().zip(self.increment))
            .enumerate()
        {
            align_limit(min, base, step, axis, false, &mut note);
            align_limit(max, base, step, axis, true, &mut note);
        }
        for (axis, (min, max)) in self.min.into_iter().zip(&mut self.max).enumerate() {
            if *max < min {
                note(Diagnostic::new(Topic::InvertedLimits, [*max, min, 0, 0]).at(axis, true));
                *max = min;
            }
        }

        let ratio = |[num, den]: [c_int; 2]| f64::from(num) / f64::from(den);
        let min_aspect = ratio(self.min_aspect);
        let max_aspect = ratio(self.max_aspect);
        if min_aspect > max_aspect {
            note(Diagnostic::new(Topic::InvertedAspect, [0; 4]));
            self.min_aspect = MIN_ASPECT;
            self.max_aspect = MAX_ASPECT;
        } else {
            if self.min[1] > 0 && min_aspect > ratio([self.max[0], self.min[1]]) {
                note(Diagnostic::new(Topic::ImpossibleMinAspect, [0; 4]));
                self.min_aspect = MIN_ASPECT;
            }
            if max_aspect < ratio([self.min[0], self.max[1]]) {
                note(Diagnostic::new(Topic::ImpossibleMaxAspect, [0; 4]));
                self.max_aspect = MAX_ASPECT;
            }
        }
        self
    }

    fn set_wayland(&mut self, maximum: bool, size: [c_int; 2], scale: f32, border: FrameBorder) {
        let (bound, flag) = if maximum {
            (&mut self.max, MAX_SIZE)
        } else {
            (&mut self.min, MIN_SIZE)
        };
        if size == [0; 2] {
            *bound = [if maximum { UNBOUNDED } else { 0 }; 2];
            self.flags &= !flag;
            return;
        }

        let extents = [
            c_int::from(border.left) + c_int::from(border.right),
            c_int::from(border.top) + c_int::from(border.bottom),
        ];
        *bound = core::array::from_fn(|axis| {
            let value = scale_dimension(size[axis], scale).saturating_add(extents[axis]);
            if maximum && value <= 0 {
                UNBOUNDED
            } else {
                value
            }
        });
        self.flags |= flag;
    }
}

/// # Safety
/// The private MetaWindow storage is initialized and live on its compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_size_hints_read(state: *const SizeHints) -> SizeHints {
    // SAFETY: The caller guarantees the layout of its initialized inline storage.
    unsafe { state.read() }
}

/// # Safety
/// The state is uniquely writable, the input is null or readable, and the optional
/// diagnostic callback reads the description and message only during its call.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_size_hints_normalize(
    state: *mut SizeHints,
    input: *const SizeHints,
    describe: *const c_char,
    describe_topic: Option<Describe>,
) {
    // SAFETY: A non-null input is readable. Copy it before replacing the state.
    let incoming = unsafe { input.as_ref() }.copied().unwrap_or_default();
    // SAFETY: The inline state is uniquely writable until the replacement publishes.
    unsafe { state.write(incoming.normalize(|_| {})) };

    if let Some(describe_topic) = describe_topic {
        // Replay diagnostics from the original input after publishing. Native logging
        // can reenter, so no reference or pending write to the owner spans a log call.
        incoming.normalize(|diagnostic| {
            // SAFETY: The callback uses the borrowed diagnostic and description only during this call.
            unsafe { describe_topic(describe, &diagnostic) };
        });
    }
}

/// # Safety
/// The private MetaWindow storage is live and uniquely writable on its compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_size_hints_rescale(state: *mut SizeHints, factor: c_float) {
    // SAFETY: Neither size scaling nor publication dispatches foreign callbacks.
    let hints = unsafe { &mut *state };
    hints.min = hints.min.map(|value| scale_dimension(value, factor));
    hints.max = hints.max.map(|value| scale_dimension(value, factor));
}

/// # Safety
/// The private MetaWindow storage is live and the border matches MetaFrameBorder.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_window_size_hints_set_wayland(
    state: *mut SizeHints,
    maximum: c_int,
    width: c_int,
    height: c_int,
    scale: c_float,
    border: FrameBorder,
) {
    // SAFETY: The single compositor thread owns this callback-free mutation.
    unsafe { &mut *state }.set_wayland(maximum != 0, [width, height], scale, border);
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::ptr;

    unsafe extern "C" fn nested_update(context: *const c_char, diagnostic: *const Diagnostic) {
        // SAFETY: The test passes a writable size-hints owner as the callback context.
        let state = context.cast_mut().cast::<SizeHints>();
        // SAFETY: Diagnostics are readable only during this callback.
        if matches!(unsafe { &*diagnostic }.topic, Topic::Base) {
            // SAFETY: The enclosing operation already published and holds no live borrow.
            unsafe {
                assert_eq!((*state).min, [12, 24]);
                gr8_window_size_hints_set_wayland(state, 0, 0, 0, 1.0, FrameBorder::default());
            }
        }
    }

    #[test]
    fn nested_diagnostic_can_replace_published_size_hints() {
        let incoming = SizeHints {
            flags: BASE_SIZE,
            base: [12, 24],
            ..SizeHints::default()
        };
        let mut state = SizeHints::default();
        let owner = ptr::from_mut(&mut state);
        // SAFETY: The test pins the input and state, and reenters only after publication.
        unsafe {
            gr8_window_size_hints_normalize(owner, &incoming, owner.cast(), Some(nested_update));
        }
        assert_eq!(state.min, [0; 2]);
        assert_eq!(state.flags & MIN_SIZE, 0);
    }
}
