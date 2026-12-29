//! Conversion of platform failures into structured remu errors.

use remu_core::Error;

/// Converts a `windows` crate error from a WHv call into [`Error::HypervisorCall`].
pub(crate) fn hypervisor_call(operation: &'static str, error: windows::core::Error) -> Error {
    Error::HypervisorCall {
        operation,
        hresult: error.code().0,
        message: error.message(),
    }
}

/// Converts a `windows` crate error from a per-vCPU WHv call.
pub(crate) fn vcpu_call(index: u32, operation: &'static str, error: windows::core::Error) -> Error {
    Error::VirtualCpu {
        index,
        details: format!(
            "{operation} failed with HRESULT 0x{:08X}: {}",
            error.code().0,
            error.message()
        ),
    }
}

/// Builds an error from the calling thread's last Win32 error code.
///
/// # Safety
///
/// Must only be called immediately after a Win32 call that failed and set the
/// last-error value.
pub(crate) unsafe fn last_win32_error(operation: &'static str) -> Error {
    // SAFETY: the caller guarantees this runs directly after the failing call;
    // GetLastError has no other preconditions.
    let code = unsafe { windows::Win32::Foundation::GetLastError() };
    Error::Backend {
        backend: "whpx",
        details: format!("{operation} failed with Win32 error {}", code.0),
    }
}
