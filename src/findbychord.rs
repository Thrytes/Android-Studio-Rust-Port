//! Find action by shortcut: press a chord in settings and list the actions
//! bound to it.
//!
//! The keymap page holds bindings as plain `(chord, action)` pairs. Users and
//! platforms spell the same chord differently (`shift+ctrl+w`, `Ctrl+Shift+W`,
//! `cmd+k`), so every chord is first reduced to one canonical form: modifiers
//! in Ctrl, Alt, Shift, Meta order, then the uppercase key, joined with `+`.
//! Once normalized, "which actions use this chord" is a filter and "which
//! chords are overloaded" is a grouping.

use std::collections::{BTreeMap, BTreeSet};

/// Canonical spelling of a chord: `ctrl+shift+w` -> `Ctrl+Shift+W`.
///
/// Modifier order is fixed because the same chord is written in every order
/// by different platforms and users; the key is uppercased so `f5` and `F5`
/// are the same binding.
pub fn normalize(chord: &str) -> String {
    let mut ctrl = false;
    let mut alt = false;
    let mut shift = false;
    let mut meta = false;
    let mut key = String::new();

    for part in chord.split('+') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        match part.to_ascii_lowercase().as_str() {
            // Platform spellings of one modifier are folded together.
            "ctrl" | "control" => ctrl = true,
            "alt" | "option" => alt = true,
            "shift" => shift = true,
            "meta" | "cmd" | "command" | "super" | "win" => meta = true,
            _ => key = part.to_uppercase(),
        }
    }

    let mut parts = Vec::new();
    if ctrl {
        parts.push("Ctrl");
    }
    if alt {
        parts.push("Alt");
    }
    if shift {
        parts.push("Shift");
    }
    if meta {
        parts.push("Meta");
    }
    if !key.is_empty() {
        parts.push(&key);
    }
    parts.join("+")
}

/// Parse keymap text, one `chord action` binding per line.
///
/// The chord is the first whitespace-delimited token; everything after it is
/// the action name, since action ids may contain spaces. Blank lines and lines
/// without an action are ignored. The result is sorted by chord then action so
/// callers can compare and display it deterministically.
pub fn parse(text: &str) -> Vec<(String, String)> {
    let mut bindings = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let Some((chord, action)) = line.split_once(char::is_whitespace) else {
            continue;
        };
        let action = action.trim();
        if action.is_empty() {
            continue;
        }
        bindings.push((normalize(chord), action.to_string()));
    }
    bindings.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    bindings
}

/// Actions bound to `chord`, sorted and de-duplicated.
///
/// The query goes through the same normalization as stored bindings, so the
/// chord may be typed in any modifier order or casing.
pub fn actions_for(bindings: &[(String, String)], chord: &str) -> Vec<String> {
    let chord = normalize(chord);
    bindings
        .iter()
        .filter(|(bound, _)| normalize(bound) == chord)
        .map(|(_, action)| action.clone())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

/// One-line answer for the settings search box: the actions bound to `chord`.
///
/// The query is normalized first, so any modifier order or casing is accepted.
/// An unbound chord still answers with its canonical spelling instead of an
/// empty string, which is what the search field shows.
pub fn lookup(bindings: &[(String, String)], chord: &str) -> String {
    let normalized = normalize(chord);
    let actions = actions_for(bindings, chord);
    if actions.is_empty() {
        format!("{normalized} -> no action")
    } else {
        format!("{normalized} -> {}", actions.join(", "))
    }
}

/// Chords bound to more than one distinct action, sorted by chord.
///
/// Each entry carries its conflicting actions sorted. A chord bound twice to
/// the same action is not a conflict.
pub fn conflicts(bindings: &[(String, String)]) -> Vec<(String, Vec<String>)> {
    let mut by_chord: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for (chord, action) in bindings {
        by_chord
            .entry(normalize(chord))
            .or_default()
            .insert(action.clone());
    }
    by_chord
        .into_iter()
        .filter(|(_, actions)| actions.len() > 1)
        .map(|(chord, actions)| (chord, actions.into_iter().collect()))
        .collect()
}

/// One-line count for the settings footer, e.g.
/// `6 binding(s): 2 conflict chord(s)`.
pub fn summary(bindings: &[(String, String)]) -> String {
    format!(
        "{} binding(s): {} conflict chord(s)",
        bindings.len(),
        conflicts(bindings).len()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pairs(items: &[(&str, &str)]) -> Vec<(String, String)> {
        items
            .iter()
            .map(|(chord, action)| (chord.to_string(), action.to_string()))
            .collect()
    }

    #[test]
    fn normalize_orders_modifiers() {
        assert_eq!(normalize("ctrl+w"), "Ctrl+W");
        assert_eq!(normalize("shift+ctrl+w"), "Ctrl+Shift+W");
        assert_eq!(normalize("meta+shift+alt+ctrl+k"), "Ctrl+Alt+Shift+Meta+K");
    }

    #[test]
    fn normalize_single_key() {
        assert_eq!(normalize("f5"), "F5");
        assert_eq!(normalize(" Escape "), "ESCAPE");
        assert_eq!(normalize(""), "");
    }

    #[test]
    fn parse_sorts_by_chord_then_action() {
        let text = "Ctrl+S save\nctrl+w close-tab\nCtrl+W close-window\n\nCtrl+S save-all\n";
        assert_eq!(
            parse(text),
            pairs(&[
                ("Ctrl+S", "save"),
                ("Ctrl+S", "save-all"),
                ("Ctrl+W", "close-tab"),
                ("Ctrl+W", "close-window"),
            ])
        );
    }

    #[test]
    fn actions_for_finds_normalized_chord() {
        let bindings = pairs(&[
            ("Ctrl+W", "close-tab"),
            ("Ctrl+W", "close-window"),
            ("Ctrl+S", "save"),
        ]);
        assert_eq!(
            actions_for(&bindings, "ctrl+w"),
            vec!["close-tab".to_string(), "close-window".to_string()]
        );
    }

    #[test]
    fn actions_for_missing_chord_is_empty() {
        let bindings = pairs(&[("Ctrl+W", "close-tab")]);
        assert!(actions_for(&bindings, "Ctrl+Q").is_empty());
        assert!(actions_for(&bindings, "Shift+Ctrl+W").is_empty());
    }

    #[test]
    fn conflicts_none_when_actions_are_unique() {
        let bindings = pairs(&[
            ("Ctrl+W", "close-tab"),
            ("Ctrl+S", "save"),
            ("Ctrl+W", "close-tab"),
        ]);
        assert_eq!(conflicts(&bindings), Vec::new());
    }

    #[test]
    fn conflicts_reports_chord_with_multiple_actions() {
        let bindings = pairs(&[
            ("Ctrl+W", "close-window"),
            ("Ctrl+W", "close-tab"),
            ("Ctrl+S", "save"),
        ]);
        assert_eq!(
            conflicts(&bindings),
            vec![(
                "Ctrl+W".to_string(),
                vec!["close-tab".to_string(), "close-window".to_string()],
            )]
        );
    }

    #[test]
    fn lookup_answers_with_actions_or_none() {
        let bindings = pairs(&[
            ("Ctrl+W", "close-tab"),
            ("Ctrl+W", "close-window"),
            ("Ctrl+S", "save"),
        ]);
        assert_eq!(
            lookup(&bindings, "ctrl+w"),
            "Ctrl+W -> close-tab, close-window"
        );
        assert_eq!(
            lookup(&bindings, "shift+ctrl+w"),
            "Ctrl+Shift+W -> no action"
        );
        assert_eq!(lookup(&[], "f5"), "F5 -> no action");
    }

    #[test]
    fn summary_counts_bindings_and_conflict_chords() {
        let bindings = pairs(&[
            ("Ctrl+W", "close-tab"),
            ("Ctrl+W", "close-window"),
            ("Ctrl+S", "save"),
            ("Ctrl+S", "save-all"),
            ("Ctrl+Q", "quit"),
            ("Ctrl+Q", "quit"),
        ]);
        assert_eq!(summary(&bindings), "6 binding(s): 2 conflict chord(s)");
    }

    #[test]
    fn empty_input() {
        assert_eq!(parse(""), Vec::new());
        assert!(conflicts(&[]).is_empty());
        assert!(actions_for(&[], "Ctrl+W").is_empty());
        assert_eq!(summary(&[]), "0 binding(s): 0 conflict chord(s)");
    }
}
