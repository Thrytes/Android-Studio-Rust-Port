//! Development-only controlq subset. Wire layout follows virtio 1.3 section 5.7
//! and Linux uapi/linux/virtio_gpu.h. No feature bits are offered by this module.
use crate::protocol::{response, responses::*};
use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};
pub mod aperture;
pub mod asg;
mod blobs;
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
    fn asg(&mut self, ctx: u32, id: u32, op: asg::Operation) -> Result<(), String>;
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

/// Private native session, exposed to the queue only by the development harness.
pub struct Gpu3d {
    backend: Box<dyn Backend>,
    caps: Vec<(u32, Vec<u8>)>,
    contexts: BTreeMap<u32, u32>,
    textures: BTreeMap<u32, Texture>,
    blobs: BTreeMap<u32, Blob>,
    context_caps: BTreeMap<u32, u32>,
    next: u32,
    committed: usize,
    scratch: Vec<u8>,
    fatal: Option<String>,
    negotiated: u64,
    allow_shared_attachments: bool,
    generation: u32,
    sequence: u32,
    pending: BTreeMap<FenceKey, Instant>,
    primary_pending: Option<FenceKey>,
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
            textures: BTreeMap::new(),
            blobs: BTreeMap::new(),
            context_caps: BTreeMap::new(),
            next: 16,
            committed: 0,
            scratch: Vec::new(),
            fatal: None,
            negotiated: 0,
            allow_shared_attachments: false,
            generation: 1,
            sequence: 0,
            pending: BTreeMap::new(),
            primary_pending: None,
        })
    }

    /// Do not recycle native handles or the cumulative creation budget on reset.
    /// Native color-buffer retirement may lag unref. The worker must restart
    /// when exhausted. No asynchronous submission is accepted here.
    pub fn reset(&mut self) {
        self.negotiated = 0;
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
        self.context_caps.clear();
        for (_, mut r) in std::mem::take(&mut self.textures) {
            r.detach_all(&mut *self.backend);
            self.backend.unref(r.id);
        }
        for (_, id) in std::mem::take(&mut self.contexts) {
            self.backend.destroy_context(id)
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
        if allow && self.next < 0x1_0000 {
            self.next = 0x1_0000;
        }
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
    /// for presentation on `HostDisplay`.
    pub fn read_scanout_pixels(
        &mut self,
        guest_id: u32,
        out: &mut Vec<u32>,
    ) -> Result<[u32; 2], String> {
        let t = self
            .textures
            .get(&guest_id)
            .ok_or_else(|| format!("unknown 3D scanout resource {guest_id}"))?;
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
        if self.scratch.len() < len {
            self.scratch
                .try_reserve_exact(len - self.scratch.len())
                .map_err(|_| "out of memory reading scanout".to_string())?;
        }
        self.scratch.resize(len, 0);
        self.scratch.fill(0);
        self.backend
            .transfer(ctx, host_id, [w, h], false, &mut self.scratch)?;
        let count = (w as usize).checked_mul(h as usize).ok_or("overflow")?;
        out.clear();
        out.reserve(count);
        for px in self.scratch[..len].as_chunks::<4>().0 {
            // VIRGL_FORMAT_R8G8B8A8_UNORM -> host 0xFFRRGGBB
            out.push(
                0xFF00_0000 | (u32::from(px[0]) << 16) | (u32::from(px[1]) << 8) | u32::from(px[2]),
            );
        }
        Ok([w, h])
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
            }
            self.backend.cancel_fence_key(key);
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
        let result = if word(cmd, 0) == Ok(MAP_BLOB) && capacity < 32 {
            Err(INVALID)
        } else {
            self.execute(cmd, dma)
        };
        if self.fatal.is_some() {
            return Vec::new();
        }
        if flags != 0 {
            if self.pending.len() >= MAX_PENDING_FENCES {
                return response(cmd, OOM, &[]);
            }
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
                if self.contexts.len() >= 16 {
                    return Err(OOM);
                }
                let host = self.allocate()?;
                self.backend
                    .create_context(host, cap)
                    .map_err(|_| ERR_UNSPEC)?;
                self.contexts.insert(ctx, host);
                self.context_caps.insert(host, cap);
            }
            CTX_DESTROY => {
                exact(24)?;
                let host = *self.contexts.get(&ctx).ok_or(INVALID_CTX)?;
                while let Some(id) = self
                    .blobs
                    .iter()
                    .find_map(|(&id, b)| b.belongs(host).then_some(id))
                {
                    self.retire_blob(id)?;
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
                for t in self.textures.values_mut() {
                    let _ = t.detach_ctx(host, &mut *self.backend);
                }
                self.backend.destroy_context(host);
            }
            CREATE => {
                exact(72)?;
                let id = arg(0)?;
                if id == 0 || self.textures.contains_key(&id) || self.blobs.contains_key(&id) {
                    return Err(BAD_ID);
                }
                // PIPE_TEXTURE_2D, VIRGL_FORMAT_R8G8B8A8_UNORM.
                // Permit exact minigbm/HWC bind bits observed from Android 17:
                // RENDER_TARGET (0x2), SAMPLER_VIEW (0x8), SCANOUT (0x40000),
                // LINEAR (0x100000) -> 0x14000A (1310730).
                const ALLOWED_BIND: u32 = 0x2 | 0x8 | 0x4_0000 | 0x10_0000;
                let bind = arg(3)?;
                require(
                    arg(1)? == 2
                        && arg(2)? == 67
                        && bind != 0
                        && (bind & !ALLOWED_BIND) == 0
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
                    // Android minigbm / SurfaceFlinger reference ColorBuffers
                    // by the guest virtio-gpu resource ID directly.
                    id
                } else {
                    self.allocate()?
                };
                self.backend
                    .create_rgba(host, w, h)
                    .map_err(|_| ERR_UNSPEC)?;
                self.committed = total;
                self.textures.insert(
                    id,
                    Texture {
                        id: host,
                        owners: BTreeSet::new(),
                        initialized: false,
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
            }
            ATTACH | DETACH => {
                exact(32)?;
                require(arg(1)? == 0)?;
                let host = *self.contexts.get(&ctx).ok_or(INVALID_CTX)?;
                let id = arg(0)?;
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
                    t.spans.clear();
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
                // The initial native image contents are unspecified. Never
                // disclose them to a guest, including after an upload failure.
                // In opt-in multi-context Android mode, minigbm may lock a
                // fresh buffer for read before the first upload; return
                // explicit zeros without calling native transfer_read_iov.
                let upload = op == TO_HOST;
                if !upload && !t.initialized {
                    if !self.allow_shared_attachments {
                        return Err(INVALID);
                    }
                    let data = &mut self.scratch;
                    if data.len() < t.len {
                        data.try_reserve_exact(t.len - data.len())
                            .map_err(|_| OOM)?
                    }
                    data.resize(t.len, 0);
                    data.fill(0);
                    copy(dma, t, offset, data, false)?;
                    return Ok((OK_NODATA, Vec::new()));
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
        self.reset()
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
