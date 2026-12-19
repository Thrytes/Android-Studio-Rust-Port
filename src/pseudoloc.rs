//! Pseudolocalization for Android string resources (catalog RS-540).
//!
//! Pseudo-locales expose hard-coded strings and layout that only works for one
//! language. Android ships two of them: `en-rXA` accents every letter so an
//! English string still reads as English, and `ar-rXB` additionally wraps each
//! value in right-to-left context so mirrored layouts can be checked. This
//! module is the pure model behind that feature: it transforms resource values
//! and writes the `values-en-rXA` / `values-ar-rXB` resource files.
//!
//! # Pseudo text model
//!
//! A value is walked left to right and split into *kept* spans and free text.
//! Kept spans are copied byte for byte because changing them would break the
//! resource:
//!
//! - format specifiers (`%s`, `%d`, `%1$s`, `%1$.2f`, `%%`, ...),
//! - escapes (`\n`, `\t`, `\'`, `\\`, `\u1234`, ...),
//! - XML markup tags (`<b>`, `</b>`, `<xliff:g id="x">`, ...),
//! - entities (`&amp;`, `&#39;`, ...),
//! - CDATA sections (`<![CDATA[...]]>`).
//!
//! Every other character goes through [`accent_char`]: letters are replaced by
//! an accented lookalike (`a` -> `å`, `A` -> `Å`), digits and punctuation stay
//! as they are. After accenting, the text is padded with `…` and accented
//! filler letters so its length grows by [`PseudoConfig::expansion_percent`]
//! percent - the average translation is longer than English and layouts should
//! be tested with longer text. Padding is inserted after the last alphabetic
//! free-text run, so it lands inside trailing markup such as `</b>`. Finally a
//! bidi pseudo-locale wraps the whole value with directional controls.
//!
//! # Resource file model
//!
//! [`parse_strings_xml`] reads the subset of `strings.xml` the feature needs:
//! a `<resources>` root containing `<string>`, `<string-array>` (with
//! `<item>` children) and `<plurals>` (with `<item quantity="...">` children).
//! An XML declaration, comments and unknown elements (`<dimen>`, `<color>`,
//! ...) are skipped. Attribute values decode the usual XML entities. Values are
//! trimmed of surrounding ASCII whitespace, because XML formatting otherwise
//! adds indentation to every value. Malformed input returns an [`XmlError`]
//! with a byte offset; it never panics.
//!
//! [`write_pseudo_resources`] turns the parsed model back into a complete
//! resource file whose values are pseudo-localized. Entries declared
//! `translatable="false"` are omitted: they are not meant to be translated.
//!
//! # Example
//!
//! ```
//! use std::fs;
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! // In the crate this module lives in:
//! // let xml = r#"<resources><string name="hello">Hello %1$s</string></resources>"#;
//! // let out = pseudoloc::pseudo_resources(xml, &pseudoloc::PseudoConfig::accented())?;
//! // assert!(out.contains("%1$s"));
//! # Ok(())
//! # }
//! ```

use std::fmt;

/// Locale qualifier of the accented pseudo-locale.
pub const ACCENT_LOCALE_QUALIFIER: &str = "en-rXA";
/// Locale qualifier of the bidi pseudo-locale.
pub const BIDI_LOCALE_QUALIFIER: &str = "ar-rXB";

/// Default length growth of pseudo text, in percent.
pub const DEFAULT_EXPANSION_PERCENT: u8 = 30;

/// Which pseudo-locale a configuration targets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PseudoKind {
    /// Accented English (`en-rXA`).
    Accented,
    /// Accented English inside right-to-left context (`ar-rXB`).
    Bidi,
}

impl PseudoKind {
    /// Resource qualifier for this pseudo-locale (`en-rXA` / `ar-rXB`).
    pub fn qualifier(self) -> &'static str {
        match self {
            PseudoKind::Accented => ACCENT_LOCALE_QUALIFIER,
            PseudoKind::Bidi => BIDI_LOCALE_QUALIFIER,
        }
    }
}

/// Directional wrapping applied to a pseudo value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BidiWrap {
    /// No wrapping (`en-rXA`).
    None,
    /// Right-to-left embedding: U+202B ... U+202C (`ar-rXB`).
    Embedding,
    /// Right-to-left isolate: U+2067 ... U+2069.
    Isolate,
    /// Visible corner brackets, useful when directional controls are hidden.
    Brackets,
}

/// How pseudo text is produced.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PseudoConfig {
    /// Target pseudo-locale.
    pub kind: PseudoKind,
    /// Length growth in percent, clamped to 0..=100.
    pub expansion_percent: u8,
    /// Directional wrapping applied at the end.
    pub wrap: BidiWrap,
}

impl PseudoConfig {
    /// Accented pseudo-locale: accents, length growth, no wrapping.
    pub fn accented() -> Self {
        Self {
            kind: PseudoKind::Accented,
            expansion_percent: DEFAULT_EXPANSION_PERCENT,
            wrap: BidiWrap::None,
        }
    }

    /// Bidi pseudo-locale: accents, length growth and RTL embedding.
    pub fn bidi() -> Self {
        Self {
            kind: PseudoKind::Bidi,
            expansion_percent: DEFAULT_EXPANSION_PERCENT,
            wrap: BidiWrap::Embedding,
        }
    }

    /// Set the length growth (clamped to 0..=100).
    pub fn with_expansion(mut self, percent: u8) -> Self {
        self.expansion_percent = percent.min(100);
        self
    }

    /// Set the directional wrapping.
    pub fn with_wrap(mut self, wrap: BidiWrap) -> Self {
        self.wrap = wrap;
        self
    }

    /// Resource qualifier of the configured pseudo-locale.
    pub fn qualifier(&self) -> &'static str {
        self.kind.qualifier()
    }
}

impl Default for PseudoConfig {
    fn default() -> Self {
        Self::accented()
    }
}

/// What a kept span is, so callers can highlight or re-check it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeptKind {
    /// A printf-style format specifier (`%1$s`, `%d`, `%%`, ...).
    FormatSpecifier,
    /// A backslash escape (`\n`, `\'`, `\u1234`, ...).
    Escape,
    /// An XML markup tag (`<b>`, `</b>`, ...).
    XmlTag,
    /// An XML entity (`&amp;`, `&#39;`, ...).
    Entity,
    /// A CDATA section.
    CData,
}

/// A byte range of `text` that pseudo-localization copies verbatim.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    /// Start byte offset (always a char boundary).
    pub start: usize,
    /// End byte offset, exclusive (always a char boundary).
    pub end: usize,
    /// What the span holds.
    pub kind: KeptKind,
}

/// Accented lookalike of `c`, or `c` itself for digits, punctuation and
/// characters that already belong to another script.
pub fn accent_char(c: char) -> char {
    match c {
        'a' => 'å',
        'b' => 'ƀ',
        'c' => 'ç',
        'd' => 'ð',
        'e' => 'é',
        'f' => 'ƒ',
        'g' => 'ĝ',
        'h' => 'ĥ',
        'i' => 'î',
        'j' => 'ĵ',
        'k' => 'ķ',
        'l' => 'ļ',
        'm' => 'ɱ',
        'n' => 'ñ',
        'o' => 'ö',
        'p' => 'þ',
        'q' => 'ǫ',
        'r' => 'ŕ',
        's' => 'š',
        't' => 'ţ',
        'u' => 'û',
        'v' => 'ṽ',
        'w' => 'ŵ',
        'x' => 'ẋ',
        'y' => 'ý',
        'z' => 'ž',
        'A' => 'Å',
        'B' => 'Ɓ',
        'C' => 'Ç',
        'D' => 'Ð',
        'E' => 'É',
        'F' => 'Ƒ',
        'G' => 'Ĝ',
        'H' => 'Ĥ',
        'I' => 'Î',
        'J' => 'Ĵ',
        'K' => 'Ķ',
        'L' => 'Ļ',
        'M' => 'Ṁ',
        'N' => 'Ñ',
        'O' => 'Ö',
        'P' => 'Þ',
        'Q' => 'Ǫ',
        'R' => 'Ŕ',
        'S' => 'Š',
        'T' => 'Ţ',
        'U' => 'Û',
        'V' => 'Ṽ',
        'W' => 'Ŵ',
        'X' => 'Ẋ',
        'Y' => 'Ý',
        'Z' => 'Ž',
        other => other,
    }
}

/// Locate every span of `text` that must be copied verbatim: format
/// specifiers, escapes, XML tags, entities and CDATA.
///
/// The spans are sorted, non-overlapping and always sit on char boundaries.
/// Incomplete markers (`%`, a lone `\`, `<` without `>`) are treated as
/// ordinary text, so any input is accepted.
pub fn kept_spans(text: &str) -> Vec<Span> {
    let bytes = text.as_bytes();
    let mut spans = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => {
                let start = i;
                let mut j = i + 1;
                if j < bytes.len() {
                    let c = text[j..].chars().next().unwrap();
                    j += c.len_utf8();
                    if c == 'u' {
                        let mut hex = 0;
                        while hex < 4 && j < bytes.len() && bytes[j].is_ascii_hexdigit() {
                            j += 1;
                            hex += 1;
                        }
                    }
                }
                spans.push(Span {
                    start,
                    end: j,
                    kind: KeptKind::Escape,
                });
                i = j;
            }
            b'%' => match format_spec_len(&text[i..]) {
                Some(len) => {
                    spans.push(Span {
                        start: i,
                        end: i + len,
                        kind: KeptKind::FormatSpecifier,
                    });
                    i += len;
                }
                None => i += 1,
            },
            b'<' => {
                if text[i..].starts_with("<![CDATA[") {
                    if let Some(offset) = text[i..].find("]]>") {
                        let end = i + offset + 3;
                        spans.push(Span {
                            start: i,
                            end,
                            kind: KeptKind::CData,
                        });
                        i = end;
                        continue;
                    }
                }
                if let Some(offset) = text[i + 1..].find('>') {
                    let inner = &text[i + 1..i + 1 + offset];
                    if !inner.contains('<') {
                        let end = i + 1 + offset + 1;
                        spans.push(Span {
                            start: i,
                            end,
                            kind: KeptKind::XmlTag,
                        });
                        i = end;
                        continue;
                    }
                }
                i += 1;
            }
            b'&' => {
                let rest = &text[i..];
                let window = &rest[..rest.len().min(16)];
                if let Some(offset) = window.find(';') {
                    let name = &rest[1..offset];
                    if !name.is_empty()
                        && name
                            .chars()
                            .all(|c| c.is_ascii_alphanumeric() || c == '#')
                    {
                        let end = i + offset + 1;
                        spans.push(Span {
                            start: i,
                            end,
                            kind: KeptKind::Entity,
                        });
                        i = end;
                        continue;
                    }
                }
                i += 1;
            }
            _ => i += 1,
        }
    }
    spans
}

/// Length in bytes of the printf specifier starting at `s`, when `s` starts
/// with a complete one.
fn format_spec_len(s: &str) -> Option<usize> {
    let b = s.as_bytes();
    if b.len() < 2 || b[0] != b'%' {
        return None;
    }
    if b[1] == b'%' {
        return Some(2);
    }
    let mut i = 1;
    // Argument index: digits followed by `$`.
    let index_start = i;
    while i < b.len() && b[i].is_ascii_digit() {
        i += 1;
    }
    if i > index_start && i < b.len() && b[i] == b'$' {
        i += 1;
    } else {
        i = index_start;
    }
    // Flags.
    while i < b.len() && matches!(b[i], b'-' | b'#' | b'+' | b' ' | b'0' | b',' | b'(') {
        i += 1;
    }
    // Width.
    while i < b.len() && b[i].is_ascii_digit() {
        i += 1;
    }
    // Precision.
    if i < b.len() && b[i] == b'.' {
        i += 1;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
    }
    // Date/time prefix needs a conversion letter after t/T.
    if i < b.len() && (b[i] == b't' || b[i] == b'T') {
        i += 1;
        return if i < b.len() && b[i].is_ascii_alphabetic() {
            Some(i + 1)
        } else {
            None
        };
    }
    if i < b.len() && b"sdifxXoegcba".contains(&b[i]) {
        Some(i + 1)
    } else {
        None
    }
}

/// Wrap `text` for right-to-left rendering according to `wrap`.
pub fn wrap_bidi(text: &str, wrap: BidiWrap) -> String {
    match wrap {
        BidiWrap::None => text.to_string(),
        BidiWrap::Embedding => format!("\u{202B}{text}\u{202C}"),
        BidiWrap::Isolate => format!("\u{2067}{text}\u{2069}"),
        BidiWrap::Brackets => format!("⟦{text}⟧"),
    }
}

/// Pseudo-localize one resource value: accent free text, keep specifiers,
/// escapes, markup and entities, grow the length and apply bidi wrapping.
pub fn pseudo_text(text: &str, config: &PseudoConfig) -> String {
    if text.is_empty() {
        return String::new();
    }
    let spans = kept_spans(text);
    let mut out = String::with_capacity(text.len() + 8);
    let mut visible = 0usize;
    let mut last_alpha_end = None;
    let mut previous = 0usize;
    for span in &spans {
        let segment = &text[previous..span.start];
        visible += segment.chars().count();
        out.push_str(&accent_segment(segment));
        if segment.chars().any(char::is_alphabetic) {
            last_alpha_end = Some(out.len());
        }
        out.push_str(&text[span.start..span.end]);
        previous = span.end;
    }
    let tail = &text[previous..];
    visible += tail.chars().count();
    out.push_str(&accent_segment(tail));
    if tail.chars().any(char::is_alphabetic) {
        last_alpha_end = Some(out.len());
    }

    let extra = visible
        .saturating_mul(config.expansion_percent as usize)
        .saturating_add(99)
        / 100;
    if extra > 0 {
        if let Some(at) = last_alpha_end {
            out.insert_str(at, &padding(extra));
        }
    }
    wrap_bidi(&out, config.wrap)
}

fn accent_segment(segment: &str) -> String {
    segment.chars().map(accent_char).collect()
}

/// Exactly `extra` filler characters: an ellipsis followed by accented
/// letters, standing in for the growth of a real translation.
fn padding(extra: usize) -> String {
    const FILLER: [char; 6] = ['å', 'ç', 'é', 'ñ', 'ö', 'ü'];
    let mut out = String::new();
    let mut count = 0;
    if extra > 0 {
        out.push('…');
        count = 1;
    }
    let mut index = 0;
    while count < extra {
        out.push(FILLER[index % FILLER.len()]);
        index += 1;
        count += 1;
    }
    out
}

/// One `<item quantity="...">` of a `<plurals>` resource.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluralItem {
    /// Android quantity keyword (`one`, `other`, ...).
    pub quantity: String,
    /// Raw value of the item.
    pub value: String,
}

/// The value of one resource entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ResourceValue {
    /// `<string name="...">value</string>`.
    String(String),
    /// `<string-array name="..."><item>...</item>...</string-array>`.
    StringArray(Vec<String>),
    /// `<plurals name="..."><item quantity="...">...</item>...</plurals>`.
    Plurals(Vec<PluralItem>),
}

/// One translatable resource.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResourceEntry {
    /// Resource name.
    pub name: String,
    /// `translatable` attribute; `true` when it is absent.
    pub translatable: bool,
    /// Parsed value.
    pub value: ResourceValue,
}

/// A parsed `strings.xml`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ResourceFile {
    /// Entries in document order.
    pub entries: Vec<ResourceEntry>,
}

/// A parse error with the byte offset where the parser stopped.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct XmlError {
    /// Byte offset into the input (always a char boundary).
    pub offset: usize,
    /// Human-readable reason.
    pub message: String,
}

impl fmt::Display for XmlError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} at byte {}", self.message, self.offset)
    }
}

impl std::error::Error for XmlError {}

/// Escape a value for use inside a double-quoted XML attribute.
pub fn escape_attr(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for c in value.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            other => out.push(other),
        }
    }
    out
}

/// Parse the supported subset of a `strings.xml`.
///
/// See the module documentation for the accepted elements. Unknown elements
/// are skipped, comments and the XML declaration are ignored. Surrounding
/// ASCII whitespace of every value is trimmed.
pub fn parse_strings_xml(xml: &str) -> Result<ResourceFile, XmlError> {
    let mut parser = Parser { xml, pos: 0 };
    parser.parse_document()
}

/// Render `file` as a pseudo-localized resource file.
///
/// The output is a complete XML document for the locale of `config`; entries
/// with `translatable="false"` are omitted. Markup kept inside a value is
/// written back verbatim, so a well-formed input yields well-formed output.
pub fn write_pseudo_resources(file: &ResourceFile, config: &PseudoConfig) -> String {
    let mut out = String::new();
    out.push_str("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n");
    out.push_str("<resources>\n");
    for entry in &file.entries {
        if !entry.translatable {
            continue;
        }
        match &entry.value {
            ResourceValue::String(value) => {
                out.push_str(&format!(
                    "    <string name=\"{}\">{}</string>\n",
                    escape_attr(&entry.name),
                    pseudo_text(value, config)
                ));
            }
            ResourceValue::StringArray(items) => {
                out.push_str(&format!(
                    "    <string-array name=\"{}\">\n",
                    escape_attr(&entry.name)
                ));
                for item in items {
                    out.push_str(&format!(
                        "        <item>{}</item>\n",
                        pseudo_text(item, config)
                    ));
                }
                out.push_str("    </string-array>\n");
            }
            ResourceValue::Plurals(items) => {
                out.push_str(&format!(
                    "    <plurals name=\"{}\">\n",
                    escape_attr(&entry.name)
                ));
                for item in items {
                    out.push_str(&format!(
                        "        <item quantity=\"{}\">{}</item>\n",
                        escape_attr(&item.quantity),
                        pseudo_text(&item.value, config)
                    ));
                }
                out.push_str("    </plurals>\n");
            }
        }
    }
    out.push_str("</resources>\n");
    out
}

/// Parse `xml` and return its pseudo-localized resource file.
pub fn pseudo_resources(xml: &str, config: &PseudoConfig) -> Result<String, XmlError> {
    let file = parse_strings_xml(xml)?;
    Ok(write_pseudo_resources(&file, config))
}

struct Parser<'a> {
    xml: &'a str,
    pos: usize,
}

impl<'a> Parser<'a> {
    fn rest(&self) -> &'a str {
        &self.xml[self.pos..]
    }

    fn starts(&self, prefix: &str) -> bool {
        self.rest().starts_with(prefix)
    }

    fn err<T>(&self, message: &str) -> Result<T, XmlError> {
        Err(XmlError {
            offset: self.pos,
            message: message.to_string(),
        })
    }

    fn skip_ws(&mut self) {
        while let Some(c) = self.rest().chars().next() {
            if c.is_whitespace() {
                self.pos += c.len_utf8();
            } else {
                break;
            }
        }
    }

    /// Skip whitespace, the XML declaration, comments and doctype entries.
    fn skip_misc(&mut self) -> Result<(), XmlError> {
        loop {
            self.skip_ws();
            if self.starts("<?") {
                match self.rest().find("?>") {
                    Some(offset) => self.pos += offset + 2,
                    None => return self.err("unterminated processing instruction"),
                }
            } else if self.starts("<!--") {
                match self.rest().find("-->") {
                    Some(offset) => self.pos += offset + 3,
                    None => return self.err("unterminated comment"),
                }
            } else if self.starts("<!DOCTYPE") {
                match self.rest().find('>') {
                    Some(offset) => self.pos += offset + 1,
                    None => return self.err("unterminated doctype"),
                }
            } else {
                return Ok(());
            }
        }
    }

    fn parse_document(&mut self) -> Result<ResourceFile, XmlError> {
        if self.xml.starts_with('\u{feff}') {
            self.pos = '\u{feff}'.len_utf8();
        }
        self.skip_misc()?;
        if !self.starts("<") {
            return self.err("expected <resources>");
        }
        let (tag, _attrs, self_closing) = self.parse_tag()?;
        if tag != "resources" {
            return self.err("expected <resources>");
        }
        if self_closing {
            return Ok(ResourceFile::default());
        }
        let mut file = ResourceFile::default();
        loop {
            self.skip_misc()?;
            if self.rest().is_empty() {
                return self.err("missing </resources>");
            }
            if self.at_close("resources") {
                self.consume_close("resources")?;
                break;
            }
            if !self.starts("<") {
                return self.err("unexpected text inside <resources>");
            }
            if self.starts("<string-array") {
                file.entries.push(self.parse_string_array()?);
            } else if self.starts("<plurals") {
                file.entries.push(self.parse_plurals()?);
            } else if self.starts("<string") {
                file.entries.push(self.parse_string()?);
            } else {
                self.skip_element()?;
            }
        }
        Ok(file)
    }

    fn parse_string(&mut self) -> Result<ResourceEntry, XmlError> {
        let (tag, attrs, self_closing) = self.parse_tag()?;
        if tag != "string" {
            return self.err("expected <string>");
        }
        let name = self.require_name(&attrs)?;
        let translatable = translatable(&attrs);
        let value = if self_closing {
            String::new()
        } else {
            self.read_element_content("string")?
        };
        Ok(ResourceEntry {
            name,
            translatable,
            value: ResourceValue::String(value),
        })
    }

    fn parse_string_array(&mut self) -> Result<ResourceEntry, XmlError> {
        let (tag, attrs, self_closing) = self.parse_tag()?;
        if tag != "string-array" {
            return self.err("expected <string-array>");
        }
        let name = self.require_name(&attrs)?;
        let translatable = translatable(&attrs);
        let mut items = Vec::new();
        if !self_closing {
            loop {
                self.skip_misc()?;
                if self.rest().is_empty() {
                    return self.err("unterminated <string-array>");
                }
                if self.at_close("string-array") {
                    self.consume_close("string-array")?;
                    break;
                }
                if self.starts("<item") {
                    let (tag, _attrs, self_closing) = self.parse_tag()?;
                    if tag != "item" {
                        return self.err("expected <item>");
                    }
                    if self_closing {
                        items.push(String::new());
                    } else {
                        items.push(self.read_element_content("item")?);
                    }
                } else if self.starts("<") {
                    self.skip_element()?;
                } else {
                    return self.err("unexpected text inside <string-array>");
                }
            }
        }
        Ok(ResourceEntry {
            name,
            translatable,
            value: ResourceValue::StringArray(items),
        })
    }

    fn parse_plurals(&mut self) -> Result<ResourceEntry, XmlError> {
        let (tag, attrs, self_closing) = self.parse_tag()?;
        if tag != "plurals" {
            return self.err("expected <plurals>");
        }
        let name = self.require_name(&attrs)?;
        let translatable = translatable(&attrs);
        let mut items = Vec::new();
        if !self_closing {
            loop {
                self.skip_misc()?;
                if self.rest().is_empty() {
                    return self.err("unterminated <plurals>");
                }
                if self.at_close("plurals") {
                    self.consume_close("plurals")?;
                    break;
                }
                if self.starts("<item") {
                    let (tag, attrs, self_closing) = self.parse_tag()?;
                    if tag != "item" {
                        return self.err("expected <item>");
                    }
                    let quantity = attr_value(&attrs, "quantity")
                        .unwrap_or_else(|| "other".to_string());
                    let value = if self_closing {
                        String::new()
                    } else {
                        self.read_element_content("item")?
                    };
                    items.push(PluralItem { quantity, value });
                } else if self.starts("<") {
                    self.skip_element()?;
                } else {
                    return self.err("unexpected text inside <plurals>");
                }
            }
        }
        Ok(ResourceEntry {
            name,
            translatable,
            value: ResourceValue::Plurals(items),
        })
    }

    fn require_name(&self, attrs: &[(String, String)]) -> Result<String, XmlError> {
        match attr_value(attrs, "name") {
            Some(name) if !name.is_empty() => Ok(name),
            _ => self.err("resource without a name attribute"),
        }
    }

    /// Read `<name ...>` including its attributes.
    fn parse_tag(&mut self) -> Result<(String, Vec<(String, String)>, bool), XmlError> {
        if !self.starts("<") {
            return self.err("expected a tag");
        }
        self.pos += 1;
        let name = self.read_name()?;
        let mut attrs = Vec::new();
        loop {
            self.skip_ws();
            if self.starts("/>") {
                self.pos += 2;
                return Ok((name, attrs, true));
            }
            if self.starts(">") {
                self.pos += 1;
                return Ok((name, attrs, false));
            }
            if self.rest().is_empty() {
                return self.err("unterminated tag");
            }
            let attr = self.read_name()?;
            self.skip_ws();
            if !self.starts("=") {
                return self.err("expected '=' after attribute name");
            }
            self.pos += 1;
            self.skip_ws();
            let quote = match self.rest().chars().next() {
                Some(c @ ('"' | '\'')) => c,
                _ => return self.err("expected a quoted attribute value"),
            };
            self.pos += 1;
            let start = self.pos;
            match self.rest().find(quote) {
                Some(offset) => {
                    let raw = &self.xml[start..start + offset];
                    attrs.push((attr, decode_entities(raw)));
                    self.pos = start + offset + 1;
                }
                None => return self.err("unterminated attribute value"),
            }
        }
    }

    fn read_name(&mut self) -> Result<String, XmlError> {
        let start = self.pos;
        while let Some(c) = self.rest().chars().next() {
            if c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | ':' | '.') {
                self.pos += c.len_utf8();
            } else {
                break;
            }
        }
        if self.pos == start {
            return self.err("expected a name");
        }
        Ok(self.xml[start..self.pos].to_string())
    }

    /// True when the cursor sits on `</name>` (allowing whitespace before `>`).
    fn at_close(&self, name: &str) -> bool {
        let prefix = format!("</{name}");
        match self.rest().strip_prefix(&prefix) {
            Some(after) => match after.chars().next() {
                Some('>') => true,
                Some(c) => c.is_whitespace(),
                None => false,
            },
            None => false,
        }
    }

    /// Consume `</name ...>`; the caller has checked [`Parser::at_close`].
    fn consume_close(&mut self, name: &str) -> Result<(), XmlError> {
        self.pos += 2 + name.len();
        self.skip_ws();
        if !self.starts(">") {
            return self.err("malformed close tag");
        }
        self.pos += 1;
        Ok(())
    }

    /// Read element content up to `</name>`, keeping nested markup verbatim
    /// and dropping comments. Returns the trimmed content.
    fn read_element_content(&mut self, name: &str) -> Result<String, XmlError> {
        let mut out = String::new();
        loop {
            if self.rest().is_empty() {
                return self.err("unterminated element content");
            }
            if self.at_close(name) {
                self.consume_close(name)?;
                return Ok(trim_ascii(&out).to_string());
            }
            if self.starts("<!--") {
                match self.rest().find("-->") {
                    Some(offset) => self.pos += offset + 3,
                    None => return self.err("unterminated comment"),
                }
                continue;
            }
            if self.starts("<![CDATA[") {
                match self.rest().find("]]>") {
                    Some(offset) => {
                        out.push_str(&self.rest()[..offset + 3]);
                        self.pos += offset + 3;
                        continue;
                    }
                    None => return self.err("unterminated CDATA"),
                }
            }
            let c = self.rest().chars().next().unwrap();
            out.push(c);
            self.pos += c.len_utf8();
        }
    }

    /// Skip an unknown element, including its children.
    fn skip_element(&mut self) -> Result<(), XmlError> {
        let (name, _attrs, self_closing) = self.parse_tag()?;
        if self_closing {
            return Ok(());
        }
        loop {
            if self.rest().is_empty() {
                return self.err("unterminated element");
            }
            if self.at_close(&name) {
                return self.consume_close(&name);
            }
            let c = self.rest().chars().next().unwrap();
            self.pos += c.len_utf8();
        }
    }
}

fn attr_value(attrs: &[(String, String)], key: &str) -> Option<String> {
    attrs
        .iter()
        .find(|(name, _)| name == key)
        .map(|(_, value)| value.clone())
}

fn translatable(attrs: &[(String, String)]) -> bool {
    attr_value(attrs, "translatable").map_or(true, |value| value != "false")
}

fn trim_ascii(text: &str) -> &str {
    text.trim_matches(|c: char| c.is_ascii_whitespace())
}

/// Decode the predefined XML entities and numeric character references.
/// Anything that is not a recognised entity is kept literally.
fn decode_entities(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp..];
        let mut consumed = None;
        if let Some(end) = after.find(';') {
            if end <= 10 {
                let name = &after[1..end];
                let decoded = match name {
                    "amp" => Some('&'),
                    "lt" => Some('<'),
                    "gt" => Some('>'),
                    "quot" => Some('"'),
                    "apos" => Some('\''),
                    _ if name.starts_with("#x") || name.starts_with("#X") => {
                        u32::from_str_radix(&name[2..], 16).ok().and_then(char::from_u32)
                    }
                    _ if name.starts_with('#') => {
                        name[1..].parse::<u32>().ok().and_then(char::from_u32)
                    }
                    _ => None,
                };
                if let Some(c) = decoded {
                    out.push(c);
                    consumed = Some(end + 1);
                }
            }
        }
        match consumed {
            Some(skip) => rest = &after[skip..],
            None => {
                out.push('&');
                rest = &after[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain() -> PseudoConfig {
        PseudoConfig::accented().with_expansion(0)
    }

    fn sample_xml() -> &'static str {
        r#"<?xml version="1.0" encoding="utf-8"?>
<resources>
    <!-- greeting -->
    <string name="hello">Hello</string>
    <string name="welcome" translatable="false">Rust Studio</string>
    <string name="fmt">Sent %1$d files to %2$s</string>
    <dimen name="pad">4dp</dimen>
    <string-array name="planets">
        <item>Mercury</item>
        <item>Venus</item>
    </string-array>
    <plurals name="songs">
        <item quantity="one">%d song</item>
        <item quantity="other">%d songs</item>
    </plurals>
</resources>"#
    }

    #[test]
    fn accent_char_maps_letters_and_keeps_the_rest() {
        assert_eq!(accent_char('a'), 'å');
        assert_eq!(accent_char('z'), 'ž');
        assert_eq!(accent_char('A'), 'Å');
        assert_eq!(accent_char('1'), '1');
        assert_eq!(accent_char(' '), ' ');
        assert_eq!(accent_char('é'), 'é');
        assert_eq!(accent_char('中'), '中');
        assert_eq!(accent_char('🙂'), '🙂');
    }

    #[test]
    fn pseudo_text_accents_letters_only() {
        assert_eq!(pseudo_text("Hello, World!", &plain()), "Ĥéļļö, Ŵöŕļð!");
    }

    #[test]
    fn pseudo_text_preserves_format_specifiers() {
        let input = "Sent %1$d files to %2$s (100%%)";
        let out = pseudo_text(input, &plain());
        assert!(out.contains("%1$d"), "{out}");
        assert!(out.contains("%2$s"), "{out}");
        assert!(out.contains("%%"), "{out}");
        assert!(out.starts_with("Šéñţ"), "{out}");
    }

    #[test]
    fn pseudo_text_preserves_escapes() {
        let input = "a\\nb\\tc\\'d\\\\e\\u00e9";
        let out = pseudo_text(input, &plain());
        for kept in ["\\n", "\\t", "\\'", "\\\\", "\\u00e9"] {
            assert!(out.contains(kept), "missing {kept:?} in {out:?}");
        }
        assert!(out.starts_with('å'), "{out}");
    }

    #[test]
    fn pseudo_text_preserves_markup_and_entities() {
        let out = pseudo_text("<b>Hi</b> &amp; bye", &plain());
        assert!(out.contains("<b>Ĥî</b>"), "{out}");
        assert!(out.contains("&amp;"), "{out}");
        assert!(out.contains("ƀýé"), "{out}");
    }

    #[test]
    fn pseudo_text_handles_non_ascii_without_panicking() {
        assert_eq!(pseudo_text("日本語", &plain()), "日本語");
        for input in ["🙂ok", "é", "", "a\u{1F600}b"] {
            let _ = pseudo_text(input, &PseudoConfig::bidi());
        }
    }

    #[test]
    fn expansion_grows_the_text() {
        let out = pseudo_text("Hello", &PseudoConfig::accented().with_expansion(50));
        assert_eq!(out.chars().count(), 8, "{out}");
        let none = pseudo_text("Hello", &PseudoConfig::accented().with_expansion(0));
        assert_eq!(none.chars().count(), 5, "{none}");
    }

    #[test]
    fn expansion_is_clamped() {
        let config = PseudoConfig::accented().with_expansion(250);
        assert_eq!(config.expansion_percent, 100);
    }

    #[test]
    fn bidi_wrap_adds_one_pair_of_markers() {
        let out = pseudo_text("Hi", &PseudoConfig::bidi().with_expansion(0));
        assert!(out.starts_with('\u{202b}'), "{out:?}");
        assert!(out.ends_with('\u{202c}'), "{out:?}");
        assert_eq!(out.matches('\u{202b}').count(), 1);
        assert_eq!(out.matches('\u{202c}').count(), 1);
    }

    #[test]
    fn bidi_wrap_variants() {
        assert_eq!(wrap_bidi("x", BidiWrap::None), "x");
        assert_eq!(wrap_bidi("x", BidiWrap::Embedding), "\u{202b}x\u{202c}");
        assert_eq!(wrap_bidi("x", BidiWrap::Isolate), "\u{2067}x\u{2069}");
        assert_eq!(wrap_bidi("x", BidiWrap::Brackets), "⟦x⟧");
    }

    #[test]
    fn empty_text_stays_empty() {
        assert_eq!(pseudo_text("", &PseudoConfig::accented()), "");
        assert_eq!(pseudo_text("", &PseudoConfig::bidi()), "");
    }

    #[test]
    fn kept_spans_classifies_each_marker() {
        let text = "%1$s \\n <b> &amp;";
        let spans = kept_spans(text);
        let kinds: Vec<KeptKind> = spans.iter().map(|span| span.kind).collect();
        assert_eq!(
            kinds,
            vec![
                KeptKind::FormatSpecifier,
                KeptKind::Escape,
                KeptKind::XmlTag,
                KeptKind::Entity
            ]
        );
        assert_eq!(&text[spans[0].start..spans[0].end], "%1$s");
        assert_eq!(&text[spans[1].start..spans[1].end], "\\n");
        assert_eq!(&text[spans[2].start..spans[2].end], "<b>");
        assert_eq!(&text[spans[3].start..spans[3].end], "&amp;");
    }

    #[test]
    fn kept_spans_are_ordered_and_bounded() {
        for text in ["%", "\\", "<", "&", "<b", "&#", "\\u12", "%1$", "a&b<c\\d%e"] {
            let spans = kept_spans(text);
            let mut last = 0;
            for span in spans {
                assert!(span.start < span.end, "{text:?}");
                assert!(span.end <= text.len(), "{text:?}");
                assert!(text.is_char_boundary(span.start), "{text:?}");
                assert!(text.is_char_boundary(span.end), "{text:?}");
                assert!(span.start >= last, "{text:?}");
                last = span.end;
            }
        }
    }

    #[test]
    fn parse_reads_all_supported_kinds() {
        let file = parse_strings_xml(sample_xml()).expect("sample parses");
        assert_eq!(file.entries.len(), 5);
        let hello = file
            .entries
            .iter()
            .find(|entry| entry.name == "hello")
            .unwrap();
        assert_eq!(hello.value, ResourceValue::String("Hello".to_string()));
        assert!(hello.translatable);
        let welcome = file
            .entries
            .iter()
            .find(|entry| entry.name == "welcome")
            .unwrap();
        assert!(!welcome.translatable);
        let planets = file
            .entries
            .iter()
            .find(|entry| entry.name == "planets")
            .unwrap();
        assert_eq!(
            planets.value,
            ResourceValue::StringArray(vec!["Mercury".to_string(), "Venus".to_string()])
        );
        let songs = file
            .entries
            .iter()
            .find(|entry| entry.name == "songs")
            .unwrap();
        match &songs.value {
            ResourceValue::Plurals(items) => {
                assert_eq!(items.len(), 2);
                assert_eq!(items[0].quantity, "one");
                assert_eq!(items[1].quantity, "other");
                assert_eq!(items[1].value, "%d songs");
            }
            other => panic!("expected plurals, got {other:?}"),
        }
    }

    #[test]
    fn parse_self_closing_string() {
        let file = parse_strings_xml(r#"<resources><string name="empty"/></resources>"#).unwrap();
        assert_eq!(
            file.entries[0].value,
            ResourceValue::String(String::new())
        );
    }

    #[test]
    fn parse_decodes_entities_in_attributes() {
        let file =
            parse_strings_xml(r#"<resources><string name="a&amp;b">x</string></resources>"#).unwrap();
        assert_eq!(file.entries[0].name, "a&b");
    }

    #[test]
    fn parse_rejects_unclosed_element() {
        let xml = r#"<resources><string name="a">x</resources>"#;
        let error = parse_strings_xml(xml).unwrap_err();
        assert!(error.offset <= xml.len());
        assert!(!error.message.is_empty());
    }

    #[test]
    fn parse_rejects_unterminated_attribute() {
        let xml = r#"<resources><string name="a>x</string></resources>"#;
        let error = parse_strings_xml(xml).unwrap_err();
        assert!(error.offset <= xml.len());
    }

    #[test]
    fn parse_rejects_missing_root() {
        assert!(parse_strings_xml(r#"<string name="a">x</string>"#).is_err());
        assert!(parse_strings_xml("").is_err());
    }

    #[test]
    fn parse_never_panics_on_any_prefix() {
        let sample = sample_xml();
        for end in 0..=sample.len() {
            if !sample.is_char_boundary(end) {
                continue;
            }
            let prefix = &sample[..end];
            let _ = parse_strings_xml(prefix);
            let _ = pseudo_text(prefix, &PseudoConfig::bidi());
            let _ = pseudo_resources(prefix, &PseudoConfig::accented());
        }
    }

    #[test]
    fn parse_never_panics_on_garbage() {
        for garbage in [
            "<",
            "<resources",
            "<resources>",
            "<resources><string",
            "<resources><string name=",
            "<resources><string name=\"",
            "<resources><string name=\"x\">",
            "<resources><string name=\"x\"><![CDATA[",
            "<resources><!--",
            "<resources>&#xZZ;</resources>",
            "<resources><string name=\"x\">\\u12</string></resources>",
        ] {
            let _ = parse_strings_xml(garbage);
        }
    }

    #[test]
    fn write_pseudo_resources_emits_a_complete_file() {
        let file = parse_strings_xml(sample_xml()).unwrap();
        let out = write_pseudo_resources(&file, &PseudoConfig::accented());
        assert!(out.starts_with("<?xml version=\"1.0\" encoding=\"utf-8\"?>"), "{out}");
        assert!(out.contains("<string name=\"hello\">Ĥéļļö"), "{out}");
        assert!(out.contains("<string-array name=\"planets\">"), "{out}");
        assert!(out.contains("<plurals name=\"songs\">"), "{out}");
        assert!(!out.contains("welcome"), "non-translatable strings must be omitted: {out}");
        let reparsed = parse_strings_xml(&out).expect("generated file parses");
        assert_eq!(reparsed.entries.len(), 4);
    }

    #[test]
    fn pseudo_resources_round_trips_placeholders() {
        let out = pseudo_resources(sample_xml(), &PseudoConfig::accented()).unwrap();
        let file = parse_strings_xml(&out).unwrap();
        let fmt = file
            .entries
            .iter()
            .find(|entry| entry.name == "fmt")
            .unwrap();
        match &fmt.value {
            ResourceValue::String(value) => {
                assert!(value.contains("%1$d"), "{value}");
                assert!(value.contains("%2$s"), "{value}");
            }
            other => panic!("expected string, got {other:?}"),
        }
        let songs = file
            .entries
            .iter()
            .find(|entry| entry.name == "songs")
            .unwrap();
        match &songs.value {
            ResourceValue::Plurals(items) => {
                assert!(items.iter().all(|item| item.value.contains("%d")));
            }
            other => panic!("expected plurals, got {other:?}"),
        }
    }

    #[test]
    fn pseudo_resources_reports_parse_errors() {
        assert!(pseudo_resources("<resources>", &PseudoConfig::accented()).is_err());
        let error = pseudo_resources("<resources>", &PseudoConfig::accented()).unwrap_err();
        assert_eq!(error.to_string().contains("byte"), true);
    }

    #[test]
    fn qualifiers_match_android_convention() {
        assert_eq!(PseudoKind::Accented.qualifier(), "en-rXA");
        assert_eq!(PseudoKind::Bidi.qualifier(), "ar-rXB");
        assert_eq!(PseudoConfig::bidi().qualifier(), "ar-rXB");
        assert_eq!(PseudoConfig::default().qualifier(), "en-rXA");
    }
}
