//! Resource and theme attribute resolution for Android layout inflation.
//!
//! A layout is not paint-ready when it is parsed: every attribute is first
//! text. `android:padding="@dimen/gutter"` is a number only after
//! `@dimen/gutter` is looked up, `?attr/colorPrimary` is a colour only after
//! the theme resolves it, and `@color/brand` may itself point at another
//! resource. This module is that headless stage of Android layout rendering
//! (catalog RS-121): it understands the Android value grammar, keeps a flat
//! resource table and a theme attribute map, resolves references with cycle
//! and depth guards, and walks a layout XML tree resolving every attribute.
//!
//! Measurement and wireframes are other modules' job; this one answers
//! *what value does this attribute have* and *which references are broken*.
//!
//! # 1. Value grammar
//!
//! [`parse_value`] recognises the forms Android accepts in attributes:
//!
//! ```text
//! #RGB  #ARGB  #RRGGBB  #AARRGGBB      colour, kept as 0xAARRGGBB
//! 16dp  1.5dip  -8px  12sp  2pt  1in   dimension with a unit
//! true  false                          boolean
//! 42  -7                               integer
//! 1.5                                  float
//! @[+][package:]type/name               resource reference (`@+id/x` creates)
//! ?[package:]attr/name                 theme attribute (`?attr/x`, `?x`)
//! @null  @empty                        the two special references
//! anything else                        plain text (enums, flags, labels)
//! ```
//!
//! Units are `dp`, `dip`, `px`, `sp`, `pt`, `in` and `mm`; a bare number is
//! not a dimension because the attribute's declared format decides that.
//!
//! # 2. Resource table
//!
//! [`ResourceTable`] maps `(type, name)` to a raw value string, exactly like
//! `res/values/*.xml` does (`<dimen name="gutter">16dp</dimen>`). Values are
//! stored raw, so a resource may point at another resource:
//!
//! ```text
//! color/brand      = #FF6200EE
//! color/brand_dark = @color/brand
//! dimen/pad_large  = @dimen/pad
//! dimen/pad        = 16dp
//! ```
//!
//! [`ResourceTable::extend_values_xml`] reads the flat value elements of a
//! `<resources>` file (`dimen`, `color`, `string`, `integer`, `bool`,
//! `fraction`, `drawable`, `item type="..."`) and ignores structured ones
//! such as `<style>`.
//!
//! # 3. Theme
//!
//! [`Theme`] is a flat attribute map: attribute name (optionally package
//! qualified) to raw value. Names are normalised, so all of these are the
//! same key:
//!
//! ```text
//! colorPrimary   ?colorPrimary   ?attr/colorPrimary
//! android:textColorPrimary   ?android:textColorPrimary   ?android:attr/textColorPrimary
//! ```
//!
//! # 4. Resolution
//!
//! [`resolve`] follows one attribute value to its final value:
//!
//! - `@type/name` is looked up in the resource table and its value resolved.
//! - `?attr/name` is looked up in the theme and its value resolved.
//! - `@id/x` and `@+id/x` are terminal: an id names a view, not a value.
//! - Anything else is already final.
//!
//! A missing entry, a reference cycle or a chain longer than the limit is
//! reported as an [`Unresolved`] problem instead of looping or panicking.
//!
//! # 5. Inflation walk
//!
//! [`inflate`] parses layout XML and resolves every attribute of every view,
//! returning an [`InflatedView`] tree plus one [`InflateIssue`] per broken
//! reference (with the source line, the tag and the raw value). `xmlns:`
//! declarations are dropped unless [`InflateOptions`] keeps them; `tools:`
//! attributes are resolved like any other so a preview can show them.
//!
//! Everything is `std` only. The XML reader is tolerant (comments,
//! declarations, CDATA, single or double quotes, unquoted values, unclosed
//! tags) and nesting is capped at [`MAX_XML_DEPTH`], so malformed input never
//! panics.

use std::collections::BTreeMap;
use std::fmt;

/// Deepest XML nesting kept; deeper elements are attached to the deepest
/// kept parent instead of growing the tree.
pub const MAX_XML_DEPTH: usize = 128;

/// Default cap on how many references one attribute value may follow.
pub const DEFAULT_MAX_REFERENCE_DEPTH: usize = 32;

/// Issues kept per document; further issues are dropped.
pub const MAX_ISSUES: usize = 200;

// ---------------------------------------------------------------------------
// Value grammar
// ---------------------------------------------------------------------------

/// Unit of a dimension value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DimensionUnit {
    /// Density-independent pixels (`dp` or `dip`).
    Dp,
    /// Physical pixels (`px`).
    Px,
    /// Scale-independent pixels (`sp`), used for text.
    Sp,
    /// Points (`pt`), 1/72 inch.
    Pt,
    /// Inches (`in`).
    In,
    /// Millimetres (`mm`).
    Mm,
}

impl DimensionUnit {
    /// The canonical suffix written in XML.
    pub fn suffix(self) -> &'static str {
        match self {
            DimensionUnit::Dp => "dp",
            DimensionUnit::Px => "px",
            DimensionUnit::Sp => "sp",
            DimensionUnit::Pt => "pt",
            DimensionUnit::In => "in",
            DimensionUnit::Mm => "mm",
        }
    }

    /// Parse a unit suffix case-insensitively; `dip` is `dp`.
    pub fn from_suffix(suffix: &str) -> Option<Self> {
        match suffix.to_ascii_lowercase().as_str() {
            "dp" | "dip" => Some(DimensionUnit::Dp),
            "px" => Some(DimensionUnit::Px),
            "sp" => Some(DimensionUnit::Sp),
            "pt" => Some(DimensionUnit::Pt),
            "in" => Some(DimensionUnit::In),
            "mm" => Some(DimensionUnit::Mm),
            _ => None,
        }
    }
}

/// A dimension: numeric part plus unit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dimension {
    /// Numeric part; may be negative (negative margins are legal).
    pub value: f64,
    /// Unit of `value`.
    pub unit: DimensionUnit,
}

impl fmt::Display for Dimension {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}{}", self.value, self.unit.suffix())
    }
}

/// A resource or theme reference.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reference {
    /// Package prefix (`android` for `@android:color/white`), when written.
    pub package: Option<String>,
    /// Resource type (`string`, `dimen`, `color`, `id`, `attr`, ...).
    pub kind: String,
    /// Resource name.
    pub name: String,
    /// True for `@+id/name`, which declares the id instead of reading it.
    pub create: bool,
}

impl Reference {
    /// The reference as Android writes it, e.g. `@dimen/pad`,
    /// `@android:color/white`, `@+id/title` or `?attr/colorPrimary`.
    pub fn display(&self) -> String {
        let package = match &self.package {
            Some(package) if !package.is_empty() => format!("{}:", package),
            _ => String::new(),
        };
        match self.kind.as_str() {
            "attr" => format!("?{package}attr/{}", self.name),
            kind if self.create => format!("@+{package}{kind}/{}", self.name),
            kind => format!("@{package}{kind}/{}", self.name),
        }
    }
}

/// One attribute value after grammar parsing.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    /// `@type/name` (including `@+id/name`).
    Reference(Reference),
    /// `?attr/name` or `?package:attr/name`.
    ThemeAttribute(Reference),
    /// `#RGB`, `#ARGB`, `#RRGGBB` or `#AARRGGBB`, stored as `0xAARRGGBB`.
    Color(u32),
    /// A number with a dimension unit.
    Dimension(Dimension),
    /// `true` or `false`.
    Bool(bool),
    /// A whole number without a unit.
    Integer(i64),
    /// A finite number with a fractional part and no unit.
    Float(f64),
    /// Plain text: enums, flags, labels, `match_parent`, ...
    Text(String),
    /// `@null`.
    Null,
    /// `@empty`.
    Empty,
}

impl Value {
    /// Short name of the variant, for reports.
    pub fn kind(&self) -> &'static str {
        match self {
            Value::Reference(_) => "reference",
            Value::ThemeAttribute(_) => "theme attribute",
            Value::Color(_) => "color",
            Value::Dimension(_) => "dimension",
            Value::Bool(_) => "boolean",
            Value::Integer(_) => "integer",
            Value::Float(_) => "float",
            Value::Text(_) => "text",
            Value::Null => "null",
            Value::Empty => "empty",
        }
    }

    /// The dimension, when this is one.
    pub fn as_dimension(&self) -> Option<Dimension> {
        match self {
            Value::Dimension(dimension) => Some(*dimension),
            _ => None,
        }
    }

    /// The ARGB colour, when this is one.
    pub fn as_color(&self) -> Option<u32> {
        match self {
            Value::Color(color) => Some(*color),
            _ => None,
        }
    }

    /// The text, when this is plain text.
    pub fn as_text(&self) -> Option<&str> {
        match self {
            Value::Text(text) => Some(text),
            _ => None,
        }
    }

    /// True when the value still points at another resource or theme entry.
    pub fn is_reference(&self) -> bool {
        matches!(self, Value::Reference(_) | Value::ThemeAttribute(_))
    }
}

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Value::Reference(reference) | Value::ThemeAttribute(reference) => {
                write!(f, "{}", reference.display())
            }
            Value::Color(color) => write!(f, "#{color:08X}"),
            Value::Dimension(dimension) => write!(f, "{dimension}"),
            Value::Bool(value) => write!(f, "{value}"),
            Value::Integer(value) => write!(f, "{value}"),
            Value::Float(value) => write!(f, "{value}"),
            Value::Text(text) => write!(f, "{text}"),
            Value::Null => write!(f, "@null"),
            Value::Empty => write!(f, "@empty"),
        }
    }
}

/// Parse one attribute value with the Android grammar.
///
/// The function never fails: anything it does not recognise becomes
/// [`Value::Text`] with the surrounding whitespace trimmed, and an empty
/// string becomes empty text.
pub fn parse_value(raw: &str) -> Value {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Value::Text(String::new());
    }
    match trimmed {
        "@null" => return Value::Null,
        "@empty" => return Value::Empty,
        _ => {}
    }
    if let Some(value) = parse_reference(trimmed) {
        return value;
    }
    if let Some(color) = parse_color(trimmed) {
        return Value::Color(color);
    }
    if let Some(dimension) = parse_dimension(trimmed) {
        return Value::Dimension(dimension);
    }
    if trimmed.eq_ignore_ascii_case("true") {
        return Value::Bool(true);
    }
    if trimmed.eq_ignore_ascii_case("false") {
        return Value::Bool(false);
    }
    if let Ok(integer) = trimmed.parse::<i64>() {
        return Value::Integer(integer);
    }
    if let Ok(float) = trimmed.parse::<f64>() {
        if float.is_finite() {
            return Value::Float(float);
        }
    }
    Value::Text(trimmed.to_string())
}

/// Parse `@...` and `?...` values; `None` for everything else.
fn parse_reference(raw: &str) -> Option<Value> {
    if let Some(rest) = raw.strip_prefix('@') {
        let (create, rest) = match rest.strip_prefix('+') {
            Some(rest) => (true, rest),
            None => (false, rest),
        };
        let (package, rest) = match rest.split_once(':') {
            Some((package, rest)) if !package.is_empty() && !rest.is_empty() => {
                (Some(package.to_string()), rest)
            }
            _ => (None, rest),
        };
        let (kind, name) = rest.split_once('/')?;
        let (kind, name) = (kind.trim(), name.trim());
        if kind.is_empty() || name.is_empty() {
            return None;
        }
        return Some(Value::Reference(Reference {
            package,
            kind: kind.to_string(),
            name: name.to_string(),
            create,
        }));
    }
    if let Some(rest) = raw.strip_prefix('?') {
        let (package, rest) = match rest.split_once(':') {
            Some((package, rest)) if !package.is_empty() && !rest.is_empty() => {
                (Some(package.to_string()), rest)
            }
            _ => (None, rest),
        };
        let rest = rest.strip_prefix("attr/").unwrap_or(rest);
        let name = rest.rsplit('/').next().unwrap_or(rest).trim();
        if name.is_empty() {
            return None;
        }
        return Some(Value::ThemeAttribute(Reference {
            package,
            kind: String::from("attr"),
            name: name.to_string(),
            create: false,
        }));
    }
    None
}

/// Parse `#RGB`, `#ARGB`, `#RRGGBB` or `#AARRGGBB` into `0xAARRGGBB`.
///
/// Returns `None` for a missing `#`, non-hex digits, or any other length.
pub fn parse_color(raw: &str) -> Option<u32> {
    let hex = raw.trim().strip_prefix('#')?;
    if !hex.chars().all(|character| character.is_ascii_hexdigit()) {
        return None;
    }
    let digits: Vec<u32> = hex
        .chars()
        .map(|character| character.to_digit(16).unwrap_or(0))
        .collect();
    let (alpha, red, green, blue) = match digits.as_slice() {
        [red, green, blue] => (0xFF, red * 17, green * 17, blue * 17),
        [alpha, red, green, blue] => (alpha * 17, red * 17, green * 17, blue * 17),
        [r0, r1, g0, g1, b0, b1] => (0xFF, r0 * 16 + r1, g0 * 16 + g1, b0 * 16 + b1),
        [a0, a1, r0, r1, g0, g1, b0, b1] => (
            a0 * 16 + a1,
            r0 * 16 + r1,
            g0 * 16 + g1,
            b0 * 16 + b1,
        ),
        _ => return None,
    };
    Some((alpha << 24) | (red << 16) | (green << 8) | blue)
}

/// Parse a dimension such as `16dp`, `-8dp`, `1.5dip`, `12sp` or `2pt`.
///
/// The unit is required: a bare number is not a dimension (see
/// [`parse_value`], which classifies it as an integer or float).
pub fn parse_dimension(raw: &str) -> Option<Dimension> {
    let trimmed = raw.trim();
    let split = trimmed
        .find(|character: char| {
            !(character.is_ascii_digit() || character == '.' || character == '-' || character == '+')
        })
        .unwrap_or(trimmed.len());
    let (number, suffix) = trimmed.split_at(split);
    if number.is_empty() || suffix.is_empty() {
        return None;
    }
    let value: f64 = number.parse().ok()?;
    if !value.is_finite() {
        return None;
    }
    let unit = DimensionUnit::from_suffix(suffix)?;
    Some(Dimension { value, unit })
}

// ---------------------------------------------------------------------------
// Tolerant XML reader
// ---------------------------------------------------------------------------

/// One XML attribute with its decoded value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct XmlAttribute {
    /// Attribute name exactly as written, e.g. `android:layout_width`.
    pub name: String,
    /// Decoded value (entities and character references resolved).
    pub value: String,
}

/// One XML element.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct XmlElement {
    /// Element name, e.g. `TextView` or `resources`.
    pub tag: String,
    /// Attributes in source order.
    pub attributes: Vec<XmlAttribute>,
    /// Child elements in source order.
    pub children: Vec<XmlElement>,
    /// Concatenated text content of this element (direct text and CDATA).
    pub text: String,
    /// 1-based source line of the opening tag.
    pub line: usize,
}

impl XmlElement {
    /// An empty element with no attributes or children.
    pub fn new(tag: impl Into<String>) -> Self {
        XmlElement {
            tag: tag.into(),
            attributes: Vec::new(),
            children: Vec::new(),
            text: String::new(),
            line: 0,
        }
    }

    /// Look up an attribute by exact name.
    pub fn attribute(&self, name: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|attribute| attribute.name == name)
            .map(|attribute| attribute.value.as_str())
    }

    /// The raw `android:id` value (`@+id/title`), if declared.
    pub fn id(&self) -> Option<&str> {
        self.attribute("android:id")
    }

    /// The id without its `@+id/`, `@id/` or package prefix (`title`).
    pub fn id_name(&self) -> Option<&str> {
        let raw = self.id()?.trim();
        let name = raw.rsplit('/').next().unwrap_or(raw);
        if name.is_empty() {
            None
        } else {
            Some(name)
        }
    }

    /// Visit this element and every descendant, parents before children.
    pub fn walk<F: FnMut(&XmlElement)>(&self, visit: &mut F) {
        visit(self);
        for child in &self.children {
            child.walk(visit);
        }
    }
}

/// One recoverable XML problem.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct XmlIssue {
    /// 1-based source line where the problem was detected.
    pub line: usize,
    /// What went wrong.
    pub message: String,
}

/// Result of [`parse_xml`]: the first root element (if any) plus issues.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct XmlDocument {
    /// First top-level element; extra roots are reported as issues.
    pub root: Option<XmlElement>,
    /// Recoverable problems in source order.
    pub issues: Vec<XmlIssue>,
}

/// Parse XML tolerantly.
///
/// Handles comments, CDATA, declarations, processing instructions, single or
/// double quoted and unquoted attribute values, self-closing tags, stray
/// closing tags and unclosed tags. Text content is collected into
/// [`XmlElement::text`]. Malformed markup is recovered or skipped and
/// described in [`XmlDocument::issues`]; nothing panics.
pub fn parse_xml(xml: &str) -> XmlDocument {
    XmlParser::new(xml).run()
}

struct XmlParser<'a> {
    src: &'a str,
    bytes: &'a [u8],
    pos: usize,
    line: usize,
    stack: Vec<XmlElement>,
    root: Option<XmlElement>,
    issues: Vec<XmlIssue>,
}

impl<'a> XmlParser<'a> {
    fn new(src: &'a str) -> Self {
        XmlParser {
            src,
            bytes: src.as_bytes(),
            pos: 0,
            line: 1,
            stack: Vec::new(),
            root: None,
            issues: Vec::new(),
        }
    }

    fn issue(&mut self, message: impl Into<String>) {
        if self.issues.len() < MAX_ISSUES {
            self.issues.push(XmlIssue {
                line: self.line,
                message: message.into(),
            });
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn starts_with(&self, needle: &str) -> bool {
        self.bytes[self.pos..].starts_with(needle.as_bytes())
    }

    fn bump(&mut self) -> Option<u8> {
        let byte = *self.bytes.get(self.pos)?;
        self.pos += 1;
        if byte == b'\n' {
            self.line += 1;
        }
        Some(byte)
    }

    fn advance(&mut self, count: usize) {
        let end = self.pos.saturating_add(count).min(self.bytes.len());
        for &byte in &self.bytes[self.pos..end] {
            if byte == b'\n' {
                self.line += 1;
            }
        }
        self.pos = end;
    }

    /// Advance past the next occurrence of `needle`; false when absent (the
    /// position still moves to the end of input).
    fn skip_until(&mut self, needle: &str) -> bool {
        match self.src.get(self.pos..).and_then(|rest| rest.find(needle)) {
            Some(offset) => {
                self.advance(offset + needle.len());
                true
            }
            None => {
                self.advance(self.bytes.len() - self.pos);
                false
            }
        }
    }

    fn slice(&self, start: usize, end: usize) -> &'a str {
        if start <= end && end <= self.src.len() {
            self.src.get(start..end).unwrap_or("")
        } else {
            ""
        }
    }

    fn push_text(&mut self, text: &str) {
        if let Some(parent) = self.stack.last_mut() {
            parent.text.push_str(text);
        }
    }

    fn run(mut self) -> XmlDocument {
        while self.pos < self.bytes.len() {
            match self.src.get(self.pos..).and_then(|rest| rest.find('<')) {
                Some(offset) => {
                    if offset > 0 {
                        let start = self.pos;
                        self.advance(offset);
                        let text = decode_entities(self.slice(start, self.pos));
                        self.push_text(&text);
                    }
                }
                None => {
                    let start = self.pos;
                    self.advance(self.bytes.len() - self.pos);
                    let text = decode_entities(self.slice(start, self.pos));
                    self.push_text(&text);
                    break;
                }
            }
            if self.pos >= self.bytes.len() {
                break;
            }
            if self.starts_with("<!--") {
                self.advance(4);
                if !self.skip_until("-->") {
                    self.issue("unterminated comment");
                }
            } else if self.starts_with("<![CDATA[") {
                self.advance(9);
                let start = self.pos;
                if self.skip_until("]]>") {
                    let end = self.pos - 3;
                    let text = self.slice(start, end).to_string();
                    self.push_text(&text);
                } else {
                    self.issue("unterminated CDATA section");
                }
            } else if self.starts_with("<!") {
                self.advance(2);
                if !self.skip_until(">") {
                    self.issue("unterminated markup declaration");
                }
            } else if self.starts_with("<?") {
                self.advance(2);
                if !self.skip_until("?>") {
                    self.issue("unterminated processing instruction");
                }
            } else if self.starts_with("</") {
                self.parse_close();
            } else {
                self.parse_open();
            }
        }
        while let Some(element) = self.stack.pop() {
            self.issue(format!("unclosed <{}>", element.tag));
            self.attach(element);
        }
        XmlDocument {
            root: self.root,
            issues: self.issues,
        }
    }

    fn attach(&mut self, element: XmlElement) {
        if let Some(parent) = self.stack.last_mut() {
            parent.children.push(element);
        } else if self.root.is_none() {
            self.root = Some(element);
        } else {
            self.issue(format!("second root element <{}> ignored", element.tag));
        }
    }

    fn read_name(&mut self) -> String {
        let start = self.pos;
        while let Some(byte) = self.peek() {
            if byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b':' | b'-') {
                self.bump();
            } else {
                break;
            }
        }
        self.slice(start, self.pos).to_string()
    }

    fn skip_ws(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\r' | b'\n')) {
            self.bump();
        }
    }

    fn read_attribute_value(&mut self) -> String {
        match self.peek() {
            Some(quote @ (b'"' | b'\'')) => {
                self.bump();
                let start = self.pos;
                while let Some(byte) = self.peek() {
                    if byte == quote {
                        let value = decode_entities(self.slice(start, self.pos));
                        self.bump();
                        return value;
                    }
                    self.bump();
                }
                self.issue("unterminated attribute value");
                decode_entities(self.slice(start, self.pos))
            }
            _ => {
                let start = self.pos;
                while let Some(byte) = self.peek() {
                    if byte.is_ascii_whitespace() || byte == b'>' {
                        break;
                    }
                    if byte == b'/' && self.bytes.get(self.pos + 1) == Some(&b'>') {
                        break;
                    }
                    self.bump();
                }
                decode_entities(self.slice(start, self.pos))
            }
        }
    }

    fn parse_open(&mut self) {
        self.advance(1); // '<'
        let tag = self.read_name();
        if tag.is_empty() {
            self.issue("expected a tag name");
            self.skip_until(">");
            return;
        }
        let line = self.line;
        let mut attributes = Vec::new();
        loop {
            self.skip_ws();
            match self.peek() {
                None => {
                    self.issue(format!("unterminated <{tag}> tag"));
                    self.finish_open(tag, attributes, line, true);
                    return;
                }
                Some(b'>') => {
                    self.bump();
                    self.finish_open(tag, attributes, line, false);
                    return;
                }
                Some(b'/') => {
                    self.bump();
                    if self.peek() == Some(b'>') {
                        self.bump();
                    } else {
                        self.issue("expected '>' after '/'");
                    }
                    self.finish_open(tag, attributes, line, true);
                    return;
                }
                _ => {
                    let name = self.read_name();
                    if name.is_empty() {
                        // Unknown byte: consume it so the loop always advances.
                        self.bump();
                        continue;
                    }
                    self.skip_ws();
                    let mut value = String::new();
                    if self.peek() == Some(b'=') {
                        self.bump();
                        self.skip_ws();
                        value = self.read_attribute_value();
                    }
                    attributes.push(XmlAttribute { name, value });
                }
            }
        }
    }

    fn finish_open(
        &mut self,
        tag: String,
        attributes: Vec<XmlAttribute>,
        line: usize,
        self_closing: bool,
    ) {
        let element = XmlElement {
            tag,
            attributes,
            children: Vec::new(),
            text: String::new(),
            line,
        };
        if self_closing {
            self.attach(element);
        } else if self.stack.len() >= MAX_XML_DEPTH {
            self.issue(format!(
                "nesting deeper than {MAX_XML_DEPTH} levels is flattened at <{}>",
                element.tag
            ));
            self.attach(element);
        } else {
            self.stack.push(element);
        }
    }

    fn parse_close(&mut self) {
        self.advance(2); // '</'
        let tag = self.read_name();
        self.skip_ws();
        if self.peek() == Some(b'>') {
            self.bump();
        } else {
            self.issue(format!("expected '>' in closing tag </{tag}>"));
            self.skip_until(">");
        }
        match self.stack.iter().rposition(|element| element.tag == tag) {
            Some(index) => {
                while self.stack.len() > index + 1 {
                    if let Some(element) = self.stack.pop() {
                        self.issue(format!("unclosed <{}>", element.tag));
                        self.attach(element);
                    }
                }
                if let Some(element) = self.stack.pop() {
                    self.attach(element);
                }
            }
            None => self.issue(format!("unexpected closing tag </{tag}>")),
        }
    }
}

/// Decode the five XML entities and numeric character references.
///
/// Unknown or unterminated references are kept verbatim.
pub fn decode_entities(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut rest = value;
    while let Some(index) = rest.find('&') {
        out.push_str(&rest[..index]);
        let after = &rest[index..];
        if let Some(end) = after.find(';') {
            let entity = &after[1..end];
            let decoded = match entity {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                _ => entity.strip_prefix('#').and_then(|number| {
                    let code =
                        if let Some(hex) = number.strip_prefix('x').or_else(|| number.strip_prefix('X'))
                        {
                            u32::from_str_radix(hex, 16).ok()
                        } else {
                            number.parse::<u32>().ok()
                        };
                    code.and_then(char::from_u32)
                }),
            };
            if let Some(character) = decoded {
                out.push(character);
                rest = &after[end + 1..];
                continue;
            }
        }
        out.push('&');
        rest = &rest[index + 1..];
    }
    out.push_str(rest);
    out
}

// ---------------------------------------------------------------------------
// Resource table
// ---------------------------------------------------------------------------

/// Flat `(type, name) -> raw value` resource table.
///
/// A later insertion for the same key replaces the earlier one, mirroring how
/// overlays win in a merged Android project.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ResourceTable {
    entries: BTreeMap<(String, String), String>,
}

impl ResourceTable {
    /// An empty table.
    pub fn new() -> Self {
        ResourceTable::default()
    }

    /// Insert or replace one resource; returns the previous raw value.
    ///
    /// An empty type or name is ignored and returns `None`.
    pub fn insert(&mut self, kind: &str, name: &str, raw: &str) -> Option<String> {
        let kind = kind.trim();
        let name = name.trim();
        if kind.is_empty() || name.is_empty() {
            return None;
        }
        self.entries
            .insert((kind.to_string(), name.to_string()), raw.to_string())
    }

    /// Raw value of `type/name`.
    pub fn get(&self, kind: &str, name: &str) -> Option<&str> {
        self.entries
            .get(&(kind.trim().to_string(), name.trim().to_string()))
            .map(String::as_str)
    }

    /// Whether `type/name` is defined.
    pub fn contains(&self, kind: &str, name: &str) -> bool {
        self.get(kind, name).is_some()
    }

    /// Number of resources.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether the table is empty.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// All entries as `(type, name, raw value)`, ordered by type then name.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &str, &str)> + '_ {
        self.entries
            .iter()
            .map(|((kind, name), value)| (kind.as_str(), name.as_str(), value.as_str()))
    }

    /// Read the flat value elements of a `<resources>` document into the
    /// table and return XML issues.
    ///
    /// `<dimen>`, `<color>`, `<string>`, `<integer>`, `<bool>`, `<fraction>`,
    /// `<drawable>` and `<item type="...">` are read by their `name`
    /// attribute. Elements with children (such as `<style>`) and elements
    /// without a name are skipped, so a full `values.xml` can be passed in.
    /// A duplicate name keeps the later value.
    pub fn extend_values_xml(&mut self, xml: &str) -> Vec<XmlIssue> {
        let document = parse_xml(xml);
        let mut issues = document.issues;
        match &document.root {
            Some(root) => self.collect_values(root),
            None => issues.push(XmlIssue {
                line: 0,
                message: String::from("no root element"),
            }),
        }
        issues
    }

    /// Build a table from a `<resources>` document.
    pub fn from_values_xml(xml: &str) -> (Self, Vec<XmlIssue>) {
        let mut table = ResourceTable::new();
        let issues = table.extend_values_xml(xml);
        (table, issues)
    }

    fn collect_values(&mut self, element: &XmlElement) {
        for child in &element.children {
            let kind = if child.tag == "item" {
                child.attribute("type").unwrap_or("").to_string()
            } else {
                child.tag.clone()
            };
            if let Some(name) = child.attribute("name") {
                if !kind.is_empty() && child.children.is_empty() {
                    self.insert(&kind, name, child.text.trim());
                }
            }
            self.collect_values(child);
        }
    }
}

// ---------------------------------------------------------------------------
// Theme
// ---------------------------------------------------------------------------

/// Flat theme attribute map: normalised attribute name to raw value.
///
/// The caller fills it from a theme model (a `<style>` chain, for example);
/// this module only needs the final lookup. Later values win.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Theme {
    attrs: Vec<(String, String)>,
}

impl Theme {
    /// An empty theme.
    pub fn new() -> Self {
        Theme::default()
    }

    /// Set one attribute, replacing an earlier value of the same key.
    ///
    /// The name is normalised (see [`attr_key`]); an empty name is ignored.
    pub fn set(&mut self, attr: &str, raw: &str) {
        let key = attr_key(attr);
        if key.is_empty() {
            return;
        }
        if let Some(slot) = self.attrs.iter_mut().find(|(existing, _)| *existing == key) {
            slot.1 = raw.to_string();
        } else {
            self.attrs.push((key, raw.to_string()));
        }
    }

    /// Raw value of an attribute, if the theme defines it.
    pub fn get(&self, attr: &str) -> Option<&str> {
        let key = attr_key(attr);
        self.attrs
            .iter()
            .find(|(existing, _)| *existing == key)
            .map(|(_, value)| value.as_str())
    }

    /// Remove an attribute; true when it was present.
    pub fn remove(&mut self, attr: &str) -> bool {
        let key = attr_key(attr);
        let before = self.attrs.len();
        self.attrs.retain(|(existing, _)| *existing != key);
        self.attrs.len() != before
    }

    /// Number of attributes.
    pub fn len(&self) -> usize {
        self.attrs.len()
    }

    /// Whether the theme has no attributes.
    pub fn is_empty(&self) -> bool {
        self.attrs.is_empty()
    }

    /// All attributes as `(normalised name, raw value)` in insertion order.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> + '_ {
        self.attrs
            .iter()
            .map(|(key, value)| (key.as_str(), value.as_str()))
    }
}

/// Normalise an attribute name to the key used by [`Theme`].
///
/// Strips a leading `?`, an `attr/` prefix and keeps an optional package:
/// `?android:attr/textColorPrimary` becomes `android:textColorPrimary` and
/// `?attr/colorPrimary` becomes `colorPrimary`.
pub fn attr_key(attr: &str) -> String {
    let mut value = attr.trim();
    if let Some(rest) = value.strip_prefix('?') {
        value = rest;
    }
    let (package, rest) = match value.split_once(':') {
        Some((package, rest)) => (package, rest),
        None => ("", value),
    };
    let name = rest.strip_prefix("attr/").unwrap_or(rest);
    if package.is_empty() {
        name.to_string()
    } else {
        format!("{package}:{name}")
    }
}

// ---------------------------------------------------------------------------
// Resolution
// ---------------------------------------------------------------------------

/// Why a value could not be resolved.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unresolved {
    /// A `@type/name` reference is not in the resource table.
    MissingResource {
        /// Package prefix that was written, if any.
        package: Option<String>,
        /// Resource type.
        kind: String,
        /// Resource name.
        name: String,
    },
    /// A `?attr/name` reference is not in the theme.
    MissingThemeAttribute {
        /// Package prefix that was written, if any.
        package: Option<String>,
        /// Attribute name.
        name: String,
    },
    /// References point at each other in a loop.
    Cycle {
        /// The chain up to and including the repeated reference.
        chain: Vec<String>,
    },
    /// The reference chain is longer than the configured limit.
    TooDeep {
        /// The chain followed so far.
        chain: Vec<String>,
    },
}

impl fmt::Display for Unresolved {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Unresolved::MissingResource {
                package,
                kind,
                name,
            } => {
                let package = match package {
                    Some(package) if !package.is_empty() => format!("{package}:"),
                    _ => String::new(),
                };
                write!(f, "missing resource @{package}{kind}/{name}")
            }
            Unresolved::MissingThemeAttribute { package, name } => {
                let package = match package {
                    Some(package) if !package.is_empty() => format!("{package}:"),
                    _ => String::new(),
                };
                write!(f, "missing theme attribute ?{package}attr/{name}")
            }
            Unresolved::Cycle { chain } => {
                write!(f, "reference cycle: {}", chain.join(" -> "))
            }
            Unresolved::TooDeep { chain } => {
                write!(f, "reference chain too deep: {}", chain.join(" -> "))
            }
        }
    }
}

/// Outcome of resolving one raw value.
#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedValue {
    /// Final value when resolution succeeded.
    pub value: Option<Value>,
    /// References followed, outermost first, e.g. `["@color/brand", "?attr/colorPrimary"]`.
    pub chain: Vec<String>,
    /// Why no final value was produced.
    pub problem: Option<Unresolved>,
}

impl ResolvedValue {
    /// True when a final value was produced.
    pub fn is_resolved(&self) -> bool {
        self.value.is_some()
    }

    /// The final value, if any.
    pub fn as_value(&self) -> Option<&Value> {
        self.value.as_ref()
    }

    /// One-line description: resolved value or the broken chain.
    pub fn summary(&self) -> String {
        let chain = self.chain.join(" -> ");
        match (&self.value, &self.problem) {
            (Some(value), _) if chain.is_empty() => value.to_string(),
            (Some(value), _) => format!("{chain} -> {value}"),
            (None, Some(problem)) => format!("{chain} -> {problem}"),
            (None, None) => String::from("unresolved"),
        }
    }
}

/// Resolve one raw attribute value with the default reference limit.
pub fn resolve(raw: &str, resources: &ResourceTable, theme: &Theme) -> ResolvedValue {
    resolve_with_limit(raw, resources, theme, DEFAULT_MAX_REFERENCE_DEPTH)
}

/// Resolve one raw attribute value, following at most `max_reference_depth`
/// references.
///
/// Resource references are looked up by `type/name` (the package prefix is
/// kept in the report but the table is flat), theme references by
/// normalised attribute key, and `@id/`/`@+id/` references are terminal.
pub fn resolve_with_limit(
    raw: &str,
    resources: &ResourceTable,
    theme: &Theme,
    max_reference_depth: usize,
) -> ResolvedValue {
    let mut chain: Vec<String> = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    let mut current = raw.to_string();
    loop {
        match parse_value(&current) {
            Value::Reference(reference) if reference.kind != "id" && !reference.create => {
                if chain.len() >= max_reference_depth {
                    chain.push(reference.display());
                    let problem = Unresolved::TooDeep { chain: chain.clone() };
                    return ResolvedValue {
                        value: None,
                        chain,
                        problem: Some(problem),
                    };
                }
                let key = format!("@{}/{}", reference.kind, reference.name);
                chain.push(reference.display());
                if seen.contains(&key) {
                    let problem = Unresolved::Cycle { chain: chain.clone() };
                    return ResolvedValue {
                        value: None,
                        chain,
                        problem: Some(problem),
                    };
                }
                seen.push(key);
                match resources.get(&reference.kind, &reference.name) {
                    Some(target) => current = target.to_string(),
                    None => {
                        let problem = Unresolved::MissingResource {
                            package: reference.package.clone(),
                            kind: reference.kind.clone(),
                            name: reference.name.clone(),
                        };
                        return ResolvedValue {
                            value: None,
                            chain,
                            problem: Some(problem),
                        };
                    }
                }
            }
            Value::Reference(reference) => {
                chain.push(reference.display());
                return ResolvedValue {
                    value: Some(Value::Reference(reference)),
                    chain,
                    problem: None,
                };
            }
            Value::ThemeAttribute(reference) => {
                if chain.len() >= max_reference_depth {
                    chain.push(reference.display());
                    let problem = Unresolved::TooDeep { chain: chain.clone() };
                    return ResolvedValue {
                        value: None,
                        chain,
                        problem: Some(problem),
                    };
                }
                let key = format!(
                    "?{}/{}",
                    reference.package.clone().unwrap_or_default(),
                    reference.name
                );
                chain.push(reference.display());
                if seen.contains(&key) {
                    let problem = Unresolved::Cycle { chain: chain.clone() };
                    return ResolvedValue {
                        value: None,
                        chain,
                        problem: Some(problem),
                    };
                }
                seen.push(key);
                let lookup = match &reference.package {
                    Some(package) if !package.is_empty() => {
                        format!("{package}:{}", reference.name)
                    }
                    _ => reference.name.clone(),
                };
                match theme.get(&lookup) {
                    Some(target) => current = target.to_string(),
                    None => {
                        let problem = Unresolved::MissingThemeAttribute {
                            package: reference.package.clone(),
                            name: reference.name.clone(),
                        };
                        return ResolvedValue {
                            value: None,
                            chain,
                            problem: Some(problem),
                        };
                    }
                }
            }
            value => {
                return ResolvedValue {
                    value: Some(value),
                    chain,
                    problem: None,
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Inflation
// ---------------------------------------------------------------------------

/// Knobs for [`inflate`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InflateOptions {
    /// How many references one attribute value may follow.
    pub max_reference_depth: usize,
    /// Keep `xmlns:` declarations in the inflated tree (they are skipped by
    /// default because they are namespace plumbing, not view attributes).
    pub keep_namespace_attributes: bool,
}

impl Default for InflateOptions {
    fn default() -> Self {
        InflateOptions {
            max_reference_depth: DEFAULT_MAX_REFERENCE_DEPTH,
            keep_namespace_attributes: false,
        }
    }
}

/// One attribute of an inflated view: the raw text and its resolution.
#[derive(Clone, Debug, PartialEq)]
pub struct InflatedAttribute {
    /// Attribute name as written, e.g. `android:padding`.
    pub name: String,
    /// Raw value as written, e.g. `@dimen/gutter`.
    pub raw: String,
    /// Resolution of `raw`.
    pub resolved: ResolvedValue,
}

/// One view after inflation: attributes resolved, children inflated.
#[derive(Clone, Debug, PartialEq)]
pub struct InflatedView {
    /// Element name, e.g. `TextView`.
    pub tag: String,
    /// `android:id` without its prefix, when declared.
    pub id: Option<String>,
    /// 1-based source line of the opening tag.
    pub line: usize,
    /// Attributes in source order (namespace declarations optional).
    pub attributes: Vec<InflatedAttribute>,
    /// Child views in source order.
    pub children: Vec<InflatedView>,
}

impl InflatedView {
    /// Attribute by exact name, falling back to the local name:
    /// `padding` finds `android:padding`.
    pub fn attribute(&self, name: &str) -> Option<&InflatedAttribute> {
        if let Some(found) = self.attributes.iter().find(|attribute| attribute.name == name) {
            return Some(found);
        }
        let wanted = name.rsplit(':').next().unwrap_or(name);
        self.attributes.iter().find(|attribute| {
            attribute.name.rsplit(':').next().unwrap_or(&attribute.name) == wanted
        })
    }

    /// Resolved value of an attribute, if it resolved.
    pub fn resolved(&self, name: &str) -> Option<&Value> {
        self.attribute(name).and_then(|attribute| attribute.resolved.as_value())
    }

    /// Raw value of an attribute as written.
    pub fn raw(&self, name: &str) -> Option<&str> {
        self.attribute(name).map(|attribute| attribute.raw.as_str())
    }

    /// Resolved dimension of an attribute.
    pub fn dimension(&self, name: &str) -> Option<Dimension> {
        self.resolved(name)?.as_dimension()
    }

    /// Resolved ARGB colour of an attribute.
    pub fn color(&self, name: &str) -> Option<u32> {
        self.resolved(name)?.as_color()
    }

    /// Resolved plain text of an attribute.
    pub fn text(&self, name: &str) -> Option<&str> {
        self.resolved(name)?.as_text()
    }

    /// Visit this view and every descendant, parents before children.
    pub fn walk<F: FnMut(&InflatedView)>(&self, visit: &mut F) {
        visit(self);
        for child in &self.children {
            child.walk(visit);
        }
    }

    /// Find the first view with the given id (prefix already stripped).
    pub fn find_by_id(&self, id: &str) -> Option<&InflatedView> {
        if self.id.as_deref() == Some(id) {
            return Some(self);
        }
        self.children
            .iter()
            .find_map(|child| child.find_by_id(id))
    }

    /// Number of views in this subtree, including itself.
    pub fn count(&self) -> usize {
        1 + self.children.iter().map(InflatedView::count).sum::<usize>()
    }
}

/// One attribute that did not resolve during inflation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InflateIssue {
    /// 1-based source line of the element.
    pub line: usize,
    /// Element name.
    pub tag: String,
    /// Attribute name.
    pub attribute: String,
    /// Raw value.
    pub raw: String,
    /// Why it did not resolve.
    pub problem: Unresolved,
}

/// Result of [`inflate`].
#[derive(Clone, Debug, PartialEq)]
pub struct InflateResult {
    /// First root view, if the XML had one.
    pub root: Option<InflatedView>,
    /// Unresolved attributes in document order.
    pub issues: Vec<InflateIssue>,
    /// XML parsing problems.
    pub parse_issues: Vec<XmlIssue>,
}

impl InflateResult {
    /// Number of unresolved attributes.
    pub fn unresolved_count(&self) -> usize {
        self.issues.len()
    }

    /// Number of views in the tree.
    pub fn view_count(&self) -> usize {
        self.root.as_ref().map_or(0, InflatedView::count)
    }

    /// Find a view by id in the inflated tree.
    pub fn find_by_id(&self, id: &str) -> Option<&InflatedView> {
        self.root.as_ref()?.find_by_id(id)
    }

    /// One-line status for a panel header.
    pub fn summary(&self) -> String {
        let views = self.view_count();
        let unresolved = self.unresolved_count();
        let parse = self.parse_issues.len();
        format!(
            "{views} view{}, {unresolved} unresolved attribute{}, {parse} XML issue{}",
            if views == 1 { "" } else { "s" },
            if unresolved == 1 { "" } else { "s" },
            if parse == 1 { "" } else { "s" },
        )
    }
}

/// Inflate a layout: parse the XML and resolve every attribute.
///
/// Broken references do not stop the walk; each one is recorded in
/// [`InflateResult::issues`] and the attribute keeps its unresolved entry.
pub fn inflate(
    xml: &str,
    resources: &ResourceTable,
    theme: &Theme,
    options: InflateOptions,
) -> InflateResult {
    let document = parse_xml(xml);
    let mut issues = Vec::new();
    let root = document.root.as_ref().map(|root| {
        inflate_view(root, resources, theme, options, &mut issues)
    });
    InflateResult {
        root,
        issues,
        parse_issues: document.issues,
    }
}

fn inflate_view(
    element: &XmlElement,
    resources: &ResourceTable,
    theme: &Theme,
    options: InflateOptions,
    issues: &mut Vec<InflateIssue>,
) -> InflatedView {
    let mut attributes = Vec::with_capacity(element.attributes.len());
    for attribute in &element.attributes {
        if !options.keep_namespace_attributes && attribute.name.starts_with("xmlns") {
            continue;
        }
        let resolved = resolve_with_limit(
            &attribute.value,
            resources,
            theme,
            options.max_reference_depth,
        );
        if let Some(problem) = &resolved.problem {
            if issues.len() < MAX_ISSUES {
                issues.push(InflateIssue {
                    line: element.line,
                    tag: element.tag.clone(),
                    attribute: attribute.name.clone(),
                    raw: attribute.value.clone(),
                    problem: problem.clone(),
                });
            }
        }
        attributes.push(InflatedAttribute {
            name: attribute.name.clone(),
            raw: attribute.value.clone(),
            resolved,
        });
    }
    let children = element
        .children
        .iter()
        .map(|child| inflate_view(child, resources, theme, options, issues))
        .collect();
    InflatedView {
        tag: element.tag.clone(),
        id: element.id_name().map(str::to_string),
        line: element.line,
        attributes,
        children,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VALUES: &str = r#"
<resources>
    <color name="brand">#FF6200EE</color>
    <color name="brand_dark">@color/brand</color>
    <dimen name="pad">16dp</dimen>
    <dimen name="pad_large">@dimen/pad</dimen>
    <string name="title">Settings</string>
    <bool name="wide">true</bool>
    <integer name="columns">2</integer>
    <item type="dimen" name="gap">8dp</item>
    <style name="AppTheme" parent="Theme.Material">
        <item name="colorPrimary">@color/brand</item>
    </style>
</resources>
"#;

    const LAYOUT: &str = r#"
<?xml version="1.0" encoding="utf-8"?>
<LinearLayout xmlns:android="http://schemas.android.com/apk/res/android"
    xmlns:tools="http://schemas.android.com/tools"
    android:id="@+id/root"
    android:layout_width="match_parent"
    android:layout_height="match_parent"
    android:orientation="vertical"
    android:padding="@dimen/pad"
    android:background="@color/brand">
  <!-- Title -->
  <TextView
      android:id="@+id/title"
      android:text="@string/title"
      android:textColor="?android:attr/textColorPrimary"
      android:layout_width="wrap_content"
      android:layout_height="wrap_content"
      tools:text="Sample" />
</LinearLayout>
"#;

    fn sample_resources() -> ResourceTable {
        let (table, issues) = ResourceTable::from_values_xml(VALUES);
        assert!(issues.is_empty(), "{issues:?}");
        table
    }

    fn sample_theme() -> Theme {
        let mut theme = Theme::new();
        theme.set("?android:attr/textColorPrimary", "@color/brand_dark");
        theme
    }

    fn find<'a>(views: &'a InflatedView, id: &str) -> &'a InflatedView {
        views
            .find_by_id(id)
            .unwrap_or_else(|| panic!("missing view {id}"))
    }

    // ---- Value grammar --------------------------------------------------

    #[test]
    fn value_grammar_parses_references() {
        match parse_value("@string/title") {
            Value::Reference(reference) => {
                assert_eq!(reference.kind, "string");
                assert_eq!(reference.name, "title");
                assert_eq!(reference.package, None);
                assert!(!reference.create);
            }
            other => panic!("{other:?}"),
        }
        match parse_value("@android:color/white") {
            Value::Reference(reference) => {
                assert_eq!(reference.package.as_deref(), Some("android"));
                assert_eq!(reference.kind, "color");
            }
            other => panic!("{other:?}"),
        }
        match parse_value("@+id/action") {
            Value::Reference(reference) => {
                assert!(reference.create);
                assert_eq!(reference.kind, "id");
            }
            other => panic!("{other:?}"),
        }
        match parse_value("?attr/colorPrimary") {
            Value::ThemeAttribute(reference) => {
                assert_eq!(reference.name, "colorPrimary");
                assert_eq!(reference.package, None);
            }
            other => panic!("{other:?}"),
        }
        match parse_value("?android:textColorPrimary") {
            Value::ThemeAttribute(reference) => {
                assert_eq!(reference.package.as_deref(), Some("android"));
                assert_eq!(reference.name, "textColorPrimary");
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn value_grammar_parses_colors() {
        assert_eq!(parse_color("#F00"), Some(0xFFFF0000));
        assert_eq!(parse_color("#8F00"), Some(0x88FF0000));
        assert_eq!(parse_color("#123456"), Some(0xFF123456));
        assert_eq!(parse_color("#80123456"), Some(0x80123456));
        assert_eq!(parse_color("#12345"), None);
        assert_eq!(parse_color("#GGG"), None);
        assert_eq!(parse_color("red"), None);
        assert_eq!(parse_value("#FF6200EE"), Value::Color(0xFF6200EE));
    }

    #[test]
    fn value_grammar_parses_dimensions() {
        assert_eq!(
            parse_dimension("16dp"),
            Some(Dimension {
                value: 16.0,
                unit: DimensionUnit::Dp
            })
        );
        assert_eq!(
            parse_dimension("-8dip"),
            Some(Dimension {
                value: -8.0,
                unit: DimensionUnit::Dp
            })
        );
        assert_eq!(
            parse_dimension("1.5sp"),
            Some(Dimension {
                value: 1.5,
                unit: DimensionUnit::Sp
            })
        );
        assert_eq!(parse_dimension("2pt").map(|d| d.unit), Some(DimensionUnit::Pt));
        assert_eq!(parse_dimension("1in").map(|d| d.unit), Some(DimensionUnit::In));
        assert_eq!(parse_dimension("10mm").map(|d| d.unit), Some(DimensionUnit::Mm));
        assert_eq!(parse_dimension("10"), None);
        assert_eq!(parse_dimension("dp"), None);
        assert_eq!(parse_dimension("10ptx"), None);
    }

    #[test]
    fn value_grammar_parses_scalars_and_specials() {
        assert_eq!(parse_value("true"), Value::Bool(true));
        assert_eq!(parse_value("False"), Value::Bool(false));
        assert_eq!(parse_value("42"), Value::Integer(42));
        assert_eq!(parse_value("-7"), Value::Integer(-7));
        assert_eq!(parse_value("1.5"), Value::Float(1.5));
        assert_eq!(parse_value("@null"), Value::Null);
        assert_eq!(parse_value("@empty"), Value::Empty);
        assert_eq!(
            parse_value("match_parent"),
            Value::Text("match_parent".to_string())
        );
        assert_eq!(parse_value("  center  "), Value::Text("center".to_string()));
        assert_eq!(parse_value(""), Value::Text(String::new()));
        assert_eq!(parse_value("NaN"), Value::Text("NaN".to_string()));
    }

    #[test]
    fn malformed_values_never_panic() {
        let corpus = [
            "", "@", "?", "#", "##", "??attr/", "@+id/", "@string/", "?attr/", "16", "16dp", "-",
            ".", "#GGG", "@:", "?:", "@+/x", "?a:b/c", "\u{0}", "&#;", "&#x;", "&", "<!--",
            "<![CDATA[", "<?xml", "<", "<<<", "<a b=c>", "<a b='c>", "</", "<>", "</>",
        ];
        let resources = sample_resources();
        let theme = sample_theme();
        for input in corpus {
            let _ = parse_value(input);
            let _ = parse_xml(input);
            let _ = resolve(input, &resources, &theme);
            let _ = inflate(input, &resources, &theme, InflateOptions::default());
        }
    }

    // ---- XML reader -----------------------------------------------------

    #[test]
    fn xml_reader_reads_a_layout() {
        let document = parse_xml(LAYOUT);
        assert!(document.issues.is_empty(), "{:?}", document.issues);
        let root = document.root.expect("root");
        assert_eq!(root.tag, "LinearLayout");
        assert_eq!(root.id_name(), Some("root"));
        assert_eq!(root.children.len(), 1);
        let title = &root.children[0];
        assert_eq!(title.tag, "TextView");
        assert_eq!(title.id_name(), Some("title"));
        assert_eq!(title.attribute("android:text"), Some("@string/title"));
    }

    #[test]
    fn xml_reader_decodes_entities_and_text() {
        let xml = r#"<resources>
            <string name="hello">Hello &amp; welcome &#169; &#x1F600;</string>
            <string name="cdata"><![CDATA[a < b & c]]></string>
            <string name="quoted" note='&quot;q&quot;'>x</string>
        </resources>"#;
        let document = parse_xml(xml);
        let root = document.root.expect("root");
        assert_eq!(root.children[0].text.trim(), "Hello & welcome \u{a9} \u{1F600}");
        assert_eq!(root.children[1].text, "a < b & c");
        assert_eq!(root.children[2].attribute("note"), Some("\"q\""));
    }

    #[test]
    fn xml_reader_recovers_from_malformed_markup() {
        let xml = "<root><a>text<b attr=unquoted></root><stray/>";
        let document = parse_xml(xml);
        let root = document.root.expect("root");
        assert_eq!(root.tag, "root");
        assert_eq!(root.children[0].tag, "a");
        assert!(document.issues.iter().any(|issue| issue.message.contains("stray")));
    }

    #[test]
    fn xml_reader_flattens_excessive_depth() {
        let xml = format!("{}{}", "<a>".repeat(500), "</a>".repeat(500));
        let document = parse_xml(&xml);
        assert!(document.root.is_some());
        assert!(document
            .issues
            .iter()
            .any(|issue| issue.message.contains("flattened")));
    }

    // ---- Resource table -------------------------------------------------

    #[test]
    fn resource_table_reads_values_xml() {
        let table = sample_resources();
        assert_eq!(table.get("color", "brand"), Some("#FF6200EE"));
        assert_eq!(table.get("color", "brand_dark"), Some("@color/brand"));
        assert_eq!(table.get("dimen", "pad"), Some("16dp"));
        assert_eq!(table.get("dimen", "gap"), Some("8dp"));
        assert_eq!(table.get("string", "title"), Some("Settings"));
        assert_eq!(table.get("bool", "wide"), Some("true"));
        assert_eq!(table.get("integer", "columns"), Some("2"));
        assert!(table.contains("dimen", "pad"));
        assert!(!table.contains("style", "AppTheme"));
    }

    #[test]
    fn resource_table_later_value_wins() {
        let xml = r#"<resources>
            <color name="x">#111111</color>
            <color name="x">#222222</color>
            <color>#333333</color>
        </resources>"#;
        let (table, _issues) = ResourceTable::from_values_xml(xml);
        assert_eq!(table.get("color", "x"), Some("#222222"));
        assert_eq!(table.len(), 1);
    }

    #[test]
    fn resource_table_iterates_in_key_order() {
        let mut table = ResourceTable::new();
        table.insert("color", "b", "#222222");
        table.insert("color", "a", "#111111");
        table.insert("dimen", "c", "4dp");
        let keys: Vec<(String, String)> = table
            .iter()
            .map(|(kind, name, _)| (kind.to_string(), name.to_string()))
            .collect();
        assert_eq!(
            keys,
            vec![
                ("color".to_string(), "a".to_string()),
                ("color".to_string(), "b".to_string()),
                ("dimen".to_string(), "c".to_string()),
            ]
        );
        assert_eq!(table.insert("color", "a", "#000000"), Some("#111111".to_string()));
        assert_eq!(table.insert("", "x", "y"), None);
    }

    // ---- Theme ----------------------------------------------------------

    #[test]
    fn theme_normalizes_attribute_names() {
        let mut theme = Theme::new();
        theme.set("?attr/colorPrimary", "#111111");
        theme.set("android:attr/textColor", "#222222");
        theme.set("?android:textColorPrimary", "#333333");
        assert_eq!(theme.get("colorPrimary"), Some("#111111"));
        assert_eq!(theme.get("?colorPrimary"), Some("#111111"));
        assert_eq!(theme.get("?android:attr/textColor"), Some("#222222"));
        assert_eq!(theme.get("android:textColorPrimary"), Some("#333333"));
        assert_eq!(theme.get("missing"), None);
        assert_eq!(theme.len(), 3);
        assert!(theme.remove("?attr/colorPrimary"));
        assert!(!theme.remove("?attr/colorPrimary"));
        assert_eq!(theme.get("colorPrimary"), None);
        assert!(!theme.is_empty());
    }

    #[test]
    fn theme_later_value_wins() {
        let mut theme = Theme::new();
        theme.set("colorPrimary", "#111111");
        theme.set("?attr/colorPrimary", "#222222");
        assert_eq!(theme.get("colorPrimary"), Some("#222222"));
        assert_eq!(theme.iter().count(), 1);
        assert_eq!(attr_key("?android:attr/colorAccent"), "android:colorAccent");
    }

    // ---- Resolution -----------------------------------------------------

    #[test]
    fn resolve_follows_resource_chain() {
        let resources = sample_resources();
        let theme = Theme::new();
        let resolved = resolve("@dimen/pad_large", &resources, &theme);
        assert!(resolved.is_resolved());
        assert_eq!(
            resolved.as_value(),
            Some(&Value::Dimension(Dimension {
                value: 16.0,
                unit: DimensionUnit::Dp
            }))
        );
        assert_eq!(resolved.chain, vec!["@dimen/pad_large", "@dimen/pad"]);
        assert_eq!(resolved.summary(), "@dimen/pad_large -> @dimen/pad -> 16dp");
    }

    #[test]
    fn resolve_follows_theme_attribute() {
        let resources = sample_resources();
        let theme = sample_theme();
        let resolved = resolve("?android:textColorPrimary", &resources, &theme);
        assert_eq!(resolved.as_value(), Some(&Value::Color(0xFF6200EE)));
        assert_eq!(
            resolved.chain,
            vec![
                "?android:attr/textColorPrimary",
                "@color/brand_dark",
                "@color/brand"
            ]
        );
    }

    #[test]
    fn resolve_reports_missing_resource() {
        let resolved = resolve("@color/ghost", &sample_resources(), &Theme::new());
        assert!(!resolved.is_resolved());
        assert_eq!(
            resolved.problem,
            Some(Unresolved::MissingResource {
                package: None,
                kind: "color".to_string(),
                name: "ghost".to_string(),
            })
        );
        assert!(resolved.summary().contains("missing resource @color/ghost"));
    }

    #[test]
    fn resolve_reports_missing_theme_attribute() {
        let resolved = resolve("?attr/ghost", &sample_resources(), &Theme::new());
        assert_eq!(
            resolved.problem,
            Some(Unresolved::MissingThemeAttribute {
                package: None,
                name: "ghost".to_string(),
            })
        );
        assert!(resolved.summary().contains("missing theme attribute"));
    }

    #[test]
    fn resolve_detects_cycles() {
        let mut resources = ResourceTable::new();
        resources.insert("color", "a", "@color/b");
        resources.insert("color", "b", "@color/a");
        let resolved = resolve("@color/a", &resources, &Theme::new());
        assert!(matches!(resolved.problem, Some(Unresolved::Cycle { .. })));
        assert_eq!(
            resolved.chain,
            vec!["@color/a", "@color/b", "@color/a"]
        );
    }

    #[test]
    fn resolve_honours_depth_limit() {
        let mut resources = ResourceTable::new();
        resources.insert("color", "a", "@color/b");
        resources.insert("color", "b", "#FFFFFF");
        let resolved = resolve_with_limit("@color/a", &resources, &Theme::new(), 1);
        assert!(matches!(resolved.problem, Some(Unresolved::TooDeep { .. })));
        assert_eq!(resolved.chain, vec!["@color/a", "@color/b"]);
        let resolved = resolve_with_limit("@color/a", &resources, &Theme::new(), 2);
        assert_eq!(resolved.as_value(), Some(&Value::Color(0xFFFFFFFF)));
    }

    #[test]
    fn id_references_are_terminal() {
        let resources = sample_resources();
        let theme = Theme::new();
        for raw in ["@+id/title", "@id/title", "@android:id/list"] {
            let resolved = resolve(raw, &resources, &theme);
            assert!(resolved.is_resolved());
            assert!(matches!(resolved.as_value(), Some(Value::Reference(_))));
            assert!(resolved.problem.is_none());
        }
    }

    // ---- Inflation ------------------------------------------------------

    #[test]
    fn inflate_resolves_a_realistic_layout() {
        let resources = sample_resources();
        let theme = sample_theme();
        let result = inflate(LAYOUT, &resources, &theme, InflateOptions::default());
        assert!(result.parse_issues.is_empty(), "{:?}", result.parse_issues);
        assert!(result.issues.is_empty(), "{:?}", result.issues);
        assert_eq!(result.view_count(), 2);

        let root = result.root.as_ref().expect("root");
        assert_eq!(root.id.as_deref(), Some("root"));
        assert_eq!(
            root.dimension("android:padding"),
            Some(Dimension {
                value: 16.0,
                unit: DimensionUnit::Dp
            })
        );
        assert_eq!(root.color("background"), Some(0xFF6200EE));
        assert_eq!(root.text("orientation"), Some("vertical"));
        // Namespace declarations are not view attributes.
        assert!(root.attribute("xmlns:android").is_none());

        let title = find(root, "title");
        assert_eq!(title.text("android:text"), Some("Settings"));
        assert_eq!(title.color("textColor"), Some(0xFF6200EE));
        assert_eq!(title.text("tools:text"), Some("Sample"));
    }

    #[test]
    fn inflate_reports_unresolved_attributes() {
        let xml = r#"<LinearLayout
            android:background="@color/missing"
            android:textColor="?attr/missing"
            android:padding="@dimen/pad"/>"#;
        let resources = sample_resources();
        let result = inflate(xml, &resources, &Theme::new(), InflateOptions::default());
        assert_eq!(result.unresolved_count(), 2);
        assert_eq!(result.issues[0].attribute, "android:background");
        assert_eq!(result.issues[0].raw, "@color/missing");
        assert!(matches!(
            result.issues[0].problem,
            Unresolved::MissingResource { .. }
        ));
        assert!(matches!(
            result.issues[1].problem,
            Unresolved::MissingThemeAttribute { .. }
        ));
        // The good attribute still resolved.
        let root = result.root.as_ref().expect("root");
        assert!(root.dimension("padding").is_some());
        assert_eq!(
            result.summary(),
            "1 view, 2 unresolved attributes, 0 XML issues"
        );
    }

    #[test]
    fn inflate_can_keep_namespace_attributes() {
        let options = InflateOptions {
            keep_namespace_attributes: true,
            ..InflateOptions::default()
        };
        let result = inflate(LAYOUT, &sample_resources(), &sample_theme(), options);
        let root = result.root.expect("root");
        assert!(root.attribute("xmlns:android").is_some());
        assert!(root.attribute("xmlns:tools").is_some());
    }

    #[test]
    fn inflate_malformed_xml_never_panics() {
        let resources = sample_resources();
        let theme = sample_theme();
        let inputs = [
            "",
            "<",
            "<LinearLayout",
            "<LinearLayout>",
            "</LinearLayout>",
            "<a><b></a>",
            "<!--",
            "<![CDATA[",
            "<?xml",
            "<>",
            "</>",
            "<a b='c>",
            "<a b=c />",
            "<a xmlns:android='x' android:id='@+id/x' />",
            "<a><b><c><d>text</d></c></b></a>",
            "\u{0}<a/>",
        ];
        for input in inputs {
            let result = inflate(input, &resources, &theme, InflateOptions::default());
            let _ = result.summary();
            if let Some(root) = &result.root {
                let mut seen = 0;
                root.walk(&mut |_| seen += 1);
                assert_eq!(seen, root.count());
            }
        }
    }

    #[test]
    fn inflated_view_helpers_walk_and_match_local_names() {
        let resources = sample_resources();
        let theme = sample_theme();
        let result = inflate(LAYOUT, &resources, &theme, InflateOptions::default());
        let root = result.root.as_ref().expect("root");
        let mut tags = Vec::new();
        root.walk(&mut |view| tags.push(view.tag.clone()));
        assert_eq!(tags, vec!["LinearLayout", "TextView"]);
        assert_eq!(root.count(), 2);
        assert_eq!(root.raw("padding"), Some("@dimen/pad"));
        assert!(root.attribute("android:missing").is_none());
        assert!(result.find_by_id("title").is_some());
        assert!(result.find_by_id("nope").is_none());
    }

    #[test]
    fn duplicate_ids_keep_the_first_view() {
        let xml = r#"<LinearLayout>
            <TextView android:id="@+id/same"/>
            <Button android:id="@+id/same"/>
        </LinearLayout>"#;
        let result = inflate(
            xml,
            &ResourceTable::new(),
            &Theme::new(),
            InflateOptions::default(),
        );
        assert_eq!(result.find_by_id("same").map(|view| view.tag.as_str()), Some("TextView"));
    }
}
