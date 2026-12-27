//! Device models for the remu virtual x86-64 platform.
//!
//! Every device in this crate is platform independent: it consumes only
//! [`remu_core`] value types and never calls an operating-system API. The
//! machine assembly (port dispatch, interrupt routing) lives in `remu-machine`.

#![warn(missing_docs)]
#![deny(unsafe_op_in_unsafe_fn)]

pub mod acpi_pm;
pub mod cmos;
pub mod ioapic;
pub mod misc;
pub mod pic8259;
pub mod pit8254;
pub mod uart16550;
