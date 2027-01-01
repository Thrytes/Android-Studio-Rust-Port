//! WHPX capability detection and the [`Hypervisor`] implementation.

use core::{ffi::c_void, mem::size_of};

use remu_core::{
    error::Error,
    hypervisor::{Hypervisor, HypervisorInfo, VirtualMachine, VmConfig},
    Result,
};
use windows::Win32::System::Hypervisor::*;

use crate::{error::hypervisor_call, vm::WhpxVm};

/// Remediation text shown when WHPX is not available.
const WHPX_UNAVAILABLE_HINT: &str = "The Windows Hypervisor Platform (WHPX) is not enabled. \
Enable the \"Windows Hypervisor Platform\" optional feature in Windows, make sure AMD-V/VT-x \
is enabled in firmware, then reboot. The emulator never changes host settings itself.";

/// Processor vendor reported by WHPX.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProcessorVendor {
    /// AMD.
    Amd,
    /// Intel.
    Intel,
    /// Hygon.
    Hygon,
    /// A vendor this version does not know.
    Unknown(i32),
}

impl ProcessorVendor {
    fn from_raw(value: i32) -> Self {
        if value == WHvProcessorVendorAmd.0 {
            Self::Amd
        } else if value == WHvProcessorVendorIntel.0 {
            Self::Intel
        } else if value == WHvProcessorVendorHygon.0 {
            Self::Hygon
        } else {
            Self::Unknown(value)
        }
    }

    /// Human-readable vendor name.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Amd => "AMD",
            Self::Intel => "Intel",
            Self::Hygon => "Hygon",
            Self::Unknown(_) => "unknown",
        }
    }
}

/// Detailed WHPX capability information.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WhpxInfo {
    /// Whether WHPX can be used to create partitions.
    pub available: bool,
    /// Human-readable status, including remediation hints when unavailable.
    pub details: String,
    /// Processor vendor reported by the hypervisor.
    pub processor_vendor: Option<ProcessorVendor>,
    /// Raw `WHV_PROCESSOR_FEATURES` bitfield.
    pub processor_features: Option<u64>,
    /// Raw `WHV_EXTENDED_VM_EXITS` bitfield of supported optional exits.
    pub extended_vm_exits: Option<u64>,
    /// Cache-line flush size reported by WHPX.
    pub cl_flush_size: Option<u8>,
}

impl WhpxInfo {
    /// Projects the detailed report onto the backend-neutral summary.
    pub fn core_info(&self) -> HypervisorInfo {
        HypervisorInfo {
            backend: "whpx",
            available: self.available,
            details: self.details.clone(),
        }
    }
}

/// Windows Hypervisor Platform backend.
#[derive(Clone, Copy, Debug, Default)]
pub struct WhpxHypervisor;

impl WhpxHypervisor {
    /// Creates the backend handle.
    pub fn new() -> Self {
        Self
    }

    /// TSC frequency in kHz for partitions without a clock override.
    /// Linux can use this when early PIT calibration is unreliable.
    pub fn processor_clock_khz(&self) -> Result<u32> {
        let hz = query_capability(
            WHvCapabilityCodeProcessorClockFrequency,
            size_of::<u64>() as u32,
        )
        .map_err(|e| hypervisor_call("WHvGetCapability(ProcessorClockFrequency)", e))?;
        u32::try_from(hz / 1000)
            .ok()
            .filter(|&khz| khz != 0)
            .ok_or_else(|| Error::InvalidState(format!("invalid WHPX processor clock {hz} Hz")))
    }

    /// Probes WHPX and returns detailed capability information.
    ///
    /// This is a read-only operation: it never changes host settings.
    pub fn probe_detailed(&self) -> WhpxInfo {
        let present =
            match query_capability(WHvCapabilityCodeHypervisorPresent, size_of::<u32>() as u32) {
                Ok(value) => value != 0,
                Err(error) => {
                    return WhpxInfo {
                        available: false,
                        details: format!(
                            "WinHvPlatform is not usable: {}",
                            hypervisor_call("WHvGetCapability(HypervisorPresent)", error)
                        ),
                        processor_vendor: None,
                        processor_features: None,
                        extended_vm_exits: None,
                        cl_flush_size: None,
                    };
                }
            };

        if !present {
            return WhpxInfo {
                available: false,
                details: WHPX_UNAVAILABLE_HINT.to_owned(),
                processor_vendor: None,
                processor_features: None,
                extended_vm_exits: None,
                cl_flush_size: None,
            };
        }

        WhpxInfo {
            available: true,
            details: "Windows Hypervisor Platform is present and usable".to_owned(),
            processor_vendor: query_capability(WHvCapabilityCodeProcessorVendor, 4)
                .ok()
                .map(|value| ProcessorVendor::from_raw(value as i32)),
            processor_features: query_capability(WHvCapabilityCodeProcessorFeatures, 8).ok(),
            extended_vm_exits: query_capability(WHvCapabilityCodeExtendedVmExits, 8).ok(),
            cl_flush_size: query_capability(WHvCapabilityCodeProcessorClFlushSize, 1)
                .ok()
                .map(|value| value as u8),
        }
    }
}

impl Hypervisor for WhpxHypervisor {
    fn name(&self) -> &'static str {
        "whpx"
    }

    fn probe(&self) -> HypervisorInfo {
        self.probe_detailed().core_info()
    }

    fn create_vm(&self, config: &VmConfig) -> Result<Box<dyn VirtualMachine>> {
        let info = self.probe_detailed();
        if !info.available {
            return Err(Error::HypervisorUnavailable {
                backend: "whpx",
                details: info.details,
            });
        }
        Ok(Box::new(WhpxVm::new(config)?))
    }
}

/// Queries one WHPX capability into an 8-byte zeroed buffer.
///
/// `size` must be the size of the capability's member in `WHV_CAPABILITY`.
fn query_capability(code: WHV_CAPABILITY_CODE, size: u32) -> windows::core::Result<u64> {
    let mut raw = 0u64;
    let mut written = 0u32;
    // SAFETY: `raw` provides 8 bytes of aligned, writable storage and `size` is
    // at most 8; WHPX writes exactly `size` bytes on success.
    unsafe {
        WHvGetCapability(
            code,
            (&mut raw as *mut u64).cast::<c_void>(),
            size,
            Some(&mut written),
        )
    }?;
    Ok(raw)
}
