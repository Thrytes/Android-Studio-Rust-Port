//! Lightweight Windows host audio backend using `winmm` (`waveOut`/`waveIn`).
//!
//! Uses a bounded ring of fixed-size period buffers with zero background
//! polling threads: playback submits prepared headers to the Windows default
//! output device as guest TX buffers arrive, and capture is opt-in (returns
//! silence unless `--microphone` is explicitly enabled).

#![cfg(windows)]

use std::mem::size_of;
use std::ptr::null_mut;

use remu_virtio::snd::{AudioBackend, AudioControl, PcmParams};
use windows::Win32::Media::Audio::{
    waveInAddBuffer, waveInClose, waveInOpen, waveInPrepareHeader, waveInReset, waveInStart,
    waveInStop, waveInUnprepareHeader, waveOutClose, waveOutOpen, waveOutPrepareHeader,
    waveOutReset, waveOutUnprepareHeader, waveOutWrite, CALLBACK_NULL, HWAVEIN, HWAVEOUT,
    WAVEFORMATEX, WAVEHDR, WAVE_FORMAT_PCM, WAVE_MAPPER, WHDR_DONE, WHDR_PREPARED,
};

const OUT_BUFFERS: usize = 8;
const OUT_BUFFER_BYTES: usize = 16 * 1024;
const IN_BUFFERS: usize = 4;
const IN_BUFFER_BYTES: usize = 8 * 1024;
const IN_PENDING_CAP: usize = IN_BUFFERS * IN_BUFFER_BYTES;

struct OutSlot {
    hdr: Box<WAVEHDR>,
    buf: Box<[u8; OUT_BUFFER_BYTES]>,
    prepared: bool,
}

struct InSlot {
    hdr: Box<WAVEHDR>,
    buf: Box<[u8; IN_BUFFER_BYTES]>,
    prepared: bool,
    queued: bool,
}

/// Windows default-device audio backend for `virtio-snd`.
pub struct WindowsAudioBackend {
    control: AudioControl,
    mic_enabled: bool,
    capture_active: bool,
    h_out: Option<HWAVEOUT>,
    out_params: PcmParams,
    out_slots: Vec<OutSlot>,
    next_slot: usize,
    h_in: Option<HWAVEIN>,
    in_params: PcmParams,
    in_slots: Vec<InSlot>,
    next_in_slot: usize,
    in_pending: Vec<u8>,
}

// SAFETY: `HWAVEOUT` / `HWAVEIN` handles are owned exclusively by this struct
// and are accessed only through `&mut self` (single VM worker thread).
unsafe impl Send for WindowsAudioBackend {}

impl WindowsAudioBackend {
    /// Creates a new Windows audio backend. Microphone capture stays disabled
    /// unless `allow_mic` is `true`. Volume scaling is applied upstream in
    /// `VirtioSound`.
    #[cfg(test)]
    pub fn new(allow_mic: bool, volume: u8) -> Self {
        Self::with_control(AudioControl::new(volume, false, allow_mic))
    }

    /// Creates a Windows audio backend driven by a shared live [`AudioControl`]
    /// handle so microphone opt-in and permission state can change at runtime.
    pub fn with_control(control: AudioControl) -> Self {
        let mic_enabled = control.microphone_enabled();
        let mut out_slots = Vec::with_capacity(OUT_BUFFERS);
        for _ in 0..OUT_BUFFERS {
            out_slots.push(OutSlot {
                hdr: Box::new(WAVEHDR::default()),
                buf: Box::new([0u8; OUT_BUFFER_BYTES]),
                prepared: false,
            });
        }
        let mut in_slots = Vec::with_capacity(IN_BUFFERS);
        for _ in 0..IN_BUFFERS {
            in_slots.push(InSlot {
                hdr: Box::new(WAVEHDR::default()),
                buf: Box::new([0u8; IN_BUFFER_BYTES]),
                prepared: false,
                queued: false,
            });
        }
        Self {
            control,
            mic_enabled,
            capture_active: false,
            h_out: None,
            out_params: PcmParams::default(),
            out_slots,
            next_slot: 0,
            h_in: None,
            in_params: PcmParams::default(),
            in_slots,
            next_in_slot: 0,
            in_pending: Vec::new(),
        }
    }

    fn sync_mic_state(&mut self) {
        let enabled = self.control.microphone_enabled();
        if enabled == self.mic_enabled {
            return;
        }
        self.mic_enabled = enabled;
        if !enabled {
            self.close_in();
        } else if self.capture_active {
            self.open_in();
            if let Some(h) = self.h_in {
                // SAFETY: starting capture on an owned `HWAVEIN`.
                let _ = unsafe { waveInStart(h) };
            }
        }
    }

    fn build_format(params: PcmParams) -> WAVEFORMATEX {
        let channels = u16::from(params.channels.clamp(1, 2));
        let block_align = channels * 2;
        WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_PCM as u16,
            nChannels: channels,
            nSamplesPerSec: params.sample_rate,
            nAvgBytesPerSec: params.sample_rate.saturating_mul(u32::from(block_align)),
            nBlockAlign: block_align,
            wBitsPerSample: 16,
            cbSize: 0,
        }
    }

    fn close_out(&mut self) {
        if let Some(h) = self.h_out.take() {
            // SAFETY: draining and closing an owned `HWAVEOUT`.
            unsafe {
                let _ = waveOutReset(h);
                for slot in &mut self.out_slots {
                    if slot.prepared {
                        let _ = waveOutUnprepareHeader(
                            h,
                            slot.hdr.as_mut(),
                            size_of::<WAVEHDR>() as u32,
                        );
                        slot.prepared = false;
                    }
                }
                let _ = waveOutClose(h);
            }
        }
    }

    fn close_in(&mut self) {
        if let Some(h) = self.h_in.take() {
            // SAFETY: stopping and closing an owned `HWAVEIN`.
            unsafe {
                let _ = waveInStop(h);
                let _ = waveInReset(h);
                for slot in &mut self.in_slots {
                    if slot.prepared {
                        let _ = waveInUnprepareHeader(
                            h,
                            slot.hdr.as_mut(),
                            size_of::<WAVEHDR>() as u32,
                        );
                        slot.prepared = false;
                        slot.queued = false;
                    }
                }
                let _ = waveInClose(h);
            }
        }
        self.next_in_slot = 0;
        self.in_pending.clear();
    }

    fn open_out(&mut self) {
        self.close_out();
        let fmt = Self::build_format(self.out_params);
        let mut h = HWAVEOUT(null_mut());
        // SAFETY: opening the Windows default output device with `CALLBACK_NULL`.
        let res =
            unsafe { waveOutOpen(Some(&mut h), WAVE_MAPPER, &fmt, None, None, CALLBACK_NULL) };
        if res == 0 && !h.0.is_null() {
            self.h_out = Some(h);
            self.next_slot = 0;
        }
    }

    fn open_in(&mut self) {
        self.close_in();
        if !self.mic_enabled {
            self.control.set_microphone_available(None);
            return;
        }
        let fmt = Self::build_format(self.in_params);
        let mut h = HWAVEIN(null_mut());
        // SAFETY: opening the Windows default input device with `CALLBACK_NULL`
        // only while the user explicitly opted into microphone capture; this
        // also surfaces Windows privacy permission denial as an open failure.
        let res = unsafe { waveInOpen(Some(&mut h), WAVE_MAPPER, &fmt, None, None, CALLBACK_NULL) };
        if res != 0 || h.0.is_null() {
            self.control.set_microphone_available(Some(false));
            return;
        }
        let mut queued_count = 0usize;
        for slot in &mut self.in_slots {
            slot.hdr.lpData = windows::core::PSTR(slot.buf.as_mut_ptr());
            slot.hdr.dwBufferLength = IN_BUFFER_BYTES as u32;
            slot.hdr.dwBytesRecorded = 0;
            slot.hdr.dwFlags = 0;
            // SAFETY: `slot.buf` and `slot.hdr` remain pinned inside `Box` until reset/unprepare.
            unsafe {
                if waveInPrepareHeader(h, slot.hdr.as_mut(), size_of::<WAVEHDR>() as u32) == 0 {
                    slot.prepared = true;
                    if waveInAddBuffer(h, slot.hdr.as_mut(), size_of::<WAVEHDR>() as u32) == 0 {
                        slot.queued = true;
                        queued_count += 1;
                    } else {
                        let _ = waveInUnprepareHeader(
                            h,
                            slot.hdr.as_mut(),
                            size_of::<WAVEHDR>() as u32,
                        );
                        slot.prepared = false;
                    }
                }
            }
        }
        if queued_count > 0 {
            self.control.set_microphone_available(Some(true));
            self.next_in_slot = 0;
            self.h_in = Some(h);
        } else {
            self.control.set_microphone_available(Some(false));
            // SAFETY: no queued buffers; safe to close immediately.
            unsafe {
                let _ = waveInClose(h);
            }
        }
    }

    fn drain_completed_capture(&mut self) {
        let Some(h) = self.h_in else {
            return;
        };
        for _ in 0..IN_BUFFERS {
            let idx = self.next_in_slot;
            let slot = &mut self.in_slots[idx];
            if !slot.prepared || !slot.queued || slot.hdr.dwFlags & WHDR_DONE == 0 {
                break;
            }
            let recorded = (slot.hdr.dwBytesRecorded as usize).min(IN_BUFFER_BYTES);
            // SAFETY: buffer completed (`WHDR_DONE`); unprepare before reading and requeuing.
            unsafe {
                let _ = waveInUnprepareHeader(h, slot.hdr.as_mut(), size_of::<WAVEHDR>() as u32);
            }
            slot.prepared = false;
            slot.queued = false;
            if recorded > 0 {
                let overflow = self
                    .in_pending
                    .len()
                    .saturating_add(recorded)
                    .saturating_sub(IN_PENDING_CAP);
                if overflow > 0 {
                    let drop_len = overflow.min(self.in_pending.len());
                    self.in_pending.drain(..drop_len);
                }
                self.in_pending.extend_from_slice(&slot.buf[..recorded]);
            }
            slot.hdr.lpData = windows::core::PSTR(slot.buf.as_mut_ptr());
            slot.hdr.dwBufferLength = IN_BUFFER_BYTES as u32;
            slot.hdr.dwBytesRecorded = 0;
            slot.hdr.dwFlags = 0;
            // SAFETY: `slot.buf` and `slot.hdr` remain pinned inside `Box`.
            unsafe {
                if waveInPrepareHeader(h, slot.hdr.as_mut(), size_of::<WAVEHDR>() as u32) == 0 {
                    slot.prepared = true;
                    if waveInAddBuffer(h, slot.hdr.as_mut(), size_of::<WAVEHDR>() as u32) == 0 {
                        slot.queued = true;
                    } else {
                        let _ = waveInUnprepareHeader(
                            h,
                            slot.hdr.as_mut(),
                            size_of::<WAVEHDR>() as u32,
                        );
                        slot.prepared = false;
                    }
                }
            }
            self.next_in_slot = (idx + 1) % IN_BUFFERS;
        }
    }
}

impl AudioBackend for WindowsAudioBackend {
    fn set_microphone_enabled(&mut self, _enabled: bool) {
        self.sync_mic_state();
    }

    fn set_params(&mut self, stream_id: u32, params: PcmParams) {
        self.sync_mic_state();
        if stream_id == 0 {
            self.out_params = params;
        } else {
            self.in_params = params;
        }
    }

    fn prepare(&mut self, stream_id: u32) {
        self.sync_mic_state();
        if stream_id == 0 {
            self.open_out();
        } else if self.mic_enabled {
            self.open_in();
        }
    }

    fn start(&mut self, stream_id: u32) {
        self.sync_mic_state();
        if stream_id == 0 {
            if self.h_out.is_none() {
                self.open_out();
            }
        } else {
            self.capture_active = true;
            if !self.mic_enabled {
                return;
            }
            if self.h_in.is_none() {
                self.open_in();
            }
            if let Some(h) = self.h_in {
                // SAFETY: starting capture on an owned `HWAVEIN`.
                let _ = unsafe { waveInStart(h) };
            }
        }
    }

    fn stop(&mut self, stream_id: u32) {
        if stream_id == 0 {
            if let Some(h) = self.h_out {
                // SAFETY: resetting output device cleanly.
                let _ = unsafe { waveOutReset(h) };
            }
        } else {
            self.capture_active = false;
            if let Some(h) = self.h_in {
                // SAFETY: stopping capture on an owned `HWAVEIN`.
                let _ = unsafe { waveInStop(h) };
            }
        }
    }

    fn release(&mut self, stream_id: u32) {
        if stream_id == 0 {
            self.close_out();
        } else {
            self.capture_active = false;
            self.close_in();
        }
    }

    fn write_playback(&mut self, pcm: &[u8]) {
        if pcm.is_empty() {
            return;
        }
        if self.h_out.is_none() {
            self.open_out();
        }
        let Some(h) = self.h_out else {
            return;
        };
        let slot = &mut self.out_slots[self.next_slot];
        self.next_slot = (self.next_slot + 1) % OUT_BUFFERS;

        // SAFETY: unprepare previous completed buffer if still prepared.
        unsafe {
            if slot.prepared
                && (slot.hdr.dwFlags & WHDR_DONE != 0 || slot.hdr.dwFlags & WHDR_PREPARED != 0)
            {
                if slot.hdr.dwFlags & WHDR_DONE == 0 {
                    // Ring is full; drop oldest overflow gracefully rather than blocking VM.
                    return;
                }
                let _ = waveOutUnprepareHeader(h, slot.hdr.as_mut(), size_of::<WAVEHDR>() as u32);
                slot.prepared = false;
            }
        }
        let len = pcm.len().min(OUT_BUFFER_BYTES);
        slot.buf[..len].copy_from_slice(&pcm[..len]);
        slot.hdr.lpData = windows::core::PSTR(slot.buf.as_mut_ptr());
        slot.hdr.dwBufferLength = len as u32;
        slot.hdr.dwFlags = 0;
        // SAFETY: `slot.buf` and `slot.hdr` remain pinned inside `Box` until reset/unprepare.
        unsafe {
            if waveOutPrepareHeader(h, slot.hdr.as_mut(), size_of::<WAVEHDR>() as u32) == 0 {
                slot.prepared = true;
                let _ = waveOutWrite(h, slot.hdr.as_mut(), size_of::<WAVEHDR>() as u32);
            }
        }
    }

    fn read_capture(&mut self, out: &mut [u8]) -> bool {
        self.sync_mic_state();
        if !self.mic_enabled || out.is_empty() {
            out.fill(0);
            return false;
        }
        self.drain_completed_capture();
        if self.in_pending.is_empty() {
            out.fill(0);
            return false;
        }
        let n = self.in_pending.len().min(out.len());
        out[..n].copy_from_slice(&self.in_pending[..n]);
        if n < out.len() {
            out[n..].fill(0);
        }
        self.in_pending.drain(..n);
        true
    }

    fn shutdown(&mut self) {
        self.capture_active = false;
        self.close_out();
        self.close_in();
    }
}

impl Drop for WindowsAudioBackend {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disabled_mic_stays_silent_and_does_not_open_input() {
        let mut backend = WindowsAudioBackend::new(false, 150);
        backend.set_params(1, PcmParams::default());
        backend.prepare(1);
        backend.start(1);
        assert!(backend.h_in.is_none());
        let mut buf = [0xAAu8; 64];
        assert!(!backend.read_capture(&mut buf));
        assert!(buf.iter().all(|&b| b == 0));
        backend.release(1);
    }

    #[test]
    fn runtime_mic_opt_in_controls_capture_without_opening_until_capture() {
        let control = AudioControl::new(70, false, false);
        let mut backend = WindowsAudioBackend::with_control(control.clone());
        assert!(!backend.mic_enabled);
        control.set_microphone_enabled(true);
        backend.set_microphone_enabled(true);
        assert!(backend.mic_enabled);
        assert!(backend.h_in.is_none());
        // Disabling releases any capture state and returns silence immediately.
        control.set_microphone_enabled(false);
        backend.set_microphone_enabled(false);
        assert!(!backend.mic_enabled);
        assert!(backend.h_in.is_none());
        let mut buf = [0x55u8; 32];
        assert!(!backend.read_capture(&mut buf));
        assert!(buf.iter().all(|&b| b == 0));
    }

    #[test]
    fn build_format_sets_pcm16_fields() {
        let fmt = WindowsAudioBackend::build_format(PcmParams {
            sample_rate: 48_000,
            channels: 2,
            ..PcmParams::default()
        });
        assert_eq!({ fmt.wFormatTag }, WAVE_FORMAT_PCM as u16);
        assert_eq!({ fmt.nChannels }, 2);
        assert_eq!({ fmt.nSamplesPerSec }, 48_000);
        assert_eq!({ fmt.wBitsPerSample }, 16);
        assert_eq!({ fmt.nBlockAlign }, 4);
        assert_eq!({ fmt.nAvgBytesPerSec }, 192_000);
    }

    #[test]
    fn read_capture_drains_pending_pcm_and_zero_pads_tail() {
        let mut backend = WindowsAudioBackend::new(true, 80);
        backend.in_pending.extend_from_slice(&[1, 2, 3, 4]);
        let mut buf = [0xFFu8; 8];
        assert!(backend.read_capture(&mut buf));
        assert_eq!(buf, [1, 2, 3, 4, 0, 0, 0, 0]);
        assert!(backend.in_pending.is_empty());
        assert!(!backend.read_capture(&mut buf));
        assert!(buf.iter().all(|&b| b == 0));
    }
}
