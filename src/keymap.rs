//! Keymap model behind the "Custom Keymap Editor" dialog.
//!
//! Self-contained on purpose: std only, no crate references and no external
//! crates, so this module compiles and verifies on its own.
//!
//! Shortcuts are stored in a normalised form (`Ctrl+Shift+N`): modifiers are
//! title-cased, single characters are upper-cased and `Cmd`/`Command`/`Meta`
//! collapse to `Ctrl` so one binding table works on every platform. The JSON
//! reader is a tiny hand-rolled parser for a flat object of strings - enough
//! for this dialog without pulling in a serialisation crate.

use std::collections::BTreeMap;

/// Built-in action -> shortcut table. Action ids double as the dialog's rows.
const DEFAULT_BINDINGS: &[(&str, &str)] = &[
    ("Save", "Ctrl+S"),
    ("Undo", "Ctrl+Z"),
    ("Redo", "Ctrl+Shift+Z"),
    ("Find", "Ctrl+F"),
    ("Replace", "Ctrl+R"),
    ("Go to File", "Ctrl+Shift+N"),
    ("Go to Line", "Ctrl+G"),
    ("Toggle Comment", "Ctrl+/"),
    ("Format", "Ctrl+Alt+L"),
    ("Build", "Shift+F10"),
    ("Run", "Ctrl+F5"),
    ("Close Tab", "Ctrl+W"),
    ("Reopen Tab", "Ctrl+Shift+T"),
    ("Optimize Imports", "Ctrl+Shift+O"),
    ("Delete File", "Alt+Delete"),
    ("New File", "Alt+Insert"),
    ("Settings", "Ctrl+Alt+S"),
];

/// A customisable action -> shortcut table.
///
/// The built-in defaults are kept alongside the current bindings so a single
/// row can be reset, and so `is_customized` can answer without a global table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Keymap {
    /// Current action -> shortcut bindings.
    bindings: BTreeMap<String, String>,
    /// Built-in bindings, used by `reset` and `is_customized`.
    defaults: BTreeMap<String, String>,
}

impl Keymap {
    /// Build a keymap holding every built-in default.
    pub fn new() -> Self {
        let defaults: BTreeMap<String, String> = DEFAULT_BINDINGS
            .iter()
            .map(|(action, shortcut)| (action.to_string(), shortcut.to_string()))
            .collect();
        Self {
            bindings: defaults.clone(),
            defaults,
        }
    }

    /// Every known action id, sorted and independent of the current bindings.
    pub fn action_ids(&self) -> Vec<String> {
        let mut ids: Vec<String> = self.defaults.keys().cloned().collect();
        for action in self.bindings.keys() {
            if !self.defaults.contains_key(action) {
                ids.push(action.clone());
            }
        }
        ids.sort();
        ids
    }

    /// The built-in shortcut for `action`, or `None` when it is unknown.
    pub fn default_binding(action: &str) -> Option<&'static str> {
        DEFAULT_BINDINGS
            .iter()
            .find(|(id, _)| *id == action)
            .map(|(_, shortcut)| *shortcut)
    }

    /// The shortcut currently bound to `action`, if any.
    pub fn binding(&self, action: &str) -> Option<&str> {
        self.bindings.get(action).map(String::as_str)
    }

    /// Bind `action` to `shortcut`.
    ///
    /// The shortcut is normalised first. Empty shortcuts, unknown actions and
    /// shortcuts already owned by a *different* action are rejected; re-setting
    /// an action's own binding simply replaces it.
    pub fn set(&mut self, action: &str, shortcut: &str) -> Result<(), String> {
        let normalized = normalize_shortcut(shortcut)?;
        if !self.defaults.contains_key(action) {
            return Err(format!("unknown action: '{action}'"));
        }
        for (other, bound) in &self.bindings {
            if other != action && bound == &normalized {
                return Err(format!(
                    "shortcut '{normalized}' is already bound to '{other}'"
                ));
            }
        }
        self.bindings.insert(action.to_string(), normalized);
        Ok(())
    }

    /// Restore `action` to its default, or unbind it when it has none.
    pub fn reset(&mut self, action: &str) {
        match Self::default_binding(action) {
            Some(shortcut) => {
                self.bindings
                    .insert(action.to_string(), shortcut.to_string());
            }
            None => {
                self.bindings.remove(action);
            }
        }
    }

    /// Discard every customisation.
    pub fn reset_all(&mut self) {
        self.bindings = self.defaults.clone();
    }

    /// Whether `action`'s current binding differs from its default.
    pub fn is_customized(&self, action: &str) -> bool {
        self.bindings.get(action).map(String::as_str) != Self::default_binding(action)
    }

    /// Serialise the bindings as a flat JSON object, keys in sorted order.
    pub fn export_json(&self) -> String {
        let mut out = String::from("{");
        for (index, (action, shortcut)) in self.bindings.iter().enumerate() {
            if index > 0 {
                out.push(',');
            }
            out.push('"');
            out.push_str(&json_escape(action));
            out.push_str("\":\"");
            out.push_str(&json_escape(shortcut));
            out.push('"');
        }
        out.push('}');
        out
    }

    /// Apply a flat JSON object of action -> shortcut bindings.
    ///
    /// Returns how many entries were applied. Parsing and validation happen
    /// against a working copy first, so a malformed object or one bad entry
    /// leaves the keymap untouched.
    pub fn import_json(&mut self, text: &str) -> Result<usize, String> {
        let entries = JsonParser::new(text).parse_object()?;
        let mut candidate = self.clone();
        for (action, shortcut) in &entries {
            candidate.set(action, shortcut)?;
        }
        *self = candidate;
        Ok(entries.len())
    }
}

/// Normalise a shortcut: trim, title-case modifiers, upper-case single keys.
fn normalize_shortcut(shortcut: &str) -> Result<String, String> {
    let trimmed = shortcut.trim();
    if trimmed.is_empty() {
        return Err("shortcut cannot be empty".to_string());
    }
    let mut parts = Vec::new();
    for raw in trimmed.split('+') {
        let part = raw.trim();
        if part.is_empty() {
            return Err(format!(
                "invalid shortcut '{shortcut}': empty key component"
            ));
        }
        parts.push(normalize_part(part));
    }
    Ok(parts.join("+"))
}

/// Normalise one `+`-separated component of a shortcut.
fn normalize_part(part: &str) -> String {
    let lower = part.to_ascii_lowercase();
    match lower.as_str() {
        // Cmd/Command/Meta are the Mac spellings of the same chord.
        "ctrl" | "control" | "cmd" | "command" | "meta" => return "Ctrl".to_string(),
        "shift" => return "Shift".to_string(),
        "alt" | "option" => return "Alt".to_string(),
        _ => {}
    }
    if part.chars().count() == 1 {
        return part.to_ascii_uppercase();
    }
    if lower.len() > 1 && lower.starts_with('f') && lower[1..].bytes().all(|b| b.is_ascii_digit())
    {
        return format!("F{}", &lower[1..]);
    }
    if part.chars().all(|c| c.is_ascii_lowercase()) {
        let mut chars = part.chars();
        if let Some(first) = chars.next() {
            return first.to_ascii_uppercase().to_string() + chars.as_str();
        }
    }
    part.to_string()
}

/// Escape a string for embedding in JSON.
fn json_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0C}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

/// Minimal JSON reader for a flat object of string values.
struct JsonParser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> JsonParser<'a> {
    fn new(text: &'a str) -> Self {
        Self {
            bytes: text.as_bytes(),
            pos: 0,
        }
    }

    /// Parse the whole input as one flat `{ "key": "value", ... }` object.
    fn parse_object(mut self) -> Result<Vec<(String, String)>, String> {
        self.skip_ws();
        self.expect(b'{')?;
        let mut entries = Vec::new();
        self.skip_ws();
        if self.peek() == Some(b'}') {
            self.pos += 1;
        } else {
            loop {
                self.skip_ws();
                let key = self.parse_string()?;
                self.skip_ws();
                self.expect(b':')?;
                self.skip_ws();
                let value = self.parse_string()?;
                entries.push((key, value));
                self.skip_ws();
                match self.next() {
                    Some(b',') => {}
                    Some(b'}') => break,
                    _ => return Err(self.error("expected ',' or '}' after an entry")),
                }
            }
        }
        self.skip_ws();
        if self.pos != self.bytes.len() {
            return Err(self.error("trailing characters after the JSON object"));
        }
        Ok(entries)
    }

    /// Parse one double-quoted JSON string, decoding its escapes.
    fn parse_string(&mut self) -> Result<String, String> {
        self.expect(b'"')?;
        let mut out: Vec<u8> = Vec::new();
        loop {
            let byte = self
                .next()
                .ok_or_else(|| self.error("unterminated string"))?;
            match byte {
                b'"' => break,
                b'\\' => {
                    let escape = self
                        .next()
                        .ok_or_else(|| self.error("unterminated escape"))?;
                    match escape {
                        b'"' => out.push(b'"'),
                        b'\\' => out.push(b'\\'),
                        b'/' => out.push(b'/'),
                        b'b' => out.push(0x08),
                        b'f' => out.push(0x0C),
                        b'n' => out.push(b'\n'),
                        b'r' => out.push(b'\r'),
                        b't' => out.push(b'\t'),
                        b'u' => {
                            let ch = self.parse_unicode_escape()?;
                            let mut buf = [0u8; 4];
                            out.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
                        }
                        _ => return Err(self.error("invalid escape sequence")),
                    }
                }
                0x00..=0x1F => return Err(self.error("control character in string")),
                other => out.push(other),
            }
        }
        String::from_utf8(out).map_err(|_| self.error("string is not valid UTF-8"))
    }

    /// Decode `\uXXXX`, pairing surrogate halves when present.
    fn parse_unicode_escape(&mut self) -> Result<char, String> {
        let first = self.parse_hex4()?;
        let code = if (0xD800..=0xDBFF).contains(&first) {
            if self.next() != Some(b'\\') || self.next() != Some(b'u') {
                return Err(self.error("high surrogate without a low surrogate"));
            }
            let second = self.parse_hex4()?;
            if !(0xDC00..=0xDFFF).contains(&second) {
                return Err(self.error("invalid low surrogate"));
            }
            0x10000 + ((first - 0xD800) << 10) + (second - 0xDC00)
        } else {
            first
        };
        char::from_u32(code).ok_or_else(|| self.error("invalid unicode escape"))
    }

    fn parse_hex4(&mut self) -> Result<u32, String> {
        let mut value = 0;
        for _ in 0..4 {
            let byte = self
                .next()
                .ok_or_else(|| self.error("unterminated unicode escape"))?;
            let digit = (byte as char)
                .to_digit(16)
                .ok_or_else(|| self.error("invalid unicode escape"))?;
            value = value * 16 + digit;
        }
        Ok(value)
    }

    fn skip_ws(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.pos += 1;
        }
    }

    fn expect(&mut self, expected: u8) -> Result<(), String> {
        match self.next() {
            Some(actual) if actual == expected => Ok(()),
            _ => Err(self.error(&format!("expected '{}'", expected as char))),
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn next(&mut self) -> Option<u8> {
        let byte = self.peek()?;
        self.pos += 1;
        Some(byte)
    }

    fn error(&self, message: &str) -> String {
        format!("invalid JSON at byte {}: {message}", self.pos)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_present() {
        let map = Keymap::new();
        assert_eq!(map.binding("Save"), Some("Ctrl+S"));
        assert_eq!(map.binding("Undo"), Some("Ctrl+Z"));
        assert_eq!(map.binding("Redo"), Some("Ctrl+Shift+Z"));
        assert_eq!(map.binding("Find"), Some("Ctrl+F"));
        assert_eq!(map.binding("Replace"), Some("Ctrl+R"));
        assert_eq!(map.binding("Go to File"), Some("Ctrl+Shift+N"));
        assert_eq!(map.binding("Go to Line"), Some("Ctrl+G"));
        assert_eq!(map.binding("Toggle Comment"), Some("Ctrl+/"));
        assert_eq!(map.binding("Format"), Some("Ctrl+Alt+L"));
        assert_eq!(map.binding("Build"), Some("Shift+F10"));
        assert_eq!(map.binding("Run"), Some("Ctrl+F5"));
        assert_eq!(map.binding("Close Tab"), Some("Ctrl+W"));
        assert_eq!(map.binding("Reopen Tab"), Some("Ctrl+Shift+T"));
        assert_eq!(map.binding("Optimize Imports"), Some("Ctrl+Shift+O"));
        assert_eq!(map.binding("Delete File"), Some("Alt+Delete"));
        assert_eq!(map.binding("New File"), Some("Alt+Insert"));
        assert_eq!(map.binding("Settings"), Some("Ctrl+Alt+S"));
        assert_eq!(Keymap::default_binding("Save"), Some("Ctrl+S"));
        assert_eq!(Keymap::default_binding("Nope"), None);
        assert_eq!(map.binding("Nope"), None);
    }

    #[test]
    fn action_ids_are_sorted_and_stable() {
        let map = Keymap::new();
        let ids = map.action_ids();
        let mut sorted = ids.clone();
        sorted.sort();
        assert_eq!(ids, sorted);
        assert_eq!(ids.len(), 17);
        assert!(ids.contains(&"Save".to_string()));
        assert!(ids.contains(&"Go to File".to_string()));
        // Same answer every call, whatever the bindings are.
        assert_eq!(ids, map.action_ids());
    }

    #[test]
    fn set_rejects_unknown_actions() {
        let mut map = Keymap::new();
        let err = map.set("Explode", "Ctrl+E").unwrap_err();
        assert!(err.contains("Explode"));
        assert_eq!(map.binding("Explode"), None);
    }

    #[test]
    fn set_rejects_empty_shortcut() {
        let mut map = Keymap::new();
        assert!(map.set("Save", "").is_err());
        assert!(map.set("Save", "   ").is_err());
        assert_eq!(map.binding("Save"), Some("Ctrl+S"));
    }

    #[test]
    fn set_rejects_conflicting_shortcut() {
        let mut map = Keymap::new();
        let err = map.set("Undo", "Ctrl+S").unwrap_err();
        assert!(err.contains("Save"));
        assert_eq!(map.binding("Undo"), Some("Ctrl+Z"));
        // Conflicts are detected after normalisation, not just literally.
        let err = map.set("Redo", " cmd + s ").unwrap_err();
        assert!(err.contains("Save"));
        assert_eq!(map.binding("Redo"), Some("Ctrl+Shift+Z"));
    }

    #[test]
    fn re_setting_same_action_replaces_it() {
        let mut map = Keymap::new();
        map.set("Save", "Ctrl+K").unwrap();
        assert_eq!(map.binding("Save"), Some("Ctrl+K"));
        assert!(map.is_customized("Save"));
        map.set("Save", "Ctrl+Shift+K").unwrap();
        assert_eq!(map.binding("Save"), Some("Ctrl+Shift+K"));
        // Rebinding an action to its own current shortcut is not a conflict.
        map.set("Save", "Ctrl+Shift+K").unwrap();
    }

    #[test]
    fn set_normalises_shortcuts() {
        let mut map = Keymap::new();
        map.set("Find", " ctrl + shift + f ").unwrap();
        assert_eq!(map.binding("Find"), Some("Ctrl+Shift+F"));
        map.set("Replace", "cmd+r").unwrap();
        assert_eq!(map.binding("Replace"), Some("Ctrl+R"));
        map.set("Go to Line", "meta+g").unwrap();
        assert_eq!(map.binding("Go to Line"), Some("Ctrl+G"));
        map.set("Build", "f10").unwrap();
        assert_eq!(map.binding("Build"), Some("F10"));
        map.set("New File", "ctrl+alt+n").unwrap();
        assert_eq!(map.binding("New File"), Some("Ctrl+Alt+N"));
        map.set("Toggle Comment", "ctrl+/").unwrap();
        assert_eq!(map.binding("Toggle Comment"), Some("Ctrl+/"));
    }

    #[test]
    fn reset_restores_defaults() {
        let mut map = Keymap::new();
        map.set("Save", "Ctrl+K").unwrap();
        assert!(map.is_customized("Save"));
        map.reset("Save");
        assert_eq!(map.binding("Save"), Some("Ctrl+S"));
        assert!(!map.is_customized("Save"));
        // Unknown actions are a harmless no-op.
        map.reset("Nope");
        assert_eq!(map.binding("Nope"), None);
    }

    #[test]
    fn reset_all_restores_every_default() {
        let mut map = Keymap::new();
        map.set("Save", "Ctrl+K").unwrap();
        map.set("Undo", "Ctrl+U").unwrap();
        map.reset_all();
        let fresh = Keymap::new();
        for id in fresh.action_ids() {
            assert_eq!(map.binding(&id), fresh.binding(&id));
            assert!(!map.is_customized(&id));
        }
    }

    #[test]
    fn export_import_round_trip() {
        let mut map = Keymap::new();
        map.set("Save", "Ctrl+K").unwrap();
        map.set("Find", "Alt+F").unwrap();
        let json = map.export_json();
        let mut restored = Keymap::new();
        let applied = restored.import_json(&json).unwrap();
        assert_eq!(applied, map.action_ids().len());
        for id in map.action_ids() {
            assert_eq!(restored.binding(&id), map.binding(&id));
        }
        assert!(restored.is_customized("Save"));
        assert!(restored.is_customized("Find"));
        assert!(!restored.is_customized("Undo"));
    }

    #[test]
    fn import_rejects_malformed_json_and_applies_nothing() {
        let mut map = Keymap::new();
        map.set("Save", "Ctrl+K").unwrap();
        let before = map.export_json();
        for bad in [
            "not json",
            "{",
            "{\"Save\":}",
            "{\"Save\":\"Ctrl+A\",}",
            "{\"Save\":\"Ctrl+A\"} extra",
            "{\"Save\":1}",
            "[]",
            "{\"Save\":\"Ctrl+A\"",
        ] {
            let err = map.import_json(bad).unwrap_err();
            assert!(!err.is_empty());
            assert_eq!(map.export_json(), before, "input should not apply: {bad}");
        }
    }

    #[test]
    fn import_is_atomic_when_an_entry_is_invalid() {
        let mut map = Keymap::new();
        let before = map.export_json();
        // The second entry collides with Undo's default, so the first is rolled back.
        let err = map
            .import_json("{\"Save\":\"Ctrl+K\",\"Find\":\"Ctrl+Z\"}")
            .unwrap_err();
        assert!(err.contains("Undo"));
        assert_eq!(map.export_json(), before);
        // Same for an unknown action in the middle of an otherwise valid object.
        let err = map
            .import_json("{\"Save\":\"Ctrl+K\",\"Nope\":\"Ctrl+P\"}")
            .unwrap_err();
        assert!(err.contains("Nope"));
        assert_eq!(map.export_json(), before);
    }

    #[test]
    fn empty_object_imports_zero_entries() {
        let mut map = Keymap::new();
        let before = map.export_json();
        assert_eq!(map.import_json("  {  }  ").unwrap(), 0);
        assert_eq!(map.export_json(), before);
    }

    #[test]
    fn import_parses_unicode_escapes() {
        let mut map = Keymap::new();
        let applied = map.import_json("{\"Save\":\"Ctrl+\\u004B\"}").unwrap();
        assert_eq!(applied, 1);
        assert_eq!(map.binding("Save"), Some("Ctrl+K"));
    }

    #[test]
    fn json_escaping_handles_quotes_and_backslashes() {
        let mut map = Keymap::new();
        map.set("Save", "Ctrl+\\").unwrap();
        map.set("Find", "Ctrl+\"").unwrap();
        let json = map.export_json();
        // The raw JSON text must carry doubled backslashes and an escaped quote.
        assert!(json.contains("Ctrl+\\\\"));
        assert!(json.contains("Ctrl+\\\""));
        let mut restored = Keymap::new();
        restored.import_json(&json).unwrap();
        assert_eq!(restored.binding("Save"), Some("Ctrl+\\"));
        assert_eq!(restored.binding("Find"), Some("Ctrl+\""));
    }
}
