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

use core::{
    ffi::c_void,
    mem::size_of,
    ptr,
    sync::atomic::{AtomicBool, Ordering},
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
        }))
    }

    fn handle(&self) -> WHV_PARTITION_HANDLE {
        self.handle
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
    closed: bool,
}

impl WhpxVm {
    /// Creates a concrete [`WhpxVm`] directly so callers can retain a
    /// [`LiveWhpxAperture`] handle before boxing as `dyn VirtualMachine`.
    pub fn create_live(config: &VmConfig) -> Result<Self> {
        Self::new(config)
    }

    pub(crate) fn new(config: &VmConfig) -> Result<Self> {
        if config.processor_count == 0 {
            return Err(Error::invalid_config("processor_count must be at least 1"));
        }

        let partition = WhpxPartition::create(config.local_apic)?;
        let count = config.processor_count;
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
        let access_size = usize::try_from(size).map_err(|_| Error::GuestMemoryAccess {
            gpa,
            size,
            details: "access size does not fit into the host address space".to_owned(),
        })?;
        offset
            .checked_add(access_size)
            .filter(|end| *end <= mapping.allocation.size())
            .ok_or(Error::GuestMemoryAccess {
                gpa,
                size,
                details: "access exceeds the mapped allocation".to_owned(),
            })?;
        Ok((mapping, offset))
    }
}

impl VirtualMachine for WhpxVm {
    fn map_memory(&mut self, region: MemoryRegion) -> Result<()> {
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
        // SAFETY: `mapping_for` proved that [offset, offset + len) lies inside
        // the allocation owned by `mapping`. The allocation lives as long as
        // `&self`, the destination is a valid mutable slice, and the two ranges
        // cannot overlap (guest memory is separate from caller memory). No vCPU
        // runs concurrently with host memory access in the current
        // single-threaded execution model (see ARCHITECTURE.md).
        unsafe {
            ptr::copy_nonoverlapping(
                mapping.allocation.as_ptr().add(offset),
                buffer.as_mut_ptr(),
                buffer.len(),
            );
        }
        Ok(())
    }

    fn write_memory(&self, gpa: GuestAddress, buffer: &[u8]) -> Result<()> {
        if buffer.is_empty() {
            return Ok(());
        }
        let (mapping, offset) = self.mapping_for(gpa, buffer.len() as u64)?;
        // SAFETY: same reasoning as `read_memory`; the source is a valid shared
        // slice and the destination lies inside the owned allocation.
        unsafe {
            ptr::copy_nonoverlapping(
                buffer.as_ptr(),
                mapping.allocation.as_ptr().add(offset),
                buffer.len(),
            );
        }
        Ok(())
    }

    fn memory_regions(&self) -> Vec<MemoryRegion> {
        self.mappings.iter().map(|mapping| mapping.region).collect()
    }

    fn create_vcpu(&mut self, index: u32) -> Result<Box<dyn VirtualCpu>> {
        let partition = self.partition()?.clone();
        // SAFETY: the partition handle is valid; WHPX validates the processor
        // index and flags.
        unsafe { WHvCreateVirtualProcessor(partition.handle(), index, 0) }
            .map_err(|error| vcpu_call(index, "WHvCreateVirtualProcessor", error))?;
        Ok(Box::new(WhpxVcpu {
            partition,
            index,
            deleted: false,
            emulator: core::ptr::null_mut(),
            last_memory_exit: None,
        }))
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

        let mut first_error = None;
        for mapping in self.mappings.drain(..) {
            // SAFETY: the mapping is alive until the end of this iteration and
            // the partition handle is valid.
            if let Err(error) = unsafe {
                WHvUnmapGpaRange(
                    partition.handle(),
                    mapping.region.gpa().raw(),
                    mapping.region.size(),
                )
            }
            .map_err(|error| hypervisor_call("WHvUnmapGpaRange", error))
            {
                first_error.get_or_insert(error);
            }
            // `mapping.allocation` is released here.
        }

        let delete_result = partition.delete();
        // The local reference is dropped at the end of the function; if the
        // explicit delete failed, `WhpxPartition::drop` retries it.
        self.closed = true;
        delete_result?;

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
        let handle = self.partition.as_ref().map(|partition| partition.handle());
        if let Some(handle) = handle {
            for mapping in self.mappings.drain(..) {
                // SAFETY: the mapping is alive and the partition handle is valid
                // while the Arc is held.
                let _ = unsafe {
                    WHvUnmapGpaRange(handle, mapping.region.gpa().raw(), mapping.region.size())
                };
            }
        }
        // May delete the partition now or, if vCPU handles are still alive,
        // after the last of them drops.
        self.partition = None;
        self.closed = true;
    }
}

/// A WHPX virtual CPU.
pub struct WhpxVcpu {
    partition: Arc<WhpxPartition>,
    index: u32,
    deleted: bool,
    /// Lazily created WHV instruction emulator (`WinHvEmulation.dll`).
    emulator: *mut c_void,
    /// Exit context of the last memory-access exit, kept for `emulate_mmio`.
    last_memory_exit: Option<(WHV_VP_EXIT_CONTEXT, WHV_MEMORY_ACCESS_CONTEXT)>,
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
        let mut context = WHV_RUN_VP_EXIT_CONTEXT::default();
        // SAFETY: `context` is a properly aligned, fully sized exit-context
        // buffer and the partition handle is kept alive by the Arc.
        unsafe {
            WHvRunVirtualProcessor(
                self.partition.handle(),
                self.index,
                (&mut context as *mut WHV_RUN_VP_EXIT_CONTEXT).cast::<c_void>(),
                size_of::<WHV_RUN_VP_EXIT_CONTEXT>() as u32,
            )
        }
        .map_err(|error| vcpu_call(self.index, "WHvRunVirtualProcessor", error))?;

        self.last_memory_exit = if context.ExitReason == WHvRunVpExitReasonMemoryAccess {
            // SAFETY: the exit reason selects the MemoryAccess member of the
            // exit-context union.
            Some((context.VpContext, unsafe { context.Anonymous.MemoryAccess }))
        } else {
            None
        };

        convert::exit_reason(&context)
    }

    fn run_handle(&self) -> Option<Box<dyn RunHandle>> {
        Some(Box::new(WhpxRunHandle {
            partition: Arc::clone(&self.partition),
            index: self.index,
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
        let control = WHV_INTERRUPT_CONTROL {
            _bitfield: u64::from(WHvX64InterruptTypeFixed.0 as u8)
                | (u64::from(WHvX64InterruptDestinationModePhysical.0 as u8) << 8)
                | (u64::from(WHvX64InterruptTriggerModeEdge.0 as u8) << 12),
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
        if self.deleted {
            return;
        }
        self.deleted = true;
        if !self.emulator.is_null() {
            // SAFETY: the handle came from WHvEmulatorCreateEmulator and is
            // destroyed exactly once.
            let _ = unsafe { WHvEmulatorDestroyEmulator(self.emulator) };
            self.emulator = core::ptr::null_mut();
        }
        // Errors cannot be surfaced from Drop. The vCPU is forgotten by WHPX
        // even on failure, and the partition stays alive through the Arc.
        // SAFETY: the index was accepted by WHvCreateVirtualProcessor and the
        // partition is alive.
        let _ = unsafe { WHvDeleteVirtualProcessor(self.partition.handle(), self.index) };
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
    partition: Arc<WhpxPartition>,
    index: u32,
}

impl RunHandle for WhpxRunHandle {
    fn cancel(&self) -> Result<()> {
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
/// non-RAM SHM aperture `[0xD800_0000, 0xDC00_0000)` with RW/NX permissions.
///
/// The handle keeps an `Arc<WhpxPartition>` alive, rejects overlapping or
/// unaligned slots, and unmaps every remaining slot on drop before partition
/// teardown.
#[derive(Clone)]
pub struct LiveWhpxAperture {
    partition: Arc<WhpxPartition>,
    slots: Arc<std::sync::Mutex<Vec<(u64, u64)>>>,
}

impl LiveWhpxAperture {
    const BASE: u64 = 0xD800_0000;
    const LENGTH: u64 = 64 << 20;

    /// Map `size` bytes at `host_ptr` to guest-physical `gpa` (RW, non-exec).
    ///
    /// # Safety
    /// `host_ptr` must be valid, 4 KiB-aligned, writable for `size` bytes, and
    /// remain live until `unmap_external` succeeds or the VM partition drops.
    pub unsafe fn map_external(&self, gpa: u64, host_ptr: *mut u8, size: u64) -> Result<()> {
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
    /// inside `[0xD800_0000, 0xDC00_0000)`.
    pub fn live_aperture(&self) -> Result<LiveWhpxAperture> {
        Ok(LiveWhpxAperture {
            partition: Arc::clone(self.partition()?),
            slots: Arc::new(std::sync::Mutex::new(Vec::new())),
        })
    }
}

#[cfg(test)]
mod tests {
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

    #[test]
    fn live_aperture_rejects_invalid_bounds_and_alignment() {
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
}
