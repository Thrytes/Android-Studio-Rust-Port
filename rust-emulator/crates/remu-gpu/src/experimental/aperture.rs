//! Diagnostic region 1. Within the 3.25-4 GiB hole, above virtio-mmio
//! and below the IOAPIC/local APIC. Never part of usable RAM.
pub const BASE: u64 = 0xd800_0000;
pub const LENGTH: u64 = 64 << 20;
/// Extra address space for fragmentation of long-lived Android GEM maps.
/// No backing is allocated by advertising this range.
pub const LIVE_LENGTH: u64 = 96 << 20;
pub const PAGE: u64 = 4096;
pub const MAX_BLOB: u64 = 16 << 20;

/// A page-aligned subrange whose end is known not to overflow.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Slot {
    base: u64,
    size: u64,
}
impl Slot {
    pub fn new(offset: u64, size: u64) -> Option<Self> {
        Self::within(offset, size, LENGTH)
    }
    pub(super) fn live(offset: u64, size: u64) -> Option<Self> {
        Self::within(offset, size, LIVE_LENGTH)
    }
    fn within(offset: u64, size: u64, length: u64) -> Option<Self> {
        if size == 0
            || size > MAX_BLOB
            || !offset.is_multiple_of(PAGE)
            || !size.is_multiple_of(PAGE)
            || offset.checked_add(size)? > length
        {
            return None;
        }
        Some(Self {
            base: BASE + offset,
            size,
        })
    }
    pub fn base(self) -> u64 {
        self.base
    }
    pub fn size(self) -> u64 {
        self.size
    }
    pub fn overlaps(self, other: Self) -> bool {
        self.base < other.base + other.size && other.base < self.base + self.size
    }
}

/// Maps a page-aligned host-owned backing pointer into a live VM's
/// guest-physical SHM aperture `[BASE, BASE + LIVE_LENGTH)`.
///
/// # Safety
/// Callers must keep `host_ptr..host_ptr+size` alive, aligned, and unmoved
/// until `unmap(gpa, size)` succeeds or the VM partition is destroyed.
pub trait LiveAperture: Send {
    /// Map `size` bytes at `host_ptr` to guest-physical `gpa` (RW, non-executable).
    ///
    /// # Safety
    /// `host_ptr` must be valid, 4 KiB-aligned, writable for `size` bytes, and
    /// stay live until `unmap` succeeds or the VM partition shuts down.
    unsafe fn map(&self, gpa: u64, host_ptr: *mut u8, size: u64) -> Result<(), String>;
    /// Unmap the exact previously mapped `(gpa, size)` range.
    fn unmap(&self, gpa: u64, size: u64) -> Result<(), String>;
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ranges() {
        for (o, n) in [
            (0, 0),
            (1, PAGE),
            (0, PAGE + 1),
            (0, MAX_BLOB + PAGE),
            (LENGTH, PAGE),
            (u64::MAX - PAGE + 1, PAGE),
        ] {
            assert!(Slot::new(o, n).is_none())
        }
        let end = Slot::new(LENGTH - PAGE, PAGE).unwrap();
        assert_eq!(end.base() + end.size(), BASE + LENGTH);
        assert!(Slot::new(LENGTH - PAGE * 2, PAGE * 2)
            .unwrap()
            .overlaps(end));
        assert!(!Slot::new(LENGTH - PAGE * 2, PAGE).unwrap().overlaps(end));
    }
}
