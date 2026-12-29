//! Isolated, device-free WHPX diagnostics. No sparse allocation is ever
//! registered in WhpxVm::mappings or exposed through VirtualMachine.
mod live;
use super::*;
use remu_core::hypervisor::Hypervisor;
use remu_core::{exit::MemoryAccessType, guest_x86_64 as guest};
use std::{
    ops::Range,
    time::{Duration, Instant},
};
use windows::Win32::System::{Memory::*, ProcessStatus::*, Threading::GetCurrentProcess};

const PAGE: usize = 4096;
const MIB: usize = 1 << 20;
const BOOT: usize = 65536;
const SIZE: usize = BOOT + 64 * MIB;
const DATA: u64 = BOOT as u64;
const END: u64 = SIZE as u64;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Page {
    Excluded,
    Mapped,
    Eligible,
    Changing,
    Hole,
}

struct Ledger {
    state: Box<[Page]>,
    released: u64,
    restored: u64,
}

impl Ledger {
    fn new() -> Self {
        let mut state = vec![Page::Mapped; SIZE / PAGE].into_boxed_slice();
        state[..BOOT / PAGE].fill(Page::Excluded);
        Self {
            state,
            released: 0,
            restored: 0,
        }
    }

    // Check the complete half-open span before touching even the first byte.
    fn span(&self, gpa: u64, len: u64) -> Result<Range<usize>> {
        let end = gpa
            .checked_add(len)
            .filter(|&end| len > 0 && gpa >= DATA && end <= END)
            .ok_or_else(|| Error::invalid_config("outside diagnostic RAM"))?;
        Ok(gpa as usize / PAGE..(end as usize).div_ceil(PAGE))
    }

    fn expect(&self, gpa: u64, len: u64, expected: Page) -> Result<Range<usize>> {
        let r = self.span(gpa, len)?;
        if !gpa.is_multiple_of(GPA_PAGE_SIZE)
            || !len.is_multiple_of(GPA_PAGE_SIZE)
            || self.state[r.clone()].iter().any(|&s| s != expected)
        {
            return Err(Error::invalid_config(
                "unaligned range or invalid ownership",
            ));
        }
        Ok(r)
    }

    fn accessible(&self, gpa: u64, len: usize) -> Result<()> {
        let r = self.span(gpa, len as u64)?;
        if self.state[r]
            .iter()
            .all(|s| matches!(s, Page::Mapped | Page::Eligible))
        {
            Ok(())
        } else {
            Err(Error::UnmappedGuestMemory {
                gpa: GuestAddress::new(gpa),
                size: len as u64,
            })
        }
    }

    fn runs(&self) -> usize {
        // One permanently mapped boot range with different permissions.
        1 + self.state[BOOT / PAGE..]
            .split(|s| *s == Page::Hole)
            .filter(|r| !r.is_empty())
            .count()
    }
}

// Failpoints are BEFORE the indicated native call. Actual failures with
// ambiguous side effects quarantine the partition rather than guessing.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Fail {
    None,
    Unmap,
    Decommit,
    Commit,
    Remap,
    Rollback,
}

mod owner {
    use super::*;

    // Exclusive VM ownership and no escaping handles are the admission gate.
    // Even tests outside this module cannot access the allocation or run a VP
    // except via the scoped method. No renderer, DMA callbacks or aperture.
    pub(super) struct Lab {
        vm: WhpxVm,
        ram: Option<HostAllocation>,
        ledger: Ledger,
        blocked: bool,
    }

    impl Lab {
        pub(super) fn persistent(&mut self) -> Result<()> {
            self.ready()?;
            // The private persistent session consumes this ledger's authority.
            // No legacy operation may resume even if the session fails.
            self.blocked = true;
            super::live::session(&mut self.vm, self.ram.as_mut().unwrap())
        }

        pub(super) fn new(n: u32) -> Result<Self> {
            let vm = WhpxVm::create_live(
                &VmConfig::new()
                    .with_processor_count(n)
                    .with_local_apic(false),
            )?;
            let lab = Self {
                vm,
                ram: Some(HostAllocation::new(SIZE)?),
                ledger: Ledger::new(),
                blocked: false,
            };
            let image = guest::build_guest_ram();
            assert!(image.len() <= BOOT);
            // SAFETY: private initial allocation, no GPA mappings yet.
            unsafe {
                ptr::copy_nonoverlapping(image.as_ptr(), lab.base(), image.len());
            }
            let partition = lab.vm.partition()?;
            let _barrier = partition.acquire_exclusive_execution();
            lab.map(0, DATA, MemoryFlags::READ_WRITE_EXECUTE)?;
            lab.map(DATA, END - DATA, MemoryFlags::READ_WRITE)?;
            drop(_barrier);
            Ok(lab)
        }

        fn base(&self) -> *mut u8 {
            self.ram.as_ref().unwrap().as_ptr()
        }

        fn ready(&self) -> Result<()> {
            let part = self.vm.partition()?;
            if self.blocked
                || self.vm.aperture_issued.get()
                || Arc::strong_count(part) != 1
                || part
                    .generations
                    .lock()
                    .map_err(|_| Error::invalid_config("VP state poisoned"))?
                    .iter()
                    .any(|value| value & 1 != 0)
            {
                return Err(Error::invalid_config("diagnostic partition not parked"));
            }
            Ok(())
        }

        fn map(&self, gpa: u64, len: u64, flags: MemoryFlags) -> Result<()> {
            // SAFETY: private callers hold the execution barrier and supply
            // committed, validated spans within the same live reservation.
            unsafe {
                WHvMapGpaRange(
                    self.vm.partition()?.handle(),
                    self.base().add(gpa as usize).cast(),
                    gpa,
                    len,
                    map_flags(flags),
                )
            }
            .map_err(|e| hypervisor_call("WHvMapGpaRange", e))
        }

        pub(super) fn select(&mut self, gpa: u64, len: u64) -> Result<()> {
            self.ready()?;
            let r = self.ledger.expect(gpa, len, Page::Mapped)?;
            self.ledger.state[r].fill(Page::Eligible);
            Ok(())
        }

        pub(super) fn change(
            &mut self,
            gpa: u64,
            len: u64,
            restore: bool,
            fail: Fail,
        ) -> Result<()> {
            self.ready()?;
            let from = if restore { Page::Hole } else { Page::Eligible };
            let range = self.ledger.expect(gpa, len, from)?;
            let part = self.vm.partition()?;
            let _guard = part.acquire_exclusive_execution();
            self.blocked = true;
            self.ledger.state[range.clone()].fill(Page::Changing);
            // No early return after an uncertain native failure can reopen
            // access. The allocation stays owned until partition deletion.
            let addr = self.base().wrapping_add(gpa as usize).cast::<c_void>();
            let decommit = || {
                // SAFETY: invoked only after successful unmap or before any
                // remap, on a committed subrange of our reservation.
                unsafe { VirtualFree(addr, len as usize, MEM_DECOMMIT) }
                    .map_err(|e| Error::InvalidState(format!("decommit: {e}")))
            };
            let next = if restore {
                let committed = if fail == Fail::Commit {
                    ptr::null_mut()
                } else {
                    // SAFETY: this validated span is reserved and unreachable.
                    unsafe { VirtualAlloc(Some(addr), len as usize, MEM_COMMIT, PAGE_READWRITE) }
                };
                if committed.is_null() {
                    from
                } else if committed != addr {
                    return Err(Error::invalid_config("wrong recommit address"));
                } else {
                    // SAFETY: all bytes are privately committed and unmapped.
                    unsafe {
                        ptr::write_bytes(addr.cast::<u8>(), 0, len as usize);
                    }
                    if fail == Fail::Remap {
                        decommit()?;
                        from
                    } else {
                        self.map(gpa, len, MemoryFlags::READ_WRITE)?;
                        self.ledger.restored += len;
                        Page::Mapped
                    }
                }
            } else if fail == Fail::Unmap {
                from
            } else {
                // SAFETY: the whole span is mapped, all worker scopes have
                // joined and the partition write permit prevents execution.
                unsafe { WHvUnmapGpaRange(part.handle(), gpa, len) }
                    .map_err(|e| hypervisor_call("WHvUnmapGpaRange", e))?;
                if fail == Fail::Rollback {
                    return Err(Error::invalid_config("injected rollback failure"));
                }
                if fail == Fail::Decommit {
                    self.map(gpa, len, MemoryFlags::READ_WRITE)?;
                    from
                } else {
                    decommit()?;
                    self.ledger.released += len;
                    Page::Hole
                }
            };
            self.ledger.state[range].fill(next);
            self.blocked = false;
            if next == from {
                return Err(Error::InvalidState(
                    "transition rolled back or allocation failed".into(),
                ));
            }
            Ok(())
        }

        pub(super) fn reclaim(&mut self, gpa: u64, len: u64) -> Result<()> {
            self.change(gpa, len, false, Fail::None)
        }
        pub(super) fn restore(&mut self, gpa: u64, len: u64) -> Result<()> {
            self.change(gpa, len, true, Fail::None)
        }

        pub(super) fn counts(&self) -> (u64, u64, usize) {
            (
                self.ledger.released,
                self.ledger.restored,
                self.ledger.runs(),
            )
        }

        pub(super) fn reset(self) -> Result<Self> {
            self.ready()?;
            // A diagnostic reset is a cold partition replacement, never
            // a ledger clear over the old mappings.
            let count = self.vm.count;
            drop(self);
            Self::new(count)
        }

        // Read the test page on every VP and stop at OUT, or verify a native
        // memory exit. No guest code can run while a transition is in flight.
        pub(super) fn exercise(
            &mut self,
            expected: std::result::Result<u32, MemoryAccessType>,
        ) -> Result<()> {
            self.ready()?;
            let target = DATA + GPA_PAGE_SIZE;
            // mov eax,[absolute disp32]; out 0xe9,al; jmp $
            let mut code = [0x8b, 4, 0x25, 0, 0, 0, 0, 0xe6, 0xe9, 0xeb, 0xfe];
            if expected == Err(MemoryAccessType::Write) {
                code[0] = 0x89; // mov [absolute disp32],eax
            }
            code[3..7].copy_from_slice(&(target as u32).to_le_bytes());
            // SAFETY: the excluded boot region is always committed and the
            // prior scope has joined. No user-supplied code or addresses.
            unsafe {
                ptr::copy_nonoverlapping(
                    code.as_ptr(),
                    self.base().add(guest::CODE_GPA.raw() as usize),
                    code.len(),
                );
            }
            self.vm.with_vcpu_workers(
                |_| guest::initial_registers(),
                |workers| {
                    let deadline = Instant::now() + Duration::from_secs(3);
                    for w in workers.iter_mut() {
                        let write = if expected == Err(MemoryAccessType::Execute) {
                            vec![RegisterAssignment::scalar64(RegisterName::Rip, target)]
                        } else {
                            vec![]
                        };
                        w.start(write, vec![])?;
                    }
                    for w in workers.iter_mut() {
                        let (exit, _) = w.wait(deadline)?;
                        match (&exit, expected) {
                            (ExitReason::MemoryAccess(m), Err(kind))
                                if m.gpa.raw() == target && m.access == kind => {}
                            (ExitReason::IoPort(io), Ok(word))
                                if io.port == 0xe9 && io.rax == u64::from(word) => {}
                            _ => panic!("VP {} expected {expected:?}, got {exit:?}", w.index()),
                        }
                    }
                    if expected.is_ok() {
                        for w in workers.iter_mut() {
                            w.start(
                                vec![RegisterAssignment::scalar64(
                                    RegisterName::Rip,
                                    guest::CODE_GPA.raw() + 9,
                                )],
                                vec![],
                            )?;
                        }
                        // Require all spinning runs to remain outstanding before
                        // cancellation. Drop also joins on timeout and unwind.
                        std::thread::sleep(Duration::from_millis(2));
                        for w in workers.iter_mut() {
                            assert_eq!(w.cancel_and_wait(deadline)?.0, ExitReason::Canceled);
                        }
                    }
                    Ok(())
                },
            )?;
            self.ready()
        }

        pub(super) fn sample(&self, gpa: u64, len: u64, phase: &str) -> usize {
            self.ready().unwrap();
            let pages = self.ledger.span(gpa, len).unwrap();
            let mut valid = 0;
            let mut committed = 0;
            let mut regions = 0;
            let mut cursor = 0usize;
            let mut entries = [PSAPI_WORKING_SET_EX_INFORMATION::default(); 256];
            // SAFETY: current process pseudo-handle; query buffers are exact
            // struct sizes. Addresses are queried only, never dereferenced.
            unsafe {
                let process = GetCurrentProcess();
                while cursor < SIZE {
                    let mut info = MEMORY_BASIC_INFORMATION::default();
                    let addr = self.base().wrapping_add(cursor).cast();
                    assert_ne!(
                        VirtualQuery(Some(addr), &mut info, size_of::<MEMORY_BASIC_INFORMATION>()),
                        0
                    );
                    assert_eq!(info.AllocationBase, self.base().cast());
                    assert_eq!(info.BaseAddress, addr);
                    assert!(info.RegionSize > 0 && info.RegionSize <= SIZE - cursor);
                    let live = info.State == MEM_COMMIT;
                    assert!(live || info.State == MEM_RESERVE);
                    for page in &self.ledger.state[cursor / PAGE..(cursor + info.RegionSize) / PAGE]
                    {
                        assert_eq!(live, *page != Page::Hole);
                    }
                    if live {
                        committed += info.RegionSize;
                    }
                    regions += 1;
                    cursor += info.RegionSize;
                }
                for start in (pages.start..pages.end).step_by(entries.len()) {
                    let n = (pages.end - start).min(entries.len());
                    for (i, e) in entries[..n].iter_mut().enumerate() {
                        e.VirtualAddress = self.base().wrapping_add((start + i) * PAGE).cast();
                    }
                    QueryWorkingSetEx(
                        process,
                        entries.as_mut_ptr().cast(),
                        std::mem::size_of_val(&entries[..n]) as u32,
                    )
                    .unwrap();
                    valid += entries[..n]
                        .iter()
                        .filter(|e| e.VirtualAttributes.Flags & 1 != 0)
                        .count();
                }
                let mut pm = PROCESS_MEMORY_COUNTERS_EX::default();
                let cb = size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
                GetProcessMemoryInfo(process, ptr::addr_of_mut!(pm).cast(), cb).unwrap();
                let (released, restored, runs) = self.counts();
                let metadata = size_of::<Ledger>() + std::mem::size_of_val(&*self.ledger.state);
                eprintln!(
                    "phase={phase} reserved={cursor} committed={committed} private={} ws={} \
                     resident={valid}/{} mapped_runs={runs} va_runs={regions} \
                     metadata={metadata} released={released} restored={restored}",
                    pm.PrivateUsage,
                    pm.WorkingSetSize,
                    pages.len()
                );
            }
            valid
        }
    }

    impl GuestMemoryIo for Lab {
        fn read_guest(&self, gpa: GuestAddress, out: &mut [u8]) -> Result<()> {
            self.ready()?;
            self.ledger.accessible(gpa.raw(), out.len())?;
            // SAFETY: private reservation never escapes. Every page is
            // committed, all VPs joined, and transitions require &mut self.
            unsafe {
                ptr::copy_nonoverlapping(
                    self.base().add(gpa.raw() as usize),
                    out.as_mut_ptr(),
                    out.len(),
                );
            }
            Ok(())
        }
        fn write_guest(&self, gpa: GuestAddress, input: &[u8]) -> Result<()> {
            self.ready()?;
            self.ledger.accessible(gpa.raw(), input.len())?;
            // SAFETY: same exclusion as read_guest. The lab is !Sync and
            // neither source nor destination can alias the private backing.
            unsafe {
                ptr::copy_nonoverlapping(
                    input.as_ptr(),
                    self.base().add(gpa.raw() as usize),
                    input.len(),
                );
            }
            Ok(())
        }
    }

    impl Drop for Lab {
        fn drop(&mut self) {
            // Delete the entire private partition before freeing ANY backing,
            // even after failed rollback. Never unmap across a known hole.
            let part = self.vm.partition.take().expect("private partition");
            if Arc::strong_count(&part) != 1 || part.delete().is_err() {
                // No safe proof the hypervisor released it. Quarantine until
                // the test process exits rather than leave a dangling GPA.
                std::mem::forget(self.ram.take());
                if !std::thread::panicking() {
                    panic!("partition teardown failed; backing quarantined");
                }
            }
        }
    }
}
use owner::Lab;

#[test]
fn page_ranges_are_checked_before_access() {
    let mut ledger = Ledger::new();
    for (start, len) in [
        (DATA, 0),
        (DATA + 1, 4096),
        (DATA, 4095),
        (0, 4096),
        (END, 4096),
        (END - 4096, 8192),
        (u64::MAX - 4095, 4096),
        (DATA, u64::MAX),
        (0xd8000000, 4096),
        (0xde000000, 4096),
    ] {
        assert!(ledger.expect(start, len, Page::Mapped).is_err());
    }
    let r = ledger.expect(DATA + 4096, 4096, Page::Mapped).unwrap();
    for state in [Page::Changing, Page::Hole, Page::Excluded] {
        ledger.state[r.clone()].fill(state);
        assert!(ledger.accessible(DATA + 4095, 4098).is_err());
        assert!(ledger.expect(DATA, 8192, Page::Mapped).is_err());
        assert!(ledger.accessible(DATA, 4096).is_ok());
    }
}

fn hardware() -> Option<std::sync::MutexGuard<'static, ()>> {
    let guard = super::APERTURE_TEST_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if !crate::WhpxHypervisor::new().probe().available {
        eprintln!("SKIPPED: WHPX unavailable");
        return None;
    }
    Some(guard)
}

#[test]
fn joined_vps_observe_holes_zeroes_and_original_nx() {
    let Some(_lock) = hardware() else { return };
    let gpa = DATA + 4096;
    let addr = GuestAddress::new(gpa);
    for n in [1, 2, 4] {
        let mut lab = Lab::new(n).unwrap();
        for cycle in 0..3 {
            lab.write_guest(addr, &[0x57; 4096]).unwrap();
            lab.write_guest(GuestAddress::new(gpa - 1), &[0x33])
                .unwrap();
            lab.write_guest(GuestAddress::new(gpa + 4096), &[0x44])
                .unwrap();
            lab.exercise(Ok(0x57575757)).unwrap();
            assert!(lab.reclaim(gpa, 4096).is_err());
            lab.select(gpa, 4096).unwrap();
            assert!(lab.select(gpa - 4096, 8192).is_err());
            lab.reclaim(gpa, 4096).unwrap();
            assert!(lab.reclaim(gpa, 4096).is_err());
            lab.exercise(Err(MemoryAccessType::Read)).unwrap();
            lab.exercise(Err(MemoryAccessType::Write)).unwrap();
            let mut untouched = [7; 4098];
            assert!(lab
                .read_guest(GuestAddress::new(gpa - 1), &mut untouched)
                .is_err());
            assert_eq!(untouched, [7; 4098]);
            assert!(lab
                .write_guest(GuestAddress::new(gpa - 1), &untouched)
                .is_err());
            lab.restore(gpa, 4096).unwrap();
            assert!(lab.restore(gpa, 4096).is_err());
            lab.read_guest(GuestAddress::new(gpa - 1), &mut untouched)
                .unwrap();
            assert_eq!((untouched[0], untouched[4097]), (0x33, 0x44));
            assert!(untouched[1..4097].iter().all(|b| *b == 0));
            lab.exercise(Ok(0)).unwrap();
            lab.exercise(Err(MemoryAccessType::Execute)).unwrap();
            eprintln!(
                "vps={n} cycle={cycle} joined, read/write denied, zero restored, NX retained"
            );
        }
    }
}

#[test]
fn failures_roll_back_or_quarantine() {
    let Some(_lock) = hardware() else { return };
    let mut lab = Lab::new(1).unwrap();
    let addr = GuestAddress::new(DATA);
    lab.write_guest(addr, &[0xaa]).unwrap();
    lab.select(DATA, 8192).unwrap();
    for fail in [Fail::Unmap, Fail::Decommit] {
        assert!(lab.change(DATA, 8192, false, fail).is_err());
        let mut b = [0];
        lab.read_guest(addr, &mut b).unwrap();
        assert_eq!(b, [0xaa]);
        assert_eq!(lab.counts(), (0, 0, 2));
    }
    lab.reclaim(DATA, 8192).unwrap();
    for fail in [Fail::Commit, Fail::Remap] {
        assert!(lab.change(DATA, 8192, true, fail).is_err());
        assert!(lab.read_guest(addr, &mut [0]).is_err());
        assert_eq!(lab.sample(DATA, 8192, "rollback"), 0);
        assert_eq!(lab.counts(), (8192, 0, 2));
    }
    lab.restore(DATA, 8192).unwrap();
    lab.select(DATA, 8192).unwrap();
    assert!(lab.change(DATA, 8192, false, Fail::Rollback).is_err());
    assert!(lab.exercise(Ok(0)).is_err());
    assert!(lab
        .read_guest(GuestAddress::new(END - 1), &mut [0])
        .is_err());
    assert!(lab.reset().is_err());
}

#[test]
fn fragmented_reset_and_teardown() {
    let Some(_lock) = hardware() else { return };
    let mut lab = Lab::new(1).unwrap();
    let holes = [DATA, DATA + 8192, DATA + 16384, END - 4096];
    for gpa in holes {
        lab.select(gpa, 4096).unwrap();
        lab.reclaim(gpa, 4096).unwrap();
    }
    assert!(lab.restore(DATA, 12288).is_err());
    assert_eq!(lab.counts(), (16384, 0, 4));
    assert_eq!(lab.sample(DATA, 4096, "fragmented"), 0);
    lab.restore(DATA + 8192, 4096).unwrap();
    assert_eq!(lab.counts(), (16384, 4096, 3));
    let mut lab = lab.reset().unwrap();
    assert_eq!(lab.counts(), (0, 0, 2));
    lab.exercise(Ok(0)).unwrap();
    lab.select(END - 4096, 4096).unwrap();
    lab.reclaim(END - 4096, 4096).unwrap();
    // Drop with the last page still absent.
}

#[test]
fn measure_backing_release() {
    let Some(_lock) = hardware() else { return };
    let mut lab = Lab::new(1).unwrap();
    let start = DATA + 8 * MIB as u64;
    let mut chunk = [0x57u8; PAGE];
    for bytes in [PAGE, 32 * MIB, 48 * MIB] {
        let len = bytes as u64;
        let addr = GuestAddress::new;
        chunk.fill(0x57);
        for gpa in (start - 4096..start + len + 4096).step_by(PAGE) {
            lab.write_guest(addr(gpa), &chunk).unwrap();
        }
        lab.select(start, len).unwrap();
        let before = lab.sample(start, len, "before");
        let timer = Instant::now();
        lab.reclaim(start, len).unwrap();
        let reclaim = timer.elapsed();
        assert_eq!(lab.sample(start, len, "hole"), 0);
        let timer = Instant::now();
        lab.restore(start, len).unwrap();
        let restore = timer.elapsed();
        let after = lab.sample(start, len, "restored");
        eprintln!(
            "bytes={bytes} reclaim_us={} restore_us={}",
            reclaim.as_micros(),
            restore.as_micros()
        );
        assert!(before > 0 && after > 0);
        for gpa in (start..start + len).step_by(PAGE) {
            lab.read_guest(addr(gpa), &mut chunk).unwrap();
            assert!(chunk.iter().all(|byte| *byte == 0));
        }
        for gpa in [start - 4096, start + len] {
            lab.read_guest(addr(gpa), &mut chunk).unwrap();
            assert_eq!(chunk, [0x57; PAGE]);
        }
    }
}
