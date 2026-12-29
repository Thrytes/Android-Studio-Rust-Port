//! Persistent, device-free WHPX fixture. Real split queues live in separate
//! owned storage. No Android address or externally retained pointer enters it.
use super::*;
use remu_virtio::{device::VirtioDevice, queue::GuestMemory};
use std::cell::RefCell;

const FIRST: usize = BOOT / PAGE;
const TARGET: usize = BOOT + PAGE;

struct Controller<'a, 's> {
    part: &'a WhpxPartition,
    workers: &'a mut [VpWorker<'s>],
    ram: &'a HostAllocation,
    owned: [u64; 8],
    failed: bool,
    inject: bool,
}

fn bit(map: &[u64; 8], i: usize) -> bool {
    map[i / 64] & (1 << (i % 64)) != 0
}

impl Controller<'_, '_> {
    fn apply(&mut self, next: [u64; 8]) -> Result<()> {
        if self.failed {
            return Err(Error::invalid_config("quarantined partition"));
        }
        // Exclusive coordinator owns every command sender. Drain exactly
        // one reply per outstanding command before acquiring either lock.
        let until = Instant::now() + Duration::from_secs(5);
        for w in &mut *self.workers {
            if w.pending() && w.cancel_and_wait(until)?.0 != ExitReason::Canceled {
                return Err(Error::invalid_config("unexpected natural exit during spin"));
            }
        }
        let _exclusive = self
            .part
            .execution
            .try_write()
            .map_err(|_| Error::invalid_config("VP not parked"))?;
        let mut pages = self.ram.gate().transition()?;
        for i in 0..512 {
            if pages[FIRST + i] == bit(&self.owned, i) {
                return Err(Error::invalid_config("backing and ownership disagree"));
            }
        }
        // A racing pin sees a busy gate. Never wait on another thread
        // under the transition lock. No execution permit is obtainable.
        assert!(self.ram.read(TARGET, &mut [0]).is_err());
        assert!(self.part.execution.try_read().is_err());
        self.failed = true;
        let mut i = 0;
        let mut changed = false;
        while i < 512 {
            let release = bit(&next, i);
            if release == bit(&self.owned, i) {
                i += 1;
                continue;
            }
            let first = i;
            while i < 512 && bit(&next, i) == release && bit(&self.owned, i) != release {
                i += 1;
            }
            let offset = (FIRST + first) * PAGE;
            let len = (i - first) * PAGE;
            // Mark unavailable before native changes. A native error blocks
            // further commands, retaining all storage until partition delete.
            pages[FIRST + first..FIRST + i].fill(false);
            let addr = self.ram.as_ptr().wrapping_add(offset).cast::<c_void>();
            // SAFETY: candidate PFNs are confined to the fixture's RW/NX
            // allocation. All VPs parked, host gate exclusive, no aliases.
            unsafe {
                if release {
                    WHvUnmapGpaRange(self.part.handle(), offset as u64, len as u64)
                        .map_err(|e| hypervisor_call("WHvUnmapGpaRange", e))?;
                    VirtualFree(addr, len, MEM_DECOMMIT)
                        .map_err(|e| Error::InvalidState(e.to_string()))?;
                } else {
                    let actual = VirtualAlloc(Some(addr), len, MEM_COMMIT, PAGE_READWRITE);
                    if actual != addr {
                        return Err(Error::invalid_config("recommit failed"));
                    }
                    ptr::write_bytes(addr.cast::<u8>(), 0, len);
                    if self.inject && !changed {
                        VirtualFree(addr, len, MEM_DECOMMIT)
                            .map_err(|e| Error::InvalidState(e.to_string()))?;
                        self.inject = false;
                        self.failed = false;
                        return Err(Error::invalid_config("injected pre-map failure"));
                    }
                    WHvMapGpaRange(
                        self.part.handle(),
                        addr,
                        offset as u64,
                        len as u64,
                        map_flags(MemoryFlags::READ_WRITE),
                    )
                    .map_err(|e| hypervisor_call("WHvMapGpaRange", e))?;
                    pages[FIRST + first..FIRST + i].fill(true);
                }
            }
            changed = true;
        }
        self.owned = next;
        self.failed = false;
        Ok(())
    }

    fn run(&mut self, rip: u64, expected: Option<u32>) -> Result<()> {
        if self.failed || self.owned != [0; 8] {
            return Err(Error::invalid_config("cannot resume"));
        }
        for w in &mut *self.workers {
            w.start(
                vec![RegisterAssignment::scalar64(RegisterName::Rip, rip)],
                vec![],
            )?;
        }
        if rip == guest::CODE_GPA.raw() + 9 {
            return Ok(());
        }
        let until = Instant::now() + Duration::from_secs(5);
        for w in &mut *self.workers {
            match (w.wait(until)?.0, expected) {
                (ExitReason::IoPort(io), Some(word))
                    if io.port == 0xe9 && io.rax == u64::from(word) => {}
                (ExitReason::MemoryAccess(m), None)
                    if m.gpa.raw() == TARGET as u64 && m.access == MemoryAccessType::Execute => {}
                other => panic!("unexpected VP result {other:?}"),
            }
        }
        Ok(())
    }
}

struct Rings(RefCell<Vec<u8>>);
impl GuestMemory for Rings {
    fn read_guest(&self, gpa: GuestAddress, out: &mut [u8]) -> Result<()> {
        let start = gpa.raw() as usize;
        out.copy_from_slice(&self.0.borrow()[start..start + out.len()]);
        Ok(())
    }
    fn write_guest(&self, gpa: GuestAddress, data: &[u8]) -> Result<()> {
        let start = gpa.raw() as usize;
        self.0.borrow_mut()[start..start + data.len()].copy_from_slice(data);
        Ok(())
    }
}
impl Rings {
    fn configure(&self, d: &mut impl VirtioDevice) -> Result<()> {
        self.0.borrow_mut().fill(0);
        d.set_driver_features((1 << 32) | 1)?;
        for i in 0..2 {
            let base = u64::from(i) * 0x4000;
            let q = d.queue(i).unwrap();
            q.set_size(8)?;
            q.set_descriptor_table(GuestAddress::new(base + 0x1000))?;
            q.set_driver_ring(GuestAddress::new(base + 0x2000))?;
            q.set_device_ring(GuestAddress::new(base + 0x3000))?;
            q.set_ready(true)?;
        }
        d.set_status(15)
    }
    fn post(&self, d: &mut impl VirtioDevice, index: u16, pfns: &[u32]) -> Result<bool> {
        let base = u64::from(index) * 0x4000;
        let (avail, used) = d.queue(index).unwrap().indices();
        let put = |off, data: &[u8]| self.write_guest(GuestAddress::new(base + off), data);
        put(0x1000, &(base + 0x4000).to_le_bytes())?;
        put(0x1008, &(pfns.len() as u32 * 4).to_le_bytes())?;
        for (i, pfn) in pfns.iter().enumerate() {
            put(0x4000 + i as u64 * 4, &pfn.to_le_bytes())?;
        }
        put(0x2002, &(avail + 1).to_le_bytes())?;
        let ok = d.handle_notify(index, self)?;
        assert_eq!(d.queue(index).unwrap().indices().1, used + u16::from(ok));
        assert_ne!(d.take_needs_reset(), ok);
        Ok(ok)
    }
}

fn sample(ram: &HostAllocation) -> (usize, usize) {
    let mut pm = PROCESS_MEMORY_COUNTERS_EX::default();
    let mut entries = [PSAPI_WORKING_SET_EX_INFORMATION::default(); 256];
    for (i, e) in entries.iter_mut().enumerate() {
        e.VirtualAddress = ram.as_ptr().wrapping_add(TARGET + i * PAGE).cast();
    }
    // SAFETY: query addresses only. Windows writes into sized stack buffers.
    unsafe {
        let process = GetCurrentProcess();
        QueryWorkingSetEx(
            process,
            entries.as_mut_ptr().cast(),
            size_of_val(&entries) as u32,
        )
        .unwrap();
        GetProcessMemoryInfo(
            process,
            ptr::addr_of_mut!(pm).cast(),
            size_of_val(&pm) as u32,
        )
        .unwrap();
    }
    (
        pm.PrivateUsage,
        entries
            .iter()
            .filter(|e| unsafe { e.VirtualAttributes.Flags & 1 != 0 })
            .count(),
    )
}

pub(super) fn session(vm: &mut WhpxVm, ram: &mut HostAllocation) -> Result<()> {
    let n = vm.count;
    let code = guest::CODE_GPA.raw();
    // mov eax,[0x11000]; out 0xe9,al; jmp $
    ram.write(
        code as usize,
        &[0x8b, 4, 0x25, 0, 0x10, 1, 0, 0xe6, 0xe9, 0xeb, 0xfe],
    )?;
    ram.enable_gate();
    let ram = &*ram;
    vm.with_partition_workers(|_| guest::initial_registers(),|part,workers|{
        let c=RefCell::new(Controller{part,workers,ram,owned:[0;8],failed:false,inject:false});
        let mut d=remu_virtio::diagnostic_balloon(|next|c.borrow_mut().apply(next));
        let rings=Rings(RefCell::new(vec![0;65536]));
        rings.configure(&mut d)?;
        let batch=(17..273).collect::<Vec<_>>();
        let gate=ram.gate();
        // An asynchronous owner holds only a backing lease, never a pointer.
        std::thread::scope(|s| {
            let (ready,recv)=std::sync::mpsc::channel();
            let (release,done)=std::sync::mpsc::channel();
            s.spawn(move ||{
                let _pin=gate.pin(TARGET,PAGE).unwrap();
                ready.send(()).unwrap();
                let _=done.recv_timeout(Duration::from_secs(5));
            });
            recv.recv().unwrap();
            assert!(!rings.post(&mut d,0,&batch).unwrap());
            assert_eq!(c.borrow().owned,[0;8]);
            release.send(()).unwrap();
        });
        d.reset();
        rings.configure(&mut d)?;
        for cycle in 0..3 {
            ram.write(TARGET-1,&[0x33])?;
            ram.write(TARGET+MIB,&[0x44])?;
            for i in 0..256 {ram.write(TARGET+i*PAGE,&[0x57;PAGE])?;}
            c.borrow_mut().run(code,Some(0x57575757))?;
            c.borrow_mut().run(code+9,None)?;
            let before=sample(ram);
            assert!(rings.post(&mut d,0,&batch)?);
            let hole=sample(ram);
            assert_eq!(hole.1,0);
            assert!(c.borrow_mut().run(code,None).is_err());
            let mut pair=[0xaa;2];
            assert!(ram.read(TARGET-1,&mut pair).is_err());
            assert_eq!(pair,[0xaa;2]);
            assert!(ram.write(TARGET-1,&[1,2]).is_err());
            assert!(rings.post(&mut d,0,&[300,305])?);
            if cycle==1 {
                let _pin=gate.pin(TARGET-1,1)?;
                d.reset();
                assert!(d.take_needs_reset());
                assert!(ram.read(TARGET,&mut pair).is_err());
                drop(_pin);
                d.reset();
                rings.configure(&mut d)?;
            } else if cycle==2 {
                c.borrow_mut().inject=true;
                assert!(!rings.post(&mut d,1,&batch)?);
                assert_eq!(sample(ram).1,0);
                d.reset();
                rings.configure(&mut d)?;
            } else {
                assert!(rings.post(&mut d,1,&[300,305])?);
                assert!(rings.post(&mut d,1,&batch)?);
            }
            let restored=sample(ram);
            eprintln!("persistent vps={n} cycle={cycle} (private_bytes,resident_pages) before={before:?} hole={hole:?} restored={restored:?}");
            for i in 0..256 {
                let mut buf=[1;PAGE];
                ram.read(TARGET+i*PAGE,&mut buf)?;
                assert_eq!(buf,[0;PAGE]);
            }
            for (addr,expected) in [(TARGET-1,0x33),(TARGET+MIB,0x44)]{
                ram.read(addr,&mut pair[..1])?;
                assert_eq!(pair[0],expected);
            }
            c.borrow_mut().run(code,Some(0))?;
            c.borrow_mut().run(TARGET as u64,None)?;
        }
        assert!(rings.post(&mut d,0,&[17])?);
        // Shutdown refuses to clear a live obligation while any pin exists.
        let pin=gate.pin(TARGET-1,1)?;
        assert!(d.set_status(0).is_err());
        drop(pin);
        d.set_status(0)?;
        assert_eq!(c.borrow().owned,[0;8]);
        Ok(())
    })
}

#[test]
fn persistent_balloon_with_guarded_dma() {
    let Some(_guard) = hardware() else { return };
    for n in [1, 2, 4] {
        Lab::new(n).unwrap().persistent().unwrap();
    }
}
