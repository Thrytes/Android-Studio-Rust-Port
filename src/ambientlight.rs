//! Ambient light sensor control for the emulator device controls (RS-573).
//!
//! The emulator's sensor console takes one lux value at a time, and a sensor
//! test app reports the values it receives. This module builds that adb
//! command, reads the values back out of log text, and labels the common
//! lighting bands so two readings are easy to compare.
//!
//! Everything is std only and free of crate references, so the file can be
//! compiled and tested on its own as a crate root.

/// Upper bound of the "dark" band, in lux.
const DARK_MAX: f32 = 10.0;

/// Upper bound of the "indoor" band, in lux.
const INDOOR_MAX: f32 = 500.0;

/// Upper bound of the "overcast" band, in lux.
const OVERCAST_MAX: f32 = 10_000.0;

/// Highest lux value the emulator's light sensor accepts.
const MAX_LUX: f32 = 120_000.0;

/// Smallest difference worth treating as a new reading.
const CHANGE_LUX: f32 = 0.5;

/// adb command that sets the emulated light sensor to `lux`.
pub fn command(serial: &str, lux: f32) -> String {
    format!("adb -s {serial} emu sensor set light {lux}")
}

/// Read every `light=<number>` value from `text`, in the order it appears.
///
/// Log lines carry other fields around the reading, so the scan looks for the
/// prefix anywhere and stops at the first character that cannot belong to a
/// number. Malformed readings are skipped instead of ending the scan.
pub fn parse(text: &str) -> Vec<f32> {
    let mut values = Vec::new();
    let mut rest = text;

    while let Some(start) = rest.find("light=") {
        let after = &rest[start + "light=".len()..];
        let end = number_end(after);
        if let Ok(value) = after[..end].parse() {
            values.push(value);
        }
        // Consume the prefix and the candidate token even on a parse failure:
        // the next iteration must make progress through the text.
        rest = &after[end..];
    }

    values
}

/// Byte offset just past the leading number-like part of `text`.
fn number_end(text: &str) -> usize {
    text.char_indices()
        .find(|(_, c)| !matches!(c, '0'..='9' | '.' | '-' | '+' | 'e' | 'E'))
        .map(|(index, _)| index)
        .unwrap_or(text.len())
}

/// Human name for the lighting band containing `lux`.
pub fn describe(lux: f32) -> &'static str {
    if lux < DARK_MAX {
        "dark"
    } else if lux < INDOOR_MAX {
        "indoor"
    } else if lux < OVERCAST_MAX {
        "overcast"
    } else {
        "direct sunlight"
    }
}

/// Pair every reading with its lighting-band description.
pub fn observe(values: &[f32]) -> Vec<(f32, String)> {
    values
        .iter()
        .map(|&lux| (lux, describe(lux).to_string()))
        .collect()
}

/// Whether two readings differ by more than half a lux.
pub fn changed(before: f32, after: f32) -> bool {
    (after - before).abs() > CHANGE_LUX
}

/// Check that `lux` is a value the emulator's light sensor can accept.
pub fn validate(lux: f32) -> Result<(), String> {
    if (0.0..=MAX_LUX).contains(&lux) {
        Ok(())
    } else {
        Err(format!("lux must be between 0 and {MAX_LUX}, got {lux}"))
    }
}

/// Two light levels set in sequence, with what a sensor app should show.
#[derive(Debug, Clone, PartialEq)]
pub struct Pair {
    pub first: f32,
    pub second: f32,
    /// Commands that set each value, in order.
    pub commands: Vec<String>,
    /// `observe` of both values.
    pub observed: Vec<(f32, String)>,
    /// True when the second reading differs by more than half a lux.
    pub changed: bool,
    pub summary: String,
}

/// Prepare two lux readings for the emulator.
///
/// Both values are validated first, so an out-of-range value never becomes a
/// command. The pair is the acceptance sequence: set, observe, set, observe.
pub fn pair(serial: &str, first: f32, second: f32) -> Result<Pair, String> {
    validate(first)?;
    validate(second)?;
    Ok(Pair {
        first,
        second,
        commands: vec![command(serial, first), command(serial, second)],
        observed: observe(&[first, second]),
        changed: changed(first, second),
        summary: summary(&[first, second]),
    })
}

/// One-line overview such as `2 value(s): 10 dark, 400 indoor`.
pub fn summary(values: &[f32]) -> String {
    if values.is_empty() {
        return "0 value(s)".to_string();
    }

    let readings: Vec<String> = values
        .iter()
        .map(|&lux| format!("{lux} {}", describe(lux)))
        .collect();
    format!("{} value(s): {}", values.len(), readings.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_targets_the_light_sensor() {
        assert_eq!(
            command("emulator-5554", 400.0),
            "adb -s emulator-5554 emu sensor set light 400"
        );
        assert_eq!(
            command("emulator-5554", 12.5),
            "adb -s emulator-5554 emu sensor set light 12.5"
        );
    }

    #[test]
    fn parse_reads_two_values_in_order() {
        assert_eq!(
            parse("sensor light=10 then light=400"),
            vec![10.0, 400.0]
        );
        assert_eq!(parse("light=10,light=400\n"), vec![10.0, 400.0]);
    }

    #[test]
    fn parse_returns_nothing_without_readings() {
        assert!(parse("").is_empty());
        assert!(parse("ambient=10 light=oops").is_empty());
    }

    #[test]
    fn describe_names_each_band_at_its_boundary() {
        assert_eq!(describe(0.0), "dark");
        assert_eq!(describe(9.9), "dark");
        assert_eq!(describe(10.0), "indoor");
        assert_eq!(describe(499.0), "indoor");
        assert_eq!(describe(500.0), "overcast");
        assert_eq!(describe(9_999.0), "overcast");
        assert_eq!(describe(10_000.0), "direct sunlight");
    }

    #[test]
    fn observe_pairs_values_with_descriptions() {
        assert_eq!(
            observe(&[9.0, 400.0]),
            vec![
                (9.0, "dark".to_string()),
                (400.0, "indoor".to_string()),
            ]
        );
    }

    #[test]
    fn changed_needs_more_than_half_a_lux() {
        assert!(changed(10.0, 10.6));
        assert!(changed(10.0, 9.4));
        assert!(!changed(10.0, 10.5));
        assert!(!changed(10.0, 10.0));
    }

    #[test]
    fn validate_accepts_the_sensor_range() {
        assert!(validate(0.0).is_ok());
        assert!(validate(120_000.0).is_ok());
    }

    #[test]
    fn validate_rejects_values_outside_the_sensor_range() {
        assert!(validate(-0.1).is_err());
        assert!(validate(120_000.1).is_err());

        let error = validate(-1.0).unwrap_err();
        assert!(error.contains("0"));
        assert!(error.contains("120000"));
    }

    #[test]
    fn summary_lists_readings_with_their_bands() {
        assert_eq!(
            summary(&[9.0, 400.0]),
            "2 value(s): 9 dark, 400 indoor"
        );
    }

    #[test]
    fn empty_inputs_stay_empty() {
        assert!(parse("").is_empty());
        assert!(observe(&[]).is_empty());
        assert_eq!(summary(&[]), "0 value(s)");
        assert!(pair("serial", -1.0, 10.0).is_err());
    }

    #[test]
    fn pair_prepares_both_readings_in_order() {
        let prepared = pair("emulator-5554", 10.0, 400.0).unwrap();
        assert_eq!(
            prepared.commands,
            vec![
                "adb -s emulator-5554 emu sensor set light 10",
                "adb -s emulator-5554 emu sensor set light 400",
            ]
        );
        assert_eq!(
            prepared.observed,
            vec![(10.0, "indoor".to_string()), (400.0, "indoor".to_string())]
        );
        assert!(prepared.changed);
        assert_eq!(prepared.summary, "2 value(s): 10 indoor, 400 indoor");

        // Half a lux is not a change; a value above the sensor maximum is refused.
        assert!(!pair("serial", 100.0, 100.4).unwrap().changed);
        assert!(pair("serial", 10.0, 120_001.0).is_err());
    }
}
