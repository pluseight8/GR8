#![no_std]
#![deny(unsafe_op_in_unsafe_fn, clippy::undocumented_unsafe_blocks)]

mod geometry;
mod rectangle;
mod transform;

#[cfg(test)]
#[path = "../../src/core/placement.rs"]
mod placement;
