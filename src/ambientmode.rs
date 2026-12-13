//! Watch ambient mode for the Wear device tools (RS-752).
//!
//! A Wear watch drops into ambient mode when the wrist goes down or the screen
//! times out: the watch face dims, animations stop, and the UI shifts pixels
//! periodically so static elements do not burn into the panel. This module
//! builds the adb commands that enter and leave ambient mode, reads the state
//! back out of a watchface dump, describes what the fixture should show in
//! each state, and reports the burn-in shift interval.
//!
//! Everything is std only and free of crate references, so the file can be
//! compiled and tested on its own as a crate root.

/// Intent the Wear shell broadcasts to put the watch in ambient mode.
const AMBIENT_ACTION: &str = "com.google.android.wearable.action.AMBIENT";

/// Burn-in protection shifts the ambient UI once a minute.
const BURN_IN_SHIFT_MS: u64 = 60_000;

/// adb command that enters ambient mode on `serial`.
pub fn enter_command(serial: &str) -> String {
    format!("adb -s {serial} shell am broadcast -a {AMBIENT_ACTION}")
}

/// adb command that leaves ambient mode.
///
/// Waking the screen is enough: the watch returns to its interactive face.
pub fn exit_command(serial: &str) -> String {
    format!("adb -s {serial} shell input keyevent KEYCODE_WAKEUP")
}

/// Watch state reported by `text`.
///
/// Returns one of `ambient`, `interactive`, `low-power` or `unknown`. A
/// watchface dump carries either a `state=<name>` field or the boolean
/// `isAmbient=true|false` flag. Explicit state fields win over the boolean so a
/// dump containing both is read the way the watchface meant it. Matching is
/// case-insensitive because dumps mix `isAmbient` with lower-case keys.
pub fn parse_state(text: &str) -> &'static str {
    let lower = text.to_ascii_lowercase();
    if lower.contains("state=ambient") {
        return "ambient";
    }
    if lower.contains("state=low-power") || lower.contains("state=low_power") {
        return "low-power";
    }
    if lower.contains("state=interactive") {
        return "interactive";
    }
    if lower.contains("isambient=true") {
        return "ambient";
    }
    if lower.contains("islowpower=true") {
        return "low-power";
    }
    if lower.contains("isambient=false") {
        return "interactive";
    }
    "unknown"
}

/// Description lines for the fixture UI in `state`.
///
/// Ambient mode shows a dimmed, static watch face; every other state is
/// interactive. The ambient lines are exactly the three properties the parity
/// check looks for: dimmed colours, no animations and burn-in protection.
pub fn ui(state: &str) -> Vec<String> {
    if state == "ambient" {
        vec![
            "dimmed colors".to_string(),
            "no animations".to_string(),
            "burn-in protection".to_string(),
        ]
    } else {
        vec![
            "full brightness".to_string(),
            "animations enabled".to_string(),
            "touch input active".to_string(),
        ]
    }
}

/// Interval between burn-in pixel shifts, in milliseconds.
///
/// Only ambient mode shifts the UI. Interactive mode returns 0 so callers can
/// treat the timer as disabled.
pub fn timeout_ms(is_ambient: bool) -> u64 {
    if is_ambient {
        BURN_IN_SHIFT_MS
    } else {
        0
    }
}

/// Whether an ambient UI dump mentions burn-in protection.
pub fn burns_in(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains("burn-in") || lower.contains("burn in")
}

/// One-line overview such as `ambient: 3 UI element(s)`.
pub fn summary(state: &str) -> String {
    format!("{state}: {} UI element(s)", ui(state).len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enter_command_broadcasts_the_ambient_intent() {
        assert_eq!(
            enter_command("watch-1"),
            "adb -s watch-1 shell am broadcast -a com.google.android.wearable.action.AMBIENT"
        );
    }

    #[test]
    fn exit_command_wakes_the_screen() {
        assert_eq!(
            exit_command("watch-1"),
            "adb -s watch-1 shell input keyevent KEYCODE_WAKEUP"
        );
    }

    #[test]
    fn parse_ambient_from_state_field() {
        assert_eq!(parse_state("watchface state=ambient"), "ambient");
    }

    #[test]
    fn parse_ambient_from_boolean_flag() {
        assert_eq!(parse_state("isAmbient=true"), "ambient");
        assert_eq!(parse_state("isAmbient=false"), "interactive");
    }

    #[test]
    fn parse_interactive() {
        assert_eq!(parse_state("watchface state=interactive"), "interactive");
    }

    #[test]
    fn parse_low_power() {
        assert_eq!(parse_state("watchface state=low-power"), "low-power");
    }

    #[test]
    fn parse_unknown() {
        assert_eq!(parse_state("watchface state=dozing"), "unknown");
    }

    #[test]
    fn ui_ambient_is_dimmed_and_static() {
        let lines = ui("ambient");
        assert_eq!(lines.len(), 3);
        assert!(lines.iter().any(|line| line.contains("dimmed")));
        assert!(lines.iter().any(|line| line.contains("no animations")));
        assert!(lines.iter().any(|line| line.contains("burn-in protection")));
    }

    #[test]
    fn ui_interactive_is_full_motion() {
        let lines = ui("interactive");
        assert_eq!(lines.len(), 3);
        assert!(lines.iter().any(|line| line.contains("full brightness")));
        assert!(lines.iter().any(|line| line.contains("animations enabled")));
        assert!(lines.iter().any(|line| line.contains("touch input")));
    }

    #[test]
    fn timeout_is_one_minute_only_in_ambient() {
        assert_eq!(timeout_ms(true), 60_000);
        assert_eq!(timeout_ms(false), 0);
    }

    #[test]
    fn burns_in_reads_the_protection_note() {
        assert!(burns_in("ambient ui: burn-in protection active"));
        assert!(!burns_in("ambient ui: dimmed colors"));
    }

    #[test]
    fn summary_counts_ui_elements() {
        assert_eq!(summary("ambient"), "ambient: 3 UI element(s)");
        assert_eq!(summary("interactive"), "interactive: 3 UI element(s)");
    }

    #[test]
    fn empty_text_is_unknown() {
        assert_eq!(parse_state(""), "unknown");
        assert!(!burns_in(""));
    }
}
