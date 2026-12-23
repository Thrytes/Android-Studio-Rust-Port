//! Switchable keymap profiles.
//!
//! A profile is a named list of [`Binding`]s. Chords are normalized on the way
//! in, so `ctrl+w` and `Ctrl+W` compare equal and [`action_for`] can look up a
//! shortcut from plain text. Two profiles may bind the same chord to different
//! actions; [`switch`] picks the active profile by name. [`Library`] keeps all
//! saved profiles with one active and round-trips through one settings string.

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
    for (held, name) in [
        (ctrl, "Ctrl"),
        (alt, "Alt"),
        (shift, "Shift"),
        (meta, "Meta"),
    ] {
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
    sort_bindings(&mut bindings);
    bindings
}

/// Stable canonical order: chord, then action.
fn sort_bindings(bindings: &mut [Binding]) {
    bindings.sort_by(|left, right| {
        left.chord
            .cmp(&right.chord)
            .then_with(|| left.action.cmp(&right.action))
    });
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
        let actions = by_chord.entry(normalize_chord(&binding.chord)).or_default();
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
    let bindings: usize = profiles.iter().map(|(_, bindings)| bindings.len()).sum();
    format!("{} profile(s), {} binding(s)", profiles.len(), bindings)
}

/// Every saved keymap profile with exactly one active.
///
/// The Settings dialog edits the active profile. [`switch`](Self::switch)
/// changes it, [`save`](Self::save) stores the edited bindings under a name and
/// [`encode`](Self::encode)/[`decode`](Self::decode) persist the whole library
/// as one settings string, so two profiles keep the same chord bound to
/// different actions across a restart.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Library {
    profiles: Vec<(String, Vec<Binding>)>,
    active: usize,
}

impl Library {
    /// An empty library: no profiles, nothing active.
    pub fn new() -> Self {
        Self::default()
    }

    /// A library holding one profile, which is active.
    pub fn with_profile(name: &str, bindings: Vec<Binding>) -> Self {
        let mut library = Self::default();
        library.save(name, bindings);
        library
    }

    /// Saved profile names in display order.
    pub fn names(&self) -> Vec<&str> {
        self.profiles
            .iter()
            .map(|(name, _)| name.as_str())
            .collect()
    }

    /// Name of the active profile, or `None` when the library is empty.
    pub fn active_name(&self) -> Option<&str> {
        self.profiles
            .get(self.active)
            .map(|(name, _)| name.as_str())
    }

    /// Bindings of the active profile, or an empty slice.
    pub fn active(&self) -> &[Binding] {
        self.profiles
            .get(self.active)
            .map(|(_, bindings)| bindings.as_slice())
            .unwrap_or(&[])
    }

    /// Make the profile called `name` active.
    ///
    /// Returns `false` and leaves the current profile active when no profile
    /// matches, so a typo in a settings field cannot clear the keymap.
    pub fn switch(&mut self, name: &str) -> bool {
        match self
            .profiles
            .iter()
            .position(|(profile, _)| profile == name)
        {
            Some(index) => {
                self.active = index;
                true
            }
            None => false,
        }
    }

    /// Add or replace the profile called `name` and make it active.
    ///
    /// The name is trimmed; an empty name or one containing a line break or
    /// square bracket (which the persisted format reserves) is rejected.
    pub fn save(&mut self, name: &str, bindings: Vec<Binding>) -> bool {
        let name = name.trim();
        if name.is_empty()
            || name
                .chars()
                .any(|ch| ch == '\n' || ch == '\r' || ch == '[' || ch == ']')
        {
            return false;
        }
        match self
            .profiles
            .iter()
            .position(|(profile, _)| profile == name)
        {
            Some(index) => {
                self.profiles[index].1 = bindings;
                self.active = index;
            }
            None => {
                self.profiles.push((name.to_string(), bindings));
                self.active = self.profiles.len() - 1;
            }
        }
        true
    }

    /// Remove a saved profile.
    ///
    /// The active profile is never removed - switch first - so the dialog can
    /// keep editing the bindings it shows.
    pub fn remove(&mut self, name: &str) -> bool {
        let Some(index) = self
            .profiles
            .iter()
            .position(|(profile, _)| profile == name)
        else {
            return false;
        };
        if index == self.active {
            return false;
        }
        self.profiles.remove(index);
        if index < self.active {
            self.active -= 1;
        }
        true
    }

    /// Action the active profile binds to `chord`.
    pub fn action_for(&self, chord: &str) -> Option<&str> {
        action_for(self.active(), chord)
    }

    /// Persist the library as text.
    ///
    /// The first line is `active=<name>`; every profile is a `[name]` header
    /// followed by `Chord action` binding lines. Unknown lines outside a
    /// profile are ignored.
    pub fn encode(&self) -> String {
        let mut text = String::new();
        text.push_str("active=");
        text.push_str(self.active_name().unwrap_or(""));
        text.push('\n');
        for (name, bindings) in &self.profiles {
            text.push('[');
            text.push_str(name);
            text.push_str("]\n");
            for binding in bindings {
                text.push_str(&binding.chord);
                text.push(' ');
                text.push_str(&binding.action);
                text.push('\n');
            }
        }
        text
    }

    /// Read a library written by [`encode`](Self::encode).
    ///
    /// A missing or unknown `active=` name falls back to the first profile;
    /// malformed binding lines are skipped exactly like [`parse`] skips them.
    pub fn decode(text: &str) -> Self {
        let mut library = Self::default();
        let mut active: Option<String> = None;
        let mut current: Option<String> = None;
        let mut bindings: Vec<Binding> = Vec::new();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Some(name) = line.strip_prefix("active=") {
                active = Some(name.trim().to_string());
                continue;
            }
            if line.starts_with('[') && line.ends_with(']') {
                if let Some(name) = current.take() {
                    library.store(name, std::mem::take(&mut bindings));
                }
                current = Some(line[1..line.len() - 1].trim().to_string());
                continue;
            }
            if current.is_some() {
                bindings.extend(parse(line));
            }
        }
        if let Some(name) = current {
            library.store(name, bindings);
        }
        if let Some(name) = active {
            library.switch(&name);
        }
        library
    }

    /// Keep the first position of a name, replacing its bindings.
    ///
    /// Decoding must not change the active index the way [`save`](Self::save)
    /// does, so it cannot reuse the public method.
    fn store(&mut self, name: String, mut bindings: Vec<Binding>) {
        if name.is_empty() {
            return;
        }
        sort_bindings(&mut bindings);
        match self
            .profiles
            .iter()
            .position(|(profile, _)| *profile == name)
        {
            Some(index) => self.profiles[index].1 = bindings,
            None => self.profiles.push((name, bindings)),
        }
    }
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

    #[test]
    fn library_switches_between_saved_profiles() {
        // RS-774: one chord invokes a different action per active profile.
        let mut library = Library::with_profile("Studio", parse("Ctrl+W close-tab"));
        assert!(library.save("Vim", parse("Ctrl+W editor-close")));
        assert_eq!(library.action_for("ctrl+w"), Some("editor-close"));

        assert!(library.switch("Studio"));
        assert_eq!(library.action_for("Ctrl+W"), Some("close-tab"));
        assert_eq!(library.active_name(), Some("Studio"));

        // An unknown name must leave the current profile active.
        assert!(!library.switch("missing"));
        assert_eq!(library.active_name(), Some("Studio"));
        assert_eq!(library.action_for("Ctrl+W"), Some("close-tab"));
    }

    #[test]
    fn library_save_replaces_and_activates() {
        let mut library = Library::with_profile("Studio", parse("Ctrl+S save"));
        library.save("Vim", parse("Ctrl+W close-tab"));
        assert_eq!(library.active_name(), Some("Vim"));
        library.save("Studio", parse("Ctrl+S search"));
        assert_eq!(library.active_name(), Some("Studio"));
        assert_eq!(library.names(), vec!["Studio", "Vim"]);
        assert_eq!(library.action_for("Ctrl+S"), Some("search"));
    }

    #[test]
    fn library_remove_refuses_the_active_profile() {
        let mut library = Library::with_profile("Studio", parse("Ctrl+S save"));
        library.save("Vim", parse("Ctrl+W close-tab"));
        assert!(!library.remove("Vim"));
        assert!(library.switch("Studio"));
        assert!(library.remove("Vim"));
        assert_eq!(library.names(), vec!["Studio"]);
        assert!(!library.remove("Studio"));
    }

    #[test]
    fn library_save_rejects_unsafe_names() {
        let mut library = Library::new();
        assert!(!library.save("   ", parse("Ctrl+S save")));
        assert!(!library.save("bad[name", parse("Ctrl+S save")));
        assert!(!library.save("bad\nname", parse("Ctrl+S save")));
        assert!(library.save("  Good name  ", parse("Ctrl+S save")));
        assert_eq!(library.active_name(), Some("Good name"));
    }

    #[test]
    fn library_encode_decode_round_trip() {
        let mut library = Library::with_profile("Studio", parse("Ctrl+W close-tab\nCtrl+S save"));
        library.save("Vim", parse("Ctrl+W editor-close"));
        library.switch("Studio");

        let decoded = Library::decode(&library.encode());
        assert_eq!(decoded, library);
        assert_eq!(decoded.names(), vec!["Studio", "Vim"]);
        assert_eq!(decoded.action_for("Ctrl+W"), Some("close-tab"));

        // Unknown active name falls back to the first profile.
        let fallback =
            Library::decode("active=Missing\n[One]\nCtrl+S save\n[Two]\nCtrl+S search\n");
        assert_eq!(fallback.active_name(), Some("One"));
        assert!(Library::decode("").names().is_empty());
    }
}
