//! Cellular radio simulation for the emulator console.
//!
//! The emulator console accepts `adb emu radio voice <state>` to force the
//! voice service registration state, and the device answers through its
//! service-state callback. This module parses `dumpsys` service-state lines,
//! validates and normalizes states, builds the console command, and renders
//! both the callback text and a compact UI summary. Everything is std only and
//! never panics on bad input.

/// Voice and data registration state of the simulated cellular radio.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServiceState {
    pub voice: String,
    pub data: String,
}

/// States the radio understands; anything else is treated as unknown.
const KNOWN_STATES: [&str; 3] = ["in-service", "out-of-service", "emergency-only"];

/// Fallback state: a radio with no registration reports out of service.
const DEFAULT_STATE: &str = "out-of-service";

fn is_known(state: &str) -> bool {
    KNOWN_STATES.contains(&state)
}

fn default_state() -> String {
    DEFAULT_STATE.to_string()
}

/// Normalize a user-supplied state: the console takes dashes, not spaces.
///
/// Only whitespace is rewritten; case and spelling are left alone so that
/// `validate` stays the single gate for what is actually accepted.
fn normalize(state: &str) -> String {
    state.trim().replace(' ', "-")
}

/// Parse a `dumpsys` service-state line such as
/// `voice in-service data in-service`.
///
/// The line is a bag of `field value` fragments, so it is scanned pairwise
/// instead of assuming a fixed order. Unknown fields and unknown state values
/// are ignored, and each field falls back to `out-of-service` when absent.
pub fn parse(text: &str) -> ServiceState {
    let tokens: Vec<&str> = text.split_whitespace().collect();
    let mut state = ServiceState {
        voice: default_state(),
        data: default_state(),
    };
    // windows(2) yields every adjacent pair; a fragment is only applied when
    // its key is recognized and its value is a real state.
    for pair in tokens.windows(2) {
        let value = normalize(pair[1]);
        if !is_known(&value) {
            continue;
        }
        match pair[0] {
            "voice" => state.voice = value,
            "data" => state.data = value,
            _ => {}
        }
    }
    state
}

/// adb command that sets the voice registration state on the emulator.
pub fn command(serial: &str, voice: &str) -> String {
    format!("adb -s {serial} emu radio voice {}", normalize(voice))
}

/// Render the callback the fixture dispatches after a state change.
pub fn callback(state: &ServiceState) -> String {
    format!(
        "onServiceStateChanged(voice={}, data={})",
        state.voice, state.data
    )
}

/// Check that a state string is one the radio understands.
///
/// Matching is exact: the caller-facing strings are the same tokens the
/// callback prints, so a typo should be reported, not silently coerced.
pub fn validate(state: &str) -> Result<(), String> {
    if is_known(state) {
        Ok(())
    } else {
        Err(format!(
            "unknown service state {state:?}; expected one of {}",
            KNOWN_STATES.join(", ")
        ))
    }
}

/// Names of the fields that differ between two states, sorted.
///
/// The names are the struct field names so a UI can label the diff directly.
pub fn changed(before: &ServiceState, after: &ServiceState) -> Vec<String> {
    let mut fields = Vec::new();
    if before.data != after.data {
        fields.push("data".to_string());
    }
    if before.voice != after.voice {
        fields.push("voice".to_string());
    }
    // Pushed in sorted order already, but sorting keeps the contract stable if
    // a field is added later.
    fields.sort();
    fields
}

/// One voice-state change prepared for the emulator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VoiceChange {
    pub before: ServiceState,
    pub after: ServiceState,
    /// adb command that requests the change.
    pub command: String,
    /// Callback text the fixture will log.
    pub callback: String,
    /// Fields that differ, sorted.
    pub changed: Vec<String>,
}

/// Prepare a voice registration change.
///
/// The state is normalized and validated before a command is built; the data
/// state is carried over because the console command only touches voice.
pub fn voice_change(
    before: &ServiceState,
    voice: &str,
    serial: &str,
) -> Result<VoiceChange, String> {
    let normalized = normalize(voice);
    validate(&normalized)?;
    let after = ServiceState {
        voice: normalized.clone(),
        data: before.data.clone(),
    };
    Ok(VoiceChange {
        command: command(serial, &normalized),
        callback: callback(&after),
        changed: changed(before, &after),
        before: before.clone(),
        after,
    })
}

/// One-line UI summary: `voice in-service, data out-of-service`.
pub fn summary(state: &ServiceState) -> String {
    format!("voice {}, data {}", state.voice, state.data)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(voice: &str, data: &str) -> ServiceState {
        ServiceState {
            voice: voice.to_string(),
            data: data.to_string(),
        }
    }

    #[test]
    fn parse_line_reads_both_fragments() {
        let parsed = parse("ServiceState: voice in-service data emergency-only");
        assert_eq!(parsed, state("in-service", "emergency-only"));
    }

    #[test]
    fn parse_defaults_to_out_of_service() {
        let parsed = parse("ServiceState: voice unknown data");
        assert_eq!(parsed, state("out-of-service", "out-of-service"));
        assert_eq!(
            parse("no fragments here"),
            state("out-of-service", "out-of-service")
        );
    }

    #[test]
    fn command_targets_serial_and_normalizes_spaces() {
        assert_eq!(
            command("emulator-5554", "in service"),
            "adb -s emulator-5554 emu radio voice in-service"
        );
        assert_eq!(
            command("emulator-5554", "emergency-only"),
            "adb -s emulator-5554 emu radio voice emergency-only"
        );
    }

    #[test]
    fn callback_renders_fixture_text() {
        assert_eq!(
            callback(&state("in-service", "out-of-service")),
            "onServiceStateChanged(voice=in-service, data=out-of-service)"
        );
    }

    #[test]
    fn validate_accepts_known_states() {
        for known in KNOWN_STATES {
            assert!(validate(known).is_ok(), "{known} should be valid");
        }
    }

    #[test]
    fn validate_rejects_unknown_states() {
        let error = validate("in service").unwrap_err();
        assert!(error.contains("in service"));
        assert!(validate("").is_err());
        assert!(validate("IN-SERVICE").is_err());
    }

    #[test]
    fn changed_reports_voice_only() {
        let before = state("in-service", "in-service");
        let after = state("out-of-service", "in-service");
        assert_eq!(changed(&before, &after), vec!["voice"]);
    }

    #[test]
    fn changed_reports_both_sorted() {
        let before = state("in-service", "in-service");
        let after = state("emergency-only", "out-of-service");
        assert_eq!(changed(&before, &after), vec!["data", "voice"]);
    }

    #[test]
    fn changed_is_empty_when_equal() {
        let before = state("in-service", "in-service");
        assert!(changed(&before, &before.clone()).is_empty());
    }

    #[test]
    fn summary_renders_both_fields() {
        assert_eq!(
            summary(&state("in-service", "out-of-service")),
            "voice in-service, data out-of-service"
        );
    }

    #[test]
    fn empty_input_is_out_of_service() {
        let parsed = parse("");
        assert_eq!(parsed, state("out-of-service", "out-of-service"));
        assert_eq!(
            summary(&parsed),
            "voice out-of-service, data out-of-service"
        );
        assert!(changed(&parsed, &parsed.clone()).is_empty());
    }

    #[test]
    fn voice_change_prepares_command_and_callback() {
        let before = state("out-of-service", "in-service");
        let change = voice_change(&before, "in service", "emulator-5554").unwrap();
        assert_eq!(change.before, before);
        assert_eq!(change.after, state("in-service", "in-service"));
        assert_eq!(
            change.command,
            "adb -s emulator-5554 emu radio voice in-service"
        );
        assert_eq!(
            change.callback,
            "onServiceStateChanged(voice=in-service, data=in-service)"
        );
        assert_eq!(change.changed, vec!["voice"]);
    }

    #[test]
    fn voice_change_rejects_unknown_and_reports_no_change() {
        let before = state("in-service", "in-service");
        assert!(voice_change(&before, "half", "serial").is_err());
        let same = voice_change(&before, "in-service", "serial").unwrap();
        assert!(same.changed.is_empty());
        assert_eq!(same.after, before);
    }
}
