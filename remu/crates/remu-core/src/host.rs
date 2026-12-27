//! Host CPU capability detection.
//!
//! Everything here is read-only: the emulator never changes firmware settings,
//! Windows features or privileges on its own.

use core::fmt;

/// Whether the host CPU exposes hardware-virtualization extensions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HardwareVirtualization {
    /// `VMX` (Intel) or `SVM` (AMD) is visible to this process.
    Supported,
    /// The CPUID bits are zero and no hypervisor is present, so the feature is
    /// absent or disabled in firmware.
    NotSupported,
    /// A hypervisor is already running and the `VMX`/`SVM` bits are masked.
    /// Hardware virtualization may still be usable through the hypervisor's
    /// platform API (WHPX, KVM, ...).
    HiddenByHypervisor,
}

impl fmt::Display for HardwareVirtualization {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Supported => "supported (VMX/SVM visible)",
            Self::NotSupported => "not supported (VMX/SVM absent)",
            Self::HiddenByHypervisor => "hidden by a running hypervisor",
        })
    }
}

/// CPU features relevant to the virtualization foundation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CpuFeatures {
    /// A hypervisor (Hyper-V, KVM, VirtualBox, ...) is already running.
    pub hypervisor_present: bool,
    /// Hardware-virtualization extension state.
    pub hardware_virtualization: Option<HardwareVirtualization>,
    /// Second-level address translation, when it can be determined from CPUID.
    ///
    /// `None` means the information is not exposed to user mode on this CPU
    /// (Intel EPT is reported through an MSR that user mode cannot read).
    pub slat: Option<bool>,
    /// 64-bit long mode.
    pub long_mode: bool,
    /// SSE2, required by the x86-64 baseline.
    pub sse2: bool,
    /// AVX.
    pub avx: bool,
    /// AVX2.
    pub avx2: bool,
}

/// Information about the host CPU.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CpuInfo {
    /// CPUID vendor string, for example `AuthenticAMD`.
    pub vendor: String,
    /// CPU brand string when the CPU exposes one.
    pub brand: String,
    /// Displayed family.
    pub family: u32,
    /// Displayed model.
    pub model: u32,
    /// Stepping.
    pub stepping: u32,
    /// Logical processors available to this process.
    pub logical_processors: u32,
    /// Relevant feature bits.
    pub features: CpuFeatures,
}

impl Default for CpuInfo {
    fn default() -> Self {
        Self {
            vendor: "unknown".to_owned(),
            brand: "unknown".to_owned(),
            family: 0,
            model: 0,
            stepping: 0,
            logical_processors: 1,
            features: CpuFeatures::default(),
        }
    }
}

impl CpuInfo {
    /// Short one-line description, for example
    /// `AuthenticAMD AMD Ryzen AI 9 HX 370 (family 26 model 36 stepping 0)`.
    pub fn summary(&self) -> String {
        format!(
            "{} {} (family {} model {} stepping {})",
            self.vendor, self.brand, self.family, self.model, self.stepping
        )
    }
}

/// Detects host CPU information.
///
/// On non-x86-64 hosts this returns [`CpuInfo::default`] with the architecture
/// name in the vendor field; the initial development phases target x86-64 only.
pub fn detect_cpu_info() -> CpuInfo {
    #[cfg(target_arch = "x86_64")]
    {
        x86_64::detect()
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        CpuInfo {
            vendor: std::env::consts::ARCH.to_owned(),
            logical_processors: available_logical_processors(),
            ..CpuInfo::default()
        }
    }
}

fn available_logical_processors() -> u32 {
    std::thread::available_parallelism()
        .map(|count| u32::try_from(count.get()).unwrap_or(u32::MAX))
        .unwrap_or(1)
}

#[cfg(target_arch = "x86_64")]
mod x86_64 {
    use super::{available_logical_processors, CpuFeatures, CpuInfo, HardwareVirtualization};

    const LEAF_FEATURES: u32 = 0x0000_0001;
    const LEAF_VENDOR: u32 = 0;
    const LEAF_EXTENDED_MAX: u32 = 0x8000_0000;
    const LEAF_EXTENDED_FEATURES: u32 = 0x8000_0001;
    const LEAF_EXTENDED_BRAND_0: u32 = 0x8000_0002;
    const LEAF_EXTENDED_BRAND_1: u32 = 0x8000_0003;
    const LEAF_EXTENDED_BRAND_2: u32 = 0x8000_0004;
    const LEAF_EXTENDED_SVM_FEATURES: u32 = 0x8000_000A;
    const LEAF_STRUCTURED_FEATURES: u32 = 0x7;

    /// Runs CPUID for one leaf.
    ///
    /// CPUID is unconditionally available on every x86-64 processor, and the
    /// intrinsic is safe on this target.
    fn cpuid(leaf: u32) -> (u32, u32, u32, u32) {
        let result = core::arch::x86_64::__cpuid(leaf);
        (result.eax, result.ebx, result.ecx, result.edx)
    }

    /// Runs CPUID for one leaf and subleaf.
    ///
    /// CPUID is unconditionally available on every x86-64 processor, and the
    /// intrinsic is safe on this target.
    fn cpuid_count(leaf: u32, subleaf: u32) -> (u32, u32, u32, u32) {
        let result = core::arch::x86_64::__cpuid_count(leaf, subleaf);
        (result.eax, result.ebx, result.ecx, result.edx)
    }

    fn vendor_string(leaf0: (u32, u32, u32, u32)) -> String {
        let (_, ebx, ecx, edx) = leaf0;
        let mut bytes = [0u8; 12];
        bytes[0..4].copy_from_slice(&ebx.to_le_bytes());
        bytes[4..8].copy_from_slice(&edx.to_le_bytes());
        bytes[8..12].copy_from_slice(&ecx.to_le_bytes());
        String::from_utf8_lossy(&bytes).trim().to_owned()
    }

    fn brand_string(max_extended: u32) -> String {
        if max_extended < LEAF_EXTENDED_BRAND_2 {
            return String::new();
        }
        let mut bytes = [0u8; 48];
        for (index, leaf) in [
            LEAF_EXTENDED_BRAND_0,
            LEAF_EXTENDED_BRAND_1,
            LEAF_EXTENDED_BRAND_2,
        ]
        .into_iter()
        .enumerate()
        {
            let (eax, ebx, ecx, edx) = cpuid(leaf);
            let base = index * 16;
            bytes[base..base + 4].copy_from_slice(&eax.to_le_bytes());
            bytes[base + 4..base + 8].copy_from_slice(&ebx.to_le_bytes());
            bytes[base + 8..base + 12].copy_from_slice(&ecx.to_le_bytes());
            bytes[base + 12..base + 16].copy_from_slice(&edx.to_le_bytes());
        }
        String::from_utf8_lossy(&bytes)
            .trim_matches(|c: char| c == '\0' || c.is_whitespace())
            .to_owned()
    }

    pub(super) fn detect() -> CpuInfo {
        let leaf0 = cpuid(LEAF_VENDOR);
        let max_leaf = leaf0.0;
        let max_extended = cpuid(LEAF_EXTENDED_MAX).0;

        let leaf1 = cpuid(LEAF_FEATURES);
        let (eax1, _, ecx1, edx1) = leaf1;

        let stepping = eax1 & 0xF;
        let base_model = (eax1 >> 4) & 0xF;
        let base_family = (eax1 >> 8) & 0xF;
        let extended_model = (eax1 >> 16) & 0xF;
        let extended_family = (eax1 >> 20) & 0xFF;
        let family = if base_family == 0xF {
            base_family + extended_family
        } else {
            base_family
        };
        let model = if base_family == 0x6 || base_family == 0xF {
            (extended_model << 4) | base_model
        } else {
            base_model
        };

        let hypervisor_present = ecx1 & (1 << 31) != 0;
        let vmx = ecx1 & (1 << 5) != 0;

        let extended_features = if max_extended >= LEAF_EXTENDED_FEATURES {
            Some(cpuid(LEAF_EXTENDED_FEATURES))
        } else {
            None
        };
        let svm = extended_features.is_some_and(|(_, _, ecx, _)| ecx & (1 << 2) != 0);
        let long_mode = extended_features.is_some_and(|(_, _, _, edx)| edx & (1 << 29) != 0);

        let vendor = vendor_string(leaf0);
        // SLAT is only determinable when the SVM feature leaf is actually
        // visible. Under a running hypervisor the SVM bit is masked and the
        // NPT bit reads as zero, which must not be reported as "unsupported".
        let slat = if svm
            && max_extended >= LEAF_EXTENDED_SVM_FEATURES
            && (vendor == "AuthenticAMD" || vendor == "HygonGenuine")
        {
            let (_, _, _, edx) = cpuid(LEAF_EXTENDED_SVM_FEATURES);
            Some(edx & 1 != 0)
        } else {
            None
        };

        let hardware_virtualization = if hypervisor_present {
            if vmx || svm {
                HardwareVirtualization::Supported
            } else {
                HardwareVirtualization::HiddenByHypervisor
            }
        } else if vmx || svm {
            HardwareVirtualization::Supported
        } else {
            HardwareVirtualization::NotSupported
        };

        let avx2 = max_leaf >= LEAF_STRUCTURED_FEATURES && {
            let (_, ebx, _, _) = cpuid_count(LEAF_STRUCTURED_FEATURES, 0);
            ebx & (1 << 5) != 0
        };

        CpuInfo {
            vendor,
            brand: brand_string(max_extended),
            family,
            model,
            stepping,
            logical_processors: available_logical_processors(),
            features: CpuFeatures {
                hypervisor_present,
                hardware_virtualization: Some(hardware_virtualization),
                slat,
                long_mode,
                sse2: edx1 & (1 << 26) != 0,
                avx: ecx1 & (1 << 28) != 0,
                avx2,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detection_returns_plausible_values() {
        let info = detect_cpu_info();
        assert!(info.logical_processors >= 1);
        #[cfg(target_arch = "x86_64")]
        {
            assert!(!info.vendor.is_empty());
            assert!(
                info.features.long_mode,
                "x86-64 hosts always support long mode"
            );
            assert!(info.features.sse2, "x86-64 hosts always support SSE2");
            assert!(info.features.hardware_virtualization.is_some());
        }
    }
}
