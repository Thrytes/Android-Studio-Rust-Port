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

/// Recommended emulator resource profile derived from read-only host probes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProfileRecommendation {
    /// Human-readable profile name (`ultra-light-experimental`, `lightweight`, `standard`, `balanced`).
    pub name: &'static str,
    /// Recommended vCPU count (stays at `1` or `2`; `4` is never auto-selected).
    pub vcpus: u32,
    /// Recommended guest RAM in MiB.
    pub ram_mib: u64,
    /// Recommended display size (`WxH`).
    pub display: &'static str,
    /// Recommended renderer (`software-2d` or `gfxstream`).
    pub renderer: &'static str,
    /// `true` when host memory is tight and starting a VM may cause paging.
    pub low_ram_warning: bool,
    /// Stable machine-readable reason explaining this recommendation.
    pub reason: &'static str,
}

/// Snapshot of physical host memory in MiB (read-only).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HostMemoryInfo {
    /// Total installed physical memory visible to the OS, in MiB.
    pub total_mib: u64,
    /// Currently available physical memory, in MiB.
    pub available_mib: u64,
}

/// Reads total and available physical RAM on Windows via `GlobalMemoryStatusEx`.
/// Returns `None` on unsupported platforms or query failure.
pub fn detect_host_memory() -> Option<HostMemoryInfo> {
    #[cfg(windows)]
    {
        #[repr(C)]
        struct MemoryStatusEx {
            dw_length: u32,
            dw_memory_load: u32,
            ull_total_phys: u64,
            ull_avail_phys: u64,
            ull_total_page_file: u64,
            ull_avail_page_file: u64,
            ull_total_virtual: u64,
            ull_avail_virtual: u64,
            ull_avail_extended_virtual: u64,
        }
        extern "system" {
            fn GlobalMemoryStatusEx(lp_buffer: *mut MemoryStatusEx) -> i32;
        }
        let mut status = MemoryStatusEx {
            dw_length: core::mem::size_of::<MemoryStatusEx>() as u32,
            dw_memory_load: 0,
            ull_total_phys: 0,
            ull_avail_phys: 0,
            ull_total_page_file: 0,
            ull_avail_page_file: 0,
            ull_total_virtual: 0,
            ull_avail_virtual: 0,
            ull_avail_extended_virtual: 0,
        };
        // SAFETY: `status` is properly initialized with `dw_length` set to the
        // exact struct size, aligned, and uniquely borrowed for the duration of
        // the synchronous Win32 API call.
        let ok = unsafe { GlobalMemoryStatusEx(&mut status) };
        if ok != 0 {
            Some(HostMemoryInfo {
                total_mib: status.ull_total_phys / (1024 * 1024),
                available_mib: status.ull_avail_phys / (1024 * 1024),
            })
        } else {
            None
        }
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// Computes a conservative recommended emulator profile from host capacity.
/// Never auto-selects `4` vCPUs because Phase 15H measured higher MMIO quiescence
/// overhead at 4 vCPUs than 1–2 vCPUs.
pub fn recommend_profile(
    total_ram_mib: u64,
    available_ram_mib: u64,
    logical_cpus: u32,
    gfxstream_compiled: bool,
) -> ProfileRecommendation {
    let low_ram_warning = total_ram_mib < 6144 || available_ram_mib < 2560;
    if total_ram_mib < 6144 {
        ProfileRecommendation {
            name: "ultra-light-experimental",
            vcpus: 1,
            ram_mib: 1536,
            display: "576x1280",
            renderer: "software-2d",
            low_ram_warning,
            reason: if total_ram_mib == 0 {
                "ram-detection-unavailable"
            } else {
                "low-total-ram"
            },
        }
    } else if total_ram_mib < 10_240 || available_ram_mib < 4096 {
        ProfileRecommendation {
            name: "lightweight",
            vcpus: 1,
            ram_mib: 1536,
            display: "576x1280",
            renderer: "software-2d",
            low_ram_warning,
            reason: if available_ram_mib < 4096 {
                "low-available-ram"
            } else {
                "limited-host-ram"
            },
        }
    } else if gfxstream_compiled && logical_cpus >= 4 && available_ram_mib >= 6144 {
        ProfileRecommendation {
            name: "balanced",
            vcpus: 2,
            ram_mib: 2048,
            display: "720x1600",
            renderer: "gfxstream",
            low_ram_warning: false,
            reason: "gfxstream-available",
        }
    } else {
        let reason = if !gfxstream_compiled {
            "software-default"
        } else if logical_cpus < 4 {
            "limited-cpu"
        } else {
            "conservative-available-ram"
        };
        ProfileRecommendation {
            name: "standard",
            vcpus: 1,
            ram_mib: 2048,
            display: "720x1600",
            renderer: "software-2d",
            low_ram_warning,
            reason,
        }
    }
}

/// Adjusts a recommendation when additional emulator instances are already
/// running by reserving `2048 MiB` of host RAM headroom per active instance.
pub fn recommend_profile_for_instances(
    total_ram_mib: u64,
    available_ram_mib: u64,
    logical_cpus: u32,
    gfxstream_compiled: bool,
    active_instances: u32,
) -> ProfileRecommendation {
    let reserved = u64::from(active_instances).saturating_mul(2048);
    let effective_avail = available_ram_mib.saturating_sub(reserved);
    let mut rec = recommend_profile(
        total_ram_mib,
        effective_avail,
        logical_cpus,
        gfxstream_compiled,
    );
    if active_instances > 0 && effective_avail < 4096 {
        rec.reason = "multi-instance-pressure";
    }
    rec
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

    #[test]
    fn recommend_profile_selects_conservative_tiers() {
        let p4 = recommend_profile(4096, 1800, 4, false);
        assert_eq!(p4.name, "ultra-light-experimental");
        assert_eq!(p4.vcpus, 1);
        assert_eq!(p4.ram_mib, 1536);
        assert_eq!(p4.display, "576x1280");
        assert!(p4.low_ram_warning);

        let p8 = recommend_profile(8192, 4200, 4, true);
        assert_eq!(p8.name, "lightweight");
        assert_eq!(p8.renderer, "software-2d");
        assert!(!p8.low_ram_warning);

        let p16_sw = recommend_profile(16_384, 8192, 8, false);
        assert_eq!(p16_sw.name, "standard");
        assert_eq!(p16_sw.vcpus, 1);
        assert_eq!(p16_sw.ram_mib, 2048);

        let p16_gfx = recommend_profile(16_384, 8192, 8, true);
        assert_eq!(p16_gfx.name, "balanced");
        assert_eq!(p16_gfx.vcpus, 2);
        assert_eq!(p16_gfx.renderer, "gfxstream");
        assert!(!p16_gfx.low_ram_warning);

        // High total RAM with low available RAM must downgrade and warn.
        let p_low_avail = recommend_profile(16_384, 2000, 8, true);
        assert_eq!(p_low_avail.name, "lightweight");
        assert_eq!(p_low_avail.vcpus, 1);
        assert_eq!(p_low_avail.renderer, "software-2d");
        assert!(p_low_avail.low_ram_warning);

        // Exactly 6 GiB total with low available RAM.
        let p6_low = recommend_profile(6144, 2000, 4, false);
        assert_eq!(p6_low.name, "lightweight");
        assert!(p6_low.low_ram_warning);

        // Plenty of RAM but only 2 logical CPUs stays on 1-vCPU standard.
        let p_two_cpu = recommend_profile(16_384, 12_000, 2, true);
        assert_eq!(p_two_cpu.name, "standard");
        assert_eq!(p_two_cpu.vcpus, 1);
        assert!(!p_two_cpu.low_ram_warning);

        // Missing/zero host memory detection degrades safely.
        let p_missing = recommend_profile(0, 0, 1, false);
        assert_eq!(p_missing.name, "ultra-light-experimental");
        assert_eq!(p_missing.vcpus, 1);
        assert_eq!(p_missing.ram_mib, 1536);
        assert!(p_missing.low_ram_warning);
        assert_eq!(p_missing.reason, "ram-detection-unavailable");

        // 32 GiB host with 16 GiB free and gfxstream never auto-selects 4 vCPUs.
        let p32 = recommend_profile(32_768, 16_384, 24, true);
        assert_eq!(p32.name, "balanced");
        assert_eq!(p32.vcpus, 2);
        assert_eq!(p32.reason, "gfxstream-available");

        // Multi-instance pressure downgrades cleanly without exceeding 1 vCPU.
        let p_multi = recommend_profile_for_instances(16_384, 6144, 8, true, 2);
        assert_eq!(p_multi.name, "lightweight");
        assert_eq!(p_multi.vcpus, 1);
        assert!(p_multi.low_ram_warning);
        assert_eq!(p_multi.reason, "multi-instance-pressure");

        assert_eq!(p4.reason, "low-total-ram");
        assert_eq!(p8.reason, "limited-host-ram");
        assert_eq!(p16_sw.reason, "software-default");
        assert_eq!(p_low_avail.reason, "low-available-ram");
        assert_eq!(p_two_cpu.reason, "limited-cpu");
    }

    #[test]
    fn detect_host_memory_returns_positive_values_on_windows() {
        #[cfg(windows)]
        {
            let mem = detect_host_memory().expect("GlobalMemoryStatusEx");
            assert!(mem.total_mib > 512);
            assert!(mem.available_mib <= mem.total_mib);
        }
    }
}
