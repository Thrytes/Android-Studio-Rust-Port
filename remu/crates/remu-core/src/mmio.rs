//! Memory-mapped device interfaces shared by the machine and device crates.

use crate::{address::GuestAddress, error::Result, exit::AccessSize, hypervisor::VirtualMachine};

/// Guest physical memory access from device models.
pub trait GuestMemoryIo {
    /// Copies guest memory into `buffer`.
    fn read_guest(&self, gpa: GuestAddress, buffer: &mut [u8]) -> Result<()>;
    /// Copies `buffer` into guest memory.
    fn write_guest(&self, gpa: GuestAddress, buffer: &[u8]) -> Result<()>;
    /// Acquires an optional durable DMA pin covering `[gpa, gpa + len)`.
    /// Returns `Ok(None)` when the backing does not support reclamation.
    fn pin_guest(&self, _gpa: GuestAddress, _len: usize) -> Result<Option<crate::dma::DmaPin>> {
        Ok(None)
    }
}

impl<T: VirtualMachine + ?Sized> GuestMemoryIo for T {
    fn read_guest(&self, gpa: GuestAddress, buffer: &mut [u8]) -> Result<()> {
        VirtualMachine::read_memory(self, gpa, buffer)
    }

    fn write_guest(&self, gpa: GuestAddress, buffer: &[u8]) -> Result<()> {
        VirtualMachine::write_memory(self, gpa, buffer)
    }
}

/// A device exposed in the guest physical address space.
///
/// The machine owns the address window and dispatches accesses by offset; the
/// device never sees a raw guest pointer.
pub trait MmioDevice {
    /// Handles a guest read of `size` bytes at `offset` inside the window.
    fn read(&mut self, offset: u64, size: AccessSize, memory: &dyn GuestMemoryIo) -> Result<u64>;

    /// Handles a guest write of `size` bytes at `offset` inside the window.
    fn write(
        &mut self,
        offset: u64,
        size: AccessSize,
        value: u64,
        memory: &dyn GuestMemoryIo,
    ) -> Result<()>;

    /// Service host-originated data on the VM thread.
    fn host_notify(&mut self, _memory: &dyn GuestMemoryIo) -> Result<()> {
        Ok(())
    }

    /// Current state of the device's interrupt line, as `(line, asserted)`.
    ///
    /// `line` is a global system interrupt (GSI) number on x86 platforms.
    /// Devices without an interrupt line keep the default.
    fn irq(&self) -> Option<(u32, bool)> {
        None
    }

    /// Human-readable device state for boot diagnostics.
    ///
    /// Called only when the machine reports a failure, so implementations may
    /// format freely; the default reports nothing.
    fn diagnostics(&self) -> Option<String> {
        None
    }
}

/// An MMIO window registered by the machine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MmioWindow {
    /// First guest-physical address.
    pub base: GuestAddress,
    /// Window size in bytes.
    pub size: u64,
}

impl MmioWindow {
    /// Returns `true` if `gpa` falls inside the window.
    pub fn contains(&self, gpa: GuestAddress) -> bool {
        gpa.raw() >= self.base.raw() && gpa.raw() < self.base.raw().saturating_add(self.size)
    }

    /// Offset of `gpa` inside the window, if it is contained.
    pub fn offset(&self, gpa: GuestAddress) -> Option<u64> {
        self.contains(gpa).then(|| gpa.raw() - self.base.raw())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_containment_is_half_open() {
        let window = MmioWindow {
            base: GuestAddress::new(0x1000),
            size: 0x100,
        };
        assert!(window.contains(GuestAddress::new(0x1000)));
        assert_eq!(window.offset(GuestAddress::new(0x1040)), Some(0x40));
        assert!(!window.contains(GuestAddress::new(0x1100)));
        assert_eq!(window.offset(GuestAddress::new(0x0FFF)), None);
    }
}
