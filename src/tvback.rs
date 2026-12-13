//! TV remote Back navigation (RS-757).
//!
//! On a TV the D-pad focus is the only cursor, so leaving a nested screen with
//! Back must put focus back on the control that opened it. This module models
//! the screen stack, builds the adb Back command, reads the focused control
//! out of a `dumpsys` line, and checks that focus was restored.
//!
//! Everything is std only and free of crate references, so the file compiles
//! and tests on its own as a crate root.

/// Marker `dumpsys` prints for the currently focused view.
const FOCUS_MARKER: &str = "mFocusedView=";

/// adb command that presses Back on one device.
pub fn command(serial: &str) -> String {
    format!("adb -s {serial} shell input keyevent KEYCODE_BACK")
}

/// Control label of the focused view, e.g. `Button#play` from
/// `mFocusedView=Button#play`.
///
/// The label ends at the first whitespace because `dumpsys` keeps further
/// fields on the same line after the focused view.
pub fn parse_focus(text: &str) -> Option<String> {
    let start = text.find(FOCUS_MARKER)? + FOCUS_MARKER.len();
    let label = text[start..].split_whitespace().next()?;
    (!label.is_empty()).then(|| label.to_string())
}

/// The screen stack with the last entry popped.
///
/// The root screen has nothing under it, so Back keeps a one-entry stack (and
/// an empty one stays empty) instead of underflowing.
pub fn back(sequence: &[String]) -> Vec<String> {
    if sequence.len() <= 1 {
        return sequence.to_vec();
    }
    sequence[..sequence.len() - 1].to_vec()
}

/// Apply Back `steps` times, stopping at the root screen.
pub fn navigate(sequence: &[String], steps: usize) -> Vec<String> {
    let mut current = sequence.to_vec();
    for _ in 0..steps {
        current = back(&current);
    }
    current
}

/// Whether focus after Back equals the originating control.
///
/// Both sides accept a raw `mFocusedView=...` line or a bare label; an empty
/// or unreadable side never counts as a match.
pub fn returns_focus(before: &str, after: &str) -> bool {
    match (focus_label(before), focus_label(after)) {
        (Some(origin), Some(restored)) => origin == restored,
        _ => false,
    }
}

/// One-line overview, e.g. `3 screen(s): Home > Settings > Detail`.
pub fn summary(sequence: &[String]) -> String {
    if sequence.is_empty() {
        return "0 screen(s)".to_string();
    }
    format!("{} screen(s): {}", sequence.len(), sequence.join(" > "))
}

/// Focus label from either a dumpsys line or a bare label.
fn focus_label(text: &str) -> Option<String> {
    parse_focus(text).or_else(|| {
        let trimmed = text.trim();
        (!trimmed.is_empty()).then(|| trimmed.to_string())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stack(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| name.to_string()).collect()
    }

    #[test]
    fn command_targets_the_serial_and_back_key() {
        assert_eq!(
            command("emulator-5554"),
            "adb -s emulator-5554 shell input keyevent KEYCODE_BACK"
        );
    }

    #[test]
    fn parse_focus_reads_the_control_after_the_marker() {
        assert_eq!(
            parse_focus("mFocusedView=Button#play").as_deref(),
            Some("Button#play")
        );
        // The label ends where the next dumpsys field starts.
        assert_eq!(
            parse_focus("  mFocusedView=Button#play focused=true").as_deref(),
            Some("Button#play")
        );
    }

    #[test]
    fn parse_focus_returns_none_without_a_label() {
        assert_eq!(parse_focus(""), None);
        assert_eq!(parse_focus("mFocusedView="), None);
        assert_eq!(parse_focus("mFocusedWindow=Window#main"), None);
    }

    #[test]
    fn back_pops_the_last_screen() {
        assert_eq!(
            back(&stack(&["Home", "Settings", "Detail"])),
            stack(&["Home", "Settings"])
        );
    }

    #[test]
    fn back_keeps_the_last_screen() {
        assert_eq!(back(&stack(&["Home"])), stack(&["Home"]));
        assert!(back(&[]).is_empty());
    }

    #[test]
    fn navigate_applies_back_two_steps() {
        assert_eq!(
            navigate(&stack(&["Home", "Settings", "Detail", "Item"]), 2),
            stack(&["Home", "Settings"])
        );
        // Extra steps never go below the root screen.
        assert_eq!(
            navigate(&stack(&["Home", "Settings"]), 5),
            stack(&["Home"])
        );
    }

    #[test]
    fn returns_focus_matches_the_originating_control() {
        assert!(returns_focus(
            "mFocusedView=Button#play",
            "mFocusedView=Button#play"
        ));
        assert!(!returns_focus(
            "mFocusedView=Button#play",
            "mFocusedView=Button#search"
        ));
        // Nothing focused on either side is not a restoration.
        assert!(!returns_focus("", ""));
    }

    #[test]
    fn summary_joins_the_screen_stack() {
        assert_eq!(
            summary(&stack(&["Home", "Settings", "Detail"])),
            "3 screen(s): Home > Settings > Detail"
        );
        assert_eq!(summary(&stack(&["Home"])), "1 screen(s): Home");
    }

    #[test]
    fn empty_sequence_is_empty() {
        assert!(back(&[]).is_empty());
        assert!(navigate(&[], 3).is_empty());
        assert_eq!(summary(&[]), "0 screen(s)");
    }
}
