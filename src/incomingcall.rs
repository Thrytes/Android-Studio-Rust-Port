//! Simulate an incoming call and read back the device's call state.
//!
//! The emulator console can place and cancel a GSM call, while the telephony
//! registry reports the resulting state as `mCallState`/`mCallIncomingNumber`
//! fields. This module builds those adb commands and parses the dump, so the
//! UI can place a call, answer it and watch RINGING -> OFFHOOK -> IDLE without
//! a real phone. Everything is plain string work. This file compiles on its
//! own with `rustc --edition 2021 --test src/incomingcall.rs`.

/// One call as reported by the device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Call {
    /// Incoming number, empty when the device reported none.
    pub number: String,
    /// Lowercase call state: `ringing`, `active` or `idle`.
    pub state: String,
}

/// adb command that places a simulated incoming call.
///
/// The number is passed through unchanged so the device decides how to
/// display it.
pub fn place(serial: &str, number: &str) -> String {
    format!("adb -s {serial} emu gsm call {number}")
}

/// adb command that ends the simulated call.
///
/// The emulator console has no per-call id, so the serial alone selects the
/// device.
pub fn end(serial: &str) -> String {
    format!("adb -s {serial} emu gsm cancel")
}

/// Key event that answers the ringing call on the shell.
///
/// Answering goes through `input`, not the emulator console, so no device
/// serial is needed: adb picks the only connected device.
pub fn answer() -> &'static str {
    "adb shell input keyevent KEYCODE_CALL"
}

/// Call states in the order a placed call moves through them.
///
/// Uppercase because these are the names the telephony dump uses; `parse`
/// lowercases them for the UI.
pub fn transitions() -> &'static [&'static str] {
    &["RINGING", "OFFHOOK", "IDLE"]
}

/// Parse `mCallState`/`mCallIncomingNumber` fields out of a telephony dump.
///
/// Fields may appear anywhere in the text and are whitespace separated, so a
/// full `dumpsys telephony.registry` output works as well as a short stub.
/// Later occurrences win, matching the dump's newest-entry-last layout.
/// Missing fields fall back to an idle call with no number.
pub fn parse(text: &str) -> Call {
    let mut call = Call {
        number: String::new(),
        state: "idle".to_string(),
    };

    for field in text.split_whitespace() {
        if let Some((key, value)) = field.split_once('=') {
            match key {
                "mCallState" => call.state = state_name(value).to_string(),
                "mCallIncomingNumber" => call.number = value.to_string(),
                // Other registry fields are irrelevant to the call view.
                _ => {}
            }
        }
    }

    call
}

/// Map the numeric `mCallState` value to a display name.
fn state_name(raw: &str) -> &'static str {
    match raw {
        "1" => "ringing",
        "2" => "active",
        // 0 is idle; unknown values are also shown as idle rather than
        // inventing a state the UI has no rendering for.
        _ => "idle",
    }
}

/// One-line description of a call, for example `12345: ringing`.
pub fn summary(call: &Call) -> String {
    format!("{}: {}", call.number, call.state)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ringing_call() {
        assert_eq!(
            parse("mCallState=1 mCallIncomingNumber=12345"),
            Call {
                number: "12345".to_string(),
                state: "ringing".to_string(),
            }
        );
    }

    #[test]
    fn parses_active_call() {
        let call = parse("mCallState=2 mCallIncomingNumber=12345");
        assert_eq!(call.state, "active");
        assert_eq!(call.number, "12345");
    }

    #[test]
    fn parses_idle_call() {
        let call = parse("mCallState=0 mCallIncomingNumber=");
        assert_eq!(call.state, "idle");
        assert_eq!(call.number, "");
    }

    #[test]
    fn parses_default_for_unknown_state() {
        let call = parse("mCallState=9");
        assert_eq!(
            call,
            Call {
                number: String::new(),
                state: "idle".to_string(),
            }
        );
    }

    #[test]
    fn builds_place_command() {
        assert_eq!(
            place("emulator-5554", "12345"),
            "adb -s emulator-5554 emu gsm call 12345"
        );
    }

    #[test]
    fn builds_end_command() {
        assert_eq!(end("emulator-5554"), "adb -s emulator-5554 emu gsm cancel");
    }

    #[test]
    fn answer_is_a_static_key_event() {
        assert_eq!(answer(), "adb shell input keyevent KEYCODE_CALL");
    }

    #[test]
    fn transitions_are_in_call_order() {
        assert_eq!(transitions(), &["RINGING", "OFFHOOK", "IDLE"]);
    }

    #[test]
    fn summarizes_number_and_state() {
        let call = Call {
            number: "12345".to_string(),
            state: "ringing".to_string(),
        };
        assert_eq!(summary(&call), "12345: ringing");
    }

    #[test]
    fn empty_text_is_an_idle_call() {
        assert_eq!(
            parse(""),
            Call {
                number: String::new(),
                state: "idle".to_string(),
            }
        );
    }
}
