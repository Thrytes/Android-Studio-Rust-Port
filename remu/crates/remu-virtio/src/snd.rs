//! Modern virtio-snd (Virtio 1.2 device ID 25) over virtio-mmio.
//!
//! Implements the control, event, TX (playback), and RX (capture) virtqueues
//! with one stereo/mono S16_LE playback stream (id 0) and one capture stream
//! (id 1) supporting 44.1 kHz and 48 kHz. The protocol stays completely
//! independent of the host OS audio backend via [`AudioBackend`].

use std::collections::VecDeque;
use std::sync::{
    atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering},
    Arc,
};
use std::time::{Duration, Instant};

use remu_core::{AccessSize, Error, Result};

use crate::{
    device::{features, VirtioDevice},
    queue::{DescriptorFlags, GuestMemory, VirtQueue},
};

/// Virtio device ID for a sound card (Virtio 1.2 section 5.14).
pub const VIRTIO_ID_SOUND: u32 = 25;

// Control request codes.
const VIRTIO_SND_R_JACK_INFO: u32 = 1;
const VIRTIO_SND_R_PCM_INFO: u32 = 0x0100;
const VIRTIO_SND_R_PCM_SET_PARAMS: u32 = 0x0101;
const VIRTIO_SND_R_PCM_PREPARE: u32 = 0x0102;
const VIRTIO_SND_R_PCM_RELEASE: u32 = 0x0103;
const VIRTIO_SND_R_PCM_START: u32 = 0x0104;
const VIRTIO_SND_R_PCM_STOP: u32 = 0x0105;
const VIRTIO_SND_R_CHMAP_INFO: u32 = 0x0200;

// Status codes.
const VIRTIO_SND_S_OK: u32 = 0x8000;
const VIRTIO_SND_S_BAD_MSG: u32 = 0x8001;
const VIRTIO_SND_S_NOT_SUPP: u32 = 0x8002;
const VIRTIO_SND_S_IO_ERR: u32 = 0x8003;

// Stream directions.
const VIRTIO_SND_D_OUTPUT: u8 = 0;
const VIRTIO_SND_D_INPUT: u8 = 1;

// Supported PCM formats & rates (bit indices per Virtio 1.2 spec).
const VIRTIO_SND_PCM_FMT_S16: u8 = 5;
const VIRTIO_SND_PCM_RATE_44100: u8 = 6;
const VIRTIO_SND_PCM_RATE_48000: u8 = 7;

const SUPPORTED_FORMATS: u64 = 1u64 << VIRTIO_SND_PCM_FMT_S16;
const SUPPORTED_RATES: u64 =
    (1u64 << VIRTIO_SND_PCM_RATE_44100) | (1u64 << VIRTIO_SND_PCM_RATE_48000);

// Channel map positions (FL=3, FR=4, MONO=2).
const VIRTIO_SND_CHMAP_MONO: u8 = 2;
const VIRTIO_SND_CHMAP_FL: u8 = 3;
const VIRTIO_SND_CHMAP_FR: u8 = 4;

const QUEUE_SIZE: u16 = 64;
const STREAM_COUNT: u32 = 2;
const MAX_CONTROL_REQ: usize = 64;
const MAX_PCM_XFER_BYTES: usize = 64 * 1024;
const MAX_RING_BYTES: usize = 256 * 1024;

/// PCM stream configuration negotiated by `PCM_SET_PARAMS`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PcmParams {
    /// Channel count (`1` = mono, `2` = stereo).
    pub channels: u8,
    /// Sample rate in Hz (`44100` or `48000`).
    pub sample_rate: u32,
    /// Guest-requested period size in bytes.
    pub period_bytes: u32,
    /// Guest-requested total buffer size in bytes.
    pub buffer_bytes: u32,
}

impl Default for PcmParams {
    fn default() -> Self {
        Self {
            channels: 2,
            sample_rate: 48_000,
            period_bytes: 3840,
            buffer_bytes: 15360,
        }
    }
}

/// Lifecycle state of a single PCM stream.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StreamState {
    /// Unconfigured initial state.
    #[default]
    Idle,
    /// Parameters accepted via `PCM_SET_PARAMS`.
    Configured,
    /// Ready to start via `PCM_PREPARE`.
    Prepared,
    /// Actively transferring audio buffers.
    Running,
}

/// Cumulative statistics reported by [`VirtioSound::stats`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SoundStats {
    /// Control requests processed.
    pub control_reqs: u64,
    /// Playback bytes accepted from the guest.
    pub playback_bytes: u64,
    /// Capture bytes delivered to the guest (including silence when disabled).
    pub capture_bytes: u64,
    /// Playback buffer underruns or drops.
    pub playback_drops: u64,
    /// Capture requests served with silence (microphone disabled or unavailable).
    pub capture_silence_xfers: u64,
    /// Protocol errors answered with `BAD_MSG`/`NOT_SUPP`.
    pub errors: u64,
}

/// Lock-free handle for reading [`SoundStats`] and pacing deadlines after
/// device ownership moves into the MMIO bus.
#[derive(Clone, Debug)]
pub struct SoundStatsHandle {
    epoch: Instant,
    counters: Arc<SoundStatsCounters>,
}

impl Default for SoundStatsHandle {
    fn default() -> Self {
        Self {
            epoch: Instant::now(),
            counters: Arc::new(SoundStatsCounters::default()),
        }
    }
}

#[derive(Debug, Default)]
struct SoundStatsCounters {
    control_reqs: AtomicU64,
    playback_bytes: AtomicU64,
    capture_bytes: AtomicU64,
    playback_drops: AtomicU64,
    capture_silence_xfers: AtomicU64,
    errors: AtomicU64,
    /// Nanoseconds from `epoch` until the next paced TX/RX completion (`0` = none).
    next_due_ns: AtomicU64,
}

impl SoundStatsHandle {
    /// Returns a snapshot of the current cumulative sound statistics.
    pub fn snapshot(&self) -> SoundStats {
        SoundStats {
            control_reqs: self.counters.control_reqs.load(Ordering::Relaxed),
            playback_bytes: self.counters.playback_bytes.load(Ordering::Relaxed),
            capture_bytes: self.counters.capture_bytes.load(Ordering::Relaxed),
            playback_drops: self.counters.playback_drops.load(Ordering::Relaxed),
            capture_silence_xfers: self.counters.capture_silence_xfers.load(Ordering::Relaxed),
            errors: self.counters.errors.load(Ordering::Relaxed),
        }
    }

    /// Returns the next scheduled TX/RX completion deadline, if any stream is active.
    pub fn next_due(&self) -> Option<Instant> {
        let ns = self.counters.next_due_ns.load(Ordering::Relaxed);
        if ns == 0 {
            None
        } else {
            Some(self.epoch + Duration::from_nanos(ns))
        }
    }

    fn set_next_due(&self, due: Option<Instant>) {
        let ns = match due {
            Some(t) => t
                .saturating_duration_since(self.epoch)
                .as_nanos()
                .min(u64::MAX as u128) as u64,
            None => 0,
        };
        // Avoid encoding an active deadline as sentinel 0.
        let encoded = if due.is_some() && ns == 0 { 1 } else { ns };
        self.counters.next_due_ns.store(encoded, Ordering::Relaxed);
    }

    fn sync_from(&self, stats: SoundStats) {
        self.counters
            .control_reqs
            .store(stats.control_reqs, Ordering::Relaxed);
        self.counters
            .playback_bytes
            .store(stats.playback_bytes, Ordering::Relaxed);
        self.counters
            .capture_bytes
            .store(stats.capture_bytes, Ordering::Relaxed);
        self.counters
            .playback_drops
            .store(stats.playback_drops, Ordering::Relaxed);
        self.counters
            .capture_silence_xfers
            .store(stats.capture_silence_xfers, Ordering::Relaxed);
        self.counters.errors.store(stats.errors, Ordering::Relaxed);
    }
}

/// Cloneable live control surface for playback gain, mute and microphone
/// opt-in shared between a front-end (for example the device-control panel),
/// [`VirtioSound`] and the platform audio backend.
///
/// All setters are lock-free and wake the VM loop through [`Self::take_wake`]
/// so a native UI thread never blocks on audio or VM locks.
#[derive(Clone, Debug)]
pub struct AudioControl {
    inner: Arc<AudioControlInner>,
}

#[derive(Debug)]
struct AudioControlInner {
    volume: AtomicU8,
    muted: AtomicBool,
    microphone_enabled: AtomicBool,
    /// `0` = unknown, `1` = host capture device opened, `2` = unavailable or denied.
    microphone_state: AtomicU8,
    wake: AtomicBool,
}

impl Default for AudioControl {
    fn default() -> Self {
        Self::new(100, false, false)
    }
}

impl AudioControl {
    /// Creates a control handle with an initial playback volume (`0..=100`),
    /// mute state and microphone opt-in flag.
    pub fn new(volume: u8, muted: bool, microphone_enabled: bool) -> Self {
        Self {
            inner: Arc::new(AudioControlInner {
                volume: AtomicU8::new(volume.min(100)),
                muted: AtomicBool::new(muted),
                microphone_enabled: AtomicBool::new(microphone_enabled),
                microphone_state: AtomicU8::new(0),
                wake: AtomicBool::new(false),
            }),
        }
    }

    /// Returns the current playback gain (`0..=100`).
    pub fn volume(&self) -> u8 {
        self.inner.volume.load(Ordering::Acquire)
    }

    /// Updates the playback gain (`0..=100`) and wakes the VM device.
    pub fn set_volume(&self, volume: u8) {
        self.inner.volume.store(volume.min(100), Ordering::Release);
        self.inner.wake.store(true, Ordering::Release);
    }

    /// Returns whether playback is muted.
    pub fn is_muted(&self) -> bool {
        self.inner.muted.load(Ordering::Acquire)
    }

    /// Mutes or unmutes playback and wakes the VM device.
    pub fn set_muted(&self, muted: bool) {
        self.inner.muted.store(muted, Ordering::Release);
        self.inner.wake.store(true, Ordering::Release);
    }

    /// Returns whether host microphone capture is enabled.
    pub fn microphone_enabled(&self) -> bool {
        self.inner.microphone_enabled.load(Ordering::Acquire)
    }

    /// Enables or disables host microphone capture and wakes the backend.
    /// Microphone capture is disabled by default until explicitly enabled.
    pub fn set_microphone_enabled(&self, enabled: bool) {
        if !enabled {
            self.inner.microphone_state.store(0, Ordering::Release);
        }
        self.inner
            .microphone_enabled
            .store(enabled, Ordering::Release);
        self.inner.wake.store(true, Ordering::Release);
    }

    /// Reports the latest host microphone device state observed by a backend:
    /// `Some(true)` opened, `Some(false)` denied/unavailable, `None` unknown.
    pub fn microphone_available(&self) -> Option<bool> {
        match self.inner.microphone_state.load(Ordering::Acquire) {
            1 => Some(true),
            2 => Some(false),
            _ => None,
        }
    }

    /// Records whether the host capture device could be opened.
    pub fn set_microphone_available(&self, available: Option<bool>) {
        let value = match available {
            Some(true) => 1,
            Some(false) => 2,
            None => 0,
        };
        self.inner.microphone_state.store(value, Ordering::Release);
    }

    /// Returns `true` once after a setting changed so the VM loop can wake the
    /// sound device and apply the new state.
    pub fn take_wake(&self) -> bool {
        self.inner.wake.swap(false, Ordering::AcqRel)
    }
}

/// Platform-neutral host audio backend boundary.
pub trait AudioBackend: Send {
    /// Applies a runtime microphone enable/disable change. Backends should
    /// release capture resources promptly when disabled.
    fn set_microphone_enabled(&mut self, enabled: bool) {
        let _ = enabled;
    }
    /// Configures the given stream (`0` = playback, `1` = capture).
    fn set_params(&mut self, stream_id: u32, params: PcmParams) {
        let _ = (stream_id, params);
    }
    /// Prepares the stream for playback or capture.
    fn prepare(&mut self, stream_id: u32) {
        let _ = stream_id;
    }
    /// Starts the stream.
    fn start(&mut self, stream_id: u32) {
        let _ = stream_id;
    }
    /// Stops the stream.
    fn stop(&mut self, stream_id: u32) {
        let _ = stream_id;
    }
    /// Releases stream resources.
    fn release(&mut self, stream_id: u32) {
        let _ = stream_id;
    }
    /// Writes S16_LE playback samples from the guest.
    fn write_playback(&mut self, pcm: &[u8]) {
        let _ = pcm;
    }
    /// Fills `out` with S16_LE capture samples. Returns `true` if real
    /// microphone audio was written, `false` if filled with silence.
    fn read_capture(&mut self, out: &mut [u8]) -> bool {
        out.fill(0);
        false
    }
    /// Stops and releases host audio resources.
    fn shutdown(&mut self) {}
}

/// Silent in-memory backend used for `--no-audio`, headless mode, and tests.
/// Tracks a bounded ring of the most recent playback bytes for verification.
#[derive(Debug, Default)]
pub struct NullAudioBackend {
    recent_playback: VecDeque<u8>,
    /// Whether playback is currently active.
    pub playback_active: bool,
    /// Whether capture is currently active.
    pub capture_active: bool,
    /// Last negotiated playback parameters.
    pub playback_params: PcmParams,
    /// Last negotiated capture parameters.
    pub capture_params: PcmParams,
}

impl NullAudioBackend {
    /// Returns the most recent playback bytes retained (bounded to `MAX_RING_BYTES`).
    pub fn recent_playback_len(&self) -> usize {
        self.recent_playback.len()
    }
}

impl AudioBackend for NullAudioBackend {
    fn set_params(&mut self, stream_id: u32, params: PcmParams) {
        if stream_id == 0 {
            self.playback_params = params;
        } else {
            self.capture_params = params;
        }
    }
    fn start(&mut self, stream_id: u32) {
        if stream_id == 0 {
            self.playback_active = true;
        } else {
            self.capture_active = true;
        }
    }
    fn stop(&mut self, stream_id: u32) {
        if stream_id == 0 {
            self.playback_active = false;
        } else {
            self.capture_active = false;
        }
    }
    fn release(&mut self, stream_id: u32) {
        self.stop(stream_id);
        if stream_id == 0 {
            self.recent_playback.clear();
        }
    }
    fn write_playback(&mut self, pcm: &[u8]) {
        for &b in pcm {
            if self.recent_playback.len() >= MAX_RING_BYTES {
                self.recent_playback.pop_front();
            }
            self.recent_playback.push_back(b);
        }
    }
    fn shutdown(&mut self) {
        self.playback_active = false;
        self.capture_active = false;
        self.recent_playback.clear();
    }
}

struct PendingTx {
    head: u16,
    status_addr: Option<remu_core::GuestAddress>,
    status_code: u32,
    due: Instant,
    _pins: Vec<remu_core::DmaPin>,
}

struct PendingRx {
    head: u16,
    write_descs: Vec<(remu_core::GuestAddress, usize)>,
    status_desc: Option<(remu_core::GuestAddress, usize)>,
    status_code: u32,
    due: Instant,
    _pins: Vec<remu_core::DmaPin>,
}

fn period_duration(params: PcmParams, bytes: usize) -> Duration {
    let byte_rate = u64::from(params.sample_rate)
        .saturating_mul(u64::from(params.channels.clamp(1, 2)))
        .saturating_mul(2);
    if byte_rate == 0 || bytes == 0 {
        return Duration::ZERO;
    }
    let nanos = (bytes as u64).saturating_mul(1_000_000_000) / byte_rate;
    Duration::from_nanos(nanos)
}

/// Virtio 1.2 sound device exposed over `virtio-mmio`.
pub struct VirtioSound {
    queues: [VirtQueue; 4],
    states: [StreamState; STREAM_COUNT as usize],
    params: [PcmParams; STREAM_COUNT as usize],
    backend: Box<dyn AudioBackend>,
    stats: SoundStats,
    stats_handle: SoundStatsHandle,
    pending_tx: VecDeque<PendingTx>,
    pending_rx: VecDeque<PendingRx>,
    next_tx_due: Option<Instant>,
    next_rx_due: Option<Instant>,
    flush_tx: bool,
    flush_rx: bool,
    volume: u8,
    muted: bool,
    control: AudioControl,
    scratch: Vec<u8>,
    broken: bool,
}

impl VirtioSound {
    /// Creates a new virtio-snd device backed by `backend` with a private
    /// default control handle.
    pub fn new(backend: Box<dyn AudioBackend>) -> Self {
        Self::new_with_control(backend, AudioControl::default())
    }

    /// Creates a new virtio-snd device backed by `backend` and synchronized
    /// with a shared live [`AudioControl`] handle.
    pub fn new_with_control(backend: Box<dyn AudioBackend>, control: AudioControl) -> Self {
        let volume = control.volume();
        let muted = control.is_muted();
        Self {
            queues: [
                VirtQueue::new(0, QUEUE_SIZE),
                VirtQueue::new(1, QUEUE_SIZE),
                VirtQueue::new(2, QUEUE_SIZE),
                VirtQueue::new(3, QUEUE_SIZE),
            ],
            states: [StreamState::Idle; STREAM_COUNT as usize],
            params: [PcmParams::default(); STREAM_COUNT as usize],
            backend,
            stats: SoundStats::default(),
            stats_handle: SoundStatsHandle::default(),
            pending_tx: VecDeque::new(),
            pending_rx: VecDeque::new(),
            next_tx_due: None,
            next_rx_due: None,
            flush_tx: false,
            flush_rx: false,
            volume,
            muted,
            control,
            scratch: Vec::with_capacity(4096),
            broken: false,
        }
    }

    /// Returns the shared live audio control handle.
    pub fn control(&self) -> AudioControl {
        self.control.clone()
    }

    fn sync_control(&mut self) {
        self.volume = self.control.volume();
        self.muted = self.control.is_muted();
        self.backend
            .set_microphone_enabled(self.control.microphone_enabled());
    }

    fn update_next_due(&self) {
        let tx = self.pending_tx.front().map(|p| p.due);
        let rx = self.pending_rx.front().map(|p| p.due);
        let next = match (tx, rx) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        self.stats_handle.set_next_due(next);
    }

    /// Returns a lock-free handle for inspecting cumulative sound statistics.
    pub fn stats_handle(&self) -> SoundStatsHandle {
        self.stats_handle.clone()
    }

    /// Sets host playback gain (`0..=100`) and mirrors it to the live handle.
    pub fn set_volume(&mut self, volume: u8) {
        self.volume = volume.min(100);
        self.control.set_volume(self.volume);
    }

    /// Mutes or unmutes playback and mirrors it to the live handle.
    pub fn set_muted(&mut self, muted: bool) {
        self.muted = muted;
        self.control.set_muted(muted);
    }

    /// Returns cumulative audio statistics.
    pub fn stats(&self) -> SoundStats {
        self.stats
    }

    /// Returns the lifecycle state of `stream_id`.
    pub fn stream_state(&self, stream_id: u32) -> Option<StreamState> {
        self.states.get(stream_id as usize).copied()
    }

    fn config_bytes(&self) -> [u8; 12] {
        let mut cfg = [0u8; 12];
        // jacks = 0, streams = 2 (playback + capture), chmaps = 2
        cfg[4..8].copy_from_slice(&STREAM_COUNT.to_le_bytes());
        cfg[8..12].copy_from_slice(&STREAM_COUNT.to_le_bytes());
        cfg
    }

    fn handle_control_msg(&mut self, req: &[u8]) -> Vec<u8> {
        self.stats.control_reqs = self.stats.control_reqs.saturating_add(1);
        if req.len() < 4 {
            self.stats.errors = self.stats.errors.saturating_add(1);
            return VIRTIO_SND_S_BAD_MSG.to_le_bytes().to_vec();
        }
        let code = u32::from_le_bytes([req[0], req[1], req[2], req[3]]);
        match code {
            VIRTIO_SND_R_JACK_INFO => {
                self.stats.errors = self.stats.errors.saturating_add(1);
                VIRTIO_SND_S_NOT_SUPP.to_le_bytes().to_vec()
            }
            VIRTIO_SND_R_PCM_INFO => {
                if req.len() < 16 {
                    self.stats.errors = self.stats.errors.saturating_add(1);
                    return VIRTIO_SND_S_BAD_MSG.to_le_bytes().to_vec();
                }
                let start_id = u32::from_le_bytes([req[4], req[5], req[6], req[7]]);
                let count = u32::from_le_bytes([req[8], req[9], req[10], req[11]]);
                let size = u32::from_le_bytes([req[12], req[13], req[14], req[15]]) as usize;
                if start_id.saturating_add(count) > STREAM_COUNT || size < 32 {
                    self.stats.errors = self.stats.errors.saturating_add(1);
                    return VIRTIO_SND_S_BAD_MSG.to_le_bytes().to_vec();
                }
                let mut resp = Vec::with_capacity(4 + count as usize * size);
                resp.extend_from_slice(&VIRTIO_SND_S_OK.to_le_bytes());
                for id in start_id..start_id + count {
                    let mut info = vec![0u8; size];
                    // Share hda_fn_nid = 0 so Linux creates a duplex ALSA device:
                    // /dev/snd/pcmC0D0p (playback) and /dev/snd/pcmC0D0c (capture).
                    info[0..4].copy_from_slice(&0u32.to_le_bytes());
                    // features = 0
                    info[8..16].copy_from_slice(&SUPPORTED_FORMATS.to_le_bytes());
                    info[16..24].copy_from_slice(&SUPPORTED_RATES.to_le_bytes());
                    info[24] = if id == 0 {
                        VIRTIO_SND_D_OUTPUT
                    } else {
                        VIRTIO_SND_D_INPUT
                    };
                    info[25] = 1; // channels_min
                    info[26] = 2; // channels_max
                    resp.extend_from_slice(&info);
                }
                resp
            }
            VIRTIO_SND_R_CHMAP_INFO => {
                if req.len() < 16 {
                    self.stats.errors = self.stats.errors.saturating_add(1);
                    return VIRTIO_SND_S_BAD_MSG.to_le_bytes().to_vec();
                }
                let start_id = u32::from_le_bytes([req[4], req[5], req[6], req[7]]);
                let count = u32::from_le_bytes([req[8], req[9], req[10], req[11]]);
                let size = u32::from_le_bytes([req[12], req[13], req[14], req[15]]) as usize;
                if start_id.saturating_add(count) > STREAM_COUNT || size < 24 {
                    self.stats.errors = self.stats.errors.saturating_add(1);
                    return VIRTIO_SND_S_BAD_MSG.to_le_bytes().to_vec();
                }
                let mut resp = Vec::with_capacity(4 + count as usize * size);
                resp.extend_from_slice(&VIRTIO_SND_S_OK.to_le_bytes());
                for id in start_id..start_id + count {
                    let mut info = vec![0u8; size];
                    // Share hda_fn_nid = 0 so Linux creates a duplex ALSA device:
                    // /dev/snd/pcmC0D0p (playback) and /dev/snd/pcmC0D0c (capture).
                    info[0..4].copy_from_slice(&0u32.to_le_bytes());
                    info[4] = if id == 0 {
                        VIRTIO_SND_D_OUTPUT
                    } else {
                        VIRTIO_SND_D_INPUT
                    };
                    let ch = self.params[id as usize].channels;
                    if ch == 1 {
                        info[5] = 1;
                        info[6] = VIRTIO_SND_CHMAP_MONO;
                    } else {
                        info[5] = 2;
                        info[6] = VIRTIO_SND_CHMAP_FL;
                        info[7] = VIRTIO_SND_CHMAP_FR;
                    }
                    resp.extend_from_slice(&info);
                }
                resp
            }
            VIRTIO_SND_R_PCM_SET_PARAMS => {
                if req.len() < 24 {
                    self.stats.errors = self.stats.errors.saturating_add(1);
                    return VIRTIO_SND_S_BAD_MSG.to_le_bytes().to_vec();
                }
                let stream_id = u32::from_le_bytes([req[4], req[5], req[6], req[7]]);
                let buffer_bytes = u32::from_le_bytes([req[8], req[9], req[10], req[11]]);
                let period_bytes = u32::from_le_bytes([req[12], req[13], req[14], req[15]]);
                let channels = req[20];
                let format = req[21];
                let rate_code = req[22];
                if stream_id >= STREAM_COUNT
                    || !(1..=2).contains(&channels)
                    || format != VIRTIO_SND_PCM_FMT_S16
                    || (rate_code != VIRTIO_SND_PCM_RATE_44100
                        && rate_code != VIRTIO_SND_PCM_RATE_48000)
                    || buffer_bytes == 0
                    || period_bytes == 0
                {
                    self.stats.errors = self.stats.errors.saturating_add(1);
                    return VIRTIO_SND_S_NOT_SUPP.to_le_bytes().to_vec();
                }
                let sample_rate = if rate_code == VIRTIO_SND_PCM_RATE_44100 {
                    44_100
                } else {
                    48_000
                };
                let params = PcmParams {
                    channels,
                    sample_rate,
                    period_bytes,
                    buffer_bytes,
                };
                self.params[stream_id as usize] = params;
                self.states[stream_id as usize] = StreamState::Configured;
                self.backend.set_params(stream_id, params);
                VIRTIO_SND_S_OK.to_le_bytes().to_vec()
            }
            VIRTIO_SND_R_PCM_PREPARE
            | VIRTIO_SND_R_PCM_START
            | VIRTIO_SND_R_PCM_STOP
            | VIRTIO_SND_R_PCM_RELEASE => {
                if req.len() < 8 {
                    self.stats.errors = self.stats.errors.saturating_add(1);
                    return VIRTIO_SND_S_BAD_MSG.to_le_bytes().to_vec();
                }
                let stream_id = u32::from_le_bytes([req[4], req[5], req[6], req[7]]);
                if stream_id >= STREAM_COUNT {
                    self.stats.errors = self.stats.errors.saturating_add(1);
                    return VIRTIO_SND_S_BAD_MSG.to_le_bytes().to_vec();
                }
                match code {
                    VIRTIO_SND_R_PCM_PREPARE => {
                        self.states[stream_id as usize] = StreamState::Prepared;
                        self.backend.prepare(stream_id);
                    }
                    VIRTIO_SND_R_PCM_START => {
                        self.states[stream_id as usize] = StreamState::Running;
                        self.backend.start(stream_id);
                    }
                    VIRTIO_SND_R_PCM_STOP => {
                        self.states[stream_id as usize] = StreamState::Prepared;
                        self.backend.stop(stream_id);
                        if stream_id == 0 {
                            self.flush_tx = true;
                        } else {
                            self.flush_rx = true;
                        }
                    }
                    _ => {
                        self.states[stream_id as usize] = StreamState::Idle;
                        self.backend.release(stream_id);
                        if stream_id == 0 {
                            self.flush_tx = true;
                        } else {
                            self.flush_rx = true;
                        }
                    }
                }
                VIRTIO_SND_S_OK.to_le_bytes().to_vec()
            }
            _ => {
                self.stats.errors = self.stats.errors.saturating_add(1);
                VIRTIO_SND_S_NOT_SUPP.to_le_bytes().to_vec()
            }
        }
    }

    fn process_control(&mut self, memory: &dyn GuestMemory) -> Result<bool> {
        let mut used = false;
        let max_iters = usize::from(self.queues[0].size());
        for _ in 0..max_iters {
            let Some(mut chain) = self.queues[0].pop(memory)? else {
                break;
            };
            let mut req = Vec::with_capacity(MAX_CONTROL_REQ);
            let mut resp_descs = Vec::new();
            while let Some(desc) = chain.next(memory)? {
                if desc.flags.contains(DescriptorFlags::WRITE) {
                    resp_descs.push((desc.address, desc.length as usize));
                } else if req.len() < MAX_CONTROL_REQ {
                    let take = (desc.length as usize).min(MAX_CONTROL_REQ - req.len());
                    let start = req.len();
                    req.resize(start + take, 0);
                    memory.read_guest(desc.address, &mut req[start..start + take])?;
                }
            }
            let resp = self.handle_control_msg(&req);
            let mut written = 0usize;
            for (addr, len) in resp_descs {
                if written >= resp.len() {
                    break;
                }
                let take = len.min(resp.len() - written);
                memory.write_guest(addr, &resp[written..written + take])?;
                written += take;
            }
            self.queues[0].add_used(memory, chain.head(), written as u32)?;
            used = true;
        }
        Ok(used && self.queues[0].should_notify(memory)?)
    }

    fn drain_due_io(&mut self, memory: &dyn GuestMemory) -> Result<bool> {
        let now = Instant::now();
        let mut notify_tx = false;
        let mut notify_rx = false;

        let force_tx = std::mem::take(&mut self.flush_tx);
        while let Some(front) = self.pending_tx.front() {
            if !force_tx && front.due > now {
                break;
            }
            let item = self.pending_tx.pop_front().unwrap();
            let mut written = 0u32;
            if let Some(addr) = item.status_addr {
                let mut status = [0u8; 8];
                status[0..4].copy_from_slice(&item.status_code.to_le_bytes());
                memory.write_guest(addr, &status)?;
                written = 8;
            }
            self.queues[2].add_used(memory, item.head, written)?;
            notify_tx = true;
        }
        if self.pending_tx.is_empty() {
            self.next_tx_due = None;
        }

        let force_rx = std::mem::take(&mut self.flush_rx);
        while let Some(front) = self.pending_rx.front() {
            if !force_rx && front.due > now {
                break;
            }
            let item = self.pending_rx.pop_front().unwrap();
            let mut total_written = 0usize;
            for (addr, len) in item.write_descs {
                let take = len.min(MAX_PCM_XFER_BYTES);
                self.scratch.resize(take, 0);
                let real_audio = self.backend.read_capture(&mut self.scratch);
                if !real_audio {
                    self.stats.capture_silence_xfers =
                        self.stats.capture_silence_xfers.saturating_add(1);
                }
                memory.write_guest(addr, &self.scratch)?;
                self.stats.capture_bytes = self.stats.capture_bytes.saturating_add(take as u64);
                total_written += take;
            }
            if let Some((status_addr, status_len)) = item.status_desc {
                if status_len >= 8 {
                    let mut status = [0u8; 8];
                    status[0..4].copy_from_slice(&item.status_code.to_le_bytes());
                    memory.write_guest(status_addr, &status)?;
                    total_written += 8;
                }
            }
            self.queues[3].add_used(memory, item.head, total_written as u32)?;
            notify_rx = true;
        }
        if self.pending_rx.is_empty() {
            self.next_rx_due = None;
        }

        self.update_next_due();
        let tx_irq = notify_tx && self.queues[2].should_notify(memory)?;
        let rx_irq = notify_rx && self.queues[3].should_notify(memory)?;
        Ok(tx_irq || rx_irq)
    }

    fn process_tx(&mut self, memory: &dyn GuestMemory) -> Result<bool> {
        let now = Instant::now();
        let max_iters = usize::from(self.queues[2].size());
        for _ in 0..max_iters {
            if self.pending_tx.len() >= usize::from(QUEUE_SIZE) {
                break;
            }
            let Some(mut chain) = self.queues[2].pop(memory)? else {
                break;
            };
            let mut header = [0u8; 4];
            let mut hdr_read = 0usize;
            let mut status_desc = None;
            self.scratch.clear();
            while let Some(desc) = chain.next(memory)? {
                if desc.flags.contains(DescriptorFlags::WRITE) {
                    if status_desc.is_none() && desc.length >= 8 {
                        status_desc = Some(desc.address);
                    }
                } else {
                    let mut offset = 0usize;
                    let total = desc.length as usize;
                    if hdr_read < 4 {
                        let take = (4 - hdr_read).min(total);
                        memory.read_guest(desc.address, &mut header[hdr_read..hdr_read + take])?;
                        hdr_read += take;
                        offset += take;
                    }
                    if offset < total && self.scratch.len() < MAX_PCM_XFER_BYTES {
                        let take = (total - offset).min(MAX_PCM_XFER_BYTES - self.scratch.len());
                        let start = self.scratch.len();
                        self.scratch.resize(start + take, 0);
                        let addr = remu_core::GuestAddress::new(
                            desc.address.raw().saturating_add(offset as u64),
                        );
                        memory.read_guest(addr, &mut self.scratch[start..start + take])?;
                    }
                }
            }
            let pcm_len = self.scratch.len();
            let status_code = if hdr_read == 4 {
                let stream_id = u32::from_le_bytes(header);
                if stream_id == 0 {
                    if self.muted || self.volume == 0 {
                        self.scratch.fill(0);
                    } else if self.volume < 100 {
                        let gain = i32::from(self.volume);
                        for sample in self.scratch.as_chunks_mut::<2>().0 {
                            let s = i32::from(i16::from_le_bytes(*sample));
                            let scaled = (s * gain / 100) as i16;
                            *sample = scaled.to_le_bytes();
                        }
                    }
                    self.stats.playback_bytes = self
                        .stats
                        .playback_bytes
                        .saturating_add(self.scratch.len() as u64);
                    self.backend.write_playback(&self.scratch);
                    VIRTIO_SND_S_OK
                } else {
                    self.stats.playback_drops = self.stats.playback_drops.saturating_add(1);
                    VIRTIO_SND_S_IO_ERR
                }
            } else {
                self.stats.errors = self.stats.errors.saturating_add(1);
                VIRTIO_SND_S_BAD_MSG
            };
            let base = self.next_tx_due.unwrap_or(now).max(now);
            let due = base + period_duration(self.params[0], pcm_len);
            self.next_tx_due = Some(due);
            let mut tx_pins = Vec::new();
            if let Some(addr) = status_desc {
                if let Some(pin) = memory.pin_guest(addr, 8)? {
                    tx_pins.push(pin);
                }
            }
            self.pending_tx.push_back(PendingTx {
                head: chain.head(),
                status_addr: status_desc,
                status_code,
                due,
                _pins: tx_pins,
            });
        }
        self.drain_due_io(memory)
    }

    fn process_rx(&mut self, memory: &dyn GuestMemory) -> Result<bool> {
        let now = Instant::now();
        let max_iters = usize::from(self.queues[3].size());
        for _ in 0..max_iters {
            if self.pending_rx.len() >= usize::from(QUEUE_SIZE) {
                break;
            }
            let Some(mut chain) = self.queues[3].pop(memory)? else {
                break;
            };
            let mut header = [0u8; 4];
            let mut hdr_read = 0usize;
            let mut write_descs = Vec::new();
            while let Some(desc) = chain.next(memory)? {
                if desc.flags.contains(DescriptorFlags::WRITE) {
                    write_descs.push((desc.address, desc.length as usize));
                } else if hdr_read < 4 {
                    let take = (4 - hdr_read).min(desc.length as usize);
                    memory.read_guest(desc.address, &mut header[hdr_read..hdr_read + take])?;
                    hdr_read += take;
                }
            }
            let status_code = if hdr_read == 4 && u32::from_le_bytes(header) == 1 {
                VIRTIO_SND_S_OK
            } else {
                self.stats.errors = self.stats.errors.saturating_add(1);
                VIRTIO_SND_S_IO_ERR
            };
            let status_desc = write_descs.pop();
            let pcm_len: usize = write_descs
                .iter()
                .map(|(_, l)| (*l).min(MAX_PCM_XFER_BYTES))
                .sum();
            let base = self.next_rx_due.unwrap_or(now).max(now);
            let due = base + period_duration(self.params[1], pcm_len);
            self.next_rx_due = Some(due);
            let mut rx_pins = Vec::new();
            for &(addr, len) in &write_descs {
                if len > 0 {
                    if let Some(pin) = memory.pin_guest(addr, len)? {
                        rx_pins.push(pin);
                    }
                }
            }
            if let Some((addr, len)) = status_desc {
                if len > 0 {
                    if let Some(pin) = memory.pin_guest(addr, len)? {
                        rx_pins.push(pin);
                    }
                }
            }
            self.pending_rx.push_back(PendingRx {
                head: chain.head(),
                write_descs,
                status_desc,
                status_code,
                due,
                _pins: rx_pins,
            });
        }
        self.drain_due_io(memory)
    }
}

impl VirtioDevice for VirtioSound {
    fn device_id(&self) -> u32 {
        VIRTIO_ID_SOUND
    }
    fn device_features(&self) -> u64 {
        features::VIRTIO_F_VERSION_1
    }
    fn queue_count(&self) -> u16 {
        4
    }
    fn queue(&mut self, index: u16) -> Option<&mut VirtQueue> {
        self.queues.get_mut(usize::from(index))
    }
    fn set_driver_features(&mut self, _: u64) -> Result<()> {
        Ok(())
    }
    fn set_status(&mut self, _: u8) -> Result<()> {
        Ok(())
    }
    fn read_config(&self, offset: u32, size: AccessSize) -> Result<u64> {
        let cfg = self.config_bytes();
        let mut out = [0u8; 8];
        for (i, b) in out[..size.bytes() as usize].iter_mut().enumerate() {
            *b = cfg
                .get((offset as usize).saturating_add(i))
                .copied()
                .unwrap_or(0);
        }
        Ok(u64::from_le_bytes(out))
    }
    fn write_config(&mut self, _: u32, _: AccessSize, _: u64) -> Result<()> {
        Err(Error::Device {
            device: "virtio-snd",
            details: "configuration space is read-only".into(),
        })
    }
    fn handle_notify(&mut self, index: u16, memory: &dyn GuestMemory) -> Result<bool> {
        self.sync_control();
        if self.broken || !self.queue(index).is_some_and(|q| q.ready()) {
            return Ok(false);
        }
        let res = match index {
            0 => self
                .process_control(memory)
                .and_then(|ctrl_irq| self.drain_due_io(memory).map(|io_irq| ctrl_irq || io_irq)),
            1 => Ok(false), // eventq awaits future async jack/xrun events
            2 => self.process_tx(memory),
            3 => self.process_rx(memory),
            _ => Ok(false),
        };
        match res {
            Ok(irq) => {
                self.stats_handle.sync_from(self.stats);
                Ok(irq)
            }
            Err(_) => {
                self.stats_handle.sync_from(self.stats);
                self.broken = true;
                Ok(false)
            }
        }
    }
    fn take_needs_reset(&mut self) -> bool {
        self.broken
    }
    fn reset(&mut self) {
        self.backend.shutdown();
        self.states = [StreamState::Idle; STREAM_COUNT as usize];
        self.params = [PcmParams::default(); STREAM_COUNT as usize];
        self.stats = SoundStats::default();
        self.pending_tx.clear();
        self.pending_rx.clear();
        self.next_tx_due = None;
        self.next_rx_due = None;
        self.flush_tx = false;
        self.flush_rx = false;
        self.stats_handle.set_next_due(None);
        self.stats_handle.sync_from(self.stats);
        self.broken = false;
        self.queues = [
            VirtQueue::new(0, QUEUE_SIZE),
            VirtQueue::new(1, QUEUE_SIZE),
            VirtQueue::new(2, QUEUE_SIZE),
            VirtQueue::new(3, QUEUE_SIZE),
        ];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_reports_two_streams_and_chmaps() {
        let dev = VirtioSound::new(Box::new(NullAudioBackend::default()));
        assert_eq!(dev.device_id(), VIRTIO_ID_SOUND);
        assert_eq!(dev.queue_count(), 4);
        assert_eq!(dev.read_config(0, AccessSize::Dword).unwrap(), 0); // jacks
        assert_eq!(dev.read_config(4, AccessSize::Dword).unwrap(), 2); // streams
        assert_eq!(dev.read_config(8, AccessSize::Dword).unwrap(), 2); // chmaps
    }

    #[test]
    fn pcm_info_lifecycle_and_invalid_params() {
        let mut dev = VirtioSound::new(Box::new(NullAudioBackend::default()));
        // PCM_INFO query for streams 0..2
        let mut req = [0u8; 16];
        req[0..4].copy_from_slice(&VIRTIO_SND_R_PCM_INFO.to_le_bytes());
        req[4..8].copy_from_slice(&0u32.to_le_bytes());
        req[8..12].copy_from_slice(&2u32.to_le_bytes());
        req[12..16].copy_from_slice(&32u32.to_le_bytes());
        let resp = dev.handle_control_msg(&req);
        assert_eq!(
            u32::from_le_bytes(resp[0..4].try_into().unwrap()),
            VIRTIO_SND_S_OK
        );
        assert_eq!(resp.len(), 4 + 64);
        assert_eq!(resp[4 + 24], VIRTIO_SND_D_OUTPUT);
        assert_eq!(resp[4 + 32 + 24], VIRTIO_SND_D_INPUT);

        // Reject unsupported sample rate
        let mut bad = [0u8; 24];
        bad[0..4].copy_from_slice(&VIRTIO_SND_R_PCM_SET_PARAMS.to_le_bytes());
        bad[8..12].copy_from_slice(&4096u32.to_le_bytes());
        bad[12..16].copy_from_slice(&1024u32.to_le_bytes());
        bad[20] = 2;
        bad[21] = VIRTIO_SND_PCM_FMT_S16;
        bad[22] = 99;
        let resp = dev.handle_control_msg(&bad);
        assert_eq!(
            u32::from_le_bytes(resp[0..4].try_into().unwrap()),
            VIRTIO_SND_S_NOT_SUPP
        );

        // Valid SET_PARAMS -> PREPARE -> START -> STOP -> RELEASE
        let mut ok_req = bad;
        ok_req[22] = VIRTIO_SND_PCM_RATE_48000;
        assert_eq!(
            u32::from_le_bytes(dev.handle_control_msg(&ok_req)[0..4].try_into().unwrap()),
            VIRTIO_SND_S_OK
        );
        assert_eq!(dev.stream_state(0), Some(StreamState::Configured));

        for (code, expected) in [
            (VIRTIO_SND_R_PCM_PREPARE, StreamState::Prepared),
            (VIRTIO_SND_R_PCM_START, StreamState::Running),
            (VIRTIO_SND_R_PCM_STOP, StreamState::Prepared),
            (VIRTIO_SND_R_PCM_RELEASE, StreamState::Idle),
        ] {
            let mut cmd = [0u8; 8];
            cmd[0..4].copy_from_slice(&code.to_le_bytes());
            assert_eq!(
                u32::from_le_bytes(dev.handle_control_msg(&cmd)[0..4].try_into().unwrap()),
                VIRTIO_SND_S_OK
            );
            assert_eq!(dev.stream_state(0), Some(expected));
        }

        // Reset restores defaults cleanly.
        dev.reset();
        assert_eq!(dev.stats().control_reqs, 0);
        assert_eq!(dev.stream_state(0), Some(StreamState::Idle));
    }

    #[test]
    fn volume_mute_and_null_capture_return_silence() {
        let mut backend = NullAudioBackend::default();
        let mut buf = [0xAAu8; 16];
        assert!(!backend.read_capture(&mut buf));
        assert!(buf.iter().all(|&b| b == 0));
        backend.write_playback(&[1, 2, 3, 4]);
        assert_eq!(backend.recent_playback_len(), 4);
        backend.shutdown();
        assert_eq!(backend.recent_playback_len(), 0);
    }

    struct ProbeBackend {
        mic: bool,
        saw_mic: Vec<bool>,
    }

    impl AudioBackend for ProbeBackend {
        fn set_microphone_enabled(&mut self, enabled: bool) {
            self.mic = enabled;
            self.saw_mic.push(enabled);
        }
        fn read_capture(&mut self, out: &mut [u8]) -> bool {
            if !self.mic {
                out.fill(0);
                return false;
            }
            out.fill(0x22);
            true
        }
    }

    #[test]
    fn live_audio_control_updates_volume_mute_and_mic() {
        let control = AudioControl::new(35, false, false);
        let probe = ProbeBackend {
            mic: false,
            saw_mic: Vec::new(),
        };
        let mut dev = VirtioSound::new_with_control(Box::new(probe), control.clone());
        assert_eq!(dev.control().volume(), 35);
        control.set_volume(120);
        assert_eq!(control.volume(), 100);
        control.set_volume(40);
        control.set_muted(true);
        control.set_microphone_enabled(true);
        assert!(control.microphone_enabled());
        assert!(control.microphone_available().is_none());
        control.set_microphone_available(Some(false));
        assert_eq!(control.microphone_available(), Some(false));
        // Direct sync applies pending control values to the device/backend.
        dev.sync_control();
        assert_eq!(dev.volume, 40);
        assert!(dev.muted);
        assert!(dev.backend.read_capture(&mut [0u8; 4]));
        dev.reset();
        assert!(dev.control().microphone_enabled());
        assert_eq!(dev.volume, 40, "reset keeps user audio preferences");
    }
}
