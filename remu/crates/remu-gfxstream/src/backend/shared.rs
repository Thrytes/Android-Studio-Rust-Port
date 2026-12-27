//! The renderer and the WHPX probe live in the same worker. No OS handle
//! import, host pointer translation across processes, or Android VM access.
use super::*;
use std::sync::atomic::AtomicU32;

pub(super) struct Ring {
    size: u64,
    pub(super) map_info: u32,
    pub(super) mapping: Option<(Slot, NonNull<u8>)>,
    initialized: bool,
    published: bool,
}

fn vm_error(e: impl std::fmt::Display) -> String {
    format!("WHPX GPU aperture: {e}")
}
impl Native {
    pub(super) fn new_ring(&mut self, ctx: u32, id: u32, size: u64) -> Result<()> {
        let args = Blob {
            mem: 2,
            flags: 1,
            id: 0,
            size,
        };
        // SAFETY: live context, unique host ID, bounded page multiple.
        check("create_blob", unsafe {
            (self.api().create_blob)(ctx, id, &args, null(), 0, null())
        })?;
        self.rings.insert(
            id,
            Ring {
                size,
                map_info: 1,
                mapping: None,
                initialized: false,
                published: false,
            },
        );
        Ok(())
    }

    pub(super) fn new_host_blob(
        &mut self,
        ctx: u32,
        id: u32,
        blob_id: u64,
        size: u64,
    ) -> Result<()> {
        let args = Blob {
            mem: 2,
            flags: 1,
            id: blob_id,
            size,
        };
        // SAFETY: live context, unique host ID, nonzero gfxstream blob_id,
        // bounded page multiple. Caller must not zero-fill host-owned Vulkan memory.
        check("create_blob_host", unsafe {
            (self.api().create_blob)(ctx, id, &args, null(), 0, null())
        })?;
        self.rings.insert(
            id,
            Ring {
                size,
                map_info: 1,
                mapping: None,
                initialized: true,
                published: false,
            },
        );
        Ok(())
    }

    pub(super) fn install(&mut self, id: u32, slot: Slot) -> Result<()> {
        let api = self.renderer.0;
        let ring = self.rings.get_mut(&id).ok_or("absent ring")?;
        if ring.size != slot.size() || ring.mapping.is_some() {
            return Err("invalid mapping".into());
        }
        // Live Android VM path: map the gfxstream ring directly into the
        // real Android WHPX partition (no 32 KiB lab VM or synthetic probe).
        if let Some(aperture) = self.live_aperture.as_ref() {
            let (mut info, mut addr, mut len) = (0, null_mut(), 0);
            // SAFETY: pinned resource, valid stack outputs, no prior mapping.
            unsafe {
                check("map_info", (api.resource_map_info)(id, &mut info))?;
                if !matches!(info, 1..=3) {
                    return Err(format!("unsupported cache type {info}"));
                }
                check("map", (api.resource_map)(id, &mut addr, &mut len))?;
            }
            ring.map_info = info;
            let ptr = match NonNull::new(addr.cast::<u8>()) {
                Some(p) if len == slot.size() && (p.as_ptr() as usize).is_multiple_of(4096) => p,
                _ => {
                    // SAFETY: no GPA mapping installed yet.
                    let _ = unsafe { (api.resource_unmap)(id) };
                    return Err("unexpected blob size/alignment".into());
                }
            };
            if !ring.initialized {
                // SAFETY: exclusive host ring with no ASG consumer yet.
                unsafe { ptr.as_ptr().write_bytes(0, len as usize) };
                ring.initialized = true;
            }
            // SAFETY: ptr is valid, 4 KiB-aligned, writable for len bytes, and
            // remains pinned until revoke() or VM shutdown.
            if let Err(e) = unsafe { aperture.map(slot.base(), ptr.as_ptr(), len) } {
                let _ = unsafe { (api.resource_unmap)(id) };
                return Err(e);
            }
            ring.mapping = Some((slot, ptr));
            eprintln!(
                "[gpu-lab] live MAP_BLOB id={id} gpa={:#x} len={len} cache={info}",
                slot.base()
            );
            return Ok(());
        }
        if self.vm.is_none() {
            host::sample("before GPU partition")?;
            self.vm = Some(GpuPartition::new().map_err(vm_error)?)
        }
        let vm = self.vm.as_mut().ok_or("partition absent")?;
        let (mut info, mut addr, mut len) = (0, null_mut(), 0);
        // SAFETY: pinned resource, valid stack outputs, no prior mapping.
        unsafe {
            check("map_info", (api.resource_map_info)(id, &mut info))?;
            if info != 1 {
                return Err(format!("unsupported cache type {info}"));
            }
            check("map", (api.resource_map)(id, &mut addr, &mut len))?;
        }
        let mut mapped = false;
        let result = (|| {
            let ptr = NonNull::new(addr.cast::<u8>()).ok_or("null blob")?;
            if len != slot.size() || !(ptr.as_ptr() as usize).is_multiple_of(4096) {
                return Err("unexpected blob size/alignment".into());
            }
            // SAFETY: plain ring without an ASG consumer. Initialize the entire
            // allocation before first exposure, never zero it on remap.
            unsafe {
                if !ring.initialized {
                    ptr.as_ptr().write_bytes(0, len as usize);
                    ring.initialized = true
                }
                vm.map(slot, ptr).map_err(vm_error)?;
            }
            mapped = true;
            ring.mapping = Some((slot, ptr));
            // SAFETY: no running CPU or consumer at either host access.
            // Save and restore the word so a remap preserves contents.
            let word = ptr.as_ptr().cast::<u32>();
            let saved = unsafe { word.read_volatile() };
            // SAFETY: same exclusive, aligned first word.
            unsafe { word.write_volatile(0x1234abcd) };
            let guest = vm.exchange(slot).map_err(vm_error)?;
            // SAFETY: exchange returned and destroyed the probe CPU.
            let host = unsafe {
                let observed = word.read_volatile();
                word.write_volatile(saved);
                observed
            };
            if guest != 0x1234abcd || host != !guest {
                return Err("WHPX exchange mismatch".into());
            }
            println!("WHPX blob {id}: GPA {:#x} length {len} RW/NX cached, host->guest {guest:#x} guest->host {host:#x}",slot.base());
            Ok(())
        })();
        if result.is_err() {
            if mapped {
                vm.revoke(slot).map_err(vm_error)?;
                ring.mapping = None
            }
            // SAFETY: failed installation, no remaining GPA mapping.
            check("rollback_unmap", unsafe { (api.resource_unmap)(id) })?;
        }
        result
    }

    pub(super) fn revoke(&mut self, id: u32, slot: Slot) -> Result<()> {
        let ring = self.rings.get_mut(&id).ok_or("unknown ring")?;
        if ring.mapping.map(|m| m.0) != Some(slot) {
            return Err("wrong slot".into());
        }
        if let Some(aperture) = self.live_aperture.as_ref() {
            aperture.unmap(slot.base(), slot.size())?;
            ring.mapping = None;
            // SAFETY: GPA access has been removed before unmap.
            check("unmap", unsafe { (self.renderer.0.resource_unmap)(id) })?;
            eprintln!("[gpu-lab] live UNMAP_BLOB id={id} gpa={:#x}", slot.base());
            return Ok(());
        }
        let vm = self.vm.as_mut().ok_or("no GPU VM")?;
        vm.revoke(slot).map_err(vm_error)?;
        ring.mapping = None;
        // SAFETY: GPA access has been removed. This pinned implementation
        // keeps its own ring backing live until unref/ASG cleanup.
        check("unmap", unsafe { (self.renderer.0.resource_unmap)(id) })?;
        vm.verify_revoked(slot).map_err(vm_error)?;
        println!(
            "WHPX blob {id}: unmapped read trapped at {:#x}",
            slot.base()
        );
        Ok(())
    }

    pub(super) fn notify(&mut self, ctx: u32, id: u32, op: asg::Operation) -> Result<()> {
        let ring = self.rings.get_mut(&id).ok_or("unknown ASG ring")?;
        let (slot, ptr) = ring.mapping.ok_or("ASG mapping absent")?;
        if slot.size() != asg::SIZE {
            return Err("invalid ASG size".into());
        }
        let opcode = match op {
            asg::Operation::Create => 0x1001,
            asg::Operation::Ping => 0x1002,
        };
        let mut payload = [opcode, id];
        let mut cmd = Command {
            ctx,
            size: 8,
            cmd: payload.as_mut_ptr().cast(),
            ..Default::default()
        };
        // SAFETY: validated context attachment. Rebuilt two-word command
        // uses a native resource ID, copied synchronously by SafeDecode.
        check("ASG submit", unsafe {
            (self.renderer.0.submit_cmd)(&mut cmd)
        })?;
        let read = |offset: usize| {
            // SAFETY: page-aligned live ring. All offsets below are aligned
            // 32-bit fields within page zero. The consumer updates counters
            // atomically. No Rust slice aliases this storage.
            unsafe { AtomicU32::from_ptr(ptr.as_ptr().add(offset).cast()).load(Ordering::Acquire) }
        };
        let snapshot_config = || asg::RingConfig {
            buffer_size: read(asg::CONFIG_BUFFER_SIZE),
            flush_interval: read(asg::CONFIG_FLUSH_INTERVAL),
            host_consumed_pos: read(asg::CONFIG_HOST_CONSUMED),
            guest_write_pos: read(asg::CONFIG_GUEST_WRITE),
            transfer_mode: read(asg::CONFIG_TRANSFER_MODE),
            transfer_size: read(asg::CONFIG_TRANSFER_SIZE),
            in_error: read(asg::CONFIG_IN_ERROR),
        };
        match op {
            asg::Operation::Create => {
                let cfg = snapshot_config();
                cfg.validate()
                    .map_err(|e| format!("ASG initialization invalid: {e}"))?;
                if cfg.flush_interval != asg::DEFAULT_STEP
                    || cfg.transfer_mode != 1
                    || read(asg::READ) != 0
                    || read(asg::WRITE) != 0
                {
                    return Err(format!(
                        "ASG initialization mismatch buffer={} step={} mode={}",
                        cfg.buffer_size, cfg.flush_interval, cfg.transfer_mode
                    ));
                }
                if let Some(_aperture) = self.live_aperture.as_ref() {
                    ring.published = true;
                    eprintln!("[gpu-lab] live ASG create: ring {id} ready");
                } else {
                    self.vm
                        .as_mut()
                        .ok_or("no GPU VM")?
                        .publish_flags(slot)
                        .map_err(vm_error)?;
                    ring.published = true;
                    println!("ASG create: ring {id}, WHPX published zero clientFlags");
                }
            }
            asg::Operation::Ping => {
                if !ring.published {
                    return Err("ASG not initialized".into());
                }
                if self.live_aperture.is_some() {
                    let cfg = snapshot_config();
                    eprintln!(
                        "[gpu-lab] live ASG ping: ring {id} read={} write={} consumed={} guest_write={} state={:?} err={}",
                        read(asg::READ),
                        read(asg::WRITE),
                        cfg.host_consumed_pos,
                        cfg.guest_write_pos,
                        asg::HostState::from_raw(read(asg::HOST_STATE)),
                        cfg.in_error,
                    );
                    return Ok(());
                }
                let start = Instant::now();
                let mut cfg = snapshot_config();
                while cfg.host_consumed_pos != 4 || read(asg::READ) != 8 {
                    if cfg.in_error != 0 || start.elapsed() > Duration::from_secs(2) {
                        return Err(format!(
                            "ASG handshake failed: read={} consumed={} error={}",
                            read(asg::READ),
                            cfg.host_consumed_pos,
                            cfg.in_error
                        ));
                    }
                    std::thread::sleep(Duration::from_millis(1));
                    cfg = snapshot_config();
                }
                cfg.validate()
                    .map_err(|e| format!("ASG post-ping invalid: {e}"))?;
                let state = asg::HostState::from_raw(read(asg::HOST_STATE));
                host::sample("active ASG")?;
                println!(
                    "ASG ping: consumed={} bytes, descriptor read={}, host_state={state:?}",
                    cfg.host_consumed_pos,
                    read(asg::READ)
                );
            }
        }
        Ok(())
    }
}
