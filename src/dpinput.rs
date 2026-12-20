//! Directional-pad input for TV-style device fixtures.
//!
//! A TV has no touch screen, so the only way to drive it is to move focus
//! between focusable views and activate whichever one is focused. Focus
//! movement is kept as a pure index update here; adb commands are built only
//! at the edge where they are actually sent.
//!
//! Key names are matched case-insensitively so callers can pass either UI
//! labels ("Up") or catalog names ("up") without normalizing first.

/// Supported key names and the Android key codes they send.
const KEYCODES: [(&str, &str); 6] = [
    ("up", "KEYCODE_DPAD_UP"),
    ("down", "KEYCODE_DPAD_DOWN"),
    ("left", "KEYCODE_DPAD_LEFT"),
    ("right", "KEYCODE_DPAD_RIGHT"),
    ("center", "KEYCODE_DPAD_CENTER"),
    ("back", "KEYCODE_BACK"),
];

/// Android key code for a directional-pad name, case-insensitively.
pub fn keyevent(key: &str) -> Option<&'static str> {
    KEYCODES
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(key))
        .map(|(_, code)| *code)
}

/// Build the adb command that sends `key` to the device `serial`.
pub fn command(serial: &str, key: &str) -> Option<String> {
    let code = keyevent(key)?;
    Some(format!(
        "adb -s {serial} shell input keyevent {code}"
    ))
}

/// Move focus in `focusables`, wrapping at both ends.
///
/// Up/left move to the previous item and down/right to the next. Center,
/// back and unknown keys leave focus alone. An empty list has no focus, so it
/// always reports index zero.
pub fn focus_move(focusables: &[String], current: usize, key: &str) -> usize {
    let len = focusables.len();
    if len == 0 {
        return 0;
    }

    // A stale index can survive a list shrinking; normalize before doing the
    // wrap arithmetic so callers never see a panic or an out-of-range result.
    let current = current % len;
    match keyevent(key) {
        Some("KEYCODE_DPAD_UP" | "KEYCODE_DPAD_LEFT") => {
            if current == 0 {
                len - 1
            } else {
                current - 1
            }
        }
        Some("KEYCODE_DPAD_DOWN" | "KEYCODE_DPAD_RIGHT") => (current + 1) % len,
        _ => current,
    }
}

/// Activate the focused item on the fixture.
pub fn activate(focused: &str) -> String {
    format!("clicked {focused}")
}

/// Result of one directional-pad press.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Press {
    /// adb command that sends the key.
    pub command: String,
    /// Whether focus moved.
    pub moved: bool,
    /// Item focused after the press.
    pub focused: Option<String>,
    /// Text the fixture should log after a center press.
    pub activated: Option<String>,
}

/// Focus state on a TV fixture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Focus {
    pub focusables: Vec<String>,
    pub current: usize,
}

impl Focus {
    /// Start with focus on the first item.
    pub fn new(focusables: Vec<String>) -> Self {
        Self {
            focusables,
            current: 0,
        }
    }

    /// Apply one key press and report what the device should do.
    ///
    /// Returns `None` for an unknown key, leaving the focus untouched. A
    /// center press does not move focus but activates the focused item.
    pub fn press(&mut self, serial: &str, key: &str) -> Option<Press> {
        let command = command(serial, key)?;
        let before = self.current;
        self.current = focus_move(&self.focusables, self.current, key);
        let focused = self.focusables.get(self.current).cloned();
        Some(Press {
            activated: match keyevent(key) {
                Some("KEYCODE_DPAD_CENTER") => focused.as_deref().map(activate),
                _ => None,
            },
            moved: before != self.current,
            focused,
            command,
        })
    }

    /// `summary` of the current focus.
    pub fn summary(&self) -> String {
        summary(&self.focusables, self.current)
    }
}

/// One-line focus state, for example `3 focusable(s), focus on b`.
pub fn summary(focusables: &[String], current: usize) -> String {
    if focusables.is_empty() {
        return "0 focusable(s), no focus".to_string();
    }

    // Normalize like focus_move so the summary names the item a directional
    // press would actually move from.
    let focused = &focusables[current % focusables.len()];
    format!("{} focusable(s), focus on {focused}", focusables.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keyevent_maps_each_dpad_name_and_rejects_unknown() {
        assert_eq!(keyevent("up"), Some("KEYCODE_DPAD_UP"));
        assert_eq!(keyevent("down"), Some("KEYCODE_DPAD_DOWN"));
        assert_eq!(keyevent("left"), Some("KEYCODE_DPAD_LEFT"));
        assert_eq!(keyevent("right"), Some("KEYCODE_DPAD_RIGHT"));
        assert_eq!(keyevent("center"), Some("KEYCODE_DPAD_CENTER"));
        assert_eq!(keyevent("back"), Some("KEYCODE_BACK"));
        assert_eq!(keyevent("UP"), Some("KEYCODE_DPAD_UP"));
        assert_eq!(keyevent("home"), None);
    }

    #[test]
    fn command_uses_serial_and_known_key_only() {
        assert_eq!(
            command("emulator-5554", "center"),
            Some(
                "adb -s emulator-5554 shell input keyevent KEYCODE_DPAD_CENTER"
                    .to_string()
            )
        );
        assert_eq!(command("emulator-5554", "home"), None);
    }

    #[test]
    fn focus_next_wraps() {
        let items = strings(&["a", "b", "c"]);
        assert_eq!(focus_move(&items, 0, "down"), 1);
        assert_eq!(focus_move(&items, 2, "down"), 0);
        assert_eq!(focus_move(&items, 2, "right"), 0);
    }

    #[test]
    fn focus_previous_wraps() {
        let items = strings(&["a", "b", "c"]);
        assert_eq!(focus_move(&items, 2, "up"), 1);
        assert_eq!(focus_move(&items, 0, "up"), 2);
        assert_eq!(focus_move(&items, 0, "left"), 2);
    }

    #[test]
    fn center_and_back_stay() {
        let items = strings(&["a", "b", "c"]);
        assert_eq!(focus_move(&items, 1, "center"), 1);
        assert_eq!(focus_move(&items, 1, "back"), 1);
    }

    #[test]
    fn unknown_key_stays() {
        let items = strings(&["a", "b", "c"]);
        assert_eq!(focus_move(&items, 1, "home"), 1);
    }

    #[test]
    fn empty_focus_list_has_no_focus() {
        assert_eq!(focus_move(&[], 0, "down"), 0);
        assert_eq!(focus_move(&[], 7, "up"), 0);
    }

    #[test]
    fn activate_reports_clicked_item() {
        assert_eq!(activate("Play"), "clicked Play");
    }

    #[test]
    fn summary_names_focused_item() {
        let items = strings(&["a", "b", "c"]);
        assert_eq!(summary(&items, 1), "3 focusable(s), focus on b");
    }

    #[test]
    fn summary_of_empty_list() {
        assert_eq!(summary(&[], 0), "0 focusable(s), no focus");
    }

    fn strings(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| value.to_string()).collect()
    }

    #[test]
    fn focus_moves_wraps_and_activates() {
        let mut focus = Focus::new(strings(&["a", "b", "c"]));
        assert_eq!(focus.summary(), "3 focusable(s), focus on a");

        let down = focus.press("emulator-5554", "down").unwrap();
        assert!(down.moved);
        assert_eq!(down.focused.as_deref(), Some("b"));
        assert_eq!(down.activated, None);
        assert_eq!(
            down.command,
            "adb -s emulator-5554 shell input keyevent KEYCODE_DPAD_DOWN"
        );

        // Up from the first item wraps to the last.
        focus.press("serial", "up").unwrap();
        focus.press("serial", "up").unwrap();
        assert_eq!(focus.current, 2);

        // Center activates without moving.
        let center = focus.press("serial", "center").unwrap();
        assert!(!center.moved);
        assert_eq!(center.activated, Some("clicked c".to_string()));
        assert_eq!(focus.current, 2);
    }

    #[test]
    fn focus_ignores_unknown_keys_and_empty_lists() {
        let mut focus = Focus::new(strings(&["a"]));
        assert_eq!(focus.press("serial", "bogus"), None);
        assert_eq!(focus.current, 0);

        let mut empty = Focus::new(Vec::new());
        let press = empty.press("serial", "down").unwrap();
        assert!(!press.moved);
        assert_eq!(press.activated, None);
        assert_eq!(empty.summary(), "0 focusable(s), no focus");
    }
}
