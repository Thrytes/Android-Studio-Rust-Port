//! Structured error type shared by the emulator and its hypervisor backends.

use crate::address::GuestAddress;

/// Result alias used throughout the emulator.
pub type Result<T> = core::result::Result<T, Error>;

/// Errors produced by the emulator engine or a hypervisor backend.
///
/// Errors are values, never panics: every fallible operation in the public surface
/// returns this type. The enum is `#[non_exhaustive]` so that new variants can be added
/// without breaking downstream matches.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// A configuration value was invalid (bad alignment, zero size, ...).
    #[error("invalid configuration: {0}")]
    InvalidConfig(String),

    /// An operation was requested in a state that does not allow it.
    #[error("invalid state: {0}")]
    InvalidState(String),

    /// The selected hypervisor backend cannot be used on this host.
    #[error("hypervisor `{backend}` is not available: {details}")]
    HypervisorUnavailable {
        /// Backend identifier, for example `whpx`.
        backend: &'static str,
        /// Human-readable explanation and remediation hints.
        details: String,
    },

    /// The host does not provide the features needed for hardware virtualization.
    #[error("host does not support hardware virtualization: {details}")]
    UnsupportedHost {
        /// What is missing and how it was detected.
        details: String,
    },

    /// A call into the platform hypervisor API failed.
    #[error("{operation} failed with HRESULT 0x{hresult:08X}: {message}")]
    HypervisorCall {
        /// Hypervisor operation that failed, for example `WHvCreatePartition`.
        operation: &'static str,
        /// Raw platform status code (an HRESULT on Windows).
        hresult: i32,
        /// Platform-provided message.
        message: String,
    },

    /// Guest memory was accessed outside any mapped region.
    #[error("guest physical range {gpa} (+{size:#x} bytes) is not mapped")]
    UnmappedGuestMemory {
        /// First address of the access.
        gpa: GuestAddress,
        /// Number of bytes requested.
        size: u64,
    },

    /// A guest memory mapping overlaps an existing one.
    #[error("guest physical range {gpa} (+{size:#x} bytes) overlaps an existing mapping")]
    MemoryOverlap {
        /// First address of the attempted mapping.
        gpa: GuestAddress,
        /// Size of the attempted mapping.
        size: u64,
    },

    /// Copying between host and guest memory failed.
    #[error("guest memory access at {gpa} ({size} bytes) failed: {details}")]
    GuestMemoryAccess {
        /// First address of the access.
        gpa: GuestAddress,
        /// Number of bytes requested.
        size: u64,
        /// What went wrong.
        details: String,
    },

    /// A virtual CPU operation failed.
    #[error("virtual CPU {index}: {details}")]
    VirtualCpu {
        /// Processor index inside the VM.
        index: u32,
        /// What went wrong.
        details: String,
    },

    /// The guest produced an exit the engine does not know how to handle.
    #[error("unexpected VM exit: {details}")]
    UnexpectedExit {
        /// Structured description of the exit.
        details: String,
    },

    /// The guest kept running without reaching a stopping condition.
    #[error("guest did not stop within the step limit of {limit} exits")]
    StepLimitExceeded {
        /// Maximum number of exits the engine was allowed to process.
        limit: u32,
    },

    /// A resource is still in use and cannot be released yet.
    #[error("resource `{resource}` is busy: {details}")]
    ResourceBusy {
        /// Resource name.
        resource: &'static str,
        /// Which handles still keep it alive.
        details: String,
    },

    /// A backend-specific failure that does not fit the other variants.
    #[error("backend `{backend}` failed: {details}")]
    Backend {
        /// Backend identifier.
        backend: &'static str,
        /// What went wrong.
        details: String,
    },

    /// A virtual device rejected or failed an operation.
    #[error("device `{device}`: {details}")]
    Device {
        /// Device name, for example `uart16550`.
        device: &'static str,
        /// What went wrong.
        details: String,
    },
}

impl Error {
    /// Convenience constructor for [`Error::InvalidConfig`].
    pub fn invalid_config(message: impl Into<String>) -> Self {
        Self::InvalidConfig(message.into())
    }

    /// Convenience constructor for [`Error::UnexpectedExit`].
    pub fn unexpected_exit(details: impl Into<String>) -> Self {
        Self::UnexpectedExit {
            details: details.into(),
        }
    }
}
