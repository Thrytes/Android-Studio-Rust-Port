//! Dedicated single-vCPU WHPX verification partition. No handle, arbitrary
//! guest program, RAM mapper or concurrent vCPU can escape this boundary.
use super::*;
use remu_core::{exit::MemoryAccessType, guest_x86_64 as guest};
use remu_gpu::experimental::aperture::{Slot, PAGE};

/// External GPU slots are tracked separately from allocatable guest RAM.
/// Only fixed probes run, with no vCPU alive across any map transition.
pub struct GpuPartition {
    vm: WhpxVm,
    slots: Vec<Slot>,
}

impl GpuPartition {
    /// Allocate only the smoke guest's RAM and page tables.
    pub fn new() -> Result<Self> {
        let mut vm = WhpxVm::new(&VmConfig::default())?;
        vm.map_memory(guest::guest_memory_region()?)?;
        vm.write_memory(GuestAddress::ZERO, &guest::build_guest_ram())?;
        // PDPT[3] points to a dedicated directory for the 3-4 GiB region.
        vm.write_memory(
            GuestAddress::new(guest::PDPT_GPA.raw() + 24),
            &0x6003u64.to_le_bytes(),
        )?;
        Ok(Self {
            vm,
            slots: Vec::new(),
        })
    }

    /// Install only complete, private pages with read/write and no execute.
    ///
    /// # Safety
    /// The caller owns a zero-initialized, page-aligned allocation of exactly
    /// slot.size() bytes, pinned through successful revoke or partition deletion.
    /// No live Rust references may alias the shared bytes.
    pub unsafe fn map(&mut self, slot: Slot, addr: ptr::NonNull<u8>) -> Result<()> {
        let gpa = slot.base();
        if !(addr.as_ptr() as usize).is_multiple_of(PAGE as usize)
            || (addr.as_ptr() as usize)
                .checked_add(slot.size() as usize)
                .is_none()
            || self.slots.iter().any(|s| s.overlaps(slot))
            || self
                .vm
                .mappings
                .iter()
                .any(|m| m.region.overlaps(GuestAddress::new(gpa), slot.size()))
        {
            return Err(Error::invalid_config("invalid or overlapping GPU slot"));
        }
        self.slots
            .try_reserve(1)
            .map_err(|_| Error::invalid_config("GPU slot budget"))?;
        // SAFETY: allocation lifetime supplied by owner, slot checked before
        // WHPX (which would otherwise silently replace a mapping).
        unsafe {
            WHvMapGpaRange(
                self.vm.partition()?.handle(),
                addr.as_ptr().cast(),
                gpa,
                slot.size(),
                map_flags(MemoryFlags::READ_WRITE),
            )
        }
        .map_err(|e| hypervisor_call("WHvMapGpaRange(blob)", e))?;
        self.slots.push(slot);
        Ok(())
    }

    /// Revoke exactly one complete mapping. Retain the slot on failure.
    pub fn revoke(&mut self, slot: Slot) -> Result<()> {
        let index = self
            .slots
            .iter()
            .position(|s| *s == slot)
            .ok_or_else(|| Error::invalid_config("unknown GPU slot"))?;
        // SAFETY: the owner still holds the backing and all vCPUs have stopped.
        unsafe { WHvUnmapGpaRange(self.vm.partition()?.handle(), slot.base(), slot.size()) }
            .map_err(|e| hypervisor_call("WHvUnmapGpaRange(blob)", e))?;
        self.slots.swap_remove(index);
        Ok(())
    }

    fn run(&mut self, slot: Slot, body: &[u8]) -> Result<ExitReason> {
        let base = slot.base();
        let pd = 0x6000 + ((base >> 21) & 511) * 8;
        self.vm.write_memory(
            GuestAddress::new(pd),
            &((base & !0x1f_ffff) | 0x83).to_le_bytes(),
        )?;
        let mut code = vec![0xbf]; // mov edi, GPA (zero extended)
        code.extend_from_slice(&(base as u32).to_le_bytes());
        code.extend_from_slice(body);
        code.push(0xf4);
        self.vm.write_memory(guest::CODE_GPA, &code)?;
        let mut cpu = self.vm.create_vcpu(0)?;
        cpu.set_registers(&guest::initial_registers())?;
        cpu.run()
    }

    /// Fixed x86 guest copies the first word to low RAM and writes its
    /// complement back. The caller checks the host allocation independently.
    pub fn exchange(&mut self, slot: Slot) -> Result<u32> {
        if !self.slots.contains(&slot) {
            return Err(Error::invalid_config("GPU slot absent"));
        }
        // mov eax,[rdi]; mov [0x2000],eax; not eax; mov [rdi],eax
        let body = [0x8b, 7, 0x89, 4, 0x25, 0, 0x20, 0, 0, 0xf7, 0xd0, 0x89, 7];
        let exit = self.run(slot, &body)?;
        if exit != ExitReason::Halt {
            return Err(Error::unexpected_exit(format!("GPU exchange: {exit}")));
        }
        let mut result = [0; 4];
        self.vm.read_memory(guest::DATA_GPA, &mut result)?;
        Ok(u32::from_le_bytes(result))
    }

    /// Emit only the initial zero clientFlags from HostConnection.cpp using
    /// a type-1 descriptor. No externally supplied code or data is executed.
    pub fn publish_flags(&mut self, slot: Slot) -> Result<()> {
        use remu_gpu::experimental::asg;
        if !self.slots.contains(&slot) || slot.size() != asg::SIZE {
            return Err(Error::invalid_config("invalid ASG slot"));
        }
        let data =
            asg::descriptor(0, 8, 0, 4).ok_or_else(|| Error::invalid_config("ASG descriptor"))?;
        let mut body = Vec::new();
        for (offset, value) in [(asg::RING, 0u32), (data as u32, 0), (data as u32 + 4, 4)] {
            body.extend_from_slice(&[0xc7, 0x87]); // mov [rdi+disp32], imm32
            body.extend_from_slice(&offset.to_le_bytes());
            body.extend_from_slice(&value.to_le_bytes());
        }
        // lock add dword ptr [rdi+write_pos],8 publishes one descriptor.
        body.extend_from_slice(&[0xf0, 0x83, 0x47, asg::WRITE as u8, 8]);
        let exit = self.run(slot, &body)?;
        if exit != ExitReason::Halt {
            return Err(Error::unexpected_exit(format!("ASG producer: {exit}")));
        }
        Ok(())
    }

    /// Check the actual nested page fault after removal, not the Rust slot list alone.
    pub fn verify_revoked(&mut self, slot: Slot) -> Result<()> {
        if self.slots.iter().any(|s| s.overlaps(slot)) {
            return Err(Error::invalid_config("slot still live"));
        }
        match self.run(slot, &[0x8b, 7])? {
            ExitReason::MemoryAccess(m)
                if m.gpa.raw() == slot.base() && m.access == MemoryAccessType::Read =>
            {
                Ok(())
            }
            other => Err(Error::unexpected_exit(format!("GPU revoke: {other}"))),
        }
    }
}
