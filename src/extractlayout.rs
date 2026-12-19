//! Extract a selected layout subtree into a reusable included layout
//! (catalog RS-528).
//!
//! "Extract layout" is the refactoring Android Studio offers from the layout
//! editor: a view subtree is moved into its own file under `res/layout/` and
//! the original document keeps an `<include>` pointing at it. This module is
//! the headless model behind that action - no editor, no rendering, no I/O:
//!
//! 1. [`parse`] reads a layout document into a tolerant tree with CHARACTER
//!    spans (the editor's coordinates).
//! 2. A [`Selection`] picks one element by id or by offset.
//! 3. [`extract`] / [`extract_with`] produce an [`ExtractPlan`]: the new
//!    layout document, the rewritten source and any warnings.
//!
//! The inflation direction (`<include>` -> content) is a different feature in
//! `layoutinclude`; this module only does the extraction direction.
//!
//! # 1. Input format
//!
//! Android layout XML, read with the same tolerant subset the editor accepts:
//! declaration, comments, CDATA, DOCTYPE, single or double quotes, unquoted
//! values, valueless attributes, self-closing tags, unclosed tags, stray
//! closing tags and duplicate attributes. Mismatched closing tags pop the
//! innermost open element, and unclosed elements end at end of input. Nothing
//! here rejects a document for being malformed; a selection that cannot be
//! satisfied is reported as an [`ExtractError`] instead.
//!
//! Attribute values are kept verbatim as XML text: entities such as `&amp;`
//! survive an extraction unchanged. [`escape_attr`] and [`escape_text`] are
//! provided for callers that build values from plain text.
//!
//! # 2. Selections
//!
//! ```text
//! Selection::Id("header")        @+id/header, @id/header and header all match
//! Selection::Id("@+id/header")   the raw attribute form also works
//! Selection::Offset(1234)        the innermost element containing char 1234
//! ```
//!
//! An id that appears zero times is [`ExtractError::SelectionNotFound`]; more
//! than once is [`ExtractError::AmbiguousSelection`] because Android's
//! `findViewById` would only ever return the first.
//!
//! # 3. Output
//!
//! [`ExtractPlan::new_layout`] is the content of `res/layout/<name>.xml`:
//!
//! ```xml
//! <?xml version="1.0" encoding="utf-8"?>
//! <FrameLayout xmlns:android="http://schemas.android.com/apk/res/android"
//!     android:id="@+id/header"
//!     android:background="@color/header">
//!     <ImageView ... />
//! </FrameLayout>
//! ```
//!
//! * Namespace prefixes used inside the subtree but declared on an ancestor
//!   are copied to the new root ([`ExtractPlan::added_namespaces`] lists them).
//!   Declarations already present inside the subtree are never duplicated.
//! * Layout parameters (`android:layout_*`, `app:layout_*`, `tools:layout_*`)
//!   move to the `<include>` tag by default because they describe the view's
//!   place in its old parent, not inside the new file.
//!
//! [`ExtractPlan::updated_source`] is the original document with exactly the
//! selected element's source range replaced by:
//!
//! ```xml
//! <include layout="@layout/header"
//!     android:layout_width="match_parent"
//!     android:layout_height="64dp"/>
//! ```
//!
//! (on one line in the actual output). If a moved attribute relies on a
//! namespace only declared on the removed element, that declaration is added
//! to the `<include>` tag so the rewritten document stays valid.
//!
//! The module is std-only and self-contained, so it compiles as its own crate
//! root: `rustc --edition 2021 --test src/extractlayout.rs`.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

/// Indentation used when rendering the extracted layout by default.
pub const INDENT: &str = "    ";

/// The XML declaration written at the top of the extracted layout.
pub const XML_HEADER: &str = "<?xml version=\"1.0\" encoding=\"utf-8\"?>";

/// The Android framework namespace.
pub const ANDROID_NAMESPACE: &str = "http://schemas.android.com/apk/res/android";

/// The project resource namespace (`app` attributes).
pub const APP_NAMESPACE: &str = "http://schemas.android.com/apk/res-auto";

/// The design-time tools namespace.
pub const TOOLS_NAMESPACE: &str = "http://schemas.android.com/tools";

// ---------------------------------------------------------------------------
// Attributes
// ---------------------------------------------------------------------------

/// One attribute of a start tag.
///
/// `value` is the raw XML text between the quotes, so entities stay encoded.
/// `quote` is the quote character that surrounded it (`"` for unquoted
/// values, which the renderer then quotes).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Attribute {
    /// Qualified name as written, e.g. `android:layout_width`.
    pub name: String,
    /// Raw value between the quotes, unmodified.
    pub value: String,
    /// Quote character used in the source (`"` or `'`; `"` when unquoted).
    pub quote: char,
}

impl Attribute {
    /// Name without its namespace prefix: `android:layout_width` -> `layout_width`.
    pub fn local_name(&self) -> &str {
        match self.name.rsplit_once(':') {
            Some((_, local)) => local,
            None => &self.name,
        }
    }

    /// Namespace prefix, if the attribute is qualified.
    pub fn prefix(&self) -> Option<&str> {
        self.name.split_once(':').map(|(prefix, _)| prefix)
    }

    /// Whether this attribute is an `xmlns` / `xmlns:prefix` declaration.
    pub fn is_namespace_declaration(&self) -> bool {
        self.name == "xmlns" || self.name.starts_with("xmlns:")
    }

    /// Whether this is a layout parameter of the enclosing view group.
    ///
    /// That is any namespaced attribute whose local name starts with
    /// `layout_` (`android:layout_width`, `app:layout_constraintTop_toTopOf`,
    /// `tools:layout_editor_absoluteX`). The bare `layout` attribute of
    /// `<include>` is not one.
    pub fn is_layout_param(&self) -> bool {
        !self.is_namespace_declaration() && self.local_name().starts_with("layout_")
    }
}

/// Render one attribute back to XML, re-quoting when necessary.
fn render_attribute(attribute: &Attribute) -> String {
    let quote = if attribute.quote == '\'' { '\'' } else { '"' };
    let value = if quote == '"' {
        attribute.value.replace('"', "&quot;")
    } else {
        attribute.value.replace('\'', "&apos;")
    };
    format!("{}={}{}{}", attribute.name, quote, value, quote)
}

// ---------------------------------------------------------------------------
// Document model
// ---------------------------------------------------------------------------

/// One child of an element.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Node {
    /// A nested element.
    Element(Element),
    /// Raw text between tags (kept exactly as written).
    Text(String),
    /// A comment, stored without its `<!--` / `-->` markers.
    Comment(String),
    /// CDATA content, stored without its `<![CDATA[` / `]]>` markers.
    Cdata(String),
}

impl Node {
    /// The nested element, when this node is one.
    pub fn as_element(&self) -> Option<&Element> {
        match self {
            Node::Element(element) => Some(element),
            _ => None,
        }
    }
}

/// A parsed element with source spans.
///
/// All offsets are CHARACTER offsets into the parsed document, half-open:
/// `start..end` covers the whole element including its tags.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Element {
    /// Tag name as written, e.g. `LinearLayout` or `androidx.cardview:CardView`.
    pub tag: String,
    /// Attributes in source order, including namespace declarations.
    pub attributes: Vec<Attribute>,
    /// Child nodes in source order.
    pub children: Vec<Node>,
    /// Char offset of the opening `<`.
    pub start: usize,
    /// Char offset just after the start tag's `>`.
    pub open_end: usize,
    /// Char offset of the closing tag's `<`, when there is one.
    pub close_start: Option<usize>,
    /// Char offset just after the element (after `/>`, the closing tag, or
    /// end of input for an unclosed element).
    pub end: usize,
    /// Whether the start tag ended with `/>`.
    pub self_closing: bool,
}

impl Element {
    /// Attribute by exact name, falling back to the local name so a
    /// differently prefixed namespace still matches.
    pub fn attribute(&self, name: &str) -> Option<&Attribute> {
        self.attributes
            .iter()
            .find(|attribute| attribute.name == name)
            .or_else(|| {
                self.attributes
                    .iter()
                    .find(|attribute| attribute.local_name() == name)
            })
    }

    /// Value of an attribute, raw.
    pub fn attribute_value(&self, name: &str) -> Option<&str> {
        self.attribute(name).map(|attribute| attribute.value.as_str())
    }

    /// The raw `android:id` value (`@+id/header`).
    pub fn id(&self) -> Option<&str> {
        self.attribute_value("android:id")
    }

    /// The id without its `@+id/` / `@id/` prefix (`header`).
    pub fn id_name(&self) -> Option<&str> {
        self.id().map(id_name)
    }

    /// Whether this element is a `<merge>` wrapper.
    pub fn is_merge(&self) -> bool {
        self.tag == "merge"
    }

    /// This element or the first descendant whose id is `id`.
    pub fn find_by_id(&self, id: &str) -> Option<&Element> {
        let wanted = id_name(id);
        if self.id_name() == Some(wanted) {
            return Some(self);
        }
        for child in &self.children {
            if let Node::Element(element) = child {
                if let Some(found) = element.find_by_id(wanted) {
                    return Some(found);
                }
            }
        }
        None
    }

    /// How many elements in this subtree carry `id`.
    pub fn count_by_id(&self, id: &str) -> usize {
        let wanted = id_name(id);
        let own = usize::from(self.id_name() == Some(wanted));
        own + self
            .children
            .iter()
            .filter_map(Node::as_element)
            .map(|element| element.count_by_id(wanted))
            .sum::<usize>()
    }

    /// Whether `offset` lies inside this element's source range.
    pub fn contains(&self, offset: usize) -> bool {
        self.start <= offset && offset < self.end
    }

    /// The innermost element containing `offset`.
    pub fn find_by_offset(&self, offset: usize) -> Option<&Element> {
        if !self.contains(offset) {
            return None;
        }
        for child in &self.children {
            if let Node::Element(element) = child {
                if let Some(found) = element.find_by_offset(offset) {
                    return Some(found);
                }
            }
        }
        Some(self)
    }
}

/// A parsed layout document.
///
/// Well-formed layouts have exactly one root; the tolerant reader keeps every
/// top-level element so malformed input is still inspectable.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Document {
    /// Top-level elements in source order.
    pub roots: Vec<Element>,
    /// Length of the source in characters.
    pub source_len: usize,
}

impl Document {
    /// The first top-level element.
    pub fn root(&self) -> Option<&Element> {
        self.roots.first()
    }

    /// The first element carrying `id` anywhere in the document.
    pub fn find_by_id(&self, id: &str) -> Option<&Element> {
        let wanted = id_name(id);
        self.roots.iter().find_map(|root| root.find_by_id(wanted))
    }

    /// How many elements in the document carry `id`.
    pub fn count_by_id(&self, id: &str) -> usize {
        let wanted = id_name(id);
        self.roots
            .iter()
            .map(|root| root.count_by_id(wanted))
            .sum()
    }

    /// The innermost element containing `offset`.
    pub fn find_by_offset(&self, offset: usize) -> Option<&Element> {
        self.roots
            .iter()
            .find_map(|root| root.find_by_offset(offset))
    }
}

// ---------------------------------------------------------------------------
// Tolerant XML reader
// ---------------------------------------------------------------------------

/// Whether `needle` appears at char index `at`.
fn matches_at(chars: &[char], at: usize, needle: &str) -> bool {
    let mut index = at;
    for expected in needle.chars() {
        if chars.get(index) != Some(&expected) {
            return false;
        }
        index += 1;
    }
    true
}

/// First index at or after `from` where `needle` starts.
fn find_seq(chars: &[char], from: usize, needle: &str) -> Option<usize> {
    (from..chars.len()).find(|&index| matches_at(chars, index, needle))
}

/// Locate `terminator` from `from`: `(content_end, index_after_terminator)`.
///
/// An unterminated section runs to end of input.
fn scan_until(chars: &[char], from: usize, terminator: &str) -> (usize, usize) {
    match find_seq(chars, from, terminator) {
        Some(found) => (found, found + terminator.chars().count()),
        None => (chars.len(), chars.len()),
    }
}

/// Char slice as a `String`, clamped to the input.
fn slice(chars: &[char], start: usize, end: usize) -> String {
    let len = chars.len();
    let start = start.min(len);
    let end = end.min(len).max(start);
    chars[start..end].iter().collect()
}

/// Parse a start tag beginning at `start` (which must be `<`).
///
/// Returns the element and the index just after the tag.
fn parse_start_tag(chars: &[char], start: usize) -> (Element, usize) {
    let mut index = start + 1;
    let mut tag = String::new();
    while index < chars.len() && !chars[index].is_whitespace() && !matches!(chars[index], '>' | '/')
    {
        tag.push(chars[index]);
        index += 1;
    }

    let mut attributes = Vec::new();
    let mut self_closing = false;
    loop {
        while index < chars.len() && chars[index].is_whitespace() {
            index += 1;
        }
        if index >= chars.len() {
            break;
        }
        if chars[index] == '>' {
            index += 1;
            break;
        }
        if chars[index] == '/' {
            index += 1;
            self_closing = true;
            if index < chars.len() && chars[index] == '>' {
                index += 1;
            }
            break;
        }

        let mut name = String::new();
        while index < chars.len()
            && !chars[index].is_whitespace()
            && !matches!(chars[index], '=' | '>' | '/')
        {
            name.push(chars[index]);
            index += 1;
        }
        while index < chars.len() && chars[index].is_whitespace() {
            index += 1;
        }

        let mut value = String::new();
        let mut quote = '"';
        if index < chars.len() && chars[index] == '=' {
            index += 1;
            while index < chars.len() && chars[index].is_whitespace() {
                index += 1;
            }
            if index < chars.len() && (chars[index] == '"' || chars[index] == '\'') {
                quote = chars[index];
                index += 1;
                while index < chars.len() && chars[index] != quote {
                    value.push(chars[index]);
                    index += 1;
                }
                if index < chars.len() {
                    index += 1;
                }
            } else {
                while index < chars.len() && !chars[index].is_whitespace() && chars[index] != '>' {
                    value.push(chars[index]);
                    index += 1;
                }
            }
        } else if name.is_empty() {
            // Unknown character with no name consumed: guarantee progress.
            index += 1;
        }

        if !name.is_empty() {
            attributes.push(Attribute { name, value, quote });
        }
    }

    let element = Element {
        tag,
        attributes,
        children: Vec::new(),
        start,
        open_end: index,
        close_start: None,
        end: index,
        self_closing,
    };
    (element, index)
}

fn attach(done: Element, stack: &mut Vec<Element>, roots: &mut Vec<Element>) {
    match stack.last_mut() {
        Some(top) => top.children.push(Node::Element(done)),
        None => roots.push(done),
    }
}

/// Parse a layout document. Never fails; see [`Document`].
pub fn parse(source: &str) -> Document {
    let chars: Vec<char> = source.chars().collect();
    let mut roots: Vec<Element> = Vec::new();
    let mut stack: Vec<Element> = Vec::new();
    let mut index = 0;

    while index < chars.len() {
        if chars[index] != '<' {
            let start = index;
            while index < chars.len() && chars[index] != '<' {
                index += 1;
            }
            let text = slice(&chars, start, index);
            if let Some(top) = stack.last_mut() {
                top.children.push(Node::Text(text));
            }
            continue;
        }

        if matches_at(&chars, index, "<!--") {
            let (content_end, next) = scan_until(&chars, index + 4, "-->");
            let text = slice(&chars, index + 4, content_end);
            if let Some(top) = stack.last_mut() {
                top.children.push(Node::Comment(text));
            }
            index = next;
        } else if matches_at(&chars, index, "<![CDATA[") {
            let (content_end, next) = scan_until(&chars, index + 9, "]]>");
            let text = slice(&chars, index + 9, content_end);
            if let Some(top) = stack.last_mut() {
                top.children.push(Node::Cdata(text));
            }
            index = next;
        } else if matches_at(&chars, index, "<?") {
            index = scan_until(&chars, index + 2, "?>").1;
        } else if matches_at(&chars, index, "<!") {
            index = scan_until(&chars, index + 2, ">").1;
        } else if chars.get(index + 1) == Some(&'/') {
            // Closing tag: close the innermost open element whatever its name.
            let close_start = index;
            let mut end = index + 2;
            while end < chars.len() && chars[end] != '>' {
                end += 1;
            }
            let next = if end < chars.len() { end + 1 } else { end };
            if let Some(mut done) = stack.pop() {
                done.close_start = Some(close_start);
                done.end = next;
                attach(done, &mut stack, &mut roots);
            }
            index = next;
        } else {
            let (element, next) = parse_start_tag(&chars, index);
            index = next;
            if element.self_closing {
                attach(element, &mut stack, &mut roots);
            } else {
                stack.push(element);
            }
        }
    }

    while let Some(mut done) = stack.pop() {
        done.end = chars.len();
        attach(done, &mut stack, &mut roots);
    }

    Document { roots, source_len: chars.len() }
}

// ---------------------------------------------------------------------------
// Names and namespaces
// ---------------------------------------------------------------------------

/// The id without its `@+id/` or `@id/` prefix.
///
/// ```text
/// @+id/header -> header      @id/header -> header      header -> header
/// ```
pub fn id_name(raw: &str) -> &str {
    let raw = raw.trim();
    if let Some(rest) = raw.strip_prefix("@+id/") {
        return rest;
    }
    if let Some(rest) = raw.strip_prefix("@id/") {
        return rest;
    }
    raw
}

/// Whether `name` is a valid Android layout resource name.
///
/// Lowercase ASCII letters, digits and underscores, starting with a letter or
/// underscore (`header`, `item_card`, `_shared`).
pub fn is_valid_layout_name(name: &str) -> bool {
    let mut chars = name.chars();
    let mut has_alphanumeric = match chars.next() {
        Some(first) if first.is_ascii_lowercase() => true,
        Some('_') => false,
        _ => return false,
    };
    for ch in chars {
        if ch.is_ascii_lowercase() || ch.is_ascii_digit() {
            has_alphanumeric = true;
        } else if ch != '_' {
            return false;
        }
    }
    has_alphanumeric
}

/// Normalize a layout reference to its bare resource name.
///
/// Accepts `header`, `header.xml` and `@layout/header`; returns `None` when the
/// result is not a valid layout name.
pub fn normalize_layout_name(raw: &str) -> Option<String> {
    let mut name = raw.trim();
    if let Some(rest) = name.strip_prefix("@layout/") {
        name = rest;
    }
    if let Some(rest) = name.strip_suffix(".xml") {
        name = rest;
    }
    if is_valid_layout_name(name) {
        Some(name.to_string())
    } else {
        None
    }
}

/// Standard URI for the three namespaces layouts normally use.
fn well_known_namespace(prefix: &str) -> Option<&'static str> {
    match prefix {
        "android" => Some(ANDROID_NAMESPACE),
        "app" => Some(APP_NAMESPACE),
        "tools" => Some(TOOLS_NAMESPACE),
        _ => None,
    }
}

/// All in-scope namespace declarations, nearest last (so they win).
fn collect_namespaces<'a>(elements: impl IntoIterator<Item = &'a Element>) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    for element in elements {
        for attribute in &element.attributes {
            if let Some(prefix) = attribute.name.strip_prefix("xmlns:") {
                map.insert(prefix.to_string(), attribute.value.clone());
            } else if attribute.name == "xmlns" {
                map.insert(String::new(), attribute.value.clone());
            }
        }
    }
    map
}

/// Prefixes used by element and attribute names in a subtree.
fn used_prefixes(element: &Element, out: &mut BTreeSet<String>) {
    if let Some((prefix, _)) = element.tag.split_once(':') {
        out.insert(prefix.to_string());
    }
    for attribute in &element.attributes {
        if attribute.is_namespace_declaration() {
            continue;
        }
        if let Some((prefix, _)) = attribute.name.split_once(':') {
            out.insert(prefix.to_string());
        }
    }
    for child in &element.children {
        if let Node::Element(element) = child {
            used_prefixes(element, out);
        }
    }
}

/// Prefixes declared by `xmlns:` attributes anywhere in a subtree.
fn declared_prefixes(element: &Element, out: &mut BTreeSet<String>) {
    for attribute in &element.attributes {
        if let Some(prefix) = attribute.name.strip_prefix("xmlns:") {
            out.insert(prefix.to_string());
        }
    }
    for child in &element.children {
        if let Node::Element(element) = child {
            declared_prefixes(element, out);
        }
    }
}

// ---------------------------------------------------------------------------
// Rendering
// ---------------------------------------------------------------------------

/// Render an element and its children with normalized indentation.
fn render_element(element: &Element, indent: &str, level: usize, out: &mut String) {
    let pad = indent.repeat(level);
    out.push_str(&pad);
    out.push('<');
    out.push_str(&element.tag);
    for attribute in &element.attributes {
        out.push(' ');
        out.push_str(&render_attribute(attribute));
    }

    let has_block_children = element
        .children
        .iter()
        .any(|child| matches!(child, Node::Element(_) | Node::Comment(_)));
    let inline_text: String = element
        .children
        .iter()
        .filter_map(|child| match child {
            Node::Text(text) | Node::Cdata(text) => Some(text.as_str()),
            _ => None,
        })
        .collect::<String>()
        .trim()
        .to_string();

    if !has_block_children {
        if element.self_closing && inline_text.is_empty() {
            out.push_str("/>");
        } else if inline_text.is_empty() {
            out.push_str("></");
            out.push_str(&element.tag);
            out.push('>');
        } else {
            out.push('>');
            out.push_str(&inline_text);
            out.push_str("</");
            out.push_str(&element.tag);
            out.push('>');
        }
        return;
    }

    out.push_str(">\n");
    for child in &element.children {
        match child {
            Node::Element(child_element) => {
                render_element(child_element, indent, level + 1, out);
                out.push('\n');
            }
            Node::Comment(text) => {
                out.push_str(&indent.repeat(level + 1));
                out.push_str("<!--");
                out.push_str(text);
                out.push_str("-->\n");
            }
            Node::Cdata(text) => {
                out.push_str(&indent.repeat(level + 1));
                out.push_str("<![CDATA[");
                out.push_str(text);
                out.push_str("]]>\n");
            }
            Node::Text(text) => {
                let trimmed = text.trim();
                if !trimmed.is_empty() {
                    out.push_str(&indent.repeat(level + 1));
                    out.push_str(trimmed);
                    out.push('\n');
                }
            }
        }
    }
    out.push_str(&pad);
    out.push_str("</");
    out.push_str(&element.tag);
    out.push('>');
}

// ---------------------------------------------------------------------------
// Extraction
// ---------------------------------------------------------------------------

/// Which element to extract.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Selection {
    /// An id, in any of the forms `@+id/name`, `@id/name` or `name`.
    Id(String),
    /// A CHARACTER offset; the innermost element containing it is used.
    Offset(usize),
}

impl Selection {
    /// Select by id.
    pub fn id(name: impl Into<String>) -> Self {
        Selection::Id(name.into())
    }

    /// Select by character offset.
    pub fn offset(offset: usize) -> Self {
        Selection::Offset(offset)
    }
}

/// Behaviour knobs for [`extract_with`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Options {
    /// Move `layout_*` attributes to the `<include>` tag (default `true`).
    pub move_layout_params: bool,
    /// Mirror `android:id` on the `<include>` tag (default `false`).
    pub id_on_include: bool,
    /// Keep `android:id` on the extracted root (default `true`).
    pub keep_id_on_root: bool,
    /// One indentation level used when rendering the new layout.
    pub indent: String,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            move_layout_params: true,
            id_on_include: false,
            keep_id_on_root: true,
            indent: INDENT.to_string(),
        }
    }
}

impl Options {
    /// Default options.
    pub fn new() -> Self {
        Self::default()
    }

    /// Set [`Options::move_layout_params`].
    pub fn move_layout_params(mut self, yes: bool) -> Self {
        self.move_layout_params = yes;
        self
    }

    /// Set [`Options::id_on_include`].
    pub fn id_on_include(mut self, yes: bool) -> Self {
        self.id_on_include = yes;
        self
    }

    /// Set [`Options::keep_id_on_root`].
    pub fn keep_id_on_root(mut self, yes: bool) -> Self {
        self.keep_id_on_root = yes;
        self
    }

    /// Set [`Options::indent`].
    pub fn indent(mut self, indent: impl Into<String>) -> Self {
        self.indent = indent.into();
        self
    }
}

/// A failed extraction. Nothing in this module panics on user input.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExtractError {
    /// The document contains no element at all.
    NoRootElement,
    /// No element matches the id or offset.
    SelectionNotFound(String),
    /// Several elements share the id.
    AmbiguousSelection { id: String, count: usize },
    /// The top-level element cannot be extracted into an included layout.
    CannotExtractRoot,
    /// An `<include>` element cannot be the root of another layout.
    CannotExtractInclude,
    /// The layout name was empty or whitespace.
    EmptyLayoutName,
    /// The layout name is not a valid resource name.
    InvalidLayoutName(String),
}

impl fmt::Display for ExtractError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ExtractError::NoRootElement => write!(f, "the document has no root element"),
            ExtractError::SelectionNotFound(what) => {
                write!(f, "nothing matches the selection: {what}")
            }
            ExtractError::AmbiguousSelection { id, count } => write!(
                f,
                "id '{id}' appears {count} times; select exactly one element"
            ),
            ExtractError::CannotExtractRoot => write!(
                f,
                "the root element cannot be extracted into an included layout"
            ),
            ExtractError::CannotExtractInclude => write!(
                f,
                "an <include> element cannot be extracted into another layout"
            ),
            ExtractError::EmptyLayoutName => write!(f, "the layout name is empty"),
            ExtractError::InvalidLayoutName(name) => write!(
                f,
                "'{name}' is not a valid layout resource name (expected [a-z_][a-z0-9_]*)"
            ),
        }
    }
}

impl std::error::Error for ExtractError {}

/// The result of an extraction: everything needed to write both files.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExtractPlan {
    /// Bare layout resource name (`header`).
    pub layout_name: String,
    /// Content of `res/layout/<name>.xml`.
    pub new_layout: String,
    /// The original document with the subtree replaced by the include.
    pub updated_source: String,
    /// The generated `<include>` tag, without leading indentation.
    pub include_tag: String,
    /// Namespace declarations added to the new layout root.
    pub added_namespaces: Vec<(String, String)>,
    /// Non-fatal observations, in a deterministic order.
    pub warnings: Vec<String>,
}

impl ExtractPlan {
    /// One-line description for a status bar or log.
    pub fn summary(&self) -> String {
        format!(
            "extracted res/layout/{}.xml; source now uses <include layout=\"@layout/{}\"/> ({} warning(s))",
            self.layout_name,
            self.layout_name,
            self.warnings.len()
        )
    }
}

/// Find the selected element and its root-to-element chain.
fn locate<'a>(
    document: &'a Document,
    selection: &Selection,
) -> Result<(&'a Element, Vec<&'a Element>), ExtractError> {
    let element = match selection {
        Selection::Id(id) => {
            let wanted = id_name(id);
            match document.count_by_id(wanted) {
                0 => {
                    return Err(ExtractError::SelectionNotFound(wanted.to_string()));
                }
                1 => document
                    .find_by_id(wanted)
                    .expect("counted exactly one element"),
                count => {
                    return Err(ExtractError::AmbiguousSelection {
                        id: wanted.to_string(),
                        count,
                    });
                }
            }
        }
        Selection::Offset(offset) => document
            .find_by_offset(*offset)
            .ok_or_else(|| ExtractError::SelectionNotFound(format!("offset {offset}")))?,
    };

    let mut path: Vec<&Element> = Vec::new();
    for root in &document.roots {
        if root.contains(element.start) && path_to(root, element.start, &mut path) {
            break;
        }
        path.clear();
    }
    debug_assert_eq!(path.last().map(|found| found.start), Some(element.start));
    Ok((element, path))
}

/// Push the chain root..=`target_start` onto `path`; false when not found.
fn path_to<'a>(element: &'a Element, target_start: usize, path: &mut Vec<&'a Element>) -> bool {
    path.push(element);
    if element.start == target_start {
        return true;
    }
    for child in &element.children {
        if let Node::Element(child_element) = child {
            if child_element.contains(target_start)
                && path_to(child_element, target_start, path)
            {
                return true;
            }
        }
    }
    path.pop();
    false
}

/// Extract the selected element from `source` with default options.
pub fn extract(
    source: &str,
    selection: Selection,
    layout_name: &str,
) -> Result<ExtractPlan, ExtractError> {
    extract_with(source, selection, layout_name, &Options::default())
}

/// Extract the selected element from `source` into `res/layout/<layout_name>.xml`.
///
/// See the module documentation for the generated documents.
pub fn extract_with(
    source: &str,
    selection: Selection,
    layout_name: &str,
    options: &Options,
) -> Result<ExtractPlan, ExtractError> {
    let layout_name = match normalize_layout_name(layout_name) {
        Some(name) => name,
        None if layout_name.trim().is_empty() => return Err(ExtractError::EmptyLayoutName),
        None => return Err(ExtractError::InvalidLayoutName(layout_name.to_string())),
    };

    let document = parse(source);
    if document.roots.is_empty() {
        return Err(ExtractError::NoRootElement);
    }
    let (element, path) = locate(&document, &selection)?;
    if path.len() <= 1 {
        return Err(ExtractError::CannotExtractRoot);
    }
    if element.tag.eq_ignore_ascii_case("include") {
        return Err(ExtractError::CannotExtractInclude);
    }

    let ancestors: Vec<&Element> = path[..path.len() - 1].to_vec();
    let mut warnings: Vec<String> = Vec::new();

    // ---- new layout -------------------------------------------------------
    let mut new_root = element.clone();
    if options.move_layout_params {
        new_root
            .attributes
            .retain(|attribute| !attribute.is_layout_param());
    }
    if !options.keep_id_on_root {
        new_root
            .attributes
            .retain(|attribute| attribute.name != "android:id");
    }

    let scope = collect_namespaces(ancestors.iter().copied().chain(std::iter::once(element)));
    let mut used = BTreeSet::new();
    used_prefixes(element, &mut used);
    let mut declared = BTreeSet::new();
    declared_prefixes(element, &mut declared);

    let mut added_namespaces: Vec<(String, String)> = Vec::new();
    for prefix in used {
        if declared.contains(&prefix) {
            continue;
        }
        match scope.get(&prefix) {
            Some(uri) => added_namespaces.push((prefix, uri.clone())),
            None => match well_known_namespace(&prefix) {
                Some(uri) => added_namespaces.push((prefix, uri.to_string())),
                None => warnings.push(format!(
                    "namespace prefix '{prefix}' is used but never declared"
                )),
            },
        }
    }

    let declarations: Vec<Attribute> = added_namespaces
        .iter()
        .map(|(prefix, uri)| Attribute {
            name: format!("xmlns:{prefix}"),
            value: uri.clone(),
            quote: '"',
        })
        .collect();
    new_root.attributes.splice(0..0, declarations);

    let mut rendered = String::new();
    render_element(&new_root, &options.indent, 0, &mut rendered);
    let new_layout = format!("{XML_HEADER}\n{}\n", rendered.trim_end());

    // ---- include tag ------------------------------------------------------
    let mut include_attributes: Vec<Attribute> = Vec::new();
    include_attributes.push(Attribute {
        name: "layout".to_string(),
        value: format!("@layout/{layout_name}"),
        quote: '"',
    });
    if options.id_on_include {
        if let Some(id) = element.attribute_value("android:id") {
            include_attributes.push(Attribute {
                name: "android:id".to_string(),
                value: id.to_string(),
                quote: '"',
            });
        }
    }
    if options.move_layout_params {
        include_attributes.extend(
            element
                .attributes
                .iter()
                .filter(|attribute| attribute.is_layout_param())
                .cloned(),
        );
    }

    let parent_scope = collect_namespaces(ancestors.iter().copied());
    let own_scope = collect_namespaces(std::iter::once(element));
    let mut include_declarations: Vec<Attribute> = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    for attribute in &include_attributes {
        let Some(prefix) = attribute.prefix() else {
            continue;
        };
        if !seen.insert(prefix.to_string()) || parent_scope.contains_key(prefix) {
            continue;
        }
        let uri = own_scope
            .get(prefix)
            .cloned()
            .or_else(|| well_known_namespace(prefix).map(str::to_string));
        match uri {
            Some(uri) => include_declarations.push(Attribute {
                name: format!("xmlns:{prefix}"),
                value: uri,
                quote: '"',
            }),
            None => warnings.push(format!(
                "namespace prefix '{prefix}' on a moved attribute is not declared"
            )),
        }
    }
    include_declarations.extend(include_attributes);
    let include_tag = format!(
        "<include {}/>",
        include_declarations
            .iter()
            .map(render_attribute)
            .collect::<Vec<_>>()
            .join(" ")
    );

    // ---- rewritten source -------------------------------------------------
    let chars: Vec<char> = source.chars().collect();
    let mut updated_source = String::with_capacity(source.len() + include_tag.len());
    updated_source.extend(chars[..element.start.min(chars.len())].iter());
    updated_source.push_str(&include_tag);
    updated_source.extend(chars[element.end.min(chars.len())..].iter());

    // ---- warnings ----------------------------------------------------------
    if matches!(selection, Selection::Offset(_)) && element.id_name().is_none() {
        warnings.push(
            "the selected element has no android:id; it can only be found by offset"
                .to_string(),
        );
    }
    if !options.keep_id_on_root && !options.id_on_include && element.id_name().is_some() {
        warnings.push(
            "android:id is removed from both the extracted root and the <include> tag"
                .to_string(),
        );
    }
    if element.is_merge() {
        warnings.push(
            "<merge> has no single root view; the <include> injects its children into the parent"
                .to_string(),
        );
    }

    Ok(ExtractPlan {
        layout_name,
        new_layout,
        updated_source,
        include_tag,
        added_namespaces,
        warnings,
    })
}

/// Escape plain text for an XML attribute value.
pub fn escape_attr(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            other => out.push(other),
        }
    }
    out
}

/// Escape plain text for XML element content.
pub fn escape_text(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            other => out.push(other),
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    const ACTIVITY: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<LinearLayout xmlns:android="http://schemas.android.com/apk/res/android"
    xmlns:app="http://schemas.android.com/apk/res-auto"
    xmlns:tools="http://schemas.android.com/tools"
    android:layout_width="match_parent"
    android:layout_height="match_parent"
    android:orientation="vertical"
    tools:context=".MainActivity">

    <TextView
        android:id="@+id/title"
        android:layout_width="wrap_content"
        android:layout_height="wrap_content"
        android:text="Hello" />

    <FrameLayout
        android:id="@+id/header"
        android:layout_width="match_parent"
        android:layout_height="64dp"
        android:background="@color/header">

        <ImageView
            android:id="@+id/logo"
            android:layout_width="48dp"
            android:layout_height="48dp"
            android:contentDescription="@string/logo" />
    </FrameLayout>

    <Button
        android:id="@+id/action"
        android:layout_width="wrap_content"
        android:layout_height="wrap_content" />
</LinearLayout>
"#;

    /// Character offset of the first occurrence of `needle`.
    fn char_offset(text: &str, needle: &str) -> usize {
        let byte = text.find(needle).expect("needle present");
        text[..byte].chars().count()
    }

    #[test]
    fn extracts_nested_element_by_id() {
        let plan = extract(ACTIVITY, Selection::id("header"), "header").expect("extract");
        assert_eq!(plan.layout_name, "header");
        assert!(plan.updated_source.contains(r#"<include layout="@layout/header""#));
        assert!(plan.updated_source.contains(r#"android:layout_width="match_parent""#));
        assert!(plan.updated_source.contains(r#"android:layout_height="64dp""#));
        assert!(!plan.updated_source.contains("<FrameLayout"), "{}", plan.updated_source);
        assert!(!plan.updated_source.contains("logo"), "{}", plan.updated_source);
        assert!(!plan.updated_source.contains("@+id/header"));
        assert!(plan.updated_source.contains("<Button"));
    }

    #[test]
    fn raw_id_form_is_accepted() {
        let plan = extract(ACTIVITY, Selection::id("@+id/header"), "header").expect("extract");
        assert!(plan.include_tag.starts_with("<include layout=\"@layout/header\""));
        let plan = extract(ACTIVITY, Selection::id("@id/header"), "header").expect("extract");
        assert!(plan.include_tag.contains("@layout/header"));
    }

    #[test]
    fn new_layout_has_root_children_and_namespace() {
        let plan = extract(ACTIVITY, Selection::id("header"), "header").expect("extract");
        assert!(plan.new_layout.starts_with(XML_HEADER));
        let document = parse(&plan.new_layout);
        let root = document.root().expect("root");
        assert_eq!(root.tag, "FrameLayout");
        assert_eq!(root.id_name(), Some("header"));
        assert_eq!(root.attribute_value("xmlns:android"), Some(ANDROID_NAMESPACE));
        assert!(root.find_by_id("logo").is_some());
        assert_eq!(plan.added_namespaces, vec![("android".to_string(), ANDROID_NAMESPACE.to_string())]);
    }

    #[test]
    fn namespace_from_an_ancestor_is_copied() {
        let source = r#"<LinearLayout xmlns:android="http://schemas.android.com/apk/res/android"
    xmlns:app="http://schemas.android.com/apk/res-auto">
    <View android:id="@+id/target"
        android:layout_width="1dp"
        android:layout_height="1dp"
        app:layout_constraintTop_toTopOf="parent" />
</LinearLayout>"#;
        let plan = extract(source, Selection::id("target"), "target").expect("extract");
        assert!(plan
            .new_layout
            .contains(r#"xmlns:app="http://schemas.android.com/apk/res-auto""#));
        // The parent already declares `app`, so the include needs no extra one.
        assert!(!plan.include_tag.contains("xmlns:app"), "{}", plan.include_tag);
    }

    #[test]
    fn namespace_declared_inside_the_subtree_is_not_duplicated() {
        let source = r#"<LinearLayout xmlns:android="http://schemas.android.com/apk/res/android">
    <View android:id="@+id/target"
        xmlns:app="http://schemas.android.com/apk/res-auto"
        android:layout_width="1dp"
        android:layout_height="1dp"
        app:layout_constraintTop_toTopOf="parent" />
</LinearLayout>"#;
        let plan = extract(source, Selection::id("target"), "target").expect("extract");
        assert_eq!(plan.new_layout.matches("xmlns:app").count(), 1, "{}", plan.new_layout);
        assert!(plan.added_namespaces.iter().all(|(prefix, _)| prefix != "app"));
        // The moved attribute needs the namespace on the include itself.
        assert!(plan.include_tag.contains(r#"xmlns:app="http://schemas.android.com/apk/res-auto""#), "{}", plan.include_tag);
    }

    #[test]
    fn layout_params_move_to_the_include_by_default() {
        let plan = extract(ACTIVITY, Selection::id("header"), "header").expect("extract");
        let document = parse(&plan.new_layout);
        let root = document.root().expect("root");
        assert_eq!(root.attribute_value("android:layout_width"), None);
        assert_eq!(root.attribute_value("android:layout_height"), None);
        assert!(plan.include_tag.contains(r#"android:layout_width="match_parent""#));
        assert!(plan.include_tag.contains(r#"android:layout_height="64dp""#));
    }

    #[test]
    fn layout_params_can_stay_on_the_root() {
        let options = Options::new().move_layout_params(false);
        let plan = extract_with(ACTIVITY, Selection::id("header"), "header", &options)
            .expect("extract");
        let document = parse(&plan.new_layout);
        let root = document.root().expect("root");
        assert_eq!(root.attribute_value("android:layout_width"), Some("match_parent"));
        assert!(!plan.include_tag.contains("layout_width"));
    }

    #[test]
    fn id_options_control_both_sides() {
        let default = extract(ACTIVITY, Selection::id("header"), "header").expect("extract");
        assert!(parse(&default.new_layout).root().unwrap().id().is_some());
        assert!(!default.include_tag.contains("android:id"));

        let mirrored = extract_with(
            ACTIVITY,
            Selection::id("header"),
            "header",
            &Options::new().id_on_include(true),
        )
        .expect("extract");
        assert!(mirrored.include_tag.contains(r#"android:id="@+id/header""#));
        assert!(parse(&mirrored.new_layout).root().unwrap().id().is_some());

        let dropped = extract_with(
            ACTIVITY,
            Selection::id("header"),
            "header",
            &Options::new().keep_id_on_root(false),
        )
        .expect("extract");
        assert!(parse(&dropped.new_layout).root().unwrap().id().is_none());
        assert!(dropped.warnings.iter().any(|warning| warning.contains("android:id is removed")));
    }

    #[test]
    fn selection_by_offset_finds_the_innermost_element() {
        let offset = char_offset(ACTIVITY, "<ImageView");
        let plan = extract(ACTIVITY, Selection::offset(offset), "logo").expect("extract");
        let root = parse(&plan.new_layout).root().expect("root").clone();
        assert_eq!(root.tag, "ImageView");
        assert_eq!(root.id_name(), Some("logo"));
    }

    #[test]
    fn offset_outside_the_document_is_an_error() {
        let error = extract(ACTIVITY, Selection::offset(usize::MAX), "x").unwrap_err();
        assert!(matches!(error, ExtractError::SelectionNotFound(_)));
    }

    #[test]
    fn the_root_cannot_be_extracted() {
        let offset = char_offset(ACTIVITY, "<LinearLayout");
        let error = extract(ACTIVITY, Selection::offset(offset), "x").unwrap_err();
        assert_eq!(error, ExtractError::CannotExtractRoot);
    }

    #[test]
    fn unknown_id_is_an_error() {
        let error = extract(ACTIVITY, Selection::id("nope"), "x").unwrap_err();
        assert_eq!(error, ExtractError::SelectionNotFound("nope".to_string()));
    }

    #[test]
    fn duplicate_id_is_ambiguous() {
        let source = r#"<LinearLayout xmlns:android="http://schemas.android.com/apk/res/android">
            <View android:id="@+id/dup" android:layout_width="1dp" android:layout_height="1dp"/>
            <View android:id="@+id/dup" android:layout_width="2dp" android:layout_height="2dp"/>
        </LinearLayout>"#;
        let error = extract(source, Selection::id("dup"), "x").unwrap_err();
        assert_eq!(
            error,
            ExtractError::AmbiguousSelection { id: "dup".to_string(), count: 2 }
        );
    }

    #[test]
    fn an_include_cannot_be_extracted() {
        let source = r#"<LinearLayout xmlns:android="http://schemas.android.com/apk/res/android">
            <include android:id="@+id/part" layout="@layout/part" />
        </LinearLayout>"#;
        let error = extract(source, Selection::id("part"), "x").unwrap_err();
        assert_eq!(error, ExtractError::CannotExtractInclude);
    }

    #[test]
    fn invalid_and_empty_layout_names_are_rejected() {
        assert_eq!(
            extract(ACTIVITY, Selection::id("header"), "  ").unwrap_err(),
            ExtractError::EmptyLayoutName
        );
        for name in ["Header", "my-layout", "1abc", "@layout/"] {
            let error = extract(ACTIVITY, Selection::id("header"), name).unwrap_err();
            assert!(
                matches!(error, ExtractError::InvalidLayoutName(_)),
                "{name}: {error:?}"
            );
        }
    }

    #[test]
    fn layout_references_are_normalized() {
        assert_eq!(normalize_layout_name("header"), Some("header".to_string()));
        assert_eq!(normalize_layout_name("header.xml"), Some("header".to_string()));
        assert_eq!(normalize_layout_name("@layout/header"), Some("header".to_string()));
        assert_eq!(normalize_layout_name("item_card2"), Some("item_card2".to_string()));
        assert_eq!(normalize_layout_name(""), None);
        assert_eq!(normalize_layout_name("Header"), None);
        assert!(is_valid_layout_name("_shared"));
        assert!(!is_valid_layout_name("_"));
        assert!(!is_valid_layout_name("a.b"));
    }

    #[test]
    fn text_content_survives_the_move() {
        let source = r#"<LinearLayout xmlns:android="http://schemas.android.com/apk/res/android">
            <TextView android:id="@+id/label"
                android:layout_width="wrap_content"
                android:layout_height="wrap_content">Hello &amp; welcome</TextView>
        </LinearLayout>"#;
        let plan = extract(source, Selection::id("label"), "label").expect("extract");
        assert!(plan.new_layout.contains("Hello &amp; welcome"), "{}", plan.new_layout);
        let root = parse(&plan.new_layout).root().expect("root").clone();
        assert_eq!(root.tag, "TextView");
        assert_eq!(root.attribute_value("android:id"), Some("@+id/label"));
    }

    #[test]
    fn comments_inside_the_subtree_are_preserved() {
        let source = r#"<LinearLayout xmlns:android="http://schemas.android.com/apk/res/android">
            <FrameLayout android:id="@+id/box"
                android:layout_width="match_parent"
                android:layout_height="match_parent">
                <!-- keep me -->
                <View android:layout_width="1dp" android:layout_height="1dp"/>
            </FrameLayout>
        </LinearLayout>"#;
        let plan = extract(source, Selection::id("box"), "box").expect("extract");
        assert!(plan.new_layout.contains("<!-- keep me -->"), "{}", plan.new_layout);
    }

    #[test]
    fn exactly_the_selected_range_is_replaced() {
        let document = parse(ACTIVITY);
        let element = document.find_by_id("header").expect("header");
        let (start, end) = (element.start, element.end);
        let plan = extract(ACTIVITY, Selection::id("header"), "header").expect("extract");
        let chars: Vec<char> = ACTIVITY.chars().collect();
        let prefix: String = chars[..start].iter().collect();
        let suffix: String = chars[end..].iter().collect();
        assert!(plan.updated_source.starts_with(&prefix));
        assert!(plan.updated_source.ends_with(&suffix));
        assert_eq!(
            plan.updated_source.chars().count(),
            prefix.chars().count() + plan.include_tag.chars().count() + suffix.chars().count()
        );
    }

    #[test]
    fn self_closing_element_stays_self_closing() {
        let plan = extract(ACTIVITY, Selection::id("title"), "title").expect("extract");
        let document = parse(&plan.new_layout);
        let root = document.root().expect("root");
        assert_eq!(root.tag, "TextView");
        assert!(root.self_closing);
        assert!(plan.new_layout.contains("/>"), "{}", plan.new_layout);
    }

    #[test]
    fn unquoted_and_valueless_attributes_are_tolerated() {
        let source = r#"<LinearLayout xmlns:android="http://schemas.android.com/apk/res/android">
            <View android:id=@+id/raw android:layout_width=1dp android:layout_height=1dp fancy/>
        </LinearLayout>"#;
        let plan = extract(source, Selection::id("raw"), "raw").expect("extract");
        let root = parse(&plan.new_layout).root().expect("root").clone();
        assert_eq!(root.tag, "View");
        assert_eq!(root.id_name(), Some("raw"));
        // Layout parameters moved to the include, as usual.
        assert_eq!(root.attribute_value("android:layout_width"), None);
        assert!(plan.include_tag.contains(r#"android:layout_width="1dp""#));
        assert_eq!(root.attribute_value("fancy"), Some(""));
    }

    #[test]
    fn merge_extraction_warns_but_works() {
        let source = r#"<LinearLayout xmlns:android="http://schemas.android.com/apk/res/android">
            <merge android:id="@+id/group">
                <View android:layout_width="1dp" android:layout_height="1dp"/>
            </merge>
        </LinearLayout>"#;
        let plan = extract(source, Selection::id("group"), "group").expect("extract");
        assert!(plan.warnings.iter().any(|warning| warning.contains("<merge>")));
        assert_eq!(parse(&plan.new_layout).root().expect("root").tag, "merge");
    }

    #[test]
    fn attribute_helpers_classify_names() {
        let width = Attribute {
            name: "android:layout_width".to_string(),
            value: "1dp".to_string(),
            quote: '"',
        };
        assert!(width.is_layout_param());
        assert_eq!(width.local_name(), "layout_width");
        assert_eq!(width.prefix(), Some("android"));

        let layout = Attribute {
            name: "layout".to_string(),
            value: "@layout/x".to_string(),
            quote: '"',
        };
        assert!(!layout.is_layout_param());
        assert_eq!(layout.prefix(), None);

        let xmlns = Attribute {
            name: "xmlns:tools".to_string(),
            value: TOOLS_NAMESPACE.to_string(),
            quote: '"',
        };
        assert!(xmlns.is_namespace_declaration());
        assert!(!xmlns.is_layout_param());
    }

    #[test]
    fn id_name_strips_known_prefixes_only() {
        assert_eq!(id_name("@+id/header"), "header");
        assert_eq!(id_name("@id/header"), "header");
        assert_eq!(id_name(" header "), "header");
        assert_eq!(id_name("@android:id/content"), "@android:id/content");
    }

    #[test]
    fn escaping_helpers_cover_entities() {
        assert_eq!(escape_attr(r#"a"b&c<d>"#), "a&quot;b&amp;c&lt;d&gt;");
        assert_eq!(escape_attr("it's"), "it&apos;s");
        assert_eq!(escape_text("<b> & c"), "&lt;b&gt; &amp; c");
        assert_eq!(escape_text("plain"), "plain");
    }

    #[test]
    fn document_helpers_index_roots_and_offsets() {
        let document = parse(ACTIVITY);
        assert_eq!(document.source_len, ACTIVITY.chars().count());
        assert_eq!(document.root().expect("root").tag, "LinearLayout");
        assert_eq!(document.count_by_id("header"), 1);
        assert_eq!(document.count_by_id("missing"), 0);
        let root_offset = char_offset(ACTIVITY, "<LinearLayout");
        let nested_offset = char_offset(ACTIVITY, "<ImageView");
        assert_eq!(document.find_by_offset(root_offset).expect("root").tag, "LinearLayout");
        assert_eq!(document.find_by_offset(nested_offset).expect("nested").tag, "ImageView");
        assert!(document.find_by_offset(document.source_len + 1).is_none());
    }

    #[test]
    fn malformed_input_never_panics() {
        let snippets = [
            "",
            "<",
            ">",
            "<a>",
            "<a><b></a>",
            "<a><b>",
            "</orphan>",
            "<!-- unterminated",
            "<![CDATA[ unterminated",
            "<?xml",
            "<a attr=>",
            "<a attr='unterminated>text",
            "<a attr=unquoted>",
            "<include layout='@layout/x'",
            "]]><<>>&&;;",
            "<a xmlns:x=\"\"><x:b x:c=\"1\"/></a>",
            "<a><a><a><a/></a></a></a>",
        ];
        for snippet in snippets {
            for selection in [Selection::offset(0), Selection::offset(3), Selection::id("x")] {
                match extract(snippet, selection, "x") {
                    Ok(plan) => {
                        let _ = parse(&plan.new_layout);
                        let _ = parse(&plan.updated_source);
                        let _ = plan.summary();
                    }
                    Err(_) => {}
                }
            }
        }
    }

    #[test]
    fn plan_summary_mentions_the_layout() {
        let plan = extract(ACTIVITY, Selection::id("header"), "@layout/header").expect("extract");
        assert!(plan.summary().contains("res/layout/header.xml"));
        assert!(plan.summary().contains("<include layout=\"@layout/header\"/>"));
    }
}
