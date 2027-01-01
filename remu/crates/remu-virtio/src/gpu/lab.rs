//! Synthetic split queue with a fixed RAM map. The only constructor that
//! installs the 3D processor is private to this module. No VM can select it.
use super::*;
use remu_gpu::{
    experimental::{aperture, asg, Dma, Gpu3d, CONTEXT_INIT, RESOURCE_BLOB, VIRGL},
    TestDisplay,
};
use std::cell::RefCell;

const TABLE: u64 = 0x1000;
const AVAIL: u64 = 0x2000;
const USED: u64 = 0x3000;
const REQUEST: u64 = 0x4000;
const RESPONSE: u64 = 0x6000;
const BACKING: u64 = 0x10000;
const END: u64 = 0x30000;
const SIZE: u16 = 8;
type Check<T> = std::result::Result<T, String>;

pub(super) fn valid_descriptor(d: &Descriptor, outputs: &[Descriptor]) -> bool {
    let write = d.flags.contains(DescriptorFlags::WRITE);
    let start = d.address.raw();
    let Some(end) = start.checked_add(d.length as u64) else {
        return false;
    };
    if d.length == 0 || d.flags.bits() & !3 != 0 {
        return false;
    }
    if write {
        start >= RESPONSE
            && end <= BACKING
            && outputs
                .iter()
                .all(|o| end <= o.address.raw() || start >= o.address.raw() + o.length as u64)
    } else {
        outputs.is_empty() && start >= REQUEST && end <= RESPONSE
    }
}

pub(super) struct Ram<'a>(pub &'a dyn GuestMemory);
impl Dma for Ram<'_> {
    fn contains(&self, gpa: u64, len: usize) -> bool {
        gpa >= BACKING && gpa.checked_add(len as u64).is_some_and(|end| end <= END)
    }
    fn read(&self, gpa: u64, data: &mut [u8]) -> bool {
        self.contains(gpa, data.len()) && self.0.read_guest(GuestAddress::new(gpa), data).is_ok()
    }
    fn write(&self, gpa: u64, data: &[u8]) -> bool {
        self.contains(gpa, data.len()) && self.0.write_guest(GuestAddress::new(gpa), data).is_ok()
    }
}

struct Memory(RefCell<Vec<u8>>);
fn range(addr: GuestAddress, len: usize) -> Result<std::ops::Range<usize>> {
    let end = addr
        .raw()
        .checked_add(len as u64)
        .filter(|&n| n <= END)
        .ok_or(Error::UnmappedGuestMemory {
            gpa: addr,
            size: len as u64,
        })?;
    Ok(addr.raw() as usize..end as usize)
}
impl GuestMemory for Memory {
    fn read_guest(&self, gpa: GuestAddress, data: &mut [u8]) -> Result<()> {
        data.copy_from_slice(&self.0.borrow()[range(gpa, data.len())?]);
        Ok(())
    }
    fn write_guest(&self, gpa: GuestAddress, data: &[u8]) -> Result<()> {
        self.0.borrow_mut()[range(gpa, data.len())?].copy_from_slice(data);
        Ok(())
    }
}
pub(super) struct Deferred {
    pub head: u16,
    pub writable: Vec<Descriptor>,
    pub response: Vec<u8>,
    pub _pins: Vec<remu_core::DmaPin>,
}
impl VirtioGpu {
    /// Call from the owner event loop, independent of any new guest kick.
    pub(super) fn poll_deferred(
        &mut self,
        memory: &dyn GuestMemory,
        now: std::time::Instant,
    ) -> Result<bool> {
        let Some(s) = self.lab.as_mut() else {
            return Ok(false);
        };
        if !s.ready(now) {
            if let Some(err) = s.failure() {
                if !self.needs_reset {
                    eprintln!("[gpu-lab] FATAL in poll_deferred: {err}");
                }
                self.needs_reset = true;
            }
            return Ok(false);
        }
        let Some(done) = self.deferred.take() else {
            if let Some(flag) = &self.deferred_signal {
                flag.store(false, std::sync::atomic::Ordering::Release);
            }
            return Ok(false);
        };
        if let Some(flag) = &self.deferred_signal {
            flag.store(false, std::sync::atomic::Ordering::Release);
        }
        let publish = write_response(memory, &done.writable, &done.response)
            .and_then(|len| self.control.add_used(memory, done.head, len));
        if publish.is_err() {
            self.needs_reset = true;
            self.control_errors = self.control_errors.saturating_add(1)
        }
        publish.map(|_| true)
    }
}
struct Harness {
    gpu: VirtioGpu,
    mem: Memory,
    idx: u16,
}
impl Harness {
    fn new(session: Gpu3d) -> Result<Self> {
        let mut gpu = VirtioGpu::new(Box::new(TestDisplay::new()));
        gpu.lab = Some(Box::new(session));
        let mut h = Self {
            gpu,
            mem: Memory(RefCell::new(vec![0; END as usize])),
            idx: 0,
        };
        h.configure()?;
        Ok(h)
    }
    fn configure(&mut self) -> Result<()> {
        self.gpu
            .lab
            .as_mut()
            .ok_or_else(|| Error::invalid_config("missing lab"))?
            .select_lab_features(VIRGL | CONTEXT_INIT | RESOURCE_BLOB)
            .map_err(Error::invalid_config)?;
        self.idx = 0;
        self.mem.0.borrow_mut().fill(0);
        let q = &mut self.gpu.control;
        q.set_size(SIZE)?;
        q.set_descriptor_table(GuestAddress::new(TABLE))?;
        q.set_driver_ring(GuestAddress::new(AVAIL))?;
        q.set_device_ring(GuestAddress::new(USED))?;
        q.set_ready(true)
    }
    fn descriptor(&self, index: u16, addr: u64, len: u32, flags: u16) -> Result<()> {
        let mut d = [0; 16];
        d[..8].copy_from_slice(&addr.to_le_bytes());
        d[8..12].copy_from_slice(&len.to_le_bytes());
        d[12..14].copy_from_slice(&flags.to_le_bytes());
        d[14..].copy_from_slice(&(index + 1).to_le_bytes());
        self.mem
            .write_guest(GuestAddress::new(TABLE + 16 * index as u64), &d)
    }
    fn notify(&mut self) -> Result<Vec<u8>> {
        let slot = (self.idx % SIZE) as u64;
        self.idx = self.idx.wrapping_add(1);
        // Every available entry points to descriptor zero.
        self.mem
            .write_guest(GuestAddress::new(AVAIL + 2), &self.idx.to_le_bytes())?;
        if !self.gpu.handle_notify(0, &self.mem)? {
            // Only the standalone harness waits here. Device dispatch and
            // completion polling each return without waiting for callbacks.
            while !self
                .gpu
                .poll_deferred(&self.mem, std::time::Instant::now())?
            {
                if self.gpu.needs_reset || self.gpu.deferred.is_none() {
                    return Err(Error::invalid_config("queue stalled or renderer failed"));
                }
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
        }
        let mut idx = [0; 2];
        self.mem.read_guest(GuestAddress::new(USED + 2), &mut idx)?;
        let mut len = [0; 4];
        self.mem
            .read_guest(GuestAddress::new(USED + 8 + 8 * slot), &mut len)?;
        let n = u32::from_le_bytes(len) as usize;
        if u16::from_le_bytes(idx) != self.idx || n > 512 {
            return Err(Error::invalid_config("bad used ring"));
        }
        let mut result = vec![0; n];
        self.mem
            .read_guest(GuestAddress::new(RESPONSE), &mut result)?;
        Ok(result)
    }
    fn submit(&mut self, cmd: &[u8]) -> Result<Vec<u8>> {
        self.mem.write_guest(GuestAddress::new(REQUEST), cmd)?;
        self.descriptor(0, REQUEST, 12, 1)?;
        self.descriptor(1, REQUEST + 12, cmd.len() as u32 - 12, 1)?;
        self.descriptor(2, RESPONSE, 16, 3)?;
        self.descriptor(3, RESPONSE + 16, 496, 2)?;
        self.notify()
    }
    fn check(&mut self, cmd: &[u8], expected: u32, len: usize) -> Check<Vec<u8>> {
        let result = self.submit(cmd);
        if let Some(e) = self.gpu.lab.as_ref().and_then(|s| s.failure()) {
            return Err(e.into());
        }
        let r = result.map_err(|e| e.to_string())?;
        if r.len() != len || r.get(..4) != Some(&expected.to_le_bytes()) || r[4..24] != cmd[4..24] {
            return Err(format!(
                "controlq op {:02x?} expected {expected:#x}/{len}, got {r:02x?}",
                &cmd[..4]
            ));
        }
        Ok(r)
    }
}

fn packet(op: u32, ctx: u32, args: &[u32]) -> Vec<u8> {
    [op, 0, 0, 0, ctx, 0]
        .iter()
        .chain(args)
        .flat_map(|w| w.to_le_bytes())
        .collect()
}
fn context(id: u32) -> Vec<u8> {
    let mut c = packet(0x200, id, &[4, 3]);
    c.extend_from_slice(b"remu");
    c.resize(96, 0);
    c
}
fn texture() -> Vec<u8> {
    packet(0x204, 0, &[2, 2, 67, 2, 64, 64, 1, 1, 0, 0, 0, 0])
}
fn transfer(op: u32) -> Vec<u8> {
    let mut c = packet(op, 1, &[0, 0, 0, 64, 64, 1, 4, 0, 2, 0, 256, 16384]);
    c[4] = 1;
    c[8..16].copy_from_slice(&(0x100000000u64 + op as u64).to_le_bytes());
    c
}
fn backing() -> Vec<u8> {
    packet(
        0x106,
        0,
        &[2, 2, BACKING as u32, 0, 4100, 0, 0x14000, 0, 12288, 0],
    )
}

/// Exercise the real VirtioGpu split control queue against a synchronous
/// renderer. No Android image, guest mappings or feature advertisement.
pub fn verify_3d(session: Gpu3d) -> Check<()> {
    let mut h = Harness::new(session).map_err(|e| e.to_string())?;
    verify_textures(&mut h)
}
fn verify_textures(h: &mut Harness) -> Check<()> {
    for (i, (id, size)) in [(3, 120), (8, 16), (9, 16)].into_iter().enumerate() {
        let info = h.check(&packet(0x108, 0, &[i as u32, 0]), 0x1102, 40)?;
        let expected = [id, 0u32, size, 0]
            .into_iter()
            .flat_map(u32::to_le_bytes)
            .collect::<Vec<_>>();
        if info[24..] != expected {
            return Err("capset metadata mismatch".into());
        }
        let data = h.check(&packet(0x109, 0, &[id, 0]), 0x1103, 24 + size as usize)?;
        if data[24..28] != 1u32.to_le_bytes() {
            return Err("capset payload mismatch".into());
        }
    }
    h.check(&packet(0x109, 0, &[3, 1]), 0x1205, 24)?;
    h.check(&packet(0x201, 99, &[]), 0x1204, 24)?;
    h.check(&packet(0x102, 0, &[2, 0]), 0x1203, 24)?;
    h.check(&texture()[..71], 0x1205, 24)?;
    println!("controlq: capsets 3/8/9, invalid version, missing IDs and malformed create checked");
    for cycle in 0..3 {
        h.check(&context(1), 0x1100, 24)?;
        h.check(&context(1), 0x1204, 24)?;
        h.check(&texture(), 0x1100, 24)?;
        h.check(&texture(), 0x1203, 24)?;
        h.check(&backing(), 0x1100, 24)?;
        h.check(&packet(0x202, 1, &[2, 0]), 0x1100, 24)?;
        let pattern: Vec<u8> = (0..16384).map(|i| (i ^ (i >> 8) ^ cycle) as u8).collect();
        let ram = Ram(&h.mem);
        if !ram.write(BACKING + 4, &pattern[..4096]) || !ram.write(0x14000, &pattern[4096..]) {
            return Err("DMA write".into());
        }
        h.check(&transfer(0x205), 0x1100, 24)?;
        h.mem.0.borrow_mut()[BACKING as usize..].fill(0);
        h.check(&transfer(0x206), 0x1100, 24)?;
        {
            let bytes = h.mem.0.borrow();
            if bytes[0x10004..0x11004] != pattern[..4096]
                || bytes[0x14000..0x17000] != pattern[4096..]
            {
                return Err("3D split DMA pixel verification failed".into());
            }
        }
        if cycle != 1 {
            h.check(&packet(0x203, 1, &[2, 0]), 0x1100, 24)?;
            h.check(&packet(0x107, 0, &[2, 0]), 0x1100, 24)?;
            h.check(&packet(0x102, 0, &[2, 0]), 0x1100, 24)?;
            h.check(&packet(0x201, 1, &[]), 0x1100, 24)?;
        }
        h.gpu.set_status(0).map_err(|e| e.to_string())?;
        if h.gpu.control.ready() || h.gpu.lab.as_ref().map(|s| s.live()) != Some((0, 0)) {
            return Err("reset left live state".into());
        }
        h.configure().map_err(|e| e.to_string())?;
        h.check(&packet(0x201, 1, &[]), 0x1204, 24)?;
        h.check(&packet(0x102, 0, &[2, 0]), 0x1203, 24)?;
        println!("controlq epoch {}: 16384 RGBA bytes matched, 2 global fences, reset clean (live reset={})",cycle+1,cycle==1);
    }
    Ok(())
}

fn ring(id: u32, size: u32) -> Vec<u8> {
    packet(0x10c, 1, &[id, 2, 1, 0, 0, 0, size, 0])
}
fn map(id: u32, offset: u64) -> Vec<u8> {
    packet(0x208, 0, &[id, 0, offset as u32, (offset >> 32) as u32])
}
fn submit_asg(op: u32) -> Vec<u8> {
    let mut cmd = packet(0x207, 1, &[8, 0, op, 2]);
    cmd[4] = 3;
    cmd[8] = 42; // same guest ID in distinct contexts/timelines
    cmd[20] = u8::from(op == 0x1002);
    cmd
}

/// Run the control queue against a worker-local WHPX partition and native ASG.
pub fn verify_shared(session: Gpu3d) -> Check<()> {
    let mut h = Harness::new(session).map_err(|e| e.to_string())?;
    verify_textures(&mut h)?;
    if h.gpu.shared_memory(1) != Some((aperture::BASE, aperture::LENGTH))
        || h.gpu.shared_memory(0).is_some()
    {
        return Err("invalid region 1".into());
    }
    // Linux GET_CAPS copies min(user size, capset max) to userspace.
    let reply = h.check(&packet(0x109, 0, &[3, 0]), 0x1103, 144)?;
    let prefix: &[u8; 112] = reply[24..136].try_into().map_err(|_| "Vulkan prefix")?;
    for (offset, expected) in [(0, 1u32), (4, asg::RING), (8, asg::BUFFER), (20, 4096)] {
        if prefix[offset..offset + 4] != expected.to_le_bytes() {
            return Err("incompatible Vulkan ASG prefix".into());
        }
    }
    for live in [false, true] {
        h.check(&context(1), 0x1100, 24)?;
        h.check(&ring(2, asg::SIZE as u32), 0x1100, 24)?;
        h.check(&packet(0x202, 1, &[2, 0]), 0x1100, 24)?;
        let info = h.check(&map(2, 4096), 0x1106, 32)?;
        if info[24..] != 1u64.to_le_bytes() {
            return Err("wrong cache type".into());
        }
        h.check(&map(2, 4096), 0x1205, 24)?;
        h.check(&submit_asg(0x1002), 0x1205, 24)?;
        h.check(&submit_asg(0x1001), 0x1100, 24)?;
        h.check(&submit_asg(0x1002), 0x1100, 24)?;
        h.check(&submit_asg(0x1002), 0x1100, 24)?;
        // Verify concurrent outstanding fences across global, ring 0, and ring 1.
        {
            let lab = h.gpu.lab.as_mut().ok_or("missing lab")?;
            let fg = lab.issue_fence(None)?;
            let fr0 = lab.issue_guest_fence(1, 0)?;
            let fr1 = lab.issue_guest_fence(1, 1)?;
            let mut remaining = vec![fg, fr0, fr1];
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
            while !remaining.is_empty() {
                let done = lab.poll_fences(std::time::Instant::now());
                remaining.retain(|k| !done.contains(k));
                if let Some(err) = lab.failure() {
                    return Err(err.into());
                }
                if std::time::Instant::now() > deadline {
                    return Err("concurrent multi-fence completion timeout".into());
                }
                if !remaining.is_empty() {
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
            }
            if lab.pending_fences() != 0 {
                return Err("pending fences leaked after completion".into());
            }
        }
        println!(
            "ASG fences: 2 sequential pings + 3 concurrent fences (global/ring0/ring1) verified"
        );
        if !live {
            h.check(&packet(0x209, 0, &[2, 0]), 0x1100, 24)?;
            h.check(&packet(0x209, 0, &[2, 0]), 0x1205, 24)?;
            h.check(&packet(0x203, 1, &[2, 0]), 0x1100, 24)?;
            h.check(&packet(0x102, 0, &[2, 0]), 0x1100, 24)?;
            h.check(&packet(0x201, 1, &[]), 0x1100, 24)?;
        }
        h.gpu.reset();
        if let Some(e) = h.gpu.lab.as_ref().and_then(|s| s.failure()) {
            return Err(e.into());
        }
        h.configure().map_err(|e| e.to_string())?;
        h.check(&map(2, 4096), 0x1203, 24)?;
        println!("blob/ASG reset verified (live={live})");
    }
    Ok(())
}

#[cfg(test)]
mod tests;
#[cfg(test)]
pub(super) use tests::mock_session;
