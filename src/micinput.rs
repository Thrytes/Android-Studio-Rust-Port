//! Virtual microphone input for an emulator AVD.
//!
//! The emulator console exposes host microphone routing as
//! `adb -s <serial> emu avd hostmicon on|off`. Once enabled, the test audio
//! meter is the proof: this module turns captured PCM samples into an
//! [`Meter`] and decides whether the meter responded, so the check does not
//! depend on a human watching the bar move.
//!
//! Everything here is std-only string and math work, which also lets the file
//! compile as its own crate root in fixture tests.

/// Full-scale value for a signed 16-bit sample.
const I16_MAX: f32 = i16::MAX as f32;

/// Normalized audio level of a sample window, both fields in `0..=1`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Meter {
    pub rms: f32,
    pub peak: f32,
}

/// Measure a window of 16-bit PCM samples.
///
/// Samples are scaled by the positive i16 maximum, so full scale is exactly
/// 1.0. `i16::MIN` is converted to float before taking its magnitude because
/// its integer absolute value does not fit in an i16. An empty window has no
/// energy and reports zero rather than dividing by zero.
pub fn parse_levels(samples: &[i16]) -> Meter {
    if samples.is_empty() {
        return Meter {
            rms: 0.0,
            peak: 0.0,
        };
    }

    let mut sum_squares = 0.0f32;
    let mut peak = 0.0f32;
    for &sample in samples {
        let value = f32::from(sample) / I16_MAX;
        sum_squares += value * value;
        peak = peak.max(value.abs());
    }

    // i16::MIN is slightly past full scale once normalized; the meter is a
    // 0..1 level, so clamp instead of showing 1.00003.
    let rms = (sum_squares / samples.len() as f32).sqrt();
    Meter {
        rms: round3(rms.min(1.0)),
        peak: round3(peak.min(1.0)),
    }
}

/// Build the command that routes the host microphone into the AVD.
pub fn enable_command(serial: &str, enabled: bool) -> String {
    let state = if enabled { "on" } else { "off" };
    format!("adb -s {serial} emu avd hostmicon {state}")
}

/// Render a level as a fixed-width bar such as `[####----]`.
///
/// `width` is the number of cells; a zero width still renders one cell so the
/// bar stays readable. A non-zero level always shows at least one `#`,
/// otherwise a quiet-but-not-silent input would look identical to silence.
pub fn meter_bar(level: f32, width: usize) -> String {
    // clamp() maps infinities to the ends and leaves NaN as NaN, which the
    // cast below turns into zero fill.
    let level = level.clamp(0.0, 1.0);
    let width = width.max(1);
    let mut filled = (level * width as f32).round() as usize;
    if level > 0.0 && filled == 0 {
        filled = 1;
    }
    format!("[{}{}]", "#".repeat(filled), "-".repeat(width - filled))
}

/// Whether the meter moved after microphone input was enabled.
///
/// RMS is the right signal to compare: a single loud peak can come from a
/// click, while sustained energy means audio is actually flowing.
pub fn responds(before: &Meter, after: &Meter) -> bool {
    after.rms > before.rms
}

/// Interpret the emulator console's acknowledgement line.
///
/// `OK` means the command was applied and `KO` means it was rejected; any
/// other text is not an acknowledgement and stays `None`.
pub fn parse_command_output(text: &str) -> Option<bool> {
    match text.trim() {
        "OK" => Some(true),
        "KO" => Some(false),
        _ => None,
    }
}

/// Result of enabling the host microphone and watching the meter.
#[derive(Debug, Clone, PartialEq)]
pub struct Check {
    /// Console said `OK` (true), `KO` (false) or nothing (None).
    pub acknowledged: Option<bool>,
    pub before: Meter,
    pub after: Meter,
    /// True only when the console accepted it and the RMS rose.
    pub passed: bool,
    /// One-line description.
    pub summary: String,
}

/// Build the check from the console line and two meter windows.
///
/// A meter that moved without an acknowledgement is not a pass: the command
/// may not have been applied to the AVD the samples came from.
pub fn check(console: &str, before: &Meter, after: &Meter) -> Check {
    let acknowledged = parse_command_output(console);
    let passed = acknowledged == Some(true) && responds(before, after);
    let note = match acknowledged {
        Some(true) => "",
        Some(false) => " (console rejected it)",
        None => " (no console acknowledgement)",
    };
    Check {
        acknowledged,
        passed,
        summary: format!(
            "{}: {} -> {}{note}",
            if passed {
                "microphone input verified"
            } else {
                "microphone input not verified"
            },
            summary(before),
            summary(after)
        ),
        before: *before,
        after: *after,
    }
}

/// One-line meter readout for a status label or test assertion.
pub fn summary(meter: &Meter) -> String {
    format!("rms {:.3}, peak {:.3}", meter.rms, meter.peak)
}

/// Round to the three decimals the meter displays.
fn round3(value: f32) -> f32 {
    (value * 1000.0).round() / 1000.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_close(actual: f32, expected: f32) {
        assert!(
            (actual - expected).abs() < 1e-6,
            "expected {expected}, got {actual}"
        );
    }

    #[test]
    fn parse_levels_reports_rms_and_peak() {
        // Full-scale sample plus silence: peak is 1, rms is sqrt(1/2).
        let meter = parse_levels(&[i16::MAX, 0]);
        assert_close(meter.rms, 0.707);
        assert_close(meter.peak, 1.0);

        // Equal positive and negative halves cancel in the mean but not in
        // the energy, so rms and peak both land on the half-scale level.
        let meter = parse_levels(&[16384, -16384]);
        assert_close(meter.rms, 0.5);
        assert_close(meter.peak, 0.5);
    }

    #[test]
    fn parse_levels_clamps_i16_min() {
        let meter = parse_levels(&[i16::MIN]);
        assert_eq!(meter.peak, 1.0);
        assert_eq!(meter.rms, 1.0);
    }

    #[test]
    fn parse_levels_of_empty_samples_is_zero() {
        let meter = parse_levels(&[]);
        assert_eq!(meter.rms, 0.0);
        assert_eq!(meter.peak, 0.0);
    }

    #[test]
    fn parse_levels_of_silence_is_zero() {
        let meter = parse_levels(&[0, 0, 0, 0]);
        assert_eq!(meter.rms, 0.0);
        assert_eq!(meter.peak, 0.0);
    }

    #[test]
    fn enable_command_toggles_host_microphone() {
        assert_eq!(
            enable_command("emulator-5554", true),
            "adb -s emulator-5554 emu avd hostmicon on"
        );
        assert_eq!(
            enable_command("emulator-5554", false),
            "adb -s emulator-5554 emu avd hostmicon off"
        );
    }

    #[test]
    fn meter_bar_full_half_and_zero() {
        assert_eq!(meter_bar(1.0, 8), "[########]");
        assert_eq!(meter_bar(0.5, 8), "[####----]");
        assert_eq!(meter_bar(0.0, 8), "[--------]");
    }

    #[test]
    fn meter_bar_clamps_and_keeps_one_cell() {
        assert_eq!(meter_bar(2.0, 8), "[########]");
        assert_eq!(meter_bar(-1.0, 8), "[--------]");
        assert_eq!(meter_bar(0.01, 8), "[#-------]");
        assert_eq!(meter_bar(0.5, 0), "[#]");
    }

    #[test]
    fn responds_only_when_rms_grows() {
        let before = Meter {
            rms: 0.1,
            peak: 0.2,
        };
        let louder = Meter {
            rms: 0.2,
            peak: 0.2,
        };
        let same = Meter {
            rms: 0.1,
            peak: 0.9,
        };
        assert!(responds(&before, &louder));
        assert!(!responds(&before, &same));
        assert!(!responds(&before, &before));
    }

    #[test]
    fn parse_command_output_reads_acknowledgements() {
        assert_eq!(parse_command_output("OK"), Some(true));
        assert_eq!(parse_command_output("KO"), Some(false));
        assert_eq!(parse_command_output("OK\n"), Some(true));
        assert_eq!(parse_command_output("error: unknown command"), None);
        assert_eq!(parse_command_output(""), None);
    }

    #[test]
    fn summary_formats_three_decimals() {
        let meter = Meter {
            rms: 0.25,
            peak: 0.8,
        };
        assert_eq!(summary(&meter), "rms 0.250, peak 0.800");
    }

    #[test]
    fn check_passes_only_with_acknowledgement_and_a_louder_meter() {
        let quiet = Meter {
            rms: 0.1,
            peak: 0.2,
        };
        let loud = Meter {
            rms: 0.4,
            peak: 0.7,
        };
        let ok = check("OK", &quiet, &loud);
        assert!(ok.passed);
        assert_eq!(ok.acknowledged, Some(true));
        assert!(ok.summary.starts_with("microphone input verified"));

        // A moving meter without acknowledgement is not proof.
        let unacked = check("", &quiet, &loud);
        assert!(!unacked.passed);
        assert_eq!(unacked.acknowledged, None);
        assert!(unacked.summary.contains("no console acknowledgement"));

        // A rejected command is never a pass, even if the meter moved.
        let rejected = check("KO", &quiet, &loud);
        assert!(!rejected.passed);
        assert!(rejected.summary.contains("console rejected"));

        // No rise in RMS is not a response.
        let flat = check("OK", &loud, &loud);
        assert!(!flat.passed);
    }
}
