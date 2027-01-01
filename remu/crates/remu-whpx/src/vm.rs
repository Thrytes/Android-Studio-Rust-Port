//! WHPX partition, guest memory and virtual CPU implementation.
//!
//! Ownership model:
//!
//! - [`WhpxVm`] owns the guest-memory mappings and one reference to the
//!   partition.
//! - Every [`WhpxVcpu`] holds another reference to the same partition, so a
//!   vCPU handle can safely outlive the VM object; the partition is deleted only
//!   when the last reference is gone.
//! - [`WhpxVm::shutdown`] refuses to run while vCPU handles exist,
//!   which keeps the explicit cleanup path deterministic.

#[cfg(feature = "gpu-lab")]
pub mod gpu;
mod smp;
mod workers;
pub use workers::VpWorker;

use core::{
    ffi::c_void,
    mem::size_of,
    ptr,
    sync::atomic::{AtomicBool, AtomicUsize, Ordering},
};
use std::sync::Arc;

use remu_core::{
    address::{GuestAddress, MemoryFlags, MemoryRegion},
    error::{Error, Result},
    exit::{AccessSize, ExitReason},
    hypervisor::{
        InterruptRequest, MmioDispatcher, RunHandle, VirtualCpu, VirtualMachine, VmConfig,
    },
    mmio::GuestMemoryIo,
    register::{RegisterAssignment, RegisterName, RegisterValue},
};
use windows::{
    core::HRESULT,
    Win32::{
        Foundation::{E_FAIL, E_INVALIDARG, E_NOTIMPL},
        System::Hypervisor::*,
    },
};

use crate::{
    convert,
    error::{hypervisor_call, vcpu_call},
    memory::HostAllocation,
};

/// Guest-memory granule accepted by WHPX on x86-64.
const GPA_PAGE_SIZE: u64 = 0x1000;

/// The WHPX partition handle plus its deletion state.
///
/// Shared through an [`Arc`] between the VM and all of its vCPU handles.
struct WhpxPartition {
    handle: WHV_PARTITION_HANDLE,
    deleted: AtomicBool,
    // Shared run permits, exclusive mapping changes. Acquired before slots.
    execution: std::sync::RwLock<()>,
    local_apic: bool,
    // Even = vacant, odd = occupied. Serializes creation/deletion with
    // cancellation only, never with execution or register access.
    generations: std::sync::Mutex<[u64; 4]>,
    // Exact count of live `LiveWhpxAperture` handles cloning this partition.
    aperture_handles: AtomicUsize,
}

impl WhpxPartition {
    fn create(local_apic: bool) -> Result<Arc<Self>> {
        // SAFETY: WHvCreatePartition has no pointer preconditions; on success it
        // returns a new partition handle owned by the caller.
        let handle = unsafe { WHvCreatePartition() }
            .map_err(|error| hypervisor_call("WHvCreatePartition", error))?;

        // Optionally ask the hypervisor to emulate the local APIC. The xAPIC
        // timer is what lets a guest receive timer interrupts without host
        // injection; guests that do not need it (and expect `hlt` to exit) run
        // with APIC emulation disabled.
        if local_apic {
            let apic_mode = WHvX64LocalApicEmulationModeXApic;
            // SAFETY: `apic_mode` is a valid property buffer for
            // LocalApicEmulationMode and the partition handle is valid.
            let _ = unsafe {
                WHvSetPartitionProperty(
                    handle,
                    WHvPartitionPropertyCodeLocalApicEmulationMode,
                    (&apic_mode as *const WHV_X64_LOCAL_APIC_EMULATION_MODE).cast::<c_void>(),
                    size_of::<WHV_X64_LOCAL_APIC_EMULATION_MODE>() as u32,
                )
            };
        }

        Ok(Arc::new(Self {
            handle,
            deleted: AtomicBool::new(false),
            execution: Default::default(),
            local_apic,
            generations: std::sync::Mutex::default(),
            aperture_handles: AtomicUsize::new(0),
        }))
    }

    fn handle(&self) -> WHV_PARTITION_HANDLE {
        self.handle
    }

    /// Cancels all currently occupied VP indices (used when an exclusive
    /// mapping barrier contends with running workers).
    fn cancel_occupied_vcpus(&self) {
        let slots = *self.generations.lock().unwrap_or_else(|e| e.into_inner());
        for (i, generation) in slots.iter().enumerate() {
            if generation & 1 == 1 {
                // SAFETY: `self.handle` is valid and `i` is an occupied VP slot.
                let _ = unsafe { WHvCancelRunVirtualProcessor(self.handle, i as u32, 0) };
            }
        }
    }

    /// Acquires exclusive access outside all `WHvRunVirtualProcessor` calls,
    /// cancelling any running workers if the lock is contended.
    fn acquire_exclusive_execution(&self) -> std::sync::RwLockWriteGuard<'_, ()> {
        loop {
            if let Ok(guard) = self.execution.try_write() {
                return guard;
            }
            self.cancel_occupied_vcpus();
            std::thread::yield_now();
        }
    }

    /// Deletes the partition exactly once.
    fn delete(&self) -> Result<()> {
        if self
            .deleted
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return Ok(());
        }
        // SAFETY: the compare-exchange above guarantees that only one caller
        // performs this call, and every user of the handle holds an Arc that
        // keeps the partition alive until after the call returns.
        match unsafe { WHvDeletePartition(self.handle) } {
            Ok(()) => Ok(()),
            Err(error) => {
                // Let Drop (or a later shutdown) retry.
                self.deleted.store(false, Ordering::SeqCst);
                Err(hypervisor_call("WHvDeletePartition", error))
            }
        }
    }
}

impl Drop for WhpxPartition {
    fn drop(&mut self) {
        // Last reference is gone: release the partition. Errors cannot be
        // reported from Drop; callers that need them use `WhpxVm::shutdown`.
        let _ = self.delete();
    }
}

/// One guest-memory mapping: the engine-visible region and its host allocation.
struct WhpxMapping {
    region: MemoryRegion,
    allocation: HostAllocation,
}

/// A WHPX-backed virtual machine (one partition).
pub struct WhpxVm {
    partition: Option<Arc<WhpxPartition>>,
    mappings: Vec<WhpxMapping>,
    count: u32,
    aperture_issued: std::cell::Cell<bool>,
    closed: bool,
}

impl WhpxVm {
    /// Creates a concrete [`WhpxVm`] directly so callers can retain a
    /// [`LiveWhpxAperture`] handle before boxing as `dyn VirtualMachine`.
    pub fn create_live(config: &VmConfig) -> Result<Self> {
        Self::new(config)
    }

    pub(crate) fn new(config: &VmConfig) -> Result<Self> {
        let count = config.validate_processor_count()?;
        let partition = WhpxPartition::create(config.local_apic)?;
        // SAFETY: `count` outlives the call and is a valid UINT32 buffer for the
        // ProcessorCount property; the partition handle is valid.
        unsafe {
            WHvSetPartitionProperty(
                partition.handle(),
                WHvPartitionPropertyCodeProcessorCount,
                (&count as *const u32).cast::<c_void>(),
                size_of::<u32>() as u32,
            )
        }
        .map_err(|error| hypervisor_call("WHvSetPartitionProperty(ProcessorCount)", error))?;

        // SAFETY: the partition handle is valid and no virtual processor exists
        // yet. On failure the partition is released by the local Arc.
        unsafe { WHvSetupPartition(partition.handle()) }
            .map_err(|error| hypervisor_call("WHvSetupPartition", error))?;

        Ok(Self {
            partition: Some(partition),
            count,
            aperture_issued: std::cell::Cell::new(false),
            mappings: Vec::new(),
            closed: false,
        })
    }

    fn partition(&self) -> Result<&Arc<WhpxPartition>> {
        self.partition
            .as_ref()
            .ok_or_else(|| Error::InvalidState("virtual machine has been shut down".to_owned()))
    }

    /// Finds the mapping containing `[gpa, gpa + size)` and returns it with the
    /// byte offset inside its allocation.
    fn mapping_for(&self, gpa: GuestAddress, size: u64) -> Result<(&WhpxMapping, usize)> {
        let mapping = self
            .mappings
            .iter()
            .find(|mapping| mapping.region.contains_range(gpa, size))
            .ok_or(Error::UnmappedGuestMemory { gpa, size })?;
        let offset = usize::try_from(gpa.raw() - mapping.region.gpa().raw()).map_err(|_| {
            Error::GuestMemoryAccess {
                gpa,
                size,
                details: "offset does not fit into the host address space".to_owned(),
            }
        })?;
        Ok((mapping, offset))
    }

    /// Explicitly enables guarded page-level reclamation on a mapped guest RAM
    /// region. Ordinary VM launches never call this method.
    pub fn enable_reclaimable_ram(&mut self, gpa: GuestAddress, size: u64) -> Result<()> {
        let partition = self.partition()?.clone();
        let _exclusive = partition.acquire_exclusive_execution();
        let mapping = self
            .mappings
            .iter_mut()
            .find(|m| m.region.gpa() == gpa && m.region.size() == size)
            .ok_or(Error::UnmappedGuestMemory { gpa, size })?;
        mapping.allocation.enable_gate();
        Ok(())
    }

    /// Reclaims `[gpa, gpa + len)` from a reclaimable guest RAM mapping.
    ///
    /// Enforces exclusive execution, DMA-pin exclusion, and host-copy exclusion.
    /// Unmaps the GPA range from WHPX before decommitting backing pages, and
    /// records the span in `dma` for sparse-memory fault classification.
    pub fn reclaim_pages(
        &mut self,
        gpa: GuestAddress,
        len: u64,
        dma: &remu_core::DmaRegistry,
    ) -> Result<()> {
        if len == 0
            || !gpa.raw().is_multiple_of(GPA_PAGE_SIZE)
            || !len.is_multiple_of(GPA_PAGE_SIZE)
        {
            return Err(Error::invalid_config(
                "reclaim range must be non-empty and page-aligned",
            ));
        }
        let partition = self.partition()?.clone();
        let _reclaim = dma.try_begin_reclaim(gpa, len)?;
        let _exclusive = partition.acquire_exclusive_execution();
        let (mapping, offset) = self.mapping_for(gpa, len)?;
        let len_usize = usize::try_from(len)
            .map_err(|_| Error::invalid_config("reclaim length overflows usize"))?;
        let gate = mapping
            .allocation
            .maybe_gate()
            .ok_or_else(|| Error::InvalidState("target mapping is not reclaimable".to_owned()))?;
        let mut pages = gate.transition()?;
        let start_page = offset / GPA_PAGE_SIZE as usize;
        let end_page = start_page + len_usize / GPA_PAGE_SIZE as usize;
        if !pages
            .get(start_page..end_page)
            .is_some_and(|slice| slice.iter().all(|&p| p))
        {
            return Err(Error::InvalidState(
                "reclaim denied: target range contains already-reclaimed pages".to_owned(),
            ));
        }
        for p in &mut pages[start_page..end_page] {
            *p = false;
        }
        // SAFETY: `gpa..gpa+len` is page-aligned inside this mapping, all vCPUs
        // are parked under `_exclusive`, and no host copy can enter under `pages`.
        if let Err(err) = unsafe { WHvUnmapGpaRange(partition.handle(), gpa.raw(), len) } {
            for p in &mut pages[start_page..end_page] {
                *p = true;
            }
            return Err(hypervisor_call("WHvUnmapGpaRange", err));
        }
        if let Err(err) = mapping.allocation.decommit_range(offset, len_usize) {
            // Roll back the WHPX mapping if the committed backing is still intact.
            let remap_flags = map_flags(mapping.region.flags());
            // SAFETY: backing remained committed when decommit failed.
            if unsafe {
                WHvMapGpaRange(
                    partition.handle(),
                    mapping.allocation.as_ptr().add(offset).cast::<c_void>(),
                    gpa.raw(),
                    len,
                    remap_flags,
                )
            }
            .is_ok()
            {
                for p in &mut pages[start_page..end_page] {
                    *p = true;
                }
            }
            return Err(err);
        }
        dma.record_reclaimed(gpa, len)?;
        Ok(())
    }

    /// Restores previously reclaimed `[gpa, gpa + len)` pages with zeroed
    /// demand-committed backing and original mapping permissions before
    /// returning ownership to the guest.
    pub fn restore_pages(
        &mut self,
        gpa: GuestAddress,
        len: u64,
        dma: &remu_core::DmaRegistry,
    ) -> Result<()> {
        if len == 0
            || !gpa.raw().is_multiple_of(GPA_PAGE_SIZE)
            || !len.is_multiple_of(GPA_PAGE_SIZE)
        {
            return Err(Error::invalid_config(
                "restore range must be non-empty and page-aligned",
            ));
        }
        let partition = self.partition()?.clone();
        let _reclaim = dma.try_begin_reclaim(gpa, len)?;
        let _exclusive = partition.acquire_exclusive_execution();
        let (mapping, offset) = self.mapping_for(gpa, len)?;
        let len_usize = usize::try_from(len)
            .map_err(|_| Error::invalid_config("restore length overflows usize"))?;
        let gate = mapping
            .allocation
            .maybe_gate()
            .ok_or_else(|| Error::InvalidState("target mapping is not reclaimable".to_owned()))?;
        let mut pages = gate.transition()?;
        let start_page = offset / GPA_PAGE_SIZE as usize;
        let end_page = start_page + len_usize / GPA_PAGE_SIZE as usize;
        if !pages
            .get(start_page..end_page)
            .is_some_and(|slice| slice.iter().all(|&p| !p))
        {
            return Err(Error::InvalidState(
                "restore denied: target range contains already-backed pages".to_owned(),
            ));
        }
        mapping
            .allocation
            .recommit_zeroed_range(offset, len_usize)?;
        let flags = map_flags(mapping.region.flags());
        // SAFETY: `offset..offset+len_usize` was just recommitted at its exact
        // address and zeroed; all vCPUs are parked under `_exclusive`.
        if let Err(err) = unsafe {
            WHvMapGpaRange(
                partition.handle(),
                mapping.allocation.as_ptr().add(offset).cast::<c_void>(),
                gpa.raw(),
                len,
                flags,
            )
        } {
            let _ = mapping.allocation.decommit_range(offset, len_usize);
            return Err(hypervisor_call("WHvMapGpaRange", err));
        }
        for p in &mut pages[start_page..end_page] {
            *p = true;
        }
        dma.remove_reclaimed(gpa, len)?;
        Ok(())
    }
}

impl VirtualMachine for WhpxVm {
    fn processor_count(&self) -> u32 {
        self.count
    }
    fn enable_reclaimable_ram(&mut self, gpa: GuestAddress, size: u64) -> Result<()> {
        WhpxVm::enable_reclaimable_ram(self, gpa, size)
    }
    fn reclaim_pages(
        &mut self,
        gpa: GuestAddress,
        len: u64,
        dma: &remu_core::DmaRegistry,
    ) -> Result<()> {
        WhpxVm::reclaim_pages(self, gpa, len, dma)
    }
    fn restore_pages(
        &mut self,
        gpa: GuestAddress,
        len: u64,
        dma: &remu_core::DmaRegistry,
    ) -> Result<()> {
        WhpxVm::restore_pages(self, gpa, len, dma)
    }
    fn create_boot_cpu(&mut self) -> Result<Box<dyn VirtualCpu>> {
        if self.count == 1 {
            return self.create_vcpu(0);
        }
        smp::Group::create(self)
    }
    fn map_memory(&mut self, region: MemoryRegion) -> Result<()> {
        let guard = self.partition()?.clone();
        let _exclusive = guard.execution.write().unwrap_or_else(|e| e.into_inner());
        let partition = self.partition()?.clone();

        if !region.gpa().raw().is_multiple_of(GPA_PAGE_SIZE)
            || !region.size().is_multiple_of(GPA_PAGE_SIZE)
        {
            return Err(Error::invalid_config(format!(
                "memory region {} (+{:#x} bytes) must be aligned to the {GPA_PAGE_SIZE:#x}-byte guest page size",
                region.gpa(),
                region.size()
            )));
        }
        if self
            .mappings
            .iter()
            .any(|mapping| mapping.region.overlaps(region.gpa(), region.size()))
        {
            return Err(Error::MemoryOverlap {
                gpa: region.gpa(),
                size: region.size(),
            });
        }

        let allocation_size = usize::try_from(region.size()).map_err(|_| {
            Error::invalid_config("memory region is larger than the host address space")
        })?;
        let allocation = HostAllocation::new(allocation_size)?;

        // SAFETY: the allocation is page-aligned and at least region.size()
        // bytes long; the GPA range is page-aligned and non-overlapping with
        // existing mappings; both the allocation and the partition outlive the
        // mapping (the allocation is moved into self.mappings afterwards).
        unsafe {
            WHvMapGpaRange(
                partition.handle(),
                allocation.as_ptr().cast(),
                region.gpa().raw(),
                region.size(),
                map_flags(region.flags()),
            )
        }
        .map_err(|error| hypervisor_call("WHvMapGpaRange", error))?;

        self.mappings.push(WhpxMapping { region, allocation });
        Ok(())
    }

    fn unmap_memory(&mut self, gpa: GuestAddress, size: u64) -> Result<()> {
        let guard = self.partition()?.clone();
        let _exclusive = guard.execution.write().unwrap_or_else(|e| e.into_inner());
        let partition = self.partition()?.clone();
        let index = self
            .mappings
            .iter()
            .position(|mapping| mapping.region.gpa() == gpa && mapping.region.size() == size)
            .ok_or(Error::UnmappedGuestMemory { gpa, size })?;

        // SAFETY: the mapping at `index` exists, is page-aligned, and stays
        // alive until after the call returns.
        unsafe { WHvUnmapGpaRange(partition.handle(), gpa.raw(), size) }
            .map_err(|error| hypervisor_call("WHvUnmapGpaRange", error))?;

        self.mappings.remove(index);
        Ok(())
    }

    fn read_memory(&self, gpa: GuestAddress, buffer: &mut [u8]) -> Result<()> {
        if buffer.is_empty() {
            return Ok(());
        }
        let (mapping, offset) = self.mapping_for(gpa, buffer.len() as u64)?;
        mapping.allocation.read(offset, buffer)
    }

    fn write_memory(&self, gpa: GuestAddress, buffer: &[u8]) -> Result<()> {
        if buffer.is_empty() {
            return Ok(());
        }
        let (mapping, offset) = self.mapping_for(gpa, buffer.len() as u64)?;
        mapping.allocation.write(offset, buffer)
    }

    fn memory_regions(&self) -> Vec<MemoryRegion> {
        self.mappings.iter().map(|mapping| mapping.region).collect()
    }

    fn create_vcpu(&mut self, index: u32) -> Result<Box<dyn VirtualCpu>> {
        if index >= self.count {
            return Err(Error::invalid_config(format!(
                "VP index {index} outside partition count {}",
                self.count
            )));
        }
        Ok(Box::new(WhpxVcpu::create(
            self.partition()?.clone(),
            index,
        )?))
    }

    fn shutdown(&mut self) -> Result<()> {
        if self.closed {
            return Ok(());
        }
        let partition = self
            .partition
            .take()
            .ok_or_else(|| Error::InvalidState("virtual machine has been shut down".to_owned()))?;
        let references = Arc::strong_count(&partition);
        if references != 1 {
            self.partition = Some(partition);
            return Err(Error::ResourceBusy {
                resource: "whpx partition",
                details: format!("{} virtual CPU handle(s) are still alive", references - 1),
            });
        }

        let first_error = partition
            .generations
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains(&u64::MAX)
            .then(|| Error::InvalidState("WHPX failed to delete a VP".into()));
        // A sparse mapping may contain holes. Delete the entire partition
        // before releasing any backing. A native failure keeps self live.
        if let Err(err) = partition.delete() {
            self.partition = Some(partition);
            return Err(err);
        }
        self.mappings.clear();
        self.closed = true;
        match first_error {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }
}

impl Drop for WhpxVm {
    fn drop(&mut self) {
        if self.closed {
            return;
        }
        if let Some(partition) = self.partition.as_ref() {
            if Arc::strong_count(partition) == 1 {
                if partition.delete().is_err() {
                    std::mem::forget(std::mem::take(&mut self.mappings));
                }
            } else {
                let _barrier = partition.acquire_exclusive_execution();
                for mapping in self.mappings.drain(..) {
                    // SAFETY: live partition and retained backing throughout.
                    if unsafe {
                        WHvUnmapGpaRange(
                            partition.handle(),
                            mapping.region.gpa().raw(),
                            mapping.region.size(),
                        )
                    }
                    .is_err()
                    {
                        // A retained VP may still reach this memory. Quarantine it.
                        std::mem::forget(mapping);
                    }
                }
            }
        }
        self.partition = None;
        self.closed = true;
    }
}

/// A WHPX virtual CPU.
pub struct WhpxVcpu {
    partition: Arc<WhpxPartition>,
    index: u32,
    generation: u64,
    /// Lazily created WHV instruction emulator (`WinHvEmulation.dll`).
    emulator: *mut c_void,
    /// Exit context of the last memory-access exit, kept for `emulate_mmio`.
    last_memory_exit: Option<(WHV_VP_EXIT_CONTEXT, WHV_MEMORY_ACCESS_CONTEXT)>,
}

impl WhpxVcpu {
    fn create(partition: Arc<WhpxPartition>, index: u32) -> Result<Self> {
        let mut slots = partition
            .generations
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let slot = &mut slots[index as usize];
        if !slot.is_multiple_of(2) {
            return Err(Error::ResourceBusy {
                resource: "WHPX virtual processor",
                details: format!("VP {index} already reserved"),
            });
        }
        let generation = slot
            .checked_add(1)
            .filter(|g| *g != u64::MAX)
            .ok_or_else(|| Error::InvalidState("VP generation exhausted".into()))?;
        // SAFETY: the caller checked the index against the configured count.
        // The partition is live and the slot remains exclusive until deletion.
        unsafe { WHvCreateVirtualProcessor(partition.handle(), index, 0) }
            .map_err(|error| vcpu_call(index, "WHvCreateVirtualProcessor", error))?;
        *slot = generation;
        drop(slots);
        Ok(Self {
            partition,
            index,
            generation,
            emulator: ptr::null_mut(),
            last_memory_exit: None,
        })
    }
}

impl VirtualCpu for WhpxVcpu {
    fn index(&self) -> u32 {
        self.index
    }

    fn set_registers(&mut self, assignments: &[RegisterAssignment]) -> Result<()> {
        if assignments.is_empty() {
            return Ok(());
        }
        let mut names = Vec::with_capacity(assignments.len());
        let mut values = Vec::with_capacity(assignments.len());
        for assignment in assignments {
            if assignment.name == RegisterName::InternalActivity {
                return Err(Error::invalid_config("internal activity is read-only"));
            }
            assignment.validate()?;
            names.push(convert::register_name(assignment.name)?);
            values.push(convert::register_value(assignment.value));
        }
        let count = u32::try_from(names.len())
            .map_err(|_| Error::invalid_config("too many registers in one batch"))?;

        // SAFETY: names and values have the same length (`count`), both slices
        // outlive the call, and the partition handle is kept alive by the Arc.
        unsafe {
            WHvSetVirtualProcessorRegisters(
                self.partition.handle(),
                self.index,
                names.as_ptr(),
                count,
                values.as_ptr(),
            )
        }
        .map_err(|error| vcpu_call(self.index, "WHvSetVirtualProcessorRegisters", error))
    }

    fn get_registers(&mut self, names: &[RegisterName]) -> Result<Vec<RegisterValue>> {
        if names.is_empty() {
            return Ok(Vec::new());
        }
        let whv_names = names
            .iter()
            .map(|name| convert::register_name(*name))
            .collect::<Result<Vec<_>>>()?;
        let count = u32::try_from(whv_names.len())
            .map_err(|_| Error::invalid_config("too many registers in one batch"))?;
        let mut values = vec![WHV_REGISTER_VALUE::default(); whv_names.len()];

        // SAFETY: whv_names and values have the same length (`count`), values is
        // writable for that many elements, and the partition handle is kept
        // alive by the Arc.
        unsafe {
            WHvGetVirtualProcessorRegisters(
                self.partition.handle(),
                self.index,
                whv_names.as_ptr(),
                count,
                values.as_mut_ptr(),
            )
        }
        .map_err(|error| vcpu_call(self.index, "WHvGetVirtualProcessorRegisters", error))?;

        names
            .iter()
            .copied()
            .zip(&values)
            .map(|(name, value)| convert::read_register_value(name, value))
            .collect()
    }

    fn run(&mut self) -> Result<ExitReason> {
        let context = run_index(&self.partition, self.index)?;
        self.decode_exit(context)
    }
    fn run_handle(&self) -> Option<Box<dyn RunHandle>> {
        Some(Box::new(WhpxRunHandle {
            partition: Arc::clone(&self.partition),
            index: self.index,
            generation: self.generation,
        }))
    }

    fn request_interrupt(&mut self, request: InterruptRequest) -> Result<()> {
        // Queue a fixed-vector interrupt into the hypervisor-emulated local
        // APIC. This is the delivery path for APIC-native interrupt sources
        // (I/O APIC, MSI): the guest's handler acknowledges the APIC, so the
        // in-service bit is retired properly.
        //
        // WHV_INTERRUPT_CONTROL layout: Type[0:8], DestinationMode[8:12],
        // TriggerMode[12:16], TargetVtl[16:24].
        let kind = if request.lowest_priority {
            WHvX64InterruptTypeLowestPriority
        } else {
            WHvX64InterruptTypeFixed
        };
        let mode = if request.logical {
            WHvX64InterruptDestinationModeLogical
        } else {
            WHvX64InterruptDestinationModePhysical
        };
        let trigger = if request.level_triggered {
            WHvX64InterruptTriggerModeLevel
        } else {
            WHvX64InterruptTriggerModeEdge
        };
        let control = WHV_INTERRUPT_CONTROL {
            _bitfield: u64::from(kind.0 as u8)
                | (u64::from(mode.0 as u8) << 8)
                | (u64::from(trigger.0 as u8) << 12),
            Destination: request.destination,
            Vector: u32::from(request.vector),
        };

        // SAFETY: the partition handle is valid and `control` is a fully
        // initialized, correctly sized interrupt control structure.
        unsafe {
            WHvRequestInterrupt(
                self.partition.handle(),
                &control,
                size_of::<WHV_INTERRUPT_CONTROL>() as u32,
            )
        }
        .map_err(|error| vcpu_call(self.index, "WHvRequestInterrupt", error))
    }

    fn is_vector_busy(&mut self, apic_id: u32, vector: u8) -> Result<bool> {
        if apic_id != self.index {
            return Err(Error::invalid_config("wrong LAPIC index"));
        }
        apic_vector_busy(self, vector)
    }

    fn emulate_mmio(
        &mut self,
        dispatcher: &mut dyn MmioDispatcher,
        memory: &dyn GuestMemoryIo,
    ) -> Result<bool> {
        let (vp_context, memory_context) = self.last_memory_exit.ok_or_else(|| {
            Error::InvalidState("emulate_mmio called without a memory-access exit".to_owned())
        })?;
        if self.emulator.is_null() {
            self.emulator = create_emulator()?;
        }

        let mut emulator_context = EmulatorContext {
            partition: self.partition.handle(),
            index: self.index,
            dispatcher,
            memory,
        };

        // SAFETY: `emulator_context` outlives the call and is only used by the
        // callbacks while the emulator runs; the exit contexts are valid copies
        // of the last memory-access exit.
        let status = unsafe {
            WHvEmulatorTryMmioEmulation(
                self.emulator,
                (&mut emulator_context as *mut EmulatorContext<'_>).cast(),
                &vp_context,
                &memory_context,
            )
        }
        .map_err(|error| hypervisor_call("WHvEmulatorTryMmioEmulation", error))?;

        // SAFETY: WHV_EMULATOR_STATUS is a union of a bitfield struct and a
        // u32; reading the u32 member is always valid. Bit 0 is
        // EmulationSuccessful.
        let bits = unsafe { status.AsUINT32 };
        if bits & 1 != 0 {
            Ok(true)
        } else {
            Err(Error::Backend {
                backend: "whpx",
                details: format!(
                    "WHPX could not emulate the MMIO instruction (emulator status {bits:#x})"
                ),
            })
        }
    }
}

impl Drop for WhpxVcpu {
    fn drop(&mut self) {
        if !self.emulator.is_null() {
            // SAFETY: the handle came from WHvEmulatorCreateEmulator and is
            // destroyed exactly once.
            let _ = unsafe { WHvEmulatorDestroyEmulator(self.emulator) };
            self.emulator = core::ptr::null_mut();
        }
        let mut slots = self
            .partition
            .generations
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        // SAFETY: this thread owns the created VP, has returned from run,
        // and holds the lifecycle lock against concurrent cancellation.
        if unsafe { WHvDeleteVirtualProcessor(self.partition.handle(), self.index) }.is_ok() {
            slots[self.index as usize] = self.generation + 1;
        } else {
            // Fail closed until partition teardown. No old handle can match.
            slots[self.index as usize] = u64::MAX;
        }
    }
}

/// Context handed to the WHV instruction emulator for the duration of one call.
struct EmulatorContext<'a> {
    partition: WHV_PARTITION_HANDLE,
    index: u32,
    dispatcher: &'a mut dyn MmioDispatcher,
    memory: &'a dyn GuestMemoryIo,
}

fn create_emulator() -> Result<*mut c_void> {
    let callbacks = WHV_EMULATOR_CALLBACKS {
        Size: size_of::<WHV_EMULATOR_CALLBACKS>() as u32,
        Reserved: 0,
        WHvEmulatorIoPortCallback: Some(io_port_callback),
        WHvEmulatorMemoryCallback: Some(memory_callback),
        WHvEmulatorGetVirtualProcessorRegisters: Some(get_registers_callback),
        WHvEmulatorSetVirtualProcessorRegisters: Some(set_registers_callback),
        WHvEmulatorTranslateGvaPage: Some(translate_gva_callback),
    };
    let mut emulator: *mut c_void = core::ptr::null_mut();
    // SAFETY: every callback is a valid `extern "system"` function and
    // `emulator` is a valid out pointer.
    unsafe { WHvEmulatorCreateEmulator(&callbacks, &mut emulator) }
        .map_err(|error| hypervisor_call("WHvEmulatorCreateEmulator", error))?;
    Ok(emulator)
}

unsafe extern "system" fn io_port_callback(
    _context: *const c_void,
    _access: *mut WHV_EMULATOR_IO_ACCESS_INFO,
) -> HRESULT {
    // Port I/O is dispatched by the machine's port bus, not by the emulator.
    E_NOTIMPL
}

unsafe extern "system" fn memory_callback(
    context: *const c_void,
    access: *mut WHV_EMULATOR_MEMORY_ACCESS_INFO,
) -> HRESULT {
    // SAFETY: the emulator passes back the context given to
    // WHvEmulatorTryMmioEmulation, which is a live EmulatorContext for the
    // duration of the call.
    let context = unsafe { &mut *(context as *mut EmulatorContext<'_>) };
    // SAFETY: the emulator provides a valid, writable access descriptor.
    let access = unsafe { &mut *access };
    let Some(size) = AccessSize::from_bytes(access.AccessSize) else {
        return E_INVALIDARG;
    };
    let length = usize::from(access.AccessSize);
    let gpa = GuestAddress::new(access.GpaAddress);

    // Direction follows WHV_MEMORY_ACCESS_TYPE: 0 = read, 1 = write.
    let result = if access.Direction == 0 {
        context
            .dispatcher
            .mmio_read(gpa, size, context.memory)
            .map(|value| {
                let bytes = value.to_le_bytes();
                access.Data[..length].copy_from_slice(&bytes[..length]);
            })
    } else {
        let mut bytes = [0u8; 8];
        bytes[..length].copy_from_slice(&access.Data[..length]);
        context
            .dispatcher
            .mmio_write(gpa, size, u64::from_le_bytes(bytes), context.memory)
    };

    match result {
        Ok(()) => HRESULT(0),
        Err(_) => E_FAIL,
    }
}

unsafe extern "system" fn get_registers_callback(
    context: *const c_void,
    names: *const WHV_REGISTER_NAME,
    count: u32,
    values: *mut WHV_REGISTER_VALUE,
) -> HRESULT {
    // SAFETY: see `memory_callback`; this callback never mutates the dispatcher.
    let context = unsafe { &*(context as *const EmulatorContext<'_>) };
    // SAFETY: the emulator passes valid name/value arrays for `count` entries.
    match unsafe {
        WHvGetVirtualProcessorRegisters(context.partition, context.index, names, count, values)
    } {
        Ok(()) => HRESULT(0),
        Err(error) => error.code(),
    }
}

unsafe extern "system" fn set_registers_callback(
    context: *const c_void,
    names: *const WHV_REGISTER_NAME,
    count: u32,
    values: *const WHV_REGISTER_VALUE,
) -> HRESULT {
    // SAFETY: see `memory_callback`; this callback never mutates the dispatcher.
    let context = unsafe { &*(context as *const EmulatorContext<'_>) };
    // SAFETY: the emulator passes valid name/value arrays for `count` entries.
    match unsafe {
        WHvSetVirtualProcessorRegisters(context.partition, context.index, names, count, values)
    } {
        Ok(()) => HRESULT(0),
        Err(error) => error.code(),
    }
}

unsafe extern "system" fn translate_gva_callback(
    context: *const c_void,
    gva: u64,
    flags: WHV_TRANSLATE_GVA_FLAGS,
    result: *mut WHV_TRANSLATE_GVA_RESULT_CODE,
    gpa: *mut u64,
) -> HRESULT {
    // SAFETY: the emulator passes back the context given to
    // WHvEmulatorTryMmioEmulation, which is a live EmulatorContext for the
    // duration of the call.
    let context = unsafe { &*(context as *const EmulatorContext<'_>) };
    let mut translation = WHV_TRANSLATE_GVA_RESULT::default();

    // SAFETY: the emulator provides valid out pointers and the partition
    // handle/vp index are valid.
    match unsafe {
        WHvTranslateGva(
            context.partition,
            context.index,
            gva,
            flags,
            &mut translation,
            gpa,
        )
    } {
        Ok(()) => {
            // SAFETY: `result` is a valid out pointer provided by the emulator.
            unsafe {
                *result = translation.ResultCode;
            }
            HRESULT(0)
        }
        Err(error) => error.code(),
    }
}

/// Cancels a blocking `WHvRunVirtualProcessor` call from another thread.
struct WhpxRunHandle {
    generation: u64,
    partition: Arc<WhpxPartition>,
    index: u32,
}

impl RunHandle for WhpxRunHandle {
    fn cancel(&self) -> Result<()> {
        let slots = self
            .partition
            .generations
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if slots[self.index as usize] != self.generation {
            return Err(Error::InvalidState(format!(
                "VP {} has retired",
                self.index
            )));
        }
        // SAFETY: the partition handle is kept alive by the Arc, and WHPX
        // explicitly supports cancelling a run from a different thread.
        unsafe { WHvCancelRunVirtualProcessor(self.partition.handle(), self.index, 0) }
            .map_err(|error| vcpu_call(self.index, "WHvCancelRunVirtualProcessor", error))
    }
}

fn map_flags(flags: MemoryFlags) -> WHV_MAP_GPA_RANGE_FLAGS {
    let mut result = WHV_MAP_GPA_RANGE_FLAGS(0);
    if flags.read {
        result |= WHvMapGpaRangeFlagRead;
    }
    if flags.write {
        result |= WHvMapGpaRangeFlagWrite;
    }
    if flags.execute {
        result |= WHvMapGpaRangeFlagExecute;
    }
    result
}

/// Shared handle allowing an opt-in device (such as live gfxstream) to map
/// page-aligned host-owned backing ranges into the running VM's reserved
/// non-RAM SHM aperture `[0xD800_0000, 0xDE00_0000)` with RW/NX permissions.
///
/// The handle keeps an `Arc<WhpxPartition>` alive, rejects overlapping or
/// unaligned slots, and unmaps every remaining slot on drop before partition
/// teardown.
pub struct LiveWhpxAperture {
    partition: Arc<WhpxPartition>,
    slots: Arc<std::sync::Mutex<Vec<(u64, u64)>>>,
}

impl Clone for LiveWhpxAperture {
    fn clone(&self) -> Self {
        self.partition
            .aperture_handles
            .fetch_add(1, Ordering::AcqRel);
        Self {
            partition: Arc::clone(&self.partition),
            slots: Arc::clone(&self.slots),
        }
    }
}

impl Drop for LiveWhpxAperture {
    fn drop(&mut self) {
        if Arc::strong_count(&self.slots) == 1 {
            let _exclusive = self.partition.acquire_exclusive_execution();
            if let Ok(mut slots) = self.slots.lock() {
                for (gpa, size) in slots.drain(..) {
                    // SAFETY: each slot was mapped on this partition by
                    // `map_external` and has not yet been unmapped.
                    let _ = unsafe { WHvUnmapGpaRange(self.partition.handle(), gpa, size) };
                }
            }
        }
        self.partition
            .aperture_handles
            .fetch_sub(1, Ordering::AcqRel);
    }
}

impl LiveWhpxAperture {
    const BASE: u64 = 0xD800_0000;
    #[cfg(feature = "gpu-lab")]
    const LENGTH: u64 = remu_gpu::experimental::aperture::LIVE_LENGTH;
    #[cfg(not(feature = "gpu-lab"))]
    const LENGTH: u64 = 64 << 20;

    /// Map `size` bytes at `host_ptr` to guest-physical `gpa` (RW, non-exec).
    ///
    /// # Safety
    /// `host_ptr` must be valid, 4 KiB-aligned, writable for `size` bytes, and
    /// remain live until `unmap_external` succeeds or the VM partition drops.
    pub unsafe fn map_external(&self, gpa: u64, host_ptr: *mut u8, size: u64) -> Result<()> {
        let _exclusive = self.partition.acquire_exclusive_execution();
        let end = gpa
            .checked_add(size)
            .ok_or_else(|| Error::invalid_config("live aperture end overflow"))?;
        if host_ptr.is_null()
            || size == 0
            || !gpa.is_multiple_of(GPA_PAGE_SIZE)
            || !size.is_multiple_of(GPA_PAGE_SIZE)
            || !(host_ptr as usize).is_multiple_of(GPA_PAGE_SIZE as usize)
            || gpa < Self::BASE
            || end > Self::BASE + Self::LENGTH
        {
            return Err(Error::invalid_config("invalid live aperture range"));
        }
        let mut slots = self
            .slots
            .lock()
            .map_err(|_| Error::invalid_config("live aperture lock poisoned"))?;
        if slots.iter().any(|&(b, s)| gpa < b + s && b < end) {
            return Err(Error::MemoryOverlap {
                gpa: GuestAddress::new(gpa),
                size,
            });
        }
        // SAFETY: alignment, non-null, aperture bounds, and non-overlap were
        // just checked; caller guarantees `host_ptr..host_ptr+size` outlives
        // this mapping. RW/NX flags prevent guest code execution in blobs.
        unsafe {
            WHvMapGpaRange(
                self.partition.handle(),
                host_ptr.cast(),
                gpa,
                size,
                WHvMapGpaRangeFlagRead | WHvMapGpaRangeFlagWrite,
            )
        }
        .map_err(|error| hypervisor_call("WHvMapGpaRange", error))?;
        slots.push((gpa, size));
        Ok(())
    }

    /// Unmap the exact previously mapped `(gpa, size)` range.
    pub fn unmap_external(&self, gpa: u64, size: u64) -> Result<()> {
        let _exclusive = self.partition.acquire_exclusive_execution();
        let mut slots = self
            .slots
            .lock()
            .map_err(|_| Error::invalid_config("live aperture lock poisoned"))?;
        let idx = slots
            .iter()
            .position(|&(b, s)| b == gpa && s == size)
            .ok_or(Error::UnmappedGuestMemory {
                gpa: GuestAddress::new(gpa),
                size,
            })?;
        // SAFETY: `(gpa, size)` was mapped by `map_external` on this partition.
        unsafe { WHvUnmapGpaRange(self.partition.handle(), gpa, size) }
            .map_err(|error| hypervisor_call("WHvUnmapGpaRange", error))?;
        slots.remove(idx);
        Ok(())
    }
}

impl WhpxVm {
    /// Returns a shared aperture handle for opt-in live `MAP_BLOB` mappings
    /// inside `[0xD800_0000, 0xDE00_0000)`. Supports validated 1, 2, or 4 VP
    /// partitions using exclusive execution barriers.
    pub fn live_aperture(&self) -> Result<LiveWhpxAperture> {
        let partition = Arc::clone(self.partition()?);
        partition.aperture_handles.fetch_add(1, Ordering::AcqRel);
        self.aperture_issued.set(true);
        Ok(LiveWhpxAperture {
            partition,
            slots: Arc::new(std::sync::Mutex::new(Vec::new())),
        })
    }
}

fn apic_vector_busy(vp: &WhpxVcpu, vector: u8) -> Result<bool> {
    // Individual WHvX64RegisterApicIrr/Isr reads can return E_ACCESSDENIED
    // even on a working xAPIC partition. State2 exposes the LAPIC page.
    let mut page = [0u32; 1024];
    let mut size = 0;
    // SAFETY: the VP is parked, its owner keeps the partition live and the
    // aligned buffer covers the entire advertised writable byte range.
    unsafe {
        WHvGetVirtualProcessorInterruptControllerState2(
            vp.partition.handle(),
            vp.index,
            page.as_mut_ptr().cast(),
            size_of::<[u32; 1024]>() as u32,
            Some(&mut size),
        )
    }
    .map_err(|e| {
        vcpu_call(
            vp.index,
            "WHvGetVirtualProcessorInterruptControllerState2",
            e,
        )
    })?;
    if size as usize != size_of::<[u32; 1024]>() {
        return Err(Error::InvalidState(format!(
            "unexpected LAPIC image length {size}"
        )));
    }
    // Eight 32-bit banks with 16-byte register spacing.
    let offset = usize::from(vector / 32) * 4;
    let bit = 1u32 << (vector % 32);
    Ok((page[0x200 / 4 + offset] | page[0x100 / 4 + offset]) & bit != 0)
}

// The coordinator holds each indexed VP alive through the response barrier.
fn run_index(partition: &WhpxPartition, index: u32) -> Result<WHV_RUN_VP_EXIT_CONTEXT> {
    let _permit = partition
        .execution
        .read()
        .unwrap_or_else(|e| e.into_inner());
    let mut context = WHV_RUN_VP_EXIT_CONTEXT::default();
    // SAFETY: `context` is a properly aligned, fully sized exit-context
    // buffer and the partition handle is kept alive by the Arc.
    unsafe {
        WHvRunVirtualProcessor(
            partition.handle(),
            index,
            (&mut context as *mut WHV_RUN_VP_EXIT_CONTEXT).cast::<c_void>(),
            size_of::<WHV_RUN_VP_EXIT_CONTEXT>() as u32,
        )
    }
    .map_err(|error| vcpu_call(index, "WHvRunVirtualProcessor", error))?;

    Ok(context)
}
impl WhpxVcpu {
    fn decode_exit(&mut self, context: WHV_RUN_VP_EXIT_CONTEXT) -> Result<ExitReason> {
        self.last_memory_exit = if context.ExitReason == WHvRunVpExitReasonMemoryAccess {
            // SAFETY: the exit reason selects the MemoryAccess member of the
            // exit-context union.
            Some((context.VpContext, unsafe { context.Anonymous.MemoryAccess }))
        } else {
            None
        };

        convert::exit_reason(&context)
    }
}

#[cfg(test)]
mod tests {
    mod reclaim;
    use super::*;

    #[test]
    fn map_flags_follow_memory_flags() {
        assert_eq!(map_flags(MemoryFlags::READ).0, WHvMapGpaRangeFlagRead.0);
        assert_eq!(
            map_flags(MemoryFlags::READ_WRITE).0,
            WHvMapGpaRangeFlagRead.0 | WHvMapGpaRangeFlagWrite.0
        );
        assert_eq!(
            map_flags(MemoryFlags::READ_WRITE_EXECUTE).0,
            WHvMapGpaRangeFlagRead.0 | WHvMapGpaRangeFlagWrite.0 | WHvMapGpaRangeFlagExecute.0
        );
        assert_eq!(map_flags(MemoryFlags::NONE).0, 0);
    }

    static APERTURE_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn live_aperture_rejects_invalid_bounds_and_alignment() {
        let _guard = APERTURE_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let Ok(vm) = WhpxVm::create_live(&VmConfig::default().with_local_apic(true)) else {
            return;
        };
        let aperture = vm.live_aperture().unwrap();
        let alloc = HostAllocation::new(8192).unwrap();
        let ptr = alloc.as_ptr();
        // Null, zero size, unaligned GPA, unaligned size, outside aperture, overflow.
        unsafe {
            assert!(aperture
                .map_external(LiveWhpxAperture::BASE, std::ptr::null_mut(), 4096)
                .is_err());
            assert!(aperture
                .map_external(LiveWhpxAperture::BASE, ptr, 0)
                .is_err());
            assert!(aperture
                .map_external(LiveWhpxAperture::BASE + 1, ptr, 4096)
                .is_err());
            assert!(aperture
                .map_external(LiveWhpxAperture::BASE, ptr, 4095)
                .is_err());
            assert!(aperture
                .map_external(LiveWhpxAperture::BASE - 4096, ptr, 4096)
                .is_err());
            assert!(aperture
                .map_external(LiveWhpxAperture::BASE + LiveWhpxAperture::LENGTH, ptr, 4096)
                .is_err());
            assert!(aperture.map_external(u64::MAX - 4095, ptr, 4096).is_err());
            // Valid map, reject overlapping map, unmap exact range, reject double unmap.
            aperture
                .map_external(LiveWhpxAperture::BASE, ptr, 8192)
                .unwrap();
            assert!(aperture
                .map_external(LiveWhpxAperture::BASE + 4096, ptr, 4096)
                .is_err());
            aperture
                .unmap_external(LiveWhpxAperture::BASE, 8192)
                .unwrap();
            assert!(aperture
                .unmap_external(LiveWhpxAperture::BASE, 8192)
                .is_err());
        }
    }

    #[test]
    fn live_aperture_supports_smp_with_tracked_refcounts_and_unmaps_on_drop() {
        let _guard = APERTURE_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        for n in [2u32, 4] {
            let Ok(mut vm) = WhpxVm::create_live(
                &VmConfig::new()
                    .with_processor_count(n)
                    .with_local_apic(true),
            ) else {
                return;
            };
            let aperture = vm.live_aperture().unwrap();
            let aperture_clone = aperture.clone();
            assert_eq!(
                vm.partition()
                    .unwrap()
                    .aperture_handles
                    .load(Ordering::Acquire),
                2
            );
            // Group::create succeeds with tracked LiveWhpxAperture handles.
            let cpu = vm.create_boot_cpu().unwrap();
            let alloc = HostAllocation::new(4096).unwrap();
            unsafe {
                aperture
                    .map_external(LiveWhpxAperture::BASE, alloc.as_ptr(), 4096)
                    .unwrap();
                // Overlap rejected even via clone.
                assert!(aperture_clone
                    .map_external(LiveWhpxAperture::BASE, alloc.as_ptr(), 4096)
                    .is_err());
            }
            drop(cpu);
            // Dropping last aperture auto-unmaps remaining slot and restores refcount.
            drop(aperture_clone);
            let partition = Arc::clone(vm.partition().unwrap());
            drop(aperture);
            assert_eq!(partition.aperture_handles.load(Ordering::Acquire), 0);
            drop(partition);
            vm.shutdown().unwrap();
        }
    }

    #[test]
    fn reclaim_and_restore_pages_enforce_dma_pins_and_sparse_faults() {
        let _guard = APERTURE_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let Ok(mut vm) = WhpxVm::create_live(&VmConfig::default().with_local_apic(true)) else {
            return;
        };
        let base = GuestAddress::new(0x10_0000);
        let size = 0x20_0000u64; // 2 MiB
        vm.map_memory(MemoryRegion::new(base, size, MemoryFlags::READ_WRITE).unwrap())
            .unwrap();
        vm.enable_reclaimable_ram(base, size).unwrap();

        let dma = remu_core::DmaRegistry::default();
        let pattern = vec![0x5Au8; 0x1000];
        vm.write_memory(base, &pattern).unwrap();
        let target = GuestAddress::new(base.raw() + 0x10_0000);
        vm.write_memory(target, &pattern).unwrap();

        // Active DMA pin blocks reclamation.
        let pin = dma.pin(target, 0x1000).unwrap();
        assert!(vm.reclaim_pages(target, 0x10_0000, &dma).is_err());
        drop(pin);

        // Reclaim 1 MiB.
        vm.reclaim_pages(target, 0x10_0000, &dma).unwrap();
        assert_eq!(
            dma.classify_fault(target, true),
            remu_core::SparseAccessKind::ReclaimedRam
        );
        let mut check = [0xFFu8; 16];
        assert!(vm.read_memory(target, &mut check).is_err());
        // Adjacent non-reclaimed page stays intact.
        let mut adj = [0u8; 16];
        vm.read_memory(base, &mut adj).unwrap();
        assert!(adj.iter().all(|&b| b == 0x5A));

        // Restore 1 MiB and confirm zero-initialization.
        vm.restore_pages(target, 0x10_0000, &dma).unwrap();
        assert_eq!(dma.reclaimed_span_count(), 0);
        let mut restored = vec![0xFFu8; 0x1000];
        vm.read_memory(target, &mut restored).unwrap();
        assert!(restored.iter().all(|&b| b == 0));

        vm.shutdown().unwrap();
    }
}
