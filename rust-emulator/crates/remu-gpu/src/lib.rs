//! Graphics device support for the REMU virtual platform.
//!
//! This crate implements the guest-facing part of virtio-gpu (the 2D subset
//! used by Android's DRM/minigbm stack) and a host display backend boundary:
//!
//! ```text
//! guest driver --virtqueue--> Gpu2d --scanout copy--> HostDisplay (trait)
//! ```
//!
//! The host side is a trait so that a headless framebuffer (this crate), a
//! shared-memory window, or a GPU-backed renderer (virgl/gfxstream through a
//! native library) can be plugged in without changing the guest protocol
//! implementation.
//!
//! # Design rules
//!
//! * Guest input is untrusted: every command is length-checked, every
//!   resource id and memory window is validated, and allocations are bounded
//!   by [`Limits`] (per resource, resource count and aggregate bytes).
//! * The command processor is transport independent: it takes command bytes
//!   and a guest memory view, not a virtqueue.
//! * A command that cannot be served is answered with the matching error
//!   response; the device never fabricates success.
//! * Virtual panel configuration ([`DisplayPanel`]) is independent of guest
//!   resources and scanout state; `GET_DISPLAY_INFO` reports the configured
//!   panel, not the presence of guest pixels.
//!
//! # Interface contract
//!
//! ```ignore
//! pub trait HostDisplay {
//!     fn panel(&self) -> DisplayPanel;
//!     fn set_scanout(&mut self, scanout: Scanout);
//!     fn flush(&mut self, rect: Rect, pixels: &[u32]);
//!     fn framebuffer(&self) -> Vec<u32>;
//!     fn scanout(&self) -> Scanout;
//! }
//!
//! pub struct Gpu2d { /* ... */ }
//! impl Gpu2d {
//!     pub fn new(display: Box<dyn HostDisplay>, limits: Limits) -> Self;
//!     pub fn process(&mut self, cmd: &[u8], memory: &dyn GuestMemory) -> Vec<u8>;
//! }
//! ```

mod backend;
#[cfg(feature = "gpu-lab")]
pub mod experimental;
mod protocol;

pub use backend::{
    BackendCapabilities, DisplayPanel, DisplayProfile, DisplayStats, FramebufferDisplay,
    FramebufferHandle, GpuBackendKind, HostDisplay, Limits, PresentationMode, PresentationStats,
    RecordingDisplay, Rect, Scanout, TestDisplay,
};
pub use protocol::{
    commands as protocol_commands, responses as protocol_responses, Error, Gpu2d, GpuStats,
    GpuStatsHandle, GuestMemory, PixelFormat, SliceMemory,
};
