//! Adapter for the validated controlq subset. The concrete type never leaves
//! this crate. No native object is shared with a worker thread or another VM.
use super::*;
use remu_gpu::experimental::{
    aperture::{LiveAperture, Slot},
    asg, Backend,
};
use remu_whpx::GpuPartition;
use std::collections::BTreeMap;
use std::ptr::NonNull;
mod shared;

pub(super) struct Native {
    // Drop order matters even on a fatal revoke error. The partition or live
    // aperture goes away before renderer teardown can free any of its pages.
    vm: Option<GpuPartition>,
    live_aperture: Option<Box<dyn LiveAperture>>,
    rings: BTreeMap<u32, shared::Ring>,
    renderer: Renderer<'static>,
}
impl Native {
    pub(super) fn new(renderer: Renderer<'static>) -> Self {
        Self {
            vm: None,
            live_aperture: None,
            rings: BTreeMap::new(),
            renderer,
        }
    }
    pub(super) fn with_live_aperture(
        renderer: Renderer<'static>,
        aperture: Box<dyn LiveAperture>,
    ) -> Self {
        Self {
            vm: None,
            live_aperture: Some(aperture),
            rings: BTreeMap::new(),
            renderer,
        }
    }
    fn api(&self) -> &Api {
        self.renderer.0
    }
}
impl Backend for Native {
    fn create_context(&mut self, id: u32, capset: u32) -> Result<()> {
        // SAFETY: fresh host ID, discovered capset, constant copied name.
        check("context_create", unsafe {
            (self.api().context_create)(id, 4, c"remu".as_ptr(), capset)
        })
    }
    fn destroy_context(&mut self, id: u32) {
        // SAFETY: called once per successfully created, detached context.
        unsafe { (self.api().context_destroy)(id) }
    }
    fn create_rgba(&mut self, id: u32, w: u32, h: u32) -> Result<()> {
        let mut args = Create {
            handle: id,
            target: 2,
            format: 67,
            bind: 2,
            width: w,
            height: h,
            depth: 1,
            array_size: 1,
            ..Default::default()
        };
        // SAFETY: bounded dimensions, fresh ID, no persistent iov.
        check("resource_create", unsafe {
            (self.api().resource_create)(&mut args, null_mut(), 0)
        })
    }
    fn unref(&mut self, id: u32) {
        // An exchange failure followed by a failed rollback leaves
        // ownership here until the partition is destroyed.
        if self.rings.get(&id).is_some_and(|r| r.mapping.is_some()) {
            return;
        }
        self.rings.remove(&id);
        // SAFETY: no active transfers or outstanding context references.
        unsafe { (self.api().resource_unref)(id) }
    }
    fn attachment(&mut self, ctx: u32, id: u32, attach: bool) {
        let api = self.api();
        let f = if attach {
            api.ctx_attach_resource
        } else {
            api.ctx_detach_resource
        };
        // SAFETY: both live IDs come from the bounded host allocator.
        unsafe { f(ctx as i32, id as i32) }
    }
    fn transfer(
        &mut self,
        ctx: u32,
        id: u32,
        [w, h]: [u32; 2],
        upload: bool,
        data: &mut [u8],
    ) -> Result<()> {
        if u64::from(w)
            .checked_mul(u64::from(h))
            .and_then(|n| n.checked_mul(4))
            != Some(data.len() as u64)
        {
            return Err("invalid RGBA length".into());
        }
        let mut iov = Iov {
            base: data.as_mut_ptr().cast(),
            len: data.len(),
        };
        let mut region = Region {
            w,
            h,
            d: 1,
            ..Default::default()
        };
        let api = self.api();
        // SAFETY: no guest pointer. The only native iov references an exclusive
        // staging slice for this synchronous call. Detach on BOTH return paths
        // before inspecting rc. Pinned detach ignores both optional outputs.
        let rc = unsafe {
            let attach = (api.resource_attach_iov)(id as i32, &mut iov, 1);
            if attach != 0 {
                return check("resource_attach_iov", attach);
            }
            let rc = if upload {
                (api.transfer_write_iov)(id, ctx, 0, 0, 0, &mut region, 0, null_mut(), 0)
            } else {
                (api.transfer_read_iov)(id, ctx, 0, 0, 0, &mut region, 0, null_mut(), 0)
            };
            (api.resource_detach_iov)(id as i32, null_mut(), null_mut());
            rc
        };
        check("transfer", rc)
    }
    fn create_ring(&mut self, ctx: u32, id: u32, size: u64) -> Result<()> {
        self.new_ring(ctx, id, size)
    }
    fn create_blob_host(&mut self, ctx: u32, id: u32, blob_id: u64, size: u64) -> Result<()> {
        self.new_host_blob(ctx, id, blob_id, size)
    }
    fn map_ring(&mut self, id: u32, slot: Slot) -> Result<()> {
        self.install(id, slot)
    }
    fn map_blob_info(&self, id: u32) -> u32 {
        self.rings.get(&id).map_or(1, |r| r.map_info)
    }
    fn unmap_ring(&mut self, id: u32, slot: Slot) -> Result<()> {
        self.revoke(id, slot)
    }
    fn needs_notification(&self, id: u32) -> bool {
        self.live_aperture.is_some()
            && self
                .rings
                .get(&id)
                .is_some_and(shared::Ring::sleeping_with_input)
    }
    fn asg(&mut self, ctx: u32, id: u32, op: asg::Operation) -> Result<()> {
        self.notify(ctx, id, op)
    }
    fn submit_raw(&mut self, ctx: u32, payload: &[u8]) -> Result<()> {
        if payload.is_empty() || payload.len() > 64 || !payload.len().is_multiple_of(4) {
            return Err("invalid raw submit length".into());
        }
        let mut buf = payload.to_vec();
        let mut cmd = Command {
            ctx,
            size: buf.len() as u32,
            cmd: buf.as_mut_ptr(),
            ..Default::default()
        };
        // SAFETY: validated gfxstream sync/placeholder command, copied synchronously.
        check("submit_raw", unsafe { (self.api().submit_cmd)(&mut cmd) })
    }
    fn begin_fence(&mut self, key: FenceKey) -> Result<()> {
        let mut f = Fence {
            flags: 1,
            id: key.token,
            ..Default::default()
        };
        if let Some((ctx, ring)) = key.timeline {
            f.flags = 3;
            f.ctx = ctx;
            f.ring = ring
        }
        {
            let mut m = MAILBOX.lock().map_err(|_| "completion mailbox")?;
            if m.len() >= MAX_MAILBOX {
                return Err("completion mailbox full".into());
            }
            if m.contains_key(&key) {
                return Err("duplicate fence key".into());
            }
            m.insert(key, false);
        }
        // SAFETY: copied by pinned timelines before return. The mailbox
        // is published first because callbacks may occur inline.
        let rc = unsafe { (self.api().create_fence)(&f) };
        if rc != 0 {
            if let Ok(mut m) = MAILBOX.lock() {
                m.remove(&key);
            }
        }
        check("create_fence", rc)
    }
    fn completed(&self, key: FenceKey) -> bool {
        MAILBOX
            .lock()
            .is_ok_and(|m| m.get(&key).copied() == Some(true))
    }
    fn cancel_fence(&mut self) {
        if let Ok(mut m) = MAILBOX.lock() {
            m.clear();
        }
    }
    fn cancel_fence_key(&mut self, key: FenceKey) {
        if let Ok(mut m) = MAILBOX.lock() {
            m.remove(&key);
        }
    }
    fn cancel_context_fences(&mut self, ctx: u32) {
        if let Ok(mut m) = MAILBOX.lock() {
            m.retain(|k, _| k.timeline.is_none_or(|(owner, _)| owner != ctx));
        }
    }
}
