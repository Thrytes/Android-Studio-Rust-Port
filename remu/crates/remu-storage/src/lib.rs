//! Disk image backends for the remu Android emulator.
//!
//! A [`DiskImage`] is a bounded, seekable byte store attached to a virtual
//! block device. Backends never see guest addresses: the virtio-blk device
//! validates the guest request (sector arithmetic, descriptor lengths) before
//! calling into a backend, and every backend call is bounds-checked again
//! against the image size.
//!
//! The trait is deliberately small so that future formats (Android sparse
//! images, qcow2-style overlays, shared base images) can implement it without
//! touching the device model.

#![warn(missing_docs)]
#![deny(unsafe_op_in_unsafe_fn)]

mod fileio;
pub mod gpt;
pub mod raw;
mod sha256;
pub mod sparse;
pub mod super_partition;

pub use raw::RawDiskImage;
pub use sparse::SparseImage;

/// A random-access disk image.
pub trait DiskImage {
    /// Size of the image in bytes.
    fn size(&self) -> u64;

    /// Reads exactly `buffer.len()` bytes at `offset`.
    ///
    /// # Errors
    ///
    /// Returns an error if `offset + buffer.len()` exceeds [`DiskImage::size`]
    /// or the host I/O fails.
    fn read_at(&self, offset: u64, buffer: &mut [u8]) -> remu_core::Result<()>;

    /// Writes exactly `buffer.len()` bytes at `offset`.
    ///
    /// # Errors
    ///
    /// Returns an error for read-only images, out-of-bounds ranges or host I/O
    /// failures.
    fn write_at(&mut self, offset: u64, buffer: &[u8]) -> remu_core::Result<()>;

    /// Flushes previously written data to stable storage.
    fn flush(&mut self) -> remu_core::Result<()>;

    /// Whether the image rejects writes.
    fn is_read_only(&self) -> bool;
}
