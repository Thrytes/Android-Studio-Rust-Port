//! Boot image parsing and boot-parameter construction.
//!
//! - [`linux`] implements the x86-64 Linux boot protocol (bzImage, boot
//!   parameters, e820).
//! - [`android`] implements validated parsing of Android boot/vendor_boot
//!   images.
//! - [`bootconfig`] implements validated Linux/Android bootconfig parsing,
//!   conflict checking, and initrd trailer handling.
//!
//! Every input is treated as untrusted: magic values are checked, offsets and
//! sizes are validated with checked arithmetic, and slices are bounds-checked
//! before use.

#![warn(missing_docs)]
#![deny(unsafe_op_in_unsafe_fn)]

pub mod android;
pub mod bootconfig;
pub mod linux;
