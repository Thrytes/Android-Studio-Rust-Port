//! Watch hardware button input for Wear images (RS-753).
//!
//! Wear devices expose their hardware buttons as Android key events, and the
//! test fixture reports each event back through a callback. This module maps a
//! button name to its keycode, builds the adb command that injects it, and
//! reads the callbacks back out of the fixture log.
//!
//! Everything is std only and free of crate references, so the file can be
//! compiled and tested on its own as a crate root.

/// Map a button name to the Android keycode sent by `input keyevent`.
///
/// Names are case-insensitive because they arrive from CLI flags and fixture
/// config with mixed casing.
pub fn keycode(button: &str) -> Option<&'static str> {
    // Normalize once, then match the small fixed table.
    let name = button.to_ascii_lowercase();
    match name.as_str() {
        "stem" => Some("KEYCODE_STEM_PRIMARY"),
        "stem1" => Some("KEYCODE_STEM_1"),
        "stem2" => Some("KEYCODE_STEM_2"),
        "stem3" => Some("KEYCODE_STEM_3"),
        "power" => Some("KEYCODE_POWER"),
        _ => None,
    }
}

/// Build the adb command that sends `button` to `serial`.
///
/// Returns `None` when the button has no keycode mapping, so callers never
/// shell out with an empty key event.
pub fn command(serial: &str, button: &str) -> Option<String> {
    let code = keycode(button)?;
    Some(format!("adb -s {serial} shell input keyevent {code}"))
}

/// Name of the fixture callback fired for a key transition.
pub fn callback(action: &str) -> &'static str {
    match action {
        "down" => "onKeyDown",
        "up" => "onKeyUp",
        _ => "",
    }
}

/// Parse `KEYCODE onCallback` lines from the fixture log into sorted pairs.
///
/// Lines are whitespace-separated, and only keycode lines belong to the event
/// stream: other two-word log lines would otherwise sneak in as events.
pub fn parse_events(text: &str) -> Vec<(String, String)> {
    let mut events: Vec<(String, String)> = text
        .lines()
        .filter_map(|line| {
            let mut parts = line.split_whitespace();
            let code = parts.next()?;
            let action = parts.next()?;
            if !code.starts_with("KEYCODE_") {
                return None;
            }
            Some((code.to_string(), action.to_string()))
        })
        .collect();
    events.sort();
    events
}

/// Whether the log contains an event with the expected callback.
///
/// The callback must be a parsed event token, not a substring, so a longer
/// callback name cannot satisfy the check by accident.
pub fn observable(text: &str, expected: &str) -> bool {
    parse_events(text)
        .iter()
        .any(|(_, action)| action == expected)
}

/// One-line count of parsed events, split by key callback.
pub fn summary(events: &[(String, String)]) -> String {
    let down = events
        .iter()
        .filter(|(_, action)| action == "onKeyDown")
        .count();
    let up = events
        .iter()
        .filter(|(_, action)| action == "onKeyUp")
        .count();
    format!("{} event(s): {down} onKeyDown, {up} onKeyUp", events.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keycode_maps_supported_buttons() {
        assert_eq!(keycode("stem"), Some("KEYCODE_STEM_PRIMARY"));
        assert_eq!(keycode("stem1"), Some("KEYCODE_STEM_1"));
        assert_eq!(keycode("stem2"), Some("KEYCODE_STEM_2"));
        assert_eq!(keycode("stem3"), Some("KEYCODE_STEM_3"));
        assert_eq!(keycode("power"), Some("KEYCODE_POWER"));
        assert_eq!(keycode("STEM3"), Some("KEYCODE_STEM_3"));
    }

    #[test]
    fn keycode_rejects_unknown_button() {
        assert_eq!(keycode("volume-up"), None);
        assert_eq!(keycode(""), None);
    }

    #[test]
    fn command_targets_the_serial() {
        assert_eq!(
            command("emulator-5554", "stem2"),
            Some("adb -s emulator-5554 shell input keyevent KEYCODE_STEM_2".to_string())
        );
    }

    #[test]
    fn command_rejects_unknown_button() {
        assert_eq!(command("emulator-5554", "dial"), None);
    }

    #[test]
    fn callback_names_transitions() {
        assert_eq!(callback("down"), "onKeyDown");
        assert_eq!(callback("up"), "onKeyUp");
        assert_eq!(callback("long-press"), "");
    }

    #[test]
    fn parse_events_sorts_pairs() {
        let log = "KEYCODE_STEM_2 onKeyUp\n\
                   ignored line\n\
                   KEYCODE_STEM_PRIMARY onKeyDown\n";
        assert_eq!(
            parse_events(log),
            vec![
                ("KEYCODE_STEM_2".to_string(), "onKeyUp".to_string()),
                ("KEYCODE_STEM_PRIMARY".to_string(), "onKeyDown".to_string()),
            ]
        );
    }

    #[test]
    fn observable_detects_expected_callback() {
        let log = "KEYCODE_STEM_PRIMARY onKeyDown\nKEYCODE_STEM_PRIMARY onKeyUp\n";
        assert!(observable(log, "onKeyUp"));
        assert!(!observable(log, "onKeyLongPress"));
    }

    #[test]
    fn summary_counts_callbacks() {
        let events = vec![
            ("KEYCODE_STEM_PRIMARY".to_string(), "onKeyDown".to_string()),
            ("KEYCODE_STEM_PRIMARY".to_string(), "onKeyUp".to_string()),
            ("KEYCODE_POWER".to_string(), "onKeyDown".to_string()),
        ];
        assert_eq!(summary(&events), "3 event(s): 2 onKeyDown, 1 onKeyUp");
    }

    #[test]
    fn empty_input_stays_empty() {
        assert!(parse_events("").is_empty());
        assert!(!observable("", "onKeyDown"));
        assert_eq!(summary(&[]), "0 event(s): 0 onKeyDown, 0 onKeyUp");
    }
}
