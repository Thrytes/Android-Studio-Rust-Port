//! Host webcam backend for REMU device controls.
//!
//! The backend uses the Windows Media Foundation already present on the
//! system (no external capture SDK) to enumerate host cameras, open an
//! explicitly selected device, request RGB32 frames at a configurable
//! resolution/frame rate, convert to tightly packed RGB24, and publish frames
//! through a bounded two-frame drop-oldest queue. Capture is strictly opt-in:
//! nothing is opened until [`MediaFoundationWebcam::open`] or
//! [`WebcamPreview::host`] is called by an explicit user action.
//!
//! Host preview frames are local-only and are not sent to Android. The stock
//! guest Google Emulated Camera Provider HAL generates frames in-guest and has
//! no host-shared transport; see [`crate::webcam_android_blocker`].

use std::collections::VecDeque;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc, Arc, Mutex,
};
use std::thread::JoinHandle;
use std::time::Duration;

/// A host camera discovered through Windows Media Foundation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WebcamDevice {
    /// Enumeration index accepted by [`WebcamConfig::device_index`].
    pub index: usize,
    /// Friendly device name reported by Windows.
    pub name: String,
    /// Device interface symbolic link (stable identifier from the OS).
    pub id: String,
}

/// Requested capture format and explicit camera selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WebcamConfig {
    /// Zero-based index into [`enumerate_webcams`] results.
    pub device_index: usize,
    /// Requested frame width in pixels (`160..=1920` after clamping).
    pub width: u32,
    /// Requested frame height in pixels (`120..=1080` after clamping).
    pub height: u32,
    /// Requested frames per second (`1..=60` after clamping).
    pub fps: u32,
}

impl Default for WebcamConfig {
    fn default() -> Self {
        Self {
            device_index: 0,
            width: 640,
            height: 480,
            fps: 15,
        }
    }
}

impl WebcamConfig {
    /// Returns a copy with width, height and fps clamped to safe bounds.
    pub fn normalized(self) -> Self {
        Self {
            device_index: self.device_index,
            width: self.width.clamp(160, 1920),
            height: self.height.clamp(120, 1080),
            fps: self.fps.clamp(1, 60),
        }
    }
}

/// One captured or synthetic preview frame in tightly packed RGB24.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WebcamFrame {
    /// Frame width in pixels.
    pub width: u32,
    /// Frame height in pixels.
    pub height: u32,
    /// Tightly packed RGB bytes (`width * height * 3`).
    pub rgb: Vec<u8>,
    /// Monotonic frame sequence number for this source.
    pub sequence: u64,
    /// Number of frames dropped (oldest first) before this frame was queued.
    pub dropped: u64,
}

impl WebcamFrame {
    /// Returns a simple ASCII PPM image (useful for tests/evidence files).
    pub fn to_ppm(&self) -> Vec<u8> {
        let header = format!("P6\n{} {}\n255\n", self.width, self.height);
        let mut out = Vec::with_capacity(header.len() + self.rgb.len());
        out.extend_from_slice(header.as_bytes());
        out.extend_from_slice(&self.rgb);
        out
    }
}

/// Live capture statistics and error state for a webcam session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WebcamStats {
    /// Whether the capture thread is currently alive without an error.
    pub active: bool,
    /// Frames captured from the host device (or generated for synthetic).
    pub frames: u64,
    /// Frames dropped because the consumer did not keep up (bounded queue).
    pub dropped: u64,
    /// Negotiated/output frame width.
    pub width: u32,
    /// Negotiated/output frame height.
    pub height: u32,
    /// Requested frame rate.
    pub fps: u32,
    /// Source label (`host: <device>` or `synthetic`).
    pub source: String,
    /// Last fatal capture/device error, if any.
    pub error: Option<String>,
}

/// Converts Media Foundation RGB32 (BGRX) bytes into tightly packed RGB24.
///
/// `stride` follows the Media Foundation RGB32 DIB convention: negative means
/// top-down rows, positive means bottom-up rows. Zero is treated as a
/// top-down tightly packed `width * 4` stride.
pub fn convert_rgb32_to_rgb24(
    width: u32,
    height: u32,
    stride: i32,
    data: &[u8],
) -> Result<Vec<u8>, String> {
    let w = width as usize;
    let h = height as usize;
    if w == 0 || h == 0 {
        return Err("invalid webcam frame dimensions".to_owned());
    }
    let abs_stride = if stride == 0 {
        w.saturating_mul(4)
    } else {
        stride.unsigned_abs() as usize
    };
    if abs_stride < w.saturating_mul(4) {
        return Err("webcam row stride is smaller than frame width".to_owned());
    }
    let needed = abs_stride
        .checked_mul(h)
        .ok_or_else(|| "webcam frame size overflow".to_owned())?;
    if data.len() < needed {
        return Err(format!(
            "webcam frame buffer too small: have {}, need {}",
            data.len(),
            needed
        ));
    }
    let top_down = stride <= 0;
    let mut out = vec![0u8; w * h * 3];
    for y in 0..h {
        let src_row = if top_down { y } else { h - 1 - y };
        let src = &data[src_row * abs_stride..src_row * abs_stride + w * 4];
        let dst = &mut out[y * w * 3..(y + 1) * w * 3];
        for (i, px) in src.as_chunks::<4>().0.iter().enumerate() {
            let o = i * 3;
            // RGB32 is BGRX in memory (little-endian 0xXXRRGGBB).
            dst[o] = px[2];
            dst[o + 1] = px[1];
            dst[o + 2] = px[0];
        }
    }
    Ok(out)
}

/// Generates a deterministic local test pattern for the synthetic fallback
/// preview (moving bars + simple marker). Never captures host hardware.
pub fn synthetic_rgb_frame(width: u32, height: u32, phase: u64) -> WebcamFrame {
    let w = width.clamp(64, 1280);
    let h = height.clamp(48, 720);
    let mut rgb = vec![0u8; (w as usize) * (h as usize) * 3];
    let bars = [
        [235u8, 64, 64],
        [235, 170, 40],
        [230, 225, 70],
        [70, 200, 90],
        [60, 180, 220],
        [70, 100, 230],
        [180, 80, 210],
    ];
    for y in 0..h as usize {
        for x in 0..w as usize {
            let phase_bar = ((x * bars.len()) / w as usize + phase as usize) % bars.len();
            let mut c = bars[phase_bar];
            // Darker checkerboard so frame movement/drops are visible.
            if ((x / 32) + (y / 24) + phase as usize).is_multiple_of(2) {
                c = [c[0] / 2 + 20, c[1] / 2 + 20, c[2] / 2 + 20];
            }
            let o = (y * w as usize + x) * 3;
            rgb[o] = c[0];
            rgb[o + 1] = c[1];
            rgb[o + 2] = c[2];
        }
    }
    WebcamFrame {
        width: w,
        height: h,
        rgb,
        sequence: phase,
        dropped: 0,
    }
}

/// Enumerates host video capture devices using Windows Media Foundation.
///
/// Returns an error with the HRESULT on platform failure. An empty list means
/// the platform reported no cameras (or all were unavailable to this process).
pub fn enumerate_webcams() -> Result<Vec<WebcamDevice>, String> {
    #[cfg(windows)]
    {
        imp::enumerate()
    }
    #[cfg(not(windows))]
    {
        Err("host webcam capture is only implemented on Windows".to_owned())
    }
}

/// Active host webcam capture session with a bounded (two-frame) drop-oldest
/// queue and immediate resource release on drop.
pub struct MediaFoundationWebcam {
    config: WebcamConfig,
    source_name: String,
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl MediaFoundationWebcam {
    /// Opens the explicitly selected host camera and starts capture.
    ///
    /// This is the user opt-in boundary: callers must only invoke it after an
    /// affirmative user action (for example checking "Enable host webcam" and
    /// clicking Start). Windows privacy denial / missing devices are returned
    /// as descriptive errors.
    pub fn open(config: WebcamConfig) -> Result<Self, String> {
        #[cfg(windows)]
        {
            imp::open(config)
        }
        #[cfg(not(windows))]
        {
            let _ = config;
            Err("host webcam capture is only implemented on Windows".to_owned())
        }
    }

    /// Requested/normalized configuration.
    pub fn config(&self) -> WebcamConfig {
        self.config
    }

    /// Selected host device name.
    pub fn source_name(&self) -> &str {
        &self.source_name
    }

    /// Snapshot of live frames/drops/error state.
    pub fn stats(&self) -> WebcamStats {
        self.shared.stats(&self.config, &self.source_name)
    }

    /// Pops the oldest queued frame (at most two frames are buffered).
    pub fn try_recv_frame(&self) -> Option<WebcamFrame> {
        let mut state = self.shared.state.lock().unwrap_or_else(|p| p.into_inner());
        state.frames.pop_front()
    }

    /// Pops the newest queued frame, discarding any older queued frame.
    pub fn latest_frame(&self) -> Option<WebcamFrame> {
        let mut state = self.shared.state.lock().unwrap_or_else(|p| p.into_inner());
        state.frames.pop_back()
    }

    /// Stops capture, joins the capture thread and releases the host camera
    /// immediately. Safe to call multiple times / via `Drop`.
    pub fn stop(&mut self) {
        self.shared.stop.store(true, Ordering::Release);
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
        self.shared.active.store(false, Ordering::Release);
    }
}

impl Drop for MediaFoundationWebcam {
    fn drop(&mut self) {
        self.stop();
    }
}

struct Shared {
    stop: AtomicBool,
    active: AtomicBool,
    state: Mutex<QueueState>,
}

struct QueueState {
    frames: VecDeque<WebcamFrame>,
    frames_captured: u64,
    frames_dropped: u64,
    next_sequence: u64,
    error: Option<String>,
}

const QUEUE_CAP: usize = 2;

impl Shared {
    fn new() -> Self {
        Self {
            stop: AtomicBool::new(false),
            active: AtomicBool::new(false),
            state: Mutex::new(QueueState {
                frames: VecDeque::with_capacity(QUEUE_CAP),
                frames_captured: 0,
                frames_dropped: 0,
                next_sequence: 0,
                error: None,
            }),
        }
    }

    fn push_frame(&self, width: u32, height: u32, rgb: Vec<u8>) {
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        let sequence = state.next_sequence;
        state.next_sequence = state.next_sequence.saturating_add(1);
        if state.frames.len() >= QUEUE_CAP {
            state.frames.pop_front();
            state.frames_dropped = state.frames_dropped.saturating_add(1);
        }
        let dropped = state.frames_dropped;
        state.frames_captured = state.frames_captured.saturating_add(1);
        state.frames.push_back(WebcamFrame {
            width,
            height,
            rgb,
            sequence,
            dropped,
        });
    }

    fn set_error(&self, error: String) {
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        if state.error.is_none() {
            state.error = Some(error);
        }
        self.active.store(false, Ordering::Release);
    }

    fn stats(&self, config: &WebcamConfig, source_name: &str) -> WebcamStats {
        let state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        WebcamStats {
            active: self.active.load(Ordering::Acquire) && state.error.is_none(),
            frames: state.frames_captured,
            dropped: state.frames_dropped,
            width: config.width,
            height: config.height,
            fps: config.fps,
            source: source_name.to_owned(),
            error: state.error.clone(),
        }
    }
}

/// Front-end preview source combining the local synthetic test pattern (always
/// available fallback) with explicit opt-in host webcam capture.
pub enum WebcamPreview {
    /// Local synthetic frame generator (default; no host hardware touched).
    Synthetic {
        /// Preview width.
        width: u32,
        /// Preview height.
        height: u32,
        /// Next synthetic phase.
        phase: u64,
    },
    /// Live host camera capture session.
    Host(MediaFoundationWebcam),
}

impl WebcamPreview {
    /// Creates the safe synthetic fallback preview.
    pub fn synthetic(width: u32, height: u32) -> Self {
        Self::Synthetic {
            width: width.clamp(64, 1280),
            height: height.clamp(48, 720),
            phase: 0,
        }
    }

    /// Explicitly opts into host webcam capture.
    pub fn host(config: WebcamConfig) -> Result<Self, String> {
        Ok(Self::Host(MediaFoundationWebcam::open(config)?))
    }

    /// Returns an available preview frame if one is ready.
    pub fn poll_frame(&mut self) -> Option<WebcamFrame> {
        match self {
            Self::Synthetic {
                width,
                height,
                phase,
            } => {
                let frame = synthetic_rgb_frame(*width, *height, *phase);
                *phase = phase.wrapping_add(1);
                Some(frame)
            }
            Self::Host(cam) => cam.latest_frame(),
        }
    }

    /// Current preview status metadata.
    pub fn stats(&self) -> WebcamStats {
        match self {
            Self::Synthetic {
                width,
                height,
                phase,
            } => WebcamStats {
                active: true,
                frames: *phase,
                dropped: 0,
                width: *width,
                height: *height,
                fps: 10,
                source: "synthetic (local preview; guest Cuttlefish HAL remains synthetic)"
                    .to_owned(),
                error: None,
            },
            Self::Host(cam) => cam.stats(),
        }
    }

    /// Stops host capture (if any) and releases hardware immediately.
    pub fn stop(&mut self) {
        if let Self::Host(cam) = self {
            cam.stop();
        }
    }
}

#[cfg(windows)]
mod imp {
    use super::*;
    use std::ptr::null_mut;
    use windows::core::GUID;
    use windows::Win32::Media::MediaFoundation::{
        IMFActivate, IMFAttributes, IMFMediaSource, IMFMediaType, IMFSourceReader,
        MFCreateAttributes, MFCreateMediaType, MFCreateSourceReaderFromMediaSource,
        MFEnumDeviceSources, MFMediaType_Video, MFShutdown, MFStartup, MFVideoFormat_RGB32,
        MFSTARTUP_FULL, MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME, MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE,
        MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID,
        MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK, MF_MT_DEFAULT_STRIDE,
        MF_MT_FRAME_RATE, MF_MT_FRAME_SIZE, MF_MT_MAJOR_TYPE, MF_MT_SUBTYPE,
        MF_SOURCE_READERF_ENDOFSTREAM, MF_SOURCE_READERF_ERROR,
        MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, MF_SOURCE_READER_FIRST_VIDEO_STREAM, MF_VERSION,
    };
    use windows::Win32::System::Com::{
        CoInitializeEx, CoTaskMemFree, CoUninitialize, COINIT_MULTITHREADED,
    };

    const RPC_E_CHANGED_MODE: i32 = 0x8001_0106u32 as i32;

    struct MfGuard {
        com_initialized: bool,
        mf_started: bool,
    }

    impl MfGuard {
        fn init() -> Result<Self, String> {
            // SAFETY: standard COM + Media Foundation startup on the current
            // thread; balanced by Drop.
            let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            let com_initialized = hr.is_ok();
            if !com_initialized && hr.0 != RPC_E_CHANGED_MODE {
                // RPC_E_CHANGED_MODE is acceptable if the thread already has
                // COM initialized in another apartment.
                return Err(format!("CoInitializeEx failed: {hr:?}"));
            }
            // SAFETY: balanced by MFShutdown on Drop.
            if let Err(e) = unsafe { MFStartup(MF_VERSION, MFSTARTUP_FULL) } {
                if com_initialized {
                    // SAFETY: balances successful CoInitializeEx.
                    unsafe { CoUninitialize() };
                }
                return Err(format!("MFStartup failed: {e}"));
            }
            Ok(Self {
                com_initialized,
                mf_started: true,
            })
        }
    }

    impl Drop for MfGuard {
        fn drop(&mut self) {
            if self.mf_started {
                // SAFETY: balances MFStartup.
                let _ = unsafe { MFShutdown() };
            }
            if self.com_initialized {
                // SAFETY: balances CoInitializeEx.
                unsafe { CoUninitialize() };
            }
        }
    }

    fn get_attr_string(attrs: &IMFAttributes, key: &GUID) -> Option<String> {
        // SAFETY: attribute key GUIDs are valid constants.
        let len = unsafe { attrs.GetStringLength(key) }.ok()? as usize;
        if len == 0 || len > 32_768 {
            return None;
        }
        let mut buf = vec![0u16; len + 1];
        // SAFETY: `buf` is writable and sized to len+1.
        unsafe { attrs.GetString(key, &mut buf, None) }.ok()?;
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        Some(String::from_utf16_lossy(&buf[..end]))
    }

    fn enumerate_activates() -> Result<Vec<IMFActivate>, String> {
        let mut attrs: Option<IMFAttributes> = None;
        // SAFETY: `attrs` receives a valid IMFAttributes pointer.
        unsafe { MFCreateAttributes(&mut attrs, 2) }
            .map_err(|e| format!("MFCreateAttributes failed: {e}"))?;
        let attrs = attrs.ok_or_else(|| "MFCreateAttributes returned null".to_owned())?;
        // SAFETY: valid attribute store and constant GUID.
        unsafe {
            attrs
                .SetGUID(
                    &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE,
                    &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID,
                )
                .map_err(|e| format!("SetGUID(device source type) failed: {e}"))?
        };
        let mut raw: *mut Option<IMFActivate> = null_mut();
        let mut count = 0u32;
        // SAFETY: MFEnumDeviceSources allocates an array via CoTaskMemAlloc;
        // we copy each interface and free the array with CoTaskMemFree.
        unsafe { MFEnumDeviceSources(&attrs, &mut raw, &mut count) }
            .map_err(|e| format!("MFEnumDeviceSources failed: {e}"))?;
        if raw.is_null() || count == 0 {
            if !raw.is_null() {
                // SAFETY: `raw` was allocated by MFEnumDeviceSources.
                unsafe { CoTaskMemFree(Some(raw.cast())) };
            }
            return Ok(Vec::new());
        }
        let count_usize = count as usize;
        let mut out = Vec::with_capacity(count_usize);
        // SAFETY: `raw` points to `count` initialized Option<IMFActivate> values.
        let slice = unsafe { std::slice::from_raw_parts(raw, count_usize) };
        for activate in slice.iter().flatten() {
            out.push(activate.clone());
        }
        // SAFETY: free the COM-allocated array after cloning interfaces.
        unsafe { CoTaskMemFree(Some(raw.cast())) };
        Ok(out)
    }

    pub fn enumerate() -> Result<Vec<WebcamDevice>, String> {
        let _mf = MfGuard::init()?;
        let activates = enumerate_activates()?;
        let mut out = Vec::with_capacity(activates.len());
        for (index, activate) in activates.iter().enumerate() {
            let name = get_attr_string(activate, &MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME)
                .unwrap_or_else(|| format!("Camera {index}"));
            let id = get_attr_string(
                activate,
                &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK,
            )
            .unwrap_or_default();
            out.push(WebcamDevice { index, name, id });
        }
        Ok(out)
    }

    fn frame_size_attr(width: u32, height: u32) -> u64 {
        (u64::from(width) << 32) | u64::from(height)
    }

    fn frame_rate_attr(fps: u32) -> u64 {
        (u64::from(fps) << 32) | 1
    }

    fn configure_reader(
        activate: &IMFActivate,
        config: &WebcamConfig,
    ) -> Result<(IMFSourceReader, IMFMediaSource, u32, u32, i32), String> {
        // SAFETY: activate is a valid IMFActivate from enumeration.
        let source: IMFMediaSource = unsafe { activate.ActivateObject() }
            .map_err(|e| format!("camera activation failed (permission denied or in use?): {e}"))?;
        let mut rattrs: Option<IMFAttributes> = None;
        // SAFETY: creates source reader attributes.
        unsafe { MFCreateAttributes(&mut rattrs, 1) }
            .map_err(|e| format!("MFCreateAttributes(reader) failed: {e}"))?;
        let rattrs = rattrs.ok_or_else(|| "reader attributes null".to_owned())?;
        // SAFETY: enabling conversion to RGB32 is a standard attribute set.
        unsafe {
            rattrs
                .SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1)
                .map_err(|e| format!("enable video processing failed: {e}"))?
        };
        // SAFETY: source and attributes are live COM interfaces.
        let reader = unsafe { MFCreateSourceReaderFromMediaSource(&source, &rattrs) }
            .map_err(|e| format!("MFCreateSourceReaderFromMediaSource failed: {e}"))?;
        // SAFETY: configure reader output as RGB32 with requested format.
        let stream = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
        let set_type = |size: bool| -> Result<(), String> {
            // SAFETY: MFCreateMediaType returns a valid media type.
            let media_type: IMFMediaType =
                unsafe { MFCreateMediaType() }.map_err(|e| format!("MFCreateMediaType: {e}"))?;
            // SAFETY: standard media type setters.
            unsafe {
                media_type
                    .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
                    .map_err(|e| format!("SetGUID(major): {e}"))?;
                media_type
                    .SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)
                    .map_err(|e| format!("SetGUID(subtype RGB32): {e}"))?;
                if size {
                    let _ = media_type.SetUINT64(
                        &MF_MT_FRAME_SIZE,
                        frame_size_attr(config.width, config.height),
                    );
                    let _ = media_type.SetUINT64(&MF_MT_FRAME_RATE, frame_rate_attr(config.fps));
                }
                reader
                    .SetCurrentMediaType(stream, None, &media_type)
                    .map_err(|e| format!("SetCurrentMediaType(RGB32): {e}"))
            }
        };
        if let Err(first) = set_type(true) {
            // Some cameras/drivers cannot satisfy an arbitrary requested
            // size/fps; fall back to the driver's native size with RGB32.
            set_type(false).map_err(|second| format!("{first}; fallback failed: {second}"))?;
        }
        // SAFETY: select the first (video) stream on the configured reader.
        unsafe { reader.SetStreamSelection(stream, true) }
            .map_err(|e| format!("SetStreamSelection(video) failed: {e}"))?;
        // SAFETY: querying the negotiated output type.
        let current = unsafe { reader.GetCurrentMediaType(stream) }
            .map_err(|e| format!("GetCurrentMediaType failed: {e}"))?;
        let size = unsafe { current.GetUINT64(&MF_MT_FRAME_SIZE) }.unwrap_or(0);
        let mut width = (size >> 32) as u32;
        let mut height = (size & 0xFFFF_FFFF) as u32;
        if width == 0 || height == 0 {
            width = config.width;
            height = config.height;
        }
        let stride_bits = unsafe { current.GetUINT32(&MF_MT_DEFAULT_STRIDE) }.unwrap_or(0);
        let mut stride = i32::from_ne_bytes(stride_bits.to_ne_bytes());
        if stride == 0 {
            stride = (width as i32).saturating_mul(4);
        }
        if stride.unsigned_abs() < width.saturating_mul(4) {
            stride = (width as i32).saturating_mul(4);
        }
        Ok((reader, source, width, height, stride))
    }

    fn read_one_frame(
        reader: &IMFSourceReader,
        width: u32,
        height: u32,
        stride: i32,
    ) -> Result<Option<Vec<u8>>, String> {
        let stream = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
        let mut actual_stream = 0u32;
        let mut flags = 0u32;
        let mut timestamp = 0i64;
        let mut sample: Option<windows::Win32::Media::MediaFoundation::IMFSample> = None;
        // SAFETY: synchronous ReadSample on a configured reader; all out
        // pointers are valid.
        unsafe {
            reader
                .ReadSample(
                    stream,
                    0,
                    Some(&mut actual_stream),
                    Some(&mut flags),
                    Some(&mut timestamp),
                    Some(&mut sample),
                )
                .map_err(|e| format!("webcam ReadSample failed (device removed?): {e}"))?;
        }
        if flags & MF_SOURCE_READERF_ERROR.0 as u32 != 0 {
            return Err("webcam stream reported an error (device removed or denied)".to_owned());
        }
        if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
            return Err("webcam stream ended (device removed)".to_owned());
        }
        let Some(sample) = sample else {
            return Ok(None);
        };
        // SAFETY: sample is a valid IMFSample; conversion copies to a
        // contiguous buffer guarded by Lock/Unlock.
        let buffer = unsafe { sample.ConvertToContiguousBuffer() }
            .map_err(|e| format!("ConvertToContiguousBuffer failed: {e}"))?;
        let mut ptr: *mut u8 = null_mut();
        let mut max_len = 0u32;
        let mut cur_len = 0u32;
        // SAFETY: Lock returns a pointer valid until Unlock.
        unsafe { buffer.Lock(&mut ptr, Some(&mut max_len), Some(&mut cur_len)) }
            .map_err(|e| format!("IMFMediaBuffer::Lock failed: {e}"))?;
        let copy_result = if ptr.is_null() {
            Err("webcam buffer pointer was null".to_owned())
        } else {
            // SAFETY: `ptr` is valid for `cur_len` bytes while locked.
            let bytes = unsafe { std::slice::from_raw_parts(ptr, cur_len as usize) }.to_vec();
            convert_rgb32_to_rgb24(width, height, stride, &bytes)
        };
        // SAFETY: unlock the locked buffer regardless of conversion outcome.
        let _ = unsafe { buffer.Unlock() };
        copy_result.map(Some)
    }

    pub fn open(config: WebcamConfig) -> Result<MediaFoundationWebcam, String> {
        let config = config.normalized();
        let shared = Arc::new(Shared::new());
        let (ready_tx, ready_rx) = mpsc::channel::<Result<String, String>>();
        let thread_shared = Arc::clone(&shared);
        let handle = std::thread::Builder::new()
            .name("remu-webcam".to_owned())
            .spawn(move || {
                let _mf = match MfGuard::init() {
                    Ok(g) => g,
                    Err(e) => {
                        let _ = ready_tx.send(Err(e.clone()));
                        thread_shared.set_error(e);
                        return;
                    }
                };
                let activates = match enumerate_activates() {
                    Ok(v) => v,
                    Err(e) => {
                        let _ = ready_tx.send(Err(e.clone()));
                        thread_shared.set_error(e);
                        return;
                    }
                };
                let Some(activate) = activates.get(config.device_index) else {
                    let msg = format!(
                        "webcam device index {} not found ({} device(s) enumerated)",
                        config.device_index,
                        activates.len()
                    );
                    let _ = ready_tx.send(Err(msg.clone()));
                    thread_shared.set_error(msg);
                    return;
                };
                let name = get_attr_string(activate, &MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME)
                    .unwrap_or_else(|| format!("Camera {}", config.device_index));
                let (reader, source, width, height, stride) =
                    match configure_reader(activate, &config) {
                        Ok(v) => v,
                        Err(e) => {
                            let _ = ready_tx.send(Err(e.clone()));
                            thread_shared.set_error(e);
                            return;
                        }
                    };
                thread_shared.active.store(true, Ordering::Release);
                let _ = ready_tx.send(Ok(name));

                while !thread_shared.stop.load(Ordering::Acquire) {
                    match read_one_frame(&reader, width, height, stride) {
                        Ok(Some(rgb)) => thread_shared.push_frame(width, height, rgb),
                        Ok(None) => {
                            // Stream tick / no new sample; yield briefly to
                            // avoid a busy loop without delaying frames.
                            std::thread::sleep(Duration::from_millis(5));
                        }
                        Err(e) => {
                            if !thread_shared.stop.load(Ordering::Acquire) {
                                thread_shared.set_error(e);
                            }
                            break;
                        }
                    }
                }
                // Release the camera device immediately before tearing down
                // COM/MF via the guard.
                thread_shared.active.store(false, Ordering::Release);
                drop(reader);
                // SAFETY: shutting down the device source after reader drop.
                let _ = unsafe { source.Shutdown() };
            })
            .map_err(|e| format!("spawn webcam capture thread failed: {e}"))?;

        match ready_rx.recv() {
            Ok(Ok(name)) => Ok(MediaFoundationWebcam {
                config,
                source_name: format!("host: {name}"),
                shared,
                thread: Some(handle),
            }),
            Ok(Err(e)) => {
                let _ = handle.join();
                Err(e)
            }
            Err(_) => {
                let _ = handle.join();
                Err("webcam capture thread exited before opening device".to_owned())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_clamps_dimensions_and_rate() {
        let cfg = WebcamConfig {
            device_index: 3,
            width: 10,
            height: 9000,
            fps: 999,
        }
        .normalized();
        assert_eq!(cfg.device_index, 3);
        assert_eq!(cfg.width, 160);
        assert_eq!(cfg.height, 1080);
        assert_eq!(cfg.fps, 60);
        let default = WebcamConfig::default();
        assert_eq!(default, default.normalized());
    }

    #[test]
    fn conversion_handles_bottom_up_and_top_down_rows() {
        // 2x2 RGB32: top row red, green; bottom row blue, white.
        let top = [
            0u8, 0, 255, 0, // BGRX red
            0, 255, 0, 0, // BGRX green
        ];
        let bottom = [
            255, 0, 0, 0, // BGRX blue
            255, 255, 255, 0, // BGRX white
        ];
        let mut bottom_up = Vec::new();
        bottom_up.extend_from_slice(&bottom);
        bottom_up.extend_from_slice(&top);
        let rgb = convert_rgb32_to_rgb24(2, 2, 8, &bottom_up).unwrap();
        assert_eq!(rgb, vec![255, 0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 255]);
        let mut top_down = Vec::new();
        top_down.extend_from_slice(&top);
        top_down.extend_from_slice(&bottom);
        let rgb = convert_rgb32_to_rgb24(2, 2, -8, &top_down).unwrap();
        assert_eq!(rgb, vec![255, 0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 255]);
        // Stride padding is skipped.
        let mut padded = Vec::new();
        for row in [&bottom[..], &top[..]] {
            padded.extend_from_slice(row);
            padded.extend_from_slice(&[0xAA; 8]);
        }
        let rgb = convert_rgb32_to_rgb24(2, 2, 16, &padded).unwrap();
        assert_eq!(rgb, vec![255, 0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 255]);
    }

    #[test]
    fn conversion_rejects_bad_dimensions_stride_and_short_buffer() {
        assert!(convert_rgb32_to_rgb24(0, 2, -4, &[]).is_err());
        assert!(convert_rgb32_to_rgb24(2, 2, 4, &[0u8; 64]).is_err());
        assert!(convert_rgb32_to_rgb24(2, 2, -8, &[0u8; 8]).is_err());
    }

    #[test]
    fn synthetic_preview_is_deterministic_and_animated() {
        let a = synthetic_rgb_frame(160, 120, 0);
        let b = synthetic_rgb_frame(160, 120, 0);
        let c = synthetic_rgb_frame(160, 120, 1);
        assert_eq!(a, b);
        assert_ne!(a.rgb, c.rgb);
        assert_eq!(a.rgb.len(), 160 * 120 * 3);
        let ppm = a.to_ppm();
        assert!(ppm.starts_with(b"P6\n160 120\n255\n"));
        let mut preview = WebcamPreview::synthetic(160, 120);
        let f0 = preview.poll_frame().unwrap();
        let f1 = preview.poll_frame().unwrap();
        assert_eq!(f0.sequence, 0);
        assert_eq!(f1.sequence, 1);
        assert_ne!(f0.rgb, f1.rgb);
        assert!(preview.stats().source.contains("synthetic"));
    }

    #[test]
    fn bounded_queue_drops_oldest_frames() {
        let shared = Shared::new();
        for i in 0..4 {
            shared.push_frame(1, 1, vec![i as u8]);
        }
        let state = shared.state.lock().unwrap();
        assert_eq!(state.frames.len(), QUEUE_CAP);
        assert_eq!(state.frames_dropped, 2);
        assert_eq!(state.frames_captured, 4);
        assert_eq!(state.frames.front().unwrap().rgb, vec![2]);
        assert_eq!(state.frames.back().unwrap().rgb, vec![3]);
        assert_eq!(state.frames.back().unwrap().dropped, 2);
    }

    #[test]
    #[ignore = "requires a host webcam and Windows Media Foundation"]
    fn live_host_webcam_enumeration_and_capture() {
        let devices = enumerate_webcams().expect("enumeration must succeed");
        println!("webcams: {devices:?}");
        if devices.is_empty() {
            println!("no host webcam present; skipping capture");
            return;
        }
        let mut cam = MediaFoundationWebcam::open(WebcamConfig {
            device_index: devices[0].index,
            width: 640,
            height: 480,
            fps: 15,
        })
        .expect("open selected webcam");
        println!("source: {}", cam.source_name());
        let deadline = std::time::Instant::now() + Duration::from_secs(8);
        let mut frame = None;
        while std::time::Instant::now() < deadline {
            if let Some(f) = cam.latest_frame() {
                frame = Some(f);
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let frame = frame.expect("at least one host webcam frame");
        assert_eq!(frame.rgb.len(), (frame.width * frame.height * 3) as usize);
        assert!(
            frame.rgb.iter().any(|&b| b != 0),
            "frame must contain pixels"
        );
        let stats = cam.stats();
        println!("stats: {stats:?}");
        assert!(stats.frames >= 1);
        let out_dir = std::path::Path::new("target/p10d2");
        let _ = std::fs::create_dir_all(out_dir);
        let _ = std::fs::write(out_dir.join("host-webcam-frame.ppm"), frame.to_ppm());
        let start = std::time::Instant::now();
        cam.stop();
        assert!(cam.stats().error.is_none(), "no capture error");
        assert!(
            start.elapsed() < Duration::from_secs(4),
            "stop must be prompt"
        );
        let after = cam.stats();
        assert!(!after.active);
        println!(
            "stop latency: {:?}, stats after stop: {after:?}",
            start.elapsed()
        );
    }
}
