//! Windows Hypervisor Platform (WHPX) backend for the remu Android emulator.
//!
//! The backend is a thin, safe Rust layer over `WinHvPlatform.dll`. It implements
//! the [`remu_core::hypervisor`] traits and contains every platform-specific detail
//! (HRESULTs, `VirtualAlloc`, partition handles, register names); `remu-core` and
//! front-ends stay platform independent.
//!
//! # Host requirement
//!
//! WHPX needs the "Windows Hypervisor Platform" optional feature and a CPU with
//! AMD-V/VT-x enabled in firmware. The backend detects availability but never
//! changes host settings.
//!
//! On non-Windows hosts this crate compiles to an empty library.

#![cfg(windows)]
#![warn(missing_docs)]
#![deny(unsafe_op_in_unsafe_fn)]

mod convert;
mod error;
mod hypervisor;
mod memory;
mod vm;

pub use hypervisor::{ProcessorVendor, WhpxHypervisor, WhpxInfo};
pub use vm::{LiveWhpxAperture, VpWorker, WhpxVcpu, WhpxVm};

#[cfg(feature = "gpu-lab")]
pub use vm::gpu::GpuPartition;
