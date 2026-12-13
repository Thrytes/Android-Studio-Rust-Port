//! Ambient temperature control for the emulator device controls (RS-575).
//!
//! The emulator's sensor console accepts one temperature in Celsius, and a
//! fixture app reports the reading it actually receives. This module builds
//! that adb command, reads the reading back out of log text, converts it for
//! display, and compares the requested value with the delivered one.
//!
//! Everything is std only and free of crate references, so the file can be
//! compiled and tested on its own as a crate root.

/// Lowest temperature the emulator's temperature sensor accepts, in Celsius.
const MIN_CELSIUS: f32 = -20.0;

/// Highest temperature the emulator's temperature sensor accepts, in Celsius.
const MAX_CELSIUS: f32 = 80.0;

/// Largest difference between requested and delivered value still counted as
/// a match, in Celsius. The sensor path rounds, so an exact comparison would
/// report false mismatches.
const TOLERANCE_CELSIUS: f32 = 0.1;

/// adb command that sets the emulated temperature sensor to `celsius`.
pub fn command(serial: &str, celsius: f32) -> String {
    format!("adb -s {serial} emu sensor set temperature {celsius}")
}

/// Read the first `temperature=<number>` value from `text`.
///
/// Log lines carry other fields around the reading, so the scan looks for the
/// prefix anywhere and stops at the first character that cannot belong to a
/// number. A malformed occurrence is skipped so a later valid reading still
/// wins, and `None` means the text held no parseable reading at all.
pub fn parse(text: &str) -> Option<f32> {
    let mut rest = text;

    while let Some(start) = rest.find("temperature=") {
        let after = &rest[start + "temperature=".len()..];
        // Spaces around the value are common in log output and are not part
        // of the number.
        let candidate = after.trim_start();
        let end = number_end(candidate);
        if let Ok(value) = candidate[..end].parse() {
            return Some(value);
        }
        // Consume the prefix and the candidate token even on a parse failure:
        // the next iteration must make progress through the text.
        rest = &candidate[end..];
    }

    None
}

/// Byte offset just past the leading number-like part of `text`.
fn number_end(text: &str) -> usize {
    text.char_indices()
        .find(|(_, c)| !matches!(c, '0'..='9' | '.' | '-' | '+' | 'e' | 'E'))
        .map(|(index, _)| index)
        .unwrap_or(text.len())
}

/// Convert Celsius to Fahrenheit, rounded to one decimal.
pub fn to_fahrenheit(celsius: f32) -> f32 {
    let fahrenheit = celsius * 9.0 / 5.0 + 32.0;
    // The UI shows a single decimal; round here so callers do not each have
    // to redo the formatting.
    (fahrenheit * 10.0).round() / 10.0
}

/// Whether the delivered reading is within tolerance of the requested value.
pub fn delivered_ok(set: f32, delivered: f32) -> bool {
    (delivered - set).abs() <= TOLERANCE_CELSIUS
}

/// Check that `celsius` is a value the emulator's temperature sensor accepts.
pub fn validate(celsius: f32) -> Result<(), String> {
    if (MIN_CELSIUS..=MAX_CELSIUS).contains(&celsius) {
        Ok(())
    } else {
        Err(format!(
            "temperature must be between {MIN_CELSIUS} and {MAX_CELSIUS} C, got {celsius}"
        ))
    }
}

/// One-line comparison such as `set 36.5 C, delivered 36.5 C (match)`.
pub fn summary(set: f32, delivered: f32) -> String {
    let verdict = if delivered_ok(set, delivered) {
        "match"
    } else {
        "mismatch"
    };
    format!("set {set} C, delivered {delivered} C ({verdict})")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_targets_the_temperature_sensor() {
        assert_eq!(
            command("emulator-5554", 36.5),
            "adb -s emulator-5554 emu sensor set temperature 36.5"
        );
        assert_eq!(
            command("emulator-5554", -5.0),
            "adb -s emulator-5554 emu sensor set temperature -5"
        );
    }

    #[test]
    fn parse_reads_the_temperature_field() {
        assert_eq!(parse("temperature=36.5"), Some(36.5));
        // Surrounding log fields and a unit suffix must not confuse the scan.
        assert_eq!(
            parse("I/sensor: temperature=36.5 C, humidity=40"),
            Some(36.5)
        );
        assert_eq!(parse("temperature=-5.25"), Some(-5.25));
        // A malformed first occurrence is skipped in favour of a later one.
        assert_eq!(parse("temperature=hot temperature=37"), Some(37.0));
    }

    #[test]
    fn parse_invalid_is_none() {
        assert_eq!(parse("temperature=hot"), None);
        assert_eq!(parse("no sensor reading here"), None);
    }

    #[test]
    fn fahrenheit_converts_and_rounds() {
        assert_eq!(to_fahrenheit(0.0), 32.0);
        assert_eq!(to_fahrenheit(100.0), 212.0);
        assert_eq!(to_fahrenheit(36.5), 97.7);
        assert_eq!(to_fahrenheit(-10.0), 14.0);
    }

    #[test]
    fn delivered_ok_within_tolerance_is_true() {
        assert!(delivered_ok(36.5, 36.5));
        assert!(delivered_ok(36.5, 36.4));
        assert!(delivered_ok(36.5, 36.6));
    }

    #[test]
    fn delivered_ok_outside_tolerance_is_false() {
        assert!(!delivered_ok(36.5, 37.0));
        assert!(!delivered_ok(36.5, 36.2));
        assert!(!delivered_ok(0.0, 5.0));
    }

    #[test]
    fn validate_accepts_the_supported_range() {
        assert_eq!(validate(-20.0), Ok(()));
        assert_eq!(validate(36.5), Ok(()));
        assert_eq!(validate(80.0), Ok(()));
    }

    #[test]
    fn validate_rejects_values_outside_the_range() {
        assert!(validate(-20.1).is_err());
        assert!(validate(80.1).is_err());
        // The error explains the accepted range and the offending value.
        let message = validate(100.0).unwrap_err();
        assert!(message.contains("-20"));
        assert!(message.contains("80"));
        assert!(message.contains("100"));
    }

    #[test]
    fn summary_reports_a_match() {
        assert_eq!(
            summary(36.5, 36.5),
            "set 36.5 C, delivered 36.5 C (match)"
        );
        assert_eq!(
            summary(20.0, 20.05),
            "set 20 C, delivered 20.05 C (match)"
        );
    }

    #[test]
    fn summary_reports_a_mismatch() {
        assert_eq!(
            summary(36.5, 37.5),
            "set 36.5 C, delivered 37.5 C (mismatch)"
        );
        assert_eq!(summary(0.0, -5.0), "set 0 C, delivered -5 C (mismatch)");
    }

    #[test]
    fn empty_text_has_no_reading() {
        assert_eq!(parse(""), None);
        assert_eq!(parse("temperature="), None);
    }
}
