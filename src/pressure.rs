//! Atmospheric pressure control for the emulator device controls (RS-576).
//!
//! The emulator's sensor console accepts a pressure in hectopascals, and a
//! sensor test app reports the value back. This module builds that adb
//! command, reads the reading out of log text, and converts pressure to an
//! approximate altitude so a change is easy to interpret.
//!
//! Everything is std only and free of crate references, so the file can be
//! compiled and tested on its own as a crate root.

/// Standard atmospheric pressure at sea level, in hPa.
const SEA_LEVEL_HPA: f32 = 1013.25;

/// Lowest pressure the emulator's pressure sensor accepts, in hPa.
const MIN_HPA: f32 = 300.0;

/// Highest pressure the emulator's pressure sensor accepts, in hPa.
const MAX_HPA: f32 = 1100.0;

/// How close to standard pressure still reads as sea level, in hPa.
const SEA_LEVEL_BAND_HPA: f32 = 5.0;

/// Scale of the barometric altitude approximation, in metres.
const ALTITUDE_SCALE_M: f32 = 44_330.0;

/// Exponent of the barometric altitude approximation.
const ALTITUDE_EXPONENT: f32 = 0.1903;

/// adb command that sets the emulated pressure sensor to `hpa`.
pub fn command(serial: &str, hpa: f32) -> String {
    format!("adb -s {serial} emu sensor set pressure {hpa}")
}

/// Read the first `pressure=<number>` value from `text`.
///
/// Log lines carry other fields around the reading, so the scan looks for the
/// prefix anywhere and stops at the first character that cannot belong to a
/// number. A malformed reading is skipped instead of ending the scan, because
/// one bad line should not hide a good reading later in the log.
pub fn parse(text: &str) -> Option<f32> {
    let mut rest = text;

    while let Some(start) = rest.find("pressure=") {
        let after = &rest[start + "pressure=".len()..];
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

/// Approximate altitude in metres for a pressure reading.
///
/// Uses the standard barometric formula against sea-level pressure. The result
/// is rounded to one decimal because the approximation is not more precise than
/// that, and non-positive pressure has no physical altitude, so it maps to zero.
pub fn to_altitude(hpa: f32) -> f32 {
    if hpa <= 0.0 {
        return 0.0;
    }

    let ratio = hpa / SEA_LEVEL_HPA;
    let metres = ALTITUDE_SCALE_M * (1.0 - ratio.powf(ALTITUDE_EXPONENT));
    (metres * 10.0).round() / 10.0
}

/// Check that `hpa` is a value the emulator's pressure sensor can accept.
pub fn validate(hpa: f32) -> Result<(), String> {
    if (MIN_HPA..=MAX_HPA).contains(&hpa) {
        Ok(())
    } else {
        Err(format!(
            "pressure must be between {MIN_HPA} and {MAX_HPA} hPa, got {hpa}"
        ))
    }
}

/// Largest difference between requested and delivered pressure still counted
/// as the same reading, in hPa.
const TOLERANCE_HPA: f32 = 0.5;

/// One requested-vs-delivered pressure check.
#[derive(Debug, Clone, PartialEq)]
pub struct Check {
    pub set: f32,
    pub delivered: Option<f32>,
    pub ok: bool,
    /// Approximate altitude of the delivered (or requested) value.
    pub altitude_m: f32,
    pub summary: String,
}

/// Compare a requested pressure with a sensor log.
///
/// The requested value is validated first; a log without a reading is a
/// failed check with an explicit message, never a silent match.
pub fn check(set: f32, log: &str) -> Result<Check, String> {
    validate(set)?;
    let delivered = parse(log);
    Ok(Check {
        ok: delivered
            .map(|value| (value - set).abs() <= TOLERANCE_HPA)
            .unwrap_or(false),
        altitude_m: to_altitude(delivered.unwrap_or(set)),
        summary: match delivered {
            Some(value) => format!("{} (delivered {})", summary(set), summary(value)),
            None => format!("{} set, no delivered reading", summary(set)),
        },
        delivered,
        set,
    })
}

/// One-line overview such as `1013.25 hPa (sea level)` or `900.00 hPa (~989 m)`.
pub fn summary(hpa: f32) -> String {
    if (hpa - SEA_LEVEL_HPA).abs() <= SEA_LEVEL_BAND_HPA {
        format!("{hpa:.2} hPa (sea level)")
    } else {
        format!("{hpa:.2} hPa (~{} m)", to_altitude(hpa).round() as i32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_targets_the_pressure_sensor() {
        assert_eq!(
            command("emulator-5554", 1013.25),
            "adb -s emulator-5554 emu sensor set pressure 1013.25"
        );
        assert_eq!(
            command("emulator-5554", 900.0),
            "adb -s emulator-5554 emu sensor set pressure 900"
        );
    }

    #[test]
    fn parse_reads_the_pressure_field() {
        assert_eq!(parse("pressure=1013.25"), Some(1013.25));
        assert_eq!(parse("sensor: pressure=900.0 hPa"), Some(900.0));
        assert_eq!(parse("pressure= 950.5"), Some(950.5));
        assert_eq!(parse("pressure=oops pressure=950.5"), Some(950.5));
    }

    #[test]
    fn parse_returns_none_without_a_valid_reading() {
        assert_eq!(parse(""), None);
        assert_eq!(parse("ambient=10"), None);
        assert_eq!(parse("pressure=oops"), None);
    }

    #[test]
    fn altitude_is_zero_at_sea_level() {
        assert_eq!(to_altitude(1013.25), 0.0);
    }

    #[test]
    fn altitude_goes_negative_above_sea_level_pressure() {
        assert!(to_altitude(1100.0) < 0.0);
    }

    #[test]
    fn altitude_matches_the_barometric_formula_at_900_hpa() {
        let altitude = to_altitude(900.0);
        assert!((altitude - 988.7).abs() < 0.2, "altitude was {altitude}");
    }

    #[test]
    fn validate_accepts_the_supported_pressure_range() {
        assert!(validate(300.0).is_ok());
        assert!(validate(1013.25).is_ok());
        assert!(validate(1100.0).is_ok());
    }

    #[test]
    fn validate_rejects_pressure_outside_the_range() {
        assert!(validate(299.9).is_err());
        assert!(validate(1100.1).is_err());

        let error = validate(200.0).unwrap_err();
        assert!(error.contains("300"));
        assert!(error.contains("1100"));
    }

    #[test]
    fn summary_marks_sea_level_near_standard_pressure() {
        assert_eq!(summary(1013.25), "1013.25 hPa (sea level)");
        assert_eq!(summary(1008.25), "1008.25 hPa (sea level)");
    }

    #[test]
    fn summary_reports_altitude_away_from_sea_level() {
        assert_eq!(summary(900.0), "900.00 hPa (~989 m)");
    }

    #[test]
    fn altitude_is_zero_for_non_positive_pressure() {
        assert_eq!(to_altitude(0.0), 0.0);
        assert_eq!(to_altitude(-10.0), 0.0);
    }

    #[test]
    fn check_compares_delivered_within_tolerance() {
        let ok = check(1013.25, "sensor: pressure=1013.0 hPa").unwrap();
        assert_eq!(ok.delivered, Some(1013.0));
        assert!(ok.ok);
        assert!(ok.summary.contains("sea level"));
        assert!(ok.summary.contains("delivered"));

        assert!(!check(1013.25, "pressure=900").unwrap().ok);
        let missing = check(1013.25, "no reading").unwrap();
        assert_eq!(missing.delivered, None);
        assert!(!missing.ok);
        assert!(missing.summary.contains("no delivered reading"));
    }

    #[test]
    fn check_rejects_an_unsupported_request() {
        assert!(check(200.0, "").is_err());
        assert!(check(1200.0, "").is_err());
    }
}
