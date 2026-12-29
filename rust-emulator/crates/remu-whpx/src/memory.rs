//! Page-aligned host memory backing guest RAM.

use core::{ffi::c_void, ptr::NonNull};

use remu_core::{error::Error, Result};
use windows::Win32::System::Memory::{
    VirtualAlloc, VirtualFree, MEM_COMMIT, MEM_DECOMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE,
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
    // None for all ordinary VM RAM. Only the isolated lab can install a gate.
    gate: Option<Box<PageGate>>,
}

pub(crate) struct PageGate(std::sync::RwLock<Box<[bool]>>);

impl PageGate {
    pub(crate) fn pin(
        &self,
        offset: usize,
        len: usize,
    ) -> Result<std::sync::RwLockReadGuard<'_, Box<[bool]>>> {
        let end = offset
            .checked_add(len)
            .ok_or_else(|| Error::invalid_config("RAM span overflow"))?;
        let pages = self
            .0
            .try_read()
            .map_err(|_| Error::invalid_config("RAM transition or poisoned gate"))?;
        if len == 0
            || !pages
                .get(offset / 4096..end.div_ceil(4096))
                .is_some_and(|r| r.iter().all(|p| *p))
        {
            return Err(Error::invalid_config("unbacked RAM span"));
        }
        Ok(pages)
    }

    pub(crate) fn transition(&self) -> Result<std::sync::RwLockWriteGuard<'_, Box<[bool]>>> {
        self.0
            .try_write()
            .map_err(|_| Error::invalid_config("RAM pinned or poisoned"))
    }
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
        Ok(Self {
            pointer,
            size,
            gate: None,
        })
    }

    pub(crate) fn enable_gate(&mut self) -> &PageGate {
        self.gate.get_or_insert_with(|| {
            Box::new(PageGate(std::sync::RwLock::new(
                vec![true; self.size / 4096].into_boxed_slice(),
            )))
        })
    }

    #[cfg(test)]
    pub(crate) fn gate(&self) -> &PageGate {
        self.gate.as_deref().expect("guarded test allocation")
    }

    pub(crate) fn maybe_gate(&self) -> Option<&PageGate> {
        self.gate.as_deref()
    }

    /// Decommits a page-aligned interior range while preserving the VA reservation.
    ///
    /// Callers MUST hold exclusive vCPU execution and the `PageGate` write lock
    /// and MUST have already unmapped the range from WHPX.
    pub(crate) fn decommit_range(&self, offset: usize, len: usize) -> Result<()> {
        if len == 0 || !offset.is_multiple_of(4096) || !len.is_multiple_of(4096) {
            return Err(Error::invalid_config(
                "decommit range must be non-empty and page-aligned",
            ));
        }
        let end = offset
            .checked_add(len)
            .ok_or_else(|| Error::invalid_config("decommit range overflow"))?;
        if end > self.size {
            return Err(Error::invalid_config("decommit exceeds allocation"));
        }
        // SAFETY: `offset..offset+len` is page-aligned and inside this reserved
        // allocation, and callers hold exclusive execution + PageGate write lock
        // with the GPA range already unmapped.
        unsafe {
            VirtualFree(
                self.pointer.as_ptr().add(offset).cast::<c_void>(),
                len,
                MEM_DECOMMIT,
            )
        }
        .map_err(|_| unsafe { last_win32_error("VirtualFree(MEM_DECOMMIT)") })
    }

    /// Recommits a previously decommitted page-aligned range at its exact address
    /// and explicitly zeroes every byte before returning.
    pub(crate) fn recommit_zeroed_range(&self, offset: usize, len: usize) -> Result<()> {
        if len == 0 || !offset.is_multiple_of(4096) || !len.is_multiple_of(4096) {
            return Err(Error::invalid_config(
                "recommit range must be non-empty and page-aligned",
            ));
        }
        let end = offset
            .checked_add(len)
            .ok_or_else(|| Error::invalid_config("recommit range overflow"))?;
        if end > self.size {
            return Err(Error::invalid_config("recommit exceeds allocation"));
        }
        // SAFETY: `target` lies inside our reserved VirtualAlloc region.
        let target = unsafe { self.pointer.as_ptr().add(offset) };
        let got = unsafe {
            VirtualAlloc(
                Some(target.cast::<c_void>()),
                len,
                MEM_COMMIT,
                PAGE_READWRITE,
            )
        };
        if got.is_null() {
            return Err(unsafe { last_win32_error("VirtualAlloc(MEM_COMMIT)") });
        }
        if got.cast::<u8>() != target {
            return Err(Error::InvalidState(
                "VirtualAlloc(MEM_COMMIT) returned unexpected address".to_owned(),
            ));
        }
        // Explicitly zero every byte before the caller maps the range back into the guest.
        unsafe {
            core::ptr::write_bytes(target, 0, len);
        }
        Ok(())
    }

    #[inline]
    fn lease(
        &self,
        offset: usize,
        len: usize,
    ) -> Result<Option<std::sync::RwLockReadGuard<'_, Box<[bool]>>>> {
        if offset.checked_add(len).is_none_or(|end| end > self.size()) {
            return Err(Error::invalid_config("access exceeds RAM reservation"));
        }
        self.gate
            .as_ref()
            .map(|gate| gate.pin(offset, len))
            .transpose()
    }

    #[inline]
    pub(crate) fn read(&self, offset: usize, out: &mut [u8]) -> Result<()> {
        let _lease = self.lease(offset, out.len())?;
        // SAFETY: the full range stays backed through the copy. Callers
        // supply independent buffers. No guest slice or pointer escapes.
        unsafe {
            core::ptr::copy_nonoverlapping(self.as_ptr().add(offset), out.as_mut_ptr(), out.len());
        }
        Ok(())
    }

    #[inline]
    pub(crate) fn write(&self, offset: usize, data: &[u8]) -> Result<()> {
        let _lease = self.lease(offset, data.len())?;
        // SAFETY: same lifetime as read. HostAllocation is !Sync and host
        // copies are serialized by its owner. The lease protects backing,
        // not the contents of guest memory against concurrent guest writes.
        unsafe {
            core::ptr::copy_nonoverlapping(data.as_ptr(), self.as_ptr().add(offset), data.len());
        }
        Ok(())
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

    #[test]
    fn concurrent_transition_closes_admission_and_checks_whole_span() {
        let mut ram = HostAllocation::new(12288).unwrap();
        ram.enable_gate();
        let gate = ram.gate();
        ram.write(4095, &[0xaa, 0xbb]).unwrap();
        std::thread::scope(|scope| {
            let (send, started) = std::sync::mpsc::channel();
            let (finish, receive) = std::sync::mpsc::channel();
            scope.spawn(move || {
                let mut pages = gate.transition().unwrap();
                send.send(()).unwrap();
                receive
                    .recv_timeout(std::time::Duration::from_secs(5))
                    .unwrap();
                pages[1] = false;
            });
            started.recv().unwrap();
            assert!(ram.read(0, &mut [0]).is_err());
            assert!(ram.write(4095, &[1, 2]).is_err());
            finish.send(()).unwrap();
        });
        assert!(gate.pin(usize::MAX, 2).is_err());
        assert!(gate.pin(12288, 1).is_err());
        let mut out = [0x11; 2];
        assert!(ram.read(4095, &mut out).is_err());
        assert_eq!(out, [0x11; 2]);
        assert!(ram.write(4095, &[1, 2]).is_err());
        let pin = gate.pin(8192, 4096).unwrap();
        assert!(gate.transition().is_err());
        drop(pin);
        gate.transition().unwrap()[1] = true;
        ram.read(4095, &mut out).unwrap();
        assert_eq!(out, [0xaa, 0xbb]);
    }

    #[test]
    fn copy_gate_cost_sample() {
        use std::{hint::black_box, time::Instant};
        let mut ram = HostAllocation::new(4096).unwrap();
        let mut buf = [0; 64];
        for guarded in [false, true] {
            if guarded {
                ram.enable_gate();
            }
            let start = Instant::now();
            for _ in 0..100_000 {
                black_box(&ram).read(0, black_box(&mut buf)).unwrap();
                black_box(&buf);
            }
            eprintln!(
                "guarded={guarded} 64-byte read ns/op={:.1}",
                start.elapsed().as_nanos() as f64 / 100_000.0
            );
        }
    }
}
