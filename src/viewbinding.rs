//! View binding navigation (catalog RS-524).
//!
//! View binding is the Android Gradle Plugin feature that generates one
//! binding class per layout XML file, so Kotlin or Java can reach views by id
//! without `findViewById`:
//!
//! ```xml
//! <!-- res/layout/activity_main.xml -->
//! <LinearLayout xmlns:android="http://schemas.android.com/apk/res/android">
//!     <TextView android:id="@+id/user_name"/>
//!     <include android:id="@+id/header" layout="@layout/header"/>
//! </LinearLayout>
//! ```
//!
//! ```kotlin
//! val binding = ActivityMainBinding.inflate(layoutInflater)
//! binding.userName.text = "Ada"
//! binding.header.title.text = "Profile"
//! ```
//!
//! The catalog acceptance check is "jump from a generated binding field to its
//! exact XML view in the active layout". This module is the pure model behind
//! that jump: layouts are parsed into binding fields with their byte spans,
//! binding references are parsed out of source text, and one reference is then
//! resolved to the element that declares the view.
//!
//! # Layout model
//!
//! * `res/layout/<name>.xml` produces `<PascalName>Binding`
//!   ([`binding_class_name`]).
//! * Every element with `android:id="@+id/<id>"` (or `@id/`) becomes a field
//!   named `<id>` in camelCase ([`field_name`]). Framework ids
//!   (`@android:id/...`) are not fields.
//! * `<include>` becomes a field named after its id, or after the included
//!   layout when it has no id ([`IncludeField`]).
//! * `tools:viewBindingIgnore="true"` suppresses the generated class.
//! * A `<merge>` root has no `root` field; a `<layout>` data-binding wrapper is
//!   transparent.
//!
//! # Source model
//!
//! [`binding_variables`] finds declarations such as `val binding =
//! ActivityMainBinding.inflate(...)`, `private var _binding: FragmentHomeBinding?
//! = null` or Java's `ActivityMainBinding binding = ...`. [`reference_at`]
//! reads the access chain under a cursor (`binding.header.title`,
//! `binding?.userName`, `binding.getUserName()`), and [`resolve_reference`]
//! walks a [`LayoutSet`] to the XML destination.
//!
//! Offsets and spans are byte offsets into the text; positions are 1-based
//! lines and columns. Every parser accepts malformed input and returns an
//! error instead of panicking.

use std::collections::BTreeMap;
use std::fmt;

// ---------------------------------------------------------------------------
// Spans and positions
// ---------------------------------------------------------------------------

/// A half-open byte range `start..end` into a text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Span {
    pub start: usize,
    pub end: usize,
}

impl Span {
    pub const fn new(start: usize, end: usize) -> Self {
        Self { start, end }
    }

    pub const fn len(self) -> usize {
        self.end.saturating_sub(self.start)
    }

    pub const fn is_empty(self) -> bool {
        self.start >= self.end
    }

    /// Whether `offset` lies inside the span (the end is exclusive).
    pub fn contains(self, offset: usize) -> bool {
        offset >= self.start && offset < self.end
    }

    /// The text the span covers, or `None` when it is out of bounds or splits
    /// a character.
    pub fn text<'a>(self, text: &'a str) -> Option<&'a str> {
        text.get(self.start..self.end)
    }
}

/// A 1-based line and column. Columns count characters, not bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Position {
    pub line: usize,
    pub column: usize,
}

impl Position {
    pub const fn new(line: usize, column: usize) -> Self {
        Self { line, column }
    }
}

/// The 1-based position of a byte offset.
pub fn position_at(text: &str, offset: usize) -> Position {
    let offset = offset.min(text.len());
    let mut line = 1;
    let mut column = 1;
    for (index, ch) in text.char_indices() {
        if index >= offset {
            break;
        }
        if ch == '\n' {
            line += 1;
            column = 1;
        } else {
            column += 1;
        }
    }
    Position::new(line, column)
}

// ---------------------------------------------------------------------------
// XML scanner
// ---------------------------------------------------------------------------

/// One XML attribute, with the spans the layout editor needs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct XmlAttribute {
    /// Qualified name as written, for example `android:id`.
    pub name: String,
    /// Decoded value; entities are left as written because the layout model
    /// only inspects ids and layout references.
    pub value: String,
    /// Span of the whole attribute (`name="value"`).
    pub span: Span,
    /// Span of the value between its quotes.
    pub value_span: Span,
}

/// One element start tag. Child elements are linked through `children` and
/// `parent` indices into the flat list returned by the parser.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct XmlElement {
    /// Tag name including any namespace prefix.
    pub tag: String,
    pub attributes: Vec<XmlAttribute>,
    /// Span of the start tag, from `<` through `>`.
    pub span: Span,
    /// Position of the start tag's `<`.
    pub position: Position,
    /// Nesting depth; the root is 0.
    pub depth: usize,
    /// Index of the enclosing element, `None` for the root.
    pub parent: Option<usize>,
    /// Indices of direct children.
    pub children: Vec<usize>,
}

impl XmlElement {
    /// The attribute with exactly this qualified name.
    pub fn attribute(&self, name: &str) -> Option<&XmlAttribute> {
        self.attributes.iter().find(|attribute| attribute.name == name)
    }

    /// The first attribute whose local name (after the prefix) matches.
    pub fn attribute_local(&self, local: &str) -> Option<&XmlAttribute> {
        self.attributes
            .iter()
            .find(|attribute| local_name(&attribute.name) == local)
    }
}

fn local_name(name: &str) -> &str {
    match name.rsplit_once(':') {
        Some((_, local)) => local,
        None => name,
    }
}

fn is_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\r' | b'\n')
}

fn is_name_byte(byte: u8) -> bool {
    !is_space(byte) && !matches!(byte, b'<' | b'>' | b'/' | b'=' | b'"' | b'\'')
}

fn is_ident_start(byte: u8) -> bool {
    byte == b'_' || byte == b'$' || byte.is_ascii_alphabetic() || byte >= 0x80
}

fn is_ident_continue(byte: u8) -> bool {
    is_ident_start(byte) || byte.is_ascii_digit()
}

/// Why a layout or reference could not be parsed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayoutErrorKind {
    /// The document has no element at all.
    Empty,
    /// A tag is syntactically broken (missing name, stray `/`, ...).
    MalformedTag,
    /// A start tag never reaches its `>`.
    UnclosedTag,
    /// A closing tag does not match the open element.
    MismatchedTag,
    /// A comment has no `-->`.
    UnterminatedComment,
    /// An attribute value has no closing quote.
    UnterminatedAttribute,
    /// More than one top-level element.
    MultipleRoots,
    /// A layout file name has no usable stem.
    InvalidLayoutName,
}

/// A parse failure with the position that caused it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LayoutError {
    pub kind: LayoutErrorKind,
    pub position: Position,
    pub message: String,
}

impl LayoutError {
    fn at(text: &str, offset: usize, kind: LayoutErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            position: position_at(text, offset),
            message: message.into(),
        }
    }
}

impl fmt::Display for LayoutError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "line {}, column {}: {}",
            self.position.line, self.position.column, self.message
        )
    }
}

impl std::error::Error for LayoutError {}

/// Scans a document into its element start tags.
///
/// Comments, CDATA sections, processing instructions and doctypes are
/// skipped. Text content is ignored. A document must have exactly one root
/// element and every element must be closed.
fn parse_xml(xml: &str) -> Result<Vec<XmlElement>, LayoutError> {
    let bytes = xml.as_bytes();
    let mut elements: Vec<XmlElement> = Vec::new();
    let mut stack: Vec<usize> = Vec::new();
    let mut index = 0;
    let mut seen_root = false;

    while index < bytes.len() {
        if bytes[index] != b'<' {
            index += 1;
            continue;
        }
        let rest = &xml[index..];
        if rest.starts_with("<!--") {
            let end = rest[4..].find("-->").ok_or_else(|| {
                LayoutError::at(
                    xml,
                    index,
                    LayoutErrorKind::UnterminatedComment,
                    "comment has no closing -->",
                )
            })?;
            index += 4 + end + 3;
            continue;
        }
        if rest.starts_with("<![CDATA[") {
            let end = rest[9..].find("]]>").ok_or_else(|| {
                LayoutError::at(
                    xml,
                    index,
                    LayoutErrorKind::MalformedTag,
                    "CDATA section has no closing ]]>",
                )
            })?;
            index += 9 + end + 3;
            continue;
        }
        if rest.starts_with("<?") {
            let end = rest[2..].find("?>").ok_or_else(|| {
                LayoutError::at(
                    xml,
                    index,
                    LayoutErrorKind::MalformedTag,
                    "processing instruction has no closing ?>",
                )
            })?;
            index += 2 + end + 2;
            continue;
        }
        if rest.starts_with("<!") {
            let end = rest.find('>').ok_or_else(|| {
                LayoutError::at(
                    xml,
                    index,
                    LayoutErrorKind::MalformedTag,
                    "doctype has no closing >",
                )
            })?;
            index += end + 1;
            continue;
        }
        if rest.starts_with("</") {
            let close_start = index;
            let end = rest.find('>').ok_or_else(|| {
                LayoutError::at(
                    xml,
                    close_start,
                    LayoutErrorKind::UnclosedTag,
                    "closing tag has no >",
                )
            })?;
            let name = rest[2..end].trim();
            index += end + 1;
            let Some(open) = stack.pop() else {
                return Err(LayoutError::at(
                    xml,
                    close_start,
                    LayoutErrorKind::MismatchedTag,
                    format!("closing tag </{name}> has no open element"),
                ));
            };
            if elements[open].tag != name {
                return Err(LayoutError::at(
                    xml,
                    close_start,
                    LayoutErrorKind::MismatchedTag,
                    format!("expected </{}> but found </{name}>", elements[open].tag),
                ));
            }
            continue;
        }

        // Start tag.
        let tag_start = index;
        index += 1;
        let name_start = index;
        while index < bytes.len() && is_name_byte(bytes[index]) {
            index += 1;
        }
        if index == name_start {
            return Err(LayoutError::at(
                xml,
                tag_start,
                LayoutErrorKind::MalformedTag,
                "tag name is missing",
            ));
        }
        let tag = xml[name_start..index].to_string();

        let mut attributes = Vec::new();
        let mut self_closing = false;
        loop {
            while index < bytes.len() && is_space(bytes[index]) {
                index += 1;
            }
            let Some(&byte) = bytes.get(index) else {
                return Err(LayoutError::at(
                    xml,
                    tag_start,
                    LayoutErrorKind::UnclosedTag,
                    format!("<{tag}> is never closed"),
                ));
            };
            if byte == b'>' {
                index += 1;
                break;
            }
            if byte == b'/' {
                if bytes.get(index + 1) == Some(&b'>') {
                    index += 2;
                    self_closing = true;
                    break;
                }
                return Err(LayoutError::at(
                    xml,
                    index,
                    LayoutErrorKind::MalformedTag,
                    "stray / in a start tag",
                ));
            }
            let attribute_start = index;
            while index < bytes.len()
                && !is_space(bytes[index])
                && !matches!(bytes[index], b'=' | b'>' | b'/' | b'"' | b'\'')
            {
                index += 1;
            }
            if index == attribute_start {
                return Err(LayoutError::at(
                    xml,
                    index,
                    LayoutErrorKind::MalformedTag,
                    "attribute name is missing",
                ));
            }
            let name = xml[attribute_start..index].to_string();
            while index < bytes.len() && is_space(bytes[index]) {
                index += 1;
            }
            if bytes.get(index) != Some(&b'=') {
                return Err(LayoutError::at(
                    xml,
                    index,
                    LayoutErrorKind::MalformedTag,
                    format!("attribute {name} has no value"),
                ));
            }
            index += 1;
            while index < bytes.len() && is_space(bytes[index]) {
                index += 1;
            }
            let quote = match bytes.get(index) {
                Some(&quote) if quote == b'"' || quote == b'\'' => quote,
                _ => {
                    return Err(LayoutError::at(
                        xml,
                        index,
                        LayoutErrorKind::MalformedTag,
                        format!("value of {name} must be quoted"),
                    ))
                }
            };
            index += 1;
            let value_start = index;
            while index < bytes.len() && bytes[index] != quote {
                index += 1;
            }
            if index >= bytes.len() {
                return Err(LayoutError::at(
                    xml,
                    value_start,
                    LayoutErrorKind::UnterminatedAttribute,
                    format!("value of {name} has no closing quote"),
                ));
            }
            let value = xml[value_start..index].to_string();
            let value_end = index;
            index += 1;
            attributes.push(XmlAttribute {
                name,
                value,
                span: Span::new(attribute_start, index),
                value_span: Span::new(value_start, value_end),
            });
        }

        let parent = stack.last().copied();
        if parent.is_none() {
            if seen_root {
                return Err(LayoutError::at(
                    xml,
                    tag_start,
                    LayoutErrorKind::MultipleRoots,
                    "a layout has exactly one root element",
                ));
            }
            seen_root = true;
        }
        let element_index = elements.len();
        elements.push(XmlElement {
            tag,
            attributes,
            span: Span::new(tag_start, index),
            position: position_at(xml, tag_start),
            depth: stack.len(),
            parent,
            children: Vec::new(),
        });
        if let Some(parent) = parent {
            elements[parent].children.push(element_index);
        }
        if !self_closing {
            stack.push(element_index);
        }
    }

    if let Some(open) = stack.last().copied() {
        return Err(LayoutError::at(
            xml,
            elements[open].span.start,
            LayoutErrorKind::UnclosedTag,
            format!("<{}> is never closed", elements[open].tag),
        ));
    }
    if !seen_root {
        return Err(LayoutError::at(
            xml,
            0,
            LayoutErrorKind::Empty,
            "the document has no root element",
        ));
    }
    Ok(elements)
}

/// Whether `index` is `ancestor` or one of its descendants.
fn in_subtree(elements: &[XmlElement], index: usize, ancestor: usize) -> bool {
    let mut current = Some(index);
    while let Some(node) = current {
        if node == ancestor {
            return true;
        }
        current = elements[node].parent;
    }
    false
}

// ---------------------------------------------------------------------------
// Binding model
// ---------------------------------------------------------------------------

/// A view that becomes a property of the generated binding class.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ViewField {
    /// Property name, for example `userName`.
    pub field: String,
    /// Android id without its `@+id/` prefix, for example `user_name`.
    pub id: String,
    /// Element tag, for example `TextView`.
    pub tag: String,
    /// Span of the element start tag.
    pub element: Span,
    /// Span of the `android:id` value between its quotes.
    pub id_span: Span,
    /// Position of the element start tag.
    pub position: Position,
}

/// An `<include>` that becomes a nested binding property.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IncludeField {
    /// Property name: the include's id, or the included layout's name.
    pub field: String,
    /// Included layout name (without `res/layout/` and `.xml`), if declared.
    pub layout: Option<String>,
    /// Binding class generated for the included layout.
    pub class_name: Option<String>,
    /// Include's own id, when it has one.
    pub id: Option<String>,
    /// Span of the `<include ...>` start tag.
    pub element: Span,
    /// Position of the `<include` tag.
    pub position: Position,
}

/// The binding class generated for one layout file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LayoutBinding {
    /// Layout name without directory or extension, for example `activity_main`.
    pub layout: String,
    /// File name as handed to the parser, for example `activity_main.xml`.
    pub file_name: String,
    /// Generated class, for example `ActivityMainBinding`.
    pub class_name: String,
    /// Root tag, for example `LinearLayout` or `merge`.
    pub root_tag: Option<String>,
    /// Whether the root is `<merge>`; such a layout has no `root` field.
    pub merged: bool,
    /// Whether `tools:viewBindingIgnore="true"` suppresses the class.
    pub ignored: bool,
    /// View fields in document order, unique by field name.
    pub fields: Vec<ViewField>,
    /// Included layouts in document order.
    pub includes: Vec<IncludeField>,
    /// Later views whose field name collided with an earlier field.
    pub duplicates: Vec<ViewField>,
    /// Flat parse tree, root first.
    pub elements: Vec<XmlElement>,
    root_index: Option<usize>,
}

impl LayoutBinding {
    /// The field with this property name.
    pub fn view_field(&self, field: &str) -> Option<&ViewField> {
        self.fields.iter().find(|view| view.field == field)
    }

    /// The include with this property name.
    pub fn include_field(&self, field: &str) -> Option<&IncludeField> {
        self.includes.iter().find(|include| include.field == field)
    }

    /// The root element; `None` for a `<merge>` layout.
    pub fn root_element(&self) -> Option<&XmlElement> {
        if self.merged {
            return None;
        }
        self.root_index.map(|index| &self.elements[index])
    }
}

/// The layout name of a file: directory and `.xml` stripped.
pub fn layout_name(file_name: &str) -> Option<String> {
    let name = file_name
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(file_name)
        .trim();
    let stem = name.strip_suffix(".xml").unwrap_or(name).trim();
    if stem.is_empty() {
        None
    } else {
        Some(stem.to_string())
    }
}

/// The generated binding class for a layout file:
/// `activity_main.xml` -> `ActivityMainBinding`.
pub fn binding_class_name(file_name: &str) -> Option<String> {
    let layout = layout_name(file_name)?;
    Some(format!("{}Binding", pascal_case(&layout)))
}

/// Splits a resource name on everything that is not alphanumeric.
fn name_parts(name: &str) -> Vec<&str> {
    name.split(|ch: char| !ch.is_alphanumeric())
        .filter(|part| !part.is_empty())
        .collect()
}

fn pascal_case(name: &str) -> String {
    let mut out = String::new();
    for part in name_parts(name) {
        let mut chars = part.chars();
        if let Some(first) = chars.next() {
            out.extend(first.to_uppercase());
            out.push_str(chars.as_str());
        }
    }
    if out.is_empty() {
        out.push_str("Layout");
    }
    if out.starts_with(|ch: char| ch.is_ascii_digit()) {
        out.insert(0, '_');
    }
    out
}

/// The binding property for an Android id: `user_name` -> `userName`.
///
/// Digits stay in place and a leading digit gets a `_` prefix so the result is
/// a legal Java/Kotlin identifier.
pub fn field_name(id: &str) -> String {
    let mut out = String::new();
    for (index, part) in name_parts(id).into_iter().enumerate() {
        if index == 0 {
            out.push_str(part);
        } else {
            let mut chars = part.chars();
            if let Some(first) = chars.next() {
                out.extend(first.to_uppercase());
                out.push_str(chars.as_str());
            }
        }
    }
    if out.is_empty() {
        out.push('_');
    }
    if out.starts_with(|ch: char| ch.is_ascii_digit()) {
        out.insert(0, '_');
    }
    out
}

/// The id of an `android:id` value, or `None` for framework ids and anything
/// that is not a resource reference.
fn android_id(value: &str) -> Option<&str> {
    let value = value.trim();
    if let Some(id) = value.strip_prefix("@+id/") {
        Some(id.trim())
    } else if let Some(id) = value.strip_prefix("@id/") {
        Some(id.trim())
    } else {
        None
    }
}

fn view_binding_ignored(element: &XmlElement) -> bool {
    element
        .attribute_local("viewBindingIgnore")
        .map(|attribute| attribute.value.trim().eq_ignore_ascii_case("true"))
        .unwrap_or(false)
}

/// Parses one layout file into its binding model.
///
/// `file_name` may be a full path (`res/layout/activity_main.xml`) or a bare
/// name (`activity_main`). The XML must be well formed enough for
/// [`parse_xml`]: one root, closed elements, quoted attribute values.
pub fn parse_layout(file_name: &str, xml: &str) -> Result<LayoutBinding, LayoutError> {
    let layout = layout_name(file_name).ok_or_else(|| LayoutError {
        kind: LayoutErrorKind::InvalidLayoutName,
        position: Position::new(1, 1),
        message: format!("{file_name:?} has no layout name"),
    })?;
    let class_name = format!("{}Binding", pascal_case(&layout));
    let elements = parse_xml(xml)?;

    let wrapper = elements[0].tag == "layout";
    let root_index = if wrapper {
        elements[0]
            .children
            .iter()
            .copied()
            .find(|&child| elements[child].tag != "data")
    } else {
        Some(0)
    };
    let merged = root_index
        .map(|index| elements[index].tag == "merge")
        .unwrap_or(false);
    let ignored = view_binding_ignored(&elements[0])
        || root_index
            .map(|index| view_binding_ignored(&elements[index]))
            .unwrap_or(false);

    let data_roots: Vec<usize> = elements
        .iter()
        .enumerate()
        .filter(|(_, element)| element.tag == "data")
        .map(|(index, _)| index)
        .collect();

    let mut fields: Vec<ViewField> = Vec::new();
    let mut includes: Vec<IncludeField> = Vec::new();
    let mut duplicates: Vec<ViewField> = Vec::new();

    for (index, element) in elements.iter().enumerate() {
        if wrapper && index == 0 {
            continue;
        }
        if data_roots
            .iter()
            .any(|&data| in_subtree(&elements, index, data))
        {
            continue;
        }
        if element.tag == "layout" || element.tag == "data" || element.tag == "merge" {
            continue;
        }
        let id_attribute = element.attribute("android:id");

        if element.tag == "include" {
            let included = element
                .attribute("layout")
                .map(|attribute| attribute.value.trim())
                .and_then(|value| value.strip_prefix("@layout/"))
                .map(|name| name.trim().to_string())
                .filter(|name| !name.is_empty());
            let id = id_attribute.and_then(|attribute| android_id(&attribute.value));
            let field = id
                .map(field_name)
                .or_else(|| included.as_deref().map(field_name))
                .unwrap_or_else(|| format!("include{}", includes.len()));
            let class_name = included.as_deref().and_then(binding_class_name);
            includes.push(IncludeField {
                field,
                layout: included,
                class_name,
                id: id.map(str::to_string),
                element: element.span,
                position: element.position,
            });
            continue;
        }

        let Some(id) = id_attribute.and_then(|attribute| android_id(&attribute.value)) else {
            continue;
        };
        let view = ViewField {
            field: field_name(id),
            id: id.to_string(),
            tag: element.tag.clone(),
            element: element.span,
            id_span: id_attribute.expect("id attribute exists").value_span,
            position: element.position,
        };
        if fields.iter().any(|existing| existing.field == view.field) {
            duplicates.push(view);
        } else {
            fields.push(view);
        }
    }

    let root_tag = root_index.map(|index| elements[index].tag.clone());
    Ok(LayoutBinding {
        layout,
        file_name: file_name.to_string(),
        class_name,
        root_tag,
        merged,
        ignored,
        fields,
        includes,
        duplicates,
        elements,
        root_index,
    })
}

/// All parsed layouts, indexed by layout name.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LayoutSet {
    layouts: BTreeMap<String, LayoutBinding>,
}

impl LayoutSet {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds or replaces one layout and returns the one it replaced.
    pub fn insert(&mut self, binding: LayoutBinding) -> Option<LayoutBinding> {
        self.layouts.insert(binding.layout.clone(), binding)
    }

    /// Parses and adds one layout, leaving the set untouched on failure.
    pub fn parse(&mut self, file_name: &str, xml: &str) -> Result<(), LayoutError> {
        let binding = parse_layout(file_name, xml)?;
        self.insert(binding);
        Ok(())
    }

    pub fn get(&self, layout: &str) -> Option<&LayoutBinding> {
        self.layouts.get(layout)
    }

    /// The layout whose file generates this binding class.
    pub fn by_class(&self, class_name: &str) -> Option<&LayoutBinding> {
        self.layouts
            .values()
            .find(|binding| binding.class_name == class_name)
    }

    pub fn len(&self) -> usize {
        self.layouts.len()
    }

    pub fn is_empty(&self) -> bool {
        self.layouts.is_empty()
    }

    /// Layout names in sorted order.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.layouts.keys().map(String::as_str)
    }
}

// ---------------------------------------------------------------------------
// Source references
// ---------------------------------------------------------------------------

/// A binding receiver declared in source, for example `binding` or `_binding`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BindingVariable {
    pub name: String,
    pub class_name: String,
    /// Span of the declared name.
    pub span: Span,
}

fn is_binding_class(token: &str) -> bool {
    token.ends_with("Binding")
        && token.len() > "Binding".len()
        && token.starts_with(|ch: char| ch.is_ascii_uppercase())
}

/// Finds the identifier that starts at or after `from`.
fn identifier_after(text: &str, from: usize) -> Option<Span> {
    let bytes = text.as_bytes();
    let mut start = from.min(bytes.len());
    while start < bytes.len() && !is_ident_start(bytes[start]) {
        start += 1;
    }
    if start >= bytes.len() {
        return None;
    }
    let mut end = start;
    while end < bytes.len() && is_ident_continue(bytes[end]) {
        end += 1;
    }
    Some(Span::new(start, end))
}

/// Finds the identifier that ends at `end` (whitespace is not skipped).
fn identifier_ending_at(text: &str, end: usize) -> Option<Span> {
    let bytes = text.as_bytes();
    let end = end.min(bytes.len());
    let mut start = end;
    while start > 0 && is_ident_continue(bytes[start - 1]) {
        start -= 1;
    }
    if start == end || !is_ident_start(bytes[start]) {
        None
    } else {
        Some(Span::new(start, end))
    }
}

/// The identifier ending at `end`, optionally wrapped in a call:
/// `foo` or `foo(...)`. Returns the identifier span and whether it was a call.
fn expression_ending_at(source: &str, end: usize) -> Option<(Span, bool)> {
    let bytes = source.as_bytes();
    let mut index = end.min(bytes.len());
    while index > 0 && is_space(bytes[index - 1]) {
        index -= 1;
    }
    if index > 0 && bytes[index - 1] == b')' {
        let mut depth = 0usize;
        let mut open = index;
        while open > 0 {
            open -= 1;
            match bytes[open] {
                b')' => depth += 1,
                b'(' => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                _ => {}
            }
        }
        if depth != 0 {
            return None;
        }
        return identifier_ending_at(source, open).map(|span| (span, true));
    }
    identifier_ending_at(source, index).map(|span| (span, false))
}

/// The last `val`/`var` keyword before `before`, returning its end offset.
fn last_keyword(text: &str, before: usize, keywords: &[&str]) -> Option<usize> {
    let bytes = text.as_bytes();
    let before = before.min(bytes.len());
    let mut found = None;
    let mut index = 0;
    while index < before {
        while index < before && !is_ident_start(bytes[index]) {
            index += 1;
        }
        let start = index;
        while index < before && is_ident_continue(bytes[index]) {
            index += 1;
        }
        if start < index && keywords.contains(&&text[start..index]) {
            found = Some(index);
        }
    }
    found
}

fn next_non_space_is(text: &str, end: usize, expected: u8) -> bool {
    let bytes = text.as_bytes();
    let mut index = end.min(bytes.len());
    while index < bytes.len() && is_space(bytes[index]) {
        index += 1;
    }
    bytes.get(index) == Some(&expected)
}

/// The name declared on this line for a binding class token.
fn declaration_name(line: &str, class_start: usize, class_end: usize) -> Option<Span> {
    // Java: `ActivityMainBinding binding = ...`
    if let Some(after) = identifier_after(line, class_end) {
        if next_non_space_is(line, after.end, b'=') {
            return Some(after);
        }
    }
    // Kotlin: `val binding: ActivityMainBinding ...`
    if let Some(keyword_end) = last_keyword(line, class_start, &["val", "var"]) {
        if let Some(after) = identifier_after(line, keyword_end) {
            if after.end <= class_start {
                return Some(after);
            }
        }
    }
    // Assignment: `binding = ActivityMainBinding.inflate(...)`
    let equals = line[..class_start].rfind('=')?;
    let mut end = equals;
    let bytes = line.as_bytes();
    while end > 0 && is_space(bytes[end - 1]) {
        end -= 1;
    }
    identifier_ending_at(line, end)
}

/// Every binding receiver declared in the source, in first-seen order.
///
/// Recognized shapes include Kotlin `val binding = ActivityMainBinding...`,
/// `private var _binding: FragmentHomeBinding? = null`, plain assignment
/// `binding = ActivityMainBinding.inflate(...)` and Java
/// `ActivityMainBinding binding = ...`. Imports and comment lines are ignored.
pub fn binding_variables(source: &str) -> Vec<BindingVariable> {
    let mut variables: Vec<BindingVariable> = Vec::new();
    let mut line_start = 0;
    for line in source.split_inclusive('\n') {
        let trimmed = line.trim_start();
        let is_comment =
            trimmed.starts_with("//") || trimmed.starts_with('*') || trimmed.starts_with("/*");
        if !is_comment {
            let code_end = line.find("//").unwrap_or(line.len());
            let bytes = line.as_bytes();
            let mut index = 0;
            while index < bytes.len() {
                while index < bytes.len() && !is_ident_start(bytes[index]) {
                    index += 1;
                }
                if index >= bytes.len() {
                    break;
                }
                let start = index;
                while index < bytes.len() && is_ident_continue(bytes[index]) {
                    index += 1;
                }
                let token = &line[start..index];
                if start >= code_end || !is_binding_class(token) {
                    continue;
                }
                if let Some(name) = declaration_name(line, start, index) {
                    let variable = BindingVariable {
                        name: line[name.start..name.end].to_string(),
                        class_name: token.to_string(),
                        span: Span::new(line_start + name.start, line_start + name.end),
                    };
                    let known = variables.iter().any(|existing| {
                        existing.name == variable.name
                            && existing.class_name == variable.class_name
                    });
                    if !known {
                        variables.push(variable);
                    }
                }
            }
        }
        line_start += line.len();
    }
    variables
}

/// One property access in a binding chain.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FieldAccess {
    /// Resolved property name, for example `userName` for `getUserName()`.
    pub name: String,
    /// Identifier as written, for example `getUserName`.
    pub written: String,
    /// Span of the written identifier (without the call parentheses).
    pub span: Span,
    /// Whether the access was written as a Java getter or with `()`.
    pub accessor: bool,
}

/// A `receiver.field.field` chain under the cursor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BindingReference {
    /// Receiver after accessor translation, for example `binding`.
    pub receiver: String,
    /// Receiver as written, for example `getBinding`.
    pub receiver_written: String,
    pub receiver_span: Span,
    /// Properties after the receiver, in source order.
    pub fields: Vec<FieldAccess>,
    /// Index into `fields` of the property under the cursor.
    pub index: usize,
}

#[derive(Clone, Debug)]
struct Token {
    span: Span,
    call: bool,
}

fn token_text<'a>(source: &'a str, token: &Token) -> &'a str {
    &source[token.span.start..token.span.end]
}

/// Splits a Java getter name into its property: `getUserName` -> `userName`,
/// `getURL` -> `URL`.
fn property_name(written: &str) -> String {
    let Some(rest) = written.strip_prefix("get") else {
        return written.to_string();
    };
    let mut chars = rest.chars();
    let Some(first) = chars.next() else {
        return written.to_string();
    };
    if !first.is_uppercase() {
        return written.to_string();
    }
    let tail = chars.as_str();
    if tail
        .chars()
        .next()
        .map(|ch| ch.is_uppercase())
        .unwrap_or(false)
    {
        rest.to_string()
    } else {
        let mut out = String::new();
        out.extend(first.to_lowercase());
        out.push_str(tail);
        out
    }
}

fn is_getter(written: &str) -> bool {
    written
        .strip_prefix("get")
        .and_then(|rest| rest.chars().next())
        .map(|ch| ch.is_uppercase())
        .unwrap_or(false)
}

/// The identifier containing `offset`, clamped to a character boundary.
fn identifier_at(source: &str, offset: usize) -> Option<Span> {
    let bytes = source.as_bytes();
    let mut offset = offset.min(bytes.len());
    while offset > 0 && !source.is_char_boundary(offset) {
        offset -= 1;
    }
    let mut start = offset;
    while start > 0 && is_ident_continue(bytes[start - 1]) {
        start -= 1;
    }
    let mut end = offset;
    while end < bytes.len() && is_ident_continue(bytes[end]) {
        end += 1;
    }
    if start == end {
        None
    } else {
        Some(Span::new(start, end))
    }
}

fn next_non_space_is_paren(source: &str, end: usize) -> bool {
    next_non_space_is(source, end, b'(')
}

/// The full dotted chain containing the identifier at `offset`.
///
/// Both `.` and the Kotlin safe/asserted separators `?.` and `!!.` join tokens.
fn chain_at(source: &str, offset: usize) -> Option<Vec<Token>> {
    let bytes = source.as_bytes();
    let span = identifier_at(source, offset)?;
    let mut tokens = vec![Token {
        span,
        call: next_non_space_is_paren(source, span.end),
    }];

    let mut start = span.start;
    loop {
        let mut index = start;
        while index > 0 && is_space(bytes[index - 1]) {
            index -= 1;
        }
        if index == 0 || bytes[index - 1] != b'.' {
            break;
        }
        index -= 1;
        while index > 0 && matches!(bytes[index - 1], b'?' | b'!') {
            index -= 1;
        }
        while index > 0 && is_space(bytes[index - 1]) {
            index -= 1;
        }
        let Some((previous, call)) = expression_ending_at(source, index) else {
            break;
        };
        tokens.insert(
            0,
            Token {
                span: previous,
                call,
            },
        );
        start = previous.start;
    }

    let mut end = span.end;
    loop {
        let mut index = end;
        while index < bytes.len() && is_space(bytes[index]) {
            index += 1;
        }
        let mut dot = index;
        while dot < bytes.len() && matches!(bytes[dot], b'?' | b'!') {
            dot += 1;
        }
        if bytes.get(dot) != Some(&b'.') {
            break;
        }
        index = dot + 1;
        while index < bytes.len() && is_space(bytes[index]) {
            index += 1;
        }
        let Some(next) = identifier_after(source, index) else {
            break;
        };
        tokens.push(Token {
            span: next,
            call: next_non_space_is_paren(source, next.end),
        });
        end = next.end;
    }

    Some(tokens)
}

/// Parses the binding reference under a cursor.
///
/// Returns `None` when the cursor is not on a property: the receiver itself,
/// a plain word, a chain without a dot, or an offset past the end of the text.
/// A leading `this.` or `super.` is dropped, and `getBinding().userName` is
/// read as `binding.userName`.
pub fn reference_at(source: &str, offset: usize) -> Option<BindingReference> {
    if offset > source.len() {
        return None;
    }
    let cursor = identifier_at(source, offset)?;
    let tokens = chain_at(source, offset)?;
    let cursor_index = tokens.iter().position(|token| token.span == cursor)?;

    let mut first = 0;
    while first < tokens.len()
        && matches!(token_text(source, &tokens[first]), "this" | "super")
    {
        first += 1;
    }
    if first > cursor_index || tokens.len() - first < 2 {
        return None;
    }
    let index = cursor_index - first;
    if index == 0 {
        return None;
    }

    let receiver_written = token_text(source, &tokens[first]).to_string();
    let receiver = if tokens[first].call {
        property_name(&receiver_written)
    } else {
        receiver_written.clone()
    };
    let fields = tokens[first + 1..]
        .iter()
        .map(|token| {
            let written = token_text(source, token).to_string();
            let accessor = token.call || is_getter(&written);
            let name = if accessor {
                property_name(&written)
            } else {
                written.clone()
            };
            FieldAccess {
                name,
                written,
                span: token.span,
                accessor,
            }
        })
        .collect();

    Some(BindingReference {
        receiver,
        receiver_written,
        receiver_span: tokens[first].span,
        fields,
        index: index - 1,
    })
}

// ---------------------------------------------------------------------------
// Resolution
// ---------------------------------------------------------------------------

/// The XML declaration a binding field points at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Destination {
    /// Layout file that owns the destination element.
    pub layout_file: String,
    /// Binding class the field belongs to.
    pub class_name: String,
    /// Field that was resolved (the last property of the chain).
    pub field: String,
    /// Android id, when the destination is a view with one.
    pub id: Option<String>,
    /// Span of the destination start tag.
    pub element: Span,
    /// Span of the destination's id value, when it has one.
    pub id_span: Option<Span>,
    /// Position of the destination start tag.
    pub position: Position,
    /// Properties walked, including include hops.
    pub path: Vec<String>,
}

/// Why a reference could not be resolved.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ResolveError {
    /// The cursor is not on a binding property.
    NoReference,
    /// No binding variable with that name is declared in the source.
    UnknownReceiver(String),
    /// Several declarations of one name disagree about the binding class.
    AmbiguousReceiver(String),
    /// The layout that generates the class was not loaded into the set.
    LayoutNotLoaded(String),
    /// The layout disables view binding with `tools:viewBindingIgnore`.
    Ignored(String),
    /// The field does not exist on the binding class.
    UnknownField { class_name: String, field: String },
    /// A field resolved to a view, but the chain continues into it.
    NotAView { class_name: String, field: String },
    /// An include has no `layout` attribute to follow.
    UnknownIncludeLayout(String),
}

impl fmt::Display for ResolveError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ResolveError::NoReference => write!(formatter, "the cursor is not on a binding property"),
            ResolveError::UnknownReceiver(name) => {
                write!(formatter, "no binding variable named {name}")
            }
            ResolveError::AmbiguousReceiver(name) => {
                write!(formatter, "{name} is declared with more than one binding class")
            }
            ResolveError::LayoutNotLoaded(class) => {
                write!(formatter, "no layout for binding class {class} is loaded")
            }
            ResolveError::Ignored(file) => {
                write!(formatter, "{file} disables view binding")
            }
            ResolveError::UnknownField { class_name, field } => {
                write!(formatter, "{class_name} has no field {field}")
            }
            ResolveError::NotAView { class_name, field } => {
                write!(formatter, "{field} is a view on {class_name} and has no members")
            }
            ResolveError::UnknownIncludeLayout(field) => {
                write!(formatter, "include field {field} has no layout attribute")
            }
        }
    }
}

impl std::error::Error for ResolveError {}

/// Resolves a field chain starting at a binding class.
///
/// Every step must be a view field, an include field or `root`; an include
/// continues the walk in the included layout. The last step is the
/// destination, so a chain that continues past a view fails with
/// [`ResolveError::NotAView`].
pub fn resolve_chain(
    class_name: &str,
    fields: &[&str],
    layouts: &LayoutSet,
) -> Result<Destination, ResolveError> {
    if fields.is_empty() {
        return Err(ResolveError::NoReference);
    }
    let mut layout = layouts
        .by_class(class_name)
        .ok_or_else(|| ResolveError::LayoutNotLoaded(class_name.to_string()))?;
    if layout.ignored {
        return Err(ResolveError::Ignored(layout.file_name.clone()));
    }

    let mut path: Vec<String> = Vec::new();
    for (index, field) in fields.iter().enumerate() {
        path.push((*field).to_string());
        let last = index + 1 == fields.len();

        if let Some(view) = layout.view_field(field) {
            if !last {
                return Err(ResolveError::NotAView {
                    class_name: layout.class_name.clone(),
                    field: (*field).to_string(),
                });
            }
            return Ok(Destination {
                layout_file: layout.file_name.clone(),
                class_name: layout.class_name.clone(),
                field: (*field).to_string(),
                id: Some(view.id.clone()),
                element: view.element,
                id_span: Some(view.id_span),
                position: view.position,
                path,
            });
        }

        if *field == "root" {
            let root = layout.root_element().ok_or_else(|| ResolveError::UnknownField {
                class_name: layout.class_name.clone(),
                field: (*field).to_string(),
            })?;
            if !last {
                return Err(ResolveError::NotAView {
                    class_name: layout.class_name.clone(),
                    field: (*field).to_string(),
                });
            }
            return Ok(Destination {
                layout_file: layout.file_name.clone(),
                class_name: layout.class_name.clone(),
                field: (*field).to_string(),
                id: None,
                element: root.span,
                id_span: None,
                position: root.position,
                path,
            });
        }

        if let Some(include) = layout.include_field(field) {
            if last {
                return Ok(Destination {
                    layout_file: layout.file_name.clone(),
                    class_name: layout.class_name.clone(),
                    field: include.field.clone(),
                    id: include.id.clone(),
                    element: include.element,
                    id_span: None,
                    position: include.position,
                    path,
                });
            }
            let included = include
                .layout
                .clone()
                .ok_or_else(|| ResolveError::UnknownIncludeLayout(include.field.clone()))?;
            layout = layouts
                .get(&included)
                .ok_or_else(|| ResolveError::LayoutNotLoaded(included.clone()))?;
            if layout.ignored {
                return Err(ResolveError::Ignored(layout.file_name.clone()));
            }
            continue;
        }

        return Err(ResolveError::UnknownField {
            class_name: layout.class_name.clone(),
            field: (*field).to_string(),
        });
    }
    Err(ResolveError::NoReference)
}

/// Resolves one field of a binding class.
pub fn resolve_field(
    class_name: &str,
    field: &str,
    layouts: &LayoutSet,
) -> Result<Destination, ResolveError> {
    resolve_chain(class_name, &[field], layouts)
}

/// Resolves the binding reference under a cursor against loaded layouts.
pub fn resolve_reference(
    source: &str,
    offset: usize,
    layouts: &LayoutSet,
) -> Result<Destination, ResolveError> {
    let reference = reference_at(source, offset).ok_or(ResolveError::NoReference)?;
    let variables = binding_variables(source);

    let mut classes: Vec<&str> = Vec::new();
    for variable in variables
        .iter()
        .filter(|variable| variable.name == reference.receiver)
    {
        if !classes.contains(&variable.class_name.as_str()) {
            classes.push(&variable.class_name);
        }
    }
    if classes.is_empty() {
        // `_binding` and `binding` are the usual fragment pair; either spelling
        // may be the one that carries the type.
        let alternate = match reference.receiver.strip_prefix('_') {
            Some(stripped) => stripped.to_string(),
            None => format!("_{}", reference.receiver),
        };
        for variable in variables
            .iter()
            .filter(|variable| variable.name == alternate)
        {
            if !classes.contains(&variable.class_name.as_str()) {
                classes.push(&variable.class_name);
            }
        }
    }

    match classes.len() {
        0 => Err(ResolveError::UnknownReceiver(reference.receiver)),
        1 => {
            let fields: Vec<&str> = reference.fields[..=reference.index]
                .iter()
                .map(|field| field.name.as_str())
                .collect();
            resolve_chain(classes[0], &fields, layouts)
        }
        _ => Err(ResolveError::AmbiguousReceiver(reference.receiver)),
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    const MAIN_XML: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<LinearLayout xmlns:android="http://schemas.android.com/apk/res/android"
    xmlns:tools="http://schemas.android.com/tools"
    android:id="@+id/container"
    android:layout_width="match_parent"
    android:layout_height="match_parent"
    android:orientation="vertical">

    <!-- A comment with a fake <TextView android:id="@+id/commented"/> view. -->
    <TextView
        android:id="@+id/user_name"
        android:layout_width="wrap_content"
        android:layout_height="wrap_content"/>

    <include
        android:id="@+id/header"
        layout="@layout/header"/>

    <include layout="@layout/footer"/>

    <FrameLayout
        android:id="@id/content"
        android:layout_width="match_parent"
        android:layout_height="0dp"
        tools:visibility="gone">
        <Button
            android:id="@+id/button1"
            android:layout_width="wrap_content"
            android:layout_height="wrap_content"/>
    </FrameLayout>
</LinearLayout>"#;

    const HEADER_XML: &str = r#"<merge xmlns:android="http://schemas.android.com/apk/res/android">
    <TextView android:id="@+id/title"/>
</merge>"#;

    const FOOTER_XML: &str = r#"<FrameLayout xmlns:android="http://schemas.android.com/apk/res/android">
    <TextView android:id="@+id/footer_text"/>
</FrameLayout>"#;

    const KOTLIN_SOURCE: &str = r#"package com.example.app

import com.example.app.databinding.ActivityMainBinding

class MainActivity : AppCompatActivity() {
    private lateinit var binding: ActivityMainBinding

    fun bind() {
        binding = ActivityMainBinding.inflate(layoutInflater)
        binding.userName.text = "Ada"
        binding.header.title.text = "Profile"
        binding?.button1?.isEnabled = true
    }
}"#;

    fn main_layout() -> LayoutBinding {
        parse_layout("activity_main.xml", MAIN_XML).unwrap()
    }

    fn layout_set() -> LayoutSet {
        let mut layouts = LayoutSet::new();
        layouts.parse("activity_main.xml", MAIN_XML).unwrap();
        layouts.parse("header.xml", HEADER_XML).unwrap();
        layouts.parse("footer.xml", FOOTER_XML).unwrap();
        layouts
    }

    fn cursor(source: &str, needle: &str) -> usize {
        source.find(needle).unwrap() + 1
    }

    // -- layout naming ------------------------------------------------------

    #[test]
    fn class_names_follow_the_layout_file() {
        assert_eq!(
            binding_class_name("activity_main.xml").as_deref(),
            Some("ActivityMainBinding")
        );
        assert_eq!(
            binding_class_name("fragment_user_profile.xml").as_deref(),
            Some("FragmentUserProfileBinding")
        );
        assert_eq!(
            binding_class_name("button2_row.xml").as_deref(),
            Some("Button2RowBinding")
        );
    }

    #[test]
    fn class_names_accept_paths_and_bare_names() {
        assert_eq!(
            binding_class_name("res/layout/item_card.xml").as_deref(),
            Some("ItemCardBinding")
        );
        assert_eq!(
            binding_class_name("res\\layout\\item_card").as_deref(),
            Some("ItemCardBinding")
        );
        assert_eq!(binding_class_name(".xml"), None);
        assert_eq!(layout_name("res/layout/main.xml").as_deref(), Some("main"));
    }

    #[test]
    fn field_names_are_camel_case() {
        assert_eq!(field_name("user_name"), "userName");
        assert_eq!(field_name("button1"), "button1");
        assert_eq!(field_name("first_name_2"), "firstName2");
        assert_eq!(field_name("foo.bar-baz"), "fooBarBaz");
        assert_eq!(field_name("1button"), "_1button");
        assert_eq!(field_name(""), "_");
    }

    // -- layout parsing -----------------------------------------------------

    #[test]
    fn parse_collects_view_fields_with_spans() {
        let binding = main_layout();
        assert_eq!(binding.class_name, "ActivityMainBinding");
        assert_eq!(binding.root_tag.as_deref(), Some("LinearLayout"));
        assert_eq!(
            binding.fields.iter().map(|view| view.field.as_str()).collect::<Vec<_>>(),
            vec!["container", "userName", "content", "button1"]
        );
        let user_name = binding.view_field("userName").unwrap();
        assert_eq!(user_name.id, "user_name");
        assert_eq!(user_name.tag, "TextView");
        assert_eq!(user_name.id_span.text(MAIN_XML).unwrap(), "@+id/user_name");
        assert!(user_name
            .element
            .text(MAIN_XML)
            .unwrap()
            .starts_with("<TextView"));
        let content = binding.view_field("content").unwrap();
        assert_eq!(content.id_span.text(MAIN_XML).unwrap(), "@id/content");
    }

    #[test]
    fn parse_skips_comments_and_framework_ids() {
        let binding = main_layout();
        assert!(binding.view_field("commented").is_none());
        let xml = r#"<ListView xmlns:android="http://schemas.android.com/apk/res/android"
            android:id="@android:id/list"/>"#;
        let binding = parse_layout("list.xml", xml).unwrap();
        assert!(binding.fields.is_empty());
    }

    #[test]
    fn parse_reads_single_quoted_attributes() {
        let xml = "<FrameLayout xmlns:android='http://schemas.android.com/apk/res/android' \
                   android:id='@+id/wrapper'/>";
        let binding = parse_layout("wrapper.xml", xml).unwrap();
        let field = binding.view_field("wrapper").unwrap();
        assert_eq!(field.id, "wrapper");
        assert_eq!(field.id_span.text(xml).unwrap(), "@+id/wrapper");
    }

    #[test]
    fn parse_records_includes() {
        let binding = main_layout();
        assert_eq!(binding.includes.len(), 2);
        let header = binding.include_field("header").unwrap();
        assert_eq!(header.layout.as_deref(), Some("header"));
        assert_eq!(header.class_name.as_deref(), Some("HeaderBinding"));
        assert_eq!(header.id.as_deref(), Some("header"));
        assert!(header.element.text(MAIN_XML).unwrap().starts_with("<include"));
        let footer = binding.include_field("footer").unwrap();
        assert_eq!(footer.layout.as_deref(), Some("footer"));
        assert_eq!(footer.id, None);
    }

    #[test]
    fn parse_marks_merge_roots() {
        let binding = parse_layout("header.xml", HEADER_XML).unwrap();
        assert!(binding.merged);
        assert_eq!(binding.root_tag.as_deref(), Some("merge"));
        assert!(binding.root_element().is_none());
        assert_eq!(binding.view_field("title").unwrap().id, "title");
    }

    #[test]
    fn parse_sees_through_the_data_binding_wrapper() {
        let xml = r#"<layout xmlns:android="http://schemas.android.com/apk/res/android">
    <data>
        <variable name="title" type="String"/>
    </data>
    <LinearLayout android:id="@+id/root_view">
        <TextView android:id="@+id/heading"/>
    </LinearLayout>
</layout>"#;
        let binding = parse_layout("fragment_page.xml", xml).unwrap();
        assert_eq!(binding.root_tag.as_deref(), Some("LinearLayout"));
        assert!(!binding.merged);
        assert_eq!(
            binding.fields.iter().map(|view| view.field.as_str()).collect::<Vec<_>>(),
            vec!["rootView", "heading"]
        );
        assert_eq!(
            binding.root_element().unwrap().span.text(xml).unwrap(),
            "<LinearLayout android:id=\"@+id/root_view\">"
        );
    }

    #[test]
    fn parse_honours_view_binding_ignore() {
        let ignored = r#"<LinearLayout xmlns:android="http://schemas.android.com/apk/res/android"
            xmlns:tools="http://schemas.android.com/tools"
            tools:viewBindingIgnore="true">
            <TextView android:id="@+id/name"/>
        </LinearLayout>"#;
        assert!(parse_layout("ignored.xml", ignored).unwrap().ignored);

        let kept = ignored.replace("true", "false");
        assert!(!parse_layout("kept.xml", &kept).unwrap().ignored);

        let wrapper = format!(
            "<layout xmlns:tools=\"http://schemas.android.com/tools\" tools:viewBindingIgnore=\"true\">{}</layout>",
            "<TextView android:id=\"@+id/x\"/>"
        );
        assert!(parse_layout("wrapped.xml", &wrapper).unwrap().ignored);
    }

    #[test]
    fn parse_records_duplicate_field_names() {
        let xml = r#"<LinearLayout xmlns:android="http://schemas.android.com/apk/res/android">
            <TextView android:id="@+id/user_name"/>
            <Button android:id="@+id/userName"/>
        </LinearLayout>"#;
        let binding = parse_layout("dup.xml", xml).unwrap();
        assert_eq!(binding.fields.len(), 1);
        assert_eq!(binding.fields[0].tag, "TextView");
        assert_eq!(binding.duplicates.len(), 1);
        assert_eq!(binding.duplicates[0].tag, "Button");
    }

    #[test]
    fn positions_are_one_based_with_crlf() {
        let xml = "<?xml version=\"1.0\"?>\r\n<!-- hi -->\r\n<LinearLayout>\r\n    <TextView android:id=\"@+id/name\"/>\r\n</LinearLayout>";
        let binding = parse_layout("main.xml", xml).unwrap();
        assert_eq!(
            binding.view_field("name").unwrap().position,
            Position::new(4, 5)
        );
    }

    #[test]
    fn unicode_before_a_view_does_not_break_spans() {
        let xml = "<LinearLayout>\n    <!-- \u{1F600} -->\n    <TextView android:id=\"@+id/name\"/>\n</LinearLayout>";
        let binding = parse_layout("main.xml", xml).unwrap();
        let view = binding.view_field("name").unwrap();
        assert_eq!(view.position, Position::new(3, 5));
        assert_eq!(
            view.element.text(xml).unwrap(),
            "<TextView android:id=\"@+id/name\"/>"
        );
        assert_eq!(view.id_span.text(xml).unwrap(), "@+id/name");
    }

    // -- malformed input ----------------------------------------------------

    #[test]
    fn malformed_documents_return_errors() {
        assert_eq!(
            parse_layout("a.xml", "").unwrap_err().kind,
            LayoutErrorKind::Empty
        );
        assert_eq!(
            parse_layout("a.xml", "<LinearLayout>").unwrap_err().kind,
            LayoutErrorKind::UnclosedTag
        );
        assert_eq!(
            parse_layout("a.xml", "<LinearLayout></FrameLayout>")
                .unwrap_err()
                .kind,
            LayoutErrorKind::MismatchedTag
        );
        assert_eq!(
            parse_layout("a.xml", "<LinearLayout android:id=\"@+id/x>")
                .unwrap_err()
                .kind,
            LayoutErrorKind::UnterminatedAttribute
        );
        assert_eq!(
            parse_layout("a.xml", "<!-- unclosed").unwrap_err().kind,
            LayoutErrorKind::UnterminatedComment
        );
        assert_eq!(
            parse_layout("a.xml", "<a/><b/>").unwrap_err().kind,
            LayoutErrorKind::MultipleRoots
        );
        assert_eq!(
            parse_layout("a.xml", "<").unwrap_err().kind,
            LayoutErrorKind::MalformedTag
        );
        assert_eq!(
            parse_layout(".xml", "<a/>").unwrap_err().kind,
            LayoutErrorKind::InvalidLayoutName
        );
    }

    #[test]
    fn truncated_layouts_never_panic() {
        for end in 0..=MAIN_XML.len() {
            if MAIN_XML.is_char_boundary(end) {
                let _ = parse_layout("activity_main.xml", &MAIN_XML[..end]);
            }
        }
    }

    #[test]
    fn junk_inputs_never_panic() {
        let inputs = [
            "",
            "<",
            "<>",
            "</>",
            "<a",
            "<a b",
            "<a b=",
            "<a b='",
            "<a b='c'",
            "<a><b></a>",
            "<a/><b/>",
            "<!---->",
            "<a><!-- x --></a>",
            "\u{1F600}<a/>",
            "<a \u{1F600}='x'/>",
            "<include layout='@layout/x'/>",
        ];
        for input in inputs {
            let _ = parse_layout("junk.xml", input);
            let _ = binding_variables(input);
            let _ = reference_at(input, 0);
        }
    }

    // -- layout set ---------------------------------------------------------

    #[test]
    fn layout_set_indexes_by_name_and_class() {
        let layouts = layout_set();
        assert_eq!(layouts.len(), 3);
        assert_eq!(
            layouts.names().collect::<Vec<_>>(),
            vec!["activity_main", "footer", "header"]
        );
        assert_eq!(
            layouts.by_class("ActivityMainBinding").unwrap().layout,
            "activity_main"
        );
        assert!(layouts.get("missing").is_none());
        assert!(!layouts.is_empty());
    }

    #[test]
    fn layout_set_replaces_a_layout_with_the_same_name() {
        let mut layouts = LayoutSet::new();
        layouts.parse("main.xml", "<FrameLayout/>").unwrap();
        let replaced = layouts
            .insert(parse_layout("main.xml", "<LinearLayout/>").unwrap());
        assert_eq!(replaced.unwrap().root_tag.as_deref(), Some("FrameLayout"));
        assert_eq!(
            layouts.get("main").unwrap().root_tag.as_deref(),
            Some("LinearLayout")
        );
        assert!(layouts.parse("bad.xml", "<").is_err());
        assert_eq!(layouts.len(), 1);
    }

    // -- source variables ---------------------------------------------------

    #[test]
    fn binding_variables_find_kotlin_and_java_declarations() {
        let variables = binding_variables(KOTLIN_SOURCE);
        assert_eq!(
            variables,
            vec![BindingVariable {
                name: "binding".to_string(),
                class_name: "ActivityMainBinding".to_string(),
                span: Span::new(
                    KOTLIN_SOURCE.find("binding: ActivityMainBinding").unwrap(),
                    KOTLIN_SOURCE.find("binding: ActivityMainBinding").unwrap() + 7
                ),
            }]
        );

        let java = "ActivityMainBinding binding = ActivityMainBinding.inflate(getLayoutInflater());";
        assert_eq!(binding_variables(java)[0].name, "binding");

        let fragment = "private var _binding: FragmentHomeBinding? = null;";
        let variables = binding_variables(fragment);
        assert_eq!(variables.len(), 1);
        assert_eq!(variables[0].name, "_binding");
        assert_eq!(variables[0].class_name, "FragmentHomeBinding");
    }

    #[test]
    fn binding_variables_ignore_imports_and_comments() {
        let source = "import com.example.databinding.ActivityMainBinding\n// val binding = ActivityMainBinding\nval other = 1\n";
        assert!(binding_variables(source).is_empty());
    }

    // -- references ---------------------------------------------------------

    #[test]
    fn reference_at_finds_a_simple_field() {
        let offset = cursor(KOTLIN_SOURCE, "userName");
        let reference = reference_at(KOTLIN_SOURCE, offset).unwrap();
        assert_eq!(reference.receiver, "binding");
        assert_eq!(reference.receiver_span.text(KOTLIN_SOURCE).unwrap(), "binding");
        assert_eq!(reference.fields[0].name, "userName");
        // The full chain `.text` is kept; the cursor index says which member
        // the user asked about.
        assert_eq!(reference.index, 0);
    }

    #[test]
    fn reference_at_walks_a_chain_and_tracks_the_cursor() {
        let offset = cursor(KOTLIN_SOURCE, "header");
        let reference = reference_at(KOTLIN_SOURCE, offset).unwrap();
        assert_eq!(
            reference.fields.iter().map(|field| field.name.as_str()).collect::<Vec<_>>(),
            vec!["header", "title", "text"]
        );
        assert_eq!(reference.index, 0);

        let offset = cursor(KOTLIN_SOURCE, "title");
        assert_eq!(reference_at(KOTLIN_SOURCE, offset).unwrap().index, 1);
    }

    #[test]
    fn reference_at_understands_safe_calls_and_accessors() {
        let offset = cursor(KOTLIN_SOURCE, "button1");
        let reference = reference_at(KOTLIN_SOURCE, offset).unwrap();
        assert_eq!(
            reference.fields.iter().map(|field| field.name.as_str()).collect::<Vec<_>>(),
            vec!["button1", "isEnabled"]
        );

        let java = "ActivityMainBinding binding = ActivityMainBinding.inflate(getLayoutInflater());\nbinding.getUserName().setText(\"Ada\");";
        let offset = cursor(java, "getUserName");
        let reference = reference_at(java, offset).unwrap();
        assert!(reference.fields[0].accessor);
        assert_eq!(reference.fields[0].name, "userName");
        assert_eq!(reference.fields[0].written, "getUserName");

        let getter = "binding.getURL().open();";
        let reference = reference_at(getter, cursor(getter, "getURL")).unwrap();
        assert_eq!(reference.fields[0].name, "URL");

        let receiver = "getBinding().userName";
        let reference = reference_at(receiver, cursor(receiver, "userName")).unwrap();
        assert_eq!(reference.receiver, "binding");
    }

    #[test]
    fn reference_at_rejects_receivers_and_plain_words() {
        assert_eq!(reference_at("binding.userName", 0), None);
        assert_eq!(reference_at("val userName = 1", 5), None);
        assert_eq!(reference_at("flag ? binding.userName : other", 14), None);
        assert_eq!(reference_at("", 0), None);
        assert_eq!(reference_at("binding.userName", 9999), None);
    }

    // -- resolution ---------------------------------------------------------

    #[test]
    fn resolve_navigates_to_the_xml_view() {
        let layouts = layout_set();
        let destination =
            resolve_reference(KOTLIN_SOURCE, cursor(KOTLIN_SOURCE, "userName"), &layouts).unwrap();
        assert_eq!(destination.layout_file, "activity_main.xml");
        assert_eq!(destination.class_name, "ActivityMainBinding");
        assert_eq!(destination.field, "userName");
        assert_eq!(destination.id.as_deref(), Some("user_name"));
        assert_eq!(
            destination.element.text(MAIN_XML).unwrap().lines().next(),
            Some("<TextView")
        );
        assert_eq!(
            destination.id_span.unwrap().text(MAIN_XML).unwrap(),
            "@+id/user_name"
        );
        assert_eq!(destination.path, vec!["userName"]);
        assert_eq!(destination.position, Position::new(10, 5));
    }

    #[test]
    fn resolve_follows_include_chains() {
        let layouts = layout_set();
        let destination =
            resolve_reference(KOTLIN_SOURCE, cursor(KOTLIN_SOURCE, "title"), &layouts).unwrap();
        assert_eq!(destination.layout_file, "header.xml");
        assert_eq!(destination.field, "title");
        assert_eq!(destination.id.as_deref(), Some("title"));
        assert_eq!(destination.path, vec!["header", "title"]);

        let header_only =
            resolve_reference(KOTLIN_SOURCE, cursor(KOTLIN_SOURCE, "header"), &layouts).unwrap();
        assert_eq!(header_only.layout_file, "activity_main.xml");
        assert_eq!(header_only.field, "header");
        assert_eq!(header_only.id.as_deref(), Some("header"));
        assert_eq!(header_only.path, vec!["header"]);
    }

    #[test]
    fn resolve_finds_the_root_element() {
        let layouts = layout_set();
        let source = "val binding = ActivityMainBinding.inflate(layoutInflater)\nbinding.root.isVisible = true";
        let destination = resolve_reference(source, cursor(source, "root"), &layouts).unwrap();
        assert_eq!(destination.field, "root");
        assert_eq!(destination.id, None);
        assert!(destination
            .element
            .text(MAIN_XML)
            .unwrap()
            .starts_with("<LinearLayout"));
    }

    #[test]
    fn resolve_reports_unknown_fields_and_receivers() {
        let layouts = layout_set();
        let source = "val binding = ActivityMainBinding.inflate(layoutInflater)\nbinding.missing.text = \"x\"";
        assert_eq!(
            resolve_reference(source, cursor(source, "missing"), &layouts),
            Err(ResolveError::UnknownField {
                class_name: "ActivityMainBinding".to_string(),
                field: "missing".to_string(),
            })
        );

        let unknown = "other.userName";
        assert_eq!(
            resolve_reference(unknown, cursor(unknown, "userName"), &layouts),
            Err(ResolveError::UnknownReceiver("other".to_string()))
        );

        assert_eq!(
            resolve_reference("val x = 1", 4, &layouts),
            Err(ResolveError::NoReference)
        );
    }

    #[test]
    fn resolve_stops_when_a_view_has_members() {
        let layouts = layout_set();
        let source = "val binding = ActivityMainBinding.inflate(layoutInflater)\nbinding.userName.text = \"Ada\"";
        assert_eq!(
            resolve_reference(source, cursor(source, "text"), &layouts),
            Err(ResolveError::NotAView {
                class_name: "ActivityMainBinding".to_string(),
                field: "userName".to_string(),
            })
        );
    }

    #[test]
    fn resolve_reports_ignored_layouts() {
        let mut layouts = LayoutSet::new();
        let xml = r#"<LinearLayout xmlns:android="http://schemas.android.com/apk/res/android"
            xmlns:tools="http://schemas.android.com/tools"
            tools:viewBindingIgnore="true">
            <TextView android:id="@+id/name"/>
        </LinearLayout>"#;
        layouts.parse("ignored.xml", xml).unwrap();
        let source = "val binding = IgnoredBinding.inflate(inflater)\nbinding.name";
        assert_eq!(
            resolve_reference(source, cursor(source, "name"), &layouts),
            Err(ResolveError::Ignored("ignored.xml".to_string()))
        );
    }

    #[test]
    fn resolve_falls_back_between_binding_and_underscore_binding() {
        let mut layouts = LayoutSet::new();
        layouts
            .parse(
                "fragment_home.xml",
                r#"<FrameLayout xmlns:android="http://schemas.android.com/apk/res/android">
                    <TextView android:id="@+id/greeting"/>
                </FrameLayout>"#,
            )
            .unwrap();
        let source = "private var _binding: FragmentHomeBinding? = null\nprivate val binding get() = _binding!!\n\nfun show() {\n    binding.greeting.text = \"hi\"\n}";
        let destination = resolve_reference(source, cursor(source, "greeting"), &layouts).unwrap();
        assert_eq!(destination.layout_file, "fragment_home.xml");
        assert_eq!(destination.id.as_deref(), Some("greeting"));
    }

    #[test]
    fn resolve_reports_ambiguous_receivers() {
        let mut layouts = LayoutSet::new();
        layouts.parse("a.xml", "<FrameLayout/>").unwrap();
        layouts.parse("b.xml", "<FrameLayout/>").unwrap();
        let source = "val binding = ABinding.inflate(inflater)\nbinding = BBinding.inflate(inflater)\nbinding.thing";
        assert_eq!(
            resolve_reference(source, cursor(source, "thing"), &layouts),
            Err(ResolveError::AmbiguousReceiver("binding".to_string()))
        );
    }

    #[test]
    fn resolve_field_is_a_single_step_shortcut() {
        let layouts = layout_set();
        let destination = resolve_field("HeaderBinding", "title", &layouts).unwrap();
        assert_eq!(destination.layout_file, "header.xml");
        assert_eq!(destination.path, vec!["title"]);
        assert_eq!(
            resolve_field("HeaderBinding", "root", &layouts),
            Err(ResolveError::UnknownField {
                class_name: "HeaderBinding".to_string(),
                field: "root".to_string(),
            })
        );
    }

    #[test]
    fn layout_errors_display_their_position() {
        let error = parse_layout("a.xml", "<a><b></a>").unwrap_err();
        let text = error.to_string();
        assert!(text.contains("line 1"), "{text}");
        assert!(text.contains("column"), "{text}");
    }
}
