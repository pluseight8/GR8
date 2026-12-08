// SPDX-License-Identifier: GPL-2.0-or-later
// Pending surface FIFO and commit timing state from Mutter 51.1.
// Upstream notices remain in the native Wayland protocol adapters.

use core::ffi::{c_int, c_uint, c_void};

const BARRIER: u64 = 1;
const WAIT: u64 = 2;
const TARGET: u64 = 4;
const FIFO: u64 = BARRIER | WAIT;

#[derive(Default)]
#[repr(C)]
struct PendingSchedule {
    flags: u64,
    timestamp_us: i64,
}

const _: () = {
    assert!(size_of::<PendingSchedule>() == size_of::<[u64; 2]>());
    assert!(align_of::<PendingSchedule>() == align_of::<u64>());
};

/// # Safety
/// The new GObject lends its aligned pending-state slot before use.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_pending_schedule_init(schedule: *mut PendingSchedule) {
    // SAFETY: The uninitialized slot is writable for exactly one owner.
    unsafe { schedule.write(PendingSchedule::default()) };
}

/// # Safety
/// The compositor lends this initialized state exclusively.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_pending_schedule_reset(schedule: &mut PendingSchedule) {
    schedule.flags = 0;
}

/// # Safety
/// The caller lends distinct initialized owners.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_pending_schedule_merge(from: &PendingSchedule, to: &mut PendingSchedule) {
    if from.flags & TARGET != 0 && (to.flags & TARGET == 0 || from.timestamp_us > to.timestamp_us) {
        to.timestamp_us = from.timestamp_us;
        to.flags |= TARGET;
    }
    to.flags |= from.flags & FIFO;
}

/// # Safety
/// The protocol adapter lends this initialized pending state exclusively.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_pending_schedule_update_fifo(
    schedule: &mut PendingSchedule,
    set: c_uint,
    clear: c_uint,
) {
    schedule.flags &= !(u64::from(clear) & FIFO);
    schedule.flags |= u64::from(set) & FIFO;
}

/// # Safety
/// The compositor lends an initialized schedule on its owning thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_pending_schedule_fifo(schedule: &PendingSchedule) -> c_uint {
    (schedule.flags & FIFO) as c_uint
}

/// # Safety
/// Both objects are live on the compositor thread. The adapter borrows
/// the surface while checking its actor's frame clock.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_pending_schedule_arm_barrier(
    schedule: *const PendingSchedule,
    surface: *mut c_void,
    has_frame_clock: unsafe extern "C" fn(*mut c_void) -> c_int,
) -> c_int {
    // SAFETY: The compositor lends this initialized pending schedule.
    let requested = unsafe { (*schedule).flags & BARRIER != 0 };
    // SAFETY: The surface is live and no borrow of the schedule spans the call.
    c_int::from(requested && unsafe { has_frame_clock(surface) != 0 })
}

/// # Safety
/// The protocol adapter lends this initialized pending state exclusively.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_pending_schedule_set_target(
    schedule: &mut PendingSchedule,
    seconds_hi: u32,
    seconds_lo: u32,
    nanoseconds: u32,
) -> c_int {
    if schedule.flags & TARGET != 0 {
        return 1;
    }
    if nanoseconds > 999_999_999 {
        return 2;
    }

    let seconds = (u64::from(seconds_hi) << 32) | u64::from(seconds_lo);
    let micros = seconds
        .wrapping_mul(1_000_000)
        .wrapping_add(u64::from(nanoseconds / 1000));
    schedule.timestamp_us = micros as i64;
    schedule.flags |= TARGET;
    0
}

/// # Safety
/// The compositor lends an initialized schedule and distinct writable output.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_pending_schedule_target(
    schedule: &PendingSchedule,
    timestamp_us: *mut i64,
) -> c_int {
    if schedule.flags & TARGET == 0 {
        return 0;
    }

    // SAFETY: The flag guarantees an explicit timestamp, including zero.
    unsafe { timestamp_us.write(schedule.timestamp_us) };
    1
}
