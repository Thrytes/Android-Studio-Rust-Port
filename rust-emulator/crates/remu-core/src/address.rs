//! Guest-physical address types and memory-region descriptions.

use core::fmt;

use crate::error::{Error, Result};

/// A guest-physical address (GPA).
#[derive(Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct GuestAddress(u64);

impl GuestAddress {
    /// Address zero.
    pub const ZERO: Self = Self(0);

    /// Creates an address from a raw guest-physical value.
    pub const fn new(value: u64) -> Self {
        Self(value)
    }

    /// Returns the raw guest-physical value.
    pub const fn raw(self) -> u64 {
        self.0
    }

    /// Adds `offset`, returning `None` on 64-bit overflow.
    pub const fn checked_add(self, offset: u64) -> Option<Self> {
        match self.0.checked_add(offset) {
            Some(value) => Some(Self(value)),
            None => None,
        }
    }
}

impl fmt::Debug for GuestAddress {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "gpa {:#x}", self.0)
    }
}

impl fmt::Display for GuestAddress {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:#x}", self.0)
    }
}

impl From<u64> for GuestAddress {
    fn from(value: u64) -> Self {
        Self(value)
    }
}

impl From<GuestAddress> for u64 {
    fn from(value: GuestAddress) -> Self {
        value.0
    }
}

/// Access permissions for a guest memory region.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MemoryFlags {
    /// Guest reads are allowed.
    pub read: bool,
    /// Guest writes are allowed.
    pub write: bool,
    /// Guest instruction fetches are allowed.
    pub execute: bool,
}

impl MemoryFlags {
    /// No access at all.
    pub const NONE: Self = Self {
        read: false,
        write: false,
        execute: false,
    };

    /// Read-only memory.
    pub const READ: Self = Self {
        read: true,
        write: false,
        execute: false,
    };

    /// Read/write memory without execution.
    pub const READ_WRITE: Self = Self {
        read: true,
        write: true,
        execute: false,
    };

    /// Read/write/execute memory, used for the smoke-test guest.
    pub const READ_WRITE_EXECUTE: Self = Self {
        read: true,
        write: true,
        execute: true,
    };

    /// Returns `true` if every permission in `required` is granted.
    pub const fn contains(self, required: Self) -> bool {
        (!required.read || self.read)
            && (!required.write || self.write)
            && (!required.execute || self.execute)
    }
}

/// A guest-physical memory region backed by host memory.
///
/// Fields are private so that the "non-zero size, no address wrap-around"
/// invariant established by [`MemoryRegion::new`] cannot be bypassed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MemoryRegion {
    gpa: GuestAddress,
    size: u64,
    flags: MemoryFlags,
}

impl MemoryRegion {
    /// Creates a region, rejecting zero-sized or overflowing ranges.
    pub fn new(gpa: GuestAddress, size: u64, flags: MemoryFlags) -> Result<Self> {
        if size == 0 {
            return Err(Error::invalid_config("memory region size must be non-zero"));
        }
        if gpa.checked_add(size).is_none() {
            return Err(Error::invalid_config(format!(
                "memory region at {gpa} with size {size:#x} overflows the guest address space"
            )));
        }
        Ok(Self { gpa, size, flags })
    }

    /// First guest-physical address.
    pub const fn gpa(&self) -> GuestAddress {
        self.gpa
    }

    /// Size of the region in bytes.
    pub const fn size(&self) -> u64 {
        self.size
    }

    /// Guest access permissions.
    pub const fn flags(&self) -> MemoryFlags {
        self.flags
    }

    /// Exclusive end address of the region.
    pub fn end(&self) -> GuestAddress {
        // `new` rejects overflowing ranges, so this cannot fail for values
        // created through the public constructor.
        self.gpa
            .checked_add(self.size)
            .unwrap_or(GuestAddress::new(u64::MAX))
    }

    /// Returns `true` if `[gpa, gpa + size)` overlaps this region.
    pub fn overlaps(&self, gpa: GuestAddress, size: u64) -> bool {
        let Some(end) = gpa.checked_add(size) else {
            return true;
        };
        gpa.raw() < self.end().raw() && self.gpa.raw() < end.raw()
    }

    /// Returns `true` if the whole range is inside this region.
    pub fn contains_range(&self, gpa: GuestAddress, size: u64) -> bool {
        let Some(end) = gpa.checked_add(size) else {
            return false;
        };
        gpa.raw() >= self.gpa.raw() && end.raw() <= self.end().raw()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn region_rejects_empty_and_overflowing_ranges() {
        assert!(MemoryRegion::new(GuestAddress::new(0), 0, MemoryFlags::READ).is_err());
        assert!(MemoryRegion::new(GuestAddress::new(u64::MAX), 2, MemoryFlags::READ).is_err());
        assert!(MemoryRegion::new(GuestAddress::new(0x1000), 0x1000, MemoryFlags::READ).is_ok());
    }

    #[test]
    fn overlap_and_containment_are_exclusive_at_the_boundary() {
        let region =
            MemoryRegion::new(GuestAddress::new(0x1000), 0x1000, MemoryFlags::READ_WRITE).unwrap();
        assert_eq!(region.end(), GuestAddress::new(0x2000));

        assert!(region.contains_range(GuestAddress::new(0x1000), 0x1000));
        assert!(!region.contains_range(GuestAddress::new(0x1800), 0x1000));

        assert!(region.overlaps(GuestAddress::new(0x0800), 0x1000));
        assert!(!region.overlaps(GuestAddress::new(0x0000), 0x1000));
        assert!(!region.overlaps(GuestAddress::new(0x2000), 0x1000));
    }

    #[test]
    fn flags_containment() {
        assert!(MemoryFlags::READ_WRITE_EXECUTE.contains(MemoryFlags::READ_WRITE));
        assert!(!MemoryFlags::READ.contains(MemoryFlags::READ_WRITE));
        assert!(MemoryFlags::READ.contains(MemoryFlags::READ));
    }
}
