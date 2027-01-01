//! The hypervisor abstraction implemented by platform backends.
//!
//! `remu-core` defines the contract; `remu-whpx` implements it for the Windows
//! Hypervisor Platform. Future backends (`remu-kvm`, `remu-hvf`) implement the same
//! traits without changing the engine.
//!
//! ```text
//!            +-----------------------------+
//! front-end  | CLI / IDE / IPC (remu-cli)  |
//!            +--------------+--------------+
//!                           | uses
//!            +--------------v--------------+
//! engine     | remu-core                   |
//!            |   Hypervisor / Vm / VCpu    |
//!            +--------------+--------------+
//!                           | implemented by
//!            +--------------v--------------+
//! backend    | remu-whpx (WinHvPlatform)   |
//!            +-----------------------------+
//! ```

use crate::{
    address::{GuestAddress, MemoryRegion},
    error::Result,
    exit::{AccessSize, ExitReason},
    register::{RegisterAssignment, RegisterName, RegisterValue},
};

/// Coarse capability report for a hypervisor backend.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HypervisorInfo {
    /// Stable backend identifier, for example `whpx`.
    pub backend: &'static str,
    /// Whether the backend can create a VM on this host right now.
    pub available: bool,
    /// Human-readable status, including remediation hints when unavailable.
    pub details: String,
}

impl HypervisorInfo {
    /// Creates an "available" report.
    pub fn available(backend: &'static str, details: impl Into<String>) -> Self {
        Self {
            backend,
            available: true,
            details: details.into(),
        }
    }

    /// Creates an "unavailable" report.
    pub fn unavailable(backend: &'static str, details: impl Into<String>) -> Self {
        Self {
            backend,
            available: false,
            details: details.into(),
        }
    }
}

/// Configuration for a new virtual machine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VmConfig {
    /// Number of virtual processors the VM should support.
    pub processor_count: u32,
    /// Whether the hypervisor should emulate the guest's local APIC.
    ///
    /// Needed by guests that use the local APIC timer (for example a Linux
    /// kernel). When emulated, a guest `hlt` may block inside the hypervisor
    /// until an interrupt arrives, so a run cancellation mechanism
    /// ([`RunHandle`]) is recommended.
    pub local_apic: bool,
}

impl Default for VmConfig {
    fn default() -> Self {
        Self {
            processor_count: 1,
            local_apic: false,
        }
    }
}

impl VmConfig {
    /// Creates the default configuration (one virtual processor, no APIC
    /// emulation).
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the number of virtual processors.
    pub fn with_processor_count(mut self, processor_count: u32) -> Self {
        self.processor_count = processor_count;
        self
    }

    /// Validate the currently supported partition sizes before native setup.
    /// Multi-processor partitions are for backend diagnostics only.
    pub fn validate_processor_count(&self) -> crate::error::Result<u32> {
        match self.processor_count {
            n @ (1 | 2 | 4) => Ok(n),
            n => Err(crate::error::Error::invalid_config(format!(
                "unsupported processor_count {n}, expected 1, 2 or 4"
            ))),
        }
    }

    /// Enables or disables local APIC emulation.
    pub fn with_local_apic(mut self, local_apic: bool) -> Self {
        self.local_apic = local_apic;
        self
    }
}

/// An interrupt queued for delivery to a virtual CPU.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InterruptRequest {
    /// Interrupt vector (0-255).
    pub vector: u8,
    /// Destination APIC ID; 0 targets the boot processor.
    pub destination: u32,
    /// Whether the interrupt is level-triggered instead of edge-triggered.
    pub level_triggered: bool,
    /// Use xAPIC logical addressing instead of a physical ID.
    pub logical: bool,
    /// Ask the LAPIC fabric to choose the lowest priority target.
    pub lowest_priority: bool,
}

impl InterruptRequest {
    /// Creates an edge-triggered fixed interrupt for the boot processor.
    pub const fn fixed(vector: u8) -> Self {
        Self {
            vector,
            destination: 0,
            level_triggered: false,
            logical: false,
            lowest_priority: false,
        }
    }
}

/// Dispatches guest MMIO accesses that a backend decoded from a VM exit.
///
/// The machine implements this over its MMIO device registry; hypervisor
/// backends call it from their instruction emulator.
pub trait MmioDispatcher {
    /// Handles a guest read of `size` bytes at `gpa`.
    fn mmio_read(
        &mut self,
        gpa: GuestAddress,
        size: AccessSize,
        memory: &dyn crate::mmio::GuestMemoryIo,
    ) -> Result<u64>;
    /// Handles a guest write of `size` bytes at `gpa`.
    fn mmio_write(
        &mut self,
        gpa: GuestAddress,
        size: AccessSize,
        value: u64,
        memory: &dyn crate::mmio::GuestMemoryIo,
    ) -> Result<()>;
}

/// A handle that can interrupt a blocking [`VirtualCpu::run`] from another thread.
///
/// This is how the machine runtime wakes a running guest for timer delivery or
/// a boot timeout. Backends implement it with their platform primitive (WHPX
/// `WHvCancelRunVirtualProcessor`, KVM signal/eventfd, HVF vCPU kick).
pub trait RunHandle: Send {
    /// Requests that a pending `run` return as soon as possible.
    fn cancel(&self) -> Result<()>;
}

/// A hypervisor backend that can create virtual machines.
pub trait Hypervisor {
    /// Stable backend name, for example `whpx`.
    fn name(&self) -> &'static str;

    /// Reports whether this backend can be used on the current host.
    ///
    /// Unavailability is a normal result, not an error.
    fn probe(&self) -> HypervisorInfo;

    /// Creates a new virtual machine.
    fn create_vm(&self, config: &VmConfig) -> Result<Box<dyn VirtualMachine>>;
}

/// An isolated virtual machine (a WHPX partition, a KVM VM, ...).
///
/// Memory regions are owned by the VM. Calling [`VirtualMachine::shutdown`] (or
/// dropping the VM) releases every mapping and the underlying partition.
pub trait VirtualMachine {
    /// Configured virtual processor count for firmware and boot.
    fn processor_count(&self) -> u32 {
        1
    }

    /// A boot runner presenting one exit at a time. A multi-VP backend
    /// must quiesce *all* runners before returning to the device loop.
    fn create_boot_cpu(&mut self) -> Result<Box<dyn VirtualCpu>> {
        if self.processor_count() != 1 {
            return Err(crate::Error::invalid_config(
                "backend lacks SMP boot support",
            ));
        }
        self.create_vcpu(0)
    }

    /// Allocates host memory and maps it into the guest physical address space.
    ///
    /// The range must be page aligned and must not overlap an existing region.
    fn map_memory(&mut self, region: MemoryRegion) -> Result<()>;

    /// Unmaps a region previously created with [`VirtualMachine::map_memory`].
    ///
    /// The `(gpa, size)` pair must match an existing region exactly.
    fn unmap_memory(&mut self, gpa: GuestAddress, size: u64) -> Result<()>;

    /// Copies guest memory into `buffer`.
    fn read_memory(&self, gpa: GuestAddress, buffer: &mut [u8]) -> Result<()>;

    /// Copies `buffer` into guest memory.
    fn write_memory(&self, gpa: GuestAddress, buffer: &[u8]) -> Result<()>;

    /// Returns a snapshot of the currently mapped regions.
    fn memory_regions(&self) -> Vec<MemoryRegion>;

    /// Creates the virtual CPU with the given index.
    fn create_vcpu(&mut self, index: u32) -> Result<Box<dyn VirtualCpu>>;

    /// Releases every mapping and the VM itself.
    ///
    /// Fails with [`crate::Error::ResourceBusy`] if virtual CPU handles are still
    /// alive. Calling it more than once is harmless.
    fn shutdown(&mut self) -> Result<()>;

    /// Explicitly enables guarded page-level reclamation on a mapped RAM region.
    fn enable_reclaimable_ram(&mut self, _gpa: GuestAddress, _size: u64) -> Result<()> {
        Err(crate::Error::invalid_config(
            "backend does not support reclaimable RAM",
        ))
    }

    /// Reclaims `[gpa, gpa + len)` pages with DMA-pin and vCPU exclusion.
    fn reclaim_pages(
        &mut self,
        _gpa: GuestAddress,
        _len: u64,
        _dma: &crate::DmaRegistry,
    ) -> Result<()> {
        Err(crate::Error::invalid_config(
            "backend does not support page reclamation",
        ))
    }

    /// Restores `[gpa, gpa + len)` pages with zeroed backing and original permissions.
    fn restore_pages(
        &mut self,
        _gpa: GuestAddress,
        _len: u64,
        _dma: &crate::DmaRegistry,
    ) -> Result<()> {
        Err(crate::Error::invalid_config(
            "backend does not support page restoration",
        ))
    }
}

/// A single virtual CPU.
///
/// Handles are independent of the VM object that created them: a backend keeps
/// the underlying platform resources alive for as long as any handle exists.
pub trait VirtualCpu {
    /// Processor index inside the VM.
    fn index(&self) -> u32;

    /// Writes a batch of registers.
    ///
    /// Backends apply the whole batch through a single platform call where
    /// possible, so a partially updated state is never observed.
    fn set_registers(&mut self, assignments: &[RegisterAssignment]) -> Result<()>;

    /// Reads a batch of registers, in the same order as `names`.
    fn get_registers(&mut self, names: &[RegisterName]) -> Result<Vec<RegisterValue>>;

    /// Runs the virtual CPU until it exits back to the host.
    fn run(&mut self) -> Result<ExitReason>;

    /// Queues an interrupt for delivery to this virtual CPU.
    ///
    /// The backend may hold the interrupt until the guest can take it; the
    /// caller is responsible for not injecting into a guest that cannot
    /// receive interrupts (for example while `IF` is clear).
    fn request_interrupt(&mut self, request: InterruptRequest) -> Result<()>;

    /// Native canceled completions from SMP workers, excluding inline execution.
    fn worker_cancellations(&self) -> u64 {
        0
    }

    /// Optional aggregated SMP cancellation/quiescence summary (empty on 1 VP).
    fn smp_stats(&self) -> String {
        String::new()
    }

    /// Runs SMP workers without automatically quiescing peers on return.
    ///
    /// Returns `Ok(None)` on backends or states (1 VP, pre-SIPI BSP-only) that
    /// should use the normal [`Self::run`] path. Callers MUST invoke
    /// [`Self::quiesce`] before any global operation (`VmMemory`, `host_notify`,
    /// LAPIC snapshots, mapping changes, reset, or shutdown).
    fn run_selective(&mut self) -> Result<Option<ExitReason>> {
        Ok(None)
    }

    /// Stops all peer SMP workers outside guest execution. No-op on 1 VP.
    fn quiesce(&mut self) {}

    /// Fallible, deadline-bounded SMP quiescence barrier.
    ///
    /// Fails closed if any worker disconnects or fails to return before the
    /// deadline so callers never proceed with GPA unmapping or teardown while
    /// a vCPU may still execute.
    fn try_quiesce(&mut self) -> Result<()> {
        self.quiesce();
        Ok(())
    }

    /// Sample a parked LAPIC. A failed read must never look like an idle vector.
    fn is_vector_busy(&mut self, _apic_id: u32, _vector: u8) -> Result<bool> {
        Err(crate::error::Error::invalid_config(
            "LAPIC snapshot unavailable",
        ))
    }

    /// Emulates the instruction that caused the last memory-access exit,
    /// dispatching the guest memory operation through `dispatcher`.
    ///
    /// `memory` is the guest physical memory view used by devices that need
    /// to touch guest RAM (for example virtio queue processing).
    ///
    /// Returns `true` when the instruction was emulated and the vCPU can
    /// resume. Backends that cannot emulate instructions return an error.
    fn emulate_mmio(
        &mut self,
        dispatcher: &mut dyn MmioDispatcher,
        memory: &dyn crate::mmio::GuestMemoryIo,
    ) -> Result<bool>;

    /// Returns a handle that can cancel a blocking [`VirtualCpu::run`] from
    /// another thread, if the backend supports it.
    fn run_handle(&self) -> Option<Box<dyn RunHandle>>;
}
