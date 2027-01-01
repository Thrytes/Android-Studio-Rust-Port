//! Development-only controlq subset. Wire layout follows virtio 1.3 section 5.7
//! and Linux uapi/linux/virtio_gpu.h. No feature bits are offered by this module.
use crate::protocol::{response, responses::*};
use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};
pub mod aperture;
pub mod asg;
mod audit;
mod blobs;
use audit::RingOp;
use blobs::{Blob, CREATE_BLOB, MAP_BLOB, SUBMIT, UNMAP_BLOB};

/// Virtio GPU feature bit 0.
pub const VIRGL: u64 = 1;
pub const RESOURCE_BLOB: u64 = 1 << 3;
/// Virtio GPU feature bit 4. Only capset selection is simulated in the lab.
pub const CONTEXT_INIT: u64 = 1 << 4;
const INVALID_CTX: u32 = 0x1204;
const INVALID: u32 = ERR_INVALID_PARAMETER;
const BAD_ID: u32 = ERR_INVALID_RESOURCE_ID;
const OOM: u32 = ERR_OUT_OF_MEMORY;
const GET_CAPSET_INFO: u32 = 0x108;
const GET_CAPSET: u32 = 0x109;
const CTX_CREATE: u32 = 0x200;
const CTX_DESTROY: u32 = 0x201;
const ATTACH: u32 = 0x202;
const DETACH: u32 = 0x203;
const CREATE: u32 = 0x204;
const TO_HOST: u32 = 0x205;
const FROM_HOST: u32 = 0x206;
const UNREF: u32 = 0x102;
const BACK: u32 = 0x106;
const UNBACK: u32 = 0x107;
const MAX_BYTES: usize = 64 << 20;
const LIVE_MAX_BYTES: usize = 256 << 20;
const LIVE_MAX_RESOURCES: usize = 256;
const MAX_CONTEXTS: usize = 16;
// Android with background apps needed 19 residents plus three concurrent
// screencaps. Keep the isolated lab and cumulative native ID budgets unchanged.
const LIVE_MAX_CONTEXTS: usize = 22;
const MAX_ENTRIES: usize = 256;
const LIVE_MAX_ENTRIES: usize = 2048;
/// Maximum number of concurrently tracked outstanding fences per VM.
pub const MAX_PENDING_FENCES: usize = 64;
/// Fence completion deadline before poisoning the session.
pub const FENCE_TIMEOUT: Duration = Duration::from_secs(3);
type Wire<T> = Result<T, u32>;

/// Only the lab's prevalidated, read/write guest RAM may back textures.
pub trait Dma {
    fn contains(&self, gpa: u64, len: usize) -> bool;
    fn read(&self, gpa: u64, data: &mut [u8]) -> bool;
    fn write(&self, gpa: u64, data: &[u8]) -> bool;
}

/// Unique native token per reset generation. A guest fence ID is never used
/// as the native token, even if two rings submit identical guest IDs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FenceKey {
    pub token: u64,
    pub timeline: Option<(u32, u8)>,
}

/// Synchronous resource operations with deferred fence publication. All identifiers here are host-generated.
/// Backend implementations must finish using transfer slices before returning.
pub trait Backend {
    fn create_context(&mut self, id: u32, capset: u32) -> Result<(), String>;
    fn destroy_context(&mut self, id: u32);
    fn create_rgba(&mut self, id: u32, w: u32, h: u32) -> Result<(), String>;
    fn unref(&mut self, id: u32);
    fn attachment(&mut self, ctx: u32, id: u32, attach: bool);
    fn transfer(
        &mut self,
        ctx: u32,
        id: u32,
        size: [u32; 2],
        upload: bool,
        data: &mut [u8],
    ) -> Result<(), String>;
    fn create_ring(&mut self, ctx: u32, id: u32, size: u64) -> Result<(), String>;
    /// Create a host3D blob with a nonzero guest/gfxstream `blob_id`
    /// (e.g. Vulkan host-visible memory or color-buffer backing).
    fn create_blob_host(
        &mut self,
        _ctx: u32,
        _id: u32,
        _blob_id: u64,
        _size: u64,
    ) -> Result<(), String> {
        Err("nonzero blob_id unsupported by backend".into())
    }
    fn map_ring(&mut self, id: u32, slot: aperture::Slot) -> Result<(), String>;
    /// Return the virtio-gpu `map_info` caching mode (1=cached, 2=uncached, 3=wc)
    /// reported by the native renderer for a mapped host blob.
    fn map_blob_info(&self, _id: u32) -> u32 {
        1
    }
    fn unmap_ring(&mut self, id: u32, slot: aperture::Slot) -> Result<(), String>;
    /// True only for a live mapped ASG consumer sleeping with queued input.
    fn needs_notification(&self, _id: u32) -> bool {
        false
    }
    fn asg(&mut self, ctx: u32, id: u32, op: asg::Operation) -> Result<(), String>;
    /// Forward a validated non-ASG gfxstream `SUBMIT_3D` command payload
    /// (e.g. `GFXSTREAM_CREATE_EXPORT_SYNC` `0x9000`, `QSRI_EXPORT_VK` `0xa002`,
    /// `PLACEHOLDER_COMMAND_VK` `0xf002`, `CREATE_EXPORT_SYNC_VK` `0xa000`).
    fn submit_raw(&mut self, _ctx: u32, _payload: &[u8]) -> Result<(), String> {
        Err("raw gfxstream submit unsupported by backend".into())
    }
    fn begin_fence(&mut self, key: FenceKey) -> Result<(), String>;
    fn completed(&self, key: FenceKey) -> bool;
    fn cancel_fence(&mut self);
    /// Cancel a single fence key without disturbing unrelated timelines.
    fn cancel_fence_key(&mut self, _key: FenceKey) {
        self.cancel_fence();
    }
    /// Cancel all pending fences associated with a destroyed host context.
    fn cancel_context_fences(&mut self, _ctx: u32) {
        self.cancel_fence();
    }
}

struct Texture {
    id: u32,
    owners: BTreeSet<u32>,
    initialized: bool,
    size: [u32; 2],
    len: usize,
    spans: Vec<(u64, usize)>,
}
impl Texture {
    fn detach_all(&mut self, backend: &mut dyn Backend) {
        for ctx in std::mem::take(&mut self.owners) {
            backend.attachment(ctx, self.id, false);
        }
    }
    fn detach_ctx(&mut self, ctx: u32, backend: &mut dyn Backend) -> bool {
        if self.owners.remove(&ctx) {
            backend.attachment(ctx, self.id, false);
            true
        } else {
            false
        }
    }
}

/// Timing and allocation breakdown for one accelerated scanout readback.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ScanoutTiming {
    pub dims: [u32; 2],
    pub bytes_read: u64,
    pub readback_us: u64,
    pub convert_us: u64,
    pub resized_alloc: bool,
}

/// Private native session, exposed to the queue only by the development harness.
pub struct Gpu3d {
    backend: Box<dyn Backend>,
    caps: Vec<(u32, Vec<u8>)>,
    contexts: BTreeMap<u32, u32>,
    // Virtio GEM handles share a namespace. Software buffers have no FFI object.
    software: BTreeMap<u32, BTreeSet<u32>>,
    textures: BTreeMap<u32, Texture>,
    blobs: BTreeMap<u32, Blob>,
    context_caps: BTreeMap<u32, u32>,
    // Guest context debug-name hint (from CTX_CREATE) for ring ownership
    // attribution. Never forwarded to logs as a guest debug name.
    context_hints: BTreeMap<u32, &'static str>,
    next: u32,
    // Guest ASG references these handles directly. No native retirement
    // callback exists, so quarantine the 16-bit namespace across resets.
    used_colors: Vec<u64>,
    peak_bytes: usize,
    color_creates: u64,
    color_unrefs: u64,
    committed: usize,
    scratch: Vec<u8>,
    fatal: Option<String>,
    negotiated: u64,
    allow_shared_attachments: bool,
    generation: u32,
    sequence: u32,
    pending: BTreeMap<FenceKey, Instant>,
    audit: Option<audit::Audit>,
    qsri_wakeup: Option<Instant>,
    primary_pending: Option<FenceKey>,
}

#[cfg(test)]
fn convert_rgba(src: &[u8], out: &mut Vec<u32>) {
    let (pixels, tail) = src.as_chunks::<4>();
    debug_assert!(tail.is_empty());
    out.resize(pixels.len(), 0);
    for (dst, &px) in out.iter_mut().zip(pixels) {
        *dst = (u32::from_be_bytes(px) >> 8) | 0xff00_0000;
    }
}

fn word(input: &[u8], offset: usize) -> Wire<u32> {
    Ok(u32::from_le_bytes(
        input
            .get(offset..offset + 4)
            .ok_or(INVALID)?
            .try_into()
            .map_err(|_| INVALID)?,
    ))
}
fn require(valid: bool) -> Wire<()> {
    if valid {
        Ok(())
    } else {
        Err(INVALID)
    }
}

impl Gpu3d {
    /// Only the known v1 structs are accepted. The C frontend ignores max_ver,
    /// so the lab supports virtio capset version zero only.
    pub fn new(backend: Box<dyn Backend>, caps: Vec<(u32, Vec<u8>)>) -> Result<Self, String> {
        if caps.is_empty()
            || caps.len() > 3
            || caps.iter().enumerate().any(|(i, (id, data))| {
                let expected = match id {
                    3 => 120,
                    8 | 9 => 16,
                    _ => return true,
                };
                data.len() != expected
                    || word(data, 0) != Ok(1)
                    || caps[..i].iter().any(|x| x.0 == *id)
            })
        {
            return Err("invalid gfxstream capabilities".into());
        }
        Ok(Self {
            backend,
            caps,
            contexts: BTreeMap::new(),
            software: BTreeMap::new(),
            textures: BTreeMap::new(),
            blobs: BTreeMap::new(),
            context_caps: BTreeMap::new(),
            context_hints: BTreeMap::new(),
            next: 16,
            used_colors: Vec::new(),
            peak_bytes: 0,
            color_creates: 0,
            color_unrefs: 0,
            committed: 0,
            scratch: Vec::new(),
            fatal: None,
            negotiated: 0,
            allow_shared_attachments: false,
            generation: 1,
            sequence: 0,
            pending: BTreeMap::new(),
            audit: None,
            qsri_wakeup: None,
            primary_pending: None,
        })
    }

    /// Do not recycle native handles or the cumulative creation budget on reset.
    /// Native color-buffer retirement may lag unref. The worker must restart
    /// when exhausted. No asynchronous submission is accepted here.
    pub fn reset(&mut self) {
        self.negotiated = 0;
        self.qsri_wakeup = None;
        self.primary_pending = None;
        if !self.pending.is_empty() {
            self.pending.clear();
            self.backend.cancel_fence()
        }
        if let Some(next) = self.generation.checked_add(1) {
            self.generation = next;
            self.sequence = 0
        } else {
            self.fatal = Some("GPU generation exhausted".into())
        }
        while let Some(&id) = self.blobs.keys().next() {
            if self.retire_blob(id).is_err() {
                return;
            }
        }
        self.software.clear();
        self.context_caps.clear();
        self.context_hints.clear();
        for (_, mut r) in std::mem::take(&mut self.textures) {
            r.detach_all(&mut *self.backend);
            self.backend.unref(r.id);
            self.color_unrefs += 1;
        }
        for (_, id) in std::mem::take(&mut self.contexts) {
            self.backend.destroy_context(id)
        }
        if self.allow_shared_attachments {
            self.committed = 0;
        }
        self.scratch = Vec::new();
        self.negotiated = 0;
    }
    /// Simulate a driver selection in the lab only. No transport is allowed
    /// to advertise this incomplete feature set. VIRGL is required for
    /// context_init. The lab blob subset requires explicit context initialization.
    pub fn select_lab_features(&mut self, bits: u64) -> Result<(), String> {
        if self.negotiated != 0
            || self.fatal.is_some()
            || bits & VIRGL == 0
            || bits & !(VIRGL | CONTEXT_INIT | RESOURCE_BLOB) != 0
            || (bits & RESOURCE_BLOB != 0 && bits & CONTEXT_INIT == 0)
        {
            return Err("invalid or repeated lab negotiation".into());
        }
        self.negotiated = bits;
        Ok(())
    }

    /// Permit attaching a single 3D texture to multiple live contexts
    /// simultaneously (required by Android minigbm / SurfaceFlinger / HWC).
    /// Disabled by default so isolated lab tests preserve single-owner checks.
    pub fn set_shared_attachments(&mut self, allow: bool) {
        self.allow_shared_attachments = allow;
        self.audit = (allow && std::env::var_os("REMU_GPU_AUDIT").as_deref() == Some("1".as_ref()))
            .then(audit::Audit::new);
        if allow && self.next < 0x1_0000 {
            self.next = 0x1_0000;
        }
    }

    pub fn is_software(&self, id: u32) -> bool {
        self.software.contains_key(&id)
    }

    /// Mirror only successful changes to the bounded Gpu2d table. Linux
    /// virtgpu_gem_object_open/close also attach/detach dumb buffers.
    pub fn process_software(
        &mut self,
        gpu: &mut crate::Gpu2d,
        cmd: &[u8],
        memory: &dyn crate::GuestMemory,
    ) -> Vec<u8> {
        let op = word(cmd, 0).unwrap_or_default();
        let id = word(cmd, 24).unwrap_or_default();
        if op == 0x101 && (self.textures.contains_key(&id) || self.blobs.contains_key(&id)) {
            return response(cmd, BAD_ID, &[]);
        }
        let out = gpu.process(cmd, memory);
        if word(&out, 0) == Ok(OK_NODATA) {
            if op == 0x101 {
                self.software.entry(id).or_default();
            } else if op == UNREF {
                self.software.remove(&id);
            }
        }
        out
    }

    pub fn failure(&self) -> Option<&str> {
        self.fatal.as_deref()
    }
    pub fn live(&self) -> (usize, usize) {
        (self.contexts.len(), self.textures.len() + self.blobs.len())
    }

    /// Return `[width, height]` if `guest_id` is a live 3D texture/ColorBuffer.
    pub fn texture_size(&self, guest_id: u32) -> Option<[u32; 2]> {
        self.textures.get(&guest_id).map(|t| t.size)
    }

    /// Read a live 3D ColorBuffer into `out` as packed `0xFFRRGGBB` host pixels
    /// for presentation on `HostDisplay`, returning exact timing breakdown.
    ///
    /// Reads RGBA bytes directly into `out`'s memory and converts in-place,
    /// avoiding a scratch-buffer copy.
    pub fn read_scanout_pixels_profiled(
        &mut self,
        guest_id: u32,
        out: &mut Vec<u32>,
    ) -> Result<ScanoutTiming, String> {
        let t = self
            .textures
            .get(&guest_id)
            .ok_or_else(|| format!("unknown 3D scanout resource {guest_id}"))?;
        if !t.initialized || self.fatal.is_some() || self.primary_pending.is_some() {
            return Err("scanout not ready".into());
        }
        let [w, h] = t.size;
        let len = t.len;
        let host_id = t.id;
        let ctx = t
            .owners
            .iter()
            .next()
            .copied()
            .or_else(|| self.contexts.values().next().copied())
            .unwrap_or(0);
        let count = (w as usize).checked_mul(h as usize).ok_or("overflow")?;
        let mut resized_alloc = false;
        if out.capacity() < count {
            out.try_reserve_exact(count - out.len())
                .map_err(|_| "scanout allocation failed")?;
            resized_alloc = true;
        }
        if count.checked_mul(size_of::<u32>()) != Some(len) {
            return Err("invalid RGBA byte length".into());
        }
        out.resize(count, 0);
        let t0 = Instant::now();
        // SAFETY: exactly len initialized bytes, u32 has no padding and
        // accepts every bit pattern. The exclusive byte borrow ends before
        // word conversion. Native detaches the synchronous iov on return.
        let bytes = unsafe { std::slice::from_raw_parts_mut(out.as_mut_ptr().cast::<u8>(), len) };
        if let Err(err) = self.backend.transfer(ctx, host_id, [w, h], false, bytes) {
            out.clear();
            return Err(err);
        }
        let readback_us = t0.elapsed().as_micros() as u64;
        let t1 = Instant::now();
        for pixel in out.iter_mut() {
            *pixel = (u32::from_be(*pixel) >> 8) | 0xff00_0000;
        }
        let convert_us = t1.elapsed().as_micros() as u64;
        Ok(ScanoutTiming {
            dims: [w, h],
            bytes_read: len as u64,
            readback_us,
            convert_us,
            resized_alloc,
        })
    }

    /// Read a live 3D ColorBuffer into `out` as packed `0xFFRRGGBB` host pixels
    /// for presentation on `HostDisplay`.
    pub fn read_scanout_pixels(
        &mut self,
        guest_id: u32,
        out: &mut Vec<u32>,
    ) -> Result<[u32; 2], String> {
        Ok(self.read_scanout_pixels_profiled(guest_id, out)?.dims)
    }

    /// Number of currently pending (uncompleted) fences across all timelines.
    pub fn pending_fences(&self) -> usize {
        self.pending.len()
    }

    /// Poll all pending fences without blocking and return every key that
    /// completed since the last poll (in deterministic token order).
    /// Stale or duplicate completions are harmlessly ignored.
    pub fn poll_fences(&mut self, now: Instant) -> Vec<FenceKey> {
        if self.fatal.is_some() {
            return Vec::new();
        }
        let mut completed = Vec::new();
        let mut timed_out = false;
        for (&key, &start) in &self.pending {
            if self.backend.completed(key) {
                completed.push(key);
            } else if now.saturating_duration_since(start) >= FENCE_TIMEOUT {
                timed_out = true;
            }
        }
        for &key in &completed {
            self.pending.remove(&key);
            if self.primary_pending == Some(key) {
                self.primary_pending = None;
                self.qsri_wakeup = None;
            }
            self.backend.cancel_fence_key(key);
        }
        if !timed_out && self.qsri_wakeup.is_some_and(|due| now >= due) {
            self.qsri_wakeup = None;
            if let Some((owner, 0)) = self.primary_pending.and_then(|key| key.timeline) {
                self.wake_present_owner(owner);
            }
        }
        if timed_out {
            self.fatal = Some("GPU fence deadline exceeded".into());
        }
        completed
    }

    /// Issue a standalone fence on the given timeline (global or `(host_ctx, ring)`).
    /// Enforces `MAX_PENDING_FENCES` backpressure and unique generation-tagged tokens.
    pub fn issue_fence(&mut self, timeline: Option<(u32, u8)>) -> Result<FenceKey, String> {
        if let Some(err) = &self.fatal {
            return Err(err.clone());
        }
        if self.pending.len() >= MAX_PENDING_FENCES {
            return Err("GPU fence queue full".into());
        }
        if let Some((ctx, ring)) = timeline {
            if ring >= 2 || !self.contexts.values().any(|&h| h == ctx) {
                return Err("invalid fence context or ring".into());
            }
        }
        let next = self
            .sequence
            .checked_add(1)
            .ok_or_else(|| "GPU fence budget exhausted".to_string())?;
        self.sequence = next;
        let key = FenceKey {
            token: (u64::from(self.generation) << 32) | u64::from(next),
            timeline,
        };
        if let Err(e) = self.backend.begin_fence(key) {
            self.fatal = Some(e.clone());
            return Err(e);
        }
        self.pending.insert(key, Instant::now());
        Ok(key)
    }

    /// Issue a fence addressed by guest context ID and ring index (0 or 1).
    pub fn issue_guest_fence(&mut self, guest_ctx: u32, ring: u8) -> Result<FenceKey, String> {
        let host = *self
            .contexts
            .get(&guest_ctx)
            .ok_or_else(|| "unknown guest context".to_string())?;
        self.issue_fence(Some((host, ring)))
    }

    fn max_bytes(&self) -> usize {
        if self.allow_shared_attachments {
            LIVE_MAX_BYTES
        } else {
            MAX_BYTES
        }
    }
    fn max_resources(&self) -> usize {
        if self.allow_shared_attachments {
            LIVE_MAX_RESOURCES
        } else {
            64
        }
    }
    fn max_entries(&self) -> usize {
        if self.allow_shared_attachments {
            LIVE_MAX_ENTRIES
        } else {
            MAX_ENTRIES
        }
    }
    fn allocate(&mut self) -> Wire<u32> {
        let (base, cap) = if self.allow_shared_attachments {
            (0x1_0000, 4096)
        } else {
            (16, 1024)
        };
        if self.next >= base + cap {
            return Err(OOM);
        }
        let id = self.next;
        self.next += 1;
        Ok(id)
    }

    /// Poll without blocking. The transport retains its head until this
    /// returns true. One in-flight primary response preserves split-queue order
    /// while `poll_fences` also services independent timelines.
    pub fn ready(&mut self, now: Instant) -> bool {
        if self.fatal.is_some() {
            return false;
        }
        let _ = self.poll_fences(now);
        self.fatal.is_none() && self.primary_pending.is_none()
    }

    /// Prepare a response. Only publish it after ready() returns true.
    pub fn process(&mut self, cmd: &[u8], dma: &dyn Dma, capacity: usize) -> Vec<u8> {
        self.process_with(cmd, capacity, |s| s.execute(cmd, dma))
    }

    /// FLUSH drives display damage only. Even off-screen buffers must pass
    /// validation and the usual fence path before publishing a response.
    pub fn process_flush(
        &mut self,
        cmd: &[u8],
        capacity: usize,
        active: Option<u32>,
        out: &mut Vec<u32>,
    ) -> (Vec<u8>, Option<ScanoutTiming>) {
        let mut timing = None;
        let response = self.process_with(cmd, capacity, |s| {
            require(
                s.allow_shared_attachments
                    && cmd.len() == 48
                    && word(cmd, 0)? == 0x104
                    && word(cmd, 44)? == 0,
            )?;
            let id = word(cmd, 40)?;
            let [w, h] = s.texture_size(id).ok_or(BAD_ID)?;
            for (offset, limit) in [(24, w), (28, h)] {
                let size = word(cmd, offset + 8)?;
                require(
                    size > 0
                        && word(cmd, offset)?
                            .checked_add(size)
                            .is_some_and(|end| end <= limit),
                )?;
            }
            if active == Some(id) {
                timing = Some(
                    s.read_scanout_pixels_profiled(id, out)
                        .map_err(|_| ERR_UNSPEC)?,
                );
            }
            Ok((OK_NODATA, Vec::new()))
        });
        (response, timing)
    }

    fn process_with(
        &mut self,
        cmd: &[u8],
        capacity: usize,
        execute: impl FnOnce(&mut Self) -> Wire<(u32, Vec<u8>)>,
    ) -> Vec<u8> {
        if capacity < 24 || self.fatal.is_some() || self.primary_pending.is_some() {
            return Vec::new();
        }
        if cmd.len() < 24 || cmd[21..24] != [0; 3] {
            return response(&[], INVALID, &[]);
        }
        let flags = word(cmd, 4).unwrap_or_default();
        let timeline = match flags {
            0 | 1 if cmd[20] == 0 => None,
            3 if cmd[20] < 2
                && self.negotiated & CONTEXT_INIT != 0
                && matches!(word(cmd, 0), Ok(SUBMIT | TO_HOST | FROM_HOST)) =>
            {
                let Some(&owner) = self.contexts.get(&word(cmd, 16).unwrap_or_default()) else {
                    return response(&[], INVALID_CTX, &[]);
                };
                Some((owner, cmd[20]))
            }
            _ => return response(&[], INVALID, &[]),
        };
        if self.negotiated & VIRGL == 0 {
            return response(cmd, ERR_UNSPEC, &[]);
        }
        // Reject before mutation. In particular a failed fenced UNREF must
        // leave its resource and the transport scanout intact.
        if flags != 0 && self.pending.len() >= MAX_PENDING_FENCES {
            return response(cmd, OOM, &[]);
        }
        let result = if word(cmd, 0) == Ok(MAP_BLOB) && capacity < 32 {
            Err(INVALID)
        } else {
            execute(self)
        };
        if self.fatal.is_some() {
            return Vec::new();
        }
        if flags != 0 {
            let Some(next) = self.sequence.checked_add(1) else {
                self.fatal = Some("GPU fence budget exhausted".into());
                return Vec::new();
            };
            self.sequence = next;
            let key = FenceKey {
                token: (u64::from(self.generation) << 32) | u64::from(next),
                timeline,
            };
            self.pending.insert(key, Instant::now());
            self.primary_pending = Some(key);
            // A QSRI export waits for a presentation on ring zero. Its
            // producer's ASG notification can be behind this queue head.
            self.qsri_wakeup = (self.allow_shared_attachments
                && result.is_ok()
                && matches!(timeline, Some((_, 0)))
                && word(cmd, 0) == Ok(SUBMIT)
                && word(cmd, 32) == Ok(0xa002))
            .then(|| Instant::now() + Duration::from_millis(100));
            if let Err(e) = self.backend.begin_fence(key) {
                self.fatal = Some(e);
                return Vec::new();
            }
        }
        let mut out = match result {
            Ok((kind, payload)) if payload.len() <= capacity - 24 => response(cmd, kind, &payload),
            Ok(_) => response(cmd, INVALID, &[]),
            Err(code) => response(cmd, code, &[]),
        };
        // Preserve the staging cache during churn. Drop only once all
        // contexts and resources have gone away, in either release order.
        if matches!(word(cmd, 0), Ok(UNREF | CTX_DESTROY)) && self.live() == (0, 0) {
            self.scratch = Vec::new();
        }
        out[20] = cmd[20];
        out
    }

    fn execute(&mut self, c: &[u8], dma: &dyn Dma) -> Wire<(u32, Vec<u8>)> {
        let op = word(c, 0)?;
        let ctx = word(c, 16)?;
        let arg = |i: usize| word(c, 24 + 4 * i);
        let exact = |n| require(c.len() == n);
        match op {
            GET_CAPSET_INFO => {
                exact(32)?;
                require(arg(1)? == 0)?;
                let (id, data) = self.caps.get(arg(0)? as usize).ok_or(INVALID)?;
                return Ok((
                    0x1102,
                    [*id, 0, data.len() as u32, 0]
                        .into_iter()
                        .flat_map(u32::to_le_bytes)
                        .collect(),
                ));
            }
            GET_CAPSET => {
                exact(32)?;
                let id = arg(0)?;
                require(arg(1)? == 0)?;
                let (_, data) = self.caps.iter().find(|x| x.0 == id).ok_or(INVALID)?;
                return Ok((0x1103, data.clone()));
            }
            CTX_CREATE => {
                exact(96)?;
                if ctx == 0 || self.contexts.contains_key(&ctx) {
                    return Err(INVALID_CTX);
                }
                let cap = arg(1)?;
                // Debug name is opaque and never sent to native logging.
                require(
                    arg(0)? <= 64
                        && (cap == 0
                            || (self.negotiated & CONTEXT_INIT != 0
                                && self.caps.iter().any(|x| x.0 == cap))),
                )?;
                let limit = if self.allow_shared_attachments {
                    LIVE_MAX_CONTEXTS
                } else {
                    MAX_CONTEXTS
                };
                if self.contexts.len() >= limit {
                    return Err(OOM);
                }
                let host = self.allocate()?;
                self.backend
                    .create_context(host, cap)
                    .map_err(|_| ERR_UNSPEC)?;
                self.contexts.insert(ctx, host);
                self.context_caps.insert(host, cap);
                if self.audit.is_some() {
                    self.context_hints.insert(host, audit::context_hint(c));
                }
            }
            CTX_DESTROY => {
                exact(24)?;
                let host = *self.contexts.get(&ctx).ok_or(INVALID_CTX)?;
                if self.allow_shared_attachments {
                    // Linux can destroy a DRM context before releasing the GEM
                    // mapping. Stop native consumers but keep the object pinned
                    // until UNMAP/UNREF, or device reset.
                    self.detach_context_blobs(host);
                } else {
                    while let Some(id) = self
                        .blobs
                        .iter()
                        .find_map(|(&id, b)| b.belongs(host).then_some(id))
                    {
                        self.retire_blob(id)?;
                    }
                }
                self.pending
                    .retain(|k, _| k.timeline.is_none_or(|(owner, _)| owner != host));
                if self
                    .primary_pending
                    .is_some_and(|k| k.timeline.is_some_and(|(owner, _)| owner == host))
                {
                    self.primary_pending = None;
                }
                self.backend.cancel_context_fences(host);
                self.context_caps.remove(&host);
                self.contexts.remove(&ctx);

                for owners in self.software.values_mut() {
                    owners.remove(&host);
                }
                for t in self.textures.values_mut() {
                    let _ = t.detach_ctx(host, &mut *self.backend);
                }
                self.backend.destroy_context(host);
                if let Some(a) = &mut self.audit {
                    let hint = self.context_hints.remove(&host).unwrap_or("other");
                    for (&guest, blob) in &self.blobs {
                        if let Blob::Host {
                            id,
                            creator,
                            blob_id: 0,
                            size,
                            ..
                        } = blob
                        {
                            if *creator == host {
                                a.record_ring_event(RingOp::Destroy, guest, *id, host, hint, *size);
                            }
                        }
                    }
                }
            }
            CREATE => {
                exact(72)?;
                let id = arg(0)?;
                if id == 0
                    || self.is_software(id)
                    || self.textures.contains_key(&id)
                    || self.blobs.contains_key(&id)
                {
                    return Err(BAD_ID);
                }
                // PIPE_TEXTURE_2D, VIRGL_FORMAT_R8G8B8A8_UNORM.
                // Permit exact minigbm/HWC/screencap bind bits observed from Android 17:
                // RENDER_TARGET (0x2), SAMPLER_VIEW (0x8), SCANOUT (0x40000),
                // LINEAR (0x100000), plus SW read/write staging bits (0x10000000 | 0x40000000)
                // -> 0x5014000A.
                const ALLOWED_BIND: u32 =
                    0x2 | 0x8 | 0x4_0000 | 0x10_0000 | 0x1000_0000 | 0x4000_0000;
                let bind = arg(3)?;
                // Android 17 screenrecord requests this exact RGBA render target.
                // Bind hints are never forwarded to the renderer. Keep the usual
                // validation, budget, zero initialization and isolated lab mask.
                let recording = self.allow_shared_attachments && bind == 0x1810_000A;
                require(
                    arg(1)? == 2
                        && arg(2)? == 67
                        && bind != 0
                        && (recording || (bind & !ALLOWED_BIND) == 0)
                        && arg(6)? == 1
                        && arg(7)? == 1
                        && c[56..] == [0; 16],
                )?;
                let (w, h) = (arg(4)?, arg(5)?);
                require((1..=2048).contains(&w) && (1..=2048).contains(&h))?;
                let len = (w as usize)
                    .checked_mul(h as usize)
                    .and_then(|v| v.checked_mul(4))
                    .ok_or(OOM)?;
                let total = self.committed.checked_add(len).ok_or(OOM)?;
                if total > self.max_bytes() || self.live().1 >= self.max_resources() {
                    return Err(OOM);
                }
                let host = if self.allow_shared_attachments {
                    if id >= 0x1_0000 {
                        return Err(BAD_ID);
                    }
                    self.used_colors.resize(1024, 0);
                    let word = &mut self.used_colors[id as usize / 64];
                    let bit = 1u64 << (id % 64);
                    if *word & bit != 0 {
                        return Err(BAD_ID);
                    }
                    if self.scratch.capacity() < len {
                        self.scratch
                            .try_reserve_exact(len - self.scratch.len())
                            .map_err(|_| OOM)?;
                    }
                    *word |= bit;
                    // Android minigbm / SurfaceFlinger reference ColorBuffers
                    // by the guest virtio-gpu resource ID directly.
                    id
                } else {
                    self.allocate()?
                };
                self.backend
                    .create_rgba(host, w, h)
                    .map_err(|_| ERR_UNSPEC)?;
                if self.allow_shared_attachments {
                    // Pinned transfer_write_iov ignores ctx and waits for the
                    // Vulkan copy fence. Clear the entire native allocation
                    // before publishing it, even when staging storage is reused.
                    self.scratch.clear();
                    self.scratch.resize(len, 0);
                    if self
                        .backend
                        .transfer(0, host, [w, h], true, &mut self.scratch)
                        .is_err()
                    {
                        self.backend.unref(host);
                        return Err(ERR_UNSPEC);
                    }
                }
                self.committed = total;
                self.peak_bytes = self.peak_bytes.max(total);
                self.color_creates += 1;
                self.textures.insert(
                    id,
                    Texture {
                        id: host,
                        owners: BTreeSet::new(),
                        initialized: self.allow_shared_attachments,
                        size: [w, h],
                        len,
                        spans: Vec::new(),
                    },
                );
            }
            CREATE_BLOB | MAP_BLOB | UNMAP_BLOB | SUBMIT => {
                return self.blob_command(c, dma, op, ctx)
            }
            UNREF => {
                exact(32)?;
                require(arg(1)? == 0)?;
                let id = arg(0)?;
                if self.blobs.contains_key(&id) {
                    self.retire_blob(id)?;
                    return Ok((OK_NODATA, Vec::new()));
                }
                let mut t = self.textures.remove(&id).ok_or(BAD_ID)?;
                if self.allow_shared_attachments {
                    self.committed = self.committed.saturating_sub(t.len);
                }
                t.detach_all(&mut *self.backend);
                self.backend.unref(t.id);
                self.color_unrefs += 1;
            }
            ATTACH | DETACH => {
                exact(32)?;
                require(arg(1)? == 0)?;
                let host = *self.contexts.get(&ctx).ok_or(INVALID_CTX)?;
                let id = arg(0)?;
                if let Some(owners) = self.software.get_mut(&id) {
                    if op == ATTACH {
                        require(owners.insert(host))?;
                    } else if !owners.remove(&host) {
                        return Err(INVALID_CTX);
                    }
                    return Ok((OK_NODATA, Vec::new()));
                }
                if self.blobs.contains_key(&id) {
                    self.blob_attachment(id, host, op == ATTACH)?;
                    return Ok((OK_NODATA, Vec::new()));
                }
                let t = self.textures.get_mut(&id).ok_or(BAD_ID)?;
                if op == ATTACH {
                    require(!t.owners.contains(&host))?;
                    require(self.allow_shared_attachments || t.owners.is_empty())?;
                    self.backend.attachment(host, t.id, true);
                    t.owners.insert(host);
                } else if !t.detach_ctx(host, &mut *self.backend) {
                    return Err(INVALID_CTX);
                }
            }
            BACK | UNBACK => {
                let max_entries = self.max_entries();
                let max_bytes = self.max_bytes();
                let t = self.textures.get_mut(&arg(0)?).ok_or(BAD_ID)?;
                if op == UNBACK {
                    exact(32)?;
                    require(arg(1)? == 0 && !t.spans.is_empty())?;
                    t.spans = Vec::new();
                } else {
                    let n = arg(1)? as usize;
                    require(t.spans.is_empty() && (1..=max_entries).contains(&n))?;
                    exact(32 + 16 * n)?;
                    let (spans, total) = spans(&c[32..], dma, max_entries, max_bytes)?;
                    require(total >= t.len)?;
                    t.spans = spans;
                }
            }
            TO_HOST | FROM_HOST => {
                exact(72)?;
                let host = *self.contexts.get(&ctx).ok_or(INVALID_CTX)?;
                let t = self.textures.get_mut(&arg(8)?).ok_or(BAD_ID)?;
                if !t.owners.contains(&host) {
                    return Err(INVALID_CTX);
                }
                let [w, h] = t.size;
                // This subset accepts only full, tightly packed level-zero surfaces.
                require(
                    c[24..36] == [0; 12]
                        && arg(3)? == w
                        && arg(4)? == h
                        && arg(5)? == 1
                        && arg(9)? == 0,
                )?;
                require(
                    (arg(10)? == 0 || arg(10)? == w * 4)
                        && (arg(11)? == 0 || arg(11)? as usize == t.len),
                )?;
                let offset = u64::from(arg(6)?) | u64::from(arg(7)?) << 32;
                let end = offset.checked_add(t.len as u64).ok_or(INVALID)?;
                require(
                    end <= t.spans.iter().map(|s| s.1 as u64).sum()
                        && t.spans.iter().all(|&(b, l)| dma.contains(b, l)),
                )?;
                let upload = op == TO_HOST;
                if !upload && !t.initialized {
                    return Err(INVALID);
                }
                let data = &mut self.scratch;
                if data.len() < t.len {
                    data.try_reserve_exact(t.len - data.len())
                        .map_err(|_| OOM)?
                }
                data.resize(t.len, 0);

                if upload {
                    copy(dma, t, offset, data, true)?;
                    t.initialized = false;
                } else {
                    data.fill(0)
                }
                self.backend
                    .transfer(host, t.id, t.size, upload, data)
                    .map_err(|_| ERR_UNSPEC)?;
                if upload {
                    t.initialized = true;
                } else {
                    copy(dma, t, offset, data, false)?
                }
            }
            _ => return Err(ERR_UNSPEC),
        }
        Ok((OK_NODATA, Vec::new()))
    }
}

fn copy(dma: &dyn Dma, t: &Texture, mut skip: u64, mut data: &mut [u8], upload: bool) -> Wire<()> {
    for &(base, len) in &t.spans {
        if skip >= len as u64 {
            skip -= len as u64;
            continue;
        }
        let n = data.len().min(len - skip as usize);
        let (part, rest) = data.split_at_mut(n);
        let ok = if upload {
            dma.read(base + skip, part)
        } else {
            dma.write(base + skip, part)
        };
        if !ok {
            return Err(ERR_UNSPEC);
        }
        data = rest;
        if data.is_empty() {
            return Ok(());
        }
        skip = 0;
    }
    Err(INVALID)
}
impl Drop for Gpu3d {
    fn drop(&mut self) {
        if self.allow_shared_attachments {
            let colors: usize = self.textures.values().map(|t| t.len).sum();
            eprintln!("[gpu-lab] resources created={} unrefs={} colors={} color_bytes={} blobs={} blob_bytes={} peak_combined={} scratch={} contexts={}",self.color_creates,self.color_unrefs,self.textures.len(),colors,self.blobs.len(),self.committed.saturating_sub(colors),self.peak_bytes,self.scratch.capacity(),self.contexts.len());
        }

        self.report("shutdown");
        self.reset();
        self.report("reset");
    }
}

type Spans = Vec<(u64, usize)>;
fn spans(
    bytes: &[u8],
    dma: &dyn Dma,
    max_entries: usize,
    max_bytes: usize,
) -> Wire<(Spans, usize)> {
    let n = bytes.len() / 16;
    require(n <= max_entries && bytes.len() == n * 16)?;
    let mut spans = Vec::with_capacity(n);
    let mut total = 0usize;
    for e in bytes.as_chunks::<16>().0 {
        let base = u64::from(word(e, 0)?) | u64::from(word(e, 4)?) << 32;
        let len = word(e, 8)? as usize;
        let end = base.checked_add(len as u64).ok_or(INVALID)?;
        total = total.checked_add(len).ok_or(INVALID)?;
        require(word(e, 12)? == 0 && len > 0 && total <= max_bytes && dma.contains(base, len))?;
        require(
            !spans
                .iter()
                .any(|&(b, l): &(u64, usize)| base < b + l as u64 && b < end),
        )?;
        spans.push((base, len));
    }
    Ok((spans, total))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct NoDma;
    impl Dma for NoDma {
        fn contains(&self, _gpa: u64, _len: usize) -> bool {
            false
        }
        fn read(&self, _gpa: u64, _data: &mut [u8]) -> bool {
            false
        }
        fn write(&self, _gpa: u64, _data: &[u8]) -> bool {
            false
        }
    }

    #[derive(Default)]
    struct MockLive {
        image: std::rc::Rc<std::cell::RefCell<Vec<u8>>>,
        fail_upload: std::rc::Rc<std::cell::Cell<bool>>,
        contexts: Vec<u32>,
        textures: Vec<u32>,
        blobs: Vec<(u32, u64, u64)>,
        raw_submits: Vec<Vec<u8>>,
        map_info: u32,
        unrefd: Vec<u32>,
    }

    impl Backend for MockLive {
        fn create_context(&mut self, id: u32, _capset: u32) -> Result<(), String> {
            self.contexts.push(id);
            Ok(())
        }
        fn destroy_context(&mut self, _id: u32) {}
        fn create_rgba(&mut self, id: u32, _w: u32, _h: u32) -> Result<(), String> {
            self.textures.push(id);
            Ok(())
        }
        fn unref(&mut self, id: u32) {
            self.unrefd.push(id);
        }
        fn attachment(&mut self, _ctx: u32, _id: u32, _attach: bool) {}
        fn transfer(
            &mut self,
            _ctx: u32,
            _id: u32,
            _size: [u32; 2],
            upload: bool,
            data: &mut [u8],
        ) -> Result<(), String> {
            if upload {
                if self.fail_upload.get() {
                    return Err("upload failed".into());
                }
                *self.image.borrow_mut() = data.to_vec();
            } else {
                if self.image.borrow().len() != data.len() {
                    data[0] = 99;
                    return Err("short image".into());
                }
                data.copy_from_slice(&self.image.borrow());
            }
            Ok(())
        }
        fn create_ring(&mut self, _ctx: u32, _id: u32, _size: u64) -> Result<(), String> {
            Ok(())
        }
        fn create_blob_host(
            &mut self,
            _ctx: u32,
            id: u32,
            blob_id: u64,
            size: u64,
        ) -> Result<(), String> {
            self.blobs.push((id, blob_id, size));
            Ok(())
        }
        fn map_ring(&mut self, _id: u32, _slot: aperture::Slot) -> Result<(), String> {
            Ok(())
        }
        fn map_blob_info(&self, _id: u32) -> u32 {
            self.map_info
        }
        fn unmap_ring(&mut self, _id: u32, _slot: aperture::Slot) -> Result<(), String> {
            Ok(())
        }
        fn asg(&mut self, _ctx: u32, _id: u32, _op: asg::Operation) -> Result<(), String> {
            Ok(())
        }
        fn submit_raw(&mut self, _ctx: u32, payload: &[u8]) -> Result<(), String> {
            self.raw_submits.push(payload.to_vec());
            Ok(())
        }
        fn begin_fence(&mut self, _key: FenceKey) -> Result<(), String> {
            Ok(())
        }
        fn completed(&self, _key: FenceKey) -> bool {
            true
        }
        fn cancel_fence(&mut self) {}
    }

    fn capset() -> Vec<(u32, Vec<u8>)> {
        let mut c3 = vec![0u8; 120];
        for (offset, value) in [(0, 1), (4, asg::RING), (8, asg::BUFFER), (20, 4096)] {
            put_u32(&mut c3, offset, value);
        }
        vec![(3, c3)]
    }

    fn hdr(op: u32, ctx: u32, len: usize) -> Vec<u8> {
        let mut v = vec![0u8; len];
        v[0..4].copy_from_slice(&op.to_le_bytes());
        v[16..20].copy_from_slice(&ctx.to_le_bytes());
        v
    }

    fn put_u32(v: &mut [u8], off: usize, val: u32) {
        v[off..off + 4].copy_from_slice(&val.to_le_bytes());
    }

    fn put_u64(v: &mut [u8], off: usize, val: u64) {
        v[off..off + 8].copy_from_slice(&val.to_le_bytes());
    }

    #[test]
    fn recording_bind_is_live_only_and_exact() {
        let mut gpu = Gpu3d::new(Box::new(MockLive::default()), capset()).unwrap();
        gpu.select_lab_features(VIRGL | CONTEXT_INIT | RESOURCE_BLOB)
            .unwrap();
        let mut c = hdr(CREATE, 0, 72);
        for (offset, value) in [
            (24, 119),
            (28, 2),
            (32, 67),
            (36, 0x1810_000a),
            (40, 360),
            (44, 800),
            (48, 1),
            (52, 1),
        ] {
            put_u32(&mut c, offset, value);
        }
        let submit = |gpu: &mut Gpu3d, cmd: &[u8]| {
            let r = gpu.process(cmd, &NoDma, 64);
            u32::from_le_bytes(r[..4].try_into().unwrap())
        };
        assert_eq!(submit(&mut gpu, &c), 0x1205);
        gpu.set_shared_attachments(true);
        put_u32(&mut c, 36, 0x1810_000b);
        assert_eq!(submit(&mut gpu, &c), 0x1205);
        put_u32(&mut c, 36, 0x1810_000a);
        assert_eq!(submit(&mut gpu, &c), OK_NODATA);
        assert_eq!(gpu.texture_size(119), Some([360, 800]));
    }

    #[test]
    fn live_mode_uses_guest_id_reclaims_memory_and_supports_wc_blobs() {
        let mock = MockLive {
            map_info: 3, // VIRTIO_GPU_MAP_CACHE_WC
            ..Default::default()
        };
        let image = mock.image.clone();
        *image.borrow_mut() = vec![0xa5; 16];
        let mut gpu = Gpu3d::new(Box::new(mock), capset()).unwrap();
        gpu.select_lab_features(VIRGL | CONTEXT_INIT | RESOURCE_BLOB)
            .unwrap();
        gpu.set_shared_attachments(true);

        // Context gets host ID >= 0x1_0000 so it never collides with guest ColorBuffer IDs.
        let mut ctx = hdr(CTX_CREATE, 6, 96);
        put_u32(&mut ctx, 24, 4);
        put_u32(&mut ctx, 28, 3);
        let resp = gpu.process(&ctx, &NoDma, 64);
        assert_eq!(
            u32::from_le_bytes(resp[0..4].try_into().unwrap()),
            OK_NODATA
        );

        // 3D texture uses guest ID 11 directly as its ColorBuffer handle.
        // Includes exact Android 17 screencap bind bits (0x5014_000A).
        let mut create = hdr(CREATE, 0, 72);
        put_u32(&mut create, 24, 11);
        put_u32(&mut create, 28, 2); // PIPE_TEXTURE_2D
        put_u32(&mut create, 32, 67); // R8G8B8A8_UNORM
        put_u32(&mut create, 36, 0x5014_000A);
        put_u32(&mut create, 40, 2);
        put_u32(&mut create, 44, 2);
        put_u32(&mut create, 48, 1);
        put_u32(&mut create, 52, 1);
        let resp = gpu.process(&create, &NoDma, 64);
        assert_eq!(
            u32::from_le_bytes(resp[0..4].try_into().unwrap()),
            OK_NODATA
        );
        assert_eq!(gpu.texture_size(11), Some([2, 2]));

        assert_eq!(*image.borrow(), [0; 16]);
        *image.borrow_mut() = [0x12, 0x34, 0x56, 0x78].repeat(4);
        // Profiled scanout readback converts RGBA8 -> 0xFFRRGGBB and reuses buffers.
        let mut pixels = Vec::new();
        let t1 = gpu.read_scanout_pixels_profiled(11, &mut pixels).unwrap();
        assert_eq!(t1.dims, [2, 2]);
        assert_eq!(t1.bytes_read, 16);
        assert!(t1.resized_alloc);
        assert_eq!(pixels, vec![0xFF123456; 4]);
        let t2 = gpu.read_scanout_pixels_profiled(11, &mut pixels).unwrap();
        assert!(!t2.resized_alloc);

        // UNREF reclaims committed memory in live mode.
        let mut unref = hdr(UNREF, 0, 32);
        put_u32(&mut unref, 24, 11);
        let resp = gpu.process(&unref, &NoDma, 64);
        assert_eq!(
            u32::from_le_bytes(resp[0..4].try_into().unwrap()),
            OK_NODATA
        );
        assert_eq!(gpu.committed, 0);

        // Nonzero blob_id host3D blob succeeds in live mode and reports WC map_info=3.
        let mut blob = hdr(CREATE_BLOB, 6, 56);
        put_u32(&mut blob, 24, 20);
        put_u32(&mut blob, 28, 2); // HOST3D
        put_u32(&mut blob, 32, 1); // USE_MAPPABLE
        put_u64(&mut blob, 40, 7); // nonzero blob_id
        put_u64(&mut blob, 48, 4096);
        let resp = gpu.process(&blob, &NoDma, 64);
        assert_eq!(
            u32::from_le_bytes(resp[0..4].try_into().unwrap()),
            OK_NODATA
        );

        let mut map = hdr(MAP_BLOB, 0, 40);
        put_u32(&mut map, 24, 20);
        put_u64(&mut map, 32, 0);
        let resp = gpu.process(&map, &NoDma, 64);
        assert_eq!(u32::from_le_bytes(resp[0..4].try_into().unwrap()), 0x1106);
        assert_eq!(u64::from_le_bytes(resp[24..32].try_into().unwrap()), 3);

        // Raw 12-byte GFXSTREAM_CREATE_EXPORT_SYNC (0x9000) is forwarded cleanly.
        let mut sync = hdr(SUBMIT, 6, 44);
        put_u32(&mut sync, 24, 12);
        put_u32(&mut sync, 32, 0x9000);
        let resp = gpu.process(&sync, &NoDma, 64);
        assert_eq!(
            u32::from_le_bytes(resp[0..4].try_into().unwrap()),
            OK_NODATA
        );

        // UNREF also reclaims blob committed memory.
        let mut unref_b = hdr(UNREF, 0, 32);
        put_u32(&mut unref_b, 24, 20);
        let resp = gpu.process(&unref_b, &NoDma, 64);
        assert_eq!(
            u32::from_le_bytes(resp[0..4].try_into().unwrap()),
            OK_NODATA
        );
        assert_eq!(gpu.committed, 0);
    }

    struct RamDma {
        bytes: std::cell::RefCell<[u8; 64]>,
    }
    impl Dma for RamDma {
        fn contains(&self, gpa: u64, len: usize) -> bool {
            gpa.checked_add(len as u64).is_some_and(|e| e <= 64)
        }
        fn read(&self, gpa: u64, data: &mut [u8]) -> bool {
            let b = self.bytes.borrow();
            data.copy_from_slice(&b[gpa as usize..gpa as usize + data.len()]);
            true
        }
        fn write(&self, gpa: u64, data: &[u8]) -> bool {
            let mut b = self.bytes.borrow_mut();
            b[gpa as usize..gpa as usize + data.len()].copy_from_slice(data);
            true
        }
    }

    #[test]
    fn live_from_host_zero_fills_before_submit_then_reads_gpu_pixels() {
        let mock = MockLive::default();
        let image = mock.image.clone();
        *image.borrow_mut() = vec![0xa5; 16];
        let mut gpu = Gpu3d::new(Box::new(mock), capset()).unwrap();
        gpu.select_lab_features(VIRGL | CONTEXT_INIT | RESOURCE_BLOB)
            .unwrap();
        gpu.set_shared_attachments(true);

        let ram = RamDma {
            bytes: std::cell::RefCell::new([0xAA; 64]),
        };

        let mut ctx = hdr(CTX_CREATE, 6, 96);
        put_u32(&mut ctx, 24, 4);
        put_u32(&mut ctx, 28, 3);
        assert_eq!(
            u32::from_le_bytes(gpu.process(&ctx, &ram, 64)[0..4].try_into().unwrap()),
            OK_NODATA
        );

        let mut create = hdr(CREATE, 0, 72);
        put_u32(&mut create, 24, 11);
        put_u32(&mut create, 28, 2);
        put_u32(&mut create, 32, 67);
        put_u32(&mut create, 36, 0x5014_000A);
        put_u32(&mut create, 40, 2);
        put_u32(&mut create, 44, 2);
        put_u32(&mut create, 48, 1);
        put_u32(&mut create, 52, 1);
        assert_eq!(
            u32::from_le_bytes(gpu.process(&create, &ram, 64)[0..4].try_into().unwrap()),
            OK_NODATA
        );

        let mut back = hdr(BACK, 0, 48);
        put_u32(&mut back, 24, 11);
        put_u32(&mut back, 28, 1);
        put_u64(&mut back, 32, 0);
        put_u32(&mut back, 40, 16);
        assert_eq!(
            u32::from_le_bytes(gpu.process(&back, &ram, 64)[0..4].try_into().unwrap()),
            OK_NODATA
        );

        let mut attach = hdr(ATTACH, 6, 32);
        put_u32(&mut attach, 24, 11);
        assert_eq!(
            u32::from_le_bytes(gpu.process(&attach, &ram, 64)[0..4].try_into().unwrap()),
            OK_NODATA
        );

        // Before any GPU SUBMIT on ctx 6, FROM_HOST must return explicit zeros.
        let mut from = hdr(FROM_HOST, 6, 72);
        put_u32(&mut from, 36, 2);
        put_u32(&mut from, 40, 2);
        put_u32(&mut from, 44, 1);
        put_u32(&mut from, 56, 11);
        assert_eq!(
            u32::from_le_bytes(gpu.process(&from, &ram, 64)[0..4].try_into().unwrap()),
            OK_NODATA
        );
        assert_eq!(&ram.bytes.borrow()[..16], &[0u8; 16]);

        // Unrelated GPU SUBMIT cannot make stale pixels visible.
        let mut sync = hdr(SUBMIT, 6, 44);
        put_u32(&mut sync, 24, 12);
        put_u32(&mut sync, 32, 0x9000);
        assert_eq!(
            u32::from_le_bytes(gpu.process(&sync, &ram, 64)[0..4].try_into().unwrap()),
            OK_NODATA
        );
        assert_eq!(
            u32::from_le_bytes(gpu.process(&from, &ram, 64)[0..4].try_into().unwrap()),
            OK_NODATA
        );
        assert_eq!(&ram.bytes.borrow()[..16], &[0; 16]);
        // Model a completed native ASG write with no virtio submit.
        *image.borrow_mut() = [0x12, 0x34, 0x56, 0x78].repeat(4);
        assert_eq!(word(&gpu.process(&from, &ram, 64), 0), Ok(OK_NODATA));
        assert_eq!(
            &ram.bytes.borrow()[..16],
            &[
                0x12, 0x34, 0x56, 0x78, 0x12, 0x34, 0x56, 0x78, 0x12, 0x34, 0x56, 0x78, 0x12, 0x34,
                0x56, 0x78
            ]
        );
    }

    #[test]
    fn live_shared_two_context_from_host_reads_asg_rendered_pixels() {
        let mock = MockLive::default();
        let fail = mock.fail_upload.clone();
        let image = mock.image.clone();
        *image.borrow_mut() = vec![0xa5; 16];
        let mut gpu = Gpu3d::new(Box::new(mock), capset()).unwrap();
        gpu.select_lab_features(VIRGL | CONTEXT_INIT | RESOURCE_BLOB)
            .unwrap();
        gpu.set_shared_attachments(true);

        let ram = RamDma {
            bytes: std::cell::RefCell::new([0xAA; 64]),
        };

        for ctx_id in [4u32, 6u32] {
            let mut ctx = hdr(CTX_CREATE, ctx_id, 96);
            put_u32(&mut ctx, 24, 4);
            put_u32(&mut ctx, 28, 3);
            assert_eq!(
                u32::from_le_bytes(gpu.process(&ctx, &ram, 64)[0..4].try_into().unwrap()),
                OK_NODATA
            );
        }

        let mut create = hdr(CREATE, 0, 72);
        put_u32(&mut create, 24, 37);
        put_u32(&mut create, 28, 2);
        put_u32(&mut create, 32, 67);
        put_u32(&mut create, 36, 0x5014_000A);
        put_u32(&mut create, 40, 2);
        put_u32(&mut create, 44, 2);
        put_u32(&mut create, 48, 1);
        put_u32(&mut create, 52, 1);
        assert_eq!(
            u32::from_le_bytes(gpu.process(&create, &ram, 64)[0..4].try_into().unwrap()),
            OK_NODATA
        );

        let mut back = hdr(BACK, 0, 48);
        put_u32(&mut back, 24, 37);
        put_u32(&mut back, 28, 1);
        put_u64(&mut back, 32, 0);
        put_u32(&mut back, 40, 16);
        assert_eq!(
            u32::from_le_bytes(gpu.process(&back, &ram, 64)[0..4].try_into().unwrap()),
            OK_NODATA
        );

        // First owner reads the cleared native allocation.
        let mut attach4 = hdr(ATTACH, 4, 32);
        put_u32(&mut attach4, 24, 37);
        assert_eq!(
            u32::from_le_bytes(gpu.process(&attach4, &ram, 64)[0..4].try_into().unwrap()),
            OK_NODATA
        );
        let mut from4 = hdr(FROM_HOST, 4, 72);
        put_u32(&mut from4, 36, 2);
        put_u32(&mut from4, 40, 2);
        put_u32(&mut from4, 44, 1);
        put_u32(&mut from4, 56, 37);
        assert_eq!(
            u32::from_le_bytes(gpu.process(&from4, &ram, 64)[0..4].try_into().unwrap()),
            OK_NODATA
        );
        assert_eq!(&ram.bytes.borrow()[..16], &[0u8; 16]);

        // Second attachment before rendering must still return zeros.
        let mut attach6 = hdr(ATTACH, 6, 32);
        put_u32(&mut attach6, 24, 37);
        assert_eq!(
            u32::from_le_bytes(gpu.process(&attach6, &ram, 64)[0..4].try_into().unwrap()),
            OK_NODATA
        );
        let mut from6 = hdr(FROM_HOST, 6, 72);
        put_u32(&mut from6, 36, 2);
        put_u32(&mut from6, 40, 2);
        put_u32(&mut from6, 44, 1);
        put_u32(&mut from6, 56, 37);
        assert_eq!(
            u32::from_le_bytes(gpu.process(&from6, &ram, 64)[0..4].try_into().unwrap()),
            OK_NODATA
        );
        assert_eq!(&ram.bytes.borrow()[..16], &[0; 16]);
        // Model a completed native ASG write with no virtio submit.
        *image.borrow_mut() = [0x12, 0x34, 0x56, 0x78].repeat(4);
        assert_eq!(word(&gpu.process(&from6, &ram, 64), 0), Ok(OK_NODATA));
        assert_eq!(
            &ram.bytes.borrow()[..16],
            &[
                0x12, 0x34, 0x56, 0x78, 0x12, 0x34, 0x56, 0x78, 0x12, 0x34, 0x56, 0x78, 0x12, 0x34,
                0x56, 0x78
            ]
        );

        // A failed partial native upload invalidates this particular image.
        // Neither sharing nor a sync export may re-authorize a read.
        let mut upload = from4.clone();
        put_u32(&mut upload, 0, TO_HOST);
        fail.set(true);
        assert_eq!(word(&gpu.process(&upload, &ram, 64), 0), Ok(ERR_UNSPEC));
        let mut sync = hdr(SUBMIT, 4, 44);
        put_u32(&mut sync, 24, 12);
        put_u32(&mut sync, 32, 0x9000);
        assert_eq!(word(&gpu.process(&sync, &ram, 64), 0), Ok(OK_NODATA));
        ram.bytes.borrow_mut().fill(0xb2);
        assert_eq!(word(&gpu.process(&from6, &ram, 64), 0), Ok(INVALID));
        assert!(gpu.read_scanout_pixels(37, &mut Vec::new()).is_err());
        assert_eq!(&ram.bytes.borrow()[..16], &[0xb2; 16]);
        fail.set(false);
        assert_eq!(word(&gpu.process(&upload, &ram, 64), 0), Ok(OK_NODATA));
        ram.bytes.borrow_mut().fill(0);
        assert_eq!(word(&gpu.process(&from6, &ram, 64), 0), Ok(OK_NODATA));
        assert_eq!(&ram.bytes.borrow()[..16], &[0xb2; 16]);
    }

    #[test]
    fn isolated_lab_rejects_nonzero_blob_id_and_raw_submit() {
        let mut gpu = Gpu3d::new(Box::new(MockLive::default()), capset()).unwrap();
        gpu.select_lab_features(VIRGL | CONTEXT_INIT | RESOURCE_BLOB)
            .unwrap();

        let mut ctx = hdr(CTX_CREATE, 1, 96);
        put_u32(&mut ctx, 24, 4);
        put_u32(&mut ctx, 28, 3);
        let _ = gpu.process(&ctx, &NoDma, 64);

        let mut blob = hdr(CREATE_BLOB, 1, 56);
        put_u32(&mut blob, 24, 20);
        put_u32(&mut blob, 28, 2);
        put_u32(&mut blob, 32, 1);
        put_u64(&mut blob, 40, 1); // nonzero blob_id
        put_u64(&mut blob, 48, 4096);
        let resp = gpu.process(&blob, &NoDma, 64);
        assert_eq!(u32::from_le_bytes(resp[0..4].try_into().unwrap()), INVALID);

        let mut sync = hdr(SUBMIT, 1, 44);
        put_u32(&mut sync, 24, 12);
        put_u32(&mut sync, 32, 0x9000);
        let resp = gpu.process(&sync, &NoDma, 64);
        assert_eq!(u32::from_le_bytes(resp[0..4].try_into().unwrap()), INVALID);
    }

    #[test]
    fn pixel_order_alpha_and_odd_lengths() {
        let mut out = Vec::new();
        for n in (0..132).rev() {
            let src: Vec<u8> = (0..n * 4).map(|v| (v * 37) as u8).collect();
            convert_rgba(&src, &mut out);
            let expected: Vec<_> = src
                .as_chunks::<4>()
                .0
                .iter()
                .map(|p| {
                    0xff000000 | (u32::from(p[0]) << 16) | (u32::from(p[1]) << 8) | u32::from(p[2])
                })
                .collect();
            assert_eq!(out, expected);
        }
    }
    #[test]
    fn live_clear_failure_and_reset_quarantine() {
        for fail_upload in [false, true] {
            let mut gpu = Gpu3d::new(
                Box::new(MockLive {
                    fail_upload: std::rc::Rc::new(std::cell::Cell::new(fail_upload)),
                    ..Default::default()
                }),
                capset(),
            )
            .unwrap();
            gpu.set_shared_attachments(true);
            let bits = VIRGL | CONTEXT_INIT | RESOURCE_BLOB;
            gpu.select_lab_features(bits).unwrap();
            let mut c = hdr(CREATE, 0, 72);
            for (i, v) in [13, 2, 67, 2, 2, 2, 1, 1].into_iter().enumerate() {
                put_u32(&mut c, 24 + i * 4, v);
            }
            assert_eq!(
                word(&gpu.process(&c, &NoDma, 64), 0),
                Ok(if fail_upload { ERR_UNSPEC } else { OK_NODATA })
            );
            assert_eq!(gpu.texture_size(13).is_some(), !fail_upload);
            gpu.reset();
            assert_eq!(gpu.committed, 0);
            gpu.select_lab_features(bits).unwrap();
            assert_eq!(word(&gpu.process(&c, &NoDma, 64), 0), Ok(BAD_ID));
            assert!(gpu.read_scanout_pixels(13, &mut Vec::new()).is_err());
        }
    }
    #[test]
    fn staging_survives_churn_and_is_released_at_quiescence() {
        for destroy_first in [true, false] {
            let mut gpu = Gpu3d::new(Box::new(MockLive::default()), capset()).unwrap();
            gpu.set_shared_attachments(true);
            gpu.select_lab_features(VIRGL | CONTEXT_INIT | RESOURCE_BLOB)
                .unwrap();
            let mut create = hdr(CREATE, 0, 72);
            for (i, value) in [2, 2, 67, 2, 2, 2, 1, 1].into_iter().enumerate() {
                put_u32(&mut create, 24 + i * 4, value);
            }
            let mut unref = hdr(UNREF, 0, 32);
            put_u32(&mut unref, 24, 2);
            let destroy = hdr(CTX_DESTROY, 1, 24);
            for cmd in [
                &hdr(CTX_CREATE, 1, 96),
                &create,
                if destroy_first { &destroy } else { &unref },
            ] {
                assert_eq!(word(&gpu.process(cmd, &NoDma, 24), 0), Ok(OK_NODATA));
            }
            assert!(gpu.scratch.capacity() >= 16);
            let last = if destroy_first { unref } else { destroy };
            assert_eq!(word(&gpu.process(&last, &NoDma, 24), 0), Ok(OK_NODATA));
            assert_eq!(gpu.scratch.capacity(), 0);
        }
    }

    /// Direct read into output buffer produces identical pixels to the scratch-buffer path,
    /// with no intermediate copy.
    #[test]
    fn read_scanout_pixels_profiled_reads_directly_into_output() {
        let mock = MockLive {
            ..Default::default()
        };
        let image = mock.image.clone();
        let mut gpu = Gpu3d::new(Box::new(mock), capset()).unwrap();
        gpu.select_lab_features(VIRGL | CONTEXT_INIT | RESOURCE_BLOB)
            .unwrap();
        gpu.set_shared_attachments(true);

        let ram = RamDma {
            bytes: std::cell::RefCell::new([0xAA; 64]),
        };

        let mut ctx = hdr(CTX_CREATE, 6, 96);
        put_u32(&mut ctx, 24, 4);
        put_u32(&mut ctx, 28, 3);
        assert_eq!(
            u32::from_le_bytes(gpu.process(&ctx, &ram, 64)[0..4].try_into().unwrap()),
            OK_NODATA
        );

        let mut create = hdr(CREATE, 0, 72);
        put_u32(&mut create, 24, 11);
        put_u32(&mut create, 28, 2);
        put_u32(&mut create, 32, 67);
        put_u32(&mut create, 36, 0x5014_000A);
        put_u32(&mut create, 40, 2);
        put_u32(&mut create, 44, 2);
        put_u32(&mut create, 48, 1);
        put_u32(&mut create, 52, 1);
        assert_eq!(
            u32::from_le_bytes(gpu.process(&create, &ram, 64)[0..4].try_into().unwrap()),
            OK_NODATA
        );
        // CREATE clears the native allocation (upload=true with zeros), so
        // simulate rendered content in the ColorBuffer after creation.
        assert_eq!(*image.borrow(), [0; 16]);
        *image.borrow_mut() = [0x12, 0x34, 0x56, 0x78].repeat(4);

        // Direct read into output buffer
        let mut pixels = Vec::new();
        let t1 = gpu.read_scanout_pixels_profiled(11, &mut pixels).unwrap();
        assert_eq!(t1.dims, [2, 2]);
        assert_eq!(t1.bytes_read, 16);
        assert_eq!(pixels, vec![0xFF123456; 4]);

        // Second read reuses the output buffer (no reallocation)
        let t2 = gpu.read_scanout_pixels_profiled(11, &mut pixels).unwrap();
        assert!(!t2.resized_alloc);
        assert_eq!(pixels, vec![0xFF123456; 4]);
        *image.borrow_mut() = vec![255, 0, 0, 1, 0, 255, 0, 2, 0, 0, 255, 3, 255, 255, 0, 4];
        pixels.resize(16, 0xdeadbeef);
        gpu.read_scanout_pixels(11, &mut pixels).unwrap();
        assert_eq!(pixels, [0xffff0000, 0xff00ff00, 0xff0000ff, 0xffffff00]);
        image.borrow_mut().clear();
        assert!(gpu.read_scanout_pixels(11, &mut pixels).is_err());
        assert!(pixels.is_empty());
    }
    #[test]
    fn ring_audit_tracks_native_owner_until_actual_revoke() {
        let mut gpu = Gpu3d::new(Box::new(MockLive::default()), capset()).unwrap();
        gpu.set_shared_attachments(true);
        gpu.select_lab_features(VIRGL | CONTEXT_INIT | RESOURCE_BLOB)
            .unwrap();
        gpu.audit = Some(audit::Audit::new());
        let mut ctx = hdr(CTX_CREATE, 6, 96);
        put_u32(&mut ctx, 24, 13);
        ctx[32..45].copy_from_slice(b"system_server");
        let mut ring = hdr(CREATE_BLOB, 6, 56);
        put_u32(&mut ring, 24, 42);
        put_u32(&mut ring, 28, 2);
        put_u32(&mut ring, 32, 1);
        put_u64(&mut ring, 48, asg::SIZE);
        let mut map = hdr(MAP_BLOB, 0, 40);
        put_u32(&mut map, 24, 42);
        let mut unref = hdr(UNREF, 0, 32);
        put_u32(&mut unref, 24, 42);
        for cmd in [ctx, ring, map, hdr(CTX_DESTROY, 6, 24), unref] {
            assert!(matches!(
                word(&gpu.process(&cmd, &NoDma, 64), 0),
                Ok(OK_NODATA | 0x1106)
            ));
        }
        let events = &gpu.audit.as_ref().unwrap().ring_events;
        assert_eq!(
            events.iter().map(|e| e.op).collect::<Vec<_>>(),
            [
                RingOp::Create,
                RingOp::Map,
                RingOp::Destroy,
                RingOp::Unmap,
                RingOp::Unref
            ]
        );
        assert!(events
            .iter()
            .all(|e| e.creator_ctx == 0x10000 && e.host_id == 0x10001));
        assert_eq!(events[2].hint, "system");
    }
}
