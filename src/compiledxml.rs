//! Android compiled XML (binary XML / AXML) decoding for the packaged-XML
//! preview (catalog RS-339).
//!
//! `aapt2` compiles every XML resource in an APK - layouts, menus, drawables,
//! the manifest - into one binary container. This module turns such a
//! container back into a readable element tree so the APK inspector can show a
//! packaged entry as text instead of hex.
//!
//! # Format
//!
//! A compiled XML file is a little-endian chunk stream. Every chunk starts
//! with the same eight-byte header:
//!
//! ```text
//! u16 type        chunk kind, RES_XML (0x0003) for the file itself
//! u16 headerSize  bytes from the chunk start to its payload
//! u32 size        total chunk size, header included
//! ```
//!
//! The file header is followed by child chunks:
//!
//! - `0x0001` **string pool** - every tag name, namespace URI and string value,
//!   stored as an offset table plus UTF-8 or UTF-16 text.
//! - `0x0180` **resource map** - one `u32` resource id per string-pool index,
//!   so `layout_width` can also be reported as `0x010100f4`.
//! - `0x0100` / `0x0101` **start / end namespace** - prefix and URI indices.
//! - `0x0102` **start element** - line number, namespace/name indices and the
//!   attribute table.
//! - `0x0103` **end element** and `0x0104` **CDATA** (text).
//!
//! A start-element record begins with the 16-byte node header
//! (`type`, `headerSize`, `size`, `lineNumber`, `comment`) followed by the
//! namespace and name as `u32` string indices, then `attributeStart`,
//! `attributeSize` and `attributeCount` as `u16`s. Attributes begin at
//! `record + 16 + attributeStart`; each is 20 bytes: namespace, name and raw
//! value as `u32` indices plus a typed value (`size u16`, `res0 u8`,
//! `type u8`, `data u32`).
//!
//! APK entries are untrusted input, so the decoder is deliberately lenient:
//! every read is bounds-checked, corrupt chunks end the walk, and no input is
//! able to panic the parser.

use std::fmt;

/// Top-level chunk of a compiled XML file.
pub const RES_XML_TYPE: u16 = 0x0003;
/// String pool chunk: names, namespace URIs and string values.
pub const RES_STRING_POOL_TYPE: u16 = 0x0001;
/// Start of a namespace declaration.
pub const RES_XML_START_NAMESPACE_TYPE: u16 = 0x0100;
/// End of a namespace declaration.
pub const RES_XML_END_NAMESPACE_TYPE: u16 = 0x0101;
/// Start-element record.
pub const RES_XML_START_ELEMENT_TYPE: u16 = 0x0102;
/// End-element record.
pub const RES_XML_END_ELEMENT_TYPE: u16 = 0x0103;
/// Character data (text) record.
pub const RES_XML_CDATA_TYPE: u16 = 0x0104;
/// Resource id map: one id per string-pool index.
pub const RES_XML_RESOURCE_MAP_TYPE: u16 = 0x0180;

/// `Res_value` type: no value.
pub const TYPE_NULL: u8 = 0x00;
/// `Res_value` type: reference to a resource.
pub const TYPE_REFERENCE: u8 = 0x01;
/// `Res_value` type: reference to a theme attribute.
pub const TYPE_ATTRIBUTE: u8 = 0x02;
/// `Res_value` type: string-pool index.
pub const TYPE_STRING: u8 = 0x03;
/// `Res_value` type: IEEE-754 single precision float.
pub const TYPE_FLOAT: u8 = 0x04;
/// `Res_value` type: dimension (value plus unit).
pub const TYPE_DIMENSION: u8 = 0x05;
/// `Res_value` type: fraction (value plus base).
pub const TYPE_FRACTION: u8 = 0x06;
/// `Res_value` type: decimal integer.
pub const TYPE_INT_DEC: u8 = 0x10;
/// `Res_value` type: hexadecimal integer.
pub const TYPE_INT_HEX: u8 = 0x11;
/// `Res_value` type: boolean.
pub const TYPE_INT_BOOLEAN: u8 = 0x12;
/// `Res_value` type: ARGB color with 8 bits per channel.
pub const TYPE_INT_COLOR_ARGB8: u8 = 0x1c;
/// `Res_value` type: RGB color with 8 bits per channel.
pub const TYPE_INT_COLOR_RGB8: u8 = 0x1d;
/// `Res_value` type: ARGB color with 4 bits per channel.
pub const TYPE_INT_COLOR_ARGB4: u8 = 0x1e;
/// `Res_value` type: RGB color with 4 bits per channel.
pub const TYPE_INT_COLOR_RGB4: u8 = 0x1f;

/// String-pool flag: strings are stored as UTF-8 instead of UTF-16.
const STRING_POOL_UTF8: u32 = 0x0000_0100;
/// String index meaning "none".
const NO_INDEX: u32 = 0xffff_ffff;
/// Smallest attribute record (`ns`, `name`, `rawValue`, `Res_value`).
const ATTRIBUTE_MIN_SIZE: usize = 20;
/// Cap on namespace and element nesting kept in memory.
const MAX_DEPTH: usize = 1024;

/// A namespace declaration found in the file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Namespace {
    /// Prefix bound to the URI (`android`, `tools`, ...), possibly empty.
    pub prefix: String,
    /// Namespace URI.
    pub uri: String,
}

/// One attribute of an element with its typed value.
#[derive(Debug, Clone, PartialEq)]
pub struct Attribute {
    /// Local attribute name.
    pub name: String,
    /// Namespace URI the attribute belongs to.
    pub namespace: Option<String>,
    /// Prefix bound to [`namespace`](Self::namespace) at decode time.
    pub prefix: Option<String>,
    /// Resource id from the resource map (`0x010100f4` for `layout_width`).
    pub resource_id: Option<u32>,
    /// The raw string value when the compiler kept one.
    pub raw_value: Option<String>,
    /// The typed value.
    pub value: Value,
}

/// Unit of a [`Value::Dimension`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DimensionUnit {
    /// Pixels.
    Px,
    /// Density-independent pixels.
    Dp,
    /// Scale-independent pixels.
    Sp,
    /// Points.
    Pt,
    /// Inches.
    In,
    /// Millimetres.
    Mm,
}

impl DimensionUnit {
    /// Suffix used when printing the unit (`px`, `dp`, `sp`, ...).
    pub fn suffix(self) -> &'static str {
        match self {
            DimensionUnit::Px => "px",
            DimensionUnit::Dp => "dp",
            DimensionUnit::Sp => "sp",
            DimensionUnit::Pt => "pt",
            DimensionUnit::In => "in",
            DimensionUnit::Mm => "mm",
        }
    }

    fn from_code(code: u32) -> Option<Self> {
        match code {
            0 => Some(DimensionUnit::Px),
            1 => Some(DimensionUnit::Dp),
            2 => Some(DimensionUnit::Sp),
            3 => Some(DimensionUnit::Pt),
            4 => Some(DimensionUnit::In),
            5 => Some(DimensionUnit::Mm),
            _ => None,
        }
    }
}

/// A typed attribute value decoded from `Res_value`.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    /// No value.
    Null,
    /// String-pool entry.
    String(String),
    /// Resource reference (`@...`).
    Reference(u32),
    /// Theme attribute reference (`?...`).
    Attribute(u32),
    /// Decimal integer.
    Integer(i32),
    /// Hexadecimal integer.
    Hex(u32),
    /// Boolean.
    Boolean(bool),
    /// Single precision float.
    Float(f32),
    /// Dimension with its unit.
    Dimension(f32, DimensionUnit),
    /// Fraction; the flag is true for parent-relative (`%p`) values.
    Fraction(f32, bool),
    /// ARGB color.
    Color(u32),
    /// A type this decoder does not interpret, kept verbatim.
    Raw {
        /// `Res_value` type byte.
        data_type: u8,
        /// Raw `Res_value` data word.
        data: u32,
    },
}

impl Value {
    /// How `aapt2` would print this value: `@0x7f010001`, `16dp`, `#ff336699`.
    pub fn render(&self) -> String {
        match self {
            Value::Null => String::new(),
            Value::String(text) => text.clone(),
            Value::Reference(id) => format!("@0x{id:08x}"),
            Value::Attribute(id) => format!("?0x{id:08x}"),
            Value::Integer(number) => number.to_string(),
            Value::Hex(number) => format!("0x{number:x}"),
            Value::Boolean(flag) => flag.to_string(),
            Value::Float(number) => format_number(*number),
            Value::Dimension(number, unit) => {
                format!("{}{}", format_number(*number), unit.suffix())
            }
            Value::Fraction(number, parent) => format!(
                "{}{}",
                format_number(number * 100.0),
                if *parent { "%p" } else { "%" }
            ),
            Value::Color(argb) => format!("#{argb:08x}"),
            Value::Raw { data_type, data } => {
                format!("<type 0x{data_type:02x}: 0x{data:08x}>")
            }
        }
    }
}

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.render())
    }
}

/// One decoded element, with its attribute list, text and children.
#[derive(Debug, Clone, PartialEq)]
pub struct Element {
    /// Local tag name.
    pub name: String,
    /// Namespace URI the tag belongs to.
    pub namespace: Option<String>,
    /// Prefix bound to [`namespace`](Self::namespace) at decode time.
    pub prefix: Option<String>,
    /// Source line recorded by `aapt2` (0 when absent).
    pub line: u32,
    /// Attributes in source order.
    pub attributes: Vec<Attribute>,
    /// Text collected from CDATA records directly inside this element.
    pub text: String,
    /// Nested elements in document order.
    pub children: Vec<Element>,
}

impl Element {
    /// First attribute whose local name equals `name`.
    pub fn attribute(&self, name: &str) -> Option<&Attribute> {
        self.attributes.iter().find(|attribute| attribute.name == name)
    }

    /// First child element whose local name equals `name`.
    pub fn child(&self, name: &str) -> Option<&Element> {
        self.children.iter().find(|child| child.name == name)
    }
}

/// A decoded compiled XML file.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct XmlDocument {
    /// String pool in index order.
    pub strings: Vec<String>,
    /// Resource ids indexed by string-pool index (0 when unmapped).
    pub resource_map: Vec<u32>,
    /// Namespace declarations found in the file.
    pub namespaces: Vec<Namespace>,
    /// Top-level elements in document order.
    pub roots: Vec<Element>,
}

impl XmlDocument {
    /// First top-level element, usually the single document root.
    pub fn root(&self) -> Option<&Element> {
        self.roots.first()
    }

    /// String-pool entry by index.
    pub fn string(&self, index: u32) -> Option<&str> {
        pool_string(&self.strings, index)
    }

    /// Render the document as indented, human-readable XML.
    ///
    /// Namespace declarations collected from the file are emitted on the
    /// first root element so the result is self-contained.
    pub fn to_xml(&self) -> String {
        let mut out = String::new();
        for (index, root) in self.roots.iter().enumerate() {
            let namespaces = if index == 0 { &self.namespaces[..] } else { &[] };
            render_element(root, namespaces, &mut out);
        }
        out
    }
}

/// Why a byte slice could not be read as compiled XML.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XmlError {
    /// Byte offset where decoding stopped.
    pub offset: usize,
    /// What went wrong.
    pub message: String,
}

impl XmlError {
    fn new(offset: usize, message: impl Into<String>) -> Self {
        XmlError {
            offset,
            message: message.into(),
        }
    }
}

impl fmt::Display for XmlError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "compiled XML at byte {}: {}",
            self.offset, self.message
        )
    }
}

impl std::error::Error for XmlError {}

/// Whether `bytes` starts with the header of an Android compiled XML file.
pub fn is_binary_xml(bytes: &[u8]) -> bool {
    read_u16(bytes, 0) == Some(RES_XML_TYPE)
        && read_u16(bytes, 2).is_some_and(|header| header >= 8)
        && read_u32(bytes, 4).is_some_and(|size| size >= 8)
}

/// Decode a compiled XML file into its element tree.
///
/// Returns an error only when `bytes` is not compiled XML at all. A file with
/// a valid header is decoded as far as its chunks are readable: truncated or
/// corrupt chunks end the walk and whatever was decoded is returned.
pub fn parse(bytes: &[u8]) -> Result<XmlDocument, XmlError> {
    if !is_binary_xml(bytes) {
        return Err(XmlError::new(0, "missing RES_XML file header"));
    }
    let mut document = XmlDocument::default();
    let mut stack: Vec<Element> = Vec::new();
    let mut active_namespaces: Vec<(String, String)> = Vec::new();
    let mut skipped_depth = 0usize;
    let mut at = 8usize;
    while at < bytes.len() {
        let Some(chunk) = chunk_at(bytes, at) else {
            break;
        };
        let end = at.saturating_add(chunk.size).min(bytes.len());
        match chunk.kind {
            RES_STRING_POOL_TYPE => {
                document.strings = parse_string_pool(bytes, at, chunk.header, chunk.size);
            }
            RES_XML_RESOURCE_MAP_TYPE => {
                document.resource_map = parse_resource_map(bytes, at, chunk.header, end);
            }
            RES_XML_START_NAMESPACE_TYPE => {
                let prefix = pool_string(
                    &document.strings,
                    read_u32(bytes, at + 16).unwrap_or(NO_INDEX),
                )
                .unwrap_or_default()
                .to_string();
                let uri = pool_string(
                    &document.strings,
                    read_u32(bytes, at + 20).unwrap_or(NO_INDEX),
                )
                .unwrap_or_default()
                .to_string();
                if !uri.is_empty() {
                    let known = document
                        .namespaces
                        .iter()
                        .any(|namespace| namespace.prefix == prefix && namespace.uri == uri);
                    if !known && document.namespaces.len() < MAX_DEPTH {
                        document.namespaces.push(Namespace {
                            prefix: prefix.clone(),
                            uri: uri.clone(),
                        });
                    }
                    if active_namespaces.len() < MAX_DEPTH {
                        active_namespaces.push((prefix, uri));
                    }
                }
            }
            RES_XML_END_NAMESPACE_TYPE => {
                active_namespaces.pop();
            }
            RES_XML_START_ELEMENT_TYPE => {
                if skipped_depth > 0 {
                    skipped_depth += 1;
                } else if stack.len() >= MAX_DEPTH {
                    skipped_depth = 1;
                } else {
                    stack.push(parse_start_element(
                        bytes,
                        at,
                        &chunk,
                        &document.strings,
                        &document.resource_map,
                        &active_namespaces,
                    ));
                }
            }
            RES_XML_END_ELEMENT_TYPE => {
                if skipped_depth > 0 {
                    skipped_depth -= 1;
                } else if let Some(element) = stack.pop() {
                    match stack.last_mut() {
                        Some(parent) => parent.children.push(element),
                        None => document.roots.push(element),
                    }
                }
            }
            RES_XML_CDATA_TYPE => {
                if let Some(element) = stack.last_mut() {
                    let data_index = read_u32(bytes, at + 16).unwrap_or(NO_INDEX);
                    let text = match pool_string(&document.strings, data_index) {
                        Some(text) => text.to_string(),
                        None => parse_value(bytes, at + 20, &document.strings).render(),
                    };
                    element.text.push_str(&text);
                }
            }
            _ => {}
        }
        at = match at.checked_add(chunk.size) {
            Some(next) if next > at => next,
            _ => break,
        };
    }
    // A truncated file may end inside open elements; keep them as a tree.
    while let Some(element) = stack.pop() {
        match stack.last_mut() {
            Some(parent) => parent.children.push(element),
            None => document.roots.push(element),
        }
    }
    Ok(document)
}

// -- chunks ---------------------------------------------------------------

struct Chunk {
    kind: u16,
    header: usize,
    size: usize,
}

fn chunk_at(bytes: &[u8], at: usize) -> Option<Chunk> {
    let kind = read_u16(bytes, at)?;
    let header = read_u16(bytes, at + 2)? as usize;
    let size = read_u32(bytes, at + 4)? as usize;
    // A zero or short size would either loop forever or re-read the header.
    if header < 8 || size < header {
        return None;
    }
    Some(Chunk { kind, header, size })
}

fn parse_string_pool(bytes: &[u8], start: usize, header: usize, size: usize) -> Vec<String> {
    let end = start.saturating_add(size).min(bytes.len());
    let count = read_u32(bytes, start + 8).unwrap_or(0) as usize;
    let flags = read_u32(bytes, start + 16).unwrap_or(0);
    let strings_start = read_u32(bytes, start + 20).unwrap_or(0) as usize;
    let offsets_at = start.saturating_add(header);
    // Never trust the declared count: it must fit in the chunk.
    let count = count.min(end.saturating_sub(offsets_at) / 4);
    let utf8 = flags & STRING_POOL_UTF8 != 0;
    let mut strings = Vec::new();
    for index in 0..count {
        let Some(offset) = read_u32(bytes, offsets_at + index * 4) else {
            break;
        };
        let Some(at) = start
            .checked_add(strings_start)
            .and_then(|base| base.checked_add(offset as usize))
        else {
            strings.push(String::new());
            continue;
        };
        if at >= end {
            // Keep the slot: attribute indices refer to pool positions.
            strings.push(String::new());
            continue;
        }
        strings.push(if utf8 {
            decode_utf8(bytes, at, end)
        } else {
            decode_utf16(bytes, at, end)
        });
    }
    strings
}

fn parse_resource_map(bytes: &[u8], start: usize, header: usize, end: usize) -> Vec<u32> {
    let mut ids = Vec::new();
    let mut at = start.saturating_add(header);
    while at + 4 <= end {
        let Some(id) = read_u32(bytes, at) else {
            break;
        };
        ids.push(id);
        at += 4;
    }
    ids
}

// -- elements -------------------------------------------------------------

fn parse_start_element(
    bytes: &[u8],
    at: usize,
    chunk: &Chunk,
    strings: &[String],
    resource_map: &[u32],
    namespaces: &[(String, String)],
) -> Element {
    let end = at.saturating_add(chunk.size).min(bytes.len());
    let line = read_u32(bytes, at + 8).unwrap_or(0);
    let namespace_index = read_u32(bytes, at + 16).unwrap_or(NO_INDEX);
    let name_index = read_u32(bytes, at + 20).unwrap_or(NO_INDEX);
    let attribute_start = read_u16(bytes, at + 24).unwrap_or(20) as usize;
    let attribute_size = read_u16(bytes, at + 26).unwrap_or(20) as usize;
    let attribute_count = read_u16(bytes, at + 28).unwrap_or(0) as usize;
    let (prefix, namespace) = resolve_namespace(namespaces, strings, namespace_index);

    let mut attributes = Vec::new();
    if attribute_size >= ATTRIBUTE_MIN_SIZE {
        let attributes_at = at.saturating_add(16).saturating_add(attribute_start);
        for index in 0..attribute_count {
            let Some(offset) = index
                .checked_mul(attribute_size)
                .and_then(|delta| attributes_at.checked_add(delta))
            else {
                break;
            };
            if offset.saturating_add(ATTRIBUTE_MIN_SIZE) > end {
                break;
            }
            let Some(attribute) =
                parse_attribute(bytes, offset, strings, resource_map, namespaces)
            else {
                break;
            };
            attributes.push(attribute);
        }
    }

    Element {
        name: pool_string(strings, name_index)
            .unwrap_or_default()
            .to_string(),
        namespace,
        prefix,
        line,
        attributes,
        text: String::new(),
        children: Vec::new(),
    }
}

fn parse_attribute(
    bytes: &[u8],
    at: usize,
    strings: &[String],
    resource_map: &[u32],
    namespaces: &[(String, String)],
) -> Option<Attribute> {
    let namespace_index = read_u32(bytes, at)?;
    let name_index = read_u32(bytes, at + 4)?;
    let raw_index = read_u32(bytes, at + 8)?;
    let value = parse_value(bytes, at + 12, strings);
    let (prefix, namespace) = resolve_namespace(namespaces, strings, namespace_index);
    Some(Attribute {
        name: pool_string(strings, name_index)
            .unwrap_or_default()
            .to_string(),
        namespace,
        prefix,
        resource_id: resource_map
            .get(name_index as usize)
            .copied()
            .filter(|id| *id != 0),
        raw_value: pool_string(strings, raw_index).map(str::to_string),
        value,
    })
}

fn resolve_namespace(
    namespaces: &[(String, String)],
    strings: &[String],
    index: u32,
) -> (Option<String>, Option<String>) {
    let Some(uri) = pool_string(strings, index) else {
        return (None, None);
    };
    if uri.is_empty() {
        return (None, None);
    }
    let prefix = namespaces
        .iter()
        .rev()
        .find(|(_, bound)| bound == uri)
        .map(|(prefix, _)| prefix.clone())
        .filter(|prefix| !prefix.is_empty());
    (prefix, Some(uri.to_string()))
}

// -- values ---------------------------------------------------------------

fn parse_value(bytes: &[u8], at: usize, strings: &[String]) -> Value {
    let Some(data_type) = bytes.get(at + 3).copied() else {
        return Value::Null;
    };
    let Some(data) = read_u32(bytes, at + 4) else {
        return Value::Null;
    };
    match data_type {
        TYPE_NULL => Value::Null,
        TYPE_STRING => match strings.get(data as usize) {
            Some(text) => Value::String(text.clone()),
            None => Value::String(String::new()),
        },
        TYPE_REFERENCE => Value::Reference(data),
        0x07 => Value::Reference(data), // TYPE_DYNAMIC_REFERENCE
        TYPE_ATTRIBUTE => Value::Attribute(data),
        0x08 => Value::Attribute(data), // TYPE_DYNAMIC_ATTRIBUTE
        TYPE_FLOAT => Value::Float(f32::from_bits(data)),
        TYPE_DIMENSION => match DimensionUnit::from_code(data & 0xf) {
            Some(unit) => Value::Dimension(complex_to_float(data), unit),
            None => Value::Raw { data_type, data },
        },
        TYPE_FRACTION => Value::Fraction(complex_to_float(data), data & 0xf == 1),
        TYPE_INT_DEC => Value::Integer(data as i32),
        TYPE_INT_HEX => Value::Hex(data),
        TYPE_INT_BOOLEAN => Value::Boolean(data != 0),
        TYPE_INT_COLOR_ARGB8
        | TYPE_INT_COLOR_RGB8
        | TYPE_INT_COLOR_ARGB4
        | TYPE_INT_COLOR_RGB4 => Value::Color(data),
        _ => Value::Raw { data_type, data },
    }
}

/// Decode the mantissa/radix packing shared by dimensions and fractions.
fn complex_to_float(data: u32) -> f32 {
    const RADIX_MULTIPLIERS: [f32; 4] = [
        1.0 / (1 << 8) as f32,
        1.0 / (1 << 15) as f32,
        1.0 / (1 << 23) as f32,
        1.0 / (1u64 << 31) as f32,
    ];
    let mantissa = (data >> 8) & 0x00ff_ffff;
    let radix = ((data >> 4) & 0x3) as usize;
    mantissa as f32 * RADIX_MULTIPLIERS[radix]
}

fn format_number(value: f32) -> String {
    if value.is_finite() && value == value.trunc() && value.abs() < 9_007_199_254_740_992.0 {
        format!("{}", value as i64)
    } else {
        format!("{value}")
    }
}

// -- rendering ------------------------------------------------------------

fn render_element(root: &Element, namespaces: &[Namespace], out: &mut String) {
    enum Step<'a> {
        Open(&'a Element, usize),
        Close(&'a Element, usize),
        Text(&'a str, usize),
    }
    let mut stack = vec![Step::Open(root, 0)];
    while let Some(step) = stack.pop() {
        match step {
            Step::Open(element, depth) => {
                indent(out, depth);
                out.push('<');
                push_qualified(out, element.prefix.as_deref(), &element.name);
                if depth == 0 {
                    for namespace in namespaces {
                        out.push_str(" xmlns:");
                        out.push_str(&namespace.prefix);
                        out.push_str("=\"");
                        out.push_str(&escape_attribute(&namespace.uri));
                        out.push('"');
                    }
                }
                for attribute in &element.attributes {
                    out.push(' ');
                    push_qualified(out, attribute.prefix.as_deref(), &attribute.name);
                    out.push_str("=\"");
                    out.push_str(&escape_attribute(&attribute.value.render()));
                    out.push('"');
                }
                if element.text.is_empty() && element.children.is_empty() {
                    out.push_str(" />\n");
                    continue;
                }
                out.push_str(">\n");
                stack.push(Step::Close(element, depth));
                for child in element.children.iter().rev() {
                    stack.push(Step::Open(child, depth + 1));
                }
                if !element.text.is_empty() {
                    stack.push(Step::Text(&element.text, depth + 1));
                }
            }
            Step::Close(element, depth) => {
                indent(out, depth);
                out.push_str("</");
                push_qualified(out, element.prefix.as_deref(), &element.name);
                out.push_str(">\n");
            }
            Step::Text(text, depth) => {
                indent(out, depth);
                out.push_str(&escape_text(text));
                out.push('\n');
            }
        }
    }
}

fn push_qualified(out: &mut String, prefix: Option<&str>, name: &str) {
    if let Some(prefix) = prefix {
        out.push_str(prefix);
        out.push(':');
    }
    out.push_str(name);
}

fn indent(out: &mut String, depth: usize) {
    for _ in 0..depth {
        out.push_str("    ");
    }
}

fn escape_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(character),
        }
    }
    out
}

fn escape_attribute(text: &str) -> String {
    let mut out = escape_text(text);
    out = out.replace('"', "&quot;");
    out
}

// -- byte helpers ---------------------------------------------------------

fn read_u16(bytes: &[u8], at: usize) -> Option<u16> {
    let pair = bytes.get(at..at.checked_add(2)?)?;
    Some(u16::from_le_bytes([pair[0], pair[1]]))
}

fn read_u32(bytes: &[u8], at: usize) -> Option<u32> {
    let word = bytes.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes([word[0], word[1], word[2], word[3]]))
}

fn pool_string(strings: &[String], index: u32) -> Option<&str> {
    if index == NO_INDEX {
        return None;
    }
    strings.get(index as usize).map(String::as_str)
}

fn decode_utf16(bytes: &[u8], at: usize, end: usize) -> String {
    let Some(first) = read_u16(bytes, at) else {
        return String::new();
    };
    let mut pos = at + 2;
    let length = if first & 0x8000 != 0 {
        let Some(low) = read_u16(bytes, pos) else {
            return String::new();
        };
        pos += 2;
        (((first & 0x7fff) as usize) << 16) | low as usize
    } else {
        first as usize
    };
    let available = end.saturating_sub(pos) / 2;
    let mut units = Vec::with_capacity(length.min(available));
    for _ in 0..length.min(available) {
        let Some(unit) = read_u16(bytes, pos) else {
            break;
        };
        units.push(unit);
        pos += 2;
    }
    String::from_utf16_lossy(&units)
}

fn decode_utf8(bytes: &[u8], at: usize, end: usize) -> String {
    let mut pos = at;
    let Some(_utf16_length) = read_length8(bytes, &mut pos, end) else {
        return String::new();
    };
    let Some(byte_length) = read_length8(bytes, &mut pos, end) else {
        return String::new();
    };
    let stop = pos.saturating_add(byte_length).min(end).min(bytes.len());
    match bytes.get(pos..stop) {
        Some(slice) => String::from_utf8_lossy(slice).into_owned(),
        None => String::new(),
    }
}

/// Read the one- or two-byte length prefix of a UTF-8 pool string.
fn read_length8(bytes: &[u8], pos: &mut usize, end: usize) -> Option<usize> {
    if *pos >= end {
        return None;
    }
    let first = *bytes.get(*pos)? as usize;
    *pos += 1;
    if first & 0x80 == 0 {
        return Some(first);
    }
    if *pos >= end {
        return None;
    }
    let second = *bytes.get(*pos)? as usize;
    *pos += 1;
    Some(((first & 0x7f) << 8) | second)
}

#[cfg(test)]
mod tests {
    use super::*;

    // -- fixture builders -------------------------------------------------

    fn put_u16(out: &mut Vec<u8>, value: u16) {
        out.extend_from_slice(&value.to_le_bytes());
    }

    fn put_u32(out: &mut Vec<u8>, value: u32) {
        out.extend_from_slice(&value.to_le_bytes());
    }

    fn chunk(kind: u16, header_size: u16, payload: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        put_u16(&mut out, kind);
        put_u16(&mut out, header_size);
        put_u32(&mut out, (8 + payload.len()) as u32);
        out.extend_from_slice(payload);
        out
    }

    fn pool_utf16(strings: &[&str]) -> Vec<u8> {
        let mut data = Vec::new();
        let mut offsets = Vec::new();
        for text in strings {
            offsets.push(data.len() as u32);
            let units: Vec<u16> = text.encode_utf16().collect();
            put_u16(&mut data, units.len() as u16);
            for unit in units {
                put_u16(&mut data, unit);
            }
            put_u16(&mut data, 0);
        }
        let header_size = 28usize;
        let strings_start = header_size + offsets.len() * 4;
        let mut payload = Vec::new();
        put_u32(&mut payload, offsets.len() as u32);
        put_u32(&mut payload, 0);
        put_u32(&mut payload, 0);
        put_u32(&mut payload, strings_start as u32);
        put_u32(&mut payload, 0);
        for offset in offsets {
            put_u32(&mut payload, offset);
        }
        payload.extend_from_slice(&data);
        chunk(RES_STRING_POOL_TYPE, header_size as u16, &payload)
    }

    fn pool_utf8(strings: &[&str]) -> Vec<u8> {
        let mut data = Vec::new();
        let mut offsets = Vec::new();
        for text in strings {
            offsets.push(data.len() as u32);
            let units = text.encode_utf16().count();
            let bytes = text.as_bytes();
            for length in [units, bytes.len()] {
                if length < 0x80 {
                    data.push(length as u8);
                } else {
                    data.push(0x80 | ((length >> 8) as u8));
                    data.push(length as u8);
                }
            }
            data.extend_from_slice(bytes);
            data.push(0);
        }
        let header_size = 28usize;
        let strings_start = header_size + offsets.len() * 4;
        let mut payload = Vec::new();
        put_u32(&mut payload, offsets.len() as u32);
        put_u32(&mut payload, 0);
        put_u32(&mut payload, STRING_POOL_UTF8);
        put_u32(&mut payload, strings_start as u32);
        put_u32(&mut payload, 0);
        for offset in offsets {
            put_u32(&mut payload, offset);
        }
        payload.extend_from_slice(&data);
        chunk(RES_STRING_POOL_TYPE, header_size as u16, &payload)
    }

    fn resource_map(ids: &[u32]) -> Vec<u8> {
        let mut payload = Vec::new();
        for id in ids {
            put_u32(&mut payload, *id);
        }
        chunk(RES_XML_RESOURCE_MAP_TYPE, 8, &payload)
    }

    fn namespace_chunk(kind: u16, prefix: u32, uri: u32) -> Vec<u8> {
        let mut payload = Vec::new();
        put_u32(&mut payload, 1);
        put_u32(&mut payload, NO_INDEX);
        put_u32(&mut payload, prefix);
        put_u32(&mut payload, uri);
        chunk(kind, 16, &payload)
    }

    fn start_element(name: u32, namespace: u32, attributes: &[Vec<u8>]) -> Vec<u8> {
        let mut payload = Vec::new();
        put_u32(&mut payload, 7);
        put_u32(&mut payload, NO_INDEX);
        put_u32(&mut payload, namespace);
        put_u32(&mut payload, name);
        put_u16(&mut payload, 20);
        put_u16(&mut payload, 20);
        put_u16(&mut payload, attributes.len() as u16);
        put_u16(&mut payload, 0);
        put_u16(&mut payload, 0);
        put_u16(&mut payload, 0);
        for attribute in attributes {
            payload.extend_from_slice(attribute);
        }
        chunk(RES_XML_START_ELEMENT_TYPE, 16, &payload)
    }

    fn end_element(name: u32, namespace: u32) -> Vec<u8> {
        let mut payload = Vec::new();
        put_u32(&mut payload, 9);
        put_u32(&mut payload, NO_INDEX);
        put_u32(&mut payload, namespace);
        put_u32(&mut payload, name);
        chunk(RES_XML_END_ELEMENT_TYPE, 16, &payload)
    }

    fn attribute(namespace: u32, name: u32, raw: u32, data_type: u8, data: u32) -> Vec<u8> {
        let mut out = Vec::new();
        put_u32(&mut out, namespace);
        put_u32(&mut out, name);
        put_u32(&mut out, raw);
        put_u16(&mut out, 8);
        out.push(0);
        out.push(data_type);
        put_u32(&mut out, data);
        out
    }

    fn cdata(text: u32) -> Vec<u8> {
        let mut payload = Vec::new();
        put_u32(&mut payload, 11);
        put_u32(&mut payload, NO_INDEX);
        put_u32(&mut payload, text);
        put_u16(&mut payload, 8);
        payload.push(0);
        payload.push(TYPE_NULL);
        put_u32(&mut payload, 0);
        chunk(RES_XML_CDATA_TYPE, 16, &payload)
    }

    fn document(children: &[Vec<u8>]) -> Vec<u8> {
        let mut payload = Vec::new();
        for child in children {
            payload.extend_from_slice(child);
        }
        chunk(RES_XML_TYPE, 8, &payload)
    }

    const ANDROID_URI: &str = "http://schemas.android.com/apk/res/android";
    const TOOLS_URI: &str = "http://schemas.android.com/tools";

    /// Strings shared by the sample documents.
    fn sample_strings() -> Vec<&'static str> {
        vec![
            "android",    // 0
            ANDROID_URI,  // 1
            "LinearLayout", // 2
            "layout_width", // 3
            "match_parent", // 4
            "orientation",  // 5
            "vertical",   // 6
            "TextView",   // 7
            "text",       // 8
            "Hello",      // 9
            "gravity",    // 10
            "tools",      // 11
            TOOLS_URI,    // 12
            "showIn",     // 13
            "true",       // 14
        ]
    }

    fn sample_resource_map() -> Vec<u32> {
        let mut ids = vec![0u32; 16];
        ids[3] = 0x0101_00f4; // layout_width
        ids[5] = 0x0101_00c4; // orientation
        ids[8] = 0x0101_014f; // text
        ids[10] = 0x0101_00af; // gravity
        ids[13] = 0x0101_0000; // tools:showIn
        ids
    }

    fn sample_document() -> Vec<u8> {
        let strings = sample_strings();
        document(&[
            pool_utf16(&strings),
            resource_map(&sample_resource_map()),
            namespace_chunk(RES_XML_START_NAMESPACE_TYPE, 0, 1),
            namespace_chunk(RES_XML_START_NAMESPACE_TYPE, 11, 12),
            start_element(
                2,
                NO_INDEX,
                &[
                    attribute(1, 3, 4, TYPE_STRING, 4),
                    attribute(1, 5, 6, TYPE_STRING, 6),
                ],
            ),
            start_element(
                7,
                NO_INDEX,
                &[
                    attribute(NO_INDEX, 8, NO_INDEX, TYPE_STRING, 9),
                    attribute(NO_INDEX, 10, NO_INDEX, TYPE_INT_DEC, 0x11),
                    attribute(12, 13, 14, TYPE_STRING, 14),
                ],
            ),
            cdata(9),
            end_element(7, NO_INDEX),
            end_element(2, NO_INDEX),
            namespace_chunk(RES_XML_END_NAMESPACE_TYPE, 11, 12),
            namespace_chunk(RES_XML_END_NAMESPACE_TYPE, 0, 1),
        ])
    }

    // -- tests ------------------------------------------------------------

    #[test]
    fn is_binary_xml_checks_the_file_header() {
        assert!(is_binary_xml(&document(&[])));
        assert!(is_binary_xml(&[0x03, 0x00, 0x08, 0x00, 0x08, 0x00, 0x00, 0x00]));
        assert!(!is_binary_xml(b"<manifest/>"));
        assert!(!is_binary_xml(&[]));
        assert!(!is_binary_xml(&[0x03, 0x00]));
    }

    #[test]
    fn parses_elements_attributes_and_namespaces() {
        let document = parse(&sample_document()).expect("sample parses");
        assert_eq!(document.strings[2], "LinearLayout");
        assert_eq!(document.resource_map[3], 0x0101_00f4);
        assert_eq!(document.namespaces.len(), 2);
        assert_eq!(document.namespaces[0].prefix, "android");
        assert_eq!(document.namespaces[0].uri, ANDROID_URI);
        assert_eq!(document.namespaces[1].prefix, "tools");

        assert_eq!(document.roots.len(), 1);
        let root = document.root().expect("root");
        assert_eq!(root.name, "LinearLayout");
        assert_eq!(root.line, 7);
        assert_eq!(root.namespace, None);
        assert_eq!(root.attributes.len(), 2);

        let width = &root.attributes[0];
        assert_eq!(width.name, "layout_width");
        assert_eq!(width.namespace.as_deref(), Some(ANDROID_URI));
        assert_eq!(width.prefix.as_deref(), Some("android"));
        assert_eq!(width.resource_id, Some(0x0101_00f4));
        assert_eq!(width.raw_value.as_deref(), Some("match_parent"));
        assert_eq!(width.value, Value::String("match_parent".to_string()));

        assert_eq!(root.children.len(), 1);
        let text_view = &root.children[0];
        assert_eq!(text_view.name, "TextView");
        assert_eq!(text_view.text, "Hello");
        assert_eq!(
            text_view.attribute("text").expect("text").value,
            Value::String("Hello".to_string())
        );
        assert_eq!(
            text_view.attribute("gravity").expect("gravity").value,
            Value::Integer(17)
        );
        let show_in = text_view.attribute("showIn").expect("showIn");
        assert_eq!(show_in.prefix.as_deref(), Some("tools"));
        assert_eq!(show_in.resource_id, Some(0x0101_0000));
    }

    #[test]
    fn renders_the_tree_as_xml() {
        let xml = parse(&sample_document()).expect("sample parses").to_xml();
        assert!(xml.contains("<LinearLayout"));
        assert!(xml.contains(&format!("xmlns:android=\"{ANDROID_URI}\"")));
        assert!(xml.contains(&format!("xmlns:tools=\"{TOOLS_URI}\"")));
        assert!(xml.contains("android:layout_width=\"match_parent\""));
        assert!(xml.contains("android:orientation=\"vertical\""));
        assert!(xml.contains("<TextView"));
        assert!(xml.contains("gravity=\"17\""));
        assert!(xml.contains("tools:showIn=\"true\""));
        assert!(xml.contains("</TextView>"));
        assert!(xml.contains("</LinearLayout>"));
        // The CDATA text appears inside the TextView.
        let text_at = xml.find("Hello").expect("text");
        assert!(text_at > xml.find("<TextView").expect("open"));
        assert!(text_at < xml.find("</TextView>").expect("close"));
    }

    #[test]
    fn self_closing_elements_render_without_an_end_tag() {
        let strings = ["Empty"];
        let bytes = document(&[
            pool_utf16(&strings),
            start_element(0, NO_INDEX, &[]),
            end_element(0, NO_INDEX),
        ]);
        let xml = parse(&bytes).expect("parses").to_xml();
        assert!(xml.contains("<Empty />"));
        assert!(!xml.contains("</Empty>"));
    }

    #[test]
    fn decodes_every_supported_value_type() {
        let strings = ["root", "a", "b", "c", "d", "e", "f", "g", "h", "i"];
        // 16dp: mantissa 16 * 256, radix 0, unit dp(1).
        let dimension = (16 << 8) << 8 | 1;
        // 50%: mantissa 0.5 * 256, radix 0, unit fraction(0).
        let fraction = (128 << 8) | 0;
        let bytes = document(&[
            pool_utf16(&strings),
            start_element(
                0,
                NO_INDEX,
                &[
                    attribute(NO_INDEX, 1, NO_INDEX, TYPE_REFERENCE, 0x7f01_0001),
                    attribute(NO_INDEX, 2, NO_INDEX, TYPE_ATTRIBUTE, 0x0101_0000),
                    attribute(NO_INDEX, 3, NO_INDEX, TYPE_INT_BOOLEAN, 1),
                    attribute(NO_INDEX, 4, NO_INDEX, TYPE_DIMENSION, dimension),
                    attribute(NO_INDEX, 5, NO_INDEX, TYPE_FRACTION, fraction),
                    attribute(NO_INDEX, 6, NO_INDEX, TYPE_INT_COLOR_ARGB8, 0xff33_6699),
                    attribute(NO_INDEX, 7, NO_INDEX, TYPE_FLOAT, 1.5f32.to_bits()),
                    attribute(NO_INDEX, 8, NO_INDEX, TYPE_INT_HEX, 0x10),
                    attribute(NO_INDEX, 9, NO_INDEX, TYPE_NULL, 0),
                ],
            ),
        ]);
        let document = parse(&bytes).expect("parses");
        let root = document.root().expect("root");
        assert_eq!(root.attributes[0].value, Value::Reference(0x7f01_0001));
        assert_eq!(root.attributes[1].value, Value::Attribute(0x0101_0000));
        assert_eq!(root.attributes[2].value, Value::Boolean(true));
        assert_eq!(
            root.attributes[3].value,
            Value::Dimension(16.0, DimensionUnit::Dp)
        );
        assert_eq!(root.attributes[4].value, Value::Fraction(0.5, false));
        assert_eq!(root.attributes[5].value, Value::Color(0xff33_6699));
        assert_eq!(root.attributes[6].value, Value::Float(1.5));
        assert_eq!(root.attributes[7].value, Value::Hex(0x10));
        assert_eq!(root.attributes[8].value, Value::Null);
    }

    #[test]
    fn value_render_matches_aapt_conventions() {
        assert_eq!(Value::Null.render(), "");
        assert_eq!(Value::String("hi".into()).render(), "hi");
        assert_eq!(Value::Reference(0x7f01_0001).render(), "@0x7f010001");
        assert_eq!(Value::Attribute(0x0101_0000).render(), "?0x01010000");
        assert_eq!(Value::Integer(-3).render(), "-3");
        assert_eq!(Value::Hex(0x2a).render(), "0x2a");
        assert_eq!(Value::Boolean(false).render(), "false");
        assert_eq!(Value::Float(1.5).render(), "1.5");
        assert_eq!(
            Value::Dimension(16.0, DimensionUnit::Dp).render(),
            "16dp"
        );
        assert_eq!(Value::Fraction(0.5, false).render(), "50%");
        assert_eq!(Value::Fraction(0.25, true).render(), "25%p");
        assert_eq!(Value::Color(0xff33_6699).render(), "#ff336699");
        assert_eq!(
            Value::Raw {
                data_type: 0x77,
                data: 1
            }
            .render(),
            "<type 0x77: 0x00000001>"
        );
    }

    #[test]
    fn complex_values_decode_each_radix() {
        // 24dp with radix 1: mantissa 24 * 32768.
        let data = (24 * 32768) << 8 | (1 << 4) | 1;
        assert_eq!(complex_to_float(data), 24.0);
        // 12.5sp with radix 0.
        let data = ((12.5f32 * 256.0) as u32) << 8 | 2;
        assert_eq!(complex_to_float(data), 12.5);
    }

    #[test]
    fn parses_utf8_string_pools() {
        let strings = ["android", ANDROID_URI, "View", "id", "my_id"];
        let bytes = document(&[
            pool_utf8(&strings),
            namespace_chunk(RES_XML_START_NAMESPACE_TYPE, 0, 1),
            start_element(2, NO_INDEX, &[attribute(1, 3, 4, TYPE_STRING, 4)]),
            end_element(2, NO_INDEX),
        ]);
        let document = parse(&bytes).expect("parses");
        assert_eq!(document.strings, strings);
        let root = document.root().expect("root");
        assert_eq!(root.name, "View");
        let id = root.attribute("id").expect("id");
        assert_eq!(id.prefix.as_deref(), Some("android"));
        assert_eq!(id.value, Value::String("my_id".into()));
    }

    #[test]
    fn parses_long_utf8_strings_with_two_byte_lengths() {
        let long = "x".repeat(300);
        let bytes = document(&[
            pool_utf8(&[&long]),
            start_element(0, NO_INDEX, &[]),
            end_element(0, NO_INDEX),
        ]);
        let document = parse(&bytes).expect("parses");
        assert_eq!(document.strings, vec![long.clone()]);
        assert_eq!(document.root().expect("root").name, long);
    }

    #[test]
    fn unclosed_elements_still_form_a_tree() {
        let strings = ["Outer", "Inner"];
        let bytes = document(&[
            pool_utf16(&strings),
            start_element(0, NO_INDEX, &[]),
            start_element(1, NO_INDEX, &[]),
        ]);
        let document = parse(&bytes).expect("parses");
        assert_eq!(document.roots.len(), 1);
        let root = document.root().expect("root");
        assert_eq!(root.name, "Outer");
        assert_eq!(root.children.len(), 1);
        assert_eq!(root.children[0].name, "Inner");
    }

    #[test]
    fn stray_end_elements_are_ignored() {
        let strings = ["Lonely"];
        let bytes = document(&[pool_utf16(&strings), end_element(0, NO_INDEX)]);
        let document = parse(&bytes).expect("parses");
        assert!(document.roots.is_empty());
    }

    #[test]
    fn duplicate_namespace_declarations_are_collapsed() {
        let strings = ["android", ANDROID_URI];
        let bytes = document(&[
            pool_utf16(&strings),
            namespace_chunk(RES_XML_START_NAMESPACE_TYPE, 0, 1),
            namespace_chunk(RES_XML_END_NAMESPACE_TYPE, 0, 1),
            namespace_chunk(RES_XML_START_NAMESPACE_TYPE, 0, 1),
        ]);
        let document = parse(&bytes).expect("parses");
        assert_eq!(document.namespaces.len(), 1);
    }

    #[test]
    fn unknown_chunks_are_skipped() {
        let bytes = document(&[
            pool_utf16(&["Root"]),
            chunk(0x7777, 8, &[1, 2, 3, 4]),
            start_element(0, NO_INDEX, &[]),
            end_element(0, NO_INDEX),
        ]);
        let document = parse(&bytes).expect("parses");
        assert_eq!(document.root().expect("root").name, "Root");
    }

    #[test]
    fn rejects_input_that_is_not_compiled_xml() {
        assert!(parse(&[]).is_err());
        assert!(parse(b"<?xml version=\"1.0\"?><manifest/>").is_err());
        assert!(parse(b"\x03\x00").is_err());
        let error = parse(b"hello").expect_err("not xml");
        assert_eq!(error.offset, 0);
        assert!(error.to_string().contains("RES_XML"));
    }

    #[test]
    fn truncated_documents_decode_partially() {
        let full = sample_document();
        for cut in (0..full.len()).step_by(5) {
            let _ = parse(&full[..cut]);
        }
        let document = parse(&full[..full.len() - 8]).expect("header intact");
        // Dropping the trailing namespace records keeps the elements.
        assert_eq!(document.roots.len(), 1);
    }

    #[test]
    fn zero_sized_chunk_stops_the_walk() {
        let mut bytes = document(&[]);
        // Append a bogus chunk whose declared size is zero.
        put_u16(&mut bytes, 0x7777);
        put_u16(&mut bytes, 8);
        put_u32(&mut bytes, 0);
        let document = parse(&bytes).expect("stops without looping");
        assert!(document.roots.is_empty());
    }

    #[test]
    fn oversized_counts_are_bounded_by_the_chunk() {
        // String pool claiming u32::MAX strings but carrying no offset table.
        let mut payload = Vec::new();
        put_u32(&mut payload, u32::MAX);
        put_u32(&mut payload, u32::MAX);
        put_u32(&mut payload, 0);
        put_u32(&mut payload, 28);
        put_u32(&mut payload, 0);
        let bytes = document(&[chunk(RES_STRING_POOL_TYPE, 28, &payload)]);
        let parsed = parse(&bytes).expect("parses");
        assert!(parsed.strings.is_empty());

        // Element claiming u16::MAX attributes in a too-small chunk.
        let mut payload = Vec::new();
        put_u32(&mut payload, 1);
        put_u32(&mut payload, NO_INDEX);
        put_u32(&mut payload, NO_INDEX);
        put_u32(&mut payload, 0);
        put_u16(&mut payload, 20);
        put_u16(&mut payload, 20);
        put_u16(&mut payload, u16::MAX);
        put_u16(&mut payload, 0);
        put_u16(&mut payload, 0);
        put_u16(&mut payload, 0);
        let bytes = document(&[
            pool_utf16(&["Root"]),
            chunk(RES_XML_START_ELEMENT_TYPE, 16, &payload),
        ]);
        let parsed = parse(&bytes).expect("parses");
        assert!(parsed.root().expect("root").attributes.is_empty());
    }

    #[test]
    fn zero_attribute_size_skips_attributes() {
        let strings = ["Root", "attr"];
        let mut payload = Vec::new();
        put_u32(&mut payload, 1);
        put_u32(&mut payload, NO_INDEX);
        put_u32(&mut payload, NO_INDEX);
        put_u32(&mut payload, 0);
        put_u16(&mut payload, 20);
        put_u16(&mut payload, 0); // attributeSize 0
        put_u16(&mut payload, 1);
        put_u16(&mut payload, 0);
        put_u16(&mut payload, 0);
        put_u16(&mut payload, 0);
        payload.extend_from_slice(&attribute(NO_INDEX, 1, NO_INDEX, TYPE_STRING, 1));
        let bytes = document(&[
            pool_utf16(&strings),
            chunk(RES_XML_START_ELEMENT_TYPE, 16, &payload),
        ]);
        let document = parse(&bytes).expect("parses");
        assert!(document.root().expect("root").attributes.is_empty());
    }

    #[test]
    fn broken_string_pool_entries_become_empty_strings() {
        // Pool with one offset pointing outside the chunk.
        let mut payload = Vec::new();
        put_u32(&mut payload, 1);
        put_u32(&mut payload, 0);
        put_u32(&mut payload, 0);
        put_u32(&mut payload, 32);
        put_u32(&mut payload, 0);
        put_u32(&mut payload, 0xffff); // offset far past the data
        let bytes = document(&[chunk(RES_STRING_POOL_TYPE, 28, &payload)]);
        let document = parse(&bytes).expect("parses");
        assert_eq!(document.strings, vec![String::new()]);
    }

    #[test]
    fn cdata_without_a_string_index_uses_the_typed_value() {
        let strings = ["Root"];
        let mut payload = Vec::new();
        put_u32(&mut payload, 1);
        put_u32(&mut payload, NO_INDEX);
        put_u32(&mut payload, NO_INDEX);
        put_u16(&mut payload, 8);
        payload.push(0);
        payload.push(TYPE_INT_DEC);
        put_u32(&mut payload, 42);
        let bytes = document(&[
            pool_utf16(&strings),
            start_element(0, NO_INDEX, &[]),
            chunk(RES_XML_CDATA_TYPE, 16, &payload),
            end_element(0, NO_INDEX),
        ]);
        let document = parse(&bytes).expect("parses");
        assert_eq!(document.root().expect("root").text, "42");
    }

    #[test]
    fn deep_nesting_is_capped_without_losing_the_root() {
        let strings = ["Node"];
        let mut children = vec![pool_utf16(&strings)];
        for _ in 0..(MAX_DEPTH + 10) {
            children.push(start_element(0, NO_INDEX, &[]));
        }
        let bytes = document(&children);
        let document = parse(&bytes).expect("parses");
        assert_eq!(document.roots.len(), 1);
        let mut depth = 1;
        let mut element = document.root().expect("root");
        while let Some(child) = element.children.first() {
            element = child;
            depth += 1;
        }
        assert_eq!(depth, MAX_DEPTH);
    }

    #[test]
    fn text_is_escaped_when_rendered() {
        let strings = ["Root", "a < b & \"c\""];
        let bytes = document(&[
            pool_utf16(&strings),
            start_element(0, NO_INDEX, &[attribute(NO_INDEX, 0, 1, TYPE_STRING, 1)]),
            cdata(1),
            end_element(0, NO_INDEX),
        ]);
        let xml = parse(&bytes).expect("parses").to_xml();
        assert!(xml.contains("Root=\"a &lt; b &amp; &quot;c&quot;\""), "{xml}");
        assert!(xml.contains("a &lt; b &amp; \"c\""), "{xml}");
    }

    #[test]
    fn random_bytes_never_panic() {
        let mut seed = 0x1234_5678u32;
        for len in 0..300usize {
            let mut bytes = Vec::with_capacity(len);
            for _ in 0..len {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                bytes.push((seed >> 24) as u8);
            }
            let _ = parse(&bytes);
            // Same random body behind a valid file header.
            let mut with_header = document(&[]);
            with_header.extend_from_slice(&bytes);
            let _ = parse(&with_header);
        }
    }
}
