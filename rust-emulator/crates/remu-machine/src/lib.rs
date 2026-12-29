//! Virtual machine assembly and boot runtime.
//!
//! The machine wires a hypervisor backend ([`remu_core::hypervisor`]) to the
//! x86 virtual platform (devices from `remu-devices`), loads a Linux kernel
//! (parsing from `remu-boot`) and runs the guest until it powers off, faults or
//! times out.
//!
//! It is GUI-free and backend-agnostic: the CLI decides which hypervisor to
//! use and the machine only sees the public traits.

#![warn(missing_docs)]
#![deny(unsafe_op_in_unsafe_fn)]

pub mod acpi;
pub mod boot;
pub mod machine;
pub mod mmu;
pub mod platform;
