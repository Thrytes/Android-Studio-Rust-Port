//! Network latency simulation for the emulator console.
//!
//! The emulator console accepts `adb emu network delay <ms>` to slow every
//! packet by a fixed round-trip time. This module exposes the delay profiles
//! the console understands, parses a user-supplied delay (`latency=200ms`,
//! `200ms` or a bare `200`), builds the adb command, and compares a measured
//! round-trip against a baseline. Everything is std only, and bad input yields
//! `None` instead of a panic.

/// One selectable network delay profile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profile {
    pub name: String,
    pub rtt_ms: u32,
}

/// Profile names and their added round-trip latency, already in the order the
/// console lists them (sorted by name). Keeping the table sorted means
/// `profiles()` is stable for UI dropdowns without a runtime sort.
const PROFILES: [(&str, u32); 7] = [
    ("3g", 300),
    ("edge", 400),
    ("gprs", 500),
    ("hspa", 200),
    ("lte", 80),
    ("none", 0),
    ("umts", 150),
];

/// All delay profiles, sorted by name.
pub fn profiles() -> Vec<Profile> {
    PROFILES
        .iter()
        .map(|&(name, rtt_ms)| Profile {
            name: name.to_string(),
            rtt_ms,
        })
        .collect()
}

/// Parse a delay value: `latency=200ms`, `200ms` or a bare `200`.
///
/// The `latency=` prefix and `ms` suffix are both optional because the value
/// arrives from CLI flags, UI fields and adb output in different shapes.
/// Anything that is not a plain `u32` after stripping them is rejected.
pub fn parse_delay(text: &str) -> Option<u32> {
    let text = text.trim();
    let text = text.strip_prefix("latency=").unwrap_or(text);
    let text = text.strip_suffix("ms").unwrap_or(text);
    text.trim().parse().ok()
}

/// adb command that applies a profile on the emulator.
pub fn command(serial: &str, profile: &Profile) -> String {
    format!("adb -s {serial} emu network delay {}", profile.rtt_ms)
}

/// Round-trip with the profile applied, rounded to 2 decimals.
///
/// Rounding here (not only when printing) keeps the value returned by
/// `measure` comparable with the numbers `summary` displays.
pub fn measure(baseline_ms: f64, rtt_ms: u32) -> f64 {
    let total = baseline_ms + f64::from(rtt_ms);
    (total * 100.0).round() / 100.0
}

/// Whether the measured round-trip is strictly greater than before.
pub fn increased(before: f64, after: f64) -> bool {
    after > before
}

/// One latency check: the profile, the measured round-trip and the verdict.
#[derive(Debug, Clone, PartialEq)]
pub struct Check {
    pub profile: Profile,
    /// Baseline round-trip before the profile.
    pub baseline_ms: f64,
    /// Measured round-trip after the profile.
    pub measured_ms: f64,
    /// `measure(baseline, profile.rtt)` - the expected value.
    pub expected_ms: f64,
    /// Whether the measured value actually increased.
    pub increased: bool,
    /// `summary` of baseline and measured.
    pub summary: String,
}

/// Evaluate a measurement against a profile.
///
/// A measurement that did not increase fails even when the profile is
/// non-zero: the check is about the observed round-trip, not the requested
/// delay.
pub fn check(profile: &Profile, baseline_ms: f64, measured_ms: f64) -> Check {
    Check {
        profile: profile.clone(),
        baseline_ms,
        measured_ms,
        expected_ms: measure(baseline_ms, profile.rtt_ms),
        increased: increased(baseline_ms, measured_ms),
        summary: summary(baseline_ms, measured_ms),
    }
}

/// One-line UI summary: `12.50 ms -> 212.50 ms (+200.00 ms)`.
///
/// The delta is signed so a faster measurement renders as `(-.. ms)`
/// instead of looking like an increase.
pub fn summary(before: f64, after: f64) -> String {
    format!("{before:.2} ms -> {after:.2} ms ({:+.2} ms)", after - before)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profiles_are_sorted_and_complete() {
        let all = profiles();
        assert_eq!(all.len(), 7);
        for pair in all.windows(2) {
            assert!(
                pair[0].name < pair[1].name,
                "{} should sort before {}",
                pair[0].name,
                pair[1].name
            );
        }
        let lte = all.iter().find(|p| p.name == "lte").unwrap();
        assert_eq!(lte.rtt_ms, 80);
        let none = all.iter().find(|p| p.name == "none").unwrap();
        assert_eq!(none.rtt_ms, 0);
    }

    #[test]
    fn parse_accepts_all_documented_forms() {
        assert_eq!(parse_delay("latency=200ms"), Some(200));
        assert_eq!(parse_delay("200"), Some(200));
        assert_eq!(parse_delay("200ms"), Some(200));
        assert_eq!(parse_delay("  latency=0ms  "), Some(0));
        assert_eq!(parse_delay("latency=500"), Some(500));
    }

    #[test]
    fn parse_rejects_invalid_text() {
        assert_eq!(parse_delay(""), None);
        assert_eq!(parse_delay("abc"), None);
        assert_eq!(parse_delay("latency="), None);
        assert_eq!(parse_delay("ms"), None);
        assert_eq!(parse_delay("-5"), None);
        assert_eq!(parse_delay("1.5s"), None);
    }

    #[test]
    fn command_targets_serial_and_profile() {
        let profile = Profile {
            name: "lte".to_string(),
            rtt_ms: 80,
        };
        assert_eq!(
            command("emulator-5554", &profile),
            "adb -s emulator-5554 emu network delay 80"
        );
    }

    #[test]
    fn measure_adds_and_rounds() {
        assert_eq!(measure(12.5, 200), 212.5);
        assert_eq!(measure(0.0, 0), 0.0);
        // 10.005 is not exactly representable; the result is still rounded
        // to the 2-decimal grid the UI shows.
        assert_eq!(measure(10.005, 1), 11.01);
    }

    #[test]
    fn increased_is_strict() {
        assert!(increased(12.5, 212.5));
        assert!(!increased(212.5, 212.5));
        assert!(!increased(212.5, 12.5));
    }

    #[test]
    fn summary_renders_signed_delta() {
        assert_eq!(
            summary(12.5, 212.5),
            "12.50 ms -> 212.50 ms (+200.00 ms)"
        );
        assert_eq!(
            summary(212.5, 12.5),
            "212.50 ms -> 12.50 ms (-200.00 ms)"
        );
    }

    #[test]
    fn check_compares_measurement_with_the_profile() {
        let lte = Profile {
            name: "lte".to_string(),
            rtt_ms: 80,
        };
        let observed = check(&lte, 12.5, 100.0);
        assert_eq!(observed.expected_ms, 92.5);
        assert!(observed.increased);
        assert_eq!(observed.summary, "12.50 ms -> 100.00 ms (+87.50 ms)");

        // No observed increase is not a pass, even for a non-zero profile.
        assert!(!check(&lte, 100.0, 100.0).increased);
        assert!(!check(&lte, 100.0, 20.0).increased);
        let none = Profile {
            name: "none".to_string(),
            rtt_ms: 0,
        };
        assert!(!check(&none, 50.0, 50.0).increased);
    }
}
