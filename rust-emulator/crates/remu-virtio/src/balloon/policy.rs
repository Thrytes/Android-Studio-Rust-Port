//! Conservative, workload-aware automatic virtio-balloon policy.
//!
//! Pure state machine operating on guest telemetry reported through the
//! standard virtio-balloon statistics queue (`VIRTIO_BALLOON_F_STATS_VQ`).
//! Never relies on guest free memory alone, never inflates without fresh
//! valid telemetry, and rapidly deflates under guest memory pressure.

use std::time::{Duration, Instant};

/// Standard virtio-balloon statistics tags (`include/uapi/linux/virtio_balloon.h`).
pub mod stat_tags {
    /// Memory swapped in (bytes).
    pub const SWAP_IN: u16 = 0;
    /// Memory swapped out (bytes).
    pub const SWAP_OUT: u16 = 1;
    /// Major page faults.
    pub const MAJFLT: u16 = 2;
    /// Minor page faults.
    pub const MINFLT: u16 = 3;
    /// Free memory (bytes).
    pub const MEMFREE: u16 = 4;
    /// Total usable memory (bytes).
    pub const MEMTOT: u16 = 5;
    /// Estimated available memory without swapping (bytes).
    pub const AVAIL: u16 = 6;
    /// Disk caches (bytes).
    pub const CACHES: u16 = 7;
}

/// Snapshot of guest memory statistics reported via `stats_vq`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BalloonStatsSnapshot {
    /// Total guest RAM reported by the kernel (bytes).
    pub mem_total: u64,
    /// Free guest RAM (bytes).
    pub mem_free: u64,
    /// Estimated available guest RAM (bytes), if reported.
    pub mem_available: Option<u64>,
    /// Disk cache bytes.
    pub disk_caches: u64,
    /// Bytes swapped in.
    pub swap_in: u64,
    /// Bytes swapped out.
    pub swap_out: u64,
    /// Major page faults.
    pub major_faults: u64,
    /// Minor page faults.
    pub minor_faults: u64,
    /// Host monotonic timestamp when this snapshot was received.
    pub updated_at: Instant,
}

impl BalloonStatsSnapshot {
    /// Returns `true` when essential fields are self-consistent.
    pub fn is_valid(&self) -> bool {
        if self.mem_total == 0 {
            return false;
        }
        match self.mem_available {
            Some(avail) => avail <= self.mem_total && self.mem_free <= self.mem_total,
            None => false,
        }
    }

    /// Available memory in MiB when valid.
    pub fn available_mib(&self) -> Option<u64> {
        self.is_valid()
            .then_some(self.mem_available)
            .flatten()
            .map(|b| b / (1024 * 1024))
    }
}

/// Configuration parameters for [`BalloonPolicy`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BalloonPolicyConfig {
    /// Minimum guest available memory floor (MiB). Policy never intentionally
    /// inflates below `min_guest_available_mib + inflate_headroom_mib`.
    pub min_guest_available_mib: u64,
    /// Hysteresis band above `min_guest_available_mib` required before inflating.
    pub inflate_headroom_mib: u64,
    /// Emergency floor (MiB): triggers immediate deflation to 0.
    pub severe_available_mib: u64,
    /// Hard upper bound on reclaimed memory (MiB).
    pub max_reclaim_mib: u32,
    /// Incremental inflation step (MiB).
    pub inflate_step_mib: u32,
    /// Rapid deflation step (MiB).
    pub deflate_step_mib: u32,
    /// Minimum interval between consecutive inflation adjustments.
    pub cooldown: Duration,
    /// Maximum age of telemetry before inflation is blocked.
    pub stats_max_age: Duration,
}

impl BalloonPolicyConfig {
    /// Conservative profile defaults matching the verified Phase 10E.4C.3B ranges.
    pub fn for_profile(vcpus: u32, gpu_accelerated: bool) -> Self {
        let max_reclaim_mib = if gpu_accelerated {
            32
        } else if vcpus >= 2 {
            64
        } else {
            256
        };
        Self {
            min_guest_available_mib: 512,
            inflate_headroom_mib: 128,
            severe_available_mib: 384,
            max_reclaim_mib,
            inflate_step_mib: 16,
            deflate_step_mib: 64,
            cooldown: Duration::from_secs(5),
            stats_max_age: Duration::from_secs(10),
        }
    }
}

/// Action returned by [`BalloonPolicy::decide`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PolicyDecision {
    /// Keep the current balloon target unchanged.
    Hold,
    /// Increase the balloon target to the given MiB value.
    InflateTo(u32),
    /// Decrease the balloon target to the given MiB value.
    DeflateTo(u32),
}

/// Stateful, rate-limited automatic balloon controller.
pub struct BalloonPolicy {
    config: BalloonPolicyConfig,
    last_inflate: Option<Instant>,
    last_deflate: Option<Instant>,
}

impl BalloonPolicy {
    /// Creates a new policy controller with `config`.
    pub fn new(config: BalloonPolicyConfig) -> Self {
        Self {
            config,
            last_inflate: None,
            last_deflate: None,
        }
    }

    /// Resets cooldown history (called on VM reset or mode switch).
    pub fn reset(&mut self) {
        self.last_inflate = None;
        self.last_deflate = None;
    }

    /// Returns the configured hard maximum reclamation cap in MiB.
    pub const fn max_reclaim_mib(&self) -> u32 {
        self.config.max_reclaim_mib
    }

    /// Evaluates guest telemetry and returns the next safe balloon target decision.
    pub fn decide(
        &mut self,
        now: Instant,
        stats: Option<&BalloonStatsSnapshot>,
        current_target_mib: u32,
    ) -> PolicyDecision {
        let Some(stats) = stats.filter(|s| s.is_valid() && s.available_mib().is_some()) else {
            if current_target_mib > 0 {
                self.last_deflate = Some(now);
                return PolicyDecision::DeflateTo(0);
            }
            return PolicyDecision::Hold;
        };
        let age = now.saturating_duration_since(stats.updated_at);
        if age > self.config.stats_max_age {
            // Very stale telemetry: stop inflating and conservatively deflate one step.
            if age > self.config.stats_max_age.saturating_mul(2) && current_target_mib > 0 {
                let next = current_target_mib.saturating_sub(self.config.deflate_step_mib);
                if self
                    .last_deflate
                    .is_none_or(|t| now.saturating_duration_since(t) >= self.config.cooldown)
                {
                    self.last_deflate = Some(now);
                    return PolicyDecision::DeflateTo(next);
                }
            }
            return PolicyDecision::Hold;
        }
        let Some(avail_mib) = stats.available_mib() else {
            return PolicyDecision::Hold;
        };

        // Emergency pressure: drop immediately to zero.
        if avail_mib < self.config.severe_available_mib && current_target_mib > 0 {
            self.last_deflate = Some(now);
            return PolicyDecision::DeflateTo(0);
        }

        // Guest memory pressure: rapid step deflation (quarter cooldown).
        if avail_mib < self.config.min_guest_available_mib && current_target_mib > 0 {
            let fast_cd = self.config.cooldown / 4;
            if self
                .last_deflate
                .is_none_or(|t| now.saturating_duration_since(t) >= fast_cd)
            {
                self.last_deflate = Some(now);
                let next = current_target_mib.saturating_sub(self.config.deflate_step_mib);
                return PolicyDecision::DeflateTo(next);
            }
            return PolicyDecision::Hold;
        }

        // Hysteresis band: hold steady when inside [min_avail, min_avail + headroom).
        let inflate_threshold = self
            .config
            .min_guest_available_mib
            .saturating_add(self.config.inflate_headroom_mib);
        if avail_mib < inflate_threshold {
            return PolicyDecision::Hold;
        }

        // Surplus available memory: increment conservatively up to max_reclaim_mib.
        if current_target_mib >= self.config.max_reclaim_mib {
            return PolicyDecision::Hold;
        }
        if self
            .last_inflate
            .is_none_or(|t| now.saturating_duration_since(t) >= self.config.cooldown)
        {
            self.last_inflate = Some(now);
            let next = current_target_mib
                .saturating_add(self.config.inflate_step_mib)
                .min(self.config.max_reclaim_mib);
            if next > current_target_mib {
                return PolicyDecision::InflateTo(next);
            }
        }
        PolicyDecision::Hold
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snap(total_mib: u64, avail_mib: u64, free_mib: u64, at: Instant) -> BalloonStatsSnapshot {
        BalloonStatsSnapshot {
            mem_total: total_mib * 1024 * 1024,
            mem_free: free_mib * 1024 * 1024,
            mem_available: Some(avail_mib * 1024 * 1024),
            disk_caches: 256 * 1024 * 1024,
            swap_in: 0,
            swap_out: 0,
            major_faults: 0,
            minor_faults: 0,
            updated_at: at,
        }
    }

    #[test]
    fn inflates_incrementally_and_respects_cap_and_cooldown() {
        let t0 = Instant::now();
        let mut p = BalloonPolicy::new(BalloonPolicyConfig {
            max_reclaim_mib: 32,
            ..BalloonPolicyConfig::for_profile(1, false)
        });
        let s = snap(2048, 950, 80, t0);
        // Uses MemAvailable (not low MemFree) to safely inflate.
        assert_eq!(p.decide(t0, Some(&s), 0), PolicyDecision::InflateTo(16));
        // Cooldown blocks immediate second step.
        assert_eq!(
            p.decide(t0 + Duration::from_secs(2), Some(&s), 16),
            PolicyDecision::Hold
        );
        // After cooldown, steps up to cap.
        let t1 = t0 + Duration::from_secs(6);
        let s1 = snap(2048, 930, 80, t1);
        assert_eq!(p.decide(t1, Some(&s1), 16), PolicyDecision::InflateTo(32));
        // Never exceeds max_reclaim_mib.
        let t2 = t1 + Duration::from_secs(10);
        let s2 = snap(2048, 920, 80, t2);
        assert_eq!(p.decide(t2, Some(&s2), 32), PolicyDecision::Hold);
    }

    #[test]
    fn hysteresis_prevents_oscillation() {
        let t0 = Instant::now();
        let mut p = BalloonPolicy::new(BalloonPolicyConfig::for_profile(1, false));
        let mid = snap(2048, 580, 60, t0);
        assert_eq!(p.decide(t0, Some(&mid), 64), PolicyDecision::Hold);
    }

    #[test]
    fn pressure_triggers_rapid_and_emergency_deflation() {
        let t0 = Instant::now();
        let mut p = BalloonPolicy::new(BalloonPolicyConfig::for_profile(1, false));
        let low = snap(2048, 450, 30, t0);
        assert_eq!(p.decide(t0, Some(&low), 128), PolicyDecision::DeflateTo(64));
        let crit = snap(2048, 300, 10, t0 + Duration::from_secs(1));
        assert_eq!(
            p.decide(t0 + Duration::from_secs(1), Some(&crit), 64),
            PolicyDecision::DeflateTo(0)
        );
    }

    #[test]
    fn rejects_invalid_and_stale_statistics() {
        let t0 = Instant::now();
        let mut p = BalloonPolicy::new(BalloonPolicyConfig::for_profile(1, false));
        // Missing stats.
        assert_eq!(p.decide(t0, None, 0), PolicyDecision::Hold);
        assert_eq!(p.decide(t0, None, 64), PolicyDecision::DeflateTo(0));
        // Invalid total=0 and avail>total.
        let bad1 = snap(0, 100, 50, t0);
        let bad2 = snap(1024, 2048, 50, t0);
        assert_eq!(p.decide(t0, Some(&bad1), 0), PolicyDecision::Hold);
        assert_eq!(p.decide(t0, Some(&bad2), 0), PolicyDecision::Hold);
        // Stale stats block inflation.
        let old = snap(2048, 950, 100, t0);
        assert_eq!(
            p.decide(t0 + Duration::from_secs(15), Some(&old), 0),
            PolicyDecision::Hold
        );
        // Very stale stats conservatively deflate.
        assert_eq!(
            p.decide(t0 + Duration::from_secs(25), Some(&old), 128),
            PolicyDecision::DeflateTo(64)
        );
    }

    #[test]
    fn profile_caps_match_verified_ranges() {
        // Software profiles: 1 VP -> 256 MiB, 2/4 VP -> 64 MiB.
        assert_eq!(
            BalloonPolicyConfig::for_profile(1, false).max_reclaim_mib,
            256
        );
        assert_eq!(
            BalloonPolicyConfig::for_profile(2, false).max_reclaim_mib,
            64
        );
        assert_eq!(
            BalloonPolicyConfig::for_profile(4, false).max_reclaim_mib,
            64
        );
        // Hardware-accelerated profiles (including fallback to software when false).
        assert_eq!(
            BalloonPolicyConfig::for_profile(1, true).max_reclaim_mib,
            32
        );
        assert_eq!(
            BalloonPolicyConfig::for_profile(2, true).max_reclaim_mib,
            32
        );
        assert_eq!(
            BalloonPolicyConfig::for_profile(4, true).max_reclaim_mib,
            32
        );
    }

    #[test]
    fn resets_cooldown_state_and_reinflates_after_pressure() {
        let t0 = Instant::now();
        let mut p = BalloonPolicy::new(BalloonPolicyConfig::for_profile(1, false));
        let high = snap(2048, 950, 120, t0);
        assert_eq!(p.decide(t0, Some(&high), 0), PolicyDecision::InflateTo(16));
        let low = snap(2048, 420, 40, t0 + Duration::from_secs(1));
        assert_eq!(
            p.decide(t0 + Duration::from_secs(1), Some(&low), 16),
            PolicyDecision::DeflateTo(0)
        );
        p.reset();
        let recovered = snap(2048, 960, 140, t0 + Duration::from_secs(2));
        assert_eq!(
            p.decide(t0 + Duration::from_secs(2), Some(&recovered), 0),
            PolicyDecision::InflateTo(16)
        );
    }
}
