//! Virtio devices and transports for the remu Android emulator.
//!
//! - [`queue`] - split virtqueue (descriptor table, available/used rings).
//! - [`device`] - the device trait and shared virtio constants.
//! - [`mmio`] - virtio-mmio transport (version 2, modern).
//! - [`block`] - virtio-blk device over a [`remu_storage::DiskImage`].
//!
//! The transport is deliberately separated from the device: the same block
//! device can later be exposed over virtio-pci for Android guests without
//! touching its request handling.

#![warn(missing_docs)]
#![deny(unsafe_op_in_unsafe_fn)]

pub mod balloon;
#[cfg(feature = "balloon-lab")]
pub use balloon::diagnostic_balloon;
pub mod block;
pub mod console;
pub mod device;
pub mod gpu;
pub mod input;
pub mod mmio;
pub mod net;
pub mod queue;
pub mod snd;
pub mod vsock;
