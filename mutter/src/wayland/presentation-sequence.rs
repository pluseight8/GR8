// SPDX-License-Identifier: GPL-2.0-or-later
// Mutter 51.1 presentation timing. Upstream notices remain in meta-wayland-presentation-time.c.

use core::{
    ffi::{c_int, c_void},
    ptr,
};

const HW_CLOCK: u32 = 1 << 0;
const ZERO_COPY: u32 = 1 << 1;
const VSYNC: u32 = 1 << 2;

const KIND_VSYNC: u32 = 1 << 0;
const KIND_HW_CLOCK: u32 = 1 << 1;
const KIND_HW_COMPLETION: u32 = 1 << 2;
const KIND_ZERO_COPY: u32 = 1 << 3;

#[repr(C)]
struct Sequence {
    // Used only as an identity. A native output is never dereferenced here.
    output: *const c_void,
    view_frame_counter: i64,
    sequence: u64,
    output_sequence: u32,
    valid: bool,
}

const _: () = {
    assert!(size_of::<Sequence>() <= size_of::<[u64; 4]>());
    assert!(align_of::<Sequence>() <= align_of::<[u64; 4]>());
};

#[repr(C)]
struct Frame {
    output: *const c_void,
    view_frame_counter: i64,
    time_us: i64,
    drm_sequence: u32,
    flags: u32,
    refresh_rate: f32,
    protocol_version: c_int,
    variable_refresh_rate: c_int,
}

#[repr(C)]
struct Presented {
    seconds_hi: u32,
    seconds_lo: u32,
    nanoseconds: u32,
    refresh_ns: u32,
    sequence_hi: u32,
    sequence_lo: u32,
    flags: u32,
    invalid_vsync_sequence: c_int,
}

impl Sequence {
    fn update(&mut self, frame: &Frame) -> bool {
        let same_output = self.output == frame.output;
        if same_output && self.view_frame_counter == frame.view_frame_counter {
            return false;
        }

        self.view_frame_counter = frame.view_frame_counter;
        let vsync = frame.flags & VSYNC != 0;
        let invalid_zero =
            frame.drm_sequence == 0 && !(self.valid && self.output_sequence == u32::MAX);
        let valid = vsync && !invalid_zero;
        let delta = if valid && self.valid && same_output {
            frame.drm_sequence.wrapping_sub(self.output_sequence)
        } else {
            1
        };

        self.sequence = self.sequence.wrapping_add(u64::from(delta));
        self.output = frame.output;
        self.valid = valid;
        if valid {
            self.output_sequence = frame.drm_sequence;
        }
        vsync && invalid_zero
    }
}

/// SAFETY: Initialization provides uniquely writable aligned surface storage.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_presentation_sequence_init(state: *mut Sequence) {
    // SAFETY: The native surface has not published feedback yet.
    unsafe {
        state.write(Sequence {
            output: ptr::null(),
            view_frame_counter: 0,
            sequence: 0,
            output_sequence: 0,
            valid: false,
        });
    }
}

/// SAFETY: The compositor thread supplies its distinct live sequence owner
/// and an immutable frame snapshot. Neither reference outlives this call.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_presentation_frame(
    state: *mut Sequence,
    frame: *const Frame,
) -> Presented {
    // SAFETY: This update runs without foreign effects or reentrant calls.
    let (state, frame) = unsafe { (&mut *state, &*frame) };
    let invalid_vsync_sequence = state.update(frame);
    let seconds = (frame.time_us / 1_000_000) as u64;
    let refresh_ns = if frame.variable_refresh_rate != 0 && frame.protocol_version == 1 {
        0
    } else {
        (f64::from(1_000_000_000.0f32 / frame.refresh_rate) + 0.5) as u32
    };
    let mut flags = KIND_HW_COMPLETION;
    for (native, wire) in [
        (HW_CLOCK, KIND_HW_CLOCK),
        (ZERO_COPY, KIND_ZERO_COPY),
        (VSYNC, KIND_VSYNC),
    ] {
        if frame.flags & native != 0 {
            flags |= wire;
        }
    }

    Presented {
        seconds_hi: (seconds >> 32) as u32,
        seconds_lo: seconds as u32,
        nanoseconds: (frame.time_us % 1_000_000 * 1_000) as u32,
        refresh_ns,
        sequence_hi: (state.sequence >> 32) as u32,
        sequence_lo: state.sequence as u32,
        flags,
        invalid_vsync_sequence: invalid_vsync_sequence.into(),
    }
}
