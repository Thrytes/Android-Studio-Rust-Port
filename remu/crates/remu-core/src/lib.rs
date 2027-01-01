//! `remu-core` - the platform-independent foundation of the remu Android emulator.
//!
//! This crate contains no Windows, Linux or macOS specific code. It defines:
//!
//! - the public value types shared by hypervisor backends and front-ends
//!   (guest addresses, memory regions, VM exits, register values),
//! - the hypervisor abstraction implemented by backends such as `remu-whpx`,
//! - host CPU capability detection,
//! - the x86-64 smoke-test guest and its runner.
//!
//! The crate is deliberately GUI-free so it can be embedded in an IDE, a CLI or a
//! headless service without dragging in a user interface.

#![warn(missing_docs)]
#![deny(unsafe_op_in_unsafe_fn)]

pub mod address;
pub mod dma;
pub mod error;
pub mod exit;
pub mod guest_x86_64;
pub mod host;
pub mod hypervisor;
pub mod input;
pub mod mmio;
pub mod register;
pub mod smoke;
pub mod snapshot;

pub use address::{GuestAddress, MemoryFlags, MemoryRegion};
pub use dma::{DmaPin, DmaRegistry, ReclaimGuard, SparseAccessKind, DMA_PAGE_SIZE};
pub use error::{Error, Result};
pub use exit::{AccessSize, ExitReason, IoDirection, MemoryAccessType};
pub use hypervisor::{
    Hypervisor, HypervisorInfo, InterruptRequest, MmioDispatcher, RunHandle, VirtualCpu,
    VirtualMachine, VmConfig,
};
pub use mmio::{MmioDevice, MmioWindow};
pub use register::{
    RegisterAssignment, RegisterName, RegisterValue, SegmentRegister, TableRegister,
};
