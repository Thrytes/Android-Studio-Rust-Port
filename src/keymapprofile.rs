//! Switchable keymap profiles.
//!
//! A profile is a named list of [`Binding`]s. Chords are normalized on the way
//! in, so `ctrl+w` and `Ctrl+W` compare equal and [`action_for`] can look up a
//! shortcut from plain text. Two profiles may bind the same chord to different
//! actions; [`switch`] picks the active profile by name.

use std::collections::BTreeMap;

/// One shortcut bound to an action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Binding {
    /// Normalized chord such as `Ctrl+W`.
    pub chord: String,
    /// Action invoked by the chord, such as `close-tab`.
    pub action: String,
}

/// Canonicalize a key name.
///
/// A lone ASCII letter and a letter followed only by digits (`f11`) get an
/// uppercase letter, so `s`/`S` and `f11`/`F11` compare equal; other names such
/// as `Insert` or `PageUp` keep their spelling.
fn normalize_key(key: &str) -> String {
    let mut chars = key.chars();
    let Some(first) = chars.next() else {
        return String::new();
    };
    let rest = chars.as_str();
    if first.is_ascii_alphabetic() && rest.chars().all(|ch| ch.is_ascii_digit()) {
        return format!("{}{}", first.to_ascii_uppercase(), rest);
    }
    key.to_string()
}

/// Normalize a chord such as `ctrl+w` to its canonical `Ctrl+W` form.
///
/// Modifier spelling is folded to `Ctrl`, `Alt`, `Shift` and `Meta`, duplicates
/// are dropped, and modifiers are emitted in that order. The last token is the
/// key: a single ASCII letter is uppercased, longer names keep their spelling
/// (`F11`, `Insert`). Unknown modifier tokens are ignored so comparison never
/// depends on spelling the editor does not support.
fn normalize_chord(text: &str) -> String {
    let tokens: Vec<&str> = text
        .split('+')
        .map(str::trim)
        .filter(|token| !token.is_empty())
        .collect();
    let Some((key, modifiers)) = tokens.split_last() else {
        return String::new();
    };
    let (mut ctrl, mut alt, mut shift, mut meta) = (false, false, false, false);
    for modifier in modifiers {
        match modifier.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => ctrl = true,
            "alt" => alt = true,
            "shift" => shift = true,
            "meta" | "win" | "cmd" | "super" => meta = true,
            _ => {}
        }
    }
    let mut chord = String::new();
    // Fixed order keeps equivalent chords byte-identical.
    for (held, name) in [(ctrl, "Ctrl"), (alt, "Alt"), (shift, "Shift"), (meta, "Meta")] {
        if held {
            chord.push_str(name);
            chord.push('+');
        }
    }
    chord.push_str(&normalize_key(key));
    chord
}

/// Parse a keymap profile with one `Chord action` binding per line.
///
/// Blank lines and `#` comments are skipped. Everything after the first word is
/// the action, so action names may contain spaces. Bindings are sorted by chord
/// and then action, which makes profiles written in different orders equal.
pub fn parse(text: &str) -> Vec<Binding> {
    let mut bindings = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut words = line.split_whitespace();
        let Some(chord) = words.next() else {
            continue;
        };
        let action = words.collect::<Vec<&str>>().join(" ");
        // A chord without an action cannot invoke anything.
        if action.is_empty() {
            continue;
        }
        bindings.push(Binding {
            chord: normalize_chord(chord),
            action,
        });
    }
    bindings.sort_by(|left, right| {
        left.chord
            .cmp(&right.chord)
            .then_with(|| left.action.cmp(&right.action))
    });
    bindings
}

/// Bindings of the profile called `name`, or `None` when no profile matches.
pub fn switch(profiles: &[(String, Vec<Binding>)], name: &str) -> Option<Vec<Binding>> {
    profiles
        .iter()
        .find(|(profile, _)| profile.as_str() == name)
        .map(|(_, bindings)| bindings.clone())
}

/// Action bound to `chord`, or `None` when the chord is free.
///
/// The lookup normalizes both sides, so callers may pass `ctrl+w` even when the
/// profile was parsed from `Ctrl+W`. If several actions share the chord the
/// first binding wins; [`conflicts`] reports the full set.
pub fn action_for<'a>(bindings: &'a [Binding], chord: &str) -> Option<&'a str> {
    let wanted = normalize_chord(chord);
    bindings
        .iter()
        .find(|binding| normalize_chord(&binding.chord) == wanted)
        .map(|binding| binding.action.as_str())
}

/// Chords bound to more than one action, sorted.
///
/// A repeated identical binding is not a conflict: only distinct actions on
/// the same chord are, matching what the keymap editor warns about.
pub fn conflicts(bindings: &[Binding]) -> Vec<String> {
    let mut by_chord: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for binding in bindings {
        let actions = by_chord
            .entry(normalize_chord(&binding.chord))
            .or_default();
        if !actions.contains(&binding.action) {
            actions.push(binding.action.clone());
        }
    }
    by_chord
        .into_iter()
        .filter(|(_, actions)| actions.len() > 1)
        .map(|(chord, _)| chord)
        .collect()
}

/// One-line overview such as `2 profile(s), 6 binding(s)`.
pub fn summary(profiles: &[(String, Vec<Binding>)]) -> String {
    let bindings: usize = profiles
        .iter()
        .map(|(_, bindings)| bindings.len())
        .sum();
    format!("{} profile(s), {} binding(s)", profiles.len(), bindings)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn binding(chord: &str, action: &str) -> Binding {
        Binding {
            chord: normalize_chord(chord),
            action: action.to_string(),
        }
    }

    #[test]
    fn parse_returns_bindings_sorted_by_chord_then_action() {
        let parsed = parse("Ctrl+W close-tab\nCtrl+S save\nCtrl+A select-all");
        assert_eq!(
            parsed,
            vec![
                binding("Ctrl+A", "select-all"),
                binding("Ctrl+S", "save"),
                binding("Ctrl+W", "close-tab"),
            ]
        );
    }

    #[test]
    fn chords_are_normalized() {
        assert_eq!(normalize_chord("ctrl+w"), "Ctrl+W");
        assert_eq!(normalize_chord("Ctrl+W"), "Ctrl+W");
        assert_eq!(normalize_chord("shift+control+f"), "Ctrl+Shift+F");
        assert_eq!(normalize_chord("f11"), "F11");
        assert_eq!(parse("ctrl+w close-tab")[0].chord, "Ctrl+W");
    }

    #[test]
    fn switch_finds_profile_and_reports_missing() {
        let profiles = vec![
            ("default".to_string(), parse("Ctrl+W editor-close")),
            ("vim".to_string(), parse("Ctrl+W close-tab")),
        ];
        // Same chord, different action depending on the active profile.
        assert_eq!(
            action_for(&switch(&profiles, "default").unwrap(), "Ctrl+W"),
            Some("editor-close")
        );
        assert_eq!(
            action_for(&switch(&profiles, "vim").unwrap(), "ctrl+w"),
            Some("close-tab")
        );
        assert_eq!(switch(&profiles, "missing"), None);
    }

    #[test]
    fn action_for_finds_and_misses() {
        let bindings = parse("Ctrl+W close-tab\nCtrl+S save");
        assert_eq!(action_for(&bindings, "Ctrl+W"), Some("close-tab"));
        assert_eq!(action_for(&bindings, "ctrl+w"), Some("close-tab"));
        assert_eq!(action_for(&bindings, "Ctrl+Q"), None);
    }

    #[test]
    fn conflicts_none_and_one() {
        assert!(conflicts(&parse("Ctrl+S save\nCtrl+W close-tab")).is_empty());
        // Repeating the same action is not a conflict.
        assert!(conflicts(&parse("Ctrl+S save\nctrl+s save")).is_empty());

        let bindings = parse("Ctrl+W close-tab\nCtrl+S save\nctrl+s search");
        assert_eq!(conflicts(&bindings), vec!["Ctrl+S".to_string()]);
    }

    #[test]
    fn summary_counts_profiles_and_bindings() {
        let profiles = vec![
            (
                "default".to_string(),
                parse("Ctrl+S save\nCtrl+W close-tab"),
            ),
            (
                "vim".to_string(),
                parse("Ctrl+W close-tab\nCtrl+Q quit\nCtrl+A insert\nCtrl+I insert"),
            ),
        ];
        assert_eq!(summary(&profiles), "2 profile(s), 6 binding(s)");
        assert_eq!(summary(&[]), "0 profile(s), 0 binding(s)");
    }

    #[test]
    fn empty_text_parses_to_nothing() {
        assert!(parse("").is_empty());
        assert!(parse("   \n# comment only\n").is_empty());
    }
}
