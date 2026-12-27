//! Page-aligned host memory backing guest RAM.

use core::{ffi::c_void, ptr::NonNull};

use remu_core::{error::Error, Result};
use windows::Win32::System::Memory::{
    VirtualAlloc, VirtualFree, MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE,
    VIRTUAL_ALLOCATION_TYPE,
};

use crate::error::last_win32_error;

/// A page-aligned host allocation owned exclusively by this value.
///
/// Memory is obtained from `VirtualAlloc` (committed and zero-initialized) so it
/// can later be replaced with large pages or mapped files without changing the
/// `VirtualMachine` API.
pub(crate) struct HostAllocation {
    pointer: NonNull<u8>,
    size: usize,
}

impl HostAllocation {
    /// Allocates `size` bytes of read/write memory.
    pub(crate) fn new(size: usize) -> Result<Self> {
        if size == 0 {
            return Err(Error::invalid_config(
                "host allocation size must be non-zero",
            ));
        }
        // SAFETY: VirtualAlloc has no pointer preconditions. A null requested
        // address lets the OS choose a page-aligned region which is then owned
        // exclusively by this value.
        let pointer = unsafe {
            VirtualAlloc(
                None,
                size,
                VIRTUAL_ALLOCATION_TYPE(MEM_COMMIT.0 | MEM_RESERVE.0),
                PAGE_READWRITE,
            )
        };
        let pointer = NonNull::new(pointer.cast::<u8>()).ok_or_else(|| {
            // SAFETY: VirtualAlloc just failed, so the last-error value belongs
            // to that call.
            unsafe { last_win32_error("VirtualAlloc") }
        })?;
        Ok(Self { pointer, size })
    }

    /// Pointer to the first byte of the allocation.
    pub(crate) fn as_ptr(&self) -> *mut u8 {
        self.pointer.as_ptr()
    }

    /// Size of the allocation in bytes.
    pub(crate) fn size(&self) -> usize {
        self.size
    }
}

impl Drop for HostAllocation {
    fn drop(&mut self) {
        // SAFETY: the pointer came from VirtualAlloc with MEM_RESERVE and is
        // released exactly once with MEM_RELEASE (which requires dwSize == 0).
        let _ = unsafe { VirtualFree(self.pointer.as_ptr().cast::<c_void>(), 0, MEM_RELEASE) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allocation_is_zeroed_page_aligned_and_writable() {
        let allocation = HostAllocation::new(0x3000).unwrap();
        assert_eq!(allocation.size(), 0x3000);
        assert_eq!(allocation.as_ptr() as usize % 0x1000, 0);
        // SAFETY: the allocation is valid for `size` bytes and owned here.
        unsafe {
            assert!((0..0x3000).all(|offset| *allocation.as_ptr().add(offset) == 0));
            allocation.as_ptr().write(0xAB);
            assert_eq!(allocation.as_ptr().read(), 0xAB);
        }
    }

    #[test]
    fn zero_sized_allocation_is_rejected() {
        assert!(HostAllocation::new(0).is_err());
    }
}
