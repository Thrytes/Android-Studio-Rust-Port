//! Editor color schemes - the model behind switching the editor theme
//! (parity item RS-017).
//!
//! A session has one active [`Scheme`] out of a [`SchemeSet`]. A scheme holds
//! chrome colors (`[editor]`) and text attributes for syntax tokens
//! (`[token.<name>]`), and may inherit from another scheme, so a light and a
//! dark variant can share one token palette while overriding just the colors
//! that must change.
//!
//! # Format
//!
//! A scheme file is UTF-8 text with one property per line. LF and CRLF line
//! endings are accepted, a leading byte-order mark is ignored and blank lines
//! are skipped. A line whose first non-blank character is `#` or `;` is a
//! comment; a `#` inside a value belongs to the color, and trailing text after
//! a value is an error rather than an inline comment.
//!
//! Top-level properties, before any section:
//!
//! - `name = Darcula` - the scheme name, used as its key in a [`SchemeSet`].
//! - `dark = true` - optional explicit light/dark flag. Accepts `true`/`false`,
//!   `yes`/`no`, `on`/`off` and `1`/`0`. When absent the flag is inferred from
//!   the editor background.
//! - `inherit = Light` - optional parent scheme name. Resolution walks the
//!   chain until a scheme has no parent and reports cycles instead of looping.
//!
//! Sections:
//!
//! - `[editor]` - chrome colors such as `background = #2B2B2B`,
//!   `caret = #A9B7C6` or `selection = #214283`. Keys are case-insensitive and
//!   stored lowercased.
//! - `[token.keyword]` - attributes for one token name with the properties
//!   `foreground`, `background`, `bold` and `italic`. Token names are kept as
//!   written. A lookup for `keyword.return` merges the most specific dotted
//!   prefix first and lets shorter prefixes (`keyword`) fill unset fields.
//!
//! Colors are `#RRGGBB`, `RRGGBB`, `#RGB` or `RGB` in either case - both the
//! CSS spelling and the bare hex IntelliJ color schemes use.
//!
//! Parsing is tolerant: a malformed line, unknown section, unknown property,
//! bad color or bad boolean is recorded in [`Scheme::errors`] and the rest of
//! the file still loads. Parsing never panics, whatever the input.

use std::collections::BTreeMap;
use std::fmt;

/// One 8-bit-per-channel RGB color.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Rgb {
    /// Red channel.
    pub r: u8,
    /// Green channel.
    pub g: u8,
    /// Blue channel.
    pub b: u8,
}

impl Rgb {
    /// Build a color from its channels.
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }

    /// Parse `#RRGGBB`, `RRGGBB`, `#RGB` or `RGB`, in either case.
    ///
    /// Surrounding whitespace is ignored and the leading `#` is optional.
    /// Anything else - a wrong length or a non-hex digit - returns `None`.
    pub fn parse(text: &str) -> Option<Self> {
        let trimmed = text.trim();
        let hex = trimmed.strip_prefix('#').unwrap_or(trimmed);
        let bytes = hex.as_bytes();
        let digit = |byte: u8| -> Option<u8> {
            match byte {
                b'0'..=b'9' => Some(byte - b'0'),
                b'a'..=b'f' => Some(byte - b'a' + 10),
                b'A'..=b'F' => Some(byte - b'A' + 10),
                _ => None,
            }
        };
        match bytes.len() {
            // Three digits expand like CSS: each nibble is doubled.
            3 => Some(Self::new(
                digit(bytes[0])? * 0x11,
                digit(bytes[1])? * 0x11,
                digit(bytes[2])? * 0x11,
            )),
            6 => Some(Self::new(
                digit(bytes[0])? * 0x10 + digit(bytes[1])?,
                digit(bytes[2])? * 0x10 + digit(bytes[3])?,
                digit(bytes[4])? * 0x10 + digit(bytes[5])?,
            )),
            _ => None,
        }
    }

    /// Perceived brightness in `0.0..=1.0` (BT.601 weights).
    ///
    /// Used to decide whether an unknown scheme is light or dark: below
    /// `0.5` reads as dark.
    pub fn luminance(self) -> f32 {
        (0.299 * f32::from(self.r) + 0.587 * f32::from(self.g) + 0.114 * f32::from(self.b)) / 255.0
    }

    /// The canonical `#RRGGBB` spelling.
    pub fn to_hex(self) -> String {
        self.to_string()
    }
}

impl fmt::Display for Rgb {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "#{:02X}{:02X}{:02X}", self.r, self.g, self.b)
    }
}

/// What went wrong on one line of a scheme file.
///
/// Every kind is a diagnostic only: parsing continues and the value is
/// either kept (duplicates keep the last occurrence) or dropped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SchemeErrorKind {
    /// The line is neither a comment, a section header nor `key = value`.
    MalformedLine,
    /// The section name is not `editor` or `token.<name>`.
    UnknownSection,
    /// `[token.]` was written without a token name.
    EmptySection,
    /// The property does not exist in the current section.
    UnknownProperty,
    /// A color is not `#RRGGBB`, `RRGGBB`, `#RGB` or `RGB`.
    InvalidColor,
    /// A boolean is not one of the accepted spellings.
    InvalidBool,
    /// The key was already set; the later value wins.
    DuplicateKey,
}

impl SchemeErrorKind {
    /// Short human-readable label used by [`SchemeError`]'s `Display`.
    pub fn label(self) -> &'static str {
        match self {
            Self::MalformedLine => "malformed line",
            Self::UnknownSection => "unknown section",
            Self::EmptySection => "empty section",
            Self::UnknownProperty => "unknown property",
            Self::InvalidColor => "invalid color",
            Self::InvalidBool => "invalid boolean",
            Self::DuplicateKey => "duplicate key",
        }
    }
}

/// One parsing diagnostic, tied to its 1-based source line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SchemeError {
    /// 1-based line number in the parsed text.
    pub line: usize,
    /// Category of the problem.
    pub kind: SchemeErrorKind,
    /// Specifics, e.g. the offending value.
    pub detail: String,
}

impl SchemeError {
    /// Build a diagnostic.
    pub fn new(line: usize, kind: SchemeErrorKind, detail: String) -> Self {
        Self { line, kind, detail }
    }
}

impl fmt::Display for SchemeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}: {}: {}", self.line, self.kind.label(), self.detail)
    }
}

/// Text attributes for one syntax token.
///
/// Each field is an override: `None` means "not set here", so inheritance and
/// dotted-prefix lookup can fill it from a broader entry.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TokenStyle {
    /// Text color.
    pub foreground: Option<Rgb>,
    /// Background color.
    pub background: Option<Rgb>,
    /// Whether the token is drawn bold.
    pub bold: Option<bool>,
    /// Whether the token is drawn italic.
    pub italic: Option<bool>,
}

impl TokenStyle {
    /// Whether no attribute is set.
    pub fn is_empty(&self) -> bool {
        self.foreground.is_none()
            && self.background.is_none()
            && self.bold.is_none()
            && self.italic.is_none()
    }

    /// Merge `self` over `base`: every field set here wins, unset fields are
    /// taken from `base`.
    pub fn merged_over(self, base: TokenStyle) -> TokenStyle {
        TokenStyle {
            foreground: self.foreground.or(base.foreground),
            background: self.background.or(base.background),
            bold: self.bold.or(base.bold),
            italic: self.italic.or(base.italic),
        }
    }
}

/// One parsed editor color scheme.
///
/// `name`, `dark`, `parent`, `editor` and `tokens` hold the last successfully
/// parsed value of each property; `errors` keeps every diagnostic in source
/// order and never prevents a scheme from being returned.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Scheme {
    /// Scheme name (`name` property); empty when the file omits it.
    pub name: String,
    /// Explicit light/dark flag (`dark` property), when present.
    pub dark: Option<bool>,
    /// Parent scheme name (`inherit` property), when present.
    pub parent: Option<String>,
    /// Editor chrome colors, keyed by lowercased name.
    pub editor: BTreeMap<String, Rgb>,
    /// Token attributes, keyed by the token name as written.
    pub tokens: BTreeMap<String, TokenStyle>,
    /// Diagnostics collected while parsing.
    pub errors: Vec<SchemeError>,
}

impl Scheme {
    /// Create an empty scheme with a name.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            ..Self::default()
        }
    }

    /// Parse a scheme file; see the module documentation for the format.
    pub fn parse(text: &str) -> Self {
        parse(text)
    }

    /// Light/dark flag: the explicit one, else inferred from the editor
    /// background's luminance, else `None` when neither is known.
    pub fn is_dark(&self) -> Option<bool> {
        self.dark.or_else(|| {
            self.editor
                .get("background")
                .map(|color| color.luminance() < 0.5)
        })
    }

    /// One editor chrome color by case-insensitive key.
    pub fn editor_color(&self, key: &str) -> Option<Rgb> {
        self.editor.get(&key.to_ascii_lowercase()).copied()
    }

    /// Attributes for `token`, merging dotted prefixes from most to least
    /// specific; unset fields of a specific entry come from its prefix.
    pub fn token_style(&self, token: &str) -> TokenStyle {
        lookup_token(&self.tokens, token)
    }

    /// Serialize back to the scheme format (without diagnostics).
    ///
    /// Parsing the output yields an equal scheme: sections are written in
    /// map order and every stored entry is emitted, including empty token
    /// sections.
    pub fn to_text(&self) -> String {
        let mut out = String::new();
        if !self.name.is_empty() {
            out.push_str("name = ");
            out.push_str(&self.name);
            out.push('\n');
        }
        if let Some(dark) = self.dark {
            out.push_str("dark = ");
            out.push_str(if dark { "true" } else { "false" });
            out.push('\n');
        }
        if let Some(parent) = &self.parent {
            out.push_str("inherit = ");
            out.push_str(parent);
            out.push('\n');
        }
        if !self.editor.is_empty() {
            out.push_str("\n[editor]\n");
            for (key, color) in &self.editor {
                out.push_str(key);
                out.push_str(" = ");
                out.push_str(&color.to_hex());
                out.push('\n');
            }
        }
        for (token, style) in &self.tokens {
            out.push_str("\n[token.");
            out.push_str(token);
            out.push_str("]\n");
            if let Some(color) = style.foreground {
                out.push_str("foreground = ");
                out.push_str(&color.to_hex());
                out.push('\n');
            }
            if let Some(color) = style.background {
                out.push_str("background = ");
                out.push_str(&color.to_hex());
                out.push('\n');
            }
            if let Some(bold) = style.bold {
                out.push_str(if bold { "bold = true\n" } else { "bold = false\n" });
            }
            if let Some(italic) = style.italic {
                out.push_str(if italic {
                    "italic = true\n"
                } else {
                    "italic = false\n"
                });
            }
        }
        out
    }
}

/// Which section properties are attributed to.
enum Section {
    Top,
    Editor,
    Token(String),
}

/// Parse a scheme file. Errors are collected in [`Scheme::errors`].
pub fn parse(text: &str) -> Scheme {
    let mut scheme = Scheme::default();
    let mut section = Section::Top;

    for (index, raw) in text.lines().enumerate() {
        let line_number = index + 1;
        let line = raw.trim_start_matches('\u{feff}').trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if let Some(inner) = line.strip_prefix('[') {
            match inner.strip_suffix(']') {
                Some(inner) => section = section_from(inner.trim(), line_number, &mut scheme),
                None => {
                    scheme.errors.push(SchemeError::new(
                        line_number,
                        SchemeErrorKind::MalformedLine,
                        format!("section header is not closed: {line}"),
                    ));
                    section = Section::Top;
                }
            }
            continue;
        }
        let Some((key, value)) = split_property(line) else {
            scheme.errors.push(SchemeError::new(
                line_number,
                SchemeErrorKind::MalformedLine,
                format!("expected 'key = value': {line}"),
            ));
            continue;
        };
        match &section {
            Section::Top => apply_top(&mut scheme, key, value, line_number),
            Section::Editor => apply_editor(&mut scheme, key, value, line_number),
            Section::Token(token) => apply_token(&mut scheme, token, key, value, line_number),
        }
    }
    scheme
}

/// Classify a section header and report an unknown one.
fn section_from(inner: &str, line: usize, scheme: &mut Scheme) -> Section {
    let lower = inner.to_ascii_lowercase();
    if lower == "editor" {
        return Section::Editor;
    }
    if lower.starts_with("token.") {
        // `token.` is ASCII, so byte 6 is always a char boundary.
        let name = inner[6..].trim();
        if !name.is_empty() {
            return Section::Token(name.to_string());
        }
        scheme.errors.push(SchemeError::new(
            line,
            SchemeErrorKind::EmptySection,
            "token section needs a name: [token.<name>]".to_string(),
        ));
        return Section::Top;
    }
    scheme.errors.push(SchemeError::new(
        line,
        SchemeErrorKind::UnknownSection,
        format!("unknown section [{inner}]"),
    ));
    Section::Top
}

/// Split `key = value` or `key: value` at the first separator.
fn split_property(line: &str) -> Option<(&str, &str)> {
    let index = line
        .char_indices()
        .find(|&(_, ch)| ch == '=' || ch == ':')
        .map(|(index, _)| index)?;
    let key = line[..index].trim();
    if key.is_empty() {
        return None;
    }
    Some((key, line[index + 1..].trim()))
}

/// Accepted boolean spellings, case-insensitive.
fn parse_bool(value: &str) -> Option<bool> {
    match value.to_ascii_lowercase().as_str() {
        "true" | "yes" | "on" | "1" => Some(true),
        "false" | "no" | "off" | "0" => Some(false),
        _ => None,
    }
}

/// Apply a top-level property.
fn apply_top(scheme: &mut Scheme, key: &str, value: &str, line: usize) {
    match key.to_ascii_lowercase().as_str() {
        "name" => {
            if value.is_empty() {
                scheme.errors.push(SchemeError::new(
                    line,
                    SchemeErrorKind::MalformedLine,
                    "name needs a value".to_string(),
                ));
            } else {
                if !scheme.name.is_empty() {
                    scheme.errors.push(SchemeError::new(
                        line,
                        SchemeErrorKind::DuplicateKey,
                        format!("name is already '{}'", scheme.name),
                    ));
                }
                scheme.name = value.to_string();
            }
        }
        "dark" => match parse_bool(value) {
            Some(flag) => {
                if scheme.dark.is_some() {
                    scheme.errors.push(SchemeError::new(
                        line,
                        SchemeErrorKind::DuplicateKey,
                        "dark is already set".to_string(),
                    ));
                }
                scheme.dark = Some(flag);
            }
            None => scheme.errors.push(SchemeError::new(
                line,
                SchemeErrorKind::InvalidBool,
                format!("'{value}' is not a boolean"),
            )),
        },
        "inherit" => {
            if value.is_empty() {
                scheme.errors.push(SchemeError::new(
                    line,
                    SchemeErrorKind::MalformedLine,
                    "inherit needs a scheme name".to_string(),
                ));
            } else {
                if scheme.parent.is_some() {
                    scheme.errors.push(SchemeError::new(
                        line,
                        SchemeErrorKind::DuplicateKey,
                        "inherit is already set".to_string(),
                    ));
                }
                scheme.parent = Some(value.to_string());
            }
        }
        _ => scheme.errors.push(SchemeError::new(
            line,
            SchemeErrorKind::UnknownProperty,
            format!("unknown top-level property '{key}'"),
        )),
    }
}

/// Apply one `[editor]` color.
fn apply_editor(scheme: &mut Scheme, key: &str, value: &str, line: usize) {
    let key = key.to_ascii_lowercase();
    match Rgb::parse(value) {
        Some(color) => {
            let replaced = scheme.editor.insert(key.clone(), color).is_some();
            if replaced {
                scheme.errors.push(SchemeError::new(
                    line,
                    SchemeErrorKind::DuplicateKey,
                    format!("editor color '{key}' is already set"),
                ));
            }
        }
        None => scheme.errors.push(SchemeError::new(
            line,
            SchemeErrorKind::InvalidColor,
            format!("editor color '{key}' has invalid value '{value}'"),
        )),
    }
}

/// Apply one token attribute, keeping diagnostics out of the map borrow.
fn apply_token(scheme: &mut Scheme, token: &str, key: &str, value: &str, line: usize) {
    let mut errors: Vec<(SchemeErrorKind, String)> = Vec::new();
    {
        let style = scheme.tokens.entry(token.to_string()).or_default();
        match key.to_ascii_lowercase().as_str() {
            "foreground" => match Rgb::parse(value) {
                Some(color) => {
                    if style.foreground.replace(color).is_some() {
                        errors.push((
                            SchemeErrorKind::DuplicateKey,
                            "foreground is already set".to_string(),
                        ));
                    }
                }
                None => errors.push((
                    SchemeErrorKind::InvalidColor,
                    format!("invalid foreground '{value}'"),
                )),
            },
            "background" => match Rgb::parse(value) {
                Some(color) => {
                    if style.background.replace(color).is_some() {
                        errors.push((
                            SchemeErrorKind::DuplicateKey,
                            "background is already set".to_string(),
                        ));
                    }
                }
                None => errors.push((
                    SchemeErrorKind::InvalidColor,
                    format!("invalid background '{value}'"),
                )),
            },
            "bold" => match parse_bool(value) {
                Some(flag) => {
                    if style.bold.replace(flag).is_some() {
                        errors.push((
                            SchemeErrorKind::DuplicateKey,
                            "bold is already set".to_string(),
                        ));
                    }
                }
                None => errors.push((
                    SchemeErrorKind::InvalidBool,
                    format!("invalid bold '{value}'"),
                )),
            },
            "italic" => match parse_bool(value) {
                Some(flag) => {
                    if style.italic.replace(flag).is_some() {
                        errors.push((
                            SchemeErrorKind::DuplicateKey,
                            "italic is already set".to_string(),
                        ));
                    }
                }
                None => errors.push((
                    SchemeErrorKind::InvalidBool,
                    format!("invalid italic '{value}'"),
                )),
            },
            _ => errors.push((
                SchemeErrorKind::UnknownProperty,
                format!("unknown token property '{key}'"),
            )),
        }
    }
    for (kind, detail) in errors {
        scheme
            .errors
            .push(SchemeError::new(line, kind, format!("token '{token}': {detail}")));
    }
}

/// Merge a token lookup across dotted prefixes, most specific first.
fn lookup_token(tokens: &BTreeMap<String, TokenStyle>, token: &str) -> TokenStyle {
    let mut style = TokenStyle::default();
    let mut candidate = token;
    loop {
        if let Some(entry) = tokens.get(candidate) {
            style = style.merged_over(*entry);
        }
        match candidate.rfind('.') {
            Some(index) => candidate = &candidate[..index],
            None => break,
        }
    }
    style
}

/// Every known scheme plus the one that is active.
///
/// Insertion order does not matter: schemes are keyed by name and iterated in
/// name order. The first scheme inserted becomes active so a freshly loaded
/// set always has a theme to apply.
#[derive(Debug, Clone, Default)]
pub struct SchemeSet {
    schemes: BTreeMap<String, Scheme>,
    active: Option<String>,
}

impl SchemeSet {
    /// Create an empty set.
    pub fn new() -> Self {
        Self::default()
    }

    /// Add or replace a scheme. Returns `false` for an unnamed scheme.
    ///
    /// The first inserted scheme becomes active; replacing the active scheme
    /// keeps it active.
    pub fn insert(&mut self, scheme: Scheme) -> bool {
        if scheme.name.is_empty() {
            return false;
        }
        let name = scheme.name.clone();
        if self.active.is_none() {
            self.active = Some(name.clone());
        }
        self.schemes.insert(name, scheme);
        true
    }

    /// Remove a scheme. If it was active, the first remaining scheme becomes
    /// active, or nothing does when the set becomes empty.
    pub fn remove(&mut self, name: &str) -> Option<Scheme> {
        let removed = self.schemes.remove(name);
        if removed.is_some() && self.active.as_deref() == Some(name) {
            self.active = self.schemes.keys().next().cloned();
        }
        removed
    }

    /// One scheme by exact name.
    pub fn get(&self, name: &str) -> Option<&Scheme> {
        self.schemes.get(name)
    }

    /// All scheme names, sorted.
    pub fn names(&self) -> Vec<&str> {
        self.schemes.keys().map(String::as_str).collect()
    }

    /// Number of schemes.
    pub fn len(&self) -> usize {
        self.schemes.len()
    }

    /// Whether no scheme is stored.
    pub fn is_empty(&self) -> bool {
        self.schemes.is_empty()
    }

    /// Name of the active scheme.
    pub fn active_name(&self) -> Option<&str> {
        self.active.as_deref()
    }

    /// The active scheme itself.
    pub fn active(&self) -> Option<&Scheme> {
        self.active.as_deref().and_then(|name| self.schemes.get(name))
    }

    /// Make `name` active. Returns `false` when it is not in the set.
    pub fn set_active(&mut self, name: &str) -> bool {
        if self.schemes.contains_key(name) {
            self.active = Some(name.to_string());
            true
        } else {
            false
        }
    }

    /// Resolve one named scheme through its whole inheritance chain.
    ///
    /// Returns `None` only when `name` itself is unknown; a missing parent is
    /// reported on the [`ResolvedScheme`] instead.
    pub fn resolved(&self, name: &str) -> Option<ResolvedScheme> {
        self.schemes.get(name)?;
        let mut resolved = ResolvedScheme {
            name: name.to_string(),
            ..ResolvedScheme::default()
        };
        let mut current = name.to_string();
        loop {
            if resolved.chain.iter().any(|entry| entry == &current) {
                resolved.cycle = true;
                break;
            }
            resolved.chain.push(current.clone());
            let Some(scheme) = self.schemes.get(&current) else {
                resolved.missing_parent = Some(current);
                break;
            };
            if resolved.dark.is_none() {
                resolved.dark = scheme.dark;
            }
            for (key, color) in &scheme.editor {
                resolved.editor.entry(key.clone()).or_insert(*color);
            }
            for (token, style) in &scheme.tokens {
                let slot = resolved.tokens.entry(token.clone()).or_default();
                *slot = (*slot).merged_over(*style);
            }
            match &scheme.parent {
                Some(parent) => current = parent.clone(),
                None => break,
            }
        }
        Some(resolved)
    }

    /// Resolve the active scheme, if one is active.
    pub fn resolved_active(&self) -> Option<ResolvedScheme> {
        let name = self.active.as_deref()?;
        self.resolved(name)
    }
}

/// A scheme with its inheritance chain applied.
///
/// The scheme's own values win over each parent's, field by field: an editor
/// color is only taken from a parent when the child does not define it, and a
/// token attribute keeps the child's foreground while inheriting bold.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ResolvedScheme {
    /// Name of the scheme that was resolved.
    pub name: String,
    /// Merged editor chrome colors.
    pub editor: BTreeMap<String, Rgb>,
    /// Merged token attributes.
    pub tokens: BTreeMap<String, TokenStyle>,
    /// Names visited from the scheme up to the last resolved parent.
    pub chain: Vec<String>,
    /// Whether the chain revisited a name (a parent cycle).
    pub cycle: bool,
    /// Parent name that was not in the set, when the chain is broken.
    pub missing_parent: Option<String>,
    /// Explicit dark flag from the most specific scheme that set one.
    dark: Option<bool>,
}

impl ResolvedScheme {
    /// Light/dark flag: explicit when any scheme set it, else inferred from
    /// the merged background, else light.
    pub fn is_dark(&self) -> bool {
        self.dark
            .or_else(|| {
                self.editor
                    .get("background")
                    .map(|color| color.luminance() < 0.5)
            })
            .unwrap_or(false)
    }

    /// One editor chrome color by case-insensitive key.
    pub fn editor_color(&self, key: &str) -> Option<Rgb> {
        self.editor.get(&key.to_ascii_lowercase()).copied()
    }

    /// Attributes for `token` with dotted-prefix fallback, like
    /// [`Scheme::token_style`].
    pub fn token_style(&self, token: &str) -> TokenStyle {
        lookup_token(&self.tokens, token)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIGHT: &str = "\
# Rust Studio Light - based on the default IntelliJ light scheme.
name = Rust Studio Light
dark = false

[editor]
background = #FFFFFF
foreground = #1F1F1F
caret = #000000
selection = #B4D7FF
line-number = #909090

[token.keyword]
foreground = #0033B3
bold = true

[token.string]
foreground = #067D17

[token.comment]
foreground = #8C8C8C
italic = true
";

    const DARK: &str = "\
; Darcula keeps the light token palette but swaps the chrome colors.
name = Darcula
dark = true
inherit = Rust Studio Light

[editor]
background = #2B2B2B
foreground = #A9B7C6

[token.keyword]
foreground = #CC7832
italic = false
";

    #[test]
    fn parses_a_realistic_light_scheme() {
        let scheme = Scheme::parse(LIGHT);
        assert_eq!(scheme.name, "Rust Studio Light");
        assert_eq!(scheme.dark, Some(false));
        assert!(scheme.parent.is_none());
        assert!(scheme.errors.is_empty(), "{:?}", scheme.errors);
        assert_eq!(scheme.editor_color("background"), Rgb::parse("#FFFFFF"));
        assert_eq!(scheme.editor_color("Line-Number"), Rgb::parse("#909090"));
        assert_eq!(scheme.token_style("keyword").bold, Some(true));
        assert_eq!(scheme.token_style("comment").italic, Some(true));
        assert_eq!(scheme.token_style("string").foreground, Rgb::parse("#067D17"));
    }

    #[test]
    fn parses_a_realistic_dark_scheme() {
        let scheme = Scheme::parse(DARK);
        assert_eq!(scheme.name, "Darcula");
        assert_eq!(scheme.parent.as_deref(), Some("Rust Studio Light"));
        assert_eq!(scheme.is_dark(), Some(true));
        assert!(scheme.errors.is_empty(), "{:?}", scheme.errors);
        assert_eq!(scheme.editor_color("background"), Rgb::parse("#2B2B2B"));
        assert_eq!(scheme.token_style("keyword").italic, Some(false));
        assert_eq!(scheme.token_style("keyword").bold, None);
    }

    #[test]
    fn accepts_every_color_spelling() {
        assert_eq!(Rgb::parse("#fff"), Some(Rgb::new(255, 255, 255)));
        assert_eq!(Rgb::parse("ABC"), Some(Rgb::new(0xAA, 0xBB, 0xCC)));
        assert_eq!(Rgb::parse(" #ff0000 "), Some(Rgb::new(255, 0, 0)));
        assert_eq!(Rgb::parse("2b2B2b"), Some(Rgb::new(0x2B, 0x2B, 0x2B)));
        // Wrong length and non-hex digits are rejected, not guessed.
        assert_eq!(Rgb::parse("#12345"), None);
        assert_eq!(Rgb::parse("#gggggg"), None);
        assert_eq!(Rgb::parse(""), None);
        assert_eq!(Rgb::parse("#"), None);
        assert_eq!(Rgb::parse("🌍"), None);
    }

    #[test]
    fn invalid_color_is_reported_and_the_rest_loads() {
        let scheme = Scheme::parse("name = X\n[editor]\nbackground = #GGGGGG\nforeground = #101010\n");
        assert_eq!(scheme.errors.len(), 1);
        assert_eq!(scheme.errors[0].line, 3);
        assert_eq!(scheme.errors[0].kind, SchemeErrorKind::InvalidColor);
        assert_eq!(scheme.editor_color("background"), None);
        assert_eq!(scheme.editor_color("foreground"), Rgb::parse("#101010"));
    }

    #[test]
    fn malformed_line_is_reported() {
        let scheme = Scheme::parse("name = X\njust words\n=\n");
        assert_eq!(scheme.errors.len(), 2);
        assert_eq!(scheme.errors[0].line, 2);
        assert_eq!(scheme.errors[0].kind, SchemeErrorKind::MalformedLine);
        // An empty key is malformed too.
        assert_eq!(scheme.errors[1].kind, SchemeErrorKind::MalformedLine);
    }

    #[test]
    fn unclosed_section_header_is_reported() {
        let scheme = Scheme::parse("[editor\nbackground = #FFF\n");
        assert_eq!(scheme.errors[0].kind, SchemeErrorKind::MalformedLine);
        // The bad header falls back to top-level, so the color is unknown there.
        assert_eq!(scheme.errors[1].kind, SchemeErrorKind::UnknownProperty);
        assert!(scheme.editor.is_empty());
    }

    #[test]
    fn unknown_and_empty_sections_are_reported() {
        let scheme = Scheme::parse("[nonsense]\n[token.]\n[editor]\ncaret = #000000\n");
        assert_eq!(scheme.errors[0].kind, SchemeErrorKind::UnknownSection);
        assert_eq!(scheme.errors[1].kind, SchemeErrorKind::EmptySection);
        assert_eq!(scheme.editor_color("caret"), Rgb::parse("#000000"));
    }

    #[test]
    fn unknown_properties_are_reported_per_section() {
        let scheme =
            Scheme::parse("mystery = 1\n[editor]\nborder = #FFFFFF\n[token.keyword]\nunderline = true\n");
        assert_eq!(scheme.errors.len(), 2);
        assert!(scheme
            .errors
            .iter()
            .all(|error| error.kind == SchemeErrorKind::UnknownProperty));
        // Editor chrome keys are open-ended, so `border` is accepted as a color.
        assert_eq!(scheme.editor_color("border"), Rgb::parse("#FFFFFF"));
    }

    #[test]
    fn invalid_boolean_is_reported() {
        let scheme = Scheme::parse("dark = maybe\n[token.keyword]\nbold = 2\n");
        assert_eq!(scheme.errors.len(), 2);
        assert!(scheme
            .errors
            .iter()
            .all(|error| error.kind == SchemeErrorKind::InvalidBool));
        assert_eq!(scheme.dark, None);
        // `1` and `0` are accepted spellings.
        let accepted = Scheme::parse("dark = 1\n[token.keyword]\nbold = 0\n");
        assert!(accepted.errors.is_empty());
        assert_eq!(accepted.dark, Some(true));
        assert_eq!(accepted.token_style("keyword").bold, Some(false));
    }

    #[test]
    fn duplicate_properties_keep_the_last_value() {
        let scheme = Scheme::parse(
            "name = First\nname = Second\n[editor]\nbackground = #111111\nbackground = #222222\n\
             [token.keyword]\nbold = true\nbold = false\n",
        );
        assert_eq!(scheme.name, "Second");
        assert_eq!(scheme.editor_color("background"), Rgb::parse("#222222"));
        assert_eq!(scheme.token_style("keyword").bold, Some(false));
        assert_eq!(
            scheme
                .errors
                .iter()
                .filter(|error| error.kind == SchemeErrorKind::DuplicateKey)
                .count(),
            3
        );
    }

    #[test]
    fn empty_input_is_an_empty_scheme() {
        let scheme = Scheme::parse("");
        assert_eq!(scheme, Scheme::default());
        assert!(scheme.errors.is_empty());
    }

    #[test]
    fn crlf_and_a_bom_are_tolerated() {
        let text = "\u{feff}# comment\r\nname = Windows\r\n[editor]\r\nbackground = #FFFFFF\r\n";
        let scheme = Scheme::parse(text);
        assert_eq!(scheme.name, "Windows");
        assert_eq!(scheme.editor_color("background"), Rgb::parse("#FFFFFF"));
        assert!(scheme.errors.is_empty(), "{:?}", scheme.errors);
    }

    #[test]
    fn inheritance_merges_editor_colors_child_first() {
        let mut set = SchemeSet::new();
        assert!(set.insert(Scheme::parse(LIGHT)));
        assert!(set.insert(Scheme::parse(DARK)));
        let resolved = set.resolved("Darcula").unwrap();
        assert!(!resolved.cycle);
        assert_eq!(resolved.chain, vec!["Darcula", "Rust Studio Light"]);
        // Child wins where it defines a color, parent fills the rest.
        assert_eq!(resolved.editor_color("background"), Rgb::parse("#2B2B2B"));
        assert_eq!(resolved.editor_color("caret"), Rgb::parse("#000000"));
        assert_eq!(resolved.editor_color("selection"), Rgb::parse("#B4D7FF"));
    }

    #[test]
    fn inheritance_merges_token_fields_individually() {
        let mut set = SchemeSet::new();
        set.insert(Scheme::parse(LIGHT));
        set.insert(Scheme::parse(DARK));
        let resolved = set.resolved("Darcula").unwrap();
        let keyword = resolved.token_style("keyword");
        assert_eq!(keyword.foreground, Rgb::parse("#CC7832"));
        assert_eq!(keyword.bold, Some(true)); // inherited from the light scheme
        assert_eq!(keyword.italic, Some(false)); // overridden by the dark scheme
        // Tokens only the parent defines stay available.
        assert!(resolved.token_style("comment").italic == Some(true));
    }

    #[test]
    fn inheritance_cycle_terminates_and_is_flagged() {
        let mut set = SchemeSet::new();
        set.insert(Scheme::parse(
            "name = A\ninherit = B\n[editor]\nbackground = #000000\n",
        ));
        set.insert(Scheme::parse(
            "name = B\ninherit = A\n[editor]\ncaret = #FFFFFF\n",
        ));
        let resolved = set.resolved("A").unwrap();
        assert!(resolved.cycle);
        assert_eq!(resolved.chain, vec!["A", "B"]);
        assert_eq!(resolved.editor_color("background"), Rgb::parse("#000000"));
        assert_eq!(resolved.editor_color("caret"), Rgb::parse("#FFFFFF"));
    }

    #[test]
    fn missing_parent_is_recorded() {
        let mut set = SchemeSet::new();
        set.insert(Scheme::parse(
            "name = Child\ninherit = Nope\n[editor]\nbackground = #FFFFFF\n",
        ));
        let resolved = set.resolved("Child").unwrap();
        assert_eq!(resolved.missing_parent.as_deref(), Some("Nope"));
        assert!(!resolved.cycle);
        assert_eq!(resolved.chain, vec!["Child", "Nope"]);
        // Resolving an unknown scheme itself is the only `None` case.
        assert!(set.resolved("Unknown").is_none());
    }

    #[test]
    fn token_lookup_merges_dotted_prefixes() {
        let scheme = Scheme::parse(
            "name = S\n[token.keyword]\nforeground = #112233\n\
             [token.keyword.return]\nbold = true\n",
        );
        let exact = scheme.token_style("keyword.return");
        assert_eq!(exact.bold, Some(true));
        assert_eq!(exact.foreground, Rgb::parse("#112233"));
        assert_eq!(scheme.token_style("keyword.loop").foreground, Rgb::parse("#112233"));
        assert_eq!(scheme.token_style("string"), TokenStyle::default());
    }

    #[test]
    fn explicit_dark_flag_wins_over_the_background() {
        let scheme = Scheme::parse("name = E\ndark = false\n[editor]\nbackground = #000000\n");
        assert_eq!(scheme.is_dark(), Some(false));
    }

    #[test]
    fn dark_is_inferred_from_the_background() {
        let light = Scheme::parse("name = L\n[editor]\nbackground = #FFFFFF\n");
        assert_eq!(light.is_dark(), Some(false));
        let dark = Scheme::parse("name = D\n[editor]\nbackground = #202020\n");
        assert_eq!(dark.is_dark(), Some(true));
        let unknown = Scheme::parse("name = U\n");
        assert_eq!(unknown.is_dark(), None);
        // A resolved scheme defaults to light when nothing is known.
        let mut set = SchemeSet::new();
        set.insert(Scheme::parse("name = U\n"));
        assert!(!set.resolved("U").unwrap().is_dark());
    }

    #[test]
    fn scheme_set_inserts_and_switches_active() {
        let mut set = SchemeSet::new();
        assert!(set.is_empty());
        assert_eq!(set.active_name(), None);
        assert!(set.insert(Scheme::parse("name = A\n")));
        // The first inserted scheme is active; later inserts do not steal it.
        assert_eq!(set.active_name(), Some("A"));
        assert!(set.insert(Scheme::parse("name = B\n")));
        assert_eq!(set.active_name(), Some("A"));
        assert_eq!(set.names(), vec!["A", "B"]);
        assert_eq!(set.len(), 2);
        assert!(set.set_active("B"));
        assert_eq!(set.active_name(), Some("B"));
        assert_eq!(set.active().unwrap().name, "B");
        assert!(!set.set_active("C"));
        assert_eq!(set.active_name(), Some("B"));
        // Unnamed schemes are rejected.
        assert!(!set.insert(Scheme::parse("[editor]\ncaret = #000000\n")));
        assert_eq!(set.len(), 2);
    }

    #[test]
    fn scheme_set_remove_falls_back_to_the_next_scheme() {
        let mut set = SchemeSet::new();
        set.insert(Scheme::parse("name = A\n"));
        set.insert(Scheme::parse("name = B\n"));
        set.set_active("B");
        assert!(set.remove("B").is_some());
        assert_eq!(set.active_name(), Some("A"));
        assert!(set.remove("A").is_some());
        assert_eq!(set.active_name(), None);
        assert!(set.remove("A").is_none());
    }

    #[test]
    fn scheme_set_without_active_resolves_nothing() {
        let set = SchemeSet::new();
        assert!(set.resolved_active().is_none());
        let mut set = SchemeSet::new();
        set.insert(Scheme::parse("name = A\ndark = true\n"));
        assert!(set.resolved_active().unwrap().is_dark());
    }

    #[test]
    fn scheme_text_round_trips() {
        for source in [LIGHT, DARK] {
            let scheme = Scheme::parse(source);
            let again = Scheme::parse(&scheme.to_text());
            assert_eq!(again, scheme);
        }
        // An empty scheme serializes to an empty file.
        assert_eq!(Scheme::default().to_text(), "");
    }

    #[test]
    fn non_ascii_input_never_panics() {
        let scheme = Scheme::parse("名 = 値\n[token.ké]\nforeground = #FFF\n☃ = ☃\n[编辑]");
        assert_eq!(scheme.token_style("ké").foreground, Rgb::parse("#FFF"));
        assert!(scheme
            .errors
            .iter()
            .any(|error| error.kind == SchemeErrorKind::UnknownSection));
        assert_eq!(Rgb::parse("ééé"), None);
    }

    #[test]
    fn rgb_display_zero_pads() {
        assert_eq!(Rgb::new(0, 5, 255).to_hex(), "#0005FF");
        assert_eq!(Rgb::new(0x2B, 0x2B, 0x2B).to_string(), "#2B2B2B");
    }

    #[test]
    fn rgb_luminance_separates_light_and_dark() {
        assert!(Rgb::new(255, 255, 255).luminance() > 0.99);
        assert!(Rgb::new(0, 0, 0).luminance() < 0.01);
        assert!(Rgb::new(43, 43, 43).luminance() < 0.5);
        assert!(Rgb::new(255, 255, 0).luminance() > Rgb::new(0, 0, 255).luminance());
    }
}
