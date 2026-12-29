//! Host display backend boundary.
//!
//! The guest protocol implementation in [`crate::protocol`] never touches host
//! memory directly: it hands finished scanout rectangles to a [`HostDisplay`].
//!
//! Four pieces of display state are kept separate:
//!
//! * [`DisplayPanel`] - the virtual panel: connection state and configured
//!   dimensions. This is host configuration and exists before any guest
//!   resource is created.
//! * [`Scanout`] - the guest's active scanout: the bound resource id and the
//!   scanout rectangle. It is disabled when no resource is bound.
//! * Framebuffer contents - the pixels delivered by
//!   [`HostDisplay::flush`].
//! * [`Limits`] - host-side bounds on guest resource allocations, including
//!   the aggregate graphics memory budget.

use std::sync::{Arc, Mutex, MutexGuard};

/// Presentation path used to display accelerated guest frames on the host.
///
/// [`Self::Framebuffer`] is the default, universally supported CPU readback
/// path. [`Self::NativeWindow`] reserves the opt-in direct host-window path
/// backed by `gfxstream_backend_setup_window` + `stream_renderer_flush`; callers
/// must fall back to [`Self::Framebuffer`] when the native renderer is
/// unavailable or not initialized for a live window surface.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PresentationMode {
    /// Read scanout pixels into [`FramebufferDisplay`] and blit via Win32 DIB.
    #[default]
    Framebuffer,
    /// Experimental direct renderer presentation into a host child window.
    NativeWindow,
}

impl PresentationMode {
    /// Stable name used in CLI output and diagnostics.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Framebuffer => "framebuffer",
            Self::NativeWindow => "native-window",
        }
    }

    /// Parses a presentation mode name, rejecting unknown values explicitly.
    pub fn parse(value: &str) -> Result<Self, String> {
        match value {
            "framebuffer" | "cpu" => Ok(Self::Framebuffer),
            "native-window" | "native" => Ok(Self::NativeWindow),
            other => Err(format!(
                "unknown presentation mode `{other}` (expected `framebuffer` or `native-window`)"
            )),
        }
    }
}

/// Bounded presentation and GPU-to-CPU readback telemetry.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PresentationStats {
    /// Frames submitted for presentation.
    pub frames_submitted: u64,
    /// Frames actually presented to the host display surface.
    pub frames_presented: u64,
    /// CPU readbacks executed from GPU VRAM to host RAM.
    pub readbacks: u64,
    /// Total bytes copied GPU-to-CPU.
    pub readback_bytes: u64,
    /// Total time spent in GPU-to-CPU readbacks (microseconds).
    pub readback_us: u64,
    /// Total time spent converting pixel formats (microseconds).
    pub convert_us: u64,
    /// Total time spent presenting to the host surface (microseconds).
    pub present_us: u64,
    /// Superseded frames coalesced or skipped before presentation.
    pub coalesced: u64,
    /// Host staging buffer allocations or resizes.
    pub allocations: u64,
    /// Explicit synchronization/fence waits before presentation.
    pub sync_waits: u64,
}

impl PresentationStats {
    /// Records a single CPU readback + optional conversion timing sample.
    pub fn record_readback(
        &mut self,
        bytes: u64,
        readback_us: u64,
        convert_us: u64,
        resized_alloc: bool,
    ) {
        self.readbacks = self.readbacks.saturating_add(1);
        self.readback_bytes = self.readback_bytes.saturating_add(bytes);
        self.readback_us = self.readback_us.saturating_add(readback_us);
        self.convert_us = self.convert_us.saturating_add(convert_us);
        if resized_alloc {
            self.allocations = self.allocations.saturating_add(1);
        }
    }

    /// Records a frame submission and presentation outcome.
    pub fn record_present(&mut self, presented: bool, present_us: u64) {
        self.frames_submitted = self.frames_submitted.saturating_add(1);
        if presented {
            self.frames_presented = self.frames_presented.saturating_add(1);
            self.present_us = self.present_us.saturating_add(present_us);
        } else {
            self.coalesced = self.coalesced.saturating_add(1);
        }
    }

    /// Compact single-line diagnostic summary.
    pub fn summary(&self) -> String {
        format!(
            "submitted={} presented={} coalesced={} readbacks={} readback_bytes={} readback_ms={:.3} convert_ms={:.3} present_ms={:.3} allocs={} sync_waits={}",
            self.frames_submitted,
            self.frames_presented,
            self.coalesced,
            self.readbacks,
            self.readback_bytes,
            self.readback_us as f64 / 1_000.0,
            self.convert_us as f64 / 1_000.0,
            self.present_us as f64 / 1_000.0,
            self.allocations,
            self.sync_waits,
        )
    }
}

/// Graphics backend that executes virtio-gpu commands.
///
/// REMU currently ships only the host-side software 2D renderer: guest pixels
/// arrive through `TRANSFER_TO_HOST_2D`/`RESOURCE_FLUSH` and are presented on
/// the host CPU. Accelerated backends (VirGL/gfxstream/Venus) are not compiled
/// in and must not be advertised to the guest.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GpuBackendKind {
    /// Host-side software 2D virtio-gpu renderer (default).
    #[default]
    Software2d,
}

impl GpuBackendKind {
    /// Stable backend name used in CLI output and diagnostics.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Software2d => "software-2d",
        }
    }

    /// Parses a user-selected backend name.
    ///
    /// Only backends implemented in this build are accepted. Naming an
    /// accelerated backend returns an explicit error instead of silently
    /// falling back or advertising unsupported 3D capabilities.
    pub fn parse(value: &str) -> Result<Self, String> {
        match value {
            "software" | "software-2d" => Ok(Self::Software2d),
            "gfxstream" | "virgl" | "virglrenderer" | "venus" | "rutabaga" | "wgpu" | "angle" => {
                Err(format!(
                    "GPU backend `{value}` is not implemented in this build; only `software-2d` \
                     (virtio-gpu 2D, no VIRGL/capset advertisement) is available"
                ))
            }
            other => Err(format!(
                "unknown GPU backend `{other}` (expected `software-2d`)"
            )),
        }
    }

    /// Capability report for this backend.
    pub const fn capabilities(self) -> BackendCapabilities {
        match self {
            Self::Software2d => BackendCapabilities {
                backend: self,
                host_presentation: true,
                virtio_gpu_2d: true,
                guest_gles_acceleration: false,
                guest_vulkan_acceleration: false,
                virgl_advertised: false,
                capset_advertised: false,
            },
        }
    }
}

/// What a graphics backend can actually do, kept separate from transport
/// version features so front-ends and guests are never promised 3D support
/// that does not exist.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BackendCapabilities {
    /// Selected backend.
    pub backend: GpuBackendKind,
    /// Host presentation of the guest's 2D scanout framebuffer.
    pub host_presentation: bool,
    /// Guest-facing virtio-gpu 2D command set.
    pub virtio_gpu_2d: bool,
    /// Guest OpenGL ES rendering executed on the host GPU.
    pub guest_gles_acceleration: bool,
    /// Guest Vulkan rendering executed on the host GPU.
    pub guest_vulkan_acceleration: bool,
    /// Whether `VIRTIO_GPU_F_VIRGL` is offered to the guest.
    pub virgl_advertised: bool,
    /// Whether virtio-gpu capability sets are offered to the guest.
    pub capset_advertised: bool,
}

impl BackendCapabilities {
    /// Effective capabilities when a live `gfxstream` session is attached to
    /// the virtio-gpu transport (with `VIRTIO_GPU_F_VIRGL` and capsets
    /// advertised to the guest).
    pub const fn live_gfxstream() -> Self {
        Self {
            backend: GpuBackendKind::Software2d,
            host_presentation: true,
            virtio_gpu_2d: true,
            guest_gles_acceleration: true,
            guest_vulkan_acceleration: true,
            virgl_advertised: true,
            capset_advertised: true,
        }
    }

    /// Effective renderer name matching these runtime capabilities.
    pub const fn effective_backend(&self) -> &'static str {
        if self.guest_gles_acceleration || self.guest_vulkan_acceleration {
            "gfxstream"
        } else {
            self.backend.name()
        }
    }

    /// Compact diagnostic summary.
    pub fn summary(&self) -> String {
        fn yn(value: bool) -> &'static str {
            if value {
                "yes"
            } else {
                "no"
            }
        }
        format!(
            "backend={} host_presentation={} guest_2d={} guest_gles_accel={} guest_vulkan_accel={} virgl_advertised={} capsets_advertised={}",
            self.effective_backend(),
            yn(self.host_presentation),
            yn(self.virtio_gpu_2d),
            yn(self.guest_gles_acceleration),
            yn(self.guest_vulkan_acceleration),
            yn(self.virgl_advertised),
            yn(self.capset_advertised),
        )
    }
}

/// Pixel rectangle in framebuffer coordinates.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    /// Left edge.
    pub x: u32,
    /// Top edge.
    pub y: u32,
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
}

impl Rect {
    /// Returns the rectangle clamped to a `width` x `height` surface.
    pub fn clamped(self, width: u32, height: u32) -> Self {
        let x = self.x.min(width);
        let y = self.y.min(height);
        Self {
            x,
            y,
            width: self.width.min(width - x),
            height: self.height.min(height - y),
        }
    }

    /// Number of pixels covered by the rectangle.
    pub fn area(self) -> usize {
        self.width as usize * self.height as usize
    }

    /// Returns `true` when the rectangle has zero width or zero height.
    pub const fn is_empty(self) -> bool {
        self.width == 0 || self.height == 0
    }

    /// Returns the smallest rectangle that covers both `self` and `other`.
    /// Empty rectangles are ignored so they do not pull the union to `(0, 0)`.
    pub fn union(self, other: Rect) -> Rect {
        if self.is_empty() {
            return other;
        }
        if other.is_empty() {
            return self;
        }
        let x0 = self.x.min(other.x);
        let y0 = self.y.min(other.y);
        let x1 = self
            .x
            .saturating_add(self.width)
            .max(other.x.saturating_add(other.width));
        let y1 = self
            .y
            .saturating_add(self.height)
            .max(other.y.saturating_add(other.height));
        Rect {
            x: x0,
            y: y0,
            width: x1.saturating_sub(x0),
            height: y1.saturating_sub(y0),
        }
    }
}

/// Virtual panel configuration (connection state and dimensions).
///
/// The panel is host configuration and does not depend on whether the guest
/// has created a resource or enabled a scanout. The default is a connected
/// 1024x768 headless panel; other sizes, including portrait resolutions, can
/// be configured with [`DisplayPanel::new`] or [`DisplayPanel::disconnected`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DisplayPanel {
    /// Panel width in pixels.
    pub width: u32,
    /// Panel height in pixels.
    pub height: u32,
    /// Whether a display is connected to the virtual output.
    pub connected: bool,
}

impl Default for DisplayPanel {
    fn default() -> Self {
        Self {
            width: 1024,
            height: 768,
            connected: true,
        }
    }
}

/// Named virtual display profiles for Android devices.
///
/// Display profiles are independent of RAM profiles so users can pair any
/// resolution with any memory configuration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DisplayProfile {
    /// Compact portrait phone (576x1280, 240 DPI; multiple-of-8 width for DRM).
    Lightweight,
    /// Default portrait phone (720x1600, 320 DPI).
    Balanced,
    /// Full-HD+ portrait phone (1080x2400, 480 DPI).
    HighRes,
    /// Legacy landscape display (1024x768, 160 DPI).
    Landscape,
}

impl DisplayProfile {
    /// Parses a CLI profile name.
    pub fn parse(value: &str) -> Result<Self, String> {
        match value {
            "lightweight" => Ok(Self::Lightweight),
            "balanced" => Ok(Self::Balanced),
            "high-res" | "highres" => Ok(Self::HighRes),
            "landscape" => Ok(Self::Landscape),
            other => Err(format!(
                "unknown display profile `{other}` (expected lightweight, balanced, high-res or landscape)"
            )),
        }
    }

    /// Virtual panel dimensions for this profile.
    pub const fn panel(self) -> DisplayPanel {
        match self {
            Self::Lightweight => DisplayPanel::new(576, 1280),
            Self::Balanced => DisplayPanel::new(720, 1600),
            Self::HighRes => DisplayPanel::new(1080, 2400),
            Self::Landscape => DisplayPanel::new(1024, 768),
        }
    }

    /// Recommended Android `lcd_density` (DPI) for this profile.
    pub const fn dpi(self) -> u32 {
        match self {
            Self::Lightweight => 240,
            Self::Balanced => 320,
            Self::HighRes => 480,
            Self::Landscape => 160,
        }
    }
}

impl DisplayPanel {
    /// Minimum supported panel dimension in pixels.
    pub const MIN_DIM: u32 = 128;
    /// Maximum supported panel dimension in pixels (matches [`Limits::max_width`]).
    pub const MAX_DIM: u32 = 4096;

    /// Creates a connected panel with the given dimensions.
    pub const fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            connected: true,
        }
    }

    /// Validates dimensions and checked 32-bit framebuffer allocation size
    /// against `limits`.
    pub fn validate(&self, limits: &Limits) -> Result<(), String> {
        if self.width < Self::MIN_DIM || self.height < Self::MIN_DIM {
            return Err(format!(
                "display dimensions {}x{} are below minimum {}x{}",
                self.width,
                self.height,
                Self::MIN_DIM,
                Self::MIN_DIM
            ));
        }
        if self.width > limits.max_width || self.height > limits.max_height {
            return Err(format!(
                "display dimensions {}x{} exceed maximum {}x{}",
                self.width, self.height, limits.max_width, limits.max_height
            ));
        }
        let pixels = u64::from(self.width)
            .checked_mul(u64::from(self.height))
            .ok_or_else(|| "display pixel count overflow".to_owned())?;
        let bytes = pixels
            .checked_mul(4)
            .ok_or_else(|| "display framebuffer size overflow".to_owned())?;
        if bytes > limits.max_resource_bytes as u64 {
            return Err(format!(
                "display framebuffer {} bytes exceeds limit {} bytes",
                bytes, limits.max_resource_bytes
            ));
        }
        Ok(())
    }

    /// Returns this panel with width and height swapped.
    pub const fn rotated(&self) -> Self {
        Self {
            width: self.height,
            height: self.width,
            connected: self.connected,
        }
    }

    /// Parses a `WxH` display size string (e.g. `720x1600`).
    pub fn parse_size(value: &str) -> Result<Self, String> {
        let (w_str, h_str) = value
            .split_once('x')
            .or_else(|| value.split_once('X'))
            .ok_or_else(|| format!("expected WxH display size, got `{value}`"))?;
        let width: u32 = w_str
            .trim()
            .parse()
            .map_err(|_| format!("invalid display width `{w_str}`"))?;
        let height: u32 = h_str
            .trim()
            .parse()
            .map_err(|_| format!("invalid display height `{h_str}`"))?;
        let panel = Self::new(width, height);
        panel.validate(&Limits::default())?;
        Ok(panel)
    }

    /// Creates a disconnected panel with the given configured dimensions.
    pub const fn disconnected(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            connected: false,
        }
    }

    /// Returns `true` when the panel is connected and has a non-zero size.
    pub const fn is_active(&self) -> bool {
        self.connected && self.width > 0 && self.height > 0
    }

    /// Number of pixels in a framebuffer of this panel size.
    pub fn pixel_count(&self) -> Option<usize> {
        if !self.is_active() {
            return None;
        }
        let pixels = u64::from(self.width).checked_mul(u64::from(self.height))?;
        usize::try_from(pixels).ok()
    }
}

/// The guest's active scanout: bound resource and scanout rectangle.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Scanout {
    /// Resource currently displayed (0 when disabled).
    pub resource_id: u32,
    /// Rectangle of the resource mapped onto the scanout.
    pub rect: Rect,
    /// Whether the scanout is enabled.
    pub enabled: bool,
}

impl Scanout {
    /// A disabled scanout with no bound resource.
    pub const fn disabled() -> Self {
        Self {
            resource_id: 0,
            rect: Rect {
                x: 0,
                y: 0,
                width: 0,
                height: 0,
            },
            enabled: false,
        }
    }
}

/// Bounds enforced on guest-requested graphics resources.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// Maximum number of live resources.
    pub max_resources: usize,
    /// Maximum bytes of one resource's backing store.
    pub max_resource_bytes: usize,
    /// Maximum aggregate bytes across all live resources.
    pub max_total_bytes: usize,
    /// Maximum resource width in pixels.
    pub max_width: u32,
    /// Maximum resource height in pixels.
    pub max_height: u32,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_resources: 64,
            max_resource_bytes: 64 * 1024 * 1024,
            max_total_bytes: 256 * 1024 * 1024,
            max_width: 4096,
            max_height: 4096,
        }
    }
}

/// Activity recorded by [`RecordingDisplay`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DisplayStats {
    /// Virtual panel configuration.
    pub panel: DisplayPanel,
    /// Active guest scanout.
    pub scanout: Scanout,
    /// Number of flushed rectangles.
    pub flushes: u32,
    /// Total number of flushed pixels.
    pub pixels: u64,
    /// First pixel of the last flush.
    pub last_pixel: u32,
}

impl Default for DisplayStats {
    fn default() -> Self {
        Self {
            panel: DisplayPanel::default(),
            scanout: Scanout::disabled(),
            flushes: 0,
            pixels: 0,
            last_pixel: 0,
        }
    }
}

/// Host display that records activity without keeping the framebuffer.
///
/// Useful when the host only needs to observe that (and what) the guest
/// presented and does not need the pixel contents.
#[derive(Debug, Default)]
pub struct RecordingDisplay {
    stats: Arc<Mutex<DisplayStats>>,
}

impl RecordingDisplay {
    /// Creates a recorded display with the default 1024x768 connected panel.
    pub fn new() -> Self {
        Self::with_panel(DisplayPanel::default())
    }

    /// Creates a recorded display with a connected panel of the given size.
    pub fn with_size(width: u32, height: u32) -> Self {
        Self::with_panel(DisplayPanel::new(width, height))
    }

    /// Creates a recorded display for the given panel configuration.
    pub fn with_panel(panel: DisplayPanel) -> Self {
        let display = Self::default();
        if let Ok(mut stats) = display.stats.lock() {
            stats.panel = panel;
        }
        display
    }

    /// Shared handle to the recorded statistics.
    pub fn handle(&self) -> Arc<Mutex<DisplayStats>> {
        Arc::clone(&self.stats)
    }
}

impl HostDisplay for RecordingDisplay {
    fn panel(&self) -> DisplayPanel {
        lock(&self.stats).panel
    }

    fn set_scanout(&mut self, scanout: Scanout) {
        lock(&self.stats).scanout = scanout;
    }

    fn flush(&mut self, _rect: Rect, pixels: &[u32]) {
        let mut stats = lock(&self.stats);
        stats.flushes = stats.flushes.saturating_add(1);
        stats.pixels = stats.pixels.saturating_add(pixels.len() as u64);
        if let Some(pixel) = pixels.first() {
            stats.last_pixel = *pixel;
        }
    }

    fn framebuffer(&self) -> Vec<u32> {
        Vec::new()
    }

    fn scanout(&self) -> Scanout {
        lock(&self.stats).scanout
    }
}

/// State shared by a [`FramebufferDisplay`] and its [`FramebufferHandle`].
struct FramebufferState {
    panel: DisplayPanel,
    scanout: Scanout,
    pixels: Vec<u32>,
    flushes: u32,
    pixels_flushed: u64,
    last_pixel: u32,
    /// Union of flushed rectangles since the last repaint notification, in
    /// panel coordinates. `None` when nothing has changed.
    dirty_rect: Option<Rect>,
    on_flush: Option<Arc<dyn Fn(Rect) + Send + Sync>>,
}

impl std::fmt::Debug for FramebufferState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FramebufferState")
            .field("panel", &self.panel)
            .field("scanout", &self.scanout)
            .field("pixels_len", &self.pixels.len())
            .field("flushes", &self.flushes)
            .field("pixels_flushed", &self.pixels_flushed)
            .field("last_pixel", &self.last_pixel)
            .field("dirty_rect", &self.dirty_rect)
            .field("has_notifier", &self.on_flush.is_some())
            .finish()
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Read-only handle to a [`FramebufferDisplay`]'s panel, scanout and pixels.
#[derive(Clone, Debug)]
pub struct FramebufferHandle {
    state: Arc<Mutex<FramebufferState>>,
}

impl FramebufferHandle {
    /// Virtual panel configuration.
    pub fn panel(&self) -> DisplayPanel {
        lock(&self.state).panel
    }

    /// Active guest scanout.
    pub fn scanout(&self) -> Scanout {
        lock(&self.state).scanout
    }

    /// Union of flushed rectangles since the last repaint notification, in
    /// panel coordinates. `None` when nothing has changed.
    pub fn dirty_rect(&self) -> Option<Rect> {
        lock(&self.state).dirty_rect
    }

    /// Takes and clears the accumulated dirty rectangle, if any.
    pub fn take_dirty_rect(&self) -> Option<Rect> {
        lock(&self.state).dirty_rect.take()
    }

    /// Number of flushed rectangles received.
    pub fn flushes(&self) -> u32 {
        lock(&self.state).flushes
    }

    /// Total number of flushed pixels.
    pub fn pixels_flushed(&self) -> u64 {
        lock(&self.state).pixels_flushed
    }

    /// First pixel of the last flush.
    pub fn last_pixel(&self) -> u32 {
        lock(&self.state).last_pixel
    }

    /// Copies the current framebuffer (rows of `panel().width` pixels).
    pub fn framebuffer(&self) -> Vec<u32> {
        lock(&self.state).pixels.clone()
    }

    /// Borrows the current framebuffer pixels in place without cloning.
    ///
    /// Designed for low-overhead native window painting (`StretchDIBits`, etc.).
    pub fn with_pixels<R>(&self, f: impl FnOnce(DisplayPanel, &[u32]) -> R) -> R {
        let state = lock(&self.state);
        f(state.panel, &state.pixels)
    }

    /// Returns the pixel at `(x, y)`, if the coordinates are inside the panel.
    pub fn pixel(&self, x: u32, y: u32) -> Option<u32> {
        let state = lock(&self.state);
        let panel = state.panel;
        if x >= panel.width || y >= panel.height {
            return None;
        }
        state
            .pixels
            .get(y as usize * panel.width as usize + x as usize)
            .copied()
    }
}

/// Headless framebuffer display that keeps the presented pixels in memory.
///
/// The framebuffer is readable through a [`FramebufferHandle`], so a boot
/// outcome or an integration test can verify exact guest-generated pixels
/// without moving the display itself. `RecordingDisplay` remains the lighter
/// option when only scanout and flush statistics are needed.
#[derive(Clone, Debug)]
pub struct FramebufferDisplay {
    state: Arc<Mutex<FramebufferState>>,
}

impl Default for FramebufferDisplay {
    fn default() -> Self {
        Self::new(DisplayPanel::default())
    }
}

impl FramebufferDisplay {
    /// Creates a headless framebuffer for the given panel configuration.
    pub fn new(panel: DisplayPanel) -> Self {
        let pixels = vec![0; panel.pixel_count().unwrap_or(0)];
        Self {
            state: Arc::new(Mutex::new(FramebufferState {
                panel,
                scanout: Scanout::disabled(),
                pixels,
                flushes: 0,
                pixels_flushed: 0,
                last_pixel: 0,
                dirty_rect: None,
                on_flush: None,
            })),
        }
    }

    /// Registers a callback invoked after every flush (outside the lock), with
    /// the union of flushed rectangles since the last notification in panel
    /// coordinates. Front-ends use this to wake an event-driven window loop
    /// and repaint only the changed region.
    pub fn set_notifier(&self, notifier: Arc<dyn Fn(Rect) + Send + Sync>) {
        lock(&self.state).on_flush = Some(notifier);
    }

    /// Removes any registered flush callback.
    pub fn clear_notifier(&self) {
        lock(&self.state).on_flush = None;
    }

    /// Creates a headless framebuffer with a connected panel of the given size.
    pub fn with_size(width: u32, height: u32) -> Self {
        Self::new(DisplayPanel::new(width, height))
    }

    /// Read-only handle shared with the caller.
    pub fn handle(&self) -> FramebufferHandle {
        FramebufferHandle {
            state: Arc::clone(&self.state),
        }
    }
}

impl HostDisplay for FramebufferDisplay {
    fn panel(&self) -> DisplayPanel {
        lock(&self.state).panel
    }

    fn set_scanout(&mut self, scanout: Scanout) {
        lock(&self.state).scanout = scanout;
    }

    fn flush(&mut self, rect: Rect, pixels: &[u32]) {
        let (notifier, dirty_rect) = {
            let mut state = lock(&self.state);
            let panel = state.panel;
            let source_stride = rect.width as usize;
            let clamped = rect.clamped(panel.width, panel.height);
            let mut copied = 0usize;
            if !clamped.is_empty() {
                // Accumulate the union of flushed rectangles since the last
                // repaint notification, in panel coordinates.
                state.dirty_rect = Some(match state.dirty_rect.take() {
                    Some(existing) => existing.union(clamped),
                    None => clamped,
                });
                let row = panel.width as usize;
                for y in 0..clamped.height as usize {
                    let source_start = y * source_stride;
                    let source =
                        match pixels.get(source_start..source_start + clamped.width as usize) {
                            Some(source) => source,
                            None => break,
                        };
                    let target_start = (clamped.y as usize + y) * row + clamped.x as usize;
                    let target = match state
                        .pixels
                        .get_mut(target_start..target_start + clamped.width as usize)
                    {
                        Some(target) => target,
                        None => break,
                    };
                    target.copy_from_slice(source);
                    copied += source.len();
                }
            }
            state.flushes = state.flushes.saturating_add(1);
            state.pixels_flushed = state.pixels_flushed.saturating_add(copied as u64);
            if let Some(pixel) = pixels.first() {
                state.last_pixel = *pixel;
            }
            let notifier = state.on_flush.clone();
            let dirty = if notifier.is_some() {
                state.dirty_rect.take()
            } else {
                None
            };
            (notifier, dirty)
        };
        if let (Some(notify), Some(dirty_rect)) = (notifier, dirty_rect) {
            notify(dirty_rect);
        }
    }

    #[cfg(feature = "gpu-lab")]
    fn flush_owned(&mut self, rect: Rect, pixels: &mut Vec<u32>) {
        let mut state = lock(&self.state);
        if rect.x != 0
            || rect.y != 0
            || rect.width != state.panel.width
            || rect.height != state.panel.height
            || state.pixels.len() != pixels.len()
            || pixels.is_empty()
        {
            drop(state);
            return self.flush(rect, pixels);
        }
        // Readers hold this same mutex. Recycle the previous panel storage
        // only after they have released it, then notify outside the lock.
        std::mem::swap(&mut state.pixels, pixels);
        state.flushes = state.flushes.saturating_add(1);
        state.pixels_flushed = state.pixels_flushed.saturating_add(pixels.len() as u64);
        state.last_pixel = state.pixels[0];
        if let Some(notify) = state.on_flush.clone() {
            state.dirty_rect = None;
            drop(state);
            notify(rect)
        } else {
            state.dirty_rect = Some(rect);
        }
    }

    fn framebuffer(&self) -> Vec<u32> {
        lock(&self.state).pixels.clone()
    }

    fn scanout(&self) -> Scanout {
        lock(&self.state).scanout
    }
}

/// Host-side display backend.
pub trait HostDisplay: Send {
    /// Virtual panel configuration (connection state and dimensions).
    fn panel(&self) -> DisplayPanel;
    /// Called when the guest changes the active scanout.
    fn set_scanout(&mut self, scanout: Scanout);
    /// Called with the pixels of a flushed rectangle (row-major, top-left).
    fn flush(&mut self, rect: Rect, pixels: &[u32]);
    /// May exchange full-frame storage. Caller must overwrite before reuse.
    #[cfg(feature = "gpu-lab")]
    fn flush_owned(&mut self, rect: Rect, pixels: &mut Vec<u32>) {
        self.flush(rect, pixels)
    }
    /// Copies the current framebuffer contents (rows of `panel().width` pixels).
    fn framebuffer(&self) -> Vec<u32>;
    /// Active guest scanout.
    fn scanout(&self) -> Scanout;
}

/// Headless display that keeps the last scanout in memory, for unit tests.
#[derive(Debug, Default)]
pub struct TestDisplay {
    panel: DisplayPanel,
    scanout: Scanout,
    pixels: Vec<u32>,
    flushes: u32,
}

impl TestDisplay {
    /// Creates a 1024x768 headless display.
    pub fn new() -> Self {
        Self::with_size(1024, 768)
    }

    /// Creates a headless display with a connected panel of the given size.
    pub fn with_size(width: u32, height: u32) -> Self {
        Self::with_panel(DisplayPanel::new(width, height))
    }

    /// Creates a headless display for the given panel configuration.
    pub fn with_panel(panel: DisplayPanel) -> Self {
        Self {
            pixels: vec![0; panel.pixel_count().unwrap_or(0)],
            panel,
            scanout: Scanout::disabled(),
            flushes: 0,
        }
    }

    /// Number of flush calls received.
    pub fn flushes(&self) -> u32 {
        self.flushes
    }

    /// Current framebuffer contents.
    pub fn read_pixels(&self) -> &[u32] {
        &self.pixels
    }
}

impl HostDisplay for TestDisplay {
    fn panel(&self) -> DisplayPanel {
        self.panel
    }

    fn set_scanout(&mut self, scanout: Scanout) {
        self.scanout = scanout;
    }

    fn flush(&mut self, rect: Rect, pixels: &[u32]) {
        self.flushes = self.flushes.saturating_add(1);
        let source_stride = rect.width as usize;
        let rect = rect.clamped(self.panel.width, self.panel.height);
        for row in 0..rect.height {
            let dst = (rect.y + row) as usize * self.panel.width as usize + rect.x as usize;
            let src = row as usize * source_stride;
            let count = rect.width as usize;
            if let (Some(dst), Some(src)) = (
                self.pixels.get_mut(dst..dst + count),
                pixels.get(src..src + count),
            ) {
                dst.copy_from_slice(src);
            }
        }
    }

    fn framebuffer(&self) -> Vec<u32> {
        self.pixels.clone()
    }

    fn scanout(&self) -> Scanout {
        self.scanout
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panel_configuration_is_independent_of_scanout_and_pixels() {
        let mut display = FramebufferDisplay::new(DisplayPanel::new(720, 1280));
        let handle = display.handle();
        assert_eq!(handle.panel(), DisplayPanel::new(720, 1280));
        assert_eq!(handle.scanout(), Scanout::disabled());
        assert_eq!(handle.framebuffer().len(), 720 * 1280);

        let rect = Rect {
            x: 0,
            y: 0,
            width: 2,
            height: 2,
        };
        display.set_scanout(Scanout {
            resource_id: 7,
            rect,
            enabled: true,
        });
        display.flush(rect, &[1, 2, 3, 4]);
        assert_eq!(handle.scanout().resource_id, 7);
        assert_eq!(handle.flushes(), 1);
        assert_eq!(handle.pixels_flushed(), 4);
        assert_eq!(handle.pixel(0, 0), Some(1));
        assert_eq!(handle.pixel(1, 1), Some(4));
        assert_eq!(handle.pixel(2, 0), Some(0));
        assert_eq!(handle.panel(), DisplayPanel::new(720, 1280));
    }

    #[test]
    fn disconnected_panel_is_not_active() {
        let panel = DisplayPanel::disconnected(1024, 768);
        assert!(!panel.is_active());
        assert!(panel.pixel_count().is_none());
    }

    #[test]
    fn recording_display_keeps_statistics_without_pixels() {
        let mut display = RecordingDisplay::with_panel(DisplayPanel::new(800, 600));
        let handle = display.handle();
        assert_eq!(display.panel(), DisplayPanel::new(800, 600));
        display.flush(
            Rect {
                x: 0,
                y: 0,
                width: 1,
                height: 1,
            },
            &[0xAA],
        );
        assert_eq!(handle.lock().unwrap().flushes, 1);
        assert_eq!(handle.lock().unwrap().last_pixel, 0xAA);
        assert!(display.framebuffer().is_empty());
    }

    #[test]
    fn notifier_fires_outside_lock_and_with_pixels_reads_in_place() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let mut display = FramebufferDisplay::with_size(4, 2);
        let handle = display.handle();
        let observed = Arc::new(AtomicUsize::new(0));
        let observed_cb = Arc::clone(&observed);
        let handle_cb = handle.clone();
        display.set_notifier(Arc::new(move |rect| {
            assert_eq!(
                rect,
                Rect {
                    x: 1,
                    y: 0,
                    width: 2,
                    height: 1
                }
            );
            // Would deadlock if the notifier were invoked while holding the mutex.
            let count = handle_cb.with_pixels(|panel, pixels| {
                assert_eq!(panel, DisplayPanel::new(4, 2));
                pixels.iter().filter(|&&p| p != 0).count()
            });
            observed_cb.store(count, Ordering::SeqCst);
        }));
        display.flush(
            Rect {
                x: 1,
                y: 0,
                width: 2,
                height: 1,
            },
            &[0xFF112233, 0xFF445566],
        );
        assert_eq!(observed.load(Ordering::SeqCst), 2);
        display.clear_notifier();
    }

    #[test]
    fn rect_union_ignores_empty_rects_and_saturates() {
        let empty = Rect::default();
        let r = Rect {
            x: 50,
            y: 60,
            width: 10,
            height: 20,
        };
        assert_eq!(empty.union(r), r);
        assert_eq!(r.union(empty), r);
        let far = Rect {
            x: u32::MAX - 4,
            y: 10,
            width: 10,
            height: 5,
        };
        let u = r.union(far);
        assert_eq!(u.x, 50);
        assert_eq!(u.y, 10);
        assert_eq!(u.width, u32::MAX - 50);
        assert_eq!(u.height, 70);
    }

    #[test]
    fn clamped_flush_preserves_source_stride_and_accumulates_dirty_rect() {
        let mut display = FramebufferDisplay::with_size(4, 3);
        let handle = display.handle();
        // Flush a 4x2 rect starting at x=2 (right half clipped to 2x2).
        // Row 0 in source: [10, 11, 12, 13] -> pixels (2,1)=10, (3,1)=11
        // Row 1 in source: [20, 21, 22, 23] -> pixels (2,2)=20, (3,2)=21
        display.flush(
            Rect {
                x: 2,
                y: 1,
                width: 4,
                height: 2,
            },
            &[10, 11, 12, 13, 20, 21, 22, 23],
        );
        assert_eq!(handle.pixel(2, 1), Some(10));
        assert_eq!(handle.pixel(3, 1), Some(11));
        assert_eq!(handle.pixel(2, 2), Some(20));
        assert_eq!(handle.pixel(3, 2), Some(21));
        assert_eq!(
            handle.dirty_rect(),
            Some(Rect {
                x: 2,
                y: 1,
                width: 2,
                height: 2
            })
        );
        // Second flush without notifier unions with the first.
        display.flush(
            Rect {
                x: 0,
                y: 0,
                width: 1,
                height: 1,
            },
            &[99],
        );
        assert_eq!(
            handle.take_dirty_rect(),
            Some(Rect {
                x: 0,
                y: 0,
                width: 4,
                height: 3
            })
        );
        assert_eq!(handle.dirty_rect(), None);
    }

    #[test]
    fn software_backend_is_default_and_reports_no_guest_3d() {
        let default = GpuBackendKind::default();
        assert_eq!(default, GpuBackendKind::Software2d);
        assert_eq!(default.name(), "software-2d");
        assert_eq!(GpuBackendKind::parse("software-2d"), Ok(default));
        assert_eq!(GpuBackendKind::parse("software"), Ok(default));
        for unsupported in ["gfxstream", "virgl", "venus", "rutabaga", "wgpu", "angle"] {
            let error = GpuBackendKind::parse(unsupported).unwrap_err();
            assert!(error.contains("not implemented"), "{error}");
        }
        assert!(GpuBackendKind::parse("bogus")
            .unwrap_err()
            .contains("unknown"));
        let caps = default.capabilities();
        assert!(caps.host_presentation);
        assert!(caps.virtio_gpu_2d);
        assert!(!caps.guest_gles_acceleration);
        assert!(!caps.guest_vulkan_acceleration);
        assert!(!caps.virgl_advertised);
        assert!(!caps.capset_advertised);
        let summary = caps.summary();
        assert!(summary.contains("backend=software-2d"), "{summary}");
        assert!(summary.contains("guest_gles_accel=no"), "{summary}");
        assert!(summary.contains("virgl_advertised=no"), "{summary}");

        let live = BackendCapabilities::live_gfxstream();
        assert_eq!(live.effective_backend(), "gfxstream");
        assert!(live.guest_gles_acceleration);
        assert!(live.guest_vulkan_acceleration);
        assert!(live.virgl_advertised);
        assert!(live.capset_advertised);
        let live_summary = live.summary();
        assert!(live_summary.contains("backend=gfxstream"), "{live_summary}");
        assert!(
            live_summary.contains("guest_gles_accel=yes"),
            "{live_summary}"
        );
        assert!(
            live_summary.contains("guest_vulkan_accel=yes"),
            "{live_summary}"
        );
        assert!(
            live_summary.contains("virgl_advertised=yes"),
            "{live_summary}"
        );
        assert!(
            live_summary.contains("capsets_advertised=yes"),
            "{live_summary}"
        );
    }

    #[test]
    fn presentation_mode_and_stats_track_readbacks_and_coalescing() {
        assert_eq!(PresentationMode::default(), PresentationMode::Framebuffer);
        assert_eq!(PresentationMode::Framebuffer.name(), "framebuffer");
        assert_eq!(PresentationMode::NativeWindow.name(), "native-window");
        assert_eq!(
            PresentationMode::parse("framebuffer"),
            Ok(PresentationMode::Framebuffer)
        );
        assert_eq!(
            PresentationMode::parse("native-window"),
            Ok(PresentationMode::NativeWindow)
        );
        assert!(PresentationMode::parse("vulkan-magic").is_err());

        let mut stats = PresentationStats::default();
        stats.record_readback(4_608_000, 2_150, 240, true);
        stats.record_present(true, 10);
        stats.record_present(false, 0);
        assert_eq!(stats.readbacks, 1);
        assert_eq!(stats.allocations, 1);
        assert_eq!(stats.frames_submitted, 2);
        assert_eq!(stats.frames_presented, 1);
        assert_eq!(stats.coalesced, 1);
        let summary = stats.summary();
        assert!(
            summary.contains("submitted=2 presented=1 coalesced=1"),
            "{summary}"
        );
        assert!(summary.contains("readback_bytes=4608000"), "{summary}");
    }

    #[test]
    fn display_profiles_and_validation_use_checked_bounds() {
        let limits = Limits::default();
        for profile in [
            DisplayProfile::Lightweight,
            DisplayProfile::Balanced,
            DisplayProfile::HighRes,
            DisplayProfile::Landscape,
        ] {
            let panel = profile.panel();
            assert!(panel.validate(&limits).is_ok());
            assert!(panel.rotated().validate(&limits).is_ok());
            assert_eq!(panel.rotated().width, panel.height);
            assert_eq!(panel.rotated().height, panel.width);
        }
        assert_eq!(
            DisplayProfile::Balanced.panel(),
            DisplayPanel::new(720, 1600)
        );
        assert_eq!(DisplayProfile::Balanced.dpi(), 320);
        assert_eq!(
            DisplayPanel::parse_size("540x1200").unwrap(),
            DisplayPanel::new(540, 1200)
        );
        assert!(DisplayPanel::parse_size("64x1200").is_err());
        assert!(DisplayPanel::parse_size("5000x1200").is_err());
        assert!(DisplayPanel::parse_size("bad").is_err());
    }

    #[test]
    #[cfg(feature = "gpu-lab")]
    fn frame_exchange_preserves_partial_updates_and_recycles_storage() {
        let mut d = FramebufferDisplay::with_size(2, 2);
        let mut full = vec![1, 2, 3, 4];
        let ptr = full.as_ptr();
        let rect = Rect {
            x: 0,
            y: 0,
            width: 2,
            height: 2,
        };
        d.flush_owned(rect, &mut full);
        assert_eq!(d.framebuffer(), [1, 2, 3, 4]);
        d.flush_owned(
            Rect {
                x: 1,
                width: 1,
                ..rect
            },
            &mut vec![8, 9],
        );
        assert_eq!(d.framebuffer(), [1, 8, 3, 9]);
        full.fill(5);
        d.flush_owned(rect, &mut full);
        assert_eq!(full.as_ptr(), ptr);
        assert_eq!(full, [1, 8, 3, 9]);
        assert_eq!(d.framebuffer(), [5; 4]);
    }
}
