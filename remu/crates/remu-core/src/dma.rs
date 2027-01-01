//! Durable, RAII-managed DMA page pinning registry.
//!
//! Devices that retain guest-physical addresses beyond a single synchronous
//! copy (for example pending virtio-net RX chains, paced virtio-sound TX/RX
//! descriptors, and deferred virtio-gpu fence responses) acquire a [`DmaPin`]
//! from the VM's [`DmaRegistry`]. While any overlapping [`DmaPin`] is alive,
//! reclamation of those pages is rejected.
//!
//! Each pin carries a unique monotonic `u64` identifier rather than a shared
//! integer counter, making reference-count underflow and duplicate release
//! impossible by construction. Total concurrent pins are bounded by
//! [`DmaRegistry::DEFAULT_MAX_PINS`].

use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};

use crate::{address::GuestAddress, error::Error, Result};

/// Guest-physical page granule used for DMA pinning (4 KiB).
pub const DMA_PAGE_SIZE: u64 = 0x1000;

/// Half-open page-frame span `[start_pfn, end_pfn)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PageSpan {
    start_pfn: u64,
    end_pfn: u64,
}

impl PageSpan {
    fn from_bytes(gpa: GuestAddress, len: usize) -> Result<Self> {
        if len == 0 {
            return Err(Error::invalid_config("DMA pin length must be non-zero"));
        }
        let start = gpa.raw();
        let end = start
            .checked_add(len as u64)
            .ok_or_else(|| Error::invalid_config("DMA pin range overflows u64"))?;
        Ok(Self {
            start_pfn: start / DMA_PAGE_SIZE,
            end_pfn: end.div_ceil(DMA_PAGE_SIZE),
        })
    }

    fn from_aligned(gpa: GuestAddress, len: u64) -> Result<Self> {
        if len == 0
            || !gpa.raw().is_multiple_of(DMA_PAGE_SIZE)
            || !len.is_multiple_of(DMA_PAGE_SIZE)
        {
            return Err(Error::invalid_config(
                "reclaim range must be non-empty and page-aligned",
            ));
        }
        let end = gpa
            .raw()
            .checked_add(len)
            .ok_or_else(|| Error::invalid_config("reclaim range overflows u64"))?;
        Ok(Self {
            start_pfn: gpa.raw() / DMA_PAGE_SIZE,
            end_pfn: end / DMA_PAGE_SIZE,
        })
    }

    fn overlaps(self, other: Self) -> bool {
        self.start_pfn < other.end_pfn && other.start_pfn < self.end_pfn
    }
}

/// Classification of a guest memory-access fault before ordinary MMIO dispatch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SparseAccessKind {
    /// Address belongs to a registered device MMIO window.
    Mmio,
    /// Address falls inside a guest RAM range that has been reclaimed.
    ReclaimedRam,
    /// Address falls inside a range currently undergoing reclaim/restore.
    TransitionalRam,
    /// Address is neither registered MMIO nor tracked reclaimed/transitional RAM.
    InvalidGpa,
}

struct PinState {
    next_id: u64,
    max_pins: usize,
    spans: BTreeMap<u64, PageSpan>,
    reclaiming: Option<PageSpan>,
    reclaimed: BTreeMap<u64, u64>,
}

/// Shared, thread-safe registry tracking durable DMA pins and active reclaim
/// transitions.
///
/// Lock ordering: acquire this registry's internal mutex as a **leaf lock**
/// only. Never hold an external execution or device lock while waiting for
/// pins to drop.
#[derive(Clone)]
pub struct DmaRegistry {
    state: Arc<Mutex<PinState>>,
}

impl Default for DmaRegistry {
    fn default() -> Self {
        Self::new(Self::DEFAULT_MAX_PINS)
    }
}

impl DmaRegistry {
    /// Default upper bound on simultaneously active durable DMA pins.
    ///
    /// Sized for mixed Android workloads (~20 virtqueues × 3 ring pins, up to
    /// 64 virtio-gpu resources with scatter/gather backings, plus async net,
    /// sound, and deferred GPU response pins) while keeping metadata bounded
    /// (~128 KiB worst case).
    pub const DEFAULT_MAX_PINS: usize = 4096;

    /// Creates a new registry allowing at most `max_pins` concurrent pins.
    pub fn new(max_pins: usize) -> Self {
        Self {
            state: Arc::new(Mutex::new(PinState {
                next_id: 1,
                max_pins: max_pins.max(1),
                spans: BTreeMap::new(),
                reclaiming: None,
                reclaimed: BTreeMap::new(),
            })),
        }
    }

    /// Number of currently active durable DMA pins.
    pub fn active_pins(&self) -> usize {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .spans
            .len()
    }

    /// Pins every 4 KiB page touched by `[gpa, gpa + len)`.
    ///
    /// Fails if the range is empty, overflows, exceeds the pin cap, or
    /// overlaps an in-progress reclamation transition.
    pub fn pin(&self, gpa: GuestAddress, len: usize) -> Result<DmaPin> {
        let span = PageSpan::from_bytes(gpa, len)?;
        let mut state = self
            .state
            .lock()
            .map_err(|_| Error::InvalidState("DMA pin registry poisoned".to_owned()))?;
        if state
            .reclaimed
            .range(..span.end_pfn)
            .next_back()
            .is_some_and(|(_, end)| *end > span.start_pfn)
        {
            return Err(Error::InvalidState("DMA pin denied: reclaimed RAM".into()));
        }
        if state.reclaiming.is_some_and(|r| r.overlaps(span)) {
            return Err(Error::InvalidState(
                "DMA pin denied: overlapping reclamation in progress".to_owned(),
            ));
        }
        if state.spans.len() >= state.max_pins {
            return Err(Error::InvalidState(
                "DMA pin registry capacity reached".to_owned(),
            ));
        }
        let id = state.next_id;
        state.next_id = state
            .next_id
            .checked_add(1)
            .ok_or_else(|| Error::InvalidState("DMA pin identifier space exhausted".to_owned()))?;
        state.spans.insert(id, span);
        Ok(DmaPin {
            state: Arc::clone(&self.state),
            id,
        })
    }

    /// Returns `true` if any active [`DmaPin`] overlaps `[gpa, gpa + len)`.
    pub fn is_pinned(&self, gpa: GuestAddress, len: u64) -> Result<bool> {
        let span = PageSpan::from_aligned(gpa, len)?;
        let state = self
            .state
            .lock()
            .map_err(|_| Error::InvalidState("DMA pin registry poisoned".to_owned()))?;
        Ok(state.spans.values().any(|p| p.overlaps(span)))
    }

    /// Attempts to reserve `[gpa, gpa + len)` for exclusive reclamation.
    ///
    /// Rejects if another reclamation is already active or if any active
    /// [`DmaPin`] overlaps the requested range.
    pub fn try_begin_reclaim(&self, gpa: GuestAddress, len: u64) -> Result<ReclaimGuard> {
        let span = PageSpan::from_aligned(gpa, len)?;
        let mut state = self
            .state
            .lock()
            .map_err(|_| Error::InvalidState("DMA pin registry poisoned".to_owned()))?;
        if state.reclaiming.is_some() {
            return Err(Error::InvalidState(
                "another reclamation transition is already active".to_owned(),
            ));
        }
        if state.spans.values().any(|p| p.overlaps(span)) {
            return Err(Error::InvalidState(
                "reclamation denied: target range has active DMA pin".to_owned(),
            ));
        }
        state.reclaiming = Some(span);
        Ok(ReclaimGuard {
            state: Arc::clone(&self.state),
        })
    }

    /// Marks `[gpa, gpa + len)` as reclaimed guest RAM for sparse fault classification.
    pub fn record_reclaimed(&self, gpa: GuestAddress, len: u64) -> Result<()> {
        let span = PageSpan::from_aligned(gpa, len)?;
        let mut state = self
            .state
            .lock()
            .map_err(|_| Error::InvalidState("DMA pin registry poisoned".to_owned()))?;
        let (mut start, mut end) = (span.start_pfn, span.end_pfn);
        if let Some((&left, &right)) = state.reclaimed.range(..=start).next_back() {
            if right >= start {
                start = left;
                end = end.max(right);
            }
        }
        while let Some((&left, &right)) = state.reclaimed.range(start..=end).next() {
            state.reclaimed.remove(&left);
            end = end.max(right);
        }
        state.reclaimed.insert(start, end);
        Ok(())
    }

    /// Removes `[gpa, gpa + len)` from reclaimed guest RAM tracking after restoration.
    pub fn remove_reclaimed(&self, gpa: GuestAddress, len: u64) -> Result<()> {
        let span = PageSpan::from_aligned(gpa, len)?;
        let mut state = self
            .state
            .lock()
            .map_err(|_| Error::InvalidState("DMA pin registry poisoned".to_owned()))?;
        while let Some((&left, &right)) = state.reclaimed.range(..span.end_pfn).next_back() {
            if right <= span.start_pfn {
                break;
            }
            state.reclaimed.remove(&left);
            if right > span.end_pfn {
                state.reclaimed.insert(span.end_pfn, right);
            }
            if left < span.start_pfn {
                state.reclaimed.insert(left, span.start_pfn);
                break;
            }
        }
        Ok(())
    }

    /// Snapshot for all-stop reset. The machine owner serializes native restoration.
    pub fn holes(&self) -> Result<Vec<(GuestAddress, u64)>> {
        let state = self
            .state
            .lock()
            .map_err(|_| Error::InvalidState("DMA registry poisoned".into()))?;
        Ok(state
            .reclaimed
            .iter()
            .map(|(&s, &e)| {
                (
                    GuestAddress::new(s * DMA_PAGE_SIZE),
                    (e - s) * DMA_PAGE_SIZE,
                )
            })
            .collect())
    }

    /// Returns the number of currently tracked reclaimed spans.
    pub fn reclaimed_span_count(&self) -> usize {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .reclaimed
            .len()
    }

    /// Returns `true` if `[gpa, gpa + len)` is currently recorded as reclaimed.
    pub fn is_reclaimed(&self, gpa: GuestAddress, len: u64) -> bool {
        let Ok(span) = PageSpan::from_aligned(gpa, len) else {
            return false;
        };
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .reclaimed
            .range(..=span.start_pfn)
            .next_back()
            .is_some_and(|(_, end)| *end >= span.end_pfn)
    }

    /// Classifies a guest memory-access fault before ordinary MMIO dispatch.
    ///
    /// Transitional and reclaimed guest RAM are reported explicitly so they are
    /// never mistaken for device MMIO, silently zero-filled, or auto-restored.
    pub fn classify_fault(&self, gpa: GuestAddress, is_mmio: bool) -> SparseAccessKind {
        let pfn = gpa.raw() / DMA_PAGE_SIZE;
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(active) = state.reclaiming {
            if pfn >= active.start_pfn && pfn < active.end_pfn {
                return SparseAccessKind::TransitionalRam;
            }
        }
        if state
            .reclaimed
            .range(..=pfn)
            .next_back()
            .is_some_and(|(_, end)| *end > pfn)
        {
            return SparseAccessKind::ReclaimedRam;
        }
        if is_mmio {
            SparseAccessKind::Mmio
        } else {
            SparseAccessKind::InvalidGpa
        }
    }
}

/// RAII token keeping a guest-physical page range pinned against reclamation.
///
/// Dropping the token releases its unique entry exactly once.
pub struct DmaPin {
    state: Arc<Mutex<PinState>>,
    id: u64,
}

impl core::fmt::Debug for DmaPin {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("DmaPin").field("id", &self.id).finish()
    }
}

impl Drop for DmaPin {
    fn drop(&mut self) {
        if let Ok(mut state) = self.state.lock() {
            state.spans.remove(&self.id);
        }
    }
}

/// RAII guard marking a reclamation transition in progress.
///
/// While alive, conflicting [`DmaRegistry::pin`] requests and nested
/// reclamations are rejected.
pub struct ReclaimGuard {
    state: Arc<Mutex<PinState>>,
}

impl Drop for ReclaimGuard {
    fn drop(&mut self) {
        if let Ok(mut state) = self.state.lock() {
            state.reclaiming = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durable_pin_blocks_reclaim_across_overlapping_owners() {
        let reg = DmaRegistry::default();
        let p1 = reg.pin(GuestAddress::new(0x1000), 0x2000).unwrap();
        let p2 = reg.pin(GuestAddress::new(0x2800), 0x1000).unwrap();
        assert_eq!(reg.active_pins(), 2);
        assert!(reg.is_pinned(GuestAddress::new(0x2000), 0x1000).unwrap());
        assert!(reg
            .try_begin_reclaim(GuestAddress::new(0x2000), 0x1000)
            .is_err());
        // Disjoint page can be reclaimed safely.
        let r = reg
            .try_begin_reclaim(GuestAddress::new(0x5000), 0x1000)
            .unwrap();
        assert!(reg.pin(GuestAddress::new(0x5000), 0x100).is_err());
        drop(r);
        // Dropping only one overlapping owner still protects the shared page.
        drop(p1);
        assert!(reg
            .try_begin_reclaim(GuestAddress::new(0x2000), 0x1000)
            .is_err());
        drop(p2);
        assert_eq!(reg.active_pins(), 0);
        let r = reg
            .try_begin_reclaim(GuestAddress::new(0x2000), 0x1000)
            .unwrap();
        drop(r);
    }

    #[test]
    fn rejects_invalid_ranges_and_enforces_bound() {
        let reg = DmaRegistry::new(2);
        assert!(reg.pin(GuestAddress::new(0x1000), 0).is_err());
        assert!(reg.pin(GuestAddress::new(u64::MAX - 4), 16).is_err());
        assert!(reg
            .try_begin_reclaim(GuestAddress::new(0x1001), 0x1000)
            .is_err());
        assert!(reg
            .try_begin_reclaim(GuestAddress::new(0x1000), 0x800)
            .is_err());
        let _a = reg.pin(GuestAddress::new(0x1000), 1).unwrap();
        let _b = reg.pin(GuestAddress::new(0x2000), 1).unwrap();
        assert!(reg.pin(GuestAddress::new(0x3000), 1).is_err());
    }

    #[test]
    fn concurrent_pin_and_reclaim_never_overlap() {
        let reg = DmaRegistry::default();
        std::thread::scope(|s| {
            let r1 = reg.clone();
            let h1 = s.spawn(move || {
                for _ in 0..500 {
                    if let Ok(pin) = r1.pin(GuestAddress::new(0x4000), 0x1000) {
                        assert!(r1
                            .try_begin_reclaim(GuestAddress::new(0x4000), 0x1000)
                            .is_err());
                        drop(pin);
                    }
                }
            });
            let r2 = reg.clone();
            let h2 = s.spawn(move || {
                for _ in 0..500 {
                    if let Ok(guard) = r2.try_begin_reclaim(GuestAddress::new(0x4000), 0x1000) {
                        assert!(r2.pin(GuestAddress::new(0x4000), 0x1000).is_err());
                        drop(guard);
                    }
                }
            });
            h1.join().unwrap();
            h2.join().unwrap();
        });
        assert_eq!(reg.active_pins(), 0);
    }

    #[test]
    fn repeated_pin_and_release_cycles_stay_bounded() {
        let reg = DmaRegistry::new(4);
        for _ in 0..1000 {
            let pin = reg.pin(GuestAddress::new(0x10000), 0x4000).unwrap();
            assert_eq!(reg.active_pins(), 1);
            drop(pin);
            assert_eq!(reg.active_pins(), 0);
        }
    }

    #[test]
    fn partial_restore_splits_and_repin_respects_holes() {
        let reg = DmaRegistry::default();
        let g = GuestAddress::new;
        reg.record_reclaimed(g(4096), 12288).unwrap();
        assert!(reg.pin(g(4095), 2).is_err());
        reg.remove_reclaimed(g(8192), 4096).unwrap();
        assert_eq!(
            reg.holes().unwrap(),
            vec![(g(4096), 4096), (g(12288), 4096)]
        );
        assert!(reg.pin(g(8192), 4096).is_ok());
        assert!(reg.pin(g(8192), 4097).is_err());
        reg.record_reclaimed(g(8192), 4096).unwrap();
        assert_eq!(reg.holes().unwrap(), vec![(g(4096), 12288)]);
    }

    #[test]
    fn classifies_sparse_faults_before_mmio_and_tracks_reclaimed_spans() {
        let reg = DmaRegistry::default();
        let gpa = GuestAddress::new(0x20000);
        assert_eq!(reg.classify_fault(gpa, false), SparseAccessKind::InvalidGpa);
        assert_eq!(reg.classify_fault(gpa, true), SparseAccessKind::Mmio);

        reg.record_reclaimed(gpa, 0x2000).unwrap();
        assert_eq!(reg.reclaimed_span_count(), 1);
        // Reclaimed RAM is never misclassified as device MMIO.
        assert_eq!(
            reg.classify_fault(GuestAddress::new(0x21000), true),
            SparseAccessKind::ReclaimedRam
        );

        let guard = reg.try_begin_reclaim(gpa, 0x2000).unwrap();
        assert_eq!(
            reg.classify_fault(GuestAddress::new(0x20800), true),
            SparseAccessKind::TransitionalRam
        );
        drop(guard);

        assert_eq!(
            reg.classify_fault(gpa, false),
            SparseAccessKind::ReclaimedRam
        );
        reg.remove_reclaimed(gpa, 0x2000).unwrap();
        assert_eq!(reg.reclaimed_span_count(), 0);
        assert_eq!(reg.classify_fault(gpa, true), SparseAccessKind::Mmio);
    }
}
