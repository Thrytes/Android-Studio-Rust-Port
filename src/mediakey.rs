//! Virtual headset and media-button injection for a running device.
//!
//! A headset button is just another Android media key. This module maps the
//! friendly button names used by the emulator UI to their `KEYCODE_*` names,
//! builds the adb command that injects one, and translates the key into the
//! action a media-session fixture should report.
//!
//! Everything is plain string work, so the whole sequence is testable without
//! a device. The file also compiles as its own crate root with
//! `rustc --edition 2021 --test src/mediakey.rs`.

/// Supported button names and their Android key codes.
///
/// Entries are kept in Android key-code order (volume 24/25, headset 79, play
/// 85, next 87, previous 88, pause 127). `summary` uses that order so its line
/// reads like the media-key stream a device sees, rather than an arbitrary
/// alphabetical order.
const KEYCODES: [(&str, &str); 7] = [
    ("volume-up", "VOLUME_UP"),
    ("volume-down", "VOLUME_DOWN"),
    ("headset", "HEADSET_HOOK"),
    ("play", "MEDIA_PLAY_PAUSE"),
    ("next", "MEDIA_NEXT"),
    ("prev", "MEDIA_PREVIOUS"),
    ("pause", "MEDIA_PAUSE"),
];

/// Android key code for a button name, case-insensitively.
pub fn keyevent(button: &str) -> Option<&'static str> {
    KEYCODES
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(button))
        .map(|(_, code)| *code)
}

/// Build the adb command that injects `button` into the device `serial`.
pub fn command(serial: &str, button: &str) -> Option<String> {
    let code = keyevent(button)?;
    Some(format!("adb -s {serial} shell input keyevent {code}"))
}

/// Media-session action reported for an Android key code.
///
/// The fixture only understands the standard playback and volume actions;
/// keys without a matching action, including the headset hook, are `unknown`.
pub fn media_session_action(key: &str) -> &'static str {
    match key {
        "MEDIA_PLAY_PAUSE" => "play",
        "MEDIA_PAUSE" => "pause",
        "MEDIA_NEXT" => "skipToNext",
        "MEDIA_PREVIOUS" => "skipToPrevious",
        "VOLUME_UP" => "volumeUp",
        "VOLUME_DOWN" => "volumeDown",
        _ => "unknown",
    }
}

/// Callback line a media-session fixture emits for `action`.
pub fn callback(action: &str) -> String {
    format!("onPlaybackStateChanged({action})")
}

/// One injected media button and what the fixture should report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Press {
    pub button: String,
    pub key: &'static str,
    pub command: String,
    /// Media-session action, `unknown` when the fixture ignores the key.
    pub action: &'static str,
    /// Callback line the fixture emits.
    pub callback: String,
}

/// Prepare one media-button press for `serial`.
///
/// `None` for an unknown button: no command is invented.
pub fn press(serial: &str, button: &str) -> Option<Press> {
    let key = keyevent(button)?;
    let action = media_session_action(key);
    Some(Press {
        button: button.to_string(),
        key,
        command: command(serial, button)?,
        action,
        callback: callback(action),
    })
}

/// One-line button inventory, for example `3 button(s): play, next, pause`.
///
/// Sorting a copy keeps the caller's event list untouched and makes the line
/// stable no matter which order the buttons were injected. Duplicates are kept
/// because every press is a separate event.
pub fn summary(buttons: &[String]) -> String {
    let mut sorted = buttons.to_vec();
    sorted.sort_by(|left, right| {
        button_rank(left)
            .cmp(&button_rank(right))
            .then_with(|| left.cmp(right))
    });

    if sorted.is_empty() {
        return "0 button(s)".to_string();
    }
    format!("{} button(s): {}", sorted.len(), sorted.join(", "))
}

/// Position of a known button in `KEYCODES`; unknown names sort after them.
fn button_rank(button: &str) -> usize {
    KEYCODES
        .iter()
        .position(|(name, _)| name.eq_ignore_ascii_case(button))
        .unwrap_or(KEYCODES.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| value.to_string()).collect()
    }

    #[test]
    fn keyevent_maps_each_button_and_ignores_case() {
        assert_eq!(keyevent("play"), Some("MEDIA_PLAY_PAUSE"));
        assert_eq!(keyevent("pause"), Some("MEDIA_PAUSE"));
        assert_eq!(keyevent("next"), Some("MEDIA_NEXT"));
        assert_eq!(keyevent("prev"), Some("MEDIA_PREVIOUS"));
        assert_eq!(keyevent("volume-up"), Some("VOLUME_UP"));
        assert_eq!(keyevent("volume-down"), Some("VOLUME_DOWN"));
        assert_eq!(keyevent("headset"), Some("HEADSET_HOOK"));
        assert_eq!(keyevent("PLAY"), Some("MEDIA_PLAY_PAUSE"));
    }

    #[test]
    fn keyevent_rejects_unknown_buttons() {
        assert_eq!(keyevent("home"), None);
        assert_eq!(keyevent(""), None);
    }

    #[test]
    fn command_targets_the_serial_for_a_known_button() {
        assert_eq!(
            command("emulator-5554", "next"),
            Some("adb -s emulator-5554 shell input keyevent MEDIA_NEXT".to_string())
        );
    }

    #[test]
    fn command_is_none_for_an_unknown_button() {
        assert_eq!(command("emulator-5554", "home"), None);
    }

    #[test]
    fn media_session_maps_supported_keys() {
        assert_eq!(media_session_action("MEDIA_PLAY_PAUSE"), "play");
        assert_eq!(media_session_action("MEDIA_PAUSE"), "pause");
        assert_eq!(media_session_action("MEDIA_NEXT"), "skipToNext");
        assert_eq!(media_session_action("MEDIA_PREVIOUS"), "skipToPrevious");
        assert_eq!(media_session_action("VOLUME_UP"), "volumeUp");
        assert_eq!(media_session_action("VOLUME_DOWN"), "volumeDown");
    }

    #[test]
    fn media_session_reports_unknown_for_other_keys() {
        assert_eq!(media_session_action("HEADSET_HOOK"), "unknown");
        assert_eq!(media_session_action("KEYCODE_HOME"), "unknown");
    }

    #[test]
    fn callback_wraps_the_action() {
        assert_eq!(callback("play"), "onPlaybackStateChanged(play)");
        assert_eq!(callback("skipToNext"), "onPlaybackStateChanged(skipToNext)");
    }

    #[test]
    fn summary_sorts_buttons_by_key_code() {
        let buttons = strings(&["pause", "play", "next"]);
        assert_eq!(summary(&buttons), "3 button(s): play, next, pause");
    }

    #[test]
    fn summary_of_empty_list_has_no_trailing_separator() {
        assert_eq!(summary(&[]), "0 button(s)");
    }

    #[test]
    fn press_pairs_the_command_with_its_callback() {
        let play = press("emulator-5554", "PLAY").unwrap();
        assert_eq!(play.button, "PLAY");
        assert_eq!(play.key, "MEDIA_PLAY_PAUSE");
        assert_eq!(
            play.command,
            "adb -s emulator-5554 shell input keyevent MEDIA_PLAY_PAUSE"
        );
        assert_eq!(play.action, "play");
        assert_eq!(play.callback, "onPlaybackStateChanged(play)");

        // The headset hook is a supported key without a fixture action.
        let headset = press("serial", "headset").unwrap();
        assert_eq!(headset.action, "unknown");
        assert_eq!(headset.callback, "onPlaybackStateChanged(unknown)");
        assert!(press("serial", "home").is_none());
    }
}
