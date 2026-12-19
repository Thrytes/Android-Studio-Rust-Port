//! IDE settings export and import (catalog RS-763).
//!
//! Android Studio can move a selected subset of its preferences to another
//! machine and then show which settings were transferred. The portable core of
//! that workflow lives here: an ordered [`SettingsTree`], a [`Selection`] of
//! keys, a deterministic text [`export`], a strict [`parse`], and an [`import`]
//! that accounts for every key as added, updated, unchanged, skipped or
//! rejected.
//!
//! Nothing here touches egui or the rest of the crate: this is the data model
//! and the format only, so it compiles and tests on its own.
//!
//! # Export format
//!
//! ```text
//! # Rust Studio settings export
//! !version 1
//! debugger.suspend.policy = "thread"
//! editor.font.size = 14
//! editor.recent.files = ["Main.kt", "C:\\work\\app"]
//! editor.soft.wrap = true
//! git.user.name = "Ada Lovelace"
//! ```
//!
//! One setting per line, `key = value`. Lines are trimmed; blank lines and
//! lines starting with `#` are comments. A key is one or more dot-separated
//! segments of ASCII letters, digits, `_` and `-`, and is case-sensitive. A
//! value is one of:
//!
//! * `true` or `false` - a boolean,
//! * an integer such as `14` or `-3` - must fit an [`i64`],
//! * a double-quoted string - the escapes are `\"`, `\\`, `\n`, `\t` and `\r`;
//!   every other character is literal UTF-8,
//! * a list `["a", "b"]` - quoted strings separated by commas; `[]` is empty.
//!
//! The optional `!version <n>` directive must come first and may appear once;
//! a missing directive means version 1. A leading UTF-8 BOM is ignored.
//! Duplicate keys, malformed values and unknown directives become a
//! [`ParseError`] carrying the 1-based line number - never a panic.
//!
//! # Export rules
//!
//! [`export`] keeps only the keys the selection matches, drops keys that look
//! sensitive ([`is_sensitive_key`]) unless asked to include them, and writes
//! the survivors sorted by key, so two exports of the same settings are
//! byte-identical.

use std::fmt;

/// Version written into every export and accepted by [`parse`].
pub const FORMAT_VERSION: u32 = 1;

// ---------------------------------------------------------------------------
// Values
// ---------------------------------------------------------------------------

/// One typed setting value.
///
/// The four variants mirror the four value forms of the export format:
/// `true`/`false`, an integer, a quoted string, and a bracketed list of quoted
/// strings. Deriving `Eq` is possible because no variant stores a float.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SettingValue {
    /// `true` or `false`.
    Bool(bool),
    /// A signed 64-bit integer.
    Int(i64),
    /// A quoted string; may contain any UTF-8 text.
    Text(String),
    /// A list of quoted strings.
    List(Vec<String>),
}

/// The variant of a [`SettingValue`], for UI labels and filtering.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ValueKind {
    Bool,
    Int,
    Text,
    List,
}

impl ValueKind {
    /// Short lowercase name used in reports: `bool`, `int`, `text`, `list`.
    pub fn name(self) -> &'static str {
        match self {
            ValueKind::Bool => "bool",
            ValueKind::Int => "int",
            ValueKind::Text => "text",
            ValueKind::List => "list",
        }
    }
}

impl SettingValue {
    /// Convenience constructor for a text value.
    pub fn text(value: impl Into<String>) -> Self {
        SettingValue::Text(value.into())
    }

    /// Convenience constructor for a list value.
    pub fn list<I, S>(items: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        SettingValue::List(items.into_iter().map(Into::into).collect())
    }

    /// Which variant this value is.
    pub fn kind(&self) -> ValueKind {
        match self {
            SettingValue::Bool(_) => ValueKind::Bool,
            SettingValue::Int(_) => ValueKind::Int,
            SettingValue::Text(_) => ValueKind::Text,
            SettingValue::List(_) => ValueKind::List,
        }
    }

    /// The boolean inside, when this is a [`SettingValue::Bool`].
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            SettingValue::Bool(value) => Some(*value),
            _ => None,
        }
    }

    /// The integer inside, when this is a [`SettingValue::Int`].
    pub fn as_int(&self) -> Option<i64> {
        match self {
            SettingValue::Int(value) => Some(*value),
            _ => None,
        }
    }

    /// The text inside, when this is a [`SettingValue::Text`].
    pub fn as_text(&self) -> Option<&str> {
        match self {
            SettingValue::Text(value) => Some(value),
            _ => None,
        }
    }

    /// The items inside, when this is a [`SettingValue::List`].
    pub fn as_list(&self) -> Option<&[String]> {
        match self {
            SettingValue::List(items) => Some(items),
            _ => None,
        }
    }
}

/// Escape `text` as a quoted format string.
fn write_quoted(f: &mut fmt::Formatter<'_>, text: &str) -> fmt::Result {
    f.write_str("\"")?;
    for ch in text.chars() {
        match ch {
            '"' => f.write_str("\\\"")?,
            '\\' => f.write_str("\\\\")?,
            '\n' => f.write_str("\\n")?,
            '\t' => f.write_str("\\t")?,
            '\r' => f.write_str("\\r")?,
            other => write!(f, "{other}")?,
        }
    }
    f.write_str("\"")
}

impl fmt::Display for SettingValue {
    /// The canonical inline form, exactly as it appears after `key = `.
    ///
    /// Parsing this back through [`parse`] yields an equal value, which the
    /// round-trip tests rely on.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SettingValue::Bool(value) => write!(f, "{value}"),
            SettingValue::Int(value) => write!(f, "{value}"),
            SettingValue::Text(value) => write_quoted(f, value),
            SettingValue::List(items) => {
                f.write_str("[")?;
                for (index, item) in items.iter().enumerate() {
                    if index > 0 {
                        f.write_str(", ")?;
                    }
                    write_quoted(f, item)?;
                }
                f.write_str("]")
            }
        }
    }
}

impl From<bool> for SettingValue {
    fn from(value: bool) -> Self {
        SettingValue::Bool(value)
    }
}

impl From<i64> for SettingValue {
    fn from(value: i64) -> Self {
        SettingValue::Int(value)
    }
}

impl From<&str> for SettingValue {
    fn from(value: &str) -> Self {
        SettingValue::Text(value.to_string())
    }
}

impl From<String> for SettingValue {
    fn from(value: String) -> Self {
        SettingValue::Text(value)
    }
}

// ---------------------------------------------------------------------------
// Keys
// ---------------------------------------------------------------------------

/// Whether `key` is a valid dotted settings key.
///
/// Every dot-separated segment must be non-empty and use only ASCII letters,
/// digits, `_` or `-`. Validity is checked at every entry point, so a tree can
/// never hold a key that would not survive an export/parse round trip.
pub fn is_valid_key(key: &str) -> bool {
    !key.is_empty()
        && key.split('.').all(|segment| {
            !segment.is_empty()
                && segment
                    .chars()
                    .all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '-')
        })
}

/// Whether a key looks like it holds a credential or other secret.
///
/// The check is deliberately blunt - a substring match on the lowercased key
/// against `password`, `passwd`, `secret`, `token`, `apikey`, `api_key`,
/// `credential`, `private_key` and `keystore`. It can flag harmless keys such
/// as `editor.token.color`, and that is the intended trade: an export that
/// leaks a token is worse than one that omits a colour.
pub fn is_sensitive_key(key: &str) -> bool {
    const MARKERS: [&str; 9] = [
        "password",
        "passwd",
        "secret",
        "token",
        "apikey",
        "api_key",
        "credential",
        "private_key",
        "keystore",
    ];
    let lowered = key.to_ascii_lowercase();
    MARKERS.iter().any(|marker| lowered.contains(marker))
}

// ---------------------------------------------------------------------------
// Settings tree
// ---------------------------------------------------------------------------

/// An ordered collection of settings with unique keys.
///
/// Insertion order is kept so callers can present entries in the order they
/// were loaded; [`export`] sorts by key separately. Lookups are linear, which
/// is fine for the thousands of preferences an IDE profile holds and keeps the
/// module dependency-free.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SettingsTree {
    entries: Vec<(String, SettingValue)>,
}

impl SettingsTree {
    /// An empty tree.
    pub fn new() -> Self {
        Self::default()
    }

    /// Number of settings.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether there are no settings.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Position of `key` in insertion order.
    fn position(&self, key: &str) -> Option<usize> {
        self.entries.iter().position(|(entry, _)| entry == key)
    }

    /// Whether `key` is present.
    pub fn contains_key(&self, key: &str) -> bool {
        self.position(key).is_some()
    }

    /// The value stored under `key`.
    pub fn get(&self, key: &str) -> Option<&SettingValue> {
        self.position(key).map(|index| &self.entries[index].1)
    }

    /// Insert or replace a setting.
    ///
    /// Replacing keeps the original position. Returns an error containing the
    /// key when it is not a valid dotted key (see [`is_valid_key`]).
    pub fn set(&mut self, key: &str, value: SettingValue) -> Result<(), String> {
        if !is_valid_key(key) {
            return Err(format!("invalid settings key `{key}`"));
        }
        match self.position(key) {
            Some(index) => self.entries[index].1 = value,
            None => self.entries.push((key.to_string(), value)),
        }
        Ok(())
    }

    /// Remove a setting, returning its value when it existed.
    pub fn remove(&mut self, key: &str) -> Option<SettingValue> {
        let index = self.position(key)?;
        Some(self.entries.remove(index).1)
    }

    /// Keys in insertion order.
    pub fn keys(&self) -> impl Iterator<Item = &str> {
        self.entries.iter().map(|(key, _)| key.as_str())
    }

    /// Settings in insertion order.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &SettingValue)> {
        self.entries.iter().map(|(key, value)| (key.as_str(), value))
    }
}

// ---------------------------------------------------------------------------
// Selection
// ---------------------------------------------------------------------------

/// Which settings an export should carry.
///
/// A selection is either "everything" ([`Selection::all`]), or a union of
/// exact keys and category prefixes. A prefix matches the key itself and any
/// key below it: prefix `editor` matches `editor` and `editor.font.size` but
/// not `editorx.font`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Selection {
    all: bool,
    keys: Vec<String>,
    prefixes: Vec<String>,
}

impl Selection {
    /// Every key.
    pub fn all() -> Self {
        Selection {
            all: true,
            keys: Vec::new(),
            prefixes: Vec::new(),
        }
    }

    /// No keys.
    pub fn none() -> Self {
        Self::default()
    }

    /// Exact keys only.
    pub fn from_keys(keys: &[&str]) -> Self {
        Selection {
            all: false,
            keys: keys.iter().map(|key| key.to_string()).collect(),
            prefixes: Vec::new(),
        }
    }

    /// Category prefixes, e.g. `["editor", "git"]`.
    pub fn from_categories(prefixes: &[&str]) -> Self {
        Selection {
            all: false,
            keys: Vec::new(),
            prefixes: prefixes.iter().map(|prefix| prefix.to_string()).collect(),
        }
    }

    /// Add an exact key.
    pub fn with_key(mut self, key: &str) -> Self {
        self.keys.push(key.to_string());
        self
    }

    /// Add a category prefix.
    pub fn with_category(mut self, prefix: &str) -> Self {
        self.prefixes.push(prefix.to_string());
        self
    }

    /// Whether `key` is selected.
    pub fn matches(&self, key: &str) -> bool {
        if self.all {
            return true;
        }
        if self.keys.iter().any(|candidate| candidate == key) {
            return true;
        }
        self.prefixes.iter().any(|prefix| {
            key == prefix
                || (key.len() > prefix.len()
                    && key.starts_with(prefix.as_str())
                    // Safe to index: starts_with put us on a char boundary.
                    && key.as_bytes()[prefix.len()] == b'.')
        })
    }

    /// The selected settings, in the tree's insertion order.
    pub fn selected<'a>(&self, tree: &'a SettingsTree) -> Vec<(&'a str, &'a SettingValue)> {
        tree.iter()
            .filter(|(key, _)| self.matches(key))
            .collect()
    }
}

// ---------------------------------------------------------------------------
// Export
// ---------------------------------------------------------------------------

/// Export switches beyond the selection.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ExportOptions {
    /// Include keys that [`is_sensitive_key`] flags. Off by default.
    pub include_sensitive: bool,
}

/// Render the selected settings as an export document.
///
/// Output is the header comment, the `!version` directive, then one
/// `key = value` line per setting sorted by key. Sensitive keys are dropped
/// unless [`ExportOptions::include_sensitive`] is set.
pub fn export(tree: &SettingsTree, selection: &Selection, options: &ExportOptions) -> String {
    let mut chosen: Vec<(&str, &SettingValue)> = tree
        .iter()
        .filter(|(key, _)| selection.matches(key))
        .filter(|(key, _)| options.include_sensitive || !is_sensitive_key(key))
        .collect();
    chosen.sort_by(|left, right| left.0.cmp(right.0));

    let mut out = String::new();
    out.push_str("# Rust Studio settings export\n");
    out.push_str("!version ");
    out.push_str(&FORMAT_VERSION.to_string());
    out.push('\n');
    for (key, value) in chosen {
        out.push_str(key);
        out.push_str(" = ");
        out.push_str(&value.to_string());
        out.push('\n');
    }
    out
}

/// [`export`] with every key selected and default options.
pub fn export_all(tree: &SettingsTree) -> String {
    export(tree, &Selection::all(), &ExportOptions::default())
}

// ---------------------------------------------------------------------------
// Parse
// ---------------------------------------------------------------------------

/// A rejected line, with its 1-based number and a human-readable reason.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParseError {
    /// 1-based line number in the parsed text.
    pub line: usize,
    /// What was wrong with that line.
    pub message: String,
}

impl ParseError {
    fn new(line: usize, message: impl Into<String>) -> Self {
        ParseError {
            line,
            message: message.into(),
        }
    }
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}: {}", self.line, self.message)
    }
}

/// A parsed export document before it is imported into a profile.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PortDocument {
    /// Format version; [`FORMAT_VERSION`] for documents this module writes.
    pub version: u32,
    /// The settings in document order.
    pub settings: SettingsTree,
}

impl PortDocument {
    /// A version-1 document around `settings`.
    pub fn new(settings: SettingsTree) -> Self {
        PortDocument {
            version: FORMAT_VERSION,
            settings,
        }
    }
}

/// Parse an export document.
///
/// Follows the grammar in the module docs: comments and blank lines are
/// ignored, `!version` is optional but unique and first, and every other line
/// must be `key = value` with a valid key, no duplicate, and a fully consumed
/// value. Errors carry the 1-based line number; malformed input is never
/// allowed to panic.
pub fn parse(text: &str) -> Result<PortDocument, ParseError> {
    let mut settings = SettingsTree::new();
    let mut version: Option<u32> = None;
    let mut saw_setting = false;

    for (index, raw) in text.split('\n').enumerate() {
        let line_number = index + 1;
        // A BOM is metadata, not content; only the first line can carry one.
        let raw = if line_number == 1 {
            raw.strip_prefix('\u{feff}').unwrap_or(raw)
        } else {
            raw
        };
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }

        if let Some(directive) = line.strip_prefix('!') {
            let mut parts = directive.split_whitespace();
            let name = parts.next().unwrap_or("");
            let argument = parts.next().unwrap_or("");
            if parts.next().is_some() {
                return Err(ParseError::new(
                    line_number,
                    "version directive takes exactly one number",
                ));
            }
            if name != "version" {
                return Err(ParseError::new(
                    line_number,
                    format!("unknown directive `!{name}`"),
                ));
            }
            if version.is_some() {
                return Err(ParseError::new(
                    line_number,
                    "duplicate version directive",
                ));
            }
            if saw_setting {
                return Err(ParseError::new(
                    line_number,
                    "version directive must come before settings",
                ));
            }
            if argument.is_empty() {
                return Err(ParseError::new(
                    line_number,
                    "version directive needs a number",
                ));
            }
            let parsed: u32 = argument.parse().map_err(|_| {
                ParseError::new(line_number, format!("invalid version `{argument}`"))
            })?;
            if parsed != FORMAT_VERSION {
                return Err(ParseError::new(
                    line_number,
                    format!("unsupported version {parsed} (expected {FORMAT_VERSION})"),
                ));
            }
            version = Some(parsed);
            continue;
        }

        let Some(equals) = line.find('=') else {
            return Err(ParseError::new(line_number, "expected `key = value`"));
        };
        let key = line[..equals].trim();
        let value_text = line[equals + 1..].trim();
        if !is_valid_key(key) {
            return Err(ParseError::new(
                line_number,
                format!("invalid settings key `{key}`"),
            ));
        }
        if settings.contains_key(key) {
            return Err(ParseError::new(
                line_number,
                format!("duplicate setting `{key}`"),
            ));
        }
        let value =
            parse_value(value_text).map_err(|message| ParseError::new(line_number, message))?;
        if settings.set(key, value).is_err() {
            // Unreachable because the key was validated above; kept so the
            // parser can never unwrap.
            return Err(ParseError::new(line_number, "setting could not be stored"));
        }
        saw_setting = true;
    }

    Ok(PortDocument {
        version: version.unwrap_or(FORMAT_VERSION),
        settings,
    })
}

/// Parse one value and require that nothing follows it.
fn parse_value(text: &str) -> Result<SettingValue, String> {
    let text = text.trim();
    if text.is_empty() {
        return Err("missing value".to_string());
    }
    if text == "true" {
        return Ok(SettingValue::Bool(true));
    }
    if text == "false" {
        return Ok(SettingValue::Bool(false));
    }
    if text.starts_with('"') {
        let (value, rest) = parse_quoted(text)?;
        if !rest.trim().is_empty() {
            return Err("unexpected text after the quoted string".to_string());
        }
        return Ok(SettingValue::Text(value));
    }
    if text.starts_with('[') {
        let (items, rest) = parse_list(text)?;
        if !rest.trim().is_empty() {
            return Err("unexpected text after the list".to_string());
        }
        return Ok(SettingValue::List(items));
    }
    if is_integer(text) {
        return text
            .parse::<i64>()
            .map(SettingValue::Int)
            .map_err(|_| format!("integer out of range `{text}`"));
    }
    Err("value must be true, false, an integer, a quoted string or a list".to_string())
}

/// Whether `text` is `-?[0-9]+` (rejecting `+1`, `1x` and the empty string).
fn is_integer(text: &str) -> bool {
    let digits = text.strip_prefix('-').unwrap_or(text);
    !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())
}

/// Parse a quoted string and return it with the remaining text.
fn parse_quoted(text: &str) -> Result<(String, &str), String> {
    let mut chars = text.char_indices();
    match chars.next() {
        Some((_, '"')) => {}
        _ => return Err("expected a quoted string".to_string()),
    }
    let mut out = String::new();
    while let Some((index, ch)) = chars.next() {
        match ch {
            '"' => return Ok((out, &text[index + 1..])),
            '\\' => {
                let Some((_, escaped)) = chars.next() else {
                    return Err("string ends with a lone backslash".to_string());
                };
                match escaped {
                    '"' => out.push('"'),
                    '\\' => out.push('\\'),
                    'n' => out.push('\n'),
                    't' => out.push('\t'),
                    'r' => out.push('\r'),
                    other => return Err(format!("unknown escape `\\{other}`")),
                }
            }
            other => out.push(other),
        }
    }
    Err("unterminated string".to_string())
}

/// Parse `["a", "b"]` and return the items with the remaining text.
fn parse_list(text: &str) -> Result<(Vec<String>, &str), String> {
    let mut rest = text
        .strip_prefix('[')
        .ok_or_else(|| "expected a list".to_string())?;
    let mut items = Vec::new();
    rest = rest.trim_start();
    if let Some(after) = rest.strip_prefix(']') {
        return Ok((items, after));
    }
    loop {
        rest = rest.trim_start();
        if !rest.starts_with('"') {
            return Err("list items must be quoted strings".to_string());
        }
        let (item, after) = parse_quoted(rest)?;
        items.push(item);
        rest = after.trim_start();
        if let Some(after) = rest.strip_prefix(',') {
            rest = after;
            continue;
        }
        if let Some(after) = rest.strip_prefix(']') {
            return Ok((items, after));
        }
        return Err("expected `,` or `]` in list".to_string());
    }
}

// ---------------------------------------------------------------------------
// Import
// ---------------------------------------------------------------------------

/// What [`import`] does when the target already has a key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImportPolicy {
    /// Replace the existing value with the incoming one.
    Overwrite,
    /// Keep the existing value and report the key as skipped.
    KeepExisting,
}

/// One key's before/after record in an [`ImportReport`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyChange {
    /// The setting key.
    pub key: String,
    /// The value in the target before the import, `None` when absent.
    pub previous: Option<SettingValue>,
    /// The value carried by the document.
    pub incoming: SettingValue,
}

impl KeyChange {
    /// Whether applying this key would change the target.
    pub fn changed(&self) -> bool {
        self.previous.as_ref() != Some(&self.incoming)
    }
}

/// A key the import refused to look at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RejectedKey {
    /// The setting key.
    pub key: String,
    /// Why it was rejected.
    pub reason: String,
}

/// The outcome of one [`import`], grouped by what happened to each key.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ImportReport {
    /// Keys the target did not have.
    pub added: Vec<KeyChange>,
    /// Keys whose value was replaced.
    pub updated: Vec<KeyChange>,
    /// Keys whose value already matched.
    pub unchanged: Vec<KeyChange>,
    /// Keys kept because of [`ImportPolicy::KeepExisting`].
    pub skipped: Vec<KeyChange>,
    /// Keys refused, for example because the document version is unknown.
    pub rejected: Vec<RejectedKey>,
}

impl ImportReport {
    /// Number of keys that actually changed the target.
    pub fn applied(&self) -> usize {
        self.added.len() + self.updated.len()
    }

    /// Number of keys examined, including unchanged and rejected ones.
    pub fn examined(&self) -> usize {
        self.added.len()
            + self.updated.len()
            + self.unchanged.len()
            + self.skipped.len()
            + self.rejected.len()
    }
}

/// Apply `document` to `target` and report the fate of every key.
///
/// A document whose version is not [`FORMAT_VERSION`] is refused entirely:
/// every key lands in [`ImportReport::rejected`] and the target is untouched,
/// because a newer format may mean something different by the same key.
/// Otherwise each key is added, overwritten, kept, or recorded as unchanged
/// according to `policy`.
pub fn import(
    target: &mut SettingsTree,
    document: &PortDocument,
    policy: ImportPolicy,
) -> ImportReport {
    let mut report = ImportReport::default();
    if document.version != FORMAT_VERSION {
        for (key, _) in document.settings.iter() {
            report.rejected.push(RejectedKey {
                key: key.to_string(),
                reason: format!("unsupported document version {}", document.version),
            });
        }
        return report;
    }

    for (key, incoming) in document.settings.iter() {
        let previous = target.get(key).cloned();
        let change = KeyChange {
            key: key.to_string(),
            previous: previous.clone(),
            incoming: incoming.clone(),
        };
        match previous {
            None => {
                // Validated at parse time; ignore the impossible error.
                let _ = target.set(key, incoming.clone());
                report.added.push(change);
            }
            Some(old) if &old == incoming => report.unchanged.push(change),
            Some(_) => match policy {
                ImportPolicy::Overwrite => {
                    let _ = target.set(key, incoming.clone());
                    report.updated.push(change);
                }
                ImportPolicy::KeepExisting => report.skipped.push(change),
            },
        }
    }
    report
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn tree(pairs: &[(&str, SettingValue)]) -> SettingsTree {
        let mut tree = SettingsTree::new();
        for (key, value) in pairs {
            tree.set(key, value.clone()).expect("test key is valid");
        }
        tree
    }

    const SAMPLE: &str = "\
# Rust Studio settings export
!version 1
debugger.suspend.policy = \"thread\"
editor.font.size = 14
editor.recent.files = [\"Main.kt\", \"C:\\\\work\\\\app\"]
editor.soft.wrap = true
git.user.name = \"Ada Lovelace\"
";

    #[test]
    fn parses_a_realistic_export() {
        let document = parse(SAMPLE).expect("sample is valid");
        assert_eq!(document.version, 1);
        assert_eq!(document.settings.len(), 5);
        assert_eq!(
            document.settings.get("editor.font.size"),
            Some(&SettingValue::Int(14))
        );
        assert_eq!(
            document.settings.get("editor.soft.wrap"),
            Some(&SettingValue::Bool(true))
        );
        assert_eq!(
            document.settings.get("debugger.suspend.policy").and_then(|v| v.as_text()),
            Some("thread")
        );
        assert_eq!(
            document.settings.get("git.user.name").and_then(|v| v.as_text()),
            Some("Ada Lovelace")
        );
        assert_eq!(
            document.settings.get("editor.recent.files").and_then(|v| v.as_list()),
            Some(&["Main.kt".to_string(), "C:\\work\\app".to_string()][..])
        );
    }

    #[test]
    fn export_round_trips_through_parse() {
        let original = tree(&[
            ("editor.font.size", SettingValue::Int(-14)),
            ("editor.soft.wrap", SettingValue::Bool(false)),
            ("editor.tab.title", SettingValue::text("Hello\tworld\n\"quoted\" \\ ünïcode 🚀")),
            ("editor.recent.files", SettingValue::list(["a.kt", "b c.kt", ""])),
            ("empty.list", SettingValue::List(Vec::new())),
            ("extreme.int", SettingValue::Int(i64::MIN)),
        ]);
        let text = export_all(&original);
        let parsed = parse(&text).expect("export must parse");
        // Export sorts by key, so compare per key instead of by entry order.
        assert_eq!(parsed.settings.len(), original.len());
        for (key, value) in original.iter() {
            assert_eq!(parsed.settings.get(key), Some(value), "{key}");
        }
        assert_eq!(parsed.version, FORMAT_VERSION);
    }

    #[test]
    fn export_sorts_keys_and_writes_header() {
        let tree = tree(&[
            ("zeta.one", SettingValue::Int(1)),
            ("alpha.two", SettingValue::Int(2)),
            ("middle", SettingValue::Bool(true)),
        ]);
        let text = export_all(&tree);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines[0], "# Rust Studio settings export");
        assert_eq!(lines[1], "!version 1");
        assert_eq!(lines[2], "alpha.two = 2");
        assert_eq!(lines[3], "middle = true");
        assert_eq!(lines[4], "zeta.one = 1");
    }

    #[test]
    fn selection_matches_exact_keys_and_categories() {
        let tree = tree(&[
            ("editor.font.size", SettingValue::Int(14)),
            ("editorx.other", SettingValue::Int(1)),
            ("editor", SettingValue::Bool(true)),
            ("git.user.name", SettingValue::text("Ada")),
        ]);

        let category = Selection::from_categories(&["editor"]);
        let keys: Vec<&str> = category.selected(&tree).into_iter().map(|(k, _)| k).collect();
        assert_eq!(keys, vec!["editor.font.size", "editor"]);

        let exact = Selection::from_keys(&["git.user.name"]);
        let keys: Vec<&str> = exact.selected(&tree).into_iter().map(|(k, _)| k).collect();
        assert_eq!(keys, vec!["git.user.name"]);

        assert!(Selection::all().matches("anything.at.all"));
        assert!(!Selection::none().matches("editor"));
    }

    #[test]
    fn sensitive_keys_are_excluded_by_default() {
        let tree = tree(&[
            ("git.user.name", SettingValue::text("Ada")),
            ("git.auth.token", SettingValue::text("s3cret")),
            ("deploy.keystore.path", SettingValue::text("C:\\keys\\a.jks")),
        ]);
        let default_export = export_all(&tree);
        assert!(default_export.contains("git.user.name"));
        assert!(!default_export.contains("s3cret"));
        assert!(!default_export.contains("keystore"));

        let options = ExportOptions {
            include_sensitive: true,
        };
        let everything = export(&tree, &Selection::all(), &options);
        assert!(everything.contains("git.auth.token = \"s3cret\""));
        assert!(everything.contains("deploy.keystore.path"));
    }

    #[test]
    fn parses_comments_blank_lines_crlf_and_bom() {
        let text = "\u{feff}# comment\r\n\r\n  \r\neditor.tab.size = 4\r\n# trailing note\r\n";
        let document = parse(text).expect("comments and CRLF are fine");
        assert_eq!(document.settings.len(), 1);
        assert_eq!(
            document.settings.get("editor.tab.size"),
            Some(&SettingValue::Int(4))
        );
    }

    #[test]
    fn parses_lists_with_spacing() {
        let document = parse("k = [ \"a\" ,\"b\",  \"c d\" ]\nempty = []\n").expect("valid lists");
        assert_eq!(
            document.settings.get("k").and_then(|v| v.as_list()),
            Some(&["a".to_string(), "b".to_string(), "c d".to_string()][..])
        );
        assert_eq!(
            document.settings.get("empty").and_then(|v| v.as_list()),
            Some(&[][..])
        );
    }

    #[test]
    fn text_escapes_round_trip() {
        let text = SettingValue::text("quote \" slash \\ newline \n tab \t return \r end");
        let line = format!("k = {text}\n");
        let document = parse(&line).expect("escaped text parses");
        assert_eq!(document.settings.get("k"), Some(&text));
    }

    #[test]
    fn rejects_unterminated_string_with_line_number() {
        let error = parse("ok = 1\nbad = \"oops\n").expect_err("unterminated");
        assert_eq!(error.line, 2);
        assert!(error.message.contains("unterminated"), "{error}");
        assert_eq!(error.to_string(), "line 2: unterminated string");
    }

    #[test]
    fn rejects_unknown_escape() {
        let error = parse("k = \"a\\q\"").expect_err("bad escape");
        assert_eq!(error.line, 1);
        assert!(error.message.contains("unknown escape"), "{error}");
    }

    #[test]
    fn rejects_duplicate_key() {
        let error = parse("a.b = 1\na.b = 2\n").expect_err("duplicate");
        assert_eq!(error.line, 2);
        assert!(error.message.contains("duplicate setting `a.b`"), "{error}");
    }

    #[test]
    fn rejects_invalid_key() {
        for key in [".a", "a.", "a..b", "a b", "a/b", "ümlaut"] {
            let text = format!("{key} = 1\n");
            let error = parse(&text).expect_err("invalid key must fail");
            assert_eq!(error.line, 1, "key {key:?}");
            assert!(error.message.contains("invalid settings key"), "{error}");
        }
    }

    #[test]
    fn rejects_missing_equals_and_empty_value() {
        let error = parse("just words\n").expect_err("no equals");
        assert!(error.message.contains("key = value"), "{error}");
        let error = parse("k =\n").expect_err("empty value");
        assert!(error.message.contains("missing value"), "{error}");
    }

    #[test]
    fn rejects_bad_integers() {
        for text in ["k = +1", "k = 1x", "k = --1", "k = 99999999999999999999999999"] {
            let error = parse(text).expect_err("bad integer");
            assert_eq!(error.line, 1, "{text}");
        }
    }

    #[test]
    fn rejects_version_problems() {
        let error = parse("!version 2\n").expect_err("unsupported");
        assert!(error.message.contains("unsupported version 2"), "{error}");

        let error = parse("!version 1\n!version 1\n").expect_err("duplicate");
        assert!(error.message.contains("duplicate version"), "{error}");

        let error = parse("k = 1\n!version 1\n").expect_err("late version");
        assert!(error.message.contains("before settings"), "{error}");

        let error = parse("!version\n").expect_err("missing number");
        assert!(error.message.contains("needs a number"), "{error}");

        let error = parse("!banner hi\n").expect_err("unknown directive");
        assert!(error.message.contains("unknown directive"), "{error}");
    }

    #[test]
    fn rejects_trailing_garbage_after_values() {
        for text in ["k = true extra", "k = \"a\" x", "k = [\"a\"] x", "k = 1 2"] {
            let error = parse(text).expect_err("trailing text");
            assert_eq!(error.line, 1, "{text}");
        }
    }

    #[test]
    fn rejects_malformed_lists() {
        for text in ["k = [", "k = [\"a\"", "k = [\"a\",]", "k = [,]", "k = [a]"] {
            let error = parse(text).expect_err("bad list");
            assert_eq!(error.line, 1, "{text}");
        }
    }

    #[test]
    fn import_overwrite_reports_every_key() {
        let mut target = tree(&[
            ("editor.font.size", SettingValue::Int(12)),
            ("editor.soft.wrap", SettingValue::Bool(true)),
        ]);
        let document = PortDocument::new(tree(&[
            ("editor.font.size", SettingValue::Int(16)),
            ("editor.soft.wrap", SettingValue::Bool(true)),
            ("git.user.name", SettingValue::text("Ada")),
        ]));
        let report = import(&mut target, &document, ImportPolicy::Overwrite);

        assert_eq!(target.get("editor.font.size"), Some(&SettingValue::Int(16)));
        assert_eq!(report.added.len(), 1);
        assert_eq!(report.updated.len(), 1);
        assert_eq!(report.unchanged.len(), 1);
        assert_eq!(report.skipped.len(), 0);
        assert_eq!(report.applied(), 2);
        assert_eq!(report.examined(), 3);
        assert_eq!(report.updated[0].previous, Some(SettingValue::Int(12)));
        assert!(report.updated[0].changed());
        assert!(!report.unchanged[0].changed());
    }

    #[test]
    fn import_keep_existing_skips_conflicts() {
        let mut target = tree(&[("editor.font.size", SettingValue::Int(12))]);
        let document = PortDocument::new(tree(&[
            ("editor.font.size", SettingValue::Int(16)),
            ("editor.theme", SettingValue::text("dark")),
        ]));
        let report = import(&mut target, &document, ImportPolicy::KeepExisting);

        assert_eq!(target.get("editor.font.size"), Some(&SettingValue::Int(12)));
        assert_eq!(target.get("editor.theme"), Some(&SettingValue::text("dark")));
        assert_eq!(report.added.len(), 1);
        assert_eq!(report.updated.len(), 0);
        assert_eq!(report.skipped.len(), 1);
        assert_eq!(report.skipped[0].incoming, SettingValue::Int(16));
    }

    #[test]
    fn import_refuses_unknown_document_versions() {
        let mut target = tree(&[("keep.me", SettingValue::Bool(true))]);
        let document = PortDocument {
            version: 99,
            settings: tree(&[("a.b", SettingValue::Int(1)), ("c.d", SettingValue::Int(2))]),
        };
        let report = import(&mut target, &document, ImportPolicy::Overwrite);

        assert_eq!(target.len(), 1);
        assert_eq!(report.rejected.len(), 2);
        assert_eq!(report.applied(), 0);
        assert!(report.rejected[0].reason.contains("version 99"));
    }

    #[test]
    fn tree_set_replaces_in_place_and_remove_returns_value() {
        let mut tree = SettingsTree::new();
        tree.set("a.one", SettingValue::Int(1)).expect("valid");
        tree.set("b.two", SettingValue::Int(2)).expect("valid");
        tree.set("a.one", SettingValue::Int(3)).expect("valid");
        let keys: Vec<&str> = tree.keys().collect();
        assert_eq!(keys, vec!["a.one", "b.two"]);
        assert_eq!(tree.get("a.one"), Some(&SettingValue::Int(3)));
        assert_eq!(tree.remove("a.one"), Some(SettingValue::Int(3)));
        assert_eq!(tree.remove("a.one"), None);
        assert_eq!(tree.len(), 1);
        assert!(tree.set("bad key", SettingValue::Bool(true)).is_err());
    }

    #[test]
    fn key_validation_rules() {
        for key in ["a", "a.b", "editor.font.size", "x1.y-2.z_3", "9lives"] {
            assert!(is_valid_key(key), "{key} should be valid");
        }
        for key in ["", ".", "a.", ".a", "a..b", "a b", "a/b", "a.b!", "ümlaut"] {
            assert!(!is_valid_key(key), "{key} should be invalid");
        }
    }

    #[test]
    fn sensitive_key_markers() {
        for key in [
            "git.auth.token",
            "smtp.password",
            "api_key",
            "cloud.apikey",
            "signing.keystore",
            "private_key.pem",
            "deploy.credentials",
        ] {
            assert!(is_sensitive_key(key), "{key}");
        }
        for key in ["git.user.name", "editor.font.size", "recent.files"] {
            assert!(!is_sensitive_key(key), "{key}");
        }
    }

    #[test]
    fn value_kinds_and_accessors() {
        assert_eq!(SettingValue::Bool(true).kind().name(), "bool");
        assert_eq!(SettingValue::Int(1).kind(), ValueKind::Int);
        assert_eq!(SettingValue::text("x").kind(), ValueKind::Text);
        assert_eq!(SettingValue::list(["x"]).kind(), ValueKind::List);
        assert_eq!(SettingValue::Bool(true).as_bool(), Some(true));
        assert_eq!(SettingValue::Bool(true).as_int(), None);
        assert_eq!(SettingValue::Int(7).as_int(), Some(7));
        assert_eq!(SettingValue::text("hi").as_text(), Some("hi"));
        assert_eq!(
            SettingValue::list(["a", "b"]).as_list(),
            Some(&["a".to_string(), "b".to_string()][..])
        );
    }

    #[test]
    fn display_round_trips_every_value_kind() {
        let values = [
            SettingValue::Bool(false),
            SettingValue::Int(-42),
            SettingValue::Int(i64::MAX),
            SettingValue::text("plain"),
            SettingValue::text("with \"quotes\" and \\ and \n"),
            SettingValue::List(vec![]),
            SettingValue::List(vec!["one".to_string(), "two, three".to_string()]),
        ];
        for value in values {
            let line = format!("probe.key = {value}");
            let document = parse(&line).expect("display output must parse");
            assert_eq!(document.settings.get("probe.key"), Some(&value), "{line}");
        }
    }

    #[test]
    fn empty_input_is_an_empty_version_one_document() {
        let document = parse("").expect("empty document");
        assert_eq!(document.version, 1);
        assert!(document.settings.is_empty());
        let exported = export_all(&document.settings);
        assert_eq!(exported, "# Rust Studio settings export\n!version 1\n");
    }

    #[test]
    fn malformed_input_never_panics() {
        let samples: &[&str] = &[
            "",
            "\n\n\n",
            "=",
            " = ",
            "a =",
            "a = ",
            "a = \"",
            "a = \"\\",
            "a = \"\\u{1F600}\"",
            "a = [",
            "a = [\"",
            "a = [\"x\"",
            "a = [\"x\",",
            "a = [,,,,]",
            "a = 9999999999999999999999999999999999",
            "a = -9999999999999999999999999999999999",
            "!",
            "!version",
            "!version ",
            "!version x",
            "!version 1 2 3",
            "!unknown thing",
            "\u{0}",
            "a.b.c = \u{0}",
            "ü = 1",
            "a = ü",
            "a = true false",
            "# only a comment",
            "a = \"line\\nbreak\" trailing",
            &"a = [".repeat(200),
            &"a = \"".repeat(200),
            &"x".repeat(10_000),
        ];
        for sample in samples {
            let _ = parse(sample);
        }
    }
}
