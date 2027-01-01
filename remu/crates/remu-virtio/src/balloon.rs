//! Traditional balloon (virtio section 5.5), synthetic RAM only.
//! Transport storage lives below FIRST. The disjoint data pool is never
//! exposed as a GuestMemory object. Ownership alone grants no DMA rights.

pub mod policy;
pub use policy::{BalloonPolicy, BalloonPolicyConfig, BalloonStatsSnapshot, PolicyDecision};

/// Virtio feature bit for the optional guest statistics queue (`stats_vq`).
pub const VIRTIO_BALLOON_F_STATS_VQ: u64 = 1 << 1;

/// Coalesced physical-page reclamation backend used by [`VirtioBalloon`].
pub trait BalloonBackend {
    /// Reclaims `[gpa, gpa + len)` (page-aligned, non-empty).
    fn apply_inflate(&mut self, gpa: u64, len: u64) -> Result<()>;
    /// Restores `[gpa, gpa + len)` with zeroed backing and original permissions.
    fn apply_deflate(&mut self, gpa: u64, len: u64) -> Result<()>;
    /// Resets backend state and reconciles ownership on device reset/teardown.
    fn reset(&mut self) -> Result<()>;
}

/// Bounded dynamic PFN ownership bitmap over a validated guest RAM range.
///
/// For 2048 MiB of RAM (`524,288` 4 KiB pages), the bitmap uses exactly 64 KiB.
/// Reserved intervals (boot data, firmware, MMIO, GPU apertures) are rejected.
pub struct DynamicPages {
    base_pfn: u32,
    page_count: u32,
    words: Box<[u64]>,
    owned_count: u32,
    reserved: Vec<(u32, u32)>,
}

impl DynamicPages {
    /// Creates an ownership tracker covering `[base_pfn, base_pfn + page_count)`.
    pub fn new(base_pfn: u32, page_count: u32, reserved_ranges: Vec<(u32, u32)>) -> Result<Self> {
        if page_count == 0 {
            return Err(Error::invalid_config("balloon page_count must be non-zero"));
        }
        base_pfn
            .checked_add(page_count)
            .ok_or_else(|| Error::invalid_config("balloon PFN range overflows u32"))?;
        let word_count = (page_count as usize).div_ceil(64);
        Ok(Self {
            base_pfn,
            page_count,
            words: vec![0u64; word_count].into_boxed_slice(),
            owned_count: 0,
            reserved: reserved_ranges,
        })
    }

    /// Number of currently owned (reclaimed) 4 KiB pages.
    pub const fn owned_count(&self) -> u32 {
        self.owned_count
    }

    fn is_reserved(&self, pfn: u32) -> bool {
        self.reserved
            .iter()
            .any(|&(start, end)| pfn >= start && pfn < end)
    }

    fn check_pfn(&self, pfn: u32) -> Result<usize> {
        let rel = pfn
            .checked_sub(self.base_pfn)
            .filter(|&r| r < self.page_count)
            .ok_or_else(invalid)?;
        if self.is_reserved(pfn) {
            return Err(invalid());
        }
        Ok(rel as usize)
    }

    fn is_owned(&self, rel: usize) -> bool {
        (self.words[rel / 64] & (1u64 << (rel % 64))) != 0
    }

    fn set_owned(&mut self, rel: usize, owned: bool) {
        let mask = 1u64 << (rel % 64);
        let was = (self.words[rel / 64] & mask) != 0;
        if was == owned {
            return;
        }
        if owned {
            self.words[rel / 64] |= mask;
            self.owned_count = self.owned_count.saturating_add(1);
        } else {
            self.words[rel / 64] &= !mask;
            self.owned_count = self.owned_count.saturating_sub(1);
        }
    }
}

/// Coalesces a sorted list of PFNs into contiguous `(gpa, byte_len)` runs.
fn coalesce_runs(pfns: &mut [u32]) -> Vec<(u64, u64)> {
    if pfns.is_empty() {
        return Vec::new();
    }
    pfns.sort_unstable();
    let mut runs = Vec::new();
    let mut start = pfns[0];
    let mut len = 1u64;
    for &pfn in &pfns[1..] {
        if u64::from(pfn) == u64::from(start) + len {
            len += 1;
        } else {
            runs.push((u64::from(start) << 12, len << 12));
            start = pfn;
            len = 1;
        }
    }
    runs.push((u64::from(start) << 12, len << 12));
    runs
}

/// Production-capable traditional virtio-balloon device (virtio 1.x section 5.5).
///
/// Advertises only `VIRTIO_F_VERSION_1 | VIRTIO_BALLOON_F_MUST_TELL_HOST`.
/// Disabled by default in ordinary Android launches.
pub struct VirtioBalloon<B> {
    queues: [VirtQueue; 3],
    backend: B,
    pages: DynamicPages,
    target: u32,
    actual: u32,
    generation: u32,
    config_dirty: bool,
    negotiated: bool,
    stats_negotiated: bool,
    stats_head: Option<u16>,
    stats_sink: Option<std::sync::Arc<std::sync::Mutex<Option<BalloonStatsSnapshot>>>>,
    stats_request: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    status: u8,
    fault: bool,
    signal: bool,
    target_signal: Option<std::sync::Arc<std::sync::atomic::AtomicU32>>,
}

impl<B: BalloonBackend> VirtioBalloon<B> {
    /// Creates a new virtio-balloon device over `pages` backed by `backend`.
    pub fn new(pages: DynamicPages, backend: B) -> Self {
        Self {
            queues: [
                VirtQueue::new(0, 128),
                VirtQueue::new(1, 128),
                VirtQueue::new(2, 16),
            ],
            backend,
            pages,
            target: 0,
            actual: 0,
            generation: 0,
            config_dirty: false,
            negotiated: false,
            stats_negotiated: false,
            stats_head: None,
            stats_sink: None,
            stats_request: None,
            status: 0,
            fault: false,
            signal: false,
            target_signal: None,
        }
    }

    /// Attaches shared telemetry storage and poll flag for `stats_vq`.
    pub fn with_stats_sink(
        mut self,
        sink: std::sync::Arc<std::sync::Mutex<Option<BalloonStatsSnapshot>>>,
        request: std::sync::Arc<std::sync::atomic::AtomicBool>,
    ) -> Self {
        self.stats_sink = Some(sink);
        self.stats_request = Some(request);
        self
    }

    /// Attaches a shared atomic target slot (`u32::MAX` = no pending change).
    /// Polled on `handle_notify` so host target changes raise `INTERRUPT_CONFIG`.
    pub fn with_target_signal(
        mut self,
        slot: std::sync::Arc<std::sync::atomic::AtomicU32>,
    ) -> Self {
        self.target_signal = Some(slot);
        self
    }

    /// Updates the host-requested balloon target (in 4 KiB pages).
    /// Returns `true` if a config-change notification should be signaled.
    pub fn set_target_pages(&mut self, target: u32) -> bool {
        if self.target == target {
            return false;
        }
        self.target = target;
        self.generation = self.generation.wrapping_add(1);
        self.config_dirty = true;
        true
    }

    /// Consumes a pending config-change notification flag.
    pub fn take_config_changed(&mut self) -> bool {
        std::mem::take(&mut self.config_dirty)
    }

    /// Currently requested target in 4 KiB pages.
    pub const fn target_pages(&self) -> u32 {
        self.target
    }

    /// Guest-reported actual balloon size in 4 KiB pages (telemetry only).
    pub const fn actual_pages(&self) -> u32 {
        self.actual
    }

    /// Authoritative count of backend-owned reclaimed 4 KiB pages.
    pub const fn owned_pages(&self) -> u32 {
        self.pages.owned_count()
    }

    fn process_queue(&mut self, index: u16, mem: &dyn GuestMemory) -> Result<bool> {
        let inflate = index == 0;
        let max_chains = usize::from(self.queues[usize::from(index)].size());
        let mut used = false;
        for _ in 0..max_chains {
            let Some(mut chain) = self.queues[usize::from(index)].pop(mem)? else {
                break;
            };
            let head = chain.head();
            let mut bytes = [0u8; 256 * 4];
            let mut len = 0usize;
            while let Some(d) = chain.next(mem)? {
                if d.flags.bits() & !DescriptorFlags::NEXT.bits() != 0 || d.length == 0 {
                    return Err(invalid());
                }
                let end = len.checked_add(d.length as usize).ok_or_else(invalid)?;
                mem.read_guest(d.address, bytes.get_mut(len..end).ok_or_else(invalid)?)?;
                len = end;
            }
            if len == 0 || !len.is_multiple_of(4) {
                return Err(invalid());
            }
            let mut pfns = Vec::with_capacity(len / 4);
            for &raw in bytes[..len].as_chunks::<4>().0 {
                let pfn = u32::from_le_bytes(raw);
                let rel = self.pages.check_pfn(pfn).map_err(|_| {
                    Error::invalid_config(format!(
                        "balloon pfn {pfn:#x} out of range or reserved (base={:#x}, count={})",
                        self.pages.base_pfn, self.pages.page_count
                    ))
                })?;
                if self.pages.is_owned(rel) == inflate {
                    return Err(Error::invalid_config(format!(
                        "balloon pfn {pfn:#x} already in state inflate={inflate}"
                    )));
                }
                if pfns.contains(&pfn) {
                    return Err(Error::invalid_config(format!(
                        "balloon duplicate pfn {pfn:#x} in chain"
                    )));
                }
                pfns.push(pfn);
            }
            let runs = coalesce_runs(&mut pfns);
            let mut applied: Vec<(u64, u64)> = Vec::with_capacity(runs.len());
            for &(gpa, byte_len) in &runs {
                let res = if inflate {
                    self.backend.apply_inflate(gpa, byte_len)
                } else {
                    self.backend.apply_deflate(gpa, byte_len)
                };
                if let Err(err) = res {
                    // Best-effort rollback of earlier applied runs in this chain.
                    if inflate {
                        for (rgpa, rlen) in applied.into_iter().rev() {
                            let _ = self.backend.apply_deflate(rgpa, rlen);
                        }
                    }
                    return Err(err);
                }
                applied.push((gpa, byte_len));
            }
            for pfn in pfns {
                let rel = self.pages.check_pfn(pfn)?;
                self.pages.set_owned(rel, inflate);
            }
            self.queues[usize::from(index)].add_used(mem, head, 0)?;
            used = true;
        }
        Ok(used && self.queues[usize::from(index)].should_notify(mem)?)
    }
}

impl<B: BalloonBackend> VirtioDevice for VirtioBalloon<B> {
    fn device_id(&self) -> u32 {
        5
    }
    fn device_features(&self) -> u64 {
        FEATURES | VIRTIO_BALLOON_F_STATS_VQ
    }
    fn queue_count(&self) -> u16 {
        3
    }
    fn queue(&mut self, index: u16) -> Option<&mut VirtQueue> {
        self.queues.get_mut(usize::from(index))
    }
    fn config_generation(&self) -> u32 {
        self.generation
    }
    fn read_config(&self, offset: u32, size: AccessSize) -> Result<u64> {
        let shift = offset.checked_mul(8).ok_or_else(invalid)?;
        let width = u32::from(size.bytes()) * 8;
        if shift > 64 - width || !shift.is_multiple_of(width) {
            return Err(invalid());
        }
        let pair = u64::from(self.target) | (u64::from(self.actual) << 32);
        Ok((pair >> shift) & (u64::MAX >> (64 - width)))
    }
    fn write_config(&mut self, offset: u32, size: AccessSize, value: u64) -> Result<()> {
        if self.fault
            || !self.negotiated
            || offset != 4
            || size != AccessSize::Dword
            || value > u64::from(self.pages.page_count)
        {
            return Err(invalid());
        }
        self.actual = value as u32;
        Ok(())
    }
    fn set_driver_features(&mut self, features: u64) -> Result<()> {
        let allowed = FEATURES | VIRTIO_BALLOON_F_STATS_VQ;
        if self.fault
            || self.negotiated
            || (features & FEATURES != FEATURES)
            || (features & !allowed != 0)
        {
            return Err(invalid());
        }
        self.stats_negotiated = features & VIRTIO_BALLOON_F_STATS_VQ != 0;
        self.negotiated = true;
        Ok(())
    }
    fn set_status(&mut self, value: u8) -> Result<()> {
        if value == 0 {
            self.reset();
            return Ok(());
        }
        if self.fault
            || value & self.status != self.status
            || (value & status::FEATURES_OK != 0 && !self.negotiated)
            || (value & status::DRIVER_OK != 0 && value & READY != READY)
        {
            return Err(invalid());
        }
        self.status = value;
        Ok(())
    }
    fn handle_notify(&mut self, index: u16, mem: &dyn GuestMemory) -> Result<bool> {
        let mut notify = false;
        if let Some(slot) = &self.target_signal {
            let next = slot.swap(u32::MAX, std::sync::atomic::Ordering::AcqRel);
            if next != u32::MAX {
                let _ = self.set_target_pages(next);
            }
        }
        if self.stats_negotiated
            && self.queues[2].ready()
            && self
                .stats_request
                .as_ref()
                .is_some_and(|r| r.swap(false, std::sync::atomic::Ordering::AcqRel))
        {
            if self.stats_head.is_none() {
                if let Ok(Some(chain)) = self.queues[2].pop(mem) {
                    self.stats_head = Some(chain.head());
                }
            }
            if let Some(head) = self.stats_head.take() {
                if self.queues[2].add_used(mem, head, 0).is_ok() {
                    notify = self.queues[2].should_notify(mem).unwrap_or(false);
                }
            }
        }
        if index == u16::MAX || self.fault || self.status != READY {
            return Ok(notify);
        }
        if index == 2 && self.stats_negotiated && self.queues[2].ready() {
            if let Ok(Some(mut chain)) = self.queues[2].pop(mem) {
                let head = chain.head();
                let mut bytes = [0u8; 16 * 10];
                let mut len = 0usize;
                while let Ok(Some(d)) = chain.next(mem) {
                    let take = (d.length as usize).min(bytes.len().saturating_sub(len));
                    if take > 0
                        && mem
                            .read_guest(d.address, &mut bytes[len..len + take])
                            .is_ok()
                    {
                        len += take;
                    }
                }
                if len >= 10 {
                    let mut snap = BalloonStatsSnapshot {
                        mem_total: 0,
                        mem_free: 0,
                        mem_available: None,
                        disk_caches: 0,
                        swap_in: 0,
                        swap_out: 0,
                        major_faults: 0,
                        minor_faults: 0,
                        updated_at: std::time::Instant::now(),
                    };
                    for chunk in bytes[..len].as_chunks::<10>().0 {
                        let tag = u16::from_le_bytes([chunk[0], chunk[1]]);
                        let val = u64::from_le_bytes([
                            chunk[2], chunk[3], chunk[4], chunk[5], chunk[6], chunk[7], chunk[8],
                            chunk[9],
                        ]);
                        match tag {
                            policy::stat_tags::SWAP_IN => snap.swap_in = val,
                            policy::stat_tags::SWAP_OUT => snap.swap_out = val,
                            policy::stat_tags::MAJFLT => snap.major_faults = val,
                            policy::stat_tags::MINFLT => snap.minor_faults = val,
                            policy::stat_tags::MEMFREE => snap.mem_free = val,
                            policy::stat_tags::MEMTOT => snap.mem_total = val,
                            policy::stat_tags::AVAIL => snap.mem_available = Some(val),
                            policy::stat_tags::CACHES => snap.disk_caches = val,
                            _ => {}
                        }
                    }
                    if snap.is_valid() {
                        if let Some(sink) = &self.stats_sink {
                            if let Ok(mut guard) = sink.lock() {
                                *guard = Some(snap);
                            }
                        }
                    } else {
                        eprintln!(
                            "[balloon-stats] invalid sample len={len} tot={} free={} avail={:?}",
                            snap.mem_total, snap.mem_free, snap.mem_available
                        );
                    }
                }
                // Retain the head until the host requests the next sample.
                self.stats_head = Some(head);
            }
            return Ok(notify);
        }
        if self
            .queues
            .get(usize::from(index))
            .is_some_and(VirtQueue::ready)
        {
            match self.process_queue(index, mem) {
                Ok(qnotify) => return Ok(notify || qnotify),
                Err(err) => {
                    eprintln!("[balloon] queue={index} fault: {err}");
                }
            }
        }
        self.fault = true;
        self.signal = true;
        Ok(notify)
    }
    fn take_needs_reset(&mut self) -> bool {
        std::mem::take(&mut self.signal)
    }
    fn take_config_changed(&mut self) -> bool {
        std::mem::take(&mut self.config_dirty)
    }
    fn diagnostics(&self) -> Option<String> {
        Some(format!(
            "virtio-balloon target={} actual={} owned={} gen={} fault={}",
            self.target, self.actual, self.pages.owned_count, self.generation, self.fault
        ))
    }
    fn reset(&mut self) {
        if self.backend.reset().is_err() {
            self.fault = true;
            self.signal = true;
            return;
        }
        self.target = 0;
        for q in &mut self.queues {
            q.reset();
        }
        self.pages.words.fill(0);
        self.pages.owned_count = 0;
        self.actual = 0;
        self.negotiated = false;
        self.stats_negotiated = false;
        self.stats_head = None;
        self.status = 0;
        self.fault = false;
        self.signal = false;
        self.config_dirty = false;
    }
}

#[cfg(any(test, feature = "balloon-lab"))]
use crate::queue::DescriptorChain;
use crate::{
    device::{features::VIRTIO_F_VERSION_1, status, VirtioDevice},
    queue::{DescriptorFlags, GuestMemory, VirtQueue},
};
use remu_core::{
    error::{Error, Result},
    exit::AccessSize,
};

#[cfg(test)]
mod tests;

#[cfg(test)]
mod dynamic_tests {
    use super::*;

    #[test]
    fn dynamic_pages_bounds_2048_mib_bitmap_and_rejects_reserved() {
        let pages = DynamicPages::new(0, 524_288, vec![(0, 16), (0xD0000, 0xE0000)]).unwrap();
        assert_eq!(pages.words.len() * 8, 65_536); // exactly 64 KiB for 2048 MiB
        assert!(pages.check_pfn(0).is_err());
        assert!(pages.check_pfn(15).is_err());
        assert_eq!(pages.check_pfn(16).unwrap(), 16);
        assert!(pages.check_pfn(0xD0000).is_err());
        assert!(pages.check_pfn(524_288).is_err());
    }

    #[test]
    fn coalesce_runs_merges_adjacent_pfns() {
        let mut pfns = vec![20u32, 16, 17, 18, 21];
        assert_eq!(
            coalesce_runs(&mut pfns),
            vec![(16 << 12, 3 << 12), (20 << 12, 2 << 12)]
        );
    }
}

#[cfg(feature = "balloon-lab")]
impl<F: FnMut([u64; 8]) -> Result<()>> Backend for F {
    fn apply(&mut self, next: Pages) -> Result<()> {
        self(next.0)
    }
}

/// Synthetic split-queue fixture only. The callback receives a candidate
/// ownership bitmap for PFNs 16..528, low bit first. Success permits used
/// publication. A failed transaction requires reset before further requests.
/// No production machine registration or guest RAM authority is provided.
#[cfg(feature = "balloon-lab")]
pub fn diagnostic_balloon(apply: impl FnMut([u64; 8]) -> Result<()>) -> impl VirtioDevice {
    Balloon::new(apply)
}

const MUST_TELL_HOST: u64 = 1;
const FEATURES: u64 = VIRTIO_F_VERSION_1 | MUST_TELL_HOST;
#[cfg(any(test, feature = "balloon-lab"))]
const FIRST: u32 = 16;
#[cfg(any(test, feature = "balloon-lab"))]
const PAGES: usize = 512;
const READY: u8 = status::ACKNOWLEDGE | status::DRIVER | status::FEATURES_OK | status::DRIVER_OK;

fn invalid() -> Error {
    Error::invalid_config("invalid diagnostic balloon request or state")
}

#[cfg(any(test, feature = "balloon-lab"))]
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
struct Pages([u64; PAGES / 64]);

#[cfg(any(test, feature = "balloon-lab"))]
impl Pages {
    #[cfg(test)]
    fn count(self) -> u32 {
        self.0.iter().map(|w| w.count_ones()).sum()
    }

    fn transition(&mut self, pfn: u32, inflate: bool) -> Result<()> {
        // Validate in PFN units before any address calculation. One PFN
        // always denotes 4096 bytes, independent of host page size.
        let i = pfn.checked_sub(FIRST).ok_or_else(invalid)? as usize;
        let word = self.0.get_mut(i / 64).ok_or_else(invalid)?;
        let bit = 1u64 << (i % 64);
        if (*word & bit != 0) == inflate {
            return Err(invalid());
        }
        *word ^= bit;
        Ok(())
    }
}

// Apply a whole validated request or leave the old state intact. This
// synchronous contract is only for the lab. No release of physical backing.
#[cfg(any(test, feature = "balloon-lab"))]
trait Backend {
    fn apply(&mut self, next: Pages) -> Result<()>;
}

#[cfg(any(test, feature = "balloon-lab"))]
struct Balloon<B> {
    queues: [VirtQueue; 2],
    backend: B,
    owned: Pages,
    target: u32,
    actual: u32,
    generation: u32,
    negotiated: bool,
    status: u8,
    fault: bool,
    signal: bool,
    closed: bool,
}

#[cfg(any(test, feature = "balloon-lab"))]
impl<B: Backend> Balloon<B> {
    fn new(backend: B) -> Self {
        Self {
            queues: [VirtQueue::new(0, 128), VirtQueue::new(1, 128)],
            backend,
            owned: Pages::default(),
            target: 0,
            actual: 0,
            generation: 0,
            negotiated: false,
            status: 0,
            fault: false,
            signal: false,
            closed: false,
        }
    }

    // Returns whether a future transport must raise a config interrupt.
    #[cfg(test)]
    fn set_target(&mut self, pages: u32) -> Result<bool> {
        if self.closed || self.fault || pages > PAGES as u32 {
            return Err(invalid());
        }
        if self.target == pages {
            return Ok(false);
        }
        self.target = pages;
        self.generation = self.generation.wrapping_add(1);
        Ok(true)
    }

    fn stop(&mut self) -> Result<()> {
        self.status = 0;
        self.negotiated = false;
        self.fault = true;
        self.signal = true;
        // Never forget an obligation when backend cleanup fails.
        self.backend.apply(Pages::default())?;
        self.owned = Pages::default();
        self.actual = 0;
        self.target = 0;
        self.generation = 0;
        for q in &mut self.queues {
            q.reset();
        }
        self.fault = false;
        self.signal = false;
        Ok(())
    }

    #[cfg(test)]
    fn shutdown(&mut self) -> Result<()> {
        self.closed = true;
        self.stop()
    }

    fn process(&mut self, index: u16, mem: &dyn GuestMemory) -> Result<bool> {
        let q = self
            .queues
            .get_mut(usize::from(index))
            .ok_or_else(invalid)?;
        let mut used = false;
        // Bound one kick even if the producer continuously refills the ring.
        for _ in 0..q.size() {
            let Some(mut chain) = q.pop(mem)? else { break };
            let next = parse(mem, &mut chain, self.owned, index == 0)?;
            self.backend.apply(next)?;
            self.owned = next;
            // Failure to publish is ambiguous. Keep committed ownership
            // for reset and stop accepting requests. Never replay the chain.
            q.add_used(mem, chain.head(), 0)?;
            used = true;
        }
        Ok(used && q.should_notify(mem)?)
    }
}

// Linux 6.12.123 sends at most 256 LE32 PFNs. Accept a split PFN across
// direct readable descriptors. Never allocate based on guest lengths.
#[cfg(any(test, feature = "balloon-lab"))]
fn parse(
    mem: &dyn GuestMemory,
    chain: &mut DescriptorChain,
    mut next: Pages,
    inflate: bool,
) -> Result<Pages> {
    let mut bytes = [0u8; 256 * 4];
    let mut len = 0usize;
    while let Some(d) = chain.next(mem)? {
        if d.flags.bits() & !DescriptorFlags::NEXT.bits() != 0
            || d.length == 0
            || d.address
                .raw()
                .checked_add(u64::from(d.length))
                .is_none_or(|end| end > u64::from(FIRST) << 12)
        {
            return Err(invalid());
        }
        let end = len.checked_add(d.length as usize).ok_or_else(invalid)?;
        mem.read_guest(d.address, bytes.get_mut(len..end).ok_or_else(invalid)?)?;
        len = end;
    }
    if len == 0 || !len.is_multiple_of(4) {
        return Err(invalid());
    }
    for &pfn in bytes[..len].as_chunks::<4>().0 {
        next.transition(u32::from_le_bytes(pfn), inflate)?;
    }
    Ok(next)
}

#[cfg(any(test, feature = "balloon-lab"))]
impl<B: Backend> VirtioDevice for Balloon<B> {
    fn device_id(&self) -> u32 {
        5
    }
    fn device_features(&self) -> u64 {
        FEATURES
    }
    fn queue_count(&self) -> u16 {
        2
    }
    fn queue(&mut self, index: u16) -> Option<&mut VirtQueue> {
        self.queues.get_mut(usize::from(index))
    }
    fn config_generation(&self) -> u32 {
        self.generation
    }
    fn read_config(&self, offset: u32, size: AccessSize) -> Result<u64> {
        let shift = offset.checked_mul(8).ok_or_else(invalid)?;
        let width = u32::from(size.bytes()) * 8;
        if shift > 64 - width || !shift.is_multiple_of(width) {
            return Err(invalid());
        }
        let pair = u64::from(self.target) | (u64::from(self.actual) << 32);
        Ok((pair >> shift) & (u64::MAX >> (64 - width)))
    }
    fn write_config(&mut self, offset: u32, size: AccessSize, value: u64) -> Result<()> {
        if self.closed
            || self.fault
            || !self.negotiated
            || offset != 4
            || size != AccessSize::Dword
            || value > PAGES as u64
        {
            return Err(invalid());
        }
        // Guest telemetry may lag completed chains. Never use it as authority.
        self.actual = value as u32;
        Ok(())
    }
    fn set_driver_features(&mut self, features: u64) -> Result<()> {
        if self.closed || self.fault || self.negotiated || features != FEATURES {
            return Err(invalid());
        }
        self.negotiated = true;
        Ok(())
    }
    fn set_status(&mut self, value: u8) -> Result<()> {
        if value == 0 {
            return self.stop();
        }
        if self.closed
            || self.fault
            || value & self.status != self.status
            || (value & status::FEATURES_OK != 0 && !self.negotiated)
            || (value & status::DRIVER_OK != 0 && value & READY != READY)
        {
            return Err(invalid());
        }
        self.status = value;
        Ok(())
    }
    fn handle_notify(&mut self, index: u16, mem: &dyn GuestMemory) -> Result<bool> {
        if self.closed || self.fault || self.status != READY {
            return Ok(false);
        }
        if self
            .queues
            .get(usize::from(index))
            .is_some_and(VirtQueue::ready)
        {
            if let Ok(notify) = self.process(index, mem) {
                return Ok(notify);
            }
        }
        // No in-band balloon error response exists. Trigger the existing
        // transport's NEEDS_RESET + config IRQ path instead of false success.
        self.fault = true;
        self.signal = true;
        Ok(false)
    }
    fn take_needs_reset(&mut self) -> bool {
        std::mem::take(&mut self.signal)
    }
    fn reset(&mut self) {
        let _ = self.stop();
    }
}
