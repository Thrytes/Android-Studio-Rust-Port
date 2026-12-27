//! Linux virtio_gpu.h blob wire requests. Guest-only storage remains a
//! validated DMA list. The pinned native create_blob ignores iovecs and
//! interprets blob_id=0 as a host ring, so never pass guest lists to it.
use super::*;
use aperture::{Slot, MAX_BLOB, PAGE};
use asg::Operation;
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
                if id == 0 || self.blobs.contains_key(&id) || self.textures.contains_key(&id) {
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
            }
            MAP_BLOB => {
                require(c.len() == 40 && word(c, 28)? == 0 && ctx == 0)?;
                let Blob::Host {
                    id: host,
                    size,
                    slot: None,
                    started: false,
                    ..
                } = *self.blobs.get(&id).ok_or(BAD_ID)?
                else {
                    return Err(INVALID);
                };
                let region = Slot::new(wide(c, 32)?, size).ok_or(INVALID)?;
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
                // virtio_gpu_cmd_submit plus exactly one gfxstreamContextCreate/Ping.
                require(c.len() == 40 && id == 8 && word(c, 28)? == 0)?;
                let host = *self.contexts.get(&ctx).ok_or(INVALID_CTX)?;
                require(self.context_caps.get(&host) == Some(&3))?;
                let operation = match word(c, 32)? {
                    0x1001 => Operation::Create,
                    0x1002 => Operation::Ping,
                    _ => return Err(INVALID),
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
                require(attach != *attached && (!*started || (!attach && slot.is_none())))?;
                self.backend.attachment(ctx, *id, attach);
                *attached = attach;
            }
        }
        Ok(())
    }

    fn revoke(&mut self, key: u32) -> Wire<()> {
        let Blob::Host { id, slot, .. } = self.blobs.get_mut(&key).ok_or(BAD_ID)? else {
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
        Ok(())
    }

    pub(super) fn retire_blob(&mut self, key: u32) -> Wire<()> {
        if self.blobs.get(&key).and_then(Blob::slot).is_some() {
            self.revoke(key)?
        }
        if let Some(blob) = self.blobs.remove(&key) {
            match blob {
                Blob::Host {
                    id,
                    creator,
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
