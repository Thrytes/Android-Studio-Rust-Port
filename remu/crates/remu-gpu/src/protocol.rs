//! virtio-gpu 2D command processing.
//!
//! Implements the control-queue subset Linux's virtio_gpu DRM driver and
//! Android's DRM/minigbm stack use: display info, 2D resources with guest
//! backing memory, scanout setup, 2D transfers and flushes. 3D commands are
//! answered as unsupported rather than being silently dropped.
//!
//! Request and response layouts follow `include/uapi/linux/virtio_gpu.h`
//! (virtio-gpu 1.x):
//!
//! * `virtio_gpu_ctrl_hdr` is 24 bytes (type, flags, fence_id, ctx_id,
//!   ring_idx + padding).
//! * `virtio_gpu_rect` is 16 bytes (x, y, width, height).
//! * `virtio_gpu_display_one` is 24 bytes (rect, enabled, flags).
//! * `SET_SCANOUT` carries the rectangle first, then `scanout_id` and
//!   `resource_id`.
//! * `TRANSFER_TO_HOST_2D` carries the rectangle first, then `offset`,
//!   `resource_id` and padding.
//! * `RESOURCE_FLUSH` carries the rectangle first, then `resource_id` and
//!   padding.
//!
//! Guest memory is accessed through [`GuestMemory`], so the device does not
//! depend on a particular transport or address-space implementation.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Instant;

use crate::backend::{BackendCapabilities, GpuBackendKind, HostDisplay, Limits, Rect, Scanout};

/// Size of `virtio_gpu_ctrl_hdr` in bytes.
const HEADER_SIZE: usize = 24;
/// Size of `virtio_gpu_display_one` in bytes (rect, enabled, flags).
const DISPLAY_ONE_SIZE: usize = 24;
/// Maximum number of scanouts in `GET_DISPLAY_INFO` (VIRTIO_GPU_MAX_SCANOUTS).
const MAX_SCANOUTS: usize = 16;
/// Maximum retained capacity of the reusable flush pixel buffer (in pixels).
/// Enough to flush a 1920x1080 surface without reallocating (8 MiB), while
/// ensuring an unusually large flush does not pin memory forever.
const MAX_RETAINED_FLUSH_PIXELS: usize = 1920 * 1080;
/// Maximum retained capacity of the reusable transfer line buffer (in bytes).
const MAX_RETAINED_TRANSFER_BYTES: usize = 64 * 1024;

/// Supported 2D pixel formats from `enum virtio_gpu_formats`
/// (`include/uapi/linux/virtio_gpu.h`).
///
/// Channel names follow memory byte order (left to right in guest memory).
/// All standardized 2D virtio-gpu formats are 32-bit (4 bytes per pixel).
/// The host display framebuffer uses canonical `0xAARRGGBB` `u32` pixels
/// (identical to little-endian `B8G8R8A8_UNORM`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum PixelFormat {
    /// `[B, G, R, A]` (DRM little-endian `ARGB8888`).
    B8G8R8A8Unorm = 1,
    /// `[B, G, R, X]` (DRM little-endian `XRGB8888`, unused byte forced to `0xFF`).
    B8G8R8X8Unorm = 2,
    /// `[A, R, G, B]`.
    A8R8G8B8Unorm = 3,
    /// `[X, R, G, B]` (unused byte forced to `0xFF`).
    X8R8G8B8Unorm = 4,
    /// `[R, G, B, A]` (DRM little-endian `ABGR8888`, Android `RGBA_8888`).
    R8G8B8A8Unorm = 67,
    /// `[X, B, G, R]` (unused byte forced to `0xFF`).
    X8B8G8R8Unorm = 68,
    /// `[A, B, G, R]`.
    A8B8G8R8Unorm = 121,
    /// `[R, G, B, X]` (DRM little-endian `XBGR8888`, Android `RGBX_8888`, unused byte forced to `0xFF`).
    R8G8B8X8Unorm = 134,
}

impl PixelFormat {
    /// Parses a wire `virtio_gpu_formats` discriminant.
    ///
    /// Unknown or unsupported format identifiers return `None` rather than
    /// being accepted silently.
    pub const fn from_raw(raw: u32) -> Option<Self> {
        match raw {
            1 => Some(Self::B8G8R8A8Unorm),
            2 => Some(Self::B8G8R8X8Unorm),
            3 => Some(Self::A8R8G8B8Unorm),
            4 => Some(Self::X8R8G8B8Unorm),
            67 => Some(Self::R8G8B8A8Unorm),
            68 => Some(Self::X8B8G8R8Unorm),
            121 => Some(Self::A8B8G8R8Unorm),
            134 => Some(Self::R8G8B8X8Unorm),
            _ => None,
        }
    }

    /// Wire discriminant sent by the guest.
    pub const fn raw(self) -> u32 {
        self as u32
    }

    /// Bytes per pixel in guest backing memory and host resource storage.
    pub const fn bytes_per_pixel(self) -> usize {
        4
    }

    /// Converts one pixel in this format to canonical host `0xAARRGGBB`.
    ///
    /// For `X` (unused-channel) formats the alpha channel is forced to `0xFF`
    /// so garbage in the ignored byte never leaks into the host framebuffer.
    #[inline]
    pub const fn to_argb8888(self, bytes: [u8; 4]) -> u32 {
        match self {
            Self::B8G8R8A8Unorm => u32::from_le_bytes(bytes),
            Self::B8G8R8X8Unorm => u32::from_le_bytes([bytes[0], bytes[1], bytes[2], 0xFF]),
            Self::A8R8G8B8Unorm => u32::from_le_bytes([bytes[3], bytes[2], bytes[1], bytes[0]]),
            Self::X8R8G8B8Unorm => u32::from_le_bytes([bytes[3], bytes[2], bytes[1], 0xFF]),
            Self::R8G8B8A8Unorm => u32::from_le_bytes([bytes[2], bytes[1], bytes[0], bytes[3]]),
            Self::X8B8G8R8Unorm => u32::from_le_bytes([bytes[1], bytes[2], bytes[3], 0xFF]),
            Self::A8B8G8R8Unorm => u32::from_le_bytes([bytes[1], bytes[2], bytes[3], bytes[0]]),
            Self::R8G8B8X8Unorm => u32::from_le_bytes([bytes[2], bytes[1], bytes[0], 0xFF]),
        }
    }
}

/// virtio-gpu request types handled by this device.
pub mod commands {
    /// Get display information.
    pub const GET_DISPLAY_INFO: u32 = 0x0100;
    /// Create a 2D resource.
    pub const RESOURCE_CREATE_2D: u32 = 0x0101;
    /// Destroy a resource.
    pub const RESOURCE_UNREF: u32 = 0x0102;
    /// Configure a scanout.
    pub const SET_SCANOUT: u32 = 0x0103;
    /// Flush a resource rectangle to the display.
    pub const RESOURCE_FLUSH: u32 = 0x0104;
    /// Transfer guest memory into a resource.
    pub const TRANSFER_TO_HOST_2D: u32 = 0x0105;
    /// Attach guest memory to a resource.
    pub const RESOURCE_ATTACH_BACKING: u32 = 0x0106;
    /// Detach guest memory from a resource.
    pub const RESOURCE_DETACH_BACKING: u32 = 0x0107;
}

/// virtio-gpu response types.
pub mod responses {
    /// Command completed without payload.
    pub const OK_NODATA: u32 = 0x1100;
    /// Display information payload follows.
    pub const OK_DISPLAY_INFO: u32 = 0x1101;
    /// Unexpected error.
    pub const ERR_UNSPEC: u32 = 0x1200;
    /// Out of memory (or over the configured limit).
    pub const ERR_OUT_OF_MEMORY: u32 = 0x1201;
    /// Invalid scanout id.
    pub const ERR_INVALID_SCANOUT_ID: u32 = 0x1202;
    /// Invalid resource id.
    pub const ERR_INVALID_RESOURCE_ID: u32 = 0x1203;
    /// Invalid parameter.
    pub const ERR_INVALID_PARAMETER: u32 = 0x1205;
}

/// Device errors.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The command buffer is shorter than the structure it claims to be.
    Truncated,
    /// A guest memory window could not be read.
    Memory,
    /// The guest referenced an unknown resource.
    InvalidResource,
    /// A field is out of range or inconsistent.
    InvalidParameter,
    /// A limit configured in [`Limits`] would be exceeded.
    OutOfResources,
    /// The guest referenced an unknown scanout.
    InvalidScanout,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Truncated => write!(f, "command is truncated"),
            Self::Memory => write!(f, "guest memory access failed"),
            Self::InvalidResource => write!(f, "invalid resource id"),
            Self::InvalidParameter => write!(f, "invalid parameter"),
            Self::OutOfResources => write!(f, "resource limit exceeded"),
            Self::InvalidScanout => write!(f, "invalid scanout id"),
        }
    }
}

impl std::error::Error for Error {}

/// Read access to guest physical memory.
pub trait GuestMemory {
    /// Copies `buffer.len()` bytes from guest address `gpa`.
    fn read(&self, gpa: u64, buffer: &mut [u8]) -> Result<(), Error>;
}

/// [`GuestMemory`] over a host slice, for tests.
pub struct SliceMemory<'a> {
    bytes: &'a [u8],
}

impl<'a> SliceMemory<'a> {
    /// Views `bytes` as guest memory starting at address 0.
    pub fn new(bytes: &'a [u8]) -> Self {
        Self { bytes }
    }
}

impl GuestMemory for SliceMemory<'_> {
    fn read(&self, gpa: u64, buffer: &mut [u8]) -> Result<(), Error> {
        let start = usize::try_from(gpa).map_err(|_| Error::Memory)?;
        let end = start.checked_add(buffer.len()).ok_or(Error::Memory)?;
        let source = self.bytes.get(start..end).ok_or(Error::Memory)?;
        buffer.copy_from_slice(source);
        Ok(())
    }
}

/// One guest memory window backing a resource.
#[derive(Clone, Copy, Debug)]
struct Backing {
    gpa: u64,
    length: u32,
}

/// A 2D resource: pixels plus the guest windows they are transferred from.
#[derive(Debug)]
struct Resource {
    format: PixelFormat,
    width: u32,
    height: u32,
    data: Vec<u8>,
    backing: Vec<Backing>,
    backing_len: u64,
}

impl Resource {
    fn stride(&self) -> usize {
        self.width as usize * self.format.bytes_per_pixel()
    }

    fn byte_len(&self) -> u64 {
        self.data.len() as u64
    }
}

/// Snapshot of lightweight virtio-gpu telemetry counters and host timings.
///
/// Counters are always maintained (a few relaxed atomic increments per
/// command) so performance baselines can be captured without a separate
/// profiling build. Durations are nanoseconds spent on the host while
/// servicing guest commands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GpuStats {
    /// Control commands processed.
    pub commands: u64,
    /// `TRANSFER_TO_HOST_2D` commands completed successfully.
    pub transfers: u64,
    /// Guest backing bytes copied by those transfers.
    pub transfer_bytes: u64,
    /// Host nanoseconds spent servicing transfers (memory copy).
    pub transfer_nanos: u64,
    /// Visible `RESOURCE_FLUSH` commands sent to the host display.
    pub flushes: u64,
    /// Pixels converted and handed to the host display.
    pub flush_pixels: u64,
    /// Host nanoseconds spent converting flushes (format conversion +
    /// `HostDisplay::flush`).
    pub flush_nanos: u64,
    /// Calls made into [`HostDisplay::flush`].
    pub presents: u64,
    /// Host nanoseconds spent inside [`HostDisplay::flush`] (presentation
    /// copy / notification).
    pub present_nanos: u64,
}

#[derive(Debug, Default)]
struct GpuStatsInner {
    commands: AtomicU64,
    transfers: AtomicU64,
    transfer_bytes: AtomicU64,
    transfer_nanos: AtomicU64,
    flushes: AtomicU64,
    flush_pixels: AtomicU64,
    flush_nanos: AtomicU64,
    presents: AtomicU64,
    present_nanos: AtomicU64,
}

/// Shared handle for reading virtio-gpu telemetry while the VM runs.
#[derive(Clone, Debug, Default)]
pub struct GpuStatsHandle {
    inner: Arc<GpuStatsInner>,
}

impl GpuStatsHandle {
    /// Current telemetry snapshot.
    pub fn snapshot(&self) -> GpuStats {
        GpuStats {
            commands: self.inner.commands.load(Ordering::Relaxed),
            transfers: self.inner.transfers.load(Ordering::Relaxed),
            transfer_bytes: self.inner.transfer_bytes.load(Ordering::Relaxed),
            transfer_nanos: self.inner.transfer_nanos.load(Ordering::Relaxed),
            flushes: self.inner.flushes.load(Ordering::Relaxed),
            flush_pixels: self.inner.flush_pixels.load(Ordering::Relaxed),
            flush_nanos: self.inner.flush_nanos.load(Ordering::Relaxed),
            presents: self.inner.presents.load(Ordering::Relaxed),
            present_nanos: self.inner.present_nanos.load(Ordering::Relaxed),
        }
    }

    /// Clears all counters (used on device reset and in tests).
    pub fn reset(&self) {
        for counter in [
            &self.inner.commands,
            &self.inner.transfers,
            &self.inner.transfer_bytes,
            &self.inner.transfer_nanos,
            &self.inner.flushes,
            &self.inner.flush_pixels,
            &self.inner.flush_nanos,
            &self.inner.presents,
            &self.inner.present_nanos,
        ] {
            counter.store(0, Ordering::Relaxed);
        }
    }

    fn record_command(&self) {
        self.inner.commands.fetch_add(1, Ordering::Relaxed);
    }

    fn record_transfer(&self, bytes: u64, nanos: u64) {
        self.inner.transfers.fetch_add(1, Ordering::Relaxed);
        self.inner
            .transfer_bytes
            .fetch_add(bytes, Ordering::Relaxed);
        self.inner
            .transfer_nanos
            .fetch_add(nanos, Ordering::Relaxed);
    }

    fn record_flush(&self, pixels: u64, nanos: u64, present_nanos: u64) {
        self.inner.flushes.fetch_add(1, Ordering::Relaxed);
        self.inner.flush_pixels.fetch_add(pixels, Ordering::Relaxed);
        self.inner.flush_nanos.fetch_add(nanos, Ordering::Relaxed);
        self.inner.presents.fetch_add(1, Ordering::Relaxed);
        self.inner
            .present_nanos
            .fetch_add(present_nanos, Ordering::Relaxed);
    }
}

/// The 2D virtio-gpu device.
pub struct Gpu2d {
    display: Box<dyn HostDisplay>,
    limits: Limits,
    backend: GpuBackendKind,
    stats: GpuStatsHandle,
    resources: BTreeMap<u32, Resource>,
    scanout: Option<u32>,
    scanout_rect: Rect,
    allocated_bytes: u64,
    last_command: Option<u32>,
    last_response: Option<u32>,
    last_response_len: usize,
    last_display_info: Option<(u32, u32, bool)>,
    transfer_scratch: Vec<u8>,
    flush_scratch: Vec<u32>,
    /// Opt-in compatibility quirk for Android Cuttlefish `com.google.cf.gralloc`
    /// in software 2D mode: Linux `virtio_gpu_mode_dumb_create` hardcodes
    /// `B8G8R8X8_UNORM` (2) while minigbm writes `RGBA_8888` (`[R, G, B, A]`).
    /// Disabled by default so `PixelFormat` stays strictly spec-compliant.
    dumb_buffer_rgba_quirk: bool,
}

fn read_u32(cmd: &[u8], offset: usize) -> Result<u32, Error> {
    let bytes = cmd.get(offset..offset + 4).ok_or(Error::Truncated)?;
    Ok(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

fn read_u64(cmd: &[u8], offset: usize) -> Result<u64, Error> {
    let low = u64::from(read_u32(cmd, offset)?);
    let high = u64::from(read_u32(cmd, offset + 4)?);
    Ok(low | (high << 32))
}

fn read_rect(cmd: &[u8], offset: usize) -> Result<Rect, Error> {
    Ok(Rect {
        x: read_u32(cmd, offset)?,
        y: read_u32(cmd, offset + 4)?,
        width: read_u32(cmd, offset + 8)?,
        height: read_u32(cmd, offset + 12)?,
    })
}

impl Gpu2d {
    /// Creates the device with the default software 2D backend.
    pub fn new(display: Box<dyn HostDisplay>, limits: Limits) -> Self {
        let (device, _) = Self::new_with_stats(display, limits, GpuBackendKind::default());
        device
    }

    /// Creates the device with an explicit backend selection.
    pub fn with_backend(
        display: Box<dyn HostDisplay>,
        limits: Limits,
        backend: GpuBackendKind,
    ) -> Self {
        let (device, _) = Self::new_with_stats(display, limits, backend);
        device
    }

    /// Creates the device and returns a shared telemetry handle.
    pub fn new_with_stats(
        display: Box<dyn HostDisplay>,
        limits: Limits,
        backend: GpuBackendKind,
    ) -> (Self, GpuStatsHandle) {
        let stats = GpuStatsHandle::default();
        let device = Self {
            display,
            limits,
            backend,
            stats: stats.clone(),
            resources: BTreeMap::new(),
            scanout: None,
            scanout_rect: Rect::default(),
            allocated_bytes: 0,
            last_command: None,
            last_response: None,
            last_response_len: 0,
            last_display_info: None,
            transfer_scratch: Vec::new(),
            flush_scratch: Vec::new(),
            dumb_buffer_rgba_quirk: false,
        };
        (device, stats)
    }

    /// Enable or disable the Android Cuttlefish dumb-buffer RGBA compatibility
    /// quirk (interprets `B8G8R8X8_UNORM` 2D scanout flushes as `[R, G, B, X]`).
    pub fn set_dumb_buffer_rgba_quirk(&mut self, enabled: bool) {
        self.dumb_buffer_rgba_quirk = enabled;
    }

    /// Host display backend.
    pub fn display(&self) -> &dyn HostDisplay {
        &*self.display
    }

    /// Mutable access to the host display backend.
    pub fn display_mut(&mut self) -> &mut dyn HostDisplay {
        &mut *self.display
    }

    /// Selected graphics backend.
    pub fn backend(&self) -> GpuBackendKind {
        self.backend
    }

    /// Capabilities reported by the selected backend.
    pub fn capabilities(&self) -> BackendCapabilities {
        self.backend.capabilities()
    }

    /// Telemetry snapshot.
    pub fn stats(&self) -> GpuStats {
        self.stats.snapshot()
    }

    /// Shared telemetry handle.
    pub fn stats_handle(&self) -> GpuStatsHandle {
        self.stats.clone()
    }

    /// Returns the currently attached guest backing `(gpa, length)` segments
    /// for `resource_id`, if the resource exists.
    pub fn backing_ranges(&self, resource_id: u32) -> Option<Vec<(u64, u32)>> {
        self.resources
            .get(&resource_id)
            .map(|r| r.backing.iter().map(|b| (b.gpa, b.length)).collect())
    }

    /// Clears all resources, scanout state and accounting.
    ///
    /// Called when the driver resets the device (status write of zero).
    pub fn reset(&mut self) {
        self.resources.clear();
        self.allocated_bytes = 0;
        self.scanout = None;
        self.scanout_rect = Rect::default();
        self.display.set_scanout(Scanout::disabled());
        self.stats.reset();
        self.last_command = None;
        self.last_response = None;
        self.last_response_len = 0;
        self.last_display_info = None;
        self.transfer_scratch = Vec::new();
        self.flush_scratch = Vec::new();
    }

    /// Processes one control-queue command and returns the response bytes.
    ///
    /// The response always has a valid virtio-gpu header; failures are
    /// reported with the matching error response type.
    pub fn process(&mut self, cmd: &[u8], memory: &dyn GuestMemory) -> Vec<u8> {
        if cmd.len() < HEADER_SIZE {
            return Vec::new();
        }
        let command = match read_u32(cmd, 0) {
            Ok(command) => command,
            Err(_) => return Vec::new(),
        };
        self.stats.record_command();
        let result = match command {
            commands::GET_DISPLAY_INFO => self.get_display_info(),
            commands::RESOURCE_CREATE_2D => self.create_2d(cmd),
            commands::RESOURCE_UNREF => self.unref(cmd),
            commands::SET_SCANOUT => self.set_scanout(cmd),
            commands::RESOURCE_FLUSH => self.flush(cmd),
            commands::TRANSFER_TO_HOST_2D => self.transfer(cmd, memory),
            commands::RESOURCE_ATTACH_BACKING => self.attach_backing(cmd),
            commands::RESOURCE_DETACH_BACKING => self.detach_backing(cmd),
            _ => Err(Error::InvalidParameter),
        };
        let (response_type, out) = match result {
            Ok((response_type, payload)) => (response_type, response(cmd, response_type, &payload)),
            Err(error) => {
                let response_type = match error {
                    Error::OutOfResources => responses::ERR_OUT_OF_MEMORY,
                    Error::InvalidResource => responses::ERR_INVALID_RESOURCE_ID,
                    Error::InvalidScanout => responses::ERR_INVALID_SCANOUT_ID,
                    Error::InvalidParameter | Error::Truncated => responses::ERR_INVALID_PARAMETER,
                    Error::Memory => responses::ERR_UNSPEC,
                };
                (response_type, response(cmd, response_type, &[]))
            }
        };
        self.last_command = Some(command);
        self.last_response = Some(response_type);
        self.last_response_len = out.len();
        out
    }

    fn get_display_info(&mut self) -> Result<(u32, Vec<u8>), Error> {
        // The panel is host configuration: its connection state and dimensions
        // exist before the guest creates a resource or binds a scanout.
        let panel = self.display.panel();
        let enabled = panel.is_active();
        let width = if enabled { panel.width } else { 0 };
        let height = if enabled { panel.height } else { 0 };
        self.last_display_info = Some((width, height, enabled));
        let mut payload = Vec::with_capacity(MAX_SCANOUTS * DISPLAY_ONE_SIZE);
        for index in 0..MAX_SCANOUTS {
            let active = index == 0 && enabled;
            let (x, y, w, h, enabled_value) = if active {
                (0u32, 0u32, width, height, 1u32)
            } else {
                (0u32, 0u32, 0u32, 0u32, 0u32)
            };
            // virtio_gpu_display_one: rect (x, y, width, height), enabled, flags.
            for value in [x, y, w, h, enabled_value, 0u32] {
                payload.extend_from_slice(&value.to_le_bytes());
            }
        }
        Ok((responses::OK_DISPLAY_INFO, payload))
    }

    /// Transfer scanout ownership away from the software resource. A
    /// subsequent UNREF of that buffer must not disable its replacement.
    #[cfg(any(test, feature = "gpu-lab"))]
    pub fn set_native_scanout(&mut self, scanout: Scanout) {
        self.scanout = None;
        self.scanout_rect = Rect::default();
        self.display.set_scanout(scanout);
    }

    fn disable_scanout(&mut self) {
        self.scanout = None;
        self.scanout_rect = Rect::default();
        self.display.set_scanout(Scanout::disabled());
    }

    fn create_2d(&mut self, cmd: &[u8]) -> Result<(u32, Vec<u8>), Error> {
        let resource_id = read_u32(cmd, HEADER_SIZE)?;
        let format_raw = read_u32(cmd, HEADER_SIZE + 4)?;
        let width = read_u32(cmd, HEADER_SIZE + 8)?;
        let height = read_u32(cmd, HEADER_SIZE + 12)?;
        if resource_id == 0 {
            return Err(Error::InvalidParameter);
        }
        let format = PixelFormat::from_raw(format_raw).ok_or(Error::InvalidParameter)?;
        if self.resources.contains_key(&resource_id) {
            return Err(Error::InvalidResource);
        }
        if width == 0
            || height == 0
            || width > self.limits.max_width
            || height > self.limits.max_height
        {
            return Err(Error::InvalidParameter);
        }
        let bpp = format.bytes_per_pixel() as u64;
        let bytes = u64::from(width)
            .checked_mul(u64::from(height))
            .and_then(|pixels| pixels.checked_mul(bpp))
            .ok_or(Error::InvalidParameter)?;
        if bytes > self.limits.max_resource_bytes as u64 {
            return Err(Error::OutOfResources);
        }
        let new_total = self
            .allocated_bytes
            .checked_add(bytes)
            .ok_or(Error::OutOfResources)?;
        if new_total > self.limits.max_total_bytes as u64 {
            return Err(Error::OutOfResources);
        }
        if self.resources.len() >= self.limits.max_resources {
            return Err(Error::OutOfResources);
        }
        let length = usize::try_from(bytes).map_err(|_| Error::OutOfResources)?;
        let mut data = Vec::new();
        data.try_reserve_exact(length)
            .map_err(|_| Error::OutOfResources)?;
        data.resize(length, 0);
        self.resources.insert(
            resource_id,
            Resource {
                format,
                width,
                height,
                data,
                backing: Vec::new(),
                backing_len: 0,
            },
        );
        self.allocated_bytes = new_total;
        Ok((responses::OK_NODATA, Vec::new()))
    }

    fn unref(&mut self, cmd: &[u8]) -> Result<(u32, Vec<u8>), Error> {
        let resource_id = read_u32(cmd, HEADER_SIZE)?;
        let resource = self
            .resources
            .remove(&resource_id)
            .ok_or(Error::InvalidResource)?;
        self.allocated_bytes = self.allocated_bytes.saturating_sub(resource.byte_len());
        if self.scanout == Some(resource_id) {
            self.disable_scanout();
        }
        Ok((responses::OK_NODATA, Vec::new()))
    }

    fn set_scanout(&mut self, cmd: &[u8]) -> Result<(u32, Vec<u8>), Error> {
        // virtio_gpu_set_scanout: hdr, rect, scanout_id, resource_id.
        let rect = read_rect(cmd, HEADER_SIZE)?;
        let scanout_id = read_u32(cmd, HEADER_SIZE + 16)?;
        let resource_id = read_u32(cmd, HEADER_SIZE + 20)?;
        if scanout_id != 0 {
            return Err(Error::InvalidScanout);
        }
        if resource_id == 0 {
            self.disable_scanout();
            return Ok((responses::OK_NODATA, Vec::new()));
        }
        let resource = self
            .resources
            .get(&resource_id)
            .ok_or(Error::InvalidResource)?;
        let width = if rect.width > 0 {
            rect.width
        } else {
            resource.width
        };
        let height = if rect.height > 0 {
            rect.height
        } else {
            resource.height
        };
        let scanout_rect = Rect {
            x: rect.x,
            y: rect.y,
            width,
            height,
        };
        let end_x = scanout_rect
            .x
            .checked_add(scanout_rect.width)
            .ok_or(Error::InvalidParameter)?;
        let end_y = scanout_rect
            .y
            .checked_add(scanout_rect.height)
            .ok_or(Error::InvalidParameter)?;
        if scanout_rect.width == 0
            || scanout_rect.height == 0
            || end_x > resource.width
            || end_y > resource.height
        {
            return Err(Error::InvalidParameter);
        }
        self.scanout = Some(resource_id);
        self.scanout_rect = scanout_rect;
        self.display.set_scanout(Scanout {
            resource_id,
            rect: scanout_rect,
            enabled: true,
        });
        Ok((responses::OK_NODATA, Vec::new()))
    }

    fn attach_backing(&mut self, cmd: &[u8]) -> Result<(u32, Vec<u8>), Error> {
        let resource_id = read_u32(cmd, HEADER_SIZE)?;
        let entries = read_u32(cmd, HEADER_SIZE + 4)? as usize;
        let resource = self
            .resources
            .get_mut(&resource_id)
            .ok_or(Error::InvalidResource)?;
        let needed = entries.checked_mul(16).ok_or(Error::InvalidParameter)?;
        let end = HEADER_SIZE
            .checked_add(8)
            .and_then(|offset| offset.checked_add(needed))
            .ok_or(Error::InvalidParameter)?;
        if cmd.len() < end {
            return Err(Error::Truncated);
        }
        let mut total = 0u64;
        let mut backing = Vec::new();
        backing
            .try_reserve_exact(entries)
            .map_err(|_| Error::OutOfResources)?;
        for index in 0..entries {
            let base = HEADER_SIZE + 8 + index * 16;
            let gpa = read_u64(cmd, base)?;
            let length = read_u32(cmd, base + 8)?;
            total = total
                .checked_add(u64::from(length))
                .ok_or(Error::InvalidParameter)?;
            if total > self.limits.max_resource_bytes as u64 {
                return Err(Error::OutOfResources);
            }
            backing.push(Backing { gpa, length });
        }
        if total < resource.data.len() as u64 {
            return Err(Error::InvalidParameter);
        }
        resource.backing = backing;
        resource.backing_len = total;
        Ok((responses::OK_NODATA, Vec::new()))
    }

    fn detach_backing(&mut self, cmd: &[u8]) -> Result<(u32, Vec<u8>), Error> {
        let resource_id = read_u32(cmd, HEADER_SIZE)?;
        let resource = self
            .resources
            .get_mut(&resource_id)
            .ok_or(Error::InvalidResource)?;
        resource.backing.clear();
        resource.backing_len = 0;
        Ok((responses::OK_NODATA, Vec::new()))
    }

    fn transfer(&mut self, cmd: &[u8], memory: &dyn GuestMemory) -> Result<(u32, Vec<u8>), Error> {
        let started = Instant::now();
        let result = self.transfer_inner(cmd, memory);
        if result.is_ok() {
            let bytes = read_rect(cmd, HEADER_SIZE)
                .map(|rect| {
                    u64::from(rect.width)
                        .saturating_mul(u64::from(rect.height))
                        .saturating_mul(4)
                })
                .unwrap_or(0);
            let nanos = u64::try_from(started.elapsed().as_nanos()).unwrap_or(u64::MAX);
            self.stats.record_transfer(bytes, nanos);
        }
        result
    }

    fn transfer_inner(
        &mut self,
        cmd: &[u8],
        memory: &dyn GuestMemory,
    ) -> Result<(u32, Vec<u8>), Error> {
        // virtio_gpu_transfer_to_host_2d: hdr, rect, offset, resource_id, padding.
        let rect = read_rect(cmd, HEADER_SIZE)?;
        let offset = read_u64(cmd, HEADER_SIZE + 16)?;
        let resource_id = read_u32(cmd, HEADER_SIZE + 24)?;
        let _padding = read_u32(cmd, HEADER_SIZE + 28)?;
        let resource = self
            .resources
            .get_mut(&resource_id)
            .ok_or(Error::InvalidResource)?;
        validate_rect(rect, resource.width, resource.height)?;
        if rect.width == 0 || rect.height == 0 {
            return Ok((responses::OK_NODATA, Vec::new()));
        }
        if resource.backing.is_empty() {
            return Err(Error::InvalidParameter);
        }
        let bpp = resource.format.bytes_per_pixel() as u64;
        let stride = u64::from(resource.width)
            .checked_mul(bpp)
            .ok_or(Error::InvalidParameter)?;
        let row_bytes_u64 = u64::from(rect.width)
            .checked_mul(bpp)
            .ok_or(Error::InvalidParameter)?;
        // Per Virtio-GPU 1.x and QEMU/Linux virtgpu: `offset` addresses the
        // first pixel of `rect` inside the backing store, and subsequent rows
        // advance by the *resource* row stride (not `rect.width * bpp`).
        let last_row_offset = u64::from(rect.height - 1)
            .checked_mul(stride)
            .ok_or(Error::InvalidParameter)?;
        let last_byte_end = offset
            .checked_add(last_row_offset)
            .and_then(|pos| pos.checked_add(row_bytes_u64))
            .ok_or(Error::InvalidParameter)?;
        if last_byte_end > resource.backing_len {
            return Err(Error::InvalidParameter);
        }

        // Fast path: full-resource transfer directly into host resource storage.
        if offset == 0
            && rect.x == 0
            && rect.y == 0
            && rect.width == resource.width
            && rect.height == resource.height
        {
            read_linear(memory, &resource.backing, 0, &mut resource.data)?;
            return Ok((responses::OK_NODATA, Vec::new()));
        }

        let row_bytes = usize::try_from(row_bytes_u64).map_err(|_| Error::OutOfResources)?;
        let stride_usize = usize::try_from(stride).map_err(|_| Error::OutOfResources)?;
        let bpp_usize = resource.format.bytes_per_pixel();
        if self.transfer_scratch.len() < row_bytes {
            self.transfer_scratch
                .try_reserve_exact(row_bytes - self.transfer_scratch.len())
                .map_err(|_| Error::OutOfResources)?;
        }
        self.transfer_scratch.resize(row_bytes, 0);

        for row in 0..rect.height {
            let source = offset
                .checked_add(
                    u64::from(row)
                        .checked_mul(stride)
                        .ok_or(Error::InvalidParameter)?,
                )
                .ok_or(Error::InvalidParameter)?;
            let target = (rect.y as usize)
                .checked_add(row as usize)
                .and_then(|y| y.checked_mul(stride_usize))
                .and_then(|base| {
                    (rect.x as usize)
                        .checked_mul(bpp_usize)
                        .and_then(|x| base.checked_add(x))
                })
                .ok_or(Error::InvalidParameter)?;
            let target_end = target
                .checked_add(row_bytes)
                .ok_or(Error::InvalidParameter)?;
            let line = &mut self.transfer_scratch[..row_bytes];
            read_linear(memory, &resource.backing, source, line)?;
            let destination = resource
                .data
                .get_mut(target..target_end)
                .ok_or(Error::InvalidParameter)?;
            destination.copy_from_slice(line);
        }
        if self.transfer_scratch.capacity() > MAX_RETAINED_TRANSFER_BYTES {
            self.transfer_scratch.clear();
            self.transfer_scratch.shrink_to(MAX_RETAINED_TRANSFER_BYTES);
        }
        Ok((responses::OK_NODATA, Vec::new()))
    }

    fn flush(&mut self, cmd: &[u8]) -> Result<(u32, Vec<u8>), Error> {
        // virtio_gpu_resource_flush: hdr, rect, resource_id, padding.
        let rect = read_rect(cmd, HEADER_SIZE)?;
        let resource_id = read_u32(cmd, HEADER_SIZE + 16)?;
        let _padding = read_u32(cmd, HEADER_SIZE + 20)?;
        let resource = self
            .resources
            .get(&resource_id)
            .ok_or(Error::InvalidResource)?;
        validate_rect(rect, resource.width, resource.height)?;
        if rect.width == 0 || rect.height == 0 {
            return Ok((responses::OK_NODATA, Vec::new()));
        }
        // Only a resource actively bound to scanout 0 may update the visible
        // host display. Offscreen resource flushes complete as no-ops.
        if self.scanout != Some(resource_id) {
            return Ok((responses::OK_NODATA, Vec::new()));
        }
        let Some(visible) = intersect_rect(rect, self.scanout_rect) else {
            return Ok((responses::OK_NODATA, Vec::new()));
        };
        let display_rect = Rect {
            x: visible.x - self.scanout_rect.x,
            y: visible.y - self.scanout_rect.y,
            width: visible.width,
            height: visible.height,
        };
        let flush_started = Instant::now();
        let format = resource.format;
        let stride = resource.stride();
        let bpp = format.bytes_per_pixel();
        let pixel_count = usize::try_from(
            u64::from(visible.width)
                .checked_mul(u64::from(visible.height))
                .ok_or(Error::InvalidParameter)?,
        )
        .map_err(|_| Error::OutOfResources)?;
        self.flush_scratch.clear();
        if self.flush_scratch.capacity() < pixel_count {
            self.flush_scratch
                .try_reserve_exact(pixel_count - self.flush_scratch.capacity())
                .map_err(|_| Error::OutOfResources)?;
        }
        let flush_format = if self.dumb_buffer_rgba_quirk && format == PixelFormat::B8G8R8X8Unorm {
            PixelFormat::R8G8B8X8Unorm
        } else {
            format
        };
        let row_bytes = visible.width as usize * bpp;
        let x_off = visible.x as usize * bpp;
        // Pre-size once and hoist format dispatch outside the pixel loop so
        // LLVM can vectorize each scanline without per-pixel push() checks or
        // branch dispatch (1.15M iterations per 720x1600 frame).
        self.flush_scratch.resize(pixel_count, 0);
        let dst_all = &mut self.flush_scratch[..pixel_count];
        let w = visible.width as usize;
        macro_rules! convert_rows {
            ($conv:expr) => {{
                for (row, dst_row) in (0..visible.height).zip(dst_all.chunks_exact_mut(w)) {
                    let start = (visible.y + row) as usize * stride + x_off;
                    let line = resource
                        .data
                        .get(start..start + row_bytes)
                        .ok_or(Error::InvalidParameter)?;
                    let conv = $conv;
                    for (dst, pixel) in dst_row.iter_mut().zip(line.as_chunks::<4>().0) {
                        *dst = conv(*pixel);
                    }
                }
            }};
        }
        match flush_format {
            PixelFormat::B8G8R8A8Unorm => convert_rows!(u32::from_le_bytes),
            PixelFormat::B8G8R8X8Unorm => {
                convert_rows!(|p: [u8; 4]| u32::from_le_bytes([p[0], p[1], p[2], 0xFF]))
            }
            PixelFormat::A8R8G8B8Unorm => {
                convert_rows!(|p: [u8; 4]| u32::from_le_bytes([p[3], p[2], p[1], p[0]]))
            }
            PixelFormat::X8R8G8B8Unorm => {
                convert_rows!(|p: [u8; 4]| u32::from_le_bytes([p[3], p[2], p[1], 0xFF]))
            }
            PixelFormat::R8G8B8A8Unorm => {
                convert_rows!(|p: [u8; 4]| u32::from_le_bytes([p[2], p[1], p[0], p[3]]))
            }
            PixelFormat::X8B8G8R8Unorm => {
                convert_rows!(|p: [u8; 4]| u32::from_le_bytes([p[1], p[2], p[3], 0xFF]))
            }
            PixelFormat::A8B8G8R8Unorm => {
                convert_rows!(|p: [u8; 4]| u32::from_le_bytes([p[1], p[2], p[3], p[0]]))
            }
            PixelFormat::R8G8B8X8Unorm => {
                convert_rows!(|p: [u8; 4]| u32::from_le_bytes([p[2], p[1], p[0], 0xFF]))
            }
        }
        let present_started = Instant::now();
        self.display.flush(display_rect, &self.flush_scratch);
        let present_nanos = u64::try_from(present_started.elapsed().as_nanos()).unwrap_or(u64::MAX);
        let flush_nanos = u64::try_from(flush_started.elapsed().as_nanos()).unwrap_or(u64::MAX);
        self.stats
            .record_flush(pixel_count as u64, flush_nanos, present_nanos);
        if self.flush_scratch.capacity() > MAX_RETAINED_FLUSH_PIXELS {
            self.flush_scratch.clear();
            self.flush_scratch.shrink_to(MAX_RETAINED_FLUSH_PIXELS);
        }
        Ok((responses::OK_NODATA, Vec::new()))
    }

    /// Number of control commands processed.
    pub fn commands(&self) -> u64 {
        self.stats.snapshot().commands
    }

    /// Number of live resources.
    pub fn resource_count(&self) -> usize {
        self.resources.len()
    }

    /// Aggregate bytes currently allocated to live resources.
    pub fn allocated_bytes(&self) -> u64 {
        self.allocated_bytes
    }

    /// Last control command type processed.
    pub fn last_command(&self) -> Option<u32> {
        self.last_command
    }

    /// Last response type produced.
    pub fn last_response(&self) -> Option<u32> {
        self.last_response
    }

    /// Byte length of the last response.
    pub fn last_response_len(&self) -> usize {
        self.last_response_len
    }

    /// Scanout 0 `(width, height, enabled)` reported by the last
    /// `GET_DISPLAY_INFO`.
    pub fn last_display_info(&self) -> Option<(u32, u32, bool)> {
        self.last_display_info
    }

    /// Pixel format of a resource, for diagnostics.
    pub fn resource_format(&self, resource_id: u32) -> Option<u32> {
        self.resources
            .get(&resource_id)
            .map(|resource| resource.format.raw())
    }
}

/// Validates that `rect` fits inside `width x height` with checked arithmetic.
fn validate_rect(rect: Rect, width: u32, height: u32) -> Result<(), Error> {
    let end_x = rect
        .x
        .checked_add(rect.width)
        .ok_or(Error::InvalidParameter)?;
    let end_y = rect
        .y
        .checked_add(rect.height)
        .ok_or(Error::InvalidParameter)?;
    if end_x > width || end_y > height {
        return Err(Error::InvalidParameter);
    }
    Ok(())
}

/// Computes the non-empty intersection of two rectangles.
fn intersect_rect(a: Rect, b: Rect) -> Option<Rect> {
    let x0 = a.x.max(b.x);
    let y0 = a.y.max(b.y);
    let x1 = a.x.saturating_add(a.width).min(b.x.saturating_add(b.width));
    let y1 =
        a.y.saturating_add(a.height)
            .min(b.y.saturating_add(b.height));
    if x0 >= x1 || y0 >= y1 {
        return None;
    }
    Some(Rect {
        x: x0,
        y: y0,
        width: x1 - x0,
        height: y1 - y0,
    })
}

fn read_linear(
    memory: &dyn GuestMemory,
    backing: &[Backing],
    offset: u64,
    buffer: &mut [u8],
) -> Result<(), Error> {
    let mut done = 0usize;
    let mut position = offset;
    for window in backing {
        if done == buffer.len() {
            break;
        }
        let length = u64::from(window.length);
        if position >= length {
            position -= length;
            continue;
        }
        let available = length - position;
        let count = available.min((buffer.len() - done) as u64) as usize;
        let address = window.gpa.checked_add(position).ok_or(Error::Memory)?;
        memory.read(address, &mut buffer[done..done + count])?;
        done += count;
        position = 0;
    }
    if done == buffer.len() {
        Ok(())
    } else {
        Err(Error::Memory)
    }
}

pub(crate) fn response(request: &[u8], response_type: u32, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(HEADER_SIZE + payload.len());
    out.extend_from_slice(&response_type.to_le_bytes());
    out.extend_from_slice(request.get(4..8).unwrap_or(&[0, 0, 0, 0]));
    out.extend_from_slice(request.get(8..16).unwrap_or(&[0; 8]));
    out.extend_from_slice(request.get(16..20).unwrap_or(&[0; 4]));
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(payload);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::{DisplayPanel, TestDisplay};

    fn header(command: u32) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&command.to_le_bytes());
        out.extend_from_slice(&1u32.to_le_bytes()); // flags
        out.extend_from_slice(&7u64.to_le_bytes()); // fence id
        out.extend_from_slice(&0u32.to_le_bytes()); // ctx id
        out.extend_from_slice(&0u32.to_le_bytes()); // ring idx + padding
        out
    }

    fn response_type(response: &[u8]) -> u32 {
        u32::from_le_bytes([response[0], response[1], response[2], response[3]])
    }

    fn display_word(response: &[u8], display: usize, field: usize) -> u32 {
        let offset = HEADER_SIZE + display * DISPLAY_ONE_SIZE + field * 4;
        u32::from_le_bytes([
            response[offset],
            response[offset + 1],
            response[offset + 2],
            response[offset + 3],
        ])
    }

    fn device() -> Gpu2d {
        Gpu2d::new(Box::new(TestDisplay::new()), Limits::default())
    }

    fn create_with_format(
        device: &mut Gpu2d,
        id: u32,
        format: u32,
        width: u32,
        height: u32,
    ) -> Vec<u8> {
        let mut cmd = header(commands::RESOURCE_CREATE_2D);
        cmd.extend_from_slice(&id.to_le_bytes());
        cmd.extend_from_slice(&format.to_le_bytes());
        cmd.extend_from_slice(&width.to_le_bytes());
        cmd.extend_from_slice(&height.to_le_bytes());
        device.process(&cmd, &SliceMemory::new(&[]))
    }

    fn create(device: &mut Gpu2d, id: u32, width: u32, height: u32) -> Vec<u8> {
        create_with_format(device, id, PixelFormat::B8G8R8A8Unorm.raw(), width, height)
    }

    fn attach_sg(device: &mut Gpu2d, id: u32, windows: &[(u64, u32)]) -> Vec<u8> {
        let mut cmd = header(commands::RESOURCE_ATTACH_BACKING);
        cmd.extend_from_slice(&id.to_le_bytes());
        cmd.extend_from_slice(&(windows.len() as u32).to_le_bytes());
        for &(gpa, length) in windows {
            cmd.extend_from_slice(&gpa.to_le_bytes());
            cmd.extend_from_slice(&length.to_le_bytes());
            cmd.extend_from_slice(&0u32.to_le_bytes());
        }
        device.process(&cmd, &SliceMemory::new(&[]))
    }

    fn attach(device: &mut Gpu2d, id: u32, gpa: u64, length: u32) {
        let response = attach_sg(device, id, &[(gpa, length)]);
        assert_eq!(response_type(&response), responses::OK_NODATA);
    }

    fn set_scanout(device: &mut Gpu2d, scanout: u32, resource: u32, rect: Rect) -> Vec<u8> {
        let mut cmd = header(commands::SET_SCANOUT);
        for value in [rect.x, rect.y, rect.width, rect.height] {
            cmd.extend_from_slice(&value.to_le_bytes());
        }
        cmd.extend_from_slice(&scanout.to_le_bytes());
        cmd.extend_from_slice(&resource.to_le_bytes());
        device.process(&cmd, &SliceMemory::new(&[]))
    }

    fn transfer_at(
        device: &mut Gpu2d,
        memory: &dyn GuestMemory,
        id: u32,
        rect: Rect,
        offset: u64,
    ) -> Vec<u8> {
        let mut cmd = header(commands::TRANSFER_TO_HOST_2D);
        for value in [rect.x, rect.y, rect.width, rect.height] {
            cmd.extend_from_slice(&value.to_le_bytes());
        }
        cmd.extend_from_slice(&offset.to_le_bytes());
        cmd.extend_from_slice(&id.to_le_bytes());
        cmd.extend_from_slice(&0u32.to_le_bytes()); // padding
        device.process(&cmd, memory)
    }

    fn transfer(device: &mut Gpu2d, memory: &dyn GuestMemory, id: u32, rect: Rect) {
        let response = transfer_at(device, memory, id, rect, 0);
        assert_eq!(response_type(&response), responses::OK_NODATA);
    }

    fn flush(device: &mut Gpu2d, id: u32, rect: Rect) -> Vec<u8> {
        let mut cmd = header(commands::RESOURCE_FLUSH);
        for value in [rect.x, rect.y, rect.width, rect.height] {
            cmd.extend_from_slice(&value.to_le_bytes());
        }
        cmd.extend_from_slice(&id.to_le_bytes());
        cmd.extend_from_slice(&0u32.to_le_bytes());
        device.process(&cmd, &SliceMemory::new(&[]))
    }

    fn unref(device: &mut Gpu2d, id: u32) -> Vec<u8> {
        let mut cmd = header(commands::RESOURCE_UNREF);
        cmd.extend_from_slice(&id.to_le_bytes());
        cmd.extend_from_slice(&0u32.to_le_bytes());
        device.process(&cmd, &SliceMemory::new(&[]))
    }

    #[test]
    fn display_info_reports_connected_panel_before_scanout() {
        // Corrected expectation: the old test asserted a disabled scanout
        // because GET_DISPLAY_INFO derived state from an existing scanout
        // resource. A connected virtual panel exists independently of guest
        // resources, so scanout 0 must report the configured panel size and
        // enabled state before any RESOURCE_CREATE_2D or SET_SCANOUT.
        let mut device = device();
        let response = device.process(&header(commands::GET_DISPLAY_INFO), &SliceMemory::new(&[]));
        assert_eq!(response_type(&response), responses::OK_DISPLAY_INFO);
        // 24-byte header + 16 virtio_gpu_display_one entries of 24 bytes.
        assert_eq!(
            response.len(),
            HEADER_SIZE + MAX_SCANOUTS * DISPLAY_ONE_SIZE
        );
        assert_eq!(response.len(), 408);
        assert_eq!(display_word(&response, 0, 0), 0); // x
        assert_eq!(display_word(&response, 0, 1), 0); // y
        assert_eq!(display_word(&response, 0, 2), 1024); // width
        assert_eq!(display_word(&response, 0, 3), 768); // height
        assert_eq!(display_word(&response, 0, 4), 1); // enabled
        assert_eq!(display_word(&response, 0, 5), 0); // flags
        assert_eq!(display_word(&response, 1, 4), 0); // scanout 1 disabled
        assert_eq!(device.last_display_info(), Some((1024, 768, true)));
    }

    #[test]
    fn portrait_panel_is_reported_independently_of_resources() {
        let mut device = Gpu2d::new(
            Box::new(TestDisplay::with_size(720, 1280)),
            Limits::default(),
        );
        let response = device.process(&header(commands::GET_DISPLAY_INFO), &SliceMemory::new(&[]));
        assert_eq!(response_type(&response), responses::OK_DISPLAY_INFO);
        assert_eq!(display_word(&response, 0, 2), 720);
        assert_eq!(display_word(&response, 0, 3), 1280);
        assert_eq!(display_word(&response, 0, 4), 1);
    }

    #[test]
    fn disconnected_panel_is_reported_disabled() {
        let mut device = Gpu2d::new(
            Box::new(TestDisplay::with_panel(DisplayPanel::disconnected(
                1024, 768,
            ))),
            Limits::default(),
        );
        let response = device.process(&header(commands::GET_DISPLAY_INFO), &SliceMemory::new(&[]));
        assert_eq!(response_type(&response), responses::OK_DISPLAY_INFO);
        assert_eq!(display_word(&response, 0, 2), 0);
        assert_eq!(display_word(&response, 0, 3), 0);
        assert_eq!(display_word(&response, 0, 4), 0);
        assert_eq!(device.last_display_info(), Some((0, 0, false)));
    }

    #[test]
    fn transfer_and_flush_publish_pixels() {
        let mut device = device();
        create(&mut device, 1, 4, 2);
        // Guest backing: 8 pixels, BGRA, row-major.
        let mut guest = Vec::new();
        for pixel in 0..8u32 {
            guest.extend_from_slice(&(0x10 + pixel).to_le_bytes());
        }
        attach(&mut device, 1, 0, guest.len() as u32);
        let memory = SliceMemory::new(&guest);
        transfer(
            &mut device,
            &memory,
            1,
            Rect {
                x: 0,
                y: 0,
                width: 4,
                height: 2,
            },
        );

        let response = set_scanout(
            &mut device,
            0,
            1,
            Rect {
                x: 0,
                y: 0,
                width: 4,
                height: 2,
            },
        );
        assert_eq!(response_type(&response), responses::OK_NODATA);
        assert_eq!(
            device.display().scanout(),
            Scanout {
                resource_id: 1,
                rect: Rect {
                    x: 0,
                    y: 0,
                    width: 4,
                    height: 2
                },
                enabled: true,
            }
        );

        let mut cmd = header(commands::RESOURCE_FLUSH);
        for value in [0u32, 0, 4, 2] {
            cmd.extend_from_slice(&value.to_le_bytes());
        }
        cmd.extend_from_slice(&1u32.to_le_bytes());
        cmd.extend_from_slice(&0u32.to_le_bytes());
        let response = device.process(&cmd, &memory);
        assert_eq!(response_type(&response), responses::OK_NODATA);
        // The display is 1024 pixels wide, so the second row starts at 1024.
        let framebuffer = device.display().framebuffer();
        assert_eq!(&framebuffer[..4], &[0x10, 0x11, 0x12, 0x13]);
        assert_eq!(&framebuffer[1024..1028], &[0x14, 0x15, 0x16, 0x17]);
    }

    #[test]
    fn set_scanout_defaults_and_validates_rectangle() {
        let mut device = device();
        create(&mut device, 1, 4, 2);
        // A zero-sized rectangle selects the full resource.
        let response = set_scanout(&mut device, 0, 1, Rect::default());
        assert_eq!(response_type(&response), responses::OK_NODATA);
        assert_eq!(
            device.display().scanout().rect,
            Rect {
                x: 0,
                y: 0,
                width: 4,
                height: 2
            }
        );
        // A rectangle outside the resource is rejected.
        let response = set_scanout(
            &mut device,
            0,
            1,
            Rect {
                x: 3,
                y: 0,
                width: 2,
                height: 2,
            },
        );
        assert_eq!(response_type(&response), responses::ERR_INVALID_PARAMETER);
        // An invalid scanout id is rejected.
        let response = set_scanout(&mut device, 1, 1, Rect::default());
        assert_eq!(response_type(&response), responses::ERR_INVALID_SCANOUT_ID);
        // Resource 0 disables the scanout.
        let response = set_scanout(&mut device, 0, 0, Rect::default());
        assert_eq!(response_type(&response), responses::OK_NODATA);
        assert_eq!(device.display().scanout(), Scanout::disabled());
    }

    #[test]
    fn unref_clears_scanout_and_releases_accounting() {
        let mut device = device();
        create(&mut device, 1, 4, 2);
        assert_eq!(device.allocated_bytes(), 32);
        set_scanout(&mut device, 0, 1, Rect::default());
        assert!(device.display().scanout().enabled);
        let mut cmd = header(commands::RESOURCE_UNREF);
        cmd.extend_from_slice(&1u32.to_le_bytes());
        cmd.extend_from_slice(&0u32.to_le_bytes());
        let response = device.process(&cmd, &SliceMemory::new(&[]));
        assert_eq!(response_type(&response), responses::OK_NODATA);
        assert_eq!(device.allocated_bytes(), 0);
        assert_eq!(device.resource_count(), 0);
        assert_eq!(device.display().scanout(), Scanout::disabled());
    }

    #[test]
    fn duplicate_resource_id_is_rejected() {
        let mut device = device();
        assert_eq!(
            response_type(&create(&mut device, 1, 4, 2)),
            responses::OK_NODATA
        );
        assert_eq!(
            response_type(&create(&mut device, 1, 4, 2)),
            responses::ERR_INVALID_RESOURCE_ID
        );
        assert_eq!(device.allocated_bytes(), 32);
        assert_eq!(device.resource_count(), 1);
    }

    #[test]
    fn unknown_resource_is_reported() {
        let mut device = device();
        let mut cmd = header(commands::RESOURCE_UNREF);
        cmd.extend_from_slice(&99u32.to_le_bytes());
        cmd.extend_from_slice(&0u32.to_le_bytes());
        let response = device.process(&cmd, &SliceMemory::new(&[]));
        assert_eq!(response_type(&response), responses::ERR_INVALID_RESOURCE_ID);
    }

    #[test]
    fn oversized_resource_is_rejected() {
        let mut device = Gpu2d::new(
            Box::new(TestDisplay::new()),
            Limits {
                max_resource_bytes: 64,
                ..Limits::default()
            },
        );
        let response = create(&mut device, 1, 8, 8);
        assert_eq!(response_type(&response), responses::ERR_OUT_OF_MEMORY);
        assert_eq!(device.allocated_bytes(), 0);
    }

    #[test]
    fn aggregate_budget_is_enforced_and_released() {
        let mut device = Gpu2d::new(
            Box::new(TestDisplay::new()),
            Limits {
                max_resource_bytes: 64,
                max_total_bytes: 64,
                ..Limits::default()
            },
        );
        // 4x4 x 4 bytes = 64 bytes: fits the per-resource and total budget.
        assert_eq!(
            response_type(&create(&mut device, 1, 4, 4)),
            responses::OK_NODATA
        );
        assert_eq!(device.allocated_bytes(), 64);
        // A second resource exceeds the aggregate budget.
        assert_eq!(
            response_type(&create(&mut device, 2, 4, 4)),
            responses::ERR_OUT_OF_MEMORY
        );
        // The failed allocation did not change the accounting.
        assert_eq!(device.allocated_bytes(), 64);
        assert_eq!(device.resource_count(), 1);
        // Destroying the first resource releases its bytes.
        let mut cmd = header(commands::RESOURCE_UNREF);
        cmd.extend_from_slice(&1u32.to_le_bytes());
        cmd.extend_from_slice(&0u32.to_le_bytes());
        let response = device.process(&cmd, &SliceMemory::new(&[]));
        assert_eq!(response_type(&response), responses::OK_NODATA);
        assert_eq!(device.allocated_bytes(), 0);
        assert_eq!(
            response_type(&create(&mut device, 2, 4, 4)),
            responses::OK_NODATA
        );
        assert_eq!(device.allocated_bytes(), 64);
    }

    #[test]
    fn resource_count_limit_is_enforced() {
        let mut device = Gpu2d::new(
            Box::new(TestDisplay::new()),
            Limits {
                max_resources: 2,
                ..Limits::default()
            },
        );
        assert_eq!(
            response_type(&create(&mut device, 1, 2, 2)),
            responses::OK_NODATA
        );
        assert_eq!(
            response_type(&create(&mut device, 2, 2, 2)),
            responses::OK_NODATA
        );
        assert_eq!(
            response_type(&create(&mut device, 3, 2, 2)),
            responses::ERR_OUT_OF_MEMORY
        );
        assert_eq!(device.resource_count(), 2);
        assert_eq!(device.allocated_bytes(), 32);
    }

    #[test]
    fn reset_clears_resources_and_accounting() {
        let mut device = device();
        create(&mut device, 1, 4, 2);
        set_scanout(&mut device, 0, 1, Rect::default());
        device.reset();
        assert_eq!(device.resource_count(), 0);
        assert_eq!(device.allocated_bytes(), 0);
        assert_eq!(device.display().scanout(), Scanout::disabled());
        assert_eq!(device.commands(), 0);
        // The panel is still reported after a reset.
        let response = device.process(&header(commands::GET_DISPLAY_INFO), &SliceMemory::new(&[]));
        assert_eq!(display_word(&response, 0, 4), 1);
    }

    #[test]
    fn truncated_commands_are_rejected_without_panicking() {
        let mut device = device();
        let cmd = header(commands::RESOURCE_CREATE_2D);
        let response = device.process(&cmd, &SliceMemory::new(&[]));
        assert_eq!(response_type(&response), responses::ERR_INVALID_PARAMETER);
        assert!(device
            .process(&cmd[..10], &SliceMemory::new(&[]))
            .is_empty());
    }

    #[test]
    fn backing_outside_guest_memory_fails() {
        let mut device = device();
        create(&mut device, 1, 2, 2);
        attach(&mut device, 1, 0, 16);
        let memory = SliceMemory::new(&[0u8; 8]); // too small for the window
        let mut cmd = header(commands::TRANSFER_TO_HOST_2D);
        for value in [0u32, 0, 2, 2] {
            cmd.extend_from_slice(&value.to_le_bytes());
        }
        cmd.extend_from_slice(&0u64.to_le_bytes());
        cmd.extend_from_slice(&1u32.to_le_bytes());
        cmd.extend_from_slice(&0u32.to_le_bytes());
        let response = device.process(&cmd, &memory);
        assert_eq!(response_type(&response), responses::ERR_UNSPEC);
    }

    #[test]
    fn three_d_commands_are_unsupported() {
        let mut device = device();
        let response = device.process(&header(0x0200), &SliceMemory::new(&[]));
        assert_eq!(response_type(&response), responses::ERR_INVALID_PARAMETER);
    }

    #[test]
    fn telemetry_counts_transfers_flushes_and_resets() {
        let (mut device, handle) = Gpu2d::new_with_stats(
            Box::new(TestDisplay::new()),
            Limits::default(),
            GpuBackendKind::Software2d,
        );
        assert_eq!(device.backend(), GpuBackendKind::Software2d);
        let caps = device.capabilities();
        assert!(!caps.guest_gles_acceleration);
        assert!(!caps.virgl_advertised);
        let initial = handle.snapshot();
        assert_eq!(initial, GpuStats::default());

        create(&mut device, 1, 4, 2);
        let guest: Vec<u8> = (0..8u32)
            .flat_map(|pixel| (0x40 + pixel).to_le_bytes())
            .collect();
        attach(&mut device, 1, 0, guest.len() as u32);
        let memory = SliceMemory::new(&guest);
        transfer(
            &mut device,
            &memory,
            1,
            Rect {
                x: 0,
                y: 0,
                width: 4,
                height: 2,
            },
        );
        let before_scanout = handle.snapshot();
        assert_eq!(before_scanout.transfers, 1);
        assert_eq!(before_scanout.transfer_bytes, 32);
        assert_eq!(before_scanout.flushes, 0);

        // Offscreen flush is a no-op and must not count as presented.
        let offscreen = flush(
            &mut device,
            1,
            Rect {
                x: 0,
                y: 0,
                width: 4,
                height: 2,
            },
        );
        assert_eq!(response_type(&offscreen), responses::OK_NODATA);
        assert_eq!(handle.snapshot().flushes, 0);

        set_scanout(&mut device, 0, 1, Rect::default());
        let visible = flush(
            &mut device,
            1,
            Rect {
                x: 0,
                y: 0,
                width: 4,
                height: 2,
            },
        );
        assert_eq!(response_type(&visible), responses::OK_NODATA);
        let stats = handle.snapshot();
        assert_eq!(stats, device.stats());
        assert_eq!(stats.flushes, 1);
        assert_eq!(stats.flush_pixels, 8);
        assert_eq!(stats.presents, 1);
        assert!(stats.flush_nanos >= stats.present_nanos);
        assert!(stats.commands >= 6);
        assert_eq!(device.commands(), stats.commands);

        device.reset();
        assert_eq!(handle.snapshot(), GpuStats::default());
        assert_eq!(device.commands(), 0);
    }

    #[test]
    fn response_echoes_fence_and_flags() {
        let mut device = device();
        let response = device.process(&header(commands::GET_DISPLAY_INFO), &SliceMemory::new(&[]));
        assert_eq!(&response[4..8], &1u32.to_le_bytes());
        assert_eq!(&response[8..16], &7u64.to_le_bytes());
    }

    #[test]
    fn partial_transfer_flush_and_scanout_rect() {
        let mut device = device();
        let width = 8u32;
        let height = 4u32;
        create(&mut device, 1, width, height);
        // Full 8x4 backing where each pixel encodes 0x1000 | (y << 4) | x.
        // Per the Virtio-GPU 1.x spec (and QEMU/Linux virtgpu), a partial
        // TRANSFER_TO_HOST_2D advances by the *resource* row stride
        // (width * 4 = 32 bytes), not `rect.width * 4` (8 bytes).
        let mut guest = vec![0u8; (width * height * 4) as usize];
        for y in 0..height {
            for x in 0..width {
                let value = 0x1000u32 | (y << 4) | x;
                let idx = (y * width + x) as usize * 4;
                guest[idx..idx + 4].copy_from_slice(&value.to_le_bytes());
            }
        }
        attach(&mut device, 1, 0, guest.len() as u32);
        let memory = SliceMemory::new(&guest);
        // Transfer a 2x2 rect at (3, 1) with matching backing offset.
        let offset = u64::from(width * 4 + 3 * 4);
        let response = transfer_at(
            &mut device,
            &memory,
            1,
            Rect {
                x: 3,
                y: 1,
                width: 2,
                height: 2,
            },
            offset,
        );
        assert_eq!(response_type(&response), responses::OK_NODATA);

        // Bind a nonzero scanout rectangle (1, 1, 4, 2) onto display origin (0, 0).
        let response = set_scanout(
            &mut device,
            0,
            1,
            Rect {
                x: 1,
                y: 1,
                width: 4,
                height: 2,
            },
        );
        assert_eq!(response_type(&response), responses::OK_NODATA);

        // Flush the full resource: only the intersection with scanout_rect
        // is published, shifted by (-scanout_rect.x, -scanout_rect.y) = (-1, -1).
        let response = flush(
            &mut device,
            1,
            Rect {
                x: 0,
                y: 0,
                width,
                height,
            },
        );
        assert_eq!(response_type(&response), responses::OK_NODATA);
        let framebuffer = device.display().framebuffer();
        // Resource (3, 1) -> display (2, 0), (4, 1) -> (3, 0),
        // Resource (3, 2) -> display (2, 1), (4, 2) -> (3, 1).
        assert_eq!(framebuffer[2], 0x1013);
        assert_eq!(framebuffer[3], 0x1014);
        assert_eq!(framebuffer[1024 + 2], 0x1023);
        assert_eq!(framebuffer[1024 + 3], 0x1024);
        // Untransferred cells and cells outside scanout remain 0.
        assert_eq!(framebuffer[1], 0);
        assert_eq!(framebuffer[1024 + 1], 0);
        assert_eq!(framebuffer[1024 + 4], 0);
        assert_eq!(framebuffer[2048 + 2], 0);
        assert_eq!(
            device.display().scanout(),
            Scanout {
                resource_id: 1,
                rect: Rect {
                    x: 1,
                    y: 1,
                    width: 4,
                    height: 2,
                },
                enabled: true,
            }
        );
    }

    #[test]
    fn partial_transfer_uses_resource_stride_with_scatter_gather_and_bounds() {
        let mut device = device();
        let width = 6u32;
        let height = 4u32;
        create(&mut device, 1, width, height);
        // Guest RAM with a hole between two scatter-gather segments:
        // segment 0 = 40 bytes at GPA 0, segment 1 = 56 bytes at GPA 64.
        let mut guest = vec![0xEEu8; 128];
        for y in 0..height {
            for x in 0..width {
                let linear = (y * width + x) as usize * 4;
                let gpa = if linear < 40 {
                    linear
                } else {
                    64 + (linear - 40)
                };
                let value = 0xAA00_0000 | (y << 8) | x;
                guest[gpa..gpa + 4].copy_from_slice(&value.to_le_bytes());
            }
        }
        assert_eq!(
            response_type(&attach_sg(&mut device, 1, &[(0, 40), (64, 56)])),
            responses::OK_NODATA
        );
        let memory = SliceMemory::new(&guest);
        // Rect (2, 1, 2, 2) spans across the SG segment boundary (row 1 starts
        // at linear 32..40 in seg 0, row 2 starts at linear 56..64 in seg 1).
        let response = transfer_at(
            &mut device,
            &memory,
            1,
            Rect {
                x: 2,
                y: 1,
                width: 2,
                height: 2,
            },
            u64::from(width * 4 + 2 * 4),
        );
        assert_eq!(response_type(&response), responses::OK_NODATA);
        assert_eq!(
            response_type(&set_scanout(
                &mut device,
                0,
                1,
                Rect {
                    x: 0,
                    y: 0,
                    width,
                    height
                }
            )),
            responses::OK_NODATA
        );
        assert_eq!(
            response_type(&flush(
                &mut device,
                1,
                Rect {
                    x: 2,
                    y: 1,
                    width: 2,
                    height: 2
                }
            )),
            responses::OK_NODATA
        );
        let fb = device.display().framebuffer();
        assert_eq!(fb[1024 + 2], 0xAA00_0102);
        assert_eq!(fb[1024 + 3], 0xAA00_0103);
        assert_eq!(fb[2048 + 2], 0xAA00_0202);
        assert_eq!(fb[2048 + 3], 0xAA00_0203);

        // Out-of-bounds rect and overflowing offset are rejected.
        assert_eq!(
            response_type(&transfer_at(
                &mut device,
                &memory,
                1,
                Rect {
                    x: 5,
                    y: 0,
                    width: 2,
                    height: 1
                },
                0
            )),
            responses::ERR_INVALID_PARAMETER
        );
        assert_eq!(
            response_type(&transfer_at(
                &mut device,
                &memory,
                1,
                Rect {
                    x: 0,
                    y: 0,
                    width: 2,
                    height: 1
                },
                u64::MAX
            )),
            responses::ERR_INVALID_PARAMETER
        );
        // Backing offset past the attached backing length is rejected.
        assert_eq!(
            response_type(&transfer_at(
                &mut device,
                &memory,
                1,
                Rect {
                    x: 0,
                    y: 0,
                    width: 2,
                    height: 2
                },
                90
            )),
            responses::ERR_INVALID_PARAMETER
        );
    }

    #[test]
    fn pixel_formats_convert_channels_force_alpha_and_reject_unknown() {
        let mut device = device();
        // Unknown / unsupported formats (including 0 and non-standard IDs) fail.
        for bad in [0u32, 5, 999] {
            assert_eq!(
                response_type(&create_with_format(&mut device, 10, bad, 2, 1)),
                responses::ERR_INVALID_PARAMETER
            );
        }
        assert_eq!(device.resource_count(), 0);
        assert_eq!(device.allocated_bytes(), 0);

        // Test every supported format with distinct channel bytes [0x11, 0x22, 0x33, 0x44].
        let cases = [
            (PixelFormat::B8G8R8A8Unorm, 0x4433_2211u32), // B=11, G=22, R=33, A=44
            (PixelFormat::B8G8R8X8Unorm, 0xFF33_2211u32), // X forced to FF
            (PixelFormat::A8R8G8B8Unorm, 0x1122_3344u32), // A=11, R=22, G=33, B=44
            (PixelFormat::X8R8G8B8Unorm, 0xFF22_3344u32),
            (PixelFormat::R8G8B8A8Unorm, 0x4411_2233u32), // R=11, G=22, B=33, A=44
            (PixelFormat::X8B8G8R8Unorm, 0xFF44_3322u32), // X=11, B=22, G=33, R=44
            (PixelFormat::A8B8G8R8Unorm, 0x1144_3322u32), // A=11, B=22, G=33, R=44
            (PixelFormat::R8G8B8X8Unorm, 0xFF11_2233u32), // R=11, G=22, B=33, X forced FF
        ];
        let guest = [0x11u8, 0x22, 0x33, 0x44];
        let memory = SliceMemory::new(&guest);
        for (idx, (format, expected)) in cases.into_iter().enumerate() {
            let id = (idx + 1) as u32;
            assert_eq!(
                response_type(&create_with_format(&mut device, id, format.raw(), 1, 1)),
                responses::OK_NODATA
            );
            assert_eq!(device.resource_format(id), Some(format.raw()));
            attach(&mut device, id, 0, 4);
            transfer(
                &mut device,
                &memory,
                id,
                Rect {
                    x: 0,
                    y: 0,
                    width: 1,
                    height: 1,
                },
            );
            assert_eq!(
                response_type(&set_scanout(&mut device, 0, id, Rect::default())),
                responses::OK_NODATA
            );
            assert_eq!(
                response_type(&flush(
                    &mut device,
                    id,
                    Rect {
                        x: 0,
                        y: 0,
                        width: 1,
                        height: 1
                    }
                )),
                responses::OK_NODATA
            );
            assert_eq!(
                device.display().framebuffer()[0],
                expected,
                "format {format:?} converted wrongly"
            );
        }
    }

    #[test]
    fn dumb_buffer_rgba_quirk_only_affects_bgrx_when_enabled() {
        // Android Cuttlefish RGBA quadrants written into a B8G8R8X8_UNORM (2)
        // dumb buffer: red, green, blue, yellow.
        let guest: [u8; 16] = [
            255, 0, 0, 255, // red   [R, G, B, A]
            0, 255, 0, 255, // green [R, G, B, A]
            0, 0, 255, 255, // blue  [R, G, B, A]
            255, 255, 0, 255, // yellow[R, G, B, A]
        ];
        let memory = SliceMemory::new(&guest);

        // Default (spec-compliant Linux DRM/KMS): B8G8R8X8Unorm treats bytes as [B, G, R, X].
        let mut strict = Gpu2d::new(
            Box::new(TestDisplay::with_panel(DisplayPanel::new(2, 2))),
            Limits::default(),
        );
        assert_eq!(
            response_type(&create_with_format(
                &mut strict,
                1,
                PixelFormat::B8G8R8X8Unorm.raw(),
                2,
                2
            )),
            responses::OK_NODATA
        );
        let full = Rect {
            x: 0,
            y: 0,
            width: 2,
            height: 2,
        };
        attach(&mut strict, 1, 0, 16);
        transfer(&mut strict, &memory, 1, full);
        set_scanout(&mut strict, 0, 1, full);
        flush(&mut strict, 1, full);
        assert_eq!(
            strict.display().framebuffer(),
            vec![0xFF00_00FF, 0xFF00_FF00, 0xFFFF_0000, 0xFF00_FFFF]
        );

        // Opt-in Android Cuttlefish quirk: B8G8R8X8Unorm flushes as [R, G, B, X].
        let mut quirk = Gpu2d::new(
            Box::new(TestDisplay::with_panel(DisplayPanel::new(2, 2))),
            Limits::default(),
        );
        quirk.set_dumb_buffer_rgba_quirk(true);
        assert_eq!(
            response_type(&create_with_format(
                &mut quirk,
                1,
                PixelFormat::B8G8R8X8Unorm.raw(),
                2,
                2
            )),
            responses::OK_NODATA
        );
        attach(&mut quirk, 1, 0, 16);
        transfer(&mut quirk, &memory, 1, full);
        set_scanout(&mut quirk, 0, 1, full);
        flush(&mut quirk, 1, full);
        assert_eq!(
            quirk.display().framebuffer(),
            vec![0xFFFF_0000, 0xFF00_FF00, 0xFF00_00FF, 0xFFFF_FF00]
        );

        // Other formats (e.g. B8G8R8A8Unorm) are unaffected by the quirk.
        assert_eq!(
            response_type(&create_with_format(
                &mut quirk,
                2,
                PixelFormat::B8G8R8A8Unorm.raw(),
                2,
                2
            )),
            responses::OK_NODATA
        );
        attach(&mut quirk, 2, 0, 16);
        transfer(&mut quirk, &memory, 2, full);
        set_scanout(&mut quirk, 0, 2, full);
        flush(&mut quirk, 2, full);
        assert_eq!(
            quirk.display().framebuffer(),
            vec![0xFF00_00FF, 0xFF00_FF00, 0xFFFF_0000, 0xFF00_FFFF]
        );
    }

    #[test]
    fn offscreen_flush_and_double_triple_buffering_isolate_scanout() {
        let mut device = device();
        let make_frame = |color: u32| -> Vec<u8> {
            let mut buf = Vec::with_capacity(16);
            for _ in 0..4 {
                buf.extend_from_slice(&color.to_le_bytes());
            }
            buf
        };
        let mut mem = Vec::new();
        mem.extend_from_slice(&make_frame(0xFF11_1111)); // offset 0 -> res 1
        mem.extend_from_slice(&make_frame(0xFF22_2222)); // offset 16 -> res 2
        mem.extend_from_slice(&make_frame(0xFF33_3333)); // offset 32 -> res 3
        let memory = SliceMemory::new(&mem);

        for (id, gpa) in [(1u32, 0u64), (2, 16), (3, 32)] {
            create(&mut device, id, 2, 2);
            attach(&mut device, id, gpa, 16);
            transfer(
                &mut device,
                &memory,
                id,
                Rect {
                    x: 0,
                    y: 0,
                    width: 2,
                    height: 2,
                },
            );
        }

        // Flushing before any scanout is bound must not alter the framebuffer.
        assert_eq!(
            response_type(&flush(
                &mut device,
                1,
                Rect {
                    x: 0,
                    y: 0,
                    width: 2,
                    height: 2
                }
            )),
            responses::OK_NODATA
        );
        assert_eq!(device.display().framebuffer()[0], 0);

        // Bind resource 1 and flush -> visible framebuffer shows 0xFF11_1111.
        set_scanout(&mut device, 0, 1, Rect::default());
        flush(
            &mut device,
            1,
            Rect {
                x: 0,
                y: 0,
                width: 2,
                height: 2,
            },
        );
        assert_eq!(device.display().framebuffer()[0], 0xFF11_1111);

        // Flush offscreen resources 2 and 3 -> visible framebuffer stays 0xFF11_1111.
        for offscreen in [2, 3] {
            assert_eq!(
                response_type(&flush(
                    &mut device,
                    offscreen,
                    Rect {
                        x: 0,
                        y: 0,
                        width: 2,
                        height: 2
                    }
                )),
                responses::OK_NODATA
            );
            assert_eq!(device.display().framebuffer()[0], 0xFF11_1111);
        }

        // Switch scanout to resource 2 and flush -> visible updates to 0xFF22_2222.
        set_scanout(&mut device, 0, 2, Rect::default());
        flush(
            &mut device,
            2,
            Rect {
                x: 0,
                y: 0,
                width: 2,
                height: 2,
            },
        );
        assert_eq!(device.display().framebuffer()[0], 0xFF22_2222);

        // Destroying inactive resource 3 keeps scanout 2 active.
        assert_eq!(response_type(&unref(&mut device, 3)), responses::OK_NODATA);
        assert_eq!(device.display().scanout().resource_id, 2);
        assert!(device.display().scanout().enabled);

        // Destroying active resource 2 disables scanout; flushing resource 1
        // still cannot overwrite the display.
        assert_eq!(response_type(&unref(&mut device, 2)), responses::OK_NODATA);
        assert_eq!(device.display().scanout(), Scanout::disabled());
        flush(
            &mut device,
            1,
            Rect {
                x: 0,
                y: 0,
                width: 2,
                height: 2,
            },
        );
        assert_eq!(device.display().framebuffer()[0], 0xFF22_2222);
    }

    #[test]
    fn damage_flush_outside_scanout_and_oob_flush_are_handled() {
        let mut device = device();
        create(&mut device, 1, 4, 4);
        let guest = vec![0xFFu8; 4 * 4 * 4];
        let memory = SliceMemory::new(&guest);
        attach(&mut device, 1, 0, guest.len() as u32);
        transfer(
            &mut device,
            &memory,
            1,
            Rect {
                x: 0,
                y: 0,
                width: 4,
                height: 4,
            },
        );
        // Scanout covers inner 2x2 rect at (1, 1).
        set_scanout(
            &mut device,
            0,
            1,
            Rect {
                x: 1,
                y: 1,
                width: 2,
                height: 2,
            },
        );
        // Disjoint flush at (0, 0, 1, 4) publishes nothing.
        assert_eq!(
            response_type(&flush(
                &mut device,
                1,
                Rect {
                    x: 0,
                    y: 0,
                    width: 1,
                    height: 4
                }
            )),
            responses::OK_NODATA
        );
        assert_eq!(device.display().framebuffer()[0], 0);
        // Partially overlapping flush at (0, 0, 2, 2) hits only resource (1, 1)
        // which maps to display (0, 0).
        assert_eq!(
            response_type(&flush(
                &mut device,
                1,
                Rect {
                    x: 0,
                    y: 0,
                    width: 2,
                    height: 2
                }
            )),
            responses::OK_NODATA
        );
        let fb = device.display().framebuffer();
        assert_eq!(fb[0], 0xFFFF_FFFF);
        assert_eq!(fb[1], 0);
        assert_eq!(fb[1024], 0);
        // Out-of-bounds flush rect is rejected.
        assert_eq!(
            response_type(&flush(
                &mut device,
                1,
                Rect {
                    x: 3,
                    y: 0,
                    width: 2,
                    height: 1
                }
            )),
            responses::ERR_INVALID_PARAMETER
        );
    }

    #[test]
    fn clamped_display_flush_preserves_source_stride() {
        // Panel is 2x2; flushing a 4x2 buffer starting at (0, 0) must still
        // read row 1 from index 4, not index 2.
        let mut display = TestDisplay::with_size(2, 2);
        display.flush(
            Rect {
                x: 0,
                y: 0,
                width: 4,
                height: 2,
            },
            &[1, 2, 3, 4, 5, 6, 7, 8],
        );
        let px = display.read_pixels();
        assert_eq!(px, &[1, 2, 5, 6]);
    }

    #[test]
    fn hoisted_flush_matches_to_argb8888_for_all_formats() {
        let formats = [
            PixelFormat::B8G8R8A8Unorm,
            PixelFormat::B8G8R8X8Unorm,
            PixelFormat::A8R8G8B8Unorm,
            PixelFormat::X8R8G8B8Unorm,
            PixelFormat::R8G8B8A8Unorm,
            PixelFormat::X8B8G8R8Unorm,
            PixelFormat::A8B8G8R8Unorm,
            PixelFormat::R8G8B8X8Unorm,
        ];
        // Odd dimensions (5x3) with partial rect (x=1, y=1, w=3, h=2).
        let (rw, rh) = (5u32, 3u32);
        let rect = Rect {
            x: 1,
            y: 1,
            width: 3,
            height: 2,
        };
        let mut raw = Vec::with_capacity((rw * rh * 4) as usize);
        for i in 0..(rw * rh) {
            let b = (i * 17) as u8;
            raw.extend_from_slice(&[
                b,
                b.wrapping_add(11),
                b.wrapping_add(23),
                b.wrapping_add(37),
            ]);
        }
        let mem = SliceMemory::new(&raw);
        for (idx, fmt) in formats.into_iter().enumerate() {
            let id = idx as u32 + 1;
            let mut device =
                Gpu2d::new(Box::new(TestDisplay::with_size(rw, rh)), Limits::default());
            assert_eq!(
                response_type(&create_with_format(&mut device, id, fmt.raw(), rw, rh)),
                responses::OK_NODATA
            );
            attach(&mut device, id, 0, raw.len() as u32);
            transfer(
                &mut device,
                &mem,
                id,
                Rect {
                    x: 0,
                    y: 0,
                    width: rw,
                    height: rh,
                },
            );
            assert_eq!(
                response_type(&set_scanout(
                    &mut device,
                    0,
                    id,
                    Rect {
                        x: 0,
                        y: 0,
                        width: rw,
                        height: rh
                    }
                )),
                responses::OK_NODATA
            );
            assert_eq!(
                response_type(&flush(&mut device, id, rect)),
                responses::OK_NODATA
            );
            let fb = device.display().framebuffer();
            for dy in 0..rect.height {
                for dx in 0..rect.width {
                    let sx = (rect.x + dx) as usize;
                    let sy = (rect.y + dy) as usize;
                    let off = (sy * rw as usize + sx) * 4;
                    let expected =
                        fmt.to_argb8888([raw[off], raw[off + 1], raw[off + 2], raw[off + 3]]);
                    assert_eq!(
                        fb[sy * rw as usize + sx],
                        expected,
                        "mismatch for {fmt:?} at ({sx},{sy})"
                    );
                }
            }
        }
    }
}
