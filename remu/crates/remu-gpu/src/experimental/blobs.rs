//! Linux virtio_gpu.h blob wire requests. Guest-only storage remains a
//! validated DMA list. The pinned native create_blob ignores iovecs and
//! interprets blob_id=0 as a host ring, so never pass guest lists to it.
use super::*;
use aperture::{Slot, MAX_BLOB, PAGE};
use asg::Operation;
use audit::RingOp;
pub(super) const CREATE_BLOB: u32 = 0x10c;
pub(super) const MAP_BLOB: u32 = 0x208;
pub(super) const UNMAP_BLOB: u32 = 0x209;
pub(super) const SUBMIT: u32 = 0x207;

pub(super) enum Blob {
    Guest {
        backing: Spans,
        owner: Option<u32>,
    },
    Host {
        id: u32,
        creator: u32,
        blob_id: u64,
        size: u64,
        attached: bool,
        slot: Option<Slot>,
        started: bool,
    },
}
impl Blob {
    pub(super) fn belongs(&self, ctx: u32) -> bool {
        match self {
            Self::Guest { owner, .. } => *owner == Some(ctx),
            Self::Host { creator, .. } => *creator == ctx,
        }
    }
    fn slot(&self) -> Option<Slot> {
        match self {
            Self::Host { slot, .. } => *slot,
            _ => None,
        }
    }
}

fn wide(c: &[u8], i: usize) -> Wire<u64> {
    Ok(word(c, i)? as u64 | (word(c, i + 4)? as u64) << 32)
}
impl Gpu3d {
    pub(super) fn blob_command(
        &mut self,
        c: &[u8],
        dma: &dyn Dma,
        op: u32,
        ctx: u32,
    ) -> Wire<(u32, Vec<u8>)> {
        require(self.negotiated & RESOURCE_BLOB != 0)?;
        let id = word(c, 24)?;
        match op {
            CREATE_BLOB => {
                require(c.len() >= 56)?;
                if id == 0
                    || self.is_software(id)
                    || self.blobs.contains_key(&id)
                    || self.textures.contains_key(&id)
                {
                    return Err(BAD_ID);
                }
                let kind = word(c, 28)?;
                let flags = word(c, 32)?;
                let n = word(c, 36)? as usize;
                let blob_id = wide(c, 40)?;
                let size = wide(c, 48)?;
                require(n <= self.max_entries() && c.len() == 56 + 16 * n)?;
                require(size != 0 && size <= MAX_BLOB && size.is_multiple_of(PAGE))?;
                let total = self.committed.checked_add(size as usize).ok_or(OOM)?;
                if total > self.max_bytes() || self.live().1 >= self.max_resources() {
                    return Err(OOM);
                }
                let blob = match kind {
                    1 => {
                        require(blob_id == 0 && ctx == 0 && flags == 0 && n > 0)?;
                        let (backing, len) =
                            spans(&c[56..], dma, self.max_entries(), self.max_bytes())?;
                        require(len == size as usize)?;
                        Blob::Guest {
                            backing,
                            owner: None,
                        }
                    }
                    2 => {
                        require(n == 0 && flags == 1)?;
                        let creator = *self.contexts.get(&ctx).ok_or(INVALID_CTX)?;
                        if blob_id != 0 {
                            require(self.allow_shared_attachments)?;
                        }
                        let host = self.allocate()?;
                        if blob_id == 0 {
                            self.backend
                                .create_ring(creator, host, size)
                                .map_err(|_| ERR_UNSPEC)?;
                            // Record ASG ring creation with guest hint.
                            if let Some(a) = &mut self.audit {
                                let hint =
                                    self.context_hints.get(&creator).copied().unwrap_or("other");
                                a.record_ring_event(RingOp::Create, id, host, creator, hint, size);
                            }
                        } else {
                            self.backend
                                .create_blob_host(creator, host, blob_id, size)
                                .map_err(|_| ERR_UNSPEC)?;
                        }
                        Blob::Host {
                            id: host,
                            creator,
                            blob_id,
                            size,
                            attached: false,
                            slot: None,
                            started: false,
                        }
                    }
                    _ => return Err(INVALID),
                };
                self.blobs.insert(id, blob);
                self.committed = total;
                self.peak_bytes = self.peak_bytes.max(total);
            }
            MAP_BLOB => {
                require(c.len() == 40 && word(c, 28)? == 0 && ctx == 0)?;
                let Blob::Host {
                    id: host,
                    creator,
                    size,
                    slot: None,
                    blob_id,
                    started: false,
                    ..
                } = *self.blobs.get(&id).ok_or(BAD_ID)?
                else {
                    return Err(INVALID);
                };
                require(self.context_caps.contains_key(&creator))?;
                let offset = wide(c, 32)?;
                let region = if self.allow_shared_attachments {
                    Slot::live(offset, size)
                } else {
                    Slot::new(offset, size)
                }
                .ok_or(INVALID)?;
                require(
                    !self
                        .blobs
                        .values()
                        .filter_map(Blob::slot)
                        .any(|s| s.overlaps(region)),
                )?;
                self.backend.map_ring(host, region).map_err(|e| {
                    self.fatal = Some(e);
                    ERR_UNSPEC
                })?;
                if let (0, Some(a)) = (blob_id, &mut self.audit) {
                    let hint = self.context_hints.get(&creator).copied().unwrap_or("other");
                    a.record_ring_event(RingOp::Map, id, host, creator, hint, size);
                }
                if let Some(Blob::Host { slot, .. }) = self.blobs.get_mut(&id) {
                    *slot = Some(region)
                }
                let info = u64::from(self.backend.map_blob_info(host));
                return Ok((0x1106, info.to_le_bytes().to_vec()));
            }
            UNMAP_BLOB => {
                require(c.len() == 32 && word(c, 28)? == 0 && ctx == 0)?;
                self.revoke(id)?;
            }
            SUBMIT => {
                // virtio_gpu_cmd_submit: 32-byte header (`id` = payload len) + payload.
                require(c.len() >= 36 && word(c, 28)? == 0 && c.len() == 32 + id as usize)?;
                let host = *self.contexts.get(&ctx).ok_or(INVALID_CTX)?;
                require(self.context_caps.get(&host) == Some(&3))?;
                let opcode = word(c, 32)?;
                match opcode {
                    0x1001 | 0x1002 => {
                        require(c.len() == 40 && id == 8)?;
                        let operation = if opcode == 0x1001 {
                            Operation::Create
                        } else {
                            Operation::Ping
                        };
                        let resource = word(c, 36)?;
                        let Blob::Host {
                            id,
                            creator,
                            blob_id,
                            attached: true,
                            slot: Some(_),
                            size,
                            started,
                        } = self.blobs.get_mut(&resource).ok_or(BAD_ID)?
                        else {
                            return Err(INVALID);
                        };
                        if *creator != host {
                            return Err(INVALID_CTX);
                        }
                        require(
                            *blob_id == 0
                                && *size == asg::SIZE
                                && *started == (operation == Operation::Ping),
                        )?;
                        self.backend.asg(host, *id, operation).map_err(|e| {
                            self.fatal = Some(e);
                            ERR_UNSPEC
                        })?;
                        *started = true;
                        // Record ASG ring start on Create (not Ping).
                        if opcode == 0x1001 {
                            let hint = self.context_hints.get(creator).copied().unwrap_or("other");
                            if let Some(a) = &mut self.audit {
                                a.record_ring_event(
                                    RingOp::Start,
                                    resource,
                                    *id,
                                    *creator,
                                    hint,
                                    *size,
                                );
                            }
                        }
                    }
                    // Validated gfxstream sync / placeholder commands in live mode.
                    0x9000 | 0xa002 | 0xf002 => {
                        require(self.allow_shared_attachments && id == 12)?;
                        self.backend
                            .submit_raw(host, &c[32..])
                            .map_err(|_| ERR_UNSPEC)?;
                    }
                    0xa000 => {
                        require(self.allow_shared_attachments && id == 20)?;
                        self.backend
                            .submit_raw(host, &c[32..])
                            .map_err(|_| ERR_UNSPEC)?;
                    }
                    _ => return Err(INVALID),
                }
            }
            _ => return Err(INVALID),
        }
        Ok((OK_NODATA, Vec::new()))
    }

    pub(super) fn blob_attachment(&mut self, key: u32, ctx: u32, attach: bool) -> Wire<()> {
        match self.blobs.get_mut(&key).ok_or(BAD_ID)? {
            Blob::Guest { owner, backing } => {
                require(!backing.is_empty())?;
                if attach {
                    require(owner.is_none())?;
                    *owner = Some(ctx)
                } else {
                    if *owner != Some(ctx) {
                        return Err(INVALID_CTX);
                    }
                    *owner = None
                }
            }
            Blob::Host {
                id,
                creator,
                attached,
                started,
                slot,
                ..
            } => {
                if *creator != ctx {
                    return Err(INVALID_CTX);
                }
                // Detach takes the native ASG handle and retains a shared
                // ring reference for async cleanup. The resource owns its
                // mapping separately. A started ring cannot be reattached.
                require(
                    attach != *attached
                        && (!*started
                            || (!attach && (slot.is_none() || self.allow_shared_attachments))),
                )?;
                self.backend.attachment(ctx, *id, attach);
                *attached = attach;
            }
        }
        Ok(())
    }

    /// One advisory wake per delayed export. Never advance a ring,
    /// extend the deadline or publish a used entry here.
    pub(super) fn wake_present_owner(&mut self, owner: u32) {
        for blob in self.blobs.values() {
            let Blob::Host {
                id,
                creator,
                attached: true,
                started: true,
                slot: Some(_),
                blob_id: 0,
                ..
            } = blob
            else {
                continue;
            };
            if *creator == owner && self.backend.needs_notification(*id) {
                if self.audit.is_some() {
                    eprintln!("[gpu-lab] QSRI wake ctx={owner} ring={id}");
                }
                if let Err(e) = self.backend.asg(owner, *id, Operation::Ping) {
                    self.fatal = Some(e);
                    return;
                }
            }
        }
    }

    pub(super) fn detach_context_blobs(&mut self, ctx: u32) {
        for blob in self.blobs.values_mut() {
            match blob {
                Blob::Guest { owner, .. } if *owner == Some(ctx) => *owner = None,
                Blob::Host {
                    id,
                    creator,
                    attached,
                    ..
                } if *creator == ctx && *attached => {
                    self.backend.attachment(ctx, *id, false);
                    *attached = false;
                }
                _ => {}
            }
        }
    }

    fn revoke(&mut self, key: u32) -> Wire<()> {
        let Blob::Host {
            id,
            slot,
            creator,
            blob_id,
            size,
            ..
        } = self.blobs.get_mut(&key).ok_or(BAD_ID)?
        else {
            return Err(INVALID);
        };
        let region = slot.ok_or(INVALID)?;
        // On failure keep the entire ownership chain live. Native partition
        // shutdown precedes renderer teardown even if the worker is poisoned.
        self.backend.unmap_ring(*id, region).map_err(|e| {
            self.fatal = Some(e);
            ERR_UNSPEC
        })?;
        *slot = None;
        if let (0, Some(a)) = (*blob_id, &mut self.audit) {
            let hint = self.context_hints.get(creator).copied().unwrap_or("other");
            a.record_ring_event(RingOp::Unmap, key, *id, *creator, hint, *size);
        }
        Ok(())
    }

    pub(super) fn retire_blob(&mut self, key: u32) -> Wire<()> {
        if self.blobs.get(&key).and_then(Blob::slot).is_some() {
            self.revoke(key)?
        }
        if let Some(blob) = self.blobs.remove(&key) {
            match blob {
                Blob::Host {
                    id, // native host ID
                    creator,
                    blob_id, // gfxstream blob ID (0 = ASG ring)
                    attached,
                    size,
                    ..
                } => {
                    if self.allow_shared_attachments {
                        self.committed = self.committed.saturating_sub(size as usize);
                    }
                    if attached {
                        self.backend.attachment(creator, id, false)
                    }
                    // Record ASG ring retirement on unref (blob_id == 0).
                    if blob_id == 0 {
                        let hint = self.context_hints.get(&creator).copied().unwrap_or("other");
                        if let Some(a) = &mut self.audit {
                            a.record_ring_event(RingOp::Unref, key, id, creator, hint, size);
                        }
                    }
                    self.backend.unref(id);
                }
                Blob::Guest { backing, .. } => {
                    if self.allow_shared_attachments {
                        let len: usize = backing.iter().map(|s| s.1).sum();
                        self.committed = self.committed.saturating_sub(len);
                    }
                }
            }
        }
        Ok(())
    }
}
