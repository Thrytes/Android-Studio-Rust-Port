//! Proximity sensor control for the emulator device controls (RS-574).
//!
//! The emulator's sensor console takes a distance in centimetres: 0 puts an
//! object on the sensor (near) and 5 is the usual far default. A sensor test
//! app reports every reading back, so this module builds the adb command,
//! reads values out of log text, and collapses a stream of readings into the
//! near/far events a listener would actually receive.
//!
//! Everything is std only and free of crate references, so the file can be
//! compiled and tested on its own as a crate root.

/// Distance at or below which the sensor reports "near".
const NEAR_MAX: f32 = 1.0;

/// Highest distance the emulator's proximity sensor accepts.
const MAX_DISTANCE: f32 = 10.0;

/// adb command that sets the emulated proximity sensor.
///
/// `near` covers the sensor, `far` clears it. The distances are written with
/// one decimal because that is the format the sensor console prints back.
pub fn command(serial: &str, near: bool) -> String {
    let distance = if near { "0.0" } else { "5.0" };
    format!("adb -s {serial} emu sensor set proximity {distance}")
}

/// Read every `proximity=<number>` value from `text`, in order.
///
/// Log lines carry other fields around the reading, so the scan looks for the
/// prefix anywhere. Malformed readings are skipped instead of ending the scan.
pub fn parse_all(text: &str) -> Vec<f32> {
    let mut values = Vec::new();
    let mut rest = text;

    while let Some(start) = rest.find("proximity=") {
        let after = &rest[start + "proximity=".len()..];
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

/// Read the first `proximity=<number>` value from `text`.
pub fn parse(text: &str) -> Option<f32> {
    parse_all(text).into_iter().next()
}

/// Byte offset just past the leading number-like part of `text`.
fn number_end(text: &str) -> usize {
    text.char_indices()
        .find(|(_, c)| !matches!(c, '0'..='9' | '.' | '-' | '+'))
        .map(|(index, _)| index)
        .unwrap_or(text.len())
}

/// Label a single reading: "near" when something is close, otherwise "far".
pub fn event(value: f32) -> &'static str {
    if value <= NEAR_MAX {
        "near"
    } else {
        "far"
    }
}

/// The events a listener would receive for `values`, in order.
///
/// A listener only hears about changes, but the sensor re-reports its state on
/// every poll, so consecutive readings with the same label collapse into one.
pub fn listener_sequence(values: &[f32]) -> Vec<&'static str> {
    let mut events: Vec<&'static str> = Vec::new();

    for &value in values {
        let label = event(value);
        if events.last() != Some(&label) {
            events.push(label);
        }
    }

    events
}

/// A near/far exercise prepared for the emulator.
#[derive(Debug, Clone, PartialEq)]
pub struct Exercise {
    /// Commands in order: near, then far.
    pub commands: Vec<String>,
    /// Listener events the reported values should produce.
    pub expected: Vec<&'static str>,
    /// `summary` of the values.
    pub summary: String,
}

/// Prepare the near-then-far sequence and the events a listener should see.
///
/// `reported` is the sensor log text after both commands; an empty list means
/// the nominal readings (0 cm near, 5 cm far).
pub fn exercise(serial: &str, reported: &[f32]) -> Exercise {
    let values: Vec<f32> = if reported.is_empty() {
        vec![0.0, 5.0]
    } else {
        reported.to_vec()
    };
    Exercise {
        commands: vec![command(serial, true), command(serial, false)],
        expected: listener_sequence(&values),
        summary: summary(&values),
    }
}

/// Whether the listener saw exactly the events the exercise expects.
pub fn observed_matches(exercise: &Exercise, observed: &[f32]) -> bool {
    listener_sequence(observed) == exercise.expected
}

/// One-line overview such as `3 value(s): near, far, near`.
pub fn summary(values: &[f32]) -> String {
    if values.is_empty() {
        return "0 value(s)".to_string();
    }

    let labels: Vec<&str> = values.iter().map(|&value| event(value)).collect();
    format!("{} value(s): {}", values.len(), labels.join(", "))
}

/// Check that `value` is a distance the emulator's proximity sensor accepts.
pub fn validate(value: f32) -> Result<(), String> {
    if (0.0..=MAX_DISTANCE).contains(&value) {
        Ok(())
    } else {
        Err(format!(
            "proximity must be between 0 and {MAX_DISTANCE}, got {value}"
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_near_covers_the_sensor() {
        assert_eq!(
            command("emulator-5554", true),
            "adb -s emulator-5554 emu sensor set proximity 0.0"
        );
    }

    #[test]
    fn command_far_clears_the_sensor() {
        assert_eq!(
            command("emulator-5554", false),
            "adb -s emulator-5554 emu sensor set proximity 5.0"
        );
    }

    #[test]
    fn parse_reads_the_distance() {
        assert_eq!(parse("proximity=5.0"), Some(5.0));
        assert_eq!(parse("I/Sensor: proximity=0.0 near=true"), Some(0.0));
        // Every reading in order, for the listener sequence.
        assert_eq!(
            parse_all("proximity=5.0 then proximity=0.0 and proximity=5.0"),
            vec![5.0, 0.0, 5.0]
        );
        assert!(parse_all("").is_empty());
    }

    #[test]
    fn parse_rejects_malformed_text() {
        assert_eq!(parse("proximity=oops"), None);
        assert_eq!(parse("light=5.0"), None);
    }

    #[test]
    fn event_labels_near_and_far() {
        assert_eq!(event(0.0), "near");
        assert_eq!(event(1.0), "near");
        assert_eq!(event(5.0), "far");
    }

    #[test]
    fn listener_sequence_collapses_repeats() {
        assert_eq!(
            listener_sequence(&[5.0, 0.0, 0.0, 5.0, 5.0, 0.0]),
            vec!["far", "near", "far", "near"]
        );
        assert_eq!(listener_sequence(&[5.0, 5.0]), vec!["far"]);
    }

    #[test]
    fn summary_counts_values_with_their_events() {
        assert_eq!(summary(&[0.0, 5.0, 0.0]), "3 value(s): near, far, near");
    }

    #[test]
    fn validate_accepts_the_sensor_range() {
        assert!(validate(0.0).is_ok());
        assert!(validate(10.0).is_ok());
    }

    #[test]
    fn validate_rejects_values_outside_the_sensor_range() {
        assert!(validate(-0.1).is_err());
        assert!(validate(10.1).is_err());

        let error = validate(-1.0).unwrap_err();
        assert!(error.contains("0"));
        assert!(error.contains("10"));
    }

    #[test]
    fn empty_inputs_stay_empty() {
        assert_eq!(parse(""), None);
        assert!(listener_sequence(&[]).is_empty());
        assert_eq!(summary(&[]), "0 value(s)");
    }

    #[test]
    fn exercise_sets_near_then_far_and_expects_both_events() {
        let exercise = exercise("emulator-5554", &[]);
        assert_eq!(
            exercise.commands,
            vec![
                "adb -s emulator-5554 emu sensor set proximity 0.0",
                "adb -s emulator-5554 emu sensor set proximity 5.0",
            ]
        );
        assert_eq!(exercise.expected, vec!["near", "far"]);
        assert_eq!(exercise.summary, "2 value(s): near, far");
        assert!(observed_matches(&exercise, &[0.0, 0.0, 5.0, 5.0]));
        // A listener that never saw near does not match.
        assert!(!observed_matches(&exercise, &[5.0, 5.0]));
    }

    #[test]
    fn exercise_uses_the_reported_readings_when_given() {
        let exercise = exercise("serial", &[5.0, 0.0, 5.0]);
        assert_eq!(exercise.expected, vec!["far", "near", "far"]);
        assert_eq!(exercise.summary, "3 value(s): far, near, far");
    }
}
