//! Virtio-GPU device (2D subset) over the `remu-gpu` command processor.
//!
//! The device owns the control and cursor virtqueues. Each control request is
//! a chain of readable descriptors (the `virtio_gpu_ctrl_hdr` and its payload)
//! followed by writable descriptors for the response. Requests are bounded,
//! validated and answered by [`remu_gpu::Gpu2d`]; response bytes are written
//! back into the guest's writable descriptors.
//!
//! Only features that are actually implemented are advertised: version 1 of
//! the virtio protocol and the 2D command set. `VIRTIO_GPU_F_VIRGL` (3D) is
//! deliberately not offered, so the guest driver will not attempt 3D commands.
//!
//! # Interface contract
//!
//! ```ignore
//! pub struct VirtioGpu { /* ... */ }
//! impl VirtioGpu {
//!     pub fn new(display: Box<dyn HostDisplay>) -> Self;
//!     pub fn display(&self) -> &dyn HostDisplay;
//! }
//! impl VirtioDevice for VirtioGpu { /* ... */ }
//! ```

#[cfg(any(test, feature = "gpu-lab"))]
mod lab;
#[cfg(any(test, feature = "gpu-lab"))]
pub use lab::{verify_3d, verify_shared};

use remu_core::address::GuestAddress;
use remu_core::error::{Error, Result};
use remu_core::exit::AccessSize;
use remu_gpu::{
    BackendCapabilities, Gpu2d, GpuBackendKind, GpuStats, GpuStatsHandle,
    GuestMemory as GpuGuestMemory, HostDisplay, Limits,
};

use crate::device::{features, VirtioDevice};
use crate::queue::{Descriptor, DescriptorFlags, GuestMemory, VirtQueue};

/// Virtio device id for a GPU device.
pub const DEVICE_ID: u32 = 16;

/// Maximum size of one control queue.
const QUEUE_MAX_SIZE: u16 = 64;

/// Maximum request size accepted from the guest (header + payload).
const MAX_REQUEST: usize = 256 * 1024;

/// Device-specific configuration offsets (`virtio_gpu_config`).
mod config {
    /// Events the device wants to signal (`events_read`).
    pub const EVENTS_READ: u32 = 0;
    /// Events the driver acknowledged (`events_clear`).
    pub const EVENTS_CLEAR: u32 = 4;
    /// Number of scanouts (`num_scanouts`).
    pub const NUM_SCANOUTS: u32 = 8;
    /// Number of capability sets (`num_capsets`).
    pub const NUM_CAPSETS: u32 = 12;
    /// Size of the device configuration space.
    pub const SIZE: u32 = 16;
}

/// A virtio-gpu device with a host display backend.
pub struct VirtioGpu {
    gpu: Gpu2d,
    #[cfg(any(test, feature = "gpu-lab"))]
    lab: Option<Box<remu_gpu::experimental::Gpu3d>>,
    #[cfg(any(test, feature = "gpu-lab"))]
    lab_advertise: bool,
    #[cfg(any(test, feature = "gpu-lab"))]
    lab_trace: Vec<String>,
    #[cfg(any(test, feature = "gpu-lab"))]
    lab_scanout: Option<(u32, u32, remu_gpu::Rect)>,
    #[cfg(any(test, feature = "gpu-lab"))]
    lab_pixels: Vec<u32>,
    #[cfg(any(test, feature = "gpu-lab"))]
    lab_requests: u64,
    #[cfg(any(test, feature = "gpu-lab"))]
    lab_skipped: u64,
    #[cfg(any(test, feature = "gpu-lab"))]
    lab_presented: u64,
    #[cfg(any(test, feature = "gpu-lab"))]
    lab_flushes: u64,
    #[cfg(any(test, feature = "gpu-lab"))]
    lab_bytes_read: u64,
    #[cfg(any(test, feature = "gpu-lab"))]
    lab_readback_us: u64,
    #[cfg(any(test, feature = "gpu-lab"))]
    lab_convert_us: u64,
    #[cfg(any(test, feature = "gpu-lab"))]
    lab_present_us: u64,
    #[cfg(any(test, feature = "gpu-lab"))]
    lab_allocs: u64,
    #[cfg(any(test, feature = "gpu-lab"))]
    deferred: Option<lab::Deferred>,
    #[cfg(any(test, feature = "gpu-lab"))]
    deferred_signal: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    backing_pins: std::collections::BTreeMap<u32, Vec<remu_core::DmaPin>>,
    control: VirtQueue,
    cursor: VirtQueue,
    scratch_readable: Vec<crate::queue::Descriptor>,
    scratch_writable: Vec<crate::queue::Descriptor>,
    scratch_request: Vec<u8>,
    negotiated: u64,
    events_clear: u32,
    control_errors: u64,
    needs_reset: bool,
}

impl VirtioGpu {
    /// Creates a GPU device presenting to `display` with the default software
    /// 2D backend.
    pub fn new(display: Box<dyn HostDisplay>) -> Self {
        Self::with_backend(display, GpuBackendKind::default())
    }

    /// Creates a GPU device with an explicit backend selection.
    pub fn with_backend(display: Box<dyn HostDisplay>, backend: GpuBackendKind) -> Self {
        let (device, _) = Self::new_with_stats(display, backend);
        device
    }

    /// Creates a GPU device and returns the shared telemetry handle.
    pub fn new_with_stats(
        display: Box<dyn HostDisplay>,
        backend: GpuBackendKind,
    ) -> (Self, GpuStatsHandle) {
        let (gpu, stats) = Gpu2d::new_with_stats(display, Limits::default(), backend);
        let device = Self {
            gpu,
            #[cfg(any(test, feature = "gpu-lab"))]
            lab: None,
            #[cfg(any(test, feature = "gpu-lab"))]
            lab_advertise: false,
            #[cfg(any(test, feature = "gpu-lab"))]
            lab_trace: Vec::new(),
            #[cfg(any(test, feature = "gpu-lab"))]
            lab_scanout: None,
            #[cfg(any(test, feature = "gpu-lab"))]
            lab_pixels: Vec::new(),
            #[cfg(any(test, feature = "gpu-lab"))]
            lab_requests: 0,
            #[cfg(any(test, feature = "gpu-lab"))]
            lab_skipped: 0,
            #[cfg(any(test, feature = "gpu-lab"))]
            lab_presented: 0,
            #[cfg(any(test, feature = "gpu-lab"))]
            lab_flushes: 0,
            #[cfg(any(test, feature = "gpu-lab"))]
            lab_bytes_read: 0,
            #[cfg(any(test, feature = "gpu-lab"))]
            lab_readback_us: 0,
            #[cfg(any(test, feature = "gpu-lab"))]
            lab_convert_us: 0,
            #[cfg(any(test, feature = "gpu-lab"))]
            lab_present_us: 0,
            #[cfg(any(test, feature = "gpu-lab"))]
            lab_allocs: 0,
            #[cfg(any(test, feature = "gpu-lab"))]
            deferred: None,
            #[cfg(any(test, feature = "gpu-lab"))]
            deferred_signal: None,
            backing_pins: std::collections::BTreeMap::new(),
            control: VirtQueue::new(0, QUEUE_MAX_SIZE),
            cursor: VirtQueue::new(1, QUEUE_MAX_SIZE),
            scratch_readable: Vec::new(),
            scratch_writable: Vec::new(),
            scratch_request: Vec::new(),
            negotiated: 0,
            events_clear: 0,
            control_errors: 0,
            needs_reset: false,
        };
        (device, stats)
    }

    /// Host display backend.
    pub fn display(&self) -> &dyn HostDisplay {
        self.gpu.display()
    }

    /// Enable or disable the Android Cuttlefish dumb-buffer RGBA quirk on the
    /// underlying software 2D device.
    pub fn set_dumb_buffer_rgba_quirk(&mut self, enabled: bool) {
        self.gpu.set_dumb_buffer_rgba_quirk(enabled);
    }

    /// Selected graphics backend.
    pub fn backend(&self) -> GpuBackendKind {
        self.gpu.backend()
    }

    /// Attaches an atomic flag driven `true` while a deferred fence response
    /// is pending so the host event loop skips idle `host_notify` polls.
    #[cfg(any(test, feature = "gpu-lab"))]
    pub fn with_deferred_signal(
        mut self,
        flag: std::sync::Arc<std::sync::atomic::AtomicBool>,
    ) -> Self {
        self.deferred_signal = Some(flag);
        self
    }

    /// Capabilities reported by the selected backend.
    pub fn capabilities(&self) -> BackendCapabilities {
        self.gpu.capabilities()
    }

    /// Current telemetry snapshot.
    pub fn stats(&self) -> GpuStats {
        self.gpu.stats()
    }

    /// Shared telemetry handle.
    pub fn telemetry(&self) -> GpuStatsHandle {
        self.gpu.stats_handle()
    }

    /// Number of control commands processed, for diagnostics.
    pub fn commands(&self) -> u64 {
        self.gpu.commands()
    }

    /// Poll an experimental deferred fence completion without waiting for a
    /// new guest kick. Returns `Ok(true)` when a used entry was published.
    #[cfg(any(test, feature = "gpu-lab"))]
    pub fn poll_lab_deferred(
        &mut self,
        memory: &dyn GuestMemory,
        now: std::time::Instant,
    ) -> Result<bool> {
        self.poll_deferred(memory, now)
    }

    /// True if the experimental session entered a fatal state requiring reset.
    #[cfg(any(test, feature = "gpu-lab"))]
    pub fn lab_needs_reset(&self) -> bool {
        self.needs_reset || self.lab.as_ref().is_some_and(|s| s.failure().is_some())
    }

    /// Number of outstanding fences in the experimental session.
    #[cfg(any(test, feature = "gpu-lab"))]
    pub fn lab_pending_fences(&self) -> usize {
        self.lab.as_ref().map_or(0, |s| s.pending_fences())
    }

    /// Install an experimental gfxstream 3D session.
    ///
    /// When `advertise` is true (opt-in live VM trial only), the device
    /// advertises `VIRGL | RESOURCE_BLOB | CONTEXT_INIT`, `NUM_CAPSETS = 3`,
    /// and SHM region 1 `[0xD800_0000, +96 MiB)`. Production `software-2d`
    /// never calls this method.
    #[cfg(any(test, feature = "gpu-lab"))]
    pub fn install_lab_session(
        &mut self,
        mut session: remu_gpu::experimental::Gpu3d,
        advertise: bool,
    ) {
        session.set_shared_attachments(advertise);
        self.lab = Some(Box::new(session));
        self.lab_advertise = advertise;
        self.lab_trace.clear();
        self.lab_scanout = None;
        self.lab_pixels.clear();
    }

    fn dispatch_control(
        &mut self,
        request: &[u8],
        memory: &dyn GuestMemory,
        _writable: &[Descriptor],
    ) -> Vec<u8> {
        #[cfg(any(test, feature = "gpu-lab"))]
        if let Some(session) = self.lab.as_mut() {
            if !self.lab_advertise {
                let capacity = _writable.iter().map(|d| d.length as usize).sum();
                let result = session.process(request, &lab::Ram(memory), capacity);
                if session.failure().is_some() {
                    self.needs_reset = true
                }
                return result;
            }
            let op = request
                .get(0..4)
                .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
                .unwrap_or(0);
            let res_id = request
                .get(24..28)
                .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
                .unwrap_or(0);
            let ctx_id = request
                .get(16..20)
                .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
                .unwrap_or(0);
            let w32_req = |off: usize| -> u32 {
                request
                    .get(off..off + 4)
                    .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
                    .unwrap_or(0)
            };
            let lab_resp = |kind: u32| -> Vec<u8> {
                let mut out = vec![0u8; 24];
                out[0..4].copy_from_slice(&kind.to_le_bytes());
                if request.len() >= 16 {
                    out[4..16].copy_from_slice(&request[4..16]);
                }
                out
            };
            // Route SET_SCANOUT (0x103) and RESOURCE_FLUSH (0x104) for live 3D
            // ColorBuffer resources directly to the host display via gfxstream.
            if op == 0x0103 && request.len() == 48 {
                let scanout_id = w32_req(40);
                let sres = w32_req(44);
                if sres != 0 && !session.is_software(sres) {
                    let resp = if scanout_id == 0 && session.texture_size(sres).is_some() {
                        let rect = remu_gpu::Rect {
                            x: w32_req(24),
                            y: w32_req(28),
                            width: w32_req(32),
                            height: w32_req(36),
                        };
                        if !session.texture_size(sres).is_some_and(|[w, h]| {
                            rect.width > 0
                                && rect.height > 0
                                && rect.x.checked_add(rect.width).is_some_and(|end| end <= w)
                                && rect.y.checked_add(rect.height).is_some_and(|end| end <= h)
                        }) {
                            return lab_resp(0x1205);
                        }
                        self.lab_scanout = Some((scanout_id, sres, rect));
                        self.gpu.set_native_scanout(remu_gpu::Scanout {
                            enabled: true,
                            resource_id: sres,
                            rect,
                        });
                        lab_resp(0x1100)
                    } else {
                        lab_resp(0x1203)
                    };
                    if self.lab_trace.len() < 128 {
                        self.lab_trace.push(format!(
                            "op=0x103 scanout={scanout_id} id={sres} {}x{}+{},{} -> {:#x}",
                            w32_req(32),
                            w32_req(36),
                            w32_req(24),
                            w32_req(28),
                            u32::from_le_bytes([resp[0], resp[1], resp[2], resp[3]])
                        ));
                    }
                    return resp;
                }
            }
            if op == 0x104 && !session.is_software(w32_req(40)) {
                self.lab_requests += 1;
                let capacity = _writable.iter().map(|d| d.length as usize).sum();
                let active = self.lab_scanout.map(|(_, id, _)| id);
                let (resp, timing) =
                    session.process_flush(request, capacity, active, &mut self.lab_pixels);
                session.audit_command(request, &resp);
                if resp.get(..4) == Some(&0x1100u32.to_le_bytes()) {
                    if let Some(timing) = timing {
                        let [w, h] = timing.dims;
                        self.lab_flushes = self.lab_flushes.saturating_add(1);
                        self.lab_bytes_read = self.lab_bytes_read.saturating_add(timing.bytes_read);
                        self.lab_readback_us =
                            self.lab_readback_us.saturating_add(timing.readback_us);
                        self.lab_convert_us = self.lab_convert_us.saturating_add(timing.convert_us);
                        if timing.resized_alloc {
                            self.lab_allocs = self.lab_allocs.saturating_add(1);
                        }
                        // Live textures and configured panels are nonempty.
                        self.lab_presented += 1;
                        let tp = std::time::Instant::now();
                        self.gpu.display_mut().flush_owned(
                            remu_gpu::Rect {
                                x: 0,
                                y: 0,
                                width: w,
                                height: h,
                            },
                            &mut self.lab_pixels,
                        );
                        self.lab_present_us = self
                            .lab_present_us
                            .saturating_add(tp.elapsed().as_micros() as u64);
                        static TRACE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
                        if *TRACE.get_or_init(|| {
                            std::env::var_os("REMU_FRAME_AUDIT").as_deref() == Some("1".as_ref())
                        }) {
                            let ms = std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)
                                .unwrap_or_default()
                                .as_millis();
                            eprintln!(
                                "[gpu-frame] {ms} {} {} {} {} {}",
                                timing.bytes_read,
                                timing.readback_us,
                                timing.convert_us,
                                self.lab_present_us,
                                self.lab_allocs
                            );
                        }
                    } else {
                        self.lab_skipped += 1;
                    }
                }
                return resp;
            }
            let route_2d = matches!(op, 0x0100 | 0x0101 | 0x0103 | 0x0104 | 0x0105)
                || (matches!(op, 0x0102 | 0x0106 | 0x0107) && session.is_software(res_id));
            let result = if route_2d {
                session.process_software(&mut self.gpu, request, &QueueMemory(memory))
            } else {
                struct AnyRam<'a>(&'a dyn GuestMemory);
                impl remu_gpu::experimental::Dma for AnyRam<'_> {
                    fn contains(&self, gpa: u64, len: usize) -> bool {
                        gpa.checked_add(len as u64).is_some()
                    }
                    fn read(&self, gpa: u64, data: &mut [u8]) -> bool {
                        self.0.read_guest(GuestAddress::new(gpa), data).is_ok()
                    }
                    fn write(&self, gpa: u64, data: &[u8]) -> bool {
                        self.0.write_guest(GuestAddress::new(gpa), data).is_ok()
                    }
                }
                let capacity = _writable.iter().map(|d| d.length as usize).sum();
                let resp = session.process(request, &AnyRam(memory), capacity);
                if let Some(err) = session.failure() {
                    if !self.needs_reset {
                        eprintln!(
                            "[gpu-lab] FATAL after op={op:#x} ctx={ctx_id} id={res_id}: {err}"
                        );
                    }
                    self.needs_reset = true;
                }
                resp
            };
            if result.get(..4) == Some(&0x1100u32.to_le_bytes()) {
                if op == 0x103 {
                    self.lab_scanout = None;
                } else if op == 0x102 && self.lab_scanout.is_some_and(|(_, id, _)| id == res_id) {
                    self.lab_scanout = None;
                    self.gpu
                        .display_mut()
                        .set_scanout(remu_gpu::Scanout::disabled());
                }
            }
            if matches!(op, 0x102 | 0x201) && session.live() == (0, 0) {
                self.lab_pixels = Vec::new();
            }
            session.audit_command(request, &result);
            if !route_2d {
                let rcode = result
                    .get(0..4)
                    .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
                    .unwrap_or(0);
                // Always log rejected CREATE_3D (0x204) requests even after lab_trace fills.
                if op == 0x0204 && rcode != 0x1100 && request.len() >= 72 {
                    eprintln!(
                        "[gpu-lab] CREATE_3D_ERR ctx={ctx_id} id={} target={} fmt={} bind={:#x} {}x{}x{} arr={} lvl={} smp={} flags={:#x} -> {rcode:#x}",
                        w32_req(24),
                        w32_req(28),
                        w32_req(32),
                        w32_req(36),
                        w32_req(40),
                        w32_req(44),
                        w32_req(48),
                        w32_req(52),
                        w32_req(56),
                        w32_req(60),
                        w32_req(64),
                    );
                }
                if op == 0x0206 && rcode != 0x1100 && request.len() >= 72 {
                    eprintln!(
                        "[gpu-lab] FROM_HOST_ERR ctx={ctx_id} id={} box={}x{}@{},{} z={} d={} off={} lvl={} stride={} layer={} -> {rcode:#x}",
                        w32_req(56),
                        w32_req(36),
                        w32_req(40),
                        w32_req(24),
                        w32_req(28),
                        w32_req(32),
                        w32_req(44),
                        u64::from(w32_req(48)) | (u64::from(w32_req(52)) << 32),
                        w32_req(60),
                        w32_req(64),
                        w32_req(68),
                    );
                }
            }
            if self.lab_trace.len() < 128 && !route_2d {
                let rcode = result
                    .get(0..4)
                    .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
                    .unwrap_or(0);
                // Do not let successful ASG ping floods (0x207) evict
                // CREATE_BLOB / MAP_BLOB / RESOURCE_CREATE_3D / error traces.
                let is_ok_submit = op == 0x0207 && rcode == 0x1100;
                if is_ok_submit
                    && self
                        .lab_trace
                        .iter()
                        .filter(|l| l.starts_with("op=0x207"))
                        .count()
                        >= 5
                {
                    return result;
                }
                let line = if op == 0x0204 && request.len() >= 72 {
                    let w32 = |off: usize| {
                        u32::from_le_bytes([
                            request[off],
                            request[off + 1],
                            request[off + 2],
                            request[off + 3],
                        ])
                    };
                    format!(
                        "op=0x204 ctx={ctx_id} id={} target={} fmt={} bind={} {}x{}x{} arr={} lvl={} smp={} flags={} -> {rcode:#x}",
                        w32(24),
                        w32(28),
                        w32(32),
                        w32(36),
                        w32(40),
                        w32(44),
                        w32(48),
                        w32(52),
                        w32(56),
                        w32(60),
                        w32(64),
                    )
                } else if matches!(op, 0x0205 | 0x0206) && request.len() >= 72 {
                    let w32 = |off: usize| {
                        u32::from_le_bytes([
                            request[off],
                            request[off + 1],
                            request[off + 2],
                            request[off + 3],
                        ])
                    };
                    let off = u64::from(w32(48)) | (u64::from(w32(52)) << 32);
                    format!(
                        "op={op:#x} ctx={ctx_id} id={} box={}x{}@{},{} z={} d={} off={off} lvl={} stride={} layer={} -> {rcode:#x}",
                        w32(56),
                        w32(36),
                        w32(40),
                        w32(24),
                        w32(28),
                        w32(32),
                        w32(44),
                        w32(60),
                        w32(64),
                        w32(68),
                    )
                } else if op == 0x010c && request.len() >= 56 {
                    let w32 = |off: usize| {
                        u32::from_le_bytes([
                            request[off],
                            request[off + 1],
                            request[off + 2],
                            request[off + 3],
                        ])
                    };
                    let blob_id = u64::from(w32(40)) | (u64::from(w32(44)) << 32);
                    let size = u64::from(w32(48)) | (u64::from(w32(52)) << 32);
                    format!(
                        "op=0x10c ctx={ctx_id} id={} mem={} flags={} nent={} blob_id={blob_id} size={size} -> {rcode:#x}",
                        w32(24),
                        w32(28),
                        w32(32),
                        w32(36),
                    )
                } else {
                    format!(
                        "op={op:#x} ctx={ctx_id} id={res_id} len={} -> {rcode:#x}({})",
                        request.len(),
                        result.len()
                    )
                };
                if op == 0x0204
                    || op == 0x010c
                    || op == 0x0208
                    || op == 0x0200
                    || op == 0x0207
                    || rcode >= 0x1200
                {
                    eprintln!("[gpu-lab] {line}");
                }
                self.lab_trace.push(line);
            }
            return result;
        }
        let resp = self.gpu.process(request, &QueueMemory(memory));
        if request.len() >= 28
            && resp.get(..4) == Some(&remu_gpu::protocol_responses::OK_NODATA.to_le_bytes())
        {
            let op = u32::from_le_bytes([request[0], request[1], request[2], request[3]]);
            let res_id = u32::from_le_bytes([request[24], request[25], request[26], request[27]]);
            match op {
                remu_gpu::protocol_commands::RESOURCE_ATTACH_BACKING => {
                    if let Some(ranges) = self.gpu.backing_ranges(res_id) {
                        let mut pins = Vec::new();
                        let mut failed = false;
                        for (gpa, len) in ranges {
                            if len == 0 {
                                continue;
                            }
                            match memory.pin_guest(GuestAddress::new(gpa), len as usize) {
                                Ok(Some(pin)) => pins.push(pin),
                                Ok(None) => {}
                                Err(_) => {
                                    failed = true;
                                    break;
                                }
                            }
                        }
                        if failed {
                            // Fail closed: detach unpinned backing and return ERR_INVALID_PARAMETER.
                            let mut detach = [0u8; 28];
                            detach[0..4].copy_from_slice(
                                &remu_gpu::protocol_commands::RESOURCE_DETACH_BACKING.to_le_bytes(),
                            );
                            detach[24..28].copy_from_slice(&res_id.to_le_bytes());
                            let _ = self.gpu.process(&detach, &QueueMemory(memory));
                            self.backing_pins.remove(&res_id);
                            let mut err = resp;
                            err[0..4].copy_from_slice(
                                &remu_gpu::protocol_responses::ERR_INVALID_PARAMETER.to_le_bytes(),
                            );
                            return err;
                        }
                        if !pins.is_empty() {
                            self.backing_pins.insert(res_id, pins);
                        } else {
                            self.backing_pins.remove(&res_id);
                        }
                    }
                }
                remu_gpu::protocol_commands::RESOURCE_DETACH_BACKING
                | remu_gpu::protocol_commands::RESOURCE_UNREF => {
                    self.backing_pins.remove(&res_id);
                }
                _ => {}
            }
        }
        resp
    }

    /// Processes every pending control request.
    ///
    /// Guest-controlled failures (malformed descriptor chains, oversized
    /// requests, unmapped buffers, protocol errors) never fail the whole VM.
    /// They are answered with an error response when a response buffer is
    /// available, completed with zero bytes when it is not, and counted in the
    /// diagnostics. A corrupt ring that cannot advance the used ring sets the
    /// device-needs-reset condition instead of returning an engine error.
    fn process_control(&mut self, memory: &dyn GuestMemory) -> Result<bool> {
        let mut used = false;
        #[cfg(any(test, feature = "gpu-lab"))]
        if self.deferred.is_some() {
            used = self.poll_deferred(memory, std::time::Instant::now())?;
            if !used {
                return Ok(false);
            }
        }
        loop {
            let mut chain = match self.control.pop(memory) {
                Ok(Some(chain)) => chain,
                Ok(None) => break,
                Err(_) => {
                    self.control_errors = self.control_errors.saturating_add(1);
                    self.needs_reset = true;
                    break;
                }
            };
            let head = chain.head();
            let mut readable = std::mem::take(&mut self.scratch_readable);
            readable.clear();
            let mut writable = std::mem::take(&mut self.scratch_writable);
            writable.clear();
            let mut readable_bytes = 0usize;
            let mut malformed = false;
            loop {
                match chain.next(memory) {
                    Ok(Some(descriptor)) => {
                        #[cfg(any(test, feature = "gpu-lab"))]
                        if self.lab.is_some()
                            && !self.lab_advertise
                            && !lab::valid_descriptor(&descriptor, &writable)
                        {
                            malformed = true;
                            break;
                        }
                        if descriptor.flags.contains(DescriptorFlags::WRITE) {
                            writable.push(descriptor);
                        } else {
                            let length = descriptor.length as usize;
                            match readable_bytes.checked_add(length) {
                                Some(total) if total <= MAX_REQUEST => {
                                    readable_bytes = total;
                                    readable.push(descriptor);
                                }
                                _ => {
                                    malformed = true;
                                    break;
                                }
                            }
                        }
                    }
                    Ok(None) => break,
                    Err(_) => {
                        malformed = true;
                        break;
                    }
                }
            }
            let written = if malformed {
                // The chain is invalid or over the request cap, so a writable
                // response buffer might not have been seen yet. Complete the
                // chain with zero bytes rather than aborting the VM.
                self.control_errors = self.control_errors.saturating_add(1);
                0
            } else {
                let mut request = std::mem::take(&mut self.scratch_request);
                request.clear();
                let mut read_ok = request
                    .try_reserve_exact(readable_bytes.saturating_sub(request.capacity()))
                    .is_ok();
                if read_ok {
                    let view = QueueMemory(memory);
                    for descriptor in &readable {
                        let length = descriptor.length as usize;
                        let start = request.len();
                        request.resize(start + length, 0);
                        if GpuGuestMemory::read(
                            &view,
                            descriptor.address.raw(),
                            &mut request[start..],
                        )
                        .is_err()
                        {
                            read_ok = false;
                            break;
                        }
                    }
                }
                let response = if !read_ok {
                    self.control_errors = self.control_errors.saturating_add(1);
                    error_response(remu_gpu::protocol_responses::ERR_UNSPEC)
                } else if request.is_empty() {
                    Vec::new()
                } else {
                    self.dispatch_control(&request, memory, &writable)
                };
                #[cfg(any(test, feature = "gpu-lab"))]
                if let Some(s) = self.lab.as_mut() {
                    if !s.ready(std::time::Instant::now()) {
                        let mut pins = Vec::new();
                        for desc in &writable {
                            if desc.length > 0 {
                                match memory.pin_guest(desc.address, desc.length as usize) {
                                    Ok(Some(pin)) => pins.push(pin),
                                    Ok(None) => {}
                                    Err(_) => {
                                        self.needs_reset = true;
                                        self.control_errors = self.control_errors.saturating_add(1);
                                        break;
                                    }
                                }
                            }
                        }
                        if !self.needs_reset {
                            self.needs_reset = s.failure().is_some();
                        }
                        self.deferred = Some(lab::Deferred {
                            head,
                            writable,
                            response,
                            _pins: pins,
                        });
                        if let Some(flag) = &self.deferred_signal {
                            flag.store(true, std::sync::atomic::Ordering::Release);
                        }
                        readable.clear();
                        self.scratch_readable = readable;
                        request.clear();
                        self.scratch_request = request;
                        break;
                    }
                }
                let count = if response.is_empty() {
                    0
                } else {
                    match write_response(memory, &writable, &response) {
                        Ok(count) => count,
                        Err(_) => {
                            self.control_errors = self.control_errors.saturating_add(1);
                            0
                        }
                    }
                };
                request.clear();
                self.scratch_request = request;
                count
            };
            readable.clear();
            self.scratch_readable = readable;
            writable.clear();
            self.scratch_writable = writable;
            if self.control.add_used(memory, head, written).is_err() {
                self.control_errors = self.control_errors.saturating_add(1);
                self.needs_reset = true;
                used = true;
                break;
            }
            used = true;
        }
        Ok(used)
    }
}

/// Builds a 24-byte error response header without a request to echo.
fn error_response(response_type: u32) -> Vec<u8> {
    let mut out = Vec::with_capacity(24);
    out.extend_from_slice(&response_type.to_le_bytes());
    out.extend_from_slice(&[0u8; 20]);
    out
}

/// Copies a response into the guest's writable descriptors in order.
fn write_response(
    memory: &dyn GuestMemory,
    writable: &[Descriptor],
    response: &[u8],
) -> Result<u32> {
    let mut written = 0usize;
    for descriptor in writable {
        if written >= response.len() {
            break;
        }
        let count = (descriptor.length as usize).min(response.len() - written);
        if count == 0 {
            continue;
        }
        memory.write_guest(descriptor.address, &response[written..written + count])?;
        written += count;
    }
    Ok(u32::try_from(written).unwrap_or(u32::MAX))
}

/// Adapts the transport's guest memory to the GPU crate's view.
struct QueueMemory<'a>(&'a dyn GuestMemory);

impl GpuGuestMemory for QueueMemory<'_> {
    fn read(&self, gpa: u64, buffer: &mut [u8]) -> std::result::Result<(), remu_gpu::Error> {
        self.0
            .read_guest(GuestAddress::new(gpa), buffer)
            .map_err(|_| remu_gpu::Error::Memory)
    }
}

impl Drop for VirtioGpu {
    fn drop(&mut self) {
        #[cfg(any(test, feature = "gpu-lab"))]
        if self.lab_requests > 0 {
            eprintln!(
                "[gpu-lab] native_flush requests={} skipped={} handoffs={} pending={}",
                self.lab_requests,
                self.lab_skipped,
                self.lab_presented,
                self.lab_pending_fences()
            );
            eprintln!(
                "[gpu-lab] prof flushes={} bytes_read={} readback_ms={:.3} convert_ms={:.3} present_ms={:.3} allocs={}",
                self.lab_flushes,
                self.lab_bytes_read,
                self.lab_readback_us as f64 / 1000.0,
                self.lab_convert_us as f64 / 1000.0,
                self.lab_present_us as f64 / 1000.0,
                self.lab_allocs
            );
        }
    }
}

impl VirtioDevice for VirtioGpu {
    #[cfg(any(test, feature = "gpu-lab"))]
    fn shared_memory(&self, selector: u32) -> Option<(u64, u64)> {
        use remu_gpu::experimental::aperture::{BASE, LENGTH, LIVE_LENGTH};
        let length = if self.lab_advertise {
            LIVE_LENGTH
        } else {
            LENGTH
        };
        (self.lab.is_some() && selector == 1).then_some((BASE, length))
    }
    fn device_id(&self) -> u32 {
        DEVICE_ID
    }

    fn device_features(&self) -> u64 {
        #[cfg(any(test, feature = "gpu-lab"))]
        if self.lab.is_some() && self.lab_advertise {
            use remu_gpu::experimental::{CONTEXT_INIT, RESOURCE_BLOB, VIRGL};
            return features::VIRTIO_F_VERSION_1 | VIRGL | RESOURCE_BLOB | CONTEXT_INIT;
        }
        features::VIRTIO_F_VERSION_1
    }

    fn read_config(&self, offset: u32, size: AccessSize) -> Result<u64> {
        let width = size.bytes() as usize;
        let start = offset as usize;
        let end = start
            .checked_add(width)
            .ok_or_else(|| Error::invalid_config("virtio-gpu config read overflow"))?;
        if end > config::SIZE as usize {
            return Err(Error::invalid_config("virtio-gpu config offset"));
        }
        #[cfg(any(test, feature = "gpu-lab"))]
        let num_capsets: u32 = if self.lab.is_some() && self.lab_advertise {
            3
        } else {
            0
        };
        #[cfg(not(any(test, feature = "gpu-lab")))]
        let num_capsets: u32 = 0;
        let mut space = [0u8; config::SIZE as usize];
        // events_read (0), events_clear (4), num_scanouts (8), num_capsets (12).
        space[config::EVENTS_READ as usize..config::EVENTS_READ as usize + 4]
            .copy_from_slice(&0u32.to_le_bytes());
        space[config::EVENTS_CLEAR as usize..config::EVENTS_CLEAR as usize + 4]
            .copy_from_slice(&self.events_clear.to_le_bytes());
        space[config::NUM_SCANOUTS as usize..config::NUM_SCANOUTS as usize + 4]
            .copy_from_slice(&1u32.to_le_bytes());
        space[config::NUM_CAPSETS as usize..config::NUM_CAPSETS as usize + 4]
            .copy_from_slice(&num_capsets.to_le_bytes());
        let mut raw = [0u8; 8];
        raw[..width].copy_from_slice(&space[start..end]);
        Ok(u64::from_le_bytes(raw))
    }

    fn write_config(&mut self, offset: u32, size: AccessSize, value: u64) -> Result<()> {
        let width = size.bytes() as usize;
        let start = offset as usize;
        let end = start
            .checked_add(width)
            .ok_or_else(|| Error::invalid_config("virtio-gpu config write overflow"))?;
        if end > config::SIZE as usize {
            return Err(Error::invalid_config("virtio-gpu config offset"));
        }
        let clear_start = config::EVENTS_CLEAR as usize;
        let clear_end = clear_start + 4;
        if start < clear_end && end > clear_start {
            let mut bytes = self.events_clear.to_le_bytes();
            let value_bytes = value.to_le_bytes();
            let overlap_start = start.max(clear_start);
            let overlap_end = end.min(clear_end);
            bytes[(overlap_start - clear_start)..(overlap_end - clear_start)]
                .copy_from_slice(&value_bytes[(overlap_start - start)..(overlap_end - start)]);
            self.events_clear = u32::from_le_bytes(bytes);
        }
        // events_read is read-only; other offsets are reserved.
        Ok(())
    }

    fn queue_count(&self) -> u16 {
        2
    }

    fn queue(&mut self, index: u16) -> Option<&mut VirtQueue> {
        match index {
            0 => Some(&mut self.control),
            1 => Some(&mut self.cursor),
            _ => None,
        }
    }

    fn set_driver_features(&mut self, features: u64) -> Result<()> {
        if features & !self.device_features() != 0 {
            return Err(Error::invalid_config("unsupported virtio-gpu features"));
        }
        self.negotiated = features;
        #[cfg(any(test, feature = "gpu-lab"))]
        if self.lab_advertise {
            use remu_gpu::experimental::{CONTEXT_INIT, RESOURCE_BLOB, VIRGL};
            let bits = features & (VIRGL | RESOURCE_BLOB | CONTEXT_INIT);
            if bits != 0 {
                if let Some(session) = self.lab.as_mut() {
                    let _ = session.select_lab_features(bits);
                }
            }
        }
        Ok(())
    }

    fn set_status(&mut self, status: u8) -> Result<()> {
        if status == 0 {
            self.reset();
        }
        Ok(())
    }

    fn handle_notify(&mut self, index: u16, memory: &dyn GuestMemory) -> Result<bool> {
        match index {
            0 => self.process_control(memory),
            // The cursor queue only carries UPDATE_CURSOR/MOVE_CURSOR, which
            // are not implemented; requests are consumed and ignored so the
            // driver never stalls waiting for them.
            1 => {
                let mut used = false;
                loop {
                    match self.cursor.pop(memory) {
                        Ok(Some(chain)) => {
                            let head = chain.head();
                            if self.cursor.add_used(memory, head, 0).is_err() {
                                self.control_errors = self.control_errors.saturating_add(1);
                                self.needs_reset = true;
                                used = true;
                                break;
                            }
                            used = true;
                        }
                        Ok(None) => break,
                        Err(_) => {
                            self.control_errors = self.control_errors.saturating_add(1);
                            self.needs_reset = true;
                            break;
                        }
                    }
                }
                Ok(used)
            }
            _ => Ok(false),
        }
    }

    fn take_needs_reset(&mut self) -> bool {
        core::mem::take(&mut self.needs_reset)
    }

    fn queue_indices(&self) -> Option<(u16, u16)> {
        Some(self.control.indices())
    }

    fn diagnostics(&self) -> Option<String> {
        let (avail, used) = self.control.indices();
        let format_type = |value: Option<u32>| match value {
            Some(value) => format!("{value:#06x}"),
            None => "none".to_owned(),
        };
        let display_info = match self.gpu.last_display_info() {
            Some((width, height, enabled)) => {
                format!("{width}x{height} enabled={}", u8::from(enabled))
            }
            None => "none".to_owned(),
        };
        let stats = self.gpu.stats();
        #[cfg(any(test, feature = "gpu-lab"))]
        #[cfg(any(test, feature = "gpu-lab"))]
        let trace = {
            let prof = if self.lab_flushes > 0 {
                format!(
                    " lab_prof=[flushes={} bytes_read={} readback_ms={:.3} convert_ms={:.3} present_ms={:.3} allocs={}]",
                    self.lab_flushes,
                    self.lab_bytes_read,
                    self.lab_readback_us as f64 / 1000.0,
                    self.lab_convert_us as f64 / 1000.0,
                    self.lab_present_us as f64 / 1000.0,
                    self.lab_allocs
                )
            } else {
                String::new()
            };
            if self.lab_trace.is_empty() {
                prof
            } else {
                format!("{prof} lab_trace=[{}]", self.lab_trace.join(" | "))
            }
        };
        #[cfg(not(any(test, feature = "gpu-lab")))]
        let trace = "";
        Some(format!(
            "virtio-gpu commands={} errors={} needs_reset={} last_cmd={} last_resp={} resp_len={} resources={} bytes={} display_info={} control_avail={avail} control_used={used} backend={} capabilities=[{}] stats=[transfers={} transfer_bytes={} transfer_us={} flushes={} flush_pixels={} flush_us={} presents={} present_us={}]{trace}",
            self.gpu.commands(),
            self.control_errors,
            u8::from(self.needs_reset),
            format_type(self.gpu.last_command()),
            format_type(self.gpu.last_response()),
            self.gpu.last_response_len(),
            self.gpu.resource_count(),
            self.gpu.allocated_bytes(),
            display_info,
            self.gpu.backend().name(),
            self.gpu.capabilities().summary(),
            stats.transfers,
            stats.transfer_bytes,
            stats.transfer_nanos / 1_000,
            stats.flushes,
            stats.flush_pixels,
            stats.flush_nanos / 1_000,
            stats.presents,
            stats.present_nanos / 1_000,
        ))
    }

    fn reset(&mut self) {
        self.control.reset();
        self.cursor.reset();
        self.negotiated = 0;
        self.events_clear = 0;
        self.control_errors = 0;
        self.needs_reset = false;
        #[cfg(any(test, feature = "gpu-lab"))]
        if let Some(session) = self.lab.as_mut() {
            self.deferred = None;
            if let Some(flag) = &self.deferred_signal {
                flag.store(false, std::sync::atomic::Ordering::Release);
            }
            self.lab_scanout = None;
            self.lab_pixels = Vec::new();
            session.reset();
            self.needs_reset = session.failure().is_some();
        }
        self.gpu.reset();
        // Release guest backing pins only after native renderer backing and
        // 2D resources have been reset/detached.
        self.backing_pins.clear();
        self.scratch_readable.clear();
        self.scratch_readable.shrink_to(32);
        self.scratch_writable.clear();
        self.scratch_writable.shrink_to(32);
        self.scratch_request.clear();
        self.scratch_request.shrink_to(4096);
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use remu_gpu::TestDisplay;

    use super::*;
    use crate::queue::GuestMemory;

    const MEMORY_SIZE: usize = 0x1_0000;
    const TABLE: u64 = 0x1000;
    const AVAIL: u64 = 0x8000;
    const USED: u64 = 0x9000;
    const REQUEST: u64 = 0x4000;
    const RESPONSE: u64 = 0x6000;

    struct VecMemory {
        bytes: RefCell<Vec<u8>>,
        registry: Option<remu_core::DmaRegistry>,
    }

    impl VecMemory {
        fn new(size: usize) -> Self {
            Self {
                bytes: RefCell::new(vec![0; size]),
                registry: None,
            }
        }

        fn with_registry(size: usize, registry: remu_core::DmaRegistry) -> Self {
            Self {
                bytes: RefCell::new(vec![0; size]),
                registry: Some(registry),
            }
        }

        fn read(&self, gpa: u64, buffer: &mut [u8]) {
            let bytes = self.bytes.borrow();
            let start = gpa as usize;
            buffer.copy_from_slice(&bytes[start..start + buffer.len()]);
        }

        fn write(&self, gpa: u64, buffer: &[u8]) {
            let mut bytes = self.bytes.borrow_mut();
            let start = gpa as usize;
            bytes[start..start + buffer.len()].copy_from_slice(buffer);
        }
    }

    impl GuestMemory for VecMemory {
        fn read_guest(&self, gpa: GuestAddress, buffer: &mut [u8]) -> Result<()> {
            let bytes = self.bytes.borrow();
            let start = gpa.raw() as usize;
            let end = start + buffer.len();
            let source = bytes.get(start..end).ok_or(Error::UnmappedGuestMemory {
                gpa,
                size: buffer.len() as u64,
            })?;
            buffer.copy_from_slice(source);
            Ok(())
        }

        fn write_guest(&self, gpa: GuestAddress, buffer: &[u8]) -> Result<()> {
            let mut bytes = self.bytes.borrow_mut();
            let start = gpa.raw() as usize;
            let end = start + buffer.len();
            let target = bytes
                .get_mut(start..end)
                .ok_or(Error::UnmappedGuestMemory {
                    gpa,
                    size: buffer.len() as u64,
                })?;
            target.copy_from_slice(buffer);
            Ok(())
        }

        fn pin_guest(&self, gpa: GuestAddress, len: usize) -> Result<Option<remu_core::DmaPin>> {
            match &self.registry {
                Some(reg) => reg.pin(gpa, len).map(Some),
                None => Ok(None),
            }
        }
    }

    #[test]
    fn backing_pins_protect_attached_resource_and_fail_closed() {
        let registry = remu_core::DmaRegistry::default();
        let mem = VecMemory::with_registry(MEMORY_SIZE, registry.clone());
        let mut gpu = VirtioGpu::new(Box::new(TestDisplay::default()));

        // RESOURCE_CREATE_2D: 2x2 B8G8R8A8 (16 bytes).
        let mut create = vec![0u8; 40];
        create[0..4]
            .copy_from_slice(&remu_gpu::protocol_commands::RESOURCE_CREATE_2D.to_le_bytes());
        create[24..28].copy_from_slice(&7u32.to_le_bytes());
        create[28..32].copy_from_slice(&1u32.to_le_bytes());
        create[32..36].copy_from_slice(&2u32.to_le_bytes());
        create[36..40].copy_from_slice(&2u32.to_le_bytes());
        assert_eq!(
            &gpu.dispatch_control(&create, &mem, &[])[0..4],
            &remu_gpu::protocol_responses::OK_NODATA.to_le_bytes()
        );

        // RESOURCE_ATTACH_BACKING: 1 segment at 0xA000, len 16.
        let mut attach = vec![0u8; 48];
        attach[0..4]
            .copy_from_slice(&remu_gpu::protocol_commands::RESOURCE_ATTACH_BACKING.to_le_bytes());
        attach[24..28].copy_from_slice(&7u32.to_le_bytes());
        attach[28..32].copy_from_slice(&1u32.to_le_bytes());
        attach[32..40].copy_from_slice(&0xA000u64.to_le_bytes());
        attach[40..44].copy_from_slice(&16u32.to_le_bytes());
        assert_eq!(
            &gpu.dispatch_control(&attach, &mem, &[])[0..4],
            &remu_gpu::protocol_responses::OK_NODATA.to_le_bytes()
        );
        assert_eq!(registry.active_pins(), 1);
        assert!(registry
            .try_begin_reclaim(GuestAddress::new(0xA000), 0x1000)
            .is_err());

        // RESOURCE_DETACH_BACKING releases the pin.
        let mut detach = vec![0u8; 28];
        detach[0..4]
            .copy_from_slice(&remu_gpu::protocol_commands::RESOURCE_DETACH_BACKING.to_le_bytes());
        detach[24..28].copy_from_slice(&7u32.to_le_bytes());
        assert_eq!(
            &gpu.dispatch_control(&detach, &mem, &[])[0..4],
            &remu_gpu::protocol_responses::OK_NODATA.to_le_bytes()
        );
        assert_eq!(registry.active_pins(), 0);

        // Overlapping reclaim causes RESOURCE_ATTACH_BACKING to fail closed.
        let guard = registry
            .try_begin_reclaim(GuestAddress::new(0xA000), 0x1000)
            .unwrap();
        assert_eq!(
            &gpu.dispatch_control(&attach, &mem, &[])[0..4],
            &remu_gpu::protocol_responses::ERR_INVALID_PARAMETER.to_le_bytes()
        );
        assert!(gpu.gpu.backing_ranges(7).unwrap().is_empty());
        assert_eq!(registry.active_pins(), 0);
        drop(guard);

        // Re-attach then reset clears pins.
        assert_eq!(
            &gpu.dispatch_control(&attach, &mem, &[])[0..4],
            &remu_gpu::protocol_responses::OK_NODATA.to_le_bytes()
        );
        assert_eq!(registry.active_pins(), 1);
        gpu.reset();
        assert_eq!(registry.active_pins(), 0);
    }

    struct Harness {
        gpu: VirtioGpu,
        memory: VecMemory,
        avail: u16,
    }

    impl Harness {
        fn new() -> Self {
            let mut gpu = VirtioGpu::new(Box::new(TestDisplay::new()));
            let queue = gpu.queue(0).expect("control queue");
            queue.set_size(8).expect("size");
            queue
                .set_descriptor_table(GuestAddress::new(TABLE))
                .expect("descriptor table");
            queue
                .set_driver_ring(GuestAddress::new(AVAIL))
                .expect("avail");
            queue
                .set_device_ring(GuestAddress::new(USED))
                .expect("used");
            queue.set_ready(true).expect("ready");
            Self {
                gpu,
                memory: VecMemory::new(MEMORY_SIZE),
                avail: 0,
            }
        }

        /// Writes a descriptor and chains it to the previous one.
        fn descriptor(&self, index: u16, address: u64, length: u32, writable: bool, next: u16) {
            let base = TABLE + u64::from(index) * 16;
            let mut bytes = Vec::with_capacity(16);
            bytes.extend_from_slice(&address.to_le_bytes());
            bytes.extend_from_slice(&length.to_le_bytes());
            let flags = if writable { 2u16 } else { 0 };
            let flags = if next != 0xFFFF { flags | 1 } else { flags };
            bytes.extend_from_slice(&flags.to_le_bytes());
            bytes.extend_from_slice(&next.to_le_bytes());
            self.memory.write(base, &bytes);
        }

        fn submit(&mut self, request: &[u8], response_length: u32) -> Vec<u8> {
            self.memory.write(REQUEST, request);
            self.descriptor(0, REQUEST, request.len() as u32, false, 1);
            self.descriptor(1, RESPONSE, response_length, true, 0xFFFF);
            self.memory.write(
                AVAIL + 4 + 2 * u64::from(self.avail % 8),
                &0u16.to_le_bytes(),
            );
            self.memory
                .write(AVAIL + 2, &self.avail.wrapping_add(1).to_le_bytes());
            self.avail = self.avail.wrapping_add(1);
            assert!(self
                .gpu
                .handle_notify(0, &self.memory)
                .expect("handle notify"));
            let mut response = vec![0u8; response_length as usize];
            self.memory.read(RESPONSE, &mut response);
            response
        }

        fn used_index(&self) -> u16 {
            let mut bytes = [0u8; 2];
            self.memory.read(USED + 2, &mut bytes);
            u16::from_le_bytes(bytes)
        }
    }

    fn header(command: u32, payload: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&command.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&0u64.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(payload);
        out
    }

    fn put_u32(v: &mut [u8], off: usize, val: u32) {
        v[off..off + 4].copy_from_slice(&val.to_le_bytes());
    }

    #[test]
    fn display_info_is_answered_through_the_queue() {
        let mut harness = Harness::new();
        // 24-byte header + 16 virtio_gpu_display_one entries of 24 bytes.
        let response = harness.submit(&header(0x0100, &[]), 408);
        let command = u32::from_le_bytes(response[0..4].try_into().unwrap());
        assert_eq!(command, 0x1101);
        let width = u32::from_le_bytes(response[24 + 8..24 + 12].try_into().unwrap());
        let height = u32::from_le_bytes(response[24 + 12..24 + 16].try_into().unwrap());
        let enabled = u32::from_le_bytes(response[24 + 16..24 + 20].try_into().unwrap());
        assert_eq!((width, height, enabled), (1024, 768, 1));
        assert_eq!(harness.used_index(), 1);
    }

    #[test]
    fn malformed_request_is_answered_with_an_error() {
        let mut harness = Harness::new();
        // RESOURCE_CREATE_2D without its payload.
        let response = harness.submit(&header(0x0101, &[]), 24);
        let command = u32::from_le_bytes(response[0..4].try_into().unwrap());
        assert_eq!(command, 0x1205);
        assert_eq!(harness.used_index(), 1);
    }

    #[test]
    fn malformed_descriptor_chain_does_not_fail_the_vm() {
        let mut harness = Harness::new();
        harness.memory.write(REQUEST, &header(0x0100, &[]));
        // Descriptor 0 points to itself: the chain is a loop.
        let mut descriptor = Vec::new();
        descriptor.extend_from_slice(&REQUEST.to_le_bytes());
        descriptor.extend_from_slice(&24u32.to_le_bytes());
        descriptor.extend_from_slice(&1u16.to_le_bytes()); // NEXT
        descriptor.extend_from_slice(&0u16.to_le_bytes()); // next = self
        harness.memory.write(TABLE, &descriptor);
        let mut ring = [0u8; 8];
        ring[2..4].copy_from_slice(&1u16.to_le_bytes());
        ring[4..6].copy_from_slice(&0u16.to_le_bytes());
        harness.memory.write(AVAIL, &ring);

        let used = harness
            .gpu
            .handle_notify(0, &harness.memory)
            .expect("a malformed chain must not fail the device");
        assert!(used);
        assert_eq!(harness.used_index(), 1);
        assert!(!harness.gpu.take_needs_reset());
        let diagnostics = harness.gpu.diagnostics().expect("diagnostics");
        assert!(diagnostics.contains("errors=1"), "{diagnostics}");
    }

    #[test]
    fn oversized_request_is_completed_without_failing_the_vm() {
        let mut harness = Harness::new();
        // Descriptor 0 claims MAX_REQUEST + 1 bytes; descriptor 1 is writable.
        harness.descriptor(0, REQUEST, MAX_REQUEST as u32 + 1, false, 1);
        harness.descriptor(1, RESPONSE, 24, true, 0xFFFF);
        let mut ring = [0u8; 8];
        ring[2..4].copy_from_slice(&1u16.to_le_bytes());
        ring[4..6].copy_from_slice(&0u16.to_le_bytes());
        harness.memory.write(AVAIL, &ring);

        assert!(harness
            .gpu
            .handle_notify(0, &harness.memory)
            .expect("an oversized request must not fail the device"));
        assert_eq!(harness.used_index(), 1);
        let mut written = [0u8; 4];
        harness.memory.read(USED + 4, &mut written);
        assert_eq!(u32::from_le_bytes(written), 0);
        assert!(harness
            .gpu
            .diagnostics()
            .expect("diagnostics")
            .contains("errors=1"));
    }

    #[test]
    fn corrupt_available_ring_requests_a_device_reset() {
        let mut harness = Harness::new();
        let mut ring = [0u8; 8];
        ring[2..4].copy_from_slice(&1u16.to_le_bytes());
        ring[4..6].copy_from_slice(&99u16.to_le_bytes()); // head >= queue size
        harness.memory.write(AVAIL, &ring);

        let used = harness
            .gpu
            .handle_notify(0, &harness.memory)
            .expect("a corrupt ring must not fail the device");
        assert!(!used);
        assert!(harness.gpu.take_needs_reset());
        assert!(!harness.gpu.take_needs_reset());
    }

    #[test]
    fn reset_clears_gpu_state() {
        let mut harness = Harness::new();
        harness.submit(&header(0x0100, &[]), 408);
        assert_eq!(harness.gpu.commands(), 1);
        harness.gpu.reset();
        assert_eq!(harness.gpu.commands(), 0);
        assert_eq!(harness.gpu.queue_indices(), Some((0, 0)));
        assert!(harness
            .gpu
            .diagnostics()
            .expect("diagnostics")
            .contains("commands=0"));
    }

    #[test]
    fn config_space_reports_one_scanout() {
        let mut gpu = VirtioGpu::new(Box::new(TestDisplay::new()));
        assert_eq!(
            gpu.read_config(8, AccessSize::Dword).expect("num_scanouts"),
            1
        );
        // Sub-dword reads inside num_scanouts (little-endian 0x0000_0001).
        assert_eq!(
            gpu.read_config(8, AccessSize::Byte)
                .expect("num_scanouts b0"),
            1
        );
        assert_eq!(
            gpu.read_config(9, AccessSize::Byte)
                .expect("num_scanouts b1"),
            0
        );
        gpu.write_config(4, AccessSize::Dword, 0x1122_3344)
            .expect("write events_clear");
        assert_eq!(
            gpu.read_config(5, AccessSize::Byte)
                .expect("events_clear b1"),
            0x33
        );
        assert_eq!(
            gpu.read_config(6, AccessSize::Word)
                .expect("events_clear hi"),
            0x1122
        );
        assert_eq!(
            gpu.read_config(7, AccessSize::Word)
                .expect("cross-field read"),
            0x0111
        );
        gpu.write_config(5, AccessSize::Byte, 0xAA)
            .expect("sub-dword write events_clear");
        assert_eq!(
            gpu.read_config(4, AccessSize::Dword)
                .expect("events_clear updated"),
            0x1122_AA44
        );
        assert_eq!(gpu.read_config(0, AccessSize::Dword).expect("events"), 0);
        assert!(gpu.read_config(15, AccessSize::Word).is_err());
        assert!(gpu.read_config(0x100, AccessSize::Dword).is_err());
    }

    #[test]
    fn only_implemented_features_are_advertised() {
        let gpu = VirtioGpu::new(Box::new(TestDisplay::new()));
        let features = gpu.device_features();
        assert_eq!(
            features & features::VIRTIO_F_VERSION_1,
            features::VIRTIO_F_VERSION_1
        );
        // No 3D (VIRGL) or other virtio-gpu feature bits (EDID, UUID, blob,
        // context init, resource sync) are advertised.
        assert_eq!(features & 0x3F, 0);
        assert_eq!(features & 1, 0);
        assert_eq!(gpu.device_id(), 16);
        assert_eq!(gpu.queue_count(), 2);
    }

    #[test]
    fn software_backend_capabilities_and_telemetry_are_reported() {
        let (gpu, telemetry) =
            VirtioGpu::new_with_stats(Box::new(TestDisplay::new()), GpuBackendKind::Software2d);
        assert_eq!(gpu.backend(), GpuBackendKind::Software2d);
        let caps = gpu.capabilities();
        assert!(caps.host_presentation);
        assert!(caps.virtio_gpu_2d);
        assert!(!caps.guest_gles_acceleration);
        assert!(!caps.guest_vulkan_acceleration);
        assert!(!caps.virgl_advertised);
        assert!(!caps.capset_advertised);
        assert_eq!(gpu.stats(), GpuStats::default());
        assert_eq!(telemetry.snapshot(), GpuStats::default());
        assert_eq!(gpu.telemetry().snapshot(), GpuStats::default());
        let diagnostics = gpu.diagnostics().expect("diagnostics");
        assert!(diagnostics.contains("backend=software-2d"), "{diagnostics}");
        assert!(diagnostics.contains("guest_gles_accel=no"), "{diagnostics}");
        assert!(diagnostics.contains("virgl_advertised=no"), "{diagnostics}");
        assert!(diagnostics.contains("transfers=0"), "{diagnostics}");
    }

    #[test]
    fn scanout_switch_revalidates_damage_and_retired_ids() {
        let mut h = Harness::new();
        h.gpu.install_lab_session(live_lab_session(), true);
        let mut check = |cmd: Vec<u8>, code: u32| {
            let resp = h.submit(&cmd, 24);
            assert_eq!(resp[..4], code.to_le_bytes());
            assert_eq!(h.used_index(), h.avail);
        };
        check(ctx_create_cmd(6), 0x1100);
        check(create_cmd(0, 42), 0x1100);
        check(create_cmd(0, 43), 0x1100);
        check(attach_cmd(6, 42), 0x1100);
        check(attach_cmd(6, 43), 0x1100);
        check(flush_cmd(0, 42), 0x1100);
        check(set_scanout_cmd(0, 42), 0x1100);
        check(flush_cmd(0, 0), 0x1203);
        check(flush_cmd(0, 99), 0x1203);
        let mut bad = flush_cmd(0, 43);
        put_u32(&mut bad, 24, u32::MAX);
        check(bad, 0x1205);
        check(flush_cmd(0, 43), 0x1100);
        check(set_scanout_cmd(0, 43), 0x1100);
        check(flush_cmd(0, 42), 0x1100);
        check(flush_cmd(0, 43), 0x1100);
        check(header(0x102, &43u64.to_le_bytes()), 0x1100);
        check(flush_cmd(0, 43), 0x1203);
        assert_eq!((h.gpu.lab_flushes, h.gpu.lab_skipped), (1, 3));
        h.gpu.reset();
        assert!(h.gpu.lab_scanout.is_none() && h.gpu.lab_pixels.is_empty());
    }

    fn attach_cmd(ctx: u32, id: u32) -> Vec<u8> {
        let mut cmd = header(0x202, &u64::from(id).to_le_bytes());
        put_u32(&mut cmd, 16, ctx);
        cmd
    }
    fn live_lab_session() -> remu_gpu::experimental::Gpu3d {
        let mut session = lab::mock_session();
        session
            .select_lab_features(
                remu_gpu::experimental::VIRGL
                    | remu_gpu::experimental::CONTEXT_INIT
                    | remu_gpu::experimental::RESOURCE_BLOB,
            )
            .unwrap();
        session
    }

    fn ctx_create_cmd(ctx: u32) -> Vec<u8> {
        let mut cmd = header(0x200, &[0; 72]);
        put_u32(&mut cmd, 16, ctx);
        cmd[32..36].copy_from_slice(b"remu");
        put_u32(&mut cmd, 24, 4); // nlen
        put_u32(&mut cmd, 28, 3); // context_init
        cmd
    }

    fn create_cmd(ctx: u32, res_id: u32) -> Vec<u8> {
        let mut cmd = header(0x204, &[0; 48]);
        put_u32(&mut cmd, 16, ctx);
        put_u32(&mut cmd, 24, res_id); // resource_id
        put_u32(&mut cmd, 28, 2); // PIPE_TEXTURE_2D
        put_u32(&mut cmd, 32, 67); // R8G8B8A8_UNORM
        put_u32(&mut cmd, 36, 0x5014_000A); // bind
        put_u32(&mut cmd, 40, 2); // width
        put_u32(&mut cmd, 44, 2); // height
        put_u32(&mut cmd, 48, 1); // depth
        put_u32(&mut cmd, 52, 1); // array_size
        put_u32(&mut cmd, 56, 0); // last_level
        put_u32(&mut cmd, 60, 0); // nr_samples
        put_u32(&mut cmd, 64, 0); // flags
        put_u32(&mut cmd, 68, 0); // padding
        cmd
    }

    fn set_scanout_cmd(scanout_id: u32, res_id: u32) -> Vec<u8> {
        let mut cmd = header(0x103, &[0; 24]);
        put_u32(&mut cmd, 24, 0); // rect.x
        put_u32(&mut cmd, 28, 0); // rect.y
        put_u32(&mut cmd, 32, 2); // rect.width
        put_u32(&mut cmd, 36, 2); // rect.height
        put_u32(&mut cmd, 40, scanout_id);
        put_u32(&mut cmd, 44, res_id);
        cmd
    }

    fn flush_cmd(ctx: u32, res_id: u32) -> Vec<u8> {
        let mut cmd = header(0x104, &[0; 24]);
        put_u32(&mut cmd, 16, ctx);
        put_u32(&mut cmd, 24, 0); // rect.x
        put_u32(&mut cmd, 28, 0); // rect.y
        put_u32(&mut cmd, 32, 2); // rect.width
        put_u32(&mut cmd, 36, 2); // rect.height
        put_u32(&mut cmd, 40, res_id); // resource_id
        put_u32(&mut cmd, 44, 0); // padding
        cmd
    }

    #[test]
    fn flush_to_non_scanout_resource_is_skipped() {
        let mut harness = Harness::new();
        harness.gpu.install_lab_session(live_lab_session(), true);
        // Create context 6 → host ID allocated from 0x1_0000
        let resp = harness.submit(&ctx_create_cmd(6), 96);
        assert_eq!(
            u32::from_le_bytes(resp[0..4].try_into().unwrap()),
            0x1100u32
        );

        // Create texture resource 42 as guest ID (used directly as host ID in live mode)
        let resp = harness.submit(&create_cmd(0, 42), 72);
        assert_eq!(
            u32::from_le_bytes(resp[0..4].try_into().unwrap()),
            0x1100u32
        );

        assert_eq!(
            harness.submit(&attach_cmd(6, 42), 24)[..4],
            0x1100u32.to_le_bytes()
        );
        // Bind resource 42 to scanout 0
        let resp = harness.submit(&set_scanout_cmd(0, 42), 48);
        assert_eq!(
            u32::from_le_bytes(resp[0..4].try_into().unwrap()),
            0x1100u32
        );

        assert_eq!(
            harness.submit(&create_cmd(0, 99), 24)[..4],
            0x1100_u32.to_le_bytes()
        );
        // Flush a non-scanout resource (99) — should skip readback, return OK_NODATA
        let before_flushes = harness.gpu.lab_flushes;
        let resp = harness.submit(&flush_cmd(0, 99), 48);
        assert_eq!(
            u32::from_le_bytes(resp[0..4].try_into().unwrap()),
            0x1100u32
        );
        assert_eq!(
            harness.gpu.lab_flushes, before_flushes,
            "non-scanout flush should not increment flush count"
        );
    }

    #[test]
    fn flush_to_active_scanout_is_read_back() {
        let mut harness = Harness::new();
        harness.gpu.install_lab_session(live_lab_session(), true);
        // Create context 6 → host ID allocated from 0x1_0000
        let resp = harness.submit(&ctx_create_cmd(6), 96);
        assert_eq!(
            u32::from_le_bytes(resp[0..4].try_into().unwrap()),
            0x1100u32
        );

        // Create texture resource 42 as guest ID
        let resp = harness.submit(&create_cmd(0, 42), 72);
        assert_eq!(
            u32::from_le_bytes(resp[0..4].try_into().unwrap()),
            0x1100u32
        );

        assert_eq!(
            harness.submit(&attach_cmd(6, 42), 24)[..4],
            0x1100u32.to_le_bytes()
        );
        // Bind resource 42 to scanout 0
        let resp = harness.submit(&set_scanout_cmd(0, 42), 48);
        assert_eq!(
            u32::from_le_bytes(resp[0..4].try_into().unwrap()),
            0x1100u32
        );

        // Flush the active scanout resource — should proceed with readback
        let before_flushes = harness.gpu.lab_flushes;
        let resp = harness.submit(&flush_cmd(0, 42), 48);
        assert_eq!(
            u32::from_le_bytes(resp[0..4].try_into().unwrap()),
            0x1100u32
        );
        assert!(
            harness.gpu.lab_flushes > before_flushes,
            "scanout flush should increment flush count"
        );
    }
}
