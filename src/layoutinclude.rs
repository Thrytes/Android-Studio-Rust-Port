//! Structural layout inflation for the layout editor (catalog RS-121).
//!
//! Rendering a Views layout is more than resolving attribute values: a layout
//! file is a graph of references. `<include layout="@layout/header"/>` splices
//! another file into the tree, a `<merge>` root contributes its children to the
//! including parent, and `<ViewStub>` defers a layout until runtime. This
//! module is the headless stage that turns one layout document plus a set of
//! layout files into a single, fully expanded view tree. It is the structural
//! counterpart of the attribute resolver in `layoutresolve`: no resources, no
//! theme, no measurement, no GUI.
//!
//! # 1. Input format
//!
//! Layout XML is read with a tolerant subset parser. The declaration, comments,
//! CDATA, DOCTYPE, single or double quotes, unquoted values, valueless
//! attributes, self-closing tags, unclosed tags, stray closing tags and
//! duplicate attributes are all accepted. The five predefined entities and
//! numeric character references are decoded. Every [`Element`] keeps the byte
//! offsets and the 1-based line of its start tag so a UI can map an expanded
//! view back to the file it came from.
//!
//! # 2. Layout references
//!
//! [`layout_ref_name`] understands the forms an `@layout` reference can take:
//!
//! ```text
//! @layout/footer              footer
//! @com.example:layout/item    item
//! layout/footer               footer
//! footer                      footer   (bare name, tolerated)
//! @string/app_name            None     (not a layout)
//! @null                       None
//! ```
//!
//! [`LayoutSource`] is the lookup interface a caller implements over
//! `res/layout/*.xml`; [`LayoutFiles`] is a ready-made in-memory map, and the
//! trait is also implemented for [`std::collections::HashMap`] and
//! [`std::collections::BTreeMap`] of `String` to `String`.
//!
//! # 3. Expansion
//!
//! [`expand`] (or [`expand_with`] with [`Options`]) walks the document:
//!
//! - `<include>` is replaced by the referenced layout's root element. Android
//!   only honours `android:id`, `android:visibility` and `android:layout_*`
//!   attributes on `<include>`; `android:layout_width`/`height` override
//!   individually, while other layout parameters are applied only when both
//!   are present. Anything else is reported as
//!   [`IssueKind::IgnoredIncludeAttribute`].
//! - `<merge>` contributes its children in place of the wrapper. It is only
//!   meaningful as the root of an included layout; a nested one is flattened
//!   with a [`IssueKind::MergeNotRoot`] note. A `<merge>` document expands to
//!   several [`Expansion::roots`].
//! - `<ViewStub>` stays a leaf by default. With
//!   [`Options::inflate_view_stubs`] its `android:layout` target replaces it,
//!   and the stub's `android:id` is transferred to the inflated root when that
//!   root has no id of its own (Android's documented behaviour).
//!
//! Example: `activity_main.xml` includes `header.xml`, whose root is a
//! `<merge>` with a title and a divider:
//!
//! ```text
//! activity_main.xml                    header.xml
//! <LinearLayout>                       <merge>
//!   <include layout="@layout/header"/>     <TextView android:id="@+id/title"/>
//! </LinearLayout>                          <View android:id="@+id/divider"/>
//!                                       </merge>
//!
//! expanded:
//! LinearLayout
//! |-- TextView  origin: header.xml line 2
//! `-- View      origin: header.xml line 3
//! ```
//!
//! # 4. Provenance and problems
//!
//! Every expanded [`Node`] carries an [`Origin`]: the layout file it came from
//! (`None` for the document being expanded) and the line of its start tag.
//! Broken references never abort the expansion. A missing layout keeps the
//! `<include>` element visible, a cycle stops at the repeated file, and depth
//! is capped - each case adds one [`Issue`] with its kind, file, line and
//! message. Issue lists are capped at [`MAX_ISSUES`].
//!
//! # 5. Guarantees
//!
//! Everything here is `std`-only. XML nesting is capped at [`MAX_XML_DEPTH`],
//! include nesting at [`Options::max_depth`] and issue lists at
//! [`MAX_ISSUES`], so no document - however malformed or cyclic - can panic,
//! loop forever or grow the tree without bound.

use std::collections::{BTreeMap, HashMap};

/// Default cap on nested `<include>` expansion levels.
pub const MAX_DEPTH: usize = 32;

/// Deepest XML element nesting the parser keeps.
///
/// Elements deeper than this are flattened into the element at this depth
/// instead of growing the tree, which also keeps recursive drops safe.
pub const MAX_XML_DEPTH: usize = 128;

/// Most issues one [`ParseResult`] or [`Expansion`] keeps.
pub const MAX_ISSUES: usize = 256;

// ---------------------------------------------------------------------------
// Attribute
// ---------------------------------------------------------------------------

/// One XML attribute: the name exactly as written (`android:id`,
/// `xmlns:app`, `layout`) and the decoded value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attribute {
    /// Attribute name, namespace prefix included.
    pub name: String,
    /// Decoded attribute value.
    pub value: String,
}

impl Attribute {
    /// Create an attribute from a name and an already decoded value.
    pub fn new(name: impl Into<String>, value: impl Into<String>) -> Attribute {
        Attribute {
            name: name.into(),
            value: value.into(),
        }
    }
}

// ---------------------------------------------------------------------------
// Element
// ---------------------------------------------------------------------------

/// One parsed XML element with the source location of its start tag.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Element {
    /// Element name, e.g. `LinearLayout`, `include` or `merge`.
    pub tag: String,
    /// Attributes in document order.
    pub attributes: Vec<Attribute>,
    /// Nested elements.
    pub children: Vec<Element>,
    /// 1-based line of the start tag.
    pub line: usize,
    /// Byte offset of the `<` that opens the element.
    pub start: usize,
    /// Byte offset just past the element's closing `>`.
    pub end: usize,
}

impl Element {
    /// Value of the first attribute named `name` (exact, namespaced match).
    pub fn attribute(&self, name: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|attribute| attribute.name == name)
            .map(|attribute| attribute.value.as_str())
    }
}

// ---------------------------------------------------------------------------
// Issues
// ---------------------------------------------------------------------------

/// What kind of problem one [`Issue`] describes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IssueKind {
    /// The XML itself is broken: unterminated constructs, mismatched or
    /// unclosed tags, several roots.
    MalformedXml,
    /// `<include>` has no `layout` attribute, or it is not a layout reference.
    InvalidLayoutRef,
    /// The referenced layout is not in the [`LayoutSource`].
    MissingLayout,
    /// A layout includes itself, directly or through another file.
    IncludeCycle,
    /// `<merge>` appeared somewhere other than the root of an included layout.
    MergeNotRoot,
    /// Include nesting passed [`Options::max_depth`], or XML nesting passed
    /// [`MAX_XML_DEPTH`] and was flattened.
    TooDeep,
    /// An attribute on `<include>` that Android would not apply.
    IgnoredIncludeAttribute,
}

impl IssueKind {
    /// Short human-readable label, for a Problems list or a preview badge.
    pub fn label(self) -> &'static str {
        match self {
            IssueKind::MalformedXml => "Malformed XML",
            IssueKind::InvalidLayoutRef => "Invalid layout reference",
            IssueKind::MissingLayout => "Missing layout",
            IssueKind::IncludeCycle => "Include cycle",
            IssueKind::MergeNotRoot => "Misplaced <merge>",
            IssueKind::TooDeep => "Nesting too deep",
            IssueKind::IgnoredIncludeAttribute => "Ignored include attribute",
        }
    }
}

/// One problem found while parsing or expanding a layout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Issue {
    /// What went wrong.
    pub kind: IssueKind,
    /// Layout file the problem belongs to; `None` for the document being
    /// expanded. Included files are named by their reference name
    /// (`footer` for `@layout/footer`).
    pub layout: Option<String>,
    /// 1-based line inside that file.
    pub line: usize,
    /// Human-readable detail.
    pub message: String,
}

/// Result of [`parse`]: the tolerant element tree plus everything the parser
/// had to repair.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseResult {
    /// First root element, if the document had one.
    pub root: Option<Element>,
    /// Malformed-XML notes, in document order.
    pub issues: Vec<Issue>,
}

// ---------------------------------------------------------------------------
// Parsing
// ---------------------------------------------------------------------------

/// Parse one layout document into an element tree.
///
/// The parser is tolerant on purpose: unclosed tags are closed at end of
/// input, stray closing tags are ignored, mismatched closing tags close the
/// matching ancestor, and a document with several roots keeps the first one.
/// Every repair is reported through [`ParseResult::issues`]. The parser never
/// fails and never panics.
pub fn parse(xml: &str) -> ParseResult {
    let bytes = xml.as_bytes();
    let lines = Lines::new(xml);
    let mut issues: Vec<Issue> = Vec::new();
    let mut roots: Vec<Element> = Vec::new();
    let mut stack: Vec<Element> = Vec::new();
    // Elements opened below the depth cap are attached to the capped parent.
    // This counter tracks their still-open closing tags so they are not
    // mistaken for the closing tag of a real ancestor.
    let mut flattened_open = 0usize;
    let mut too_deep_noted = false;
    let mut i = 0usize;

    while i < bytes.len() {
        if bytes[i] != b'<' {
            i += 1;
            continue;
        }
        let tag_start = i;
        if starts_with(bytes, i, b"<!--") {
            match find_from(bytes, i + 4, b"-->") {
                Some(end) => i = end + 3,
                None => {
                    note(
                        &mut issues,
                        IssueKind::MalformedXml,
                        lines.line(tag_start),
                        None,
                        "unterminated comment",
                    );
                    i = bytes.len();
                }
            }
        } else if starts_with(bytes, i, b"<![CDATA[") {
            match find_from(bytes, i + 9, b"]]>") {
                Some(end) => i = end + 3,
                None => {
                    note(
                        &mut issues,
                        IssueKind::MalformedXml,
                        lines.line(tag_start),
                        None,
                        "unterminated CDATA section",
                    );
                    i = bytes.len();
                }
            }
        } else if starts_with(bytes, i, b"<?") {
            match find_from(bytes, i + 2, b"?>") {
                Some(end) => i = end + 2,
                None => {
                    note(
                        &mut issues,
                        IssueKind::MalformedXml,
                        lines.line(tag_start),
                        None,
                        "unterminated processing instruction",
                    );
                    i = bytes.len();
                }
            }
        } else if starts_with(bytes, i, b"<!") {
            // DOCTYPE or another declaration; honour one level of [ ... ].
            let mut j = i + 2;
            let mut in_subset = false;
            while j < bytes.len() {
                match bytes[j] {
                    b'[' => in_subset = true,
                    b']' => in_subset = false,
                    b'>' if !in_subset => {
                        j += 1;
                        break;
                    }
                    _ => {}
                }
                j += 1;
            }
            i = j;
        } else if starts_with(bytes, i, b"</") {
            let (name, mut j) = read_name(bytes, i + 2);
            while j < bytes.len() && bytes[j] != b'>' {
                j += 1;
            }
            if j < bytes.len() {
                j += 1;
            }
            i = j;
            if name.is_empty() {
                continue;
            }
            if flattened_open > 0 {
                flattened_open -= 1;
                continue;
            }
            match stack.iter().rposition(|element| element.tag == name) {
                Some(position) => {
                    if stack.last().map(|element| element.tag.as_str()) != Some(name.as_str()) {
                        note(
                            &mut issues,
                            IssueKind::MalformedXml,
                            lines.line(tag_start),
                            None,
                            format!("</{}> closes an outer element before its children end", name),
                        );
                    }
                    while stack.len() > position {
                        let mut element = stack.pop().expect("stack is not empty");
                        element.end = i;
                        match stack.last_mut() {
                            Some(parent) => parent.children.push(element),
                            None => roots.push(element),
                        }
                    }
                }
                None => note(
                    &mut issues,
                    IssueKind::MalformedXml,
                    lines.line(tag_start),
                    None,
                    format!("unexpected closing tag </{}>", name),
                ),
            }
        } else {
            let tag_line = lines.line(tag_start);
            let (name, next) = read_name(bytes, i + 1);
            if name.is_empty() {
                // A lone `<` is treated as text.
                i = tag_start + 1;
                continue;
            }
            i = next;
            let mut attributes: Vec<Attribute> = Vec::new();
            let mut self_closing = false;
            let mut closed = false;
            while i < bytes.len() {
                while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                    i += 1;
                }
                if i >= bytes.len() {
                    break;
                }
                match bytes[i] {
                    b'>' => {
                        i += 1;
                        closed = true;
                        break;
                    }
                    b'/' => {
                        if bytes.get(i + 1) == Some(&b'>') {
                            i += 2;
                            self_closing = true;
                            closed = true;
                            break;
                        }
                        i += 1;
                    }
                    _ => {
                        let before = i;
                        let (attribute_name, next) = read_name(bytes, i);
                        i = next;
                        if attribute_name.is_empty() {
                            i = before + 1;
                            continue;
                        }
                        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                            i += 1;
                        }
                        let mut value = String::new();
                        if bytes.get(i) == Some(&b'=') {
                            i += 1;
                            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                                i += 1;
                            }
                            let (raw, next, problem) = read_value(bytes, i);
                            i = next;
                            if let Some(problem) = problem {
                                note(
                                    &mut issues,
                                    IssueKind::MalformedXml,
                                    tag_line,
                                    None,
                                    problem,
                                );
                            }
                            value = decode_entities(&raw);
                        }
                        attributes.push(Attribute {
                            name: attribute_name,
                            value,
                        });
                    }
                }
            }
            if !closed {
                note(
                    &mut issues,
                    IssueKind::MalformedXml,
                    tag_line,
                    None,
                    format!("start tag <{}> is not closed", name),
                );
            }
            let element = Element {
                tag: name,
                attributes,
                children: Vec::new(),
                line: tag_line,
                start: tag_start,
                end: i,
            };
            if self_closing {
                match stack.last_mut() {
                    Some(parent) => parent.children.push(element),
                    None => roots.push(element),
                }
            } else if stack.len() >= MAX_XML_DEPTH.saturating_sub(1) {
                if !too_deep_noted {
                    too_deep_noted = true;
                    note(
                        &mut issues,
                        IssueKind::TooDeep,
                        tag_line,
                        None,
                        format!(
                            "element nesting is capped at {}; deeper elements are flattened",
                            MAX_XML_DEPTH
                        ),
                    );
                }
                match stack.last_mut() {
                    Some(parent) => parent.children.push(element),
                    None => roots.push(element),
                }
                flattened_open += 1;
            } else {
                stack.push(element);
            }
        }
    }

    while let Some(mut element) = stack.pop() {
        note(
            &mut issues,
            IssueKind::MalformedXml,
            element.line,
            None,
            format!("unclosed tag <{}>", element.tag),
        );
        element.end = bytes.len();
        match stack.last_mut() {
            Some(parent) => parent.children.push(element),
            None => roots.push(element),
        }
    }

    let root = if roots.len() > 1 {
        note(
            &mut issues,
            IssueKind::MalformedXml,
            roots[1].line,
            None,
            "more than one root element; only the first is kept",
        );
        Some(roots.remove(0))
    } else {
        roots.pop()
    };
    ParseResult { root, issues }
}

/// Append one issue unless the list already reached [`MAX_ISSUES`].
fn note(
    issues: &mut Vec<Issue>,
    kind: IssueKind,
    line: usize,
    layout: Option<&str>,
    message: impl Into<String>,
) {
    if issues.len() >= MAX_ISSUES {
        return;
    }
    issues.push(Issue {
        kind,
        layout: layout.map(str::to_string),
        line,
        message: message.into(),
    });
}

/// Line index of one document: 1-based line numbers from byte offsets.
struct Lines {
    starts: Vec<usize>,
}

impl Lines {
    fn new(text: &str) -> Lines {
        let mut starts = vec![0];
        for (offset, byte) in text.bytes().enumerate() {
            if byte == b'\n' {
                starts.push(offset + 1);
            }
        }
        Lines { starts }
    }

    fn line(&self, offset: usize) -> usize {
        match self.starts.binary_search(&offset) {
            Ok(index) => index + 1,
            Err(index) => index,
        }
    }
}

fn starts_with(haystack: &[u8], at: usize, needle: &[u8]) -> bool {
    haystack
        .get(at..)
        .map_or(false, |rest| rest.starts_with(needle))
}

fn find_from(haystack: &[u8], from: usize, needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || from > haystack.len() {
        return None;
    }
    let last = haystack.len().saturating_sub(needle.len());
    if from > last {
        return None;
    }
    (from..=last).find(|&at| starts_with(haystack, at, needle))
}

/// Read a tag or attribute name: everything up to whitespace, `/`, `>`, `=`
/// or `<`. Returns the (possibly empty) name and the position after it.
fn read_name(bytes: &[u8], mut i: usize) -> (String, usize) {
    let start = i;
    while i < bytes.len() {
        let byte = bytes[i];
        if byte.is_ascii_whitespace() || matches!(byte, b'/' | b'>' | b'=' | b'<') {
            break;
        }
        i += 1;
    }
    (String::from_utf8_lossy(&bytes[start..i]).into_owned(), i)
}

/// Read one attribute value: quoted (both quote styles) or bare. Returns the
/// raw text, the position after it and an optional malformed-input note.
fn read_value(bytes: &[u8], i: usize) -> (String, usize, Option<String>) {
    if i >= bytes.len() {
        return (String::new(), i, Some("attribute has no value".to_string()));
    }
    let quote = bytes[i];
    if quote == b'"' || quote == b'\'' {
        let start = i + 1;
        let mut j = start;
        while j < bytes.len() && bytes[j] != quote {
            j += 1;
        }
        let raw = String::from_utf8_lossy(&bytes[start..j]).into_owned();
        if j < bytes.len() {
            (raw, j + 1, None)
        } else {
            (raw, j, Some("unterminated attribute value".to_string()))
        }
    } else {
        let start = i;
        let mut j = i;
        while j < bytes.len()
            && !bytes[j].is_ascii_whitespace()
            && !matches!(bytes[j], b'>' | b'/')
        {
            j += 1;
        }
        (String::from_utf8_lossy(&bytes[start..j]).into_owned(), j, None)
    }
}

/// Decode the five predefined XML entities and numeric character references.
///
/// Unknown or malformed entities are left as written, so `&bogus;` and a
/// dangling `&` survive unchanged instead of disappearing.
fn decode_entities(text: &str) -> String {
    if !text.contains('&') {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(position) = rest.find('&') {
        out.push_str(&rest[..position]);
        let after = &rest[position + 1..];
        match after.find(';') {
            Some(semicolon) => {
                let entity = &after[..semicolon];
                match decode_entity(entity) {
                    Some(character) => {
                        out.push(character);
                        rest = &after[semicolon + 1..];
                    }
                    None => {
                        out.push('&');
                        rest = after;
                    }
                }
            }
            None => {
                out.push('&');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

fn decode_entity(entity: &str) -> Option<char> {
    match entity {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        _ => {
            if let Some(hex) = entity
                .strip_prefix("#x")
                .or_else(|| entity.strip_prefix("#X"))
            {
                u32::from_str_radix(hex, 16).ok().and_then(char::from_u32)
            } else if let Some(decimal) = entity.strip_prefix('#') {
                decimal.parse::<u32>().ok().and_then(char::from_u32)
            } else {
                None
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Layout sources
// ---------------------------------------------------------------------------

/// Lookup of layout XML by resource name (`footer` for `@layout/footer`).
pub trait LayoutSource {
    /// Return the XML text of `@layout/name`, or `None` when the project has
    /// no such layout.
    fn layout(&self, name: &str) -> Option<&str>;
}

impl LayoutSource for HashMap<String, String> {
    fn layout(&self, name: &str) -> Option<&str> {
        self.get(name).map(String::as_str)
    }
}

impl LayoutSource for BTreeMap<String, String> {
    fn layout(&self, name: &str) -> Option<&str> {
        self.get(name).map(String::as_str)
    }
}

/// In-memory set of layout files, keyed by resource name.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LayoutFiles {
    entries: BTreeMap<String, String>,
}

impl LayoutFiles {
    /// Create an empty set.
    pub fn new() -> LayoutFiles {
        LayoutFiles {
            entries: BTreeMap::new(),
        }
    }

    /// Build a set from `(name, xml)` pairs.
    pub fn from_pairs(pairs: &[(&str, &str)]) -> LayoutFiles {
        let mut files = LayoutFiles::new();
        for (name, xml) in pairs {
            files.insert(*name, *xml);
        }
        files
    }

    /// Add or replace one layout.
    pub fn insert(&mut self, name: impl Into<String>, xml: impl Into<String>) {
        self.entries.insert(name.into(), xml.into());
    }

    /// XML of `name`, if present.
    pub fn get(&self, name: &str) -> Option<&str> {
        self.entries.get(name).map(String::as_str)
    }

    /// Sorted layout names.
    pub fn names(&self) -> Vec<&str> {
        self.entries.keys().map(String::as_str).collect()
    }

    /// Number of layouts.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// True when no layout is stored.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

impl LayoutSource for LayoutFiles {
    fn layout(&self, name: &str) -> Option<&str> {
        self.get(name)
    }
}

// ---------------------------------------------------------------------------
// Expanded nodes
// ---------------------------------------------------------------------------

/// Where one expanded node came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Origin {
    /// Layout resource name, or `None` for the document being expanded.
    pub layout: Option<String>,
    /// 1-based line of the element's start tag in that file.
    pub line: usize,
}

/// One view of the expanded layout tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Node {
    /// Element name.
    pub tag: String,
    /// Attributes after include overrides were applied.
    pub attributes: Vec<Attribute>,
    /// Expanded children.
    pub children: Vec<Node>,
    /// Source file and line.
    pub origin: Origin,
}

impl Node {
    /// Value of the first attribute named `name`.
    pub fn attribute(&self, name: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|attribute| attribute.name == name)
            .map(|attribute| attribute.value.as_str())
    }

    /// Normalised view id (`@+id/title` and `@id/title` both become `title`).
    pub fn id(&self) -> Option<&str> {
        self.attribute("android:id").and_then(id_name)
    }

    /// First node with the given id, in pre-order. Accepts a bare name
    /// (`title`) or a full reference (`@+id/title`).
    pub fn find_by_id(&self, id: &str) -> Option<&Node> {
        let wanted = id_name(id).unwrap_or(id);
        if self.id() == Some(wanted) {
            return Some(self);
        }
        self.children
            .iter()
            .find_map(|child| child.find_by_id(wanted))
    }

    /// Pre-order list of this node and every descendant.
    pub fn walk(&self) -> Vec<&Node> {
        let mut nodes = Vec::new();
        self.collect(&mut nodes);
        nodes
    }

    fn collect<'node>(&'node self, out: &mut Vec<&'node Node>) {
        out.push(self);
        for child in &self.children {
            child.collect(out);
        }
    }

    /// Number of nodes in this subtree, including this one.
    pub fn element_count(&self) -> usize {
        1 + self
            .children
            .iter()
            .map(Node::element_count)
            .sum::<usize>()
    }

    /// For a `<ViewStub>`, the layout it inflates at runtime.
    pub fn view_stub_layout(&self) -> Option<&str> {
        if self.tag == "ViewStub" {
            self.attribute("android:layout").and_then(layout_ref_name)
        } else {
            None
        }
    }
}

// ---------------------------------------------------------------------------
// Expansion
// ---------------------------------------------------------------------------

/// Knobs for [`expand_with`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Options {
    /// Maximum nested include levels to expand (default [`MAX_DEPTH`]).
    pub max_depth: usize,
    /// Replace `<ViewStub>` with its target layout (default `false`, which
    /// keeps the stub as a leaf).
    pub inflate_view_stubs: bool,
}

impl Default for Options {
    fn default() -> Options {
        Options {
            max_depth: MAX_DEPTH,
            inflate_view_stubs: false,
        }
    }
}

/// Result of expanding one layout document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Expansion {
    /// Top-level views. Normally one; a `<merge>` document, or a root
    /// `<include>` of one, produces several.
    pub roots: Vec<Node>,
    /// Problems found while parsing and expanding, in visit order.
    pub issues: Vec<Issue>,
    /// Layout names actually expanded, in expansion order (repeats kept).
    pub included: Vec<String>,
}

impl Expansion {
    /// First root, if any.
    pub fn root(&self) -> Option<&Node> {
        self.roots.first()
    }

    /// True when nothing was expanded.
    pub fn is_empty(&self) -> bool {
        self.roots.is_empty()
    }

    /// First node with `id` across all roots.
    pub fn find_by_id(&self, id: &str) -> Option<&Node> {
        self.roots.iter().find_map(|root| root.find_by_id(id))
    }
}

/// Expand `xml` with default [`Options`].
pub fn expand(xml: &str, source: &dyn LayoutSource) -> Expansion {
    expand_with(xml, source, &Options::default())
}

/// Expand `xml`, resolving `<include>`, `<merge>` and - when enabled -
/// `<ViewStub>` against `source`.
///
/// The document is parsed tolerantly and then walked. A layout that is
/// missing, cyclic or too deep is left in place as an unresolved element and
/// reported in [`Expansion::issues`], so the caller always gets a finite tree.
pub fn expand_with(xml: &str, source: &dyn LayoutSource, options: &Options) -> Expansion {
    let mut expander = Expander {
        source,
        options,
        issues: Vec::new(),
        included: Vec::new(),
        stack: Vec::new(),
    };
    let roots = expander.expand_document(xml);
    Expansion {
        roots,
        issues: expander.issues,
        included: expander.included,
    }
}

struct Expander<'a> {
    source: &'a dyn LayoutSource,
    options: &'a Options,
    issues: Vec<Issue>,
    included: Vec<String>,
    /// Layout files currently being expanded, for cycle detection.
    stack: Vec<String>,
}

impl<'a> Expander<'a> {
    fn problem(
        &mut self,
        kind: IssueKind,
        layout: Option<&str>,
        line: usize,
        message: impl Into<String>,
    ) {
        note(&mut self.issues, kind, line, layout, message);
    }

    /// Merge parse issues into the expansion, attributing them to `layout`.
    fn absorb_issues(&mut self, issues: Vec<Issue>, layout: Option<&str>) {
        for mut issue in issues {
            if self.issues.len() >= MAX_ISSUES {
                return;
            }
            issue.layout = layout.map(str::to_string);
            self.issues.push(issue);
        }
    }

    fn expand_document(&mut self, xml: &str) -> Vec<Node> {
        let parsed = parse(xml);
        self.absorb_issues(parsed.issues, None);
        match parsed.root {
            Some(root) => self.expand_root(root, None, 0),
            None => {
                self.problem(
                    IssueKind::MalformedXml,
                    None,
                    1,
                    "the layout document has no root element",
                );
                Vec::new()
            }
        }
    }

    /// Expand a document or include target. A `<merge>` root contributes its
    /// children, an `<include>` root is resolved, anything else is one view.
    fn expand_root(&mut self, element: Element, layout: Option<&str>, depth: usize) -> Vec<Node> {
        if element.tag == "merge" {
            self.expand_children(element, layout, depth)
        } else if element.tag == "include" {
            self.expand_include(element, layout, depth)
        } else {
            vec![self.expand_view(element, layout, depth)]
        }
    }

    fn expand_children(
        &mut self,
        element: Element,
        layout: Option<&str>,
        depth: usize,
    ) -> Vec<Node> {
        let mut nodes = Vec::new();
        for child in element.children {
            self.expand_child(&mut nodes, child, layout, depth);
        }
        nodes
    }

    fn expand_view(&mut self, element: Element, layout: Option<&str>, depth: usize) -> Node {
        let mut children = Vec::new();
        for child in element.children {
            self.expand_child(&mut children, child, layout, depth);
        }
        Node {
            tag: element.tag,
            attributes: element.attributes,
            children,
            origin: Origin {
                layout: layout.map(str::to_string),
                line: element.line,
            },
        }
    }

    /// Expand one child into `out`: an include or merge may produce zero,
    /// one or several nodes.
    fn expand_child(
        &mut self,
        out: &mut Vec<Node>,
        element: Element,
        layout: Option<&str>,
        depth: usize,
    ) {
        if element.tag == "include" {
            let nodes = self.expand_include(element, layout, depth);
            out.extend(nodes);
        } else if element.tag == "merge" {
            self.problem(
                IssueKind::MergeNotRoot,
                layout,
                element.line,
                "<merge> is only meaningful as the root of an included layout; its children are flattened",
            );
            for child in element.children {
                self.expand_child(out, child, layout, depth);
            }
        } else if element.tag == "ViewStub" && self.options.inflate_view_stubs {
            let nodes = self.expand_view_stub(element, layout, depth);
            out.extend(nodes);
        } else {
            out.push(self.expand_view(element, layout, depth));
        }
    }

    fn expand_include(
        &mut self,
        element: Element,
        layout: Option<&str>,
        depth: usize,
    ) -> Vec<Node> {
        let line = element.line;
        let reference = match element.attribute("layout") {
            Some(reference) => reference.to_string(),
            None => {
                self.problem(
                    IssueKind::InvalidLayoutRef,
                    layout,
                    line,
                    "<include> has no layout attribute",
                );
                return vec![self.keep(element, layout)];
            }
        };
        let name = match layout_ref_name(&reference) {
            Some(name) => name.to_string(),
            None => {
                self.problem(
                    IssueKind::InvalidLayoutRef,
                    layout,
                    line,
                    format!("`{}` is not a layout reference", reference),
                );
                return vec![self.keep(element, layout)];
            }
        };
        match self.inflate_named(&name, line, layout, depth) {
            Some(mut nodes) => {
                self.apply_overrides(&mut nodes, &element.attributes, layout, line);
                nodes
            }
            None => vec![self.keep(element, layout)],
        }
    }

    fn expand_view_stub(
        &mut self,
        element: Element,
        layout: Option<&str>,
        depth: usize,
    ) -> Vec<Node> {
        let line = element.line;
        let reference = match element.attribute("android:layout") {
            Some(reference) => reference.to_string(),
            None => return vec![self.keep(element, layout)],
        };
        let name = match layout_ref_name(&reference) {
            Some(name) => name.to_string(),
            None => {
                self.problem(
                    IssueKind::InvalidLayoutRef,
                    layout,
                    line,
                    format!("`{}` is not a layout reference", reference),
                );
                return vec![self.keep(element, layout)];
            }
        };
        let stub_id = element.attribute("android:id").map(str::to_string);
        match self.inflate_named(&name, line, layout, depth) {
            Some(mut nodes) => {
                if let Some(stub_id) = stub_id {
                    if let Some(root) = nodes.first_mut() {
                        if root.attribute("android:id").is_none() {
                            set_attribute(root, "android:id", &stub_id);
                        }
                    }
                }
                if nodes.is_empty() {
                    vec![self.keep(element, layout)]
                } else {
                    nodes
                }
            }
            None => vec![self.keep(element, layout)],
        }
    }

    /// Resolve one layout reference. `None` means the include stays visible
    /// as an unresolved element; the reason is already in the issue list.
    fn inflate_named(
        &mut self,
        name: &str,
        line: usize,
        layout: Option<&str>,
        depth: usize,
    ) -> Option<Vec<Node>> {
        if self.stack.iter().any(|open| open == name) {
            self.problem(
                IssueKind::IncludeCycle,
                layout,
                line,
                format!(
                    "`@layout/{}` is already being included; the cycle is not expanded",
                    name
                ),
            );
            return None;
        }
        if depth >= self.options.max_depth {
            self.problem(
                IssueKind::TooDeep,
                layout,
                line,
                format!(
                    "include nesting is deeper than {} levels; `@layout/{}` is not expanded",
                    self.options.max_depth, name
                ),
            );
            return None;
        }
        let xml = match self.source.layout(name) {
            Some(xml) => xml.to_string(),
            None => {
                self.problem(
                    IssueKind::MissingLayout,
                    layout,
                    line,
                    format!("`@layout/{}` was not found", name),
                );
                return None;
            }
        };
        self.included.push(name.to_string());
        self.stack.push(name.to_string());
        let parsed = parse(&xml);
        self.absorb_issues(parsed.issues, Some(name));
        let nodes = match parsed.root {
            Some(root) => self.expand_root(root, Some(name), depth + 1),
            None => {
                self.problem(
                    IssueKind::MalformedXml,
                    Some(name),
                    1,
                    "the included layout has no root element",
                );
                Vec::new()
            }
        };
        self.stack.pop();
        Some(nodes)
    }

    /// Keep an element that could not be expanded, without its children.
    fn keep(&self, element: Element, layout: Option<&str>) -> Node {
        Node {
            tag: element.tag,
            attributes: element.attributes,
            children: Vec::new(),
            origin: Origin {
                layout: layout.map(str::to_string),
                line: element.line,
            },
        }
    }

    /// Apply Android's `<include>` attribute rules to the expanded roots.
    ///
    /// `android:id` and `android:visibility` always override the root.
    /// `android:layout_width`/`height` override individually. Every other
    /// `android:layout_*` attribute only takes effect when both dimensions
    /// are overridden, matching the documented Android behaviour. Remaining
    /// attributes are ignored, as Android ignores them.
    fn apply_overrides(
        &mut self,
        nodes: &mut [Node],
        attributes: &[Attribute],
        layout: Option<&str>,
        line: usize,
    ) {
        let has_width = attributes
            .iter()
            .any(|attribute| attribute.name == "android:layout_width");
        let has_height = attributes
            .iter()
            .any(|attribute| attribute.name == "android:layout_height");
        let single = nodes.len() == 1;
        for attribute in attributes {
            let name = attribute.name.as_str();
            if name == "layout" || name.starts_with("xmlns:") || name.starts_with("tools:") {
                continue;
            }
            let direct = matches!(
                name,
                "android:id"
                    | "android:visibility"
                    | "android:layout_width"
                    | "android:layout_height"
            );
            if direct {
                if single {
                    set_attribute(&mut nodes[0], name, &attribute.value);
                } else {
                    self.problem(
                        IssueKind::IgnoredIncludeAttribute,
                        layout,
                        line,
                        format!(
                            "`{}` cannot be applied because the included layout has no single root",
                            name
                        ),
                    );
                }
            } else if name.starts_with("android:layout_") {
                if single && has_width && has_height {
                    set_attribute(&mut nodes[0], name, &attribute.value);
                } else {
                    self.problem(
                        IssueKind::IgnoredIncludeAttribute,
                        layout,
                        line,
                        format!(
                            "`{}` on <include> needs both android:layout_width and android:layout_height",
                            name
                        ),
                    );
                }
            } else {
                self.problem(
                    IssueKind::IgnoredIncludeAttribute,
                    layout,
                    line,
                    format!("`{}` on <include> is ignored by Android", name),
                );
            }
        }
    }
}

fn set_attribute(node: &mut Node, name: &str, value: &str) {
    if let Some(attribute) = node
        .attributes
        .iter_mut()
        .find(|attribute| attribute.name == name)
    {
        attribute.value = value.to_string();
    } else {
        node.attributes.push(Attribute {
            name: name.to_string(),
            value: value.to_string(),
        });
    }
}

// ---------------------------------------------------------------------------
// Reference helpers
// ---------------------------------------------------------------------------

/// Resource name of a layout reference: `@layout/footer` -> `footer`.
///
/// Accepts an optional package (`@com.example:layout/item`), an optional
/// leading `@`, and a bare name (`footer`). Anything with a non-layout type
/// (`@string/app_name`, `@null`) or an empty name returns `None`.
pub fn layout_ref_name(value: &str) -> Option<&str> {
    let value = value.trim();
    if value.is_empty() {
        return None;
    }
    match value.split_once('/') {
        Some((type_part, name)) => {
            let type_part = type_part.strip_prefix('@').unwrap_or(type_part);
            let kind = type_part.rsplit(':').next().unwrap_or(type_part);
            let name = name.trim();
            if kind == "layout" && !name.is_empty() && !name.contains('/') {
                Some(name)
            } else {
                None
            }
        }
        None => {
            if value.starts_with('@') || value.contains(':') {
                None
            } else {
                Some(value)
            }
        }
    }
}

/// Normalised id of a view reference: `@+id/title` and `@id/title` both
/// return `title`. `None` when the value is not an id reference.
pub fn id_name(value: &str) -> Option<&str> {
    let value = value.trim();
    let rest = value.strip_prefix('@').unwrap_or(value);
    let rest = rest.strip_prefix('+').unwrap_or(rest);
    let (kind, name) = rest.split_once('/')?;
    let kind = kind.rsplit(':').next().unwrap_or(kind);
    let name = name.trim();
    if kind == "id" && !name.is_empty() && !name.contains('/') {
        Some(name)
    } else {
        None
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    const MAIN: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<LinearLayout xmlns:android="http://schemas.android.com/apk/res/android"
    android:id="@+id/root"
    android:layout_width="match_parent"
    android:layout_height="match_parent"
    android:orientation="vertical">
    <TextView android:id="@+id/title"
        android:layout_width="wrap_content"
        android:layout_height="wrap_content"
        android:text="Hello" />
    <include layout="@layout/footer"
        android:id="@+id/footer"
        android:layout_width="match_parent"
        android:layout_height="40dp" />
</LinearLayout>"#;

    const FOOTER: &str = r#"<FrameLayout xmlns:android="http://schemas.android.com/apk/res/android"
    android:layout_width="wrap_content"
    android:layout_height="wrap_content">
    <Button android:id="@+id/action"
        android:layout_width="wrap_content"
        android:layout_height="wrap_content"
        android:text="OK" />
</FrameLayout>"#;

    fn files() -> LayoutFiles {
        LayoutFiles::from_pairs(&[("footer", FOOTER)])
    }

    fn issue_line(document: &str, needle: &str) -> usize {
        document
            .lines()
            .position(|line| line.contains(needle))
            .expect("needle is in the document")
            + 1
    }

    #[test]
    fn default_options_match_the_constants() {
        let options = Options::default();
        assert_eq!(options.max_depth, MAX_DEPTH);
        assert!(!options.inflate_view_stubs);
    }

    #[test]
    fn include_is_replaced_by_the_included_root() {
        let expansion = expand(MAIN, &files());
        assert!(
            expansion.issues.is_empty(),
            "unexpected issues: {:?}",
            expansion.issues
        );
        let root = expansion.root().expect("root");
        assert_eq!(root.tag, "LinearLayout");
        assert_eq!(root.children.len(), 2);
        let footer = &root.children[1];
        assert_eq!(footer.tag, "FrameLayout");
        assert_eq!(footer.origin.layout.as_deref(), Some("footer"));
        assert_eq!(footer.origin.line, 1);
        assert_eq!(footer.children.len(), 1);
        assert_eq!(footer.children[0].tag, "Button");
        // The include's attributes override the included root's.
        assert_eq!(footer.attribute("android:id"), Some("@+id/footer"));
        assert_eq!(footer.attribute("android:layout_width"), Some("match_parent"));
        assert_eq!(footer.attribute("android:layout_height"), Some("40dp"));
        assert_eq!(expansion.included, vec!["footer".to_string()]);
    }

    #[test]
    fn layout_parameter_overrides_need_both_dimensions() {
        let main = r#"<LinearLayout xmlns:android="http://schemas.android.com/apk/res/android">
    <include layout="@layout/footer"
        android:layout_width="100dp"
        android:layout_margin="8dp" />
</LinearLayout>"#;
        let expansion = expand(main, &files());
        let included = &expansion.root().expect("root").children[0];
        assert_eq!(included.attribute("android:layout_width"), Some("100dp"));
        assert_eq!(included.attribute("android:layout_margin"), None);
        assert!(expansion.issues.iter().any(|issue| {
            issue.kind == IssueKind::IgnoredIncludeAttribute
                && issue.message.contains("android:layout_margin")
        }));
    }

    #[test]
    fn merge_children_are_flattened_in_place() {
        let parts = r#"<merge xmlns:android="http://schemas.android.com/apk/res/android">
    <TextView android:id="@+id/label" />
    <Button android:id="@+id/confirm" />
</merge>"#;
        let main = r#"<LinearLayout xmlns:android="http://schemas.android.com/apk/res/android">
    <View android:id="@+id/before" />
    <include layout="@layout/parts" />
    <View android:id="@+id/after" />
</LinearLayout>"#;
        let expansion = expand(main, &LayoutFiles::from_pairs(&[("parts", parts)]));
        assert!(
            expansion.issues.is_empty(),
            "unexpected issues: {:?}",
            expansion.issues
        );
        let tags: Vec<&str> = expansion
            .root()
            .expect("root")
            .children
            .iter()
            .map(|child| child.tag.as_str())
            .collect();
        assert_eq!(tags, ["View", "TextView", "Button", "View"]);
    }

    #[test]
    fn a_merge_document_expands_to_several_roots() {
        let parts = "<merge><TextView /><Button /></merge>";
        let expansion = expand(parts, &LayoutFiles::new());
        assert_eq!(expansion.roots.len(), 2);
        assert_eq!(expansion.roots[0].tag, "TextView");
        assert_eq!(expansion.roots[1].tag, "Button");
    }

    #[test]
    fn include_cycle_is_reported_and_stops() {
        let a = r#"<FrameLayout><include layout="@layout/b" /></FrameLayout>"#;
        let b = r#"<FrameLayout><include layout="@layout/a" /></FrameLayout>"#;
        let expansion = expand(a, &LayoutFiles::from_pairs(&[("a", a), ("b", b)]));
        assert!(expansion
            .issues
            .iter()
            .any(|issue| issue.kind == IssueKind::IncludeCycle));
        // Finite: the repeated include stays unresolved instead of looping.
        assert!(expansion.root().expect("root").element_count() <= 5);
    }

    #[test]
    fn missing_layout_is_reported_and_the_include_stays_visible() {
        let expansion = expand(MAIN, &LayoutFiles::new());
        let expected_line = issue_line(MAIN, "<include");
        let issue = expansion
            .issues
            .iter()
            .find(|issue| issue.kind == IssueKind::MissingLayout)
            .expect("missing-layout issue");
        assert_eq!(issue.line, expected_line);
        assert_eq!(issue.layout, None);
        assert!(expansion
            .root()
            .expect("root")
            .children
            .iter()
            .any(|node| node.tag == "include"));
    }

    #[test]
    fn invalid_layout_references_are_reported() {
        let no_layout = r#"<FrameLayout><include android:id="@+id/x" /></FrameLayout>"#;
        let wrong_type = r#"<FrameLayout><include layout="@string/app_name" /></FrameLayout>"#;
        let null_ref = r#"<FrameLayout><include layout="@null" /></FrameLayout>"#;
        for xml in [no_layout, wrong_type, null_ref] {
            let expansion = expand(xml, &LayoutFiles::new());
            assert!(
                expansion
                    .issues
                    .iter()
                    .any(|issue| issue.kind == IssueKind::InvalidLayoutRef),
                "no invalid-reference issue for {xml}: {:?}",
                expansion.issues
            );
        }
    }

    #[test]
    fn include_attributes_android_ignores_are_reported() {
        let main = r#"<LinearLayout>
    <include layout="@layout/footer"
        android:text="nope"
        android:padding="4dp"
        tools:visibility="gone" />
</LinearLayout>"#;
        let expansion = expand(main, &files());
        let ignored: Vec<&Issue> = expansion
            .issues
            .iter()
            .filter(|issue| issue.kind == IssueKind::IgnoredIncludeAttribute)
            .collect();
        // android:text and android:padding are ignored; tools: is design-time.
        assert_eq!(ignored.len(), 2, "{:?}", ignored);
    }

    #[test]
    fn view_stub_is_lazy_by_default_and_can_be_inflated() {
        let stub_layout = r#"<FrameLayout xmlns:android="http://schemas.android.com/apk/res/android">
    <ViewStub android:id="@+id/stub"
        android:layout="@layout/card"
        android:layout_width="wrap_content"
        android:layout_height="wrap_content" />
</FrameLayout>"#;
        let card = r#"<TextView xmlns:android="http://schemas.android.com/apk/res/android"
    android:layout_width="wrap_content"
    android:layout_height="wrap_content"
    android:text="card" />"#;
        let source = LayoutFiles::from_pairs(&[("card", card)]);

        let lazy = expand(stub_layout, &source);
        assert_eq!(lazy.root().expect("root").children[0].tag, "ViewStub");
        assert_eq!(
            lazy.root().expect("root").children[0].view_stub_layout(),
            Some("card")
        );

        let options = Options {
            inflate_view_stubs: true,
            ..Options::default()
        };
        let eager = expand_with(stub_layout, &source, &options);
        let child = &eager.root().expect("root").children[0];
        assert_eq!(child.tag, "TextView");
        // The stub's id moves to the inflated root when it has none.
        assert_eq!(child.attribute("android:id"), Some("@+id/stub"));
    }

    #[test]
    fn nested_includes_keep_provenance_per_file() {
        let outer = r#"<FrameLayout><include layout="@layout/middle" /></FrameLayout>"#;
        let middle = r#"<LinearLayout><include layout="@layout/inner" /></LinearLayout>"#;
        let inner = r#"<TextView android:id="@+id/leaf" />"#;
        let expansion = expand(
            outer,
            &LayoutFiles::from_pairs(&[("middle", middle), ("inner", inner)]),
        );
        let middle_node = &expansion.root().expect("root").children[0];
        assert_eq!(middle_node.origin.layout.as_deref(), Some("middle"));
        let inner_node = &middle_node.children[0];
        assert_eq!(inner_node.tag, "TextView");
        assert_eq!(inner_node.origin.layout.as_deref(), Some("inner"));
        assert_eq!(
            expansion.included,
            ["middle".to_string(), "inner".to_string()]
        );
    }

    #[test]
    fn an_include_at_the_document_root_is_expanded() {
        let main = r#"<include layout="@layout/footer" />"#;
        let expansion = expand(main, &files());
        assert_eq!(expansion.root().expect("root").tag, "FrameLayout");
    }

    #[test]
    fn include_depth_is_capped() {
        let root = r#"<FrameLayout><include layout="@layout/a" /></FrameLayout>"#;
        let a = r#"<FrameLayout><include layout="@layout/b" /></FrameLayout>"#;
        let b = r#"<FrameLayout><include layout="@layout/c" /></FrameLayout>"#;
        let c = "<FrameLayout />";
        let source = LayoutFiles::from_pairs(&[("a", a), ("b", b), ("c", c)]);
        let options = Options {
            max_depth: 1,
            inflate_view_stubs: false,
        };
        let expansion = expand_with(root, &source, &options);
        assert!(expansion
            .issues
            .iter()
            .any(|issue| issue.kind == IssueKind::TooDeep));
        assert_eq!(expansion.included, ["a".to_string()]);
    }

    #[test]
    fn parser_decodes_entities_and_keeps_source_locations() {
        let xml = "<a t=\"&lt;x&gt; &amp; &#65; &#x1F642;\"/>";
        let parsed = parse(xml);
        let root = parsed.root.expect("root");
        assert_eq!(root.tag, "a");
        assert_eq!(root.attribute("t"), Some("<x> & A \u{1F642}"));
        assert_eq!(root.line, 1);
        assert_eq!(root.start, 0);
        assert_eq!(root.end, xml.len());
        assert!(parsed.issues.is_empty(), "{:?}", parsed.issues);

        let multiline = "<root>\n  <child\n     attr=\"1\"/>\n</root>";
        let parsed = parse(multiline);
        let root = parsed.root.expect("root");
        assert_eq!(root.line, 1);
        assert_eq!(root.children[0].tag, "child");
        assert_eq!(root.children[0].line, 2);
    }

    #[test]
    fn malformed_documents_do_not_panic() {
        let inputs = [
            "",
            "<",
            "<<<>>>",
            "<a",
            "<a b='",
            "<a><b></a>",
            "<!--",
            "<a>&bogus;</a>",
            "</a>",
            "<a b=c/>",
            "<!DOCTYPE x [<!ENTITY y 'z'>]><a/>",
            "\u{1F642}<a x='\u{1F642}'/>",
        ];
        for input in inputs {
            let parsed = parse(input);
            let _ = (parsed.root, parsed.issues);
        }
    }

    #[test]
    fn deep_nesting_is_flattened_at_the_cap() {
        let extra = 60;
        let mut xml = String::new();
        for _ in 0..(MAX_XML_DEPTH + extra) {
            xml.push_str("<v>");
        }
        xml.push_str(&"</v>".repeat(MAX_XML_DEPTH + extra));

        fn depth(element: &Element) -> usize {
            1 + element.children.iter().map(depth).max().unwrap_or(0)
        }

        let parsed = parse(&xml);
        let root = parsed.root.expect("root");
        assert!(depth(&root) <= MAX_XML_DEPTH, "depth {}", depth(&root));
        assert!(parsed
            .issues
            .iter()
            .any(|issue| issue.kind == IssueKind::TooDeep));
    }

    #[test]
    fn expansion_never_panics_on_hostile_input() {
        let hostile = [
            "<include layout='@layout/a'/>",
            "<merge>",
            "\u{1F642}<a x='\u{1F642}'>",
            "<include layout='@layout/a'",
            "<?xml",
            "<include layout='@layout/a'><include layout='@layout/a'/></include>",
        ];
        let source = LayoutFiles::from_pairs(&[("a", "<include layout='@layout/a'/>")]);
        for input in hostile {
            let expansion = expand(input, &source);
            let _ = expansion.root();
            let _ = expansion.issues.len();
        }
    }

    #[test]
    fn layout_reference_names() {
        assert_eq!(layout_ref_name("@layout/footer"), Some("footer"));
        assert_eq!(
            layout_ref_name("@android:layout/simple_list_item_1"),
            Some("simple_list_item_1")
        );
        assert_eq!(layout_ref_name("@com.example:layout/item"), Some("item"));
        assert_eq!(layout_ref_name("layout/footer"), Some("footer"));
        assert_eq!(layout_ref_name("footer"), Some("footer"));
        assert_eq!(layout_ref_name("@string/app_name"), None);
        assert_eq!(layout_ref_name("@null"), None);
        assert_eq!(layout_ref_name("@layout/"), None);
        assert_eq!(layout_ref_name(""), None);
    }

    #[test]
    fn id_reference_names() {
        assert_eq!(id_name("@+id/title"), Some("title"));
        assert_eq!(id_name("@id/title"), Some("title"));
        assert_eq!(id_name("@android:id/list"), Some("list"));
        assert_eq!(id_name("@layout/title"), None);
        assert_eq!(id_name("title"), None);
    }

    #[test]
    fn node_queries_walk_the_tree() {
        let expansion = expand(MAIN, &files());
        let title = expansion.find_by_id("title").expect("title");
        assert_eq!(title.tag, "TextView");
        assert!(expansion.find_by_id("@+id/title").is_some());
        let root = expansion.root().expect("root");
        assert_eq!(root.element_count(), 4);
        let tags: Vec<&str> = root.walk().iter().map(|node| node.tag.as_str()).collect();
        assert_eq!(tags, ["LinearLayout", "TextView", "FrameLayout", "Button"]);
    }

    #[test]
    fn multiple_root_documents_report_an_issue() {
        let parsed = parse("<a/><b/>");
        assert_eq!(parsed.root.expect("root").tag, "a");
        assert!(parsed
            .issues
            .iter()
            .any(|issue| issue.kind == IssueKind::MalformedXml));
    }

    #[test]
    fn issue_lists_stay_bounded() {
        let xml = "</a>".repeat(MAX_ISSUES * 2);
        let parsed = parse(&xml);
        assert_eq!(parsed.issues.len(), MAX_ISSUES);
    }

    #[test]
    fn layout_files_map_behaves_like_a_source() {
        let mut files = LayoutFiles::new();
        assert!(files.is_empty());
        files.insert("footer", FOOTER);
        assert_eq!(files.len(), 1);
        assert_eq!(files.names(), vec!["footer"]);
        assert!(files.layout("footer").is_some());
        assert!(files.layout("header").is_none());

        let mut map: HashMap<String, String> = HashMap::new();
        map.insert("footer".to_string(), FOOTER.to_string());
        assert!(map.layout("footer").is_some());

        let mut tree: BTreeMap<String, String> = BTreeMap::new();
        tree.insert("footer".to_string(), FOOTER.to_string());
        assert!(tree.layout("footer").is_some());
    }
}
