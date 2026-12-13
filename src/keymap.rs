//! Customizable keyboard shortcuts.
//!
//! A [`Chord`] is a parsed shortcut such as `Ctrl+Shift+F`; a [`Keymap`] maps
//! actions to chords. Parsing normalizes modifier spelling and single-letter
//! keys so equivalent shortcuts compare equal, and [`Keymap::conflicts`]
//! surfaces chords that ended up bound to more than one action.
//!
//! Free functions such as [`set`] and [`reset`] edit a binding list without a
//! [`Keymap`], and [`activate`] switches between named profiles.

/// One key combination, normalized by [`parse_chord`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chord {
    /// Whether Ctrl (or Control) was held.
    pub ctrl: bool,
    /// Whether Alt was held.
    pub alt: bool,
    /// Whether Shift was held.
    pub shift: bool,
    /// The non-modifier key, e.g. `S`, `F11`, `Insert` or `Num0`.
    pub key: String,
}

/// Parse a shortcut such as `Ctrl+Shift+F`, `Alt+Enter` or `F11`.
///
/// Modifier names are case-insensitive and may repeat. The last token is
/// always the key: a single letter is uppercased so `Ctrl+s` and `Ctrl+S`
/// compare equal, while longer names keep their spelling (`F11`, `Insert`).
/// An empty key, or a token that is not a known modifier before the key,
/// makes the whole chord invalid.
pub fn parse_chord(text: &str) -> Option<Chord> {
    let tokens: Vec<&str> = text.split('+').map(str::trim).collect();
    let (key, modifiers) = tokens.split_last()?;
    if key.is_empty() {
        return None;
    }
    let mut chord = Chord {
        ctrl: false,
        alt: false,
        shift: false,
        key: normalize_key(key),
    };
    for modifier in modifiers {
        // Lowercase once so any spelling of the modifier matches; duplicates
        // simply set the same flag again.
        match modifier.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => chord.ctrl = true,
            "alt" => chord.alt = true,
            "shift" => chord.shift = true,
            _ => return None,
        }
    }
    Some(chord)
}

/// Render a chord in canonical `Ctrl+Alt+Shift+Key` order.
pub fn format_chord(chord: &Chord) -> String {
    let mut text = String::new();
    if chord.ctrl {
        text.push_str("Ctrl+");
    }
    if chord.alt {
        text.push_str("Alt+");
    }
    if chord.shift {
        text.push_str("Shift+");
    }
    text.push_str(&chord.key);
    text
}

/// Uppercase a lone ASCII letter; leave every other key name untouched.
fn normalize_key(key: &str) -> String {
    let mut chars = key.chars();
    match (chars.next(), chars.next()) {
        (Some(letter), None) if letter.is_ascii_alphabetic() => {
            letter.to_ascii_uppercase().to_string()
        }
        _ => key.to_string(),
    }
}

/// An action name paired with the chord that triggers it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Binding {
    /// Identifier such as `save` or `find-in-files`.
    pub action: String,
    /// Shortcut that triggers the action.
    pub chord: Chord,
}

/// A named set of action-to-chord bindings.
#[derive(Debug, Clone, PartialEq)]
pub struct Keymap {
    /// Display name of the keymap.
    pub name: String,
    /// Bindings in insertion order.
    pub bindings: Vec<Binding>,
}

impl Keymap {
    /// Create an empty keymap with the given display name.
    pub fn new(name: &str) -> Self {
        Self {
            name: name.to_string(),
            bindings: Vec::new(),
        }
    }

    /// Bind `action` to `chord`, replacing any earlier chord for that action.
    ///
    /// The old binding is removed rather than kept as a fallback: an action
    /// has exactly one shortcut, which keeps [`Self::action_for`] unambiguous.
    pub fn bind(&mut self, action: &str, chord: Chord) {
        self.bindings.retain(|binding| binding.action != action);
        self.bindings.push(Binding {
            action: action.to_string(),
            chord,
        });
    }

    /// Remove every binding for `action`, if any.
    pub fn unbind(&mut self, action: &str) {
        self.bindings.retain(|binding| binding.action != action);
    }

    /// Chords bound to more than one action, sorted by chord text.
    ///
    /// Actions within a chord keep binding order, and a repeated action is
    /// listed once even if the public fields were filled in by hand.
    pub fn conflicts(&self) -> Vec<(Chord, Vec<String>)> {
        let mut groups: Vec<(Chord, Vec<String>)> = Vec::new();
        for binding in &self.bindings {
            match groups
                .iter_mut()
                .find(|(chord, _)| *chord == binding.chord)
            {
                Some((_, actions)) => {
                    if !actions.contains(&binding.action) {
                        actions.push(binding.action.clone());
                    }
                }
                None => groups.push((binding.chord.clone(), vec![binding.action.clone()])),
            }
        }
        groups.retain(|(_, actions)| actions.len() > 1);
        // Sorting by rendered text gives callers a stable, readable order
        // regardless of insertion order.
        groups.sort_by_key(|(chord, _)| format_chord(chord));
        groups
    }

    /// Action bound to `chord`, or `None` when the chord is free.
    ///
    /// If several actions share the chord this returns the first binding;
    /// [`Self::conflicts`] reports the full set.
    pub fn action_for(&self, chord: &Chord) -> Option<&str> {
        self.bindings
            .iter()
            .find(|binding| binding.chord == *chord)
            .map(|binding| binding.action.as_str())
    }
}

/// Rust Studio's built-in shortcuts, mirroring Android Studio's keymap.
static DEFAULT_BINDINGS: [(&str, &str); 15] = [
    ("save", "Ctrl+S"),
    ("find", "Ctrl+F"),
    ("find-in-files", "Ctrl+Shift+F"),
    ("replace", "Ctrl+R"),
    ("go-to-file", "Ctrl+Shift+N"),
    ("go-to-class", "Ctrl+N"),
    ("go-to-symbol", "Ctrl+Alt+Shift+N"),
    ("go-to-line", "Ctrl+G"),
    ("run", "Shift+F10"),
    ("debug", "Shift+F9"),
    ("format", "Ctrl+Alt+L"),
    ("optimize-imports", "Ctrl+Alt+O"),
    ("reopen-tab", "Ctrl+Shift+T"),
    ("settings", "Ctrl+Alt+S"),
    ("terminal", "Alt+F12"),
];

/// Build the default keymap.
pub fn default_keymap() -> Keymap {
    let mut keymap = Keymap::new("Rust Studio");
    for (action, text) in DEFAULT_BINDINGS {
        // The table is constant and covered by tests; skipping an invalid
        // entry keeps this function panic-free in shipped builds.
        if let Some(chord) = parse_chord(text) {
            keymap.bind(action, chord);
        }
    }
    keymap
}

/// Built-in chord text for `action`, if it is one of the default actions.
fn default_chord_text(action: &str) -> Option<&'static str> {
    DEFAULT_BINDINGS
        .iter()
        .find(|(name, _)| *name == action)
        .map(|(_, text)| *text)
}

/// Sort bindings by action, then by rendered chord, so the result does not
/// depend on the order edits were applied.
fn sort_bindings(bindings: &mut [Binding]) {
    bindings.sort_by(|a, b| {
        a.action
            .cmp(&b.action)
            .then_with(|| format_chord(&a.chord).cmp(&format_chord(&b.chord)))
    });
}

/// Rebind `action` to `chord`, removing any earlier chord for that action.
///
/// `chord` is parsed like [`parse_chord`]; when it is invalid the bindings
/// are returned unchanged. The result is sorted by action so callers can
/// compare or persist it deterministically.
pub fn set(bindings: &[Binding], action: &str, chord: &str) -> Vec<Binding> {
    let Some(chord) = parse_chord(chord) else {
        return bindings.to_vec();
    };
    let mut updated: Vec<Binding> = bindings
        .iter()
        .filter(|binding| binding.action != action)
        .cloned()
        .collect();
    updated.push(Binding {
        action: action.to_string(),
        chord,
    });
    sort_bindings(&mut updated);
    updated
}

/// Restore `action` to its built-in chord.
///
/// Actions without a default are returned unchanged; otherwise this is
/// [`set`] with the chord from [`default_keymap`].
pub fn reset(bindings: &[Binding], action: &str) -> Vec<Binding> {
    match default_chord_text(action) {
        Some(text) => set(bindings, action, text),
        None => bindings.to_vec(),
    }
}

/// Chords bound to more than one action, as rendered chord text.
///
/// Equivalent to [`Keymap::conflicts`] for a bare binding list: groups are
/// sorted by chord text and actions within a chord keep binding order.
pub fn conflicts(bindings: &[Binding]) -> Vec<(String, Vec<String>)> {
    let keymap = Keymap {
        name: String::new(),
        bindings: bindings.to_vec(),
    };
    keymap
        .conflicts()
        .into_iter()
        .map(|(chord, actions)| (format_chord(&chord), actions))
        .collect()
}

/// Bindings of the profile named `name`, or `None` when no profile matches.
///
/// Profile names are compared exactly; the first match wins.
pub fn activate(profiles: &[(String, Vec<Binding>)], name: &str) -> Option<Vec<Binding>> {
    profiles
        .iter()
        .find(|(profile, _)| profile == name)
        .map(|(_, bindings)| bindings.clone())
}

/// Build canonical chord text from held `modifiers` and a `key`.
///
/// Modifiers are matched case-insensitively, deduplicated, and emitted in
/// the fixed order `Ctrl`, `Alt`, `Shift`, `Meta`; unknown names are
/// ignored. The key is normalized like [`parse_chord`] does, so
/// `chord_from_keys(&["shift".into(), "ctrl".into()], "s")` is `Ctrl+Shift+S`.
pub fn chord_from_keys(modifiers: &[String], key: &str) -> String {
    let mut text = String::new();
    for (name, aliases) in [
        ("Ctrl", &["ctrl", "control"][..]),
        ("Alt", &["alt"][..]),
        ("Shift", &["shift"][..]),
        ("Meta", &["meta"][..]),
    ] {
        let held = modifiers.iter().any(|modifier| {
            aliases
                .iter()
                .any(|alias| modifier.eq_ignore_ascii_case(alias))
        });
        if held {
            text.push_str(name);
            text.push('+');
        }
    }
    text.push_str(&normalize_key(key.trim()));
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chords_round_trip() {
        for text in [
            "Ctrl+S",
            "Ctrl+Shift+F",
            "Alt+Enter",
            "F11",
            "Ctrl+Alt+Shift+S",
        ] {
            let chord = parse_chord(text).expect(text);
            assert_eq!(format_chord(&chord), text);
        }
    }

    #[test]
    fn modifiers_are_case_insensitive() {
        let chord = parse_chord("cTrL+aLt+sHiFt+x").unwrap();
        assert!(chord.ctrl);
        assert!(chord.alt);
        assert!(chord.shift);
        assert_eq!(chord.key, "X");
        assert_eq!(format_chord(&chord), "Ctrl+Alt+Shift+X");
    }

    #[test]
    fn duplicate_modifiers_are_tolerated() {
        let chord = parse_chord("Ctrl+ctrl+SHIFT+Shift+s").unwrap();
        assert!(chord.ctrl);
        assert!(chord.shift);
        assert!(!chord.alt);
        assert_eq!(format_chord(&chord), "Ctrl+Shift+S");
    }

    #[test]
    fn key_is_the_last_token() {
        assert_eq!(parse_chord("Ctrl+f").unwrap().key, "F");
        assert_eq!(parse_chord("F11").unwrap().key, "F11");
        assert_eq!(parse_chord("Insert").unwrap().key, "Insert");
        assert_eq!(parse_chord("Num0").unwrap().key, "Num0");
    }

    #[test]
    fn invalid_chords_are_rejected() {
        for text in ["", "   ", "Ctrl+", "+", "Ctrl++S", "Meta+S"] {
            assert!(parse_chord(text).is_none(), "{text:?} should be invalid");
        }
    }

    #[test]
    fn bind_replaces_the_same_action() {
        let mut keymap = Keymap::new("custom");
        let first = parse_chord("Ctrl+S").unwrap();
        let second = parse_chord("Ctrl+Shift+S").unwrap();
        keymap.bind("save", first.clone());
        keymap.bind("save", second.clone());

        assert_eq!(keymap.bindings.len(), 1);
        assert_eq!(keymap.action_for(&second), Some("save"));
        assert_eq!(keymap.action_for(&first), None);
    }

    #[test]
    fn unbind_removes_the_action() {
        let mut keymap = Keymap::new("custom");
        let chord = parse_chord("Ctrl+F").unwrap();
        keymap.bind("find", chord.clone());
        keymap.unbind("find");

        assert!(keymap.bindings.is_empty());
        assert_eq!(keymap.action_for(&chord), None);
    }

    #[test]
    fn conflicts_are_grouped_and_sorted() {
        let mut keymap = Keymap::new("test");
        keymap.bind("save", parse_chord("Ctrl+S").unwrap());
        keymap.bind("search", parse_chord("Ctrl+S").unwrap());
        keymap.bind("build", parse_chord("Alt+B").unwrap());
        keymap.bind("run", parse_chord("Alt+B").unwrap());
        keymap.bind("find", parse_chord("F11").unwrap());

        let summary: Vec<(String, Vec<String>)> = keymap
            .conflicts()
            .iter()
            .map(|(chord, actions)| (format_chord(chord), actions.clone()))
            .collect();
        assert_eq!(
            summary,
            vec![
                (
                    "Alt+B".to_string(),
                    vec!["build".to_string(), "run".to_string()]
                ),
                (
                    "Ctrl+S".to_string(),
                    vec!["save".to_string(), "search".to_string()]
                ),
            ]
        );
    }

    #[test]
    fn default_keymap_has_unique_chords() {
        let keymap = default_keymap();
        assert!(keymap.bindings.len() >= 15);

        let mut chords: Vec<String> = keymap
            .bindings
            .iter()
            .map(|binding| format_chord(&binding.chord))
            .collect();
        let total = chords.len();
        chords.sort();
        chords.dedup();
        assert_eq!(chords.len(), total, "default shortcuts must be unique");

        assert_eq!(
            keymap.action_for(&parse_chord("Ctrl+S").unwrap()),
            Some("save")
        );
        assert_eq!(
            keymap.action_for(&parse_chord("Shift+F10").unwrap()),
            Some("run")
        );
        assert_eq!(
            keymap.action_for(&parse_chord("Alt+F12").unwrap()),
            Some("terminal")
        );
    }

    #[test]
    fn set_rebinds_and_sorts() {
        let bindings = set(&default_keymap().bindings, "save", "Ctrl+Shift+S");

        let save: Vec<&Binding> = bindings.iter().filter(|b| b.action == "save").collect();
        assert_eq!(save.len(), 1);
        assert_eq!(format_chord(&save[0].chord), "Ctrl+Shift+S");
        assert!(!bindings.iter().any(|b| format_chord(&b.chord) == "Ctrl+S"));

        assert!(bindings
            .windows(2)
            .all(|pair| pair[0].action <= pair[1].action));
    }

    #[test]
    fn set_adds_an_unknown_action() {
        let bindings = set(&default_keymap().bindings, "toggle-comment", "Ctrl+/");
        assert!(bindings.iter().any(|b| b.action == "toggle-comment"));
    }

    #[test]
    fn set_ignores_an_invalid_chord() {
        let bindings = default_keymap().bindings;
        assert_eq!(set(&bindings, "save", "Meta+S"), bindings);
    }

    #[test]
    fn reset_restores_the_default_chord() {
        let bindings = set(&default_keymap().bindings, "save", "Ctrl+Shift+S");
        let restored = reset(&bindings, "save");

        let save = restored.iter().find(|b| b.action == "save").unwrap();
        assert_eq!(format_chord(&save.chord), "Ctrl+S");
        assert!(!restored
            .iter()
            .any(|b| format_chord(&b.chord) == "Ctrl+Shift+S"));
    }

    #[test]
    fn reset_leaves_unknown_actions_alone() {
        let bindings = default_keymap().bindings;
        assert_eq!(reset(&bindings, "not-an-action"), bindings);
    }

    #[test]
    fn free_conflicts_groups_duplicate_chords() {
        let bindings = vec![
            Binding {
                action: "save".to_string(),
                chord: parse_chord("Ctrl+S").unwrap(),
            },
            Binding {
                action: "search".to_string(),
                chord: parse_chord("Ctrl+S").unwrap(),
            },
            Binding {
                action: "run".to_string(),
                chord: parse_chord("F10").unwrap(),
            },
        ];
        assert_eq!(
            conflicts(&bindings),
            vec![(
                "Ctrl+S".to_string(),
                vec!["save".to_string(), "search".to_string()]
            )]
        );
    }

    #[test]
    fn activate_picks_the_named_profile() {
        let default = default_keymap().bindings;
        let custom = set(&default, "save", "Ctrl+Shift+S");
        let profiles = vec![
            ("Default".to_string(), default.clone()),
            ("Custom".to_string(), custom.clone()),
        ];

        assert_eq!(activate(&profiles, "Custom"), Some(custom));
        assert_eq!(activate(&profiles, "Missing"), None);
    }

    #[test]
    fn chord_from_keys_uses_canonical_order() {
        let modifiers = [
            "Shift".to_string(),
            "ctrl".to_string(),
            "Alt".to_string(),
        ];
        assert_eq!(chord_from_keys(&modifiers, "s"), "Ctrl+Alt+Shift+S");
        assert_eq!(chord_from_keys(&["Meta".to_string()], "K"), "Meta+K");
        assert_eq!(chord_from_keys(&[], "F11"), "F11");
        // Duplicates collapse and unknown names are ignored.
        assert_eq!(
            chord_from_keys(&["control".into(), "Ctrl".into(), "Hyper".into()], "x"),
            "Ctrl+X"
        );
    }
}
