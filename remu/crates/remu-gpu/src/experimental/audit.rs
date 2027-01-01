//! Opt-in live diagnostics. Never print guest debug names or payloads.
use super::*;
use std::collections::{BTreeMap, VecDeque};

// A guest hint only. Never forward an arbitrary name to logs or use
// this for ownership. Linux can supply the creating thread's comm.
pub(super) fn context_hint(c: &[u8]) -> &'static str {
    let len = word(c, 24).unwrap_or_default().min(64) as usize;
    match c.get(32..32 + len).unwrap_or_default() {
        b"surfaceflinger" => "compositor",
        b"system_server" => "system",
        b"com.android.systemui" | b"ndroid.systemui" => "systemui",
        b"com.android.launcher3" | b"droid.launcher3" => "launcher",
        b"com.android.settings" | b"ndroid.settings" => "settings",
        b"dev.remu.pixelprobe" | b"remu.pixelprobe" => "probe",
        b"RenderThread" => "render",
        b"screencap" => "capture",
        b"bootanimation" => "boot",
        _ => "other",
    }
}

/// Lifecycle operation on an ASG ring or its owning context.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RingOp {
    /// CREATE_BLOB (kind=2, blob_id=0) created a host3D ASG ring.
    Create,
    /// MAP_BLOB mapped the ring into the guest-physical aperture.
    Map,
    /// UNMAP_BLOB revoked the ring mapping.
    Unmap,
    /// UNREF retired the ring blob.
    Unref,
    /// SUBMIT 0x1001 started the ring (ASG Create).
    Start,
    /// CTX_DESTROY destroyed the owning context.
    Destroy,
}

/// Bounded record of one ring lifecycle transition.
#[expect(dead_code)]
#[derive(Clone, Debug)]
pub(super) struct RingEvent {
    pub(super) time_ms: u64,
    pub(super) op: RingOp,
    pub(super) guest_id: u32,
    pub(super) host_id: u32,
    pub(super) creator_ctx: u32,
    pub(super) hint: &'static str,
    pub(super) size: u64,
}

pub(super) struct Audit {
    pub(super) start: Instant,
    pub(super) last: Instant,
    pub(super) events: u32,
    pub(super) peak: usize,
    /// Bounded ring lifecycle event log (newest first via pop_front/push_back).
    pub(super) ring_events: VecDeque<RingEvent>,
    retired_rings: u64,
}
impl Audit {
    pub(super) fn new() -> Self {
        let start = Instant::now();
        Self {
            start,
            last: start,
            events: 0,
            peak: 0,
            ring_events: VecDeque::new(),
            retired_rings: 0,
        }
    }

    /// Record a bounded ring lifecycle transition. Oldest events are dropped
    /// once the cap is reached so diagnostics never grow unbounded.
    pub(super) fn record_ring_event(
        &mut self,
        op: RingOp,
        guest_id: u32,
        host_id: u32,
        creator_ctx: u32,
        hint: &'static str,
        size: u64,
    ) {
        let now = Instant::now();
        let time_ms = now.duration_since(self.start).as_millis() as u64;
        if self.ring_events.len() >= 256 {
            self.ring_events.pop_front();
        }
        self.ring_events.push_back(RingEvent {
            time_ms,
            op,
            guest_id,
            host_id,
            creator_ctx,
            hint,
            size,
        });
        if op == RingOp::Unref {
            self.retired_rings += 1;
        }
        eprintln!(
            "[gpu-ring] ms={time_ms} op={op:?} guest_id={guest_id} host_id={host_id} ctx={creator_ctx} hint={hint} size={size}"
        );
    }
}
impl Gpu3d {
    /// Observe a completed dispatch, including software GEM operations.
    pub fn audit_command(&mut self, c: &[u8], reply: &[u8]) {
        let Some(a) = &mut self.audit else { return };
        let now = Instant::now();
        a.peak = a.peak.max(self.pending.len());
        let op = word(c, 0).unwrap_or_default();
        let software = matches!(op, 0x101 | ATTACH | DETACH)
            && self.software.contains_key(&word(c, 24).unwrap_or_default());
        let ctx = word(c, 16).unwrap_or_default();
        let rc = word(reply, 0).unwrap_or_default();
        if a.events < 4096
            && (matches!(op, CTX_CREATE | CTX_DESTROY | CREATE_BLOB | 0x101)
                || rc >= 0x1200
                || (op == SUBMIT && word(c, 32) == Ok(0x1001))
                || (software && matches!(op, ATTACH | DETACH))
                || (op == DETACH && self.blobs.contains_key(&word(c, 24).unwrap_or_default())))
        {
            a.events += 1;
            let id = word(c, if op == SUBMIT { 36 } else { 24 }).unwrap_or_default();
            let ms = now.duration_since(a.start).as_millis();
            let host = self.contexts.get(&ctx);
            let hint = if op == CTX_CREATE && rc == OK_NODATA {
                context_hint(c)
            } else {
                "-"
            };
            eprintln!("[gpu-event] ms={ms} op={op:#x} ctx={ctx} host={host:?} arg={id} software={software} rc={rc:#x} hint={hint}");
        }
        if now.duration_since(a.last).as_secs() >= 5
            || op == CTX_DESTROY && a.events < 4096 && rc == OK_NODATA
        {
            a.last = now;
            self.report("live");
        }
    }
    pub fn report(&self, stage: &str) {
        let Some(a) = &self.audit else { return };
        let mut owners = BTreeMap::<u32, usize>::new();
        let (mut mapped, mut bytes, mut rings, mut orphan, mut active) = (0, 0, 0, 0, 0);
        let (mut mapped_rings, mut started_rings) = (0, 0);
        let mut ring_owners = BTreeMap::<u32, usize>::new();
        for b in self.blobs.values() {
            if let Blob::Host {
                creator,
                blob_id,
                size,
                started,
                attached,
                slot,
                ..
            } = b
            {
                if slot.is_some() {
                    mapped += 1;
                    bytes += size;
                }
                if *blob_id == 0 {
                    rings += 1;
                    mapped_rings += usize::from(slot.is_some());
                    started_rings += usize::from(*started);
                    if *attached {
                        *ring_owners.entry(*creator).or_default() += 1;
                    }
                }
                orphan += usize::from(!self.context_caps.contains_key(creator));
                if *started && *attached {
                    active += 1;
                    *owners.entry(*creator).or_default() += 1;
                }
            }
        }
        let colors: usize = self.textures.values().map(|t| t.len).sum();
        let spans: usize = self.textures.values().map(|t| t.spans.len()).sum();
        let ms = a.start.elapsed().as_millis();
        let ctx = self.contexts.len();
        let blobs = self.blobs.len();
        let blob_bytes = self.committed.saturating_sub(colors);
        // Use the authoritative table, including objects pinned past CTX_DESTROY.
        let live_rings = rings;
        let retired_rings = a.retired_rings;
        eprintln!(
            "[gpu-audit] {stage} ms={ms} ctx={ctx} colors={} creates={} unrefs={} rgba={colors} \
             spans={spans} blobs={blobs} blob_bytes={blob_bytes} rings={rings} mapped={mapped} \
             mapped_bytes={bytes} orphan={orphan} asg={active} fences={} peak_fences={} \
             scratch={} owners={owners:?} \
             live_rings={live_rings} mapped_rings={mapped_rings} started_rings={started_rings} \
             retired_rings={retired_rings} ring_owners={ring_owners:?}",
            self.textures.len(),
            self.color_creates,
            self.color_unrefs,
            self.pending.len(),
            a.peak,
            self.scratch.capacity()
        );
    }
}
