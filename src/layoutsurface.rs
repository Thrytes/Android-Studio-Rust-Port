//! Layout design surface document model (catalog RS-122).
//!
//! The Design view of the layout editor places, moves and deletes widgets and
//! then persists the result as XML. This module is the headless model behind
//! that view: no egui, no file access, no Android SDK.
//!
//! * [`Element`] is one XML element - a tag, ordered attributes and children.
//! * [`LayoutDocument`] owns one layout tree plus its undo and redo history.
//! * Every edit is addressed by a [`Path`] (the child indices from the root)
//!   and returns the path of what it created.
//! * [`LayoutDocument::parse`] loads an Android layout XML subset back into
//!   the model, so a file can be opened, edited and serialized.
//!
//! # XML subset
//!
//! The reader is tolerant because a layout is edited while it is open: the
//! declaration, comments, CDATA, DOCTYPE, single or double quotes, unquoted
//! values, valueless attributes, self-closing tags, unclosed tags, stray
//! closing tags and duplicate attributes are all accepted. The five predefined
//! entities and numeric character references are decoded. Text content is not
//! represented - an Android layout is a tree of elements, not mixed content.
//!
//! # Guarantees
//!
//! Everything here is `std`-only. Nesting is capped at [`MAX_DEPTH`], parser
//! notes at [`MAX_NOTES`] and undo history at the document's undo limit; all
//! offsets count characters, and no input - however malformed - can panic the
//! parser, the editor or the serializer.

use std::collections::BTreeMap;
use std::fmt;

/// Deepest nesting the parser keeps and the editor creates.
///
/// The root element has path length 0, so an element at path length
/// `MAX_DEPTH` is the deepest one a document can hold.
pub const MAX_DEPTH: usize = 128;

/// Most parser notes kept for one document; further notes are dropped so a
/// pathological input cannot grow the note list without bound.
pub const MAX_NOTES: usize = 100;

/// Number of undo steps a fresh document remembers.
pub const DEFAULT_UNDO_LIMIT: usize = 100;

/// Location of an element: the child indices from the root.
///
/// The root itself is the empty path, its first child is `[0]`, and
/// `[2, 0]` is the first child of the third child of the root.
pub type Path = Vec<usize>;

// ---------------------------------------------------------------------------
// Attribute
// ---------------------------------------------------------------------------

/// One XML attribute: its name exactly as written (`android:id`,
/// `xmlns:app`, `layout`) and its decoded value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attribute {
    name: String,
    value: String,
}

impl Attribute {
    /// Create an attribute.
    pub fn new(name: impl Into<String>, value: impl Into<String>) -> Attribute {
        Attribute {
            name: name.into(),
            value: value.into(),
        }
    }

    /// The attribute name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The decoded attribute value.
    pub fn value(&self) -> &str {
        &self.value
    }

    /// Replace the value.
    pub fn set_value(&mut self, value: impl Into<String>) {
        self.value = value.into();
    }
}

// ---------------------------------------------------------------------------
// Element
// ---------------------------------------------------------------------------

/// One XML element of a layout: a tag, its attributes in document order and
/// its child elements.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Element {
    tag: String,
    attributes: Vec<Attribute>,
    children: Vec<Element>,
}

impl Element {
    /// Create an element with no attributes and no children.
    pub fn new(tag: impl Into<String>) -> Element {
        Element {
            tag: tag.into(),
            attributes: Vec::new(),
            children: Vec::new(),
        }
    }

    /// The element name (`LinearLayout`, `com.example.CustomView`, ...).
    pub fn tag(&self) -> &str {
        &self.tag
    }

    /// Rename the element.
    pub fn set_tag(&mut self, tag: impl Into<String>) {
        self.tag = tag.into();
    }

    /// All attributes in document order.
    pub fn attributes(&self) -> &[Attribute] {
        &self.attributes
    }

    /// The first attribute called `name`, decoded.
    pub fn attribute(&self, name: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|attribute| attribute.name == name)
            .map(|attribute| attribute.value.as_str())
    }

    /// Replace the value of `name`, or append the attribute when it is new.
    pub fn set_attribute(&mut self, name: &str, value: impl Into<String>) {
        let value = value.into();
        if let Some(attribute) = self
            .attributes
            .iter_mut()
            .find(|attribute| attribute.name == name)
        {
            attribute.value = value;
        } else {
            self.attributes.push(Attribute {
                name: name.to_string(),
                value,
            });
        }
    }

    /// Remove `name` and return it.
    pub fn remove_attribute(&mut self, name: &str) -> Option<Attribute> {
        let index = self
            .attributes
            .iter()
            .position(|attribute| attribute.name == name)?;
        Some(self.attributes.remove(index))
    }

    /// The raw `android:id` value (`@+id/title`), if the element has one.
    pub fn id(&self) -> Option<&str> {
        self.attribute("android:id")
    }

    /// The id without its `@+id/` or `@id/` prefix (`title`).
    ///
    /// This is the name other views constrain to and the name the preview
    /// shows, so duplicate detection compares these names, not the raw
    /// attribute: `@+id/title` and `@id/title` are the same id.
    pub fn id_name(&self) -> Option<&str> {
        self.id().map(normalize_id)
    }

    /// Child elements in document order.
    pub fn children(&self) -> &[Element] {
        &self.children
    }

    /// The child at `index`.
    pub fn child(&self, index: usize) -> Option<&Element> {
        self.children.get(index)
    }

    /// Append a child and return its index.
    pub fn push_child(&mut self, child: Element) -> usize {
        self.children.push(child);
        self.children.len() - 1
    }

    /// Insert a child before `index`; `index == children().len()` appends.
    pub fn insert_child(&mut self, index: usize, child: Element) -> Result<(), EditError> {
        let len = self.children.len();
        if index > len {
            return Err(EditError::IndexOutOfBounds { index, len });
        }
        self.children.insert(index, child);
        Ok(())
    }

    /// Remove and return the child at `index`.
    pub fn remove_child(&mut self, index: usize) -> Option<Element> {
        if index < self.children.len() {
            Some(self.children.remove(index))
        } else {
            None
        }
    }

    /// Number of levels in this subtree; a leaf is `1`.
    pub fn height(&self) -> usize {
        self.children
            .iter()
            .map(Element::height)
            .max()
            .unwrap_or(0)
            + 1
    }

    /// Number of descendants, not counting this element.
    pub fn descendant_count(&self) -> usize {
        self.children
            .iter()
            .map(|child| 1 + child.descendant_count())
            .sum()
    }

    /// Number of elements in this subtree, counting this element.
    pub fn element_count(&self) -> usize {
        1 + self.descendant_count()
    }

    /// Find the first element (pre-order) whose normalized id is `id`.
    pub fn find_by_id(&self, id: &str) -> Option<&Element> {
        let wanted = normalize_id(id);
        if self.id_name() == Some(wanted) {
            return Some(self);
        }
        self.children
            .iter()
            .find_map(|child| child.find_by_id(&wanted))
    }

    /// Serialize this element (and its subtree) as indented XML without an
    /// XML declaration and without a trailing newline.
    pub fn to_xml(&self) -> String {
        let mut out = String::new();
        self.write_xml(&mut out, 0);
        out
    }

    /// Append this element to `out`, indented by `indent` levels of four
    /// spaces. Children each end with a newline; the closing tag does not.
    fn write_xml(&self, out: &mut String, indent: usize) {
        push_indent(out, indent);
        out.push('<');
        out.push_str(&self.tag);
        for attribute in &self.attributes {
            out.push(' ');
            out.push_str(&attribute.name);
            out.push_str("=\"");
            escape_into(&attribute.value, out);
            out.push('"');
        }
        if self.children.is_empty() {
            out.push_str(" />");
        } else {
            out.push_str(">\n");
            for child in &self.children {
                child.write_xml(out, indent + 1);
                out.push('\n');
            }
            push_indent(out, indent);
            out.push_str("</");
            out.push_str(&self.tag);
            out.push('>');
        }
    }
}

fn push_indent(out: &mut String, indent: usize) {
    for _ in 0..indent {
        out.push_str("    ");
    }
}

/// Escape an attribute value for a double-quoted XML attribute.
fn escape_into(value: &str, out: &mut String) {
    for c in value.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(c),
        }
    }
}

/// Strip the `@+id/` or `@id/` prefix from a view id.
fn normalize_id(value: &str) -> &str {
    value
        .strip_prefix("@+id/")
        .or_else(|| value.strip_prefix("@id/"))
        .unwrap_or(value)
}

/// Render a path for messages: `the root`, `0`, `0/2`.
fn format_path(path: &[usize]) -> String {
    if path.is_empty() {
        return "the root".to_string();
    }
    let mut out = String::new();
    for (position, index) in path.iter().enumerate() {
        if position > 0 {
            out.push('/');
        }
        out.push_str(&index.to_string());
    }
    out
}

/// Whether a tag or attribute name can be written as XML without quoting.
fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | ':'))
}

// ---------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------

/// Why an edit was rejected. A rejected edit never changes the document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditError {
    /// The document has no root element yet.
    NoRoot,
    /// No element exists at the path.
    NoSuchElement(Path),
    /// The operation needs a parent element and was given the root.
    NoParent,
    /// The child index is past the end of the parent's children.
    IndexOutOfBounds {
        /// Requested index.
        index: usize,
        /// Number of children; `index == len` would append.
        len: usize,
    },
    /// Moving an element into itself or one of its descendants.
    WouldCycle,
    /// The edit would create an element deeper than [`MAX_DEPTH`].
    TooDeep {
        /// Path length the deepest created element would have.
        depth: usize,
        /// Allowed maximum.
        max: usize,
    },
    /// The element name is empty or cannot be serialized as XML.
    InvalidTag(String),
    /// The attribute name is empty or cannot be serialized as XML.
    InvalidAttributeName(String),
}

impl fmt::Display for EditError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EditError::NoRoot => write!(f, "the document has no root element"),
            EditError::NoSuchElement(path) => {
                write!(f, "no element at {}", format_path(path))
            }
            EditError::NoParent => write!(f, "the operation needs a parent element"),
            EditError::IndexOutOfBounds { index, len } => write!(
                f,
                "child index {} is out of bounds (0..={})",
                index, len
            ),
            EditError::WouldCycle => {
                write!(f, "an element cannot be moved into itself or a descendant")
            }
            EditError::TooDeep { depth, max } => {
                write!(f, "element would reach depth {} (max {})", depth, max)
            }
            EditError::InvalidTag(tag) => write!(f, "invalid element name `{}`", tag),
            EditError::InvalidAttributeName(name) => {
                write!(f, "invalid attribute name `{}`", name)
            }
        }
    }
}

impl std::error::Error for EditError {}

// ---------------------------------------------------------------------------
// Validation
// ---------------------------------------------------------------------------

/// Kind of a [`Issue`] found by [`LayoutDocument::validate`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IssueKind {
    /// Two views declare the same normalized `android:id`.
    DuplicateId,
    /// The element name is empty or not serializable as XML.
    InvalidTag,
    /// An attribute name is empty or not serializable as XML.
    InvalidAttributeName,
    /// An `<include>` without the `layout` attribute it needs.
    IncludeWithoutLayout,
    /// The element is nested deeper than [`MAX_DEPTH`].
    TooDeep,
}

/// One problem found in a document, with the path of the offending element.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Issue {
    /// What is wrong.
    pub kind: IssueKind,
    /// Where it is.
    pub path: Path,
    /// Human-readable explanation.
    pub detail: String,
}

// ---------------------------------------------------------------------------
// Parser notes
// ---------------------------------------------------------------------------

/// Kind of a [`ParseNote`] recorded while reading tolerant XML.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParseNoteKind {
    /// Elements were still open at the end of the input; they were closed.
    UnclosedElement,
    /// A closing tag without a matching open element; it was ignored.
    UnexpectedEndTag,
    /// A second attribute with the same name; the first was kept.
    DuplicateAttribute,
    /// An entity that could not be decoded; it was kept literally.
    MalformedEntity,
    /// A second top-level element; only the first became the root.
    ExtraRootElement,
    /// Nesting past [`MAX_DEPTH`]; the element was flattened.
    DepthLimit,
    /// A tag that ran past the end of the input; it was closed there.
    UnterminatedTag,
}

/// One recoverable problem the tolerant parser met.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseNote {
    /// What happened.
    pub kind: ParseNoteKind,
    /// Character offset in the parsed text.
    pub position: usize,
}

// ---------------------------------------------------------------------------
// LayoutDocument
// ---------------------------------------------------------------------------

/// One layout file being edited on the design surface: the element tree plus
/// its undo and redo history.
///
/// Every method that changes the tree records one undo step on success, and a
/// failed edit leaves both the tree and the history untouched.
#[derive(Debug, Clone)]
pub struct LayoutDocument {
    root: Option<Element>,
    undo: Vec<Option<Element>>,
    redo: Vec<Option<Element>>,
    undo_limit: usize,
}

impl Default for LayoutDocument {
    fn default() -> Self {
        LayoutDocument::new()
    }
}

impl LayoutDocument {
    /// An empty document with no root and the default undo limit.
    pub fn new() -> LayoutDocument {
        LayoutDocument {
            root: None,
            undo: Vec::new(),
            redo: Vec::new(),
            undo_limit: DEFAULT_UNDO_LIMIT,
        }
    }

    /// A document whose root is `root`, with an empty history.
    pub fn from_root(root: Element) -> LayoutDocument {
        LayoutDocument {
            root: Some(root),
            ..LayoutDocument::new()
        }
    }

    /// Parse layout XML tolerantly; the first top-level element becomes the
    /// root. Malformed input yields a best-effort tree, never an error.
    pub fn parse(text: &str) -> LayoutDocument {
        LayoutDocument::parse_with_notes(text).0
    }

    /// Parse layout XML and also return the recovery notes.
    pub fn parse_with_notes(text: &str) -> (LayoutDocument, Vec<ParseNote>) {
        let mut notes = Vec::new();
        let root = parse_document(text, &mut notes);
        (
            LayoutDocument {
                root,
                ..LayoutDocument::new()
            },
            notes,
        )
    }

    /// The root element, if the document has one.
    pub fn root(&self) -> Option<&Element> {
        self.root.as_ref()
    }

    /// Whether the document has no root element.
    pub fn is_empty(&self) -> bool {
        self.root.is_none()
    }

    /// Number of elements in the document.
    pub fn len(&self) -> usize {
        self.root.as_ref().map_or(0, Element::element_count)
    }

    /// The element at `path`, if it exists.
    pub fn element(&self, path: &[usize]) -> Option<&Element> {
        element_at(self.root.as_ref()?, path)
    }

    /// Path of the first element whose normalized id is `id`.
    pub fn find_by_id(&self, id: &str) -> Option<Path> {
        let wanted = normalize_id(id);
        self.walk()
            .into_iter()
            .find(|(_, element)| element.id_name() == Some(wanted))
            .map(|(path, _)| path)
    }

    /// Every element with its path, in pre-order.
    pub fn walk(&self) -> Vec<(Path, &Element)> {
        fn visit<'a>(element: &'a Element, path: &mut Path, out: &mut Vec<(Path, &'a Element)>) {
            out.push((path.clone(), element));
            for (index, child) in element.children().iter().enumerate() {
                path.push(index);
                visit(child, path, out);
                path.pop();
            }
        }
        let mut out = Vec::new();
        if let Some(root) = &self.root {
            visit(root, &mut Vec::new(), &mut out);
        }
        out
    }

    /// Number of undo steps the document keeps.
    pub fn undo_limit(&self) -> usize {
        self.undo_limit
    }

    /// Change the undo limit and drop the oldest steps beyond it.
    ///
    /// A limit of `0` disables undo and redo entirely.
    pub fn set_undo_limit(&mut self, limit: usize) {
        self.undo_limit = limit;
        while self.undo.len() > limit {
            self.undo.remove(0);
        }
        if limit == 0 {
            self.redo.clear();
        }
    }

    /// Whether there is an edit to undo.
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    /// Whether there is an undone edit to redo.
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Undo the last edit; returns `false` when the history is empty.
    pub fn undo(&mut self) -> bool {
        let Some(previous) = self.undo.pop() else {
            return false;
        };
        self.redo.push(self.root.take());
        self.root = previous;
        true
    }

    /// Redo the last undone edit; returns `false` when there is nothing to redo.
    pub fn redo(&mut self) -> bool {
        let Some(next) = self.redo.pop() else {
            return false;
        };
        if self.undo_limit > 0 {
            self.undo.push(self.root.take());
            while self.undo.len() > self.undo_limit {
                self.undo.remove(0);
            }
        }
        self.root = next;
        true
    }

    /// Record one history step. Call only after a successful change.
    fn record(&mut self, snapshot: Option<Element>) {
        if self.undo_limit > 0 {
            self.undo.push(snapshot);
            while self.undo.len() > self.undo_limit {
                self.undo.remove(0);
            }
        }
        self.redo.clear();
    }

    /// Insert `element` as a child of `parent` before `index`.
    ///
    /// An empty document accepts exactly one insertion, `parent == []` and
    /// `index == 0`, which creates the root. Returns the new element's path.
    pub fn insert(
        &mut self,
        parent: &[usize],
        index: usize,
        element: Element,
    ) -> Result<Path, EditError> {
        if !valid_name(element.tag()) {
            return Err(EditError::InvalidTag(element.tag().to_string()));
        }
        if self.root.is_none() {
            if !parent.is_empty() || index != 0 {
                return Err(EditError::NoRoot);
            }
            let depth = element.height() - 1;
            if depth > MAX_DEPTH {
                return Err(EditError::TooDeep {
                    depth,
                    max: MAX_DEPTH,
                });
            }
            let snapshot = self.root.clone();
            self.root = Some(element);
            self.record(snapshot);
            return Ok(Vec::new());
        }
        {
            let root = self.root.as_ref().ok_or(EditError::NoRoot)?;
            let parent_element = element_at(root, parent)
                .ok_or_else(|| EditError::NoSuchElement(parent.to_vec()))?;
            let len = parent_element.children.len();
            if index > len {
                return Err(EditError::IndexOutOfBounds { index, len });
            }
            let depth = parent.len() + element.height();
            if depth > MAX_DEPTH {
                return Err(EditError::TooDeep {
                    depth,
                    max: MAX_DEPTH,
                });
            }
        }
        let snapshot = self.root.clone();
        let inserted = self
            .root
            .as_mut()
            .and_then(|root| element_at_mut(root, parent))
            .map(|parent_element| {
                parent_element.children.insert(index, element);
            });
        if inserted.is_none() {
            return Err(EditError::NoSuchElement(parent.to_vec()));
        }
        self.record(snapshot);
        let mut path = parent.to_vec();
        path.push(index);
        Ok(path)
    }

    /// Remove the element at `path` and return it.
    ///
    /// Removing the root (`path == []`) empties the document.
    pub fn remove(&mut self, path: &[usize]) -> Result<Element, EditError> {
        if path.is_empty() {
            let snapshot = self.root.clone();
            let root = self.root.take().ok_or(EditError::NoRoot)?;
            self.record(snapshot);
            return Ok(root);
        }
        {
            let root = self.root.as_ref().ok_or(EditError::NoRoot)?;
            if element_at(root, path).is_none() {
                return Err(EditError::NoSuchElement(path.to_vec()));
            }
        }
        let snapshot = self.root.clone();
        if let Some(removed) = self.root.as_mut().and_then(|root| take_from(root, path)) {
            self.record(snapshot);
            Ok(removed)
        } else {
            Err(EditError::NoSuchElement(path.to_vec()))
        }
    }

    /// Move the element at `from` to be a child of `parent` at `index`.
    ///
    /// `index` is the final position: it is interpreted after the element has
    /// been taken out, so moving `[1]` to index `2` in the same parent puts it
    /// last. Moving an element into itself or a descendant is rejected with
    /// [`EditError::WouldCycle`].
    pub fn move_element(
        &mut self,
        from: &[usize],
        parent: &[usize],
        index: usize,
    ) -> Result<Path, EditError> {
        let root = self.root.as_ref().ok_or(EditError::NoRoot)?;
        let moved = element_at(root, from)
            .ok_or_else(|| EditError::NoSuchElement(from.to_vec()))?;
        let target = element_at(root, parent)
            .ok_or_else(|| EditError::NoSuchElement(parent.to_vec()))?;
        if from.is_empty() || parent.starts_with(from) {
            return Err(EditError::WouldCycle);
        }
        let height = moved.height();
        let direct_child =
            from.len() == parent.len() + 1 && &from[..parent.len()] == parent;
        let len_after = target.children.len() - usize::from(direct_child);
        if index > len_after {
            return Err(EditError::IndexOutOfBounds {
                index,
                len: len_after,
            });
        }
        let depth = parent.len() + height;
        if depth > MAX_DEPTH {
            return Err(EditError::TooDeep {
                depth,
                max: MAX_DEPTH,
            });
        }
        let adjusted = adjust_after_removal(parent, from);
        let mut tree = self.root.clone().ok_or(EditError::NoRoot)?;
        let moved =
            take_from(&mut tree, from).ok_or_else(|| EditError::NoSuchElement(from.to_vec()))?;
        let target = element_at_mut(&mut tree, &adjusted)
            .ok_or_else(|| EditError::NoSuchElement(parent.to_vec()))?;
        target.children.insert(index, moved);
        let snapshot = self.root.clone();
        self.root = Some(tree);
        self.record(snapshot);
        let mut path = adjusted;
        path.push(index);
        Ok(path)
    }

    /// Deep-copy the element at `path` next to it and return the copy's path.
    ///
    /// The copy keeps the id of the original; [`LayoutDocument::validate`]
    /// then reports the duplicate. The root cannot be duplicated
    /// ([`EditError::NoParent`]).
    pub fn duplicate(&mut self, path: &[usize]) -> Result<Path, EditError> {
        let (last, parent_path) = path.split_last().ok_or(EditError::NoParent)?;
        {
            let root = self.root.as_ref().ok_or(EditError::NoRoot)?;
            let source = element_at(root, path)
                .ok_or_else(|| EditError::NoSuchElement(path.to_vec()))?;
            let depth = parent_path.len() + source.height();
            if depth > MAX_DEPTH {
                return Err(EditError::TooDeep {
                    depth,
                    max: MAX_DEPTH,
                });
            }
        }
        let index = last + 1;
        let copy = self
            .element(path)
            .cloned()
            .ok_or_else(|| EditError::NoSuchElement(path.to_vec()))?;
        let snapshot = self.root.clone();
        let placed = self
            .root
            .as_mut()
            .and_then(|root| element_at_mut(root, parent_path))
            .map(|parent| {
                parent.children.insert(index, copy);
            });
        if placed.is_none() {
            return Err(EditError::NoSuchElement(parent_path.to_vec()));
        }
        self.record(snapshot);
        let mut new_path = parent_path.to_vec();
        new_path.push(index);
        Ok(new_path)
    }

    /// Set an attribute on the element at `path`, adding it when new.
    pub fn set_attribute(
        &mut self,
        path: &[usize],
        name: &str,
        value: &str,
    ) -> Result<(), EditError> {
        if !valid_name(name) {
            return Err(EditError::InvalidAttributeName(name.to_string()));
        }
        if self.element(path).is_none() {
            return Err(if self.root.is_some() {
                EditError::NoSuchElement(path.to_vec())
            } else {
                EditError::NoRoot
            });
        }
        let snapshot = self.root.clone();
        let changed = self
            .root
            .as_mut()
            .and_then(|root| element_at_mut(root, path))
            .map(|element| element.set_attribute(name, value));
        if changed.is_none() {
            return Err(EditError::NoSuchElement(path.to_vec()));
        }
        self.record(snapshot);
        Ok(())
    }

    /// Remove an attribute from the element at `path`, returning it.
    pub fn remove_attribute(
        &mut self,
        path: &[usize],
        name: &str,
    ) -> Result<Option<Attribute>, EditError> {
        if self.element(path).is_none() {
            return Err(if self.root.is_some() {
                EditError::NoSuchElement(path.to_vec())
            } else {
                EditError::NoRoot
            });
        }
        let snapshot = self.root.clone();
        let removed = self
            .root
            .as_mut()
            .and_then(|root| element_at_mut(root, path))
            .map(|element| element.remove_attribute(name));
        match removed {
            Some(removed) => {
                self.record(snapshot);
                Ok(removed)
            }
            None => Err(EditError::NoSuchElement(path.to_vec())),
        }
    }

    /// Structural checks: duplicate ids, invalid names, `<include>` without a
    /// `layout` attribute and over-deep nesting.
    pub fn validate(&self) -> Vec<Issue> {
        fn visit(
            element: &Element,
            path: &mut Path,
            ids: &mut BTreeMap<String, Path>,
            issues: &mut Vec<Issue>,
        ) {
            if !valid_name(element.tag()) {
                issues.push(Issue {
                    kind: IssueKind::InvalidTag,
                    path: path.clone(),
                    detail: format!("`{}` is not a valid element name", element.tag()),
                });
            }
            if path.len() > MAX_DEPTH {
                issues.push(Issue {
                    kind: IssueKind::TooDeep,
                    path: path.clone(),
                    detail: format!(
                        "element is nested at depth {} (max {})",
                        path.len(),
                        MAX_DEPTH
                    ),
                });
            }
            for attribute in element.attributes() {
                if !valid_name(attribute.name()) {
                    issues.push(Issue {
                        kind: IssueKind::InvalidAttributeName,
                        path: path.clone(),
                        detail: format!(
                            "`{}` is not a valid attribute name",
                            attribute.name()
                        ),
                    });
                }
            }
            if element.tag() == "include" && element.attribute("layout").is_none() {
                issues.push(Issue {
                    kind: IssueKind::IncludeWithoutLayout,
                    path: path.clone(),
                    detail: "<include> needs a layout attribute".to_string(),
                });
            }
            if let Some(id) = element.id_name() {
                if let Some(first) = ids.get(id) {
                    issues.push(Issue {
                        kind: IssueKind::DuplicateId,
                        path: path.clone(),
                        detail: format!(
                            "android:id `{}` is already used at {}",
                            id,
                            format_path(first)
                        ),
                    });
                } else {
                    ids.insert(id.to_string(), path.clone());
                }
            }
            for (index, child) in element.children().iter().enumerate() {
                path.push(index);
                visit(child, path, ids, issues);
                path.pop();
            }
        }
        let mut issues = Vec::new();
        if let Some(root) = &self.root {
            let mut ids = BTreeMap::new();
            visit(root, &mut Vec::new(), &mut ids, &mut issues);
        }
        issues
    }

    /// Serialize the document as an XML declaration followed by the
    /// indented element tree. An empty document serializes to `""`.
    pub fn to_xml(&self) -> String {
        let Some(root) = &self.root else {
            return String::new();
        };
        let mut out = String::from("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n");
        root.write_xml(&mut out, 0);
        out.push('\n');
        out
    }
}

// ---------------------------------------------------------------------------
// Path helpers
// ---------------------------------------------------------------------------

fn element_at<'a>(root: &'a Element, path: &[usize]) -> Option<&'a Element> {
    let mut node = root;
    for &index in path {
        node = node.children.get(index)?;
    }
    Some(node)
}

fn element_at_mut<'a>(root: &'a mut Element, path: &[usize]) -> Option<&'a mut Element> {
    let mut node = root;
    for &index in path {
        node = node.children.get_mut(index)?;
    }
    Some(node)
}

/// Remove the element at `path` (which must be non-empty) from `tree`.
fn take_from(tree: &mut Element, path: &[usize]) -> Option<Element> {
    let (last, parent_path) = path.split_last()?;
    let parent = element_at_mut(tree, parent_path)?;
    if *last < parent.children.len() {
        Some(parent.children.remove(*last))
    } else {
        None
    }
}

/// Rewrite `path` after the element at `removed` has been taken out.
///
/// Walking both paths from the root, the first differing component of `path`
/// is decremented when it is larger than the removed one; everything after it
/// is already correct.
fn adjust_after_removal(path: &[usize], removed: &[usize]) -> Path {
    let mut adjusted = path.to_vec();
    for position in 0..adjusted.len().min(removed.len()) {
        if adjusted[position] == removed[position] {
            continue;
        }
        if adjusted[position] > removed[position] {
            adjusted[position] -= 1;
        }
        break;
    }
    adjusted
}

// ---------------------------------------------------------------------------
// Tolerant XML parser
// ---------------------------------------------------------------------------

fn note(notes: &mut Vec<ParseNote>, kind: ParseNoteKind, position: usize) {
    if notes.len() < MAX_NOTES {
        notes.push(ParseNote { kind, position });
    }
}

fn is_name_start(c: char) -> bool {
    c.is_alphabetic() || c == '_' || c == ':'
}

fn is_name_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | ':')
}

/// Whether the chars at `at` start with `needle`.
fn starts_with(chars: &[char], at: usize, needle: &str) -> bool {
    let mut position = at;
    for c in needle.chars() {
        if chars.get(position) != Some(&c) {
            return false;
        }
        position += 1;
    }
    true
}

/// Position just past the first `needle` at or after `from`, or the end.
fn skip_until(chars: &[char], from: usize, needle: &str) -> usize {
    let needle: Vec<char> = needle.chars().collect();
    let mut position = from;
    while position + needle.len() <= chars.len() {
        if chars[position..position + needle.len()] == needle[..] {
            return position + needle.len();
        }
        position += 1;
    }
    chars.len()
}

/// Position just past the first `target` at or after `from`, or the end.
fn skip_past(chars: &[char], from: usize, target: char) -> usize {
    let mut position = from;
    while position < chars.len() {
        if chars[position] == target {
            return position + 1;
        }
        position += 1;
    }
    chars.len()
}

/// Decode XML entities in `raw`; undecodable ones are kept literally and
/// reported. `offset` is the character offset of `raw` in the document.
fn decode_entities(raw: &str, notes: &mut Vec<ParseNote>, offset: usize) -> String {
    let chars: Vec<char> = raw.chars().collect();
    let mut out = String::new();
    let mut position = 0;
    while position < chars.len() {
        if chars[position] != '&' {
            out.push(chars[position]);
            position += 1;
            continue;
        }
        let mut end = position + 1;
        while end < chars.len() && chars[end] != ';' && end - position <= 12 {
            end += 1;
        }
        if end >= chars.len() || chars[end] != ';' {
            note(notes, ParseNoteKind::MalformedEntity, offset + position);
            out.push('&');
            position += 1;
            continue;
        }
        let entity: String = chars[position + 1..end].iter().collect();
        let decoded = match entity.as_str() {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ => entity.strip_prefix('#').and_then(|rest| {
                let code = if let Some(hex) = rest
                    .strip_prefix('x')
                    .or_else(|| rest.strip_prefix('X'))
                {
                    u32::from_str_radix(hex, 16).ok()
                } else {
                    rest.parse::<u32>().ok()
                };
                code.and_then(char::from_u32)
            }),
        };
        match decoded {
            Some(c) => {
                out.push(c);
                position = end + 1;
            }
            None => {
                note(notes, ParseNoteKind::MalformedEntity, offset + position);
                out.push('&');
                position += 1;
            }
        }
    }
    out
}

/// Attach a finished element to the open parent, or make it the root.
fn attach(
    element: Element,
    stack: &mut [Element],
    root: &mut Option<Element>,
    position: usize,
    notes: &mut Vec<ParseNote>,
) {
    if let Some(parent) = stack.last_mut() {
        parent.children.push(element);
    } else if root.is_none() {
        *root = Some(element);
    } else {
        note(notes, ParseNoteKind::ExtraRootElement, position);
    }
}

/// Parse a document into its first top-level element.
fn parse_document(text: &str, notes: &mut Vec<ParseNote>) -> Option<Element> {
    let chars: Vec<char> = text.chars().collect();
    let mut position = 0;
    let mut stack: Vec<Element> = Vec::new();
    let mut root: Option<Element> = None;

    while position < chars.len() {
        if chars[position] != '<' {
            position += 1;
            continue;
        }
        if starts_with(&chars, position, "<!--") {
            position = skip_until(&chars, position + 4, "-->");
            continue;
        }
        if starts_with(&chars, position, "<![CDATA[") {
            position = skip_until(&chars, position + 9, "]]>");
            continue;
        }
        if starts_with(&chars, position, "<?") {
            position = skip_until(&chars, position + 2, "?>");
            continue;
        }
        if starts_with(&chars, position, "<!") {
            position = skip_past(&chars, position + 2, '>');
            continue;
        }
        if starts_with(&chars, position, "</") {
            let mut end = position + 2;
            let name_start = end;
            while end < chars.len() && is_name_char(chars[end]) {
                end += 1;
            }
            let name: String = chars[name_start..end].iter().collect();
            end = skip_past(&chars, end, '>');
            if !name.is_empty() {
                if let Some(open) = stack.iter().rposition(|element| element.tag == name) {
                    while stack.len() > open + 1 {
                        let child = stack.pop().unwrap_or_else(Element::default);
                        if let Some(parent) = stack.last_mut() {
                            parent.children.push(child);
                        }
                    }
                    if let Some(done) = stack.pop() {
                        attach(done, &mut stack, &mut root, position, notes);
                    }
                } else {
                    note(notes, ParseNoteKind::UnexpectedEndTag, position);
                }
            }
            position = end;
            continue;
        }
        match chars.get(position + 1).copied() {
            Some(c) if is_name_start(c) => {}
            _ => {
                position += 1;
                continue;
            }
        }

        // Start tag.
        let element_start = position;
        position += 1;
        let name_start = position;
        while position < chars.len() && is_name_char(chars[position]) {
            position += 1;
        }
        let tag: String = chars[name_start..position].iter().collect();
        let mut attributes: Vec<Attribute> = Vec::new();
        let mut self_closing = false;
        loop {
            while position < chars.len() && chars[position].is_whitespace() {
                position += 1;
            }
            if position >= chars.len() {
                note(notes, ParseNoteKind::UnterminatedTag, element_start);
                break;
            }
            if chars[position] == '>' {
                position += 1;
                break;
            }
            if chars[position] == '/' {
                if chars.get(position + 1) == Some(&'>') {
                    position += 2;
                    self_closing = true;
                    break;
                }
                position += 1;
                continue;
            }
            let attribute_start = position;
            while position < chars.len()
                && !chars[position].is_whitespace()
                && !matches!(chars[position], '=' | '>' | '/')
            {
                position += 1;
            }
            if position == attribute_start {
                // Guarantee progress on input like `<a =b>`.
                position += 1;
                continue;
            }
            let name: String = chars[attribute_start..position].iter().collect();
            while position < chars.len() && chars[position].is_whitespace() {
                position += 1;
            }
            let mut value = String::new();
            if position < chars.len() && chars[position] == '=' {
                position += 1;
                while position < chars.len() && chars[position].is_whitespace() {
                    position += 1;
                }
                if position < chars.len() && (chars[position] == '"' || chars[position] == '\'') {
                    let quote = chars[position];
                    position += 1;
                    let value_start = position;
                    while position < chars.len() && chars[position] != quote {
                        position += 1;
                    }
                    let raw: String = chars[value_start..position].iter().collect();
                    value = decode_entities(&raw, notes, value_start);
                    if position < chars.len() {
                        position += 1;
                    } else {
                        note(notes, ParseNoteKind::UnterminatedTag, element_start);
                    }
                } else {
                    let value_start = position;
                    while position < chars.len()
                        && !chars[position].is_whitespace()
                        && chars[position] != '>'
                        && !(chars[position] == '/' && chars.get(position + 1) == Some(&'>'))
                    {
                        position += 1;
                    }
                    let raw: String = chars[value_start..position].iter().collect();
                    value = decode_entities(&raw, notes, value_start);
                }
            }
            if attributes.iter().any(|attribute| attribute.name == name) {
                note(notes, ParseNoteKind::DuplicateAttribute, attribute_start);
            } else {
                attributes.push(Attribute { name, value });
            }
        }
        let element = Element {
            tag,
            attributes,
            children: Vec::new(),
        };
        if stack.len() > MAX_DEPTH {
            // Flatten: attach one level up so the tree never grows past the
            // cap, however many tags the input nests.
            note(notes, ParseNoteKind::DepthLimit, element_start);
            let parent_index = stack.len() - 2;
            stack[parent_index].children.push(element);
        } else if self_closing {
            attach(element, &mut stack, &mut root, element_start, notes);
        } else {
            stack.push(element);
        }
    }

    while let Some(element) = stack.pop() {
        note(notes, ParseNoteKind::UnclosedElement, chars.len());
        if let Some(parent) = stack.last_mut() {
            parent.children.push(element);
        } else if root.is_none() {
            root = Some(element);
        }
    }
    root
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<!-- A realistic screen: title, an include and one content frame. -->
<LinearLayout xmlns:android="http://schemas.android.com/apk/res/android"
    xmlns:app="http://schemas.android.com/apk/res-auto"
    android:id="@+id/root"
    android:layout_width="match_parent"
    android:layout_height="match_parent"
    android:orientation="vertical">

    <TextView
        android:id="@+id/title"
        android:layout_width="wrap_content"
        android:layout_height="wrap_content"
        android:text="Hello &amp; welcome" />

    <include layout="@layout/footer" />

    <FrameLayout
        android:id="@+id/content"
        android:layout_width="match_parent"
        android:layout_height="0dp"
        android:layout_weight="1">
        <Button android:id="@+id/action" android:text="Go" />
    </FrameLayout>
</LinearLayout>
"#;

    #[test]
    fn parses_a_realistic_layout() {
        let document = LayoutDocument::parse(SAMPLE);
        let root = document.root().expect("root");
        assert_eq!(root.tag(), "LinearLayout");
        assert_eq!(root.attribute("android:id"), Some("@+id/root"));
        assert_eq!(root.attribute("android:orientation"), Some("vertical"));
        assert_eq!(
            root.attribute("xmlns:android"),
            Some("http://schemas.android.com/apk/res/android")
        );
        assert_eq!(root.children().len(), 3);
        assert_eq!(root.children()[0].tag(), "TextView");
        assert_eq!(root.children()[0].attribute("android:text"), Some("Hello & welcome"));
        assert_eq!(root.children()[1].tag(), "include");
        assert_eq!(root.children()[2].tag(), "FrameLayout");
        assert_eq!(root.children()[2].children()[0].tag(), "Button");
        assert_eq!(document.len(), 5);
    }

    #[test]
    fn decodes_named_and_numeric_entities() {
        let document = LayoutDocument::parse(
            r#"<TextView android:text="A &amp; B &lt; &#169; &#x1F600; &quot;q&quot;" />"#,
        );
        assert_eq!(
            document.root().unwrap().attribute("android:text"),
            Some("A & B < © 😀 \"q\"")
        );
    }

    #[test]
    fn malformed_entities_stay_literal_and_are_reported() {
        let (document, notes) =
            LayoutDocument::parse_with_notes(r#"<a b="&bogus; &amp; &#xZZ;"/>"#);
        assert_eq!(document.root().unwrap().attribute("b"), Some("&bogus; & &#xZZ;"));
        let malformed = notes
            .iter()
            .filter(|note| note.kind == ParseNoteKind::MalformedEntity)
            .count();
        assert_eq!(malformed, 2);
    }

    #[test]
    fn accepts_every_attribute_quoting_style() {
        let document = LayoutDocument::parse(r#"<a href=foo bar = 'baz' quux />"#);
        let root = document.root().unwrap();
        assert_eq!(root.attribute("href"), Some("foo"));
        assert_eq!(root.attribute("bar"), Some("baz"));
        assert_eq!(root.attribute("quux"), Some(""));
    }

    #[test]
    fn duplicate_attributes_keep_the_first() {
        let (document, notes) = LayoutDocument::parse_with_notes(r#"<a b="1" b="2"/>"#);
        assert_eq!(document.root().unwrap().attribute("b"), Some("1"));
        assert!(notes.iter().any(|note| note.kind == ParseNoteKind::DuplicateAttribute));
    }

    #[test]
    fn skips_declaration_comments_cdata_and_doctype() {
        let text = r#"<?xml version="1.0"?>
<!DOCTYPE layout SYSTEM "layout.dtd">
<!-- <skip/> -->
<a><![CDATA[<b/>]]><?pi data?><c/></a>"#;
        let document = LayoutDocument::parse(text);
        let root = document.root().unwrap();
        assert_eq!(root.tag(), "a");
        assert_eq!(root.children().len(), 1);
        assert_eq!(root.children()[0].tag(), "c");
    }

    #[test]
    fn unclosed_tags_are_closed_at_the_end() {
        let (document, notes) = LayoutDocument::parse_with_notes("<LinearLayout><TextView>");
        let root = document.root().unwrap();
        assert_eq!(root.tag(), "LinearLayout");
        assert_eq!(root.children()[0].tag(), "TextView");
        assert!(notes.iter().any(|note| note.kind == ParseNoteKind::UnclosedElement));
    }

    #[test]
    fn a_closing_tag_closes_open_descendants() {
        let document = LayoutDocument::parse("<LinearLayout><TextView><Button></LinearLayout>");
        let root = document.root().unwrap();
        assert_eq!(root.tag(), "LinearLayout");
        assert_eq!(root.children().len(), 1);
        assert_eq!(root.children()[0].tag(), "TextView");
        assert_eq!(root.children()[0].children()[0].tag(), "Button");
    }

    #[test]
    fn stray_closing_tags_are_ignored() {
        let (document, notes) = LayoutDocument::parse_with_notes("</b><a/>");
        assert_eq!(document.root().unwrap().tag(), "a");
        assert!(notes.iter().any(|note| note.kind == ParseNoteKind::UnexpectedEndTag));
    }

    #[test]
    fn only_the_first_root_is_kept() {
        let (document, notes) = LayoutDocument::parse_with_notes("<a/><b/>");
        assert_eq!(document.root().unwrap().tag(), "a");
        assert!(notes.iter().any(|note| note.kind == ParseNoteKind::ExtraRootElement));
    }

    #[test]
    fn nesting_is_capped_at_the_maximum_depth() {
        let deep = "<a>".repeat(1000);
        let (document, notes) = LayoutDocument::parse_with_notes(&deep);
        let deepest = document
            .walk()
            .iter()
            .map(|(path, _)| path.len())
            .max()
            .unwrap_or(0);
        assert!(deepest <= MAX_DEPTH, "deepest path was {}", deepest);
        assert!(notes.iter().any(|note| note.kind == ParseNoteKind::DepthLimit));
    }

    #[test]
    fn malformed_input_never_panics() {
        let corpus = [
            "",
            "<",
            ">",
            "<<<<",
            "<a",
            "<a b",
            "<a b=",
            "<a b='",
            "<a b=\"x",
            "<!--",
            "<![CDATA[",
            "<?xml",
            "<!DOCTYPE",
            "</a>",
            "<a></b>",
            "<a><b></a></b>",
            "<a b=c d='e' f=\"g\">",
            "\u{0}<a>\u{0}",
            "<é ñ='ü'>",
            "&amp;",
            "<a attr='&#xZZ;'/>",
            "<a attr='&#99999999;'/>",
            "<a / b>",
            "<a =b>",
            "é<ñ attr=\"é\">ø</ñ>",
        ];
        for text in corpus {
            let (document, _) = LayoutDocument::parse_with_notes(text);
            let _ = document.to_xml();
            let _ = document.validate();
            let _ = document.walk();
        }
        // A pathological run of angle brackets is linear and safe too.
        let noisy = "<".repeat(10_000);
        let (document, _) = LayoutDocument::parse_with_notes(&noisy);
        assert!(document.is_empty());
    }

    #[test]
    fn serialization_round_trips_through_the_parser() {
        let document = LayoutDocument::parse(SAMPLE);
        let xml = document.to_xml();
        assert!(xml.starts_with("<?xml version=\"1.0\" encoding=\"utf-8\"?>"));
        assert!(xml.contains("<TextView"));
        let reparsed = LayoutDocument::parse(&xml);
        assert_eq!(document.root(), reparsed.root());
        assert_eq!(document.len(), reparsed.len());
    }

    #[test]
    fn attribute_values_are_escaped_and_decoded_again() {
        let mut element = Element::new("TextView");
        element.set_attribute("android:text", "a<b & \"c\" > d");
        let xml = element.to_xml();
        assert!(xml.contains("a&lt;b &amp; &quot;c&quot; &gt; d"));
        let document = LayoutDocument::parse(&xml);
        assert_eq!(
            document.root().unwrap().attribute("android:text"),
            Some("a<b & \"c\" > d")
        );
    }

    #[test]
    fn inserting_into_an_empty_document_creates_the_root() {
        let mut document = LayoutDocument::new();
        let path = document.insert(&[], 0, Element::new("LinearLayout")).unwrap();
        assert!(path.is_empty());
        assert_eq!(document.root().unwrap().tag(), "LinearLayout");
        let path = document.insert(&[], 0, Element::new("TextView")).unwrap();
        assert_eq!(path, vec![0]);
        assert_eq!(document.root().unwrap().children().len(), 1);
        // A non-empty parent needs a root.
        assert_eq!(
            LayoutDocument::new().insert(&[0], 0, Element::new("X")),
            Err(EditError::NoRoot)
        );
    }

    #[test]
    fn insert_checks_parent_and_index() {
        let mut document = LayoutDocument::from_root(Element::new("LinearLayout"));
        assert_eq!(
            document.insert(&[0], 0, Element::new("X")),
            Err(EditError::NoSuchElement(vec![0]))
        );
        assert_eq!(
            document.insert(&[], 1, Element::new("X")),
            Err(EditError::IndexOutOfBounds { index: 1, len: 0 })
        );
        // Appending at len is allowed.
        document.insert(&[], 0, Element::new("A")).unwrap();
        document.insert(&[], 1, Element::new("B")).unwrap();
        assert_eq!(document.root().unwrap().children().len(), 2);
    }

    #[test]
    fn insert_rejects_invalid_tags_and_excessive_depth() {
        let mut document = LayoutDocument::from_root(Element::new("Root"));
        assert_eq!(
            document.insert(&[], 0, Element::new("bad tag")),
            Err(EditError::InvalidTag("bad tag".to_string()))
        );
        let mut deep = Element::new("Leaf");
        for _ in 0..MAX_DEPTH {
            let mut wrapper = Element::new("Wrapper");
            wrapper.push_child(deep);
            deep = wrapper;
        }
        assert!(matches!(
            document.insert(&[], 0, deep),
            Err(EditError::TooDeep { .. })
        ));
    }

    #[test]
    fn moving_within_a_parent_uses_the_final_index() {
        let mut document =
            LayoutDocument::from_root(LayoutDocument::parse("<L><a/><b/><c/></L>").root().unwrap().clone());
        let path = document.move_element(&[1], &[], 2).unwrap();
        assert_eq!(path, vec![2]);
        let tags: Vec<&str> = document
            .root()
            .unwrap()
            .children()
            .iter()
            .map(Element::tag)
            .collect();
        assert_eq!(tags, ["a", "c", "b"]);
    }

    #[test]
    fn moving_across_parents_adjusts_the_target_path() {
        let mut document = LayoutDocument::parse(SAMPLE);
        // Move the TextView (first child) into the FrameLayout (third child).
        let path = document.move_element(&[0], &[2], 0).unwrap();
        // After removing child 0 the FrameLayout is child 1.
        assert_eq!(path, vec![1, 0]);
        assert_eq!(document.element(&[1, 0]).unwrap().tag(), "TextView");
        assert_eq!(document.root().unwrap().children().len(), 2);
    }

    #[test]
    fn moving_into_itself_or_a_descendant_is_rejected() {
        let mut document = LayoutDocument::parse(SAMPLE);
        assert_eq!(document.move_element(&[2], &[2, 0], 0), Err(EditError::WouldCycle));
        assert_eq!(document.move_element(&[], &[], 0), Err(EditError::WouldCycle));
    }

    #[test]
    fn remove_returns_the_element_and_shifts_siblings() {
        let mut document = LayoutDocument::parse("<L><a/><b/><c/></L>");
        let removed = document.remove(&[1]).unwrap();
        assert_eq!(removed.tag(), "b");
        assert_eq!(document.root().unwrap().children().len(), 2);
        assert_eq!(document.element(&[1]).unwrap().tag(), "c");
        assert_eq!(
            document.remove(&[5]),
            Err(EditError::NoSuchElement(vec![5]))
        );
        // Removing the root empties the document.
        let root = document.remove(&[]).unwrap();
        assert_eq!(root.tag(), "L");
        assert!(document.is_empty());
        assert_eq!(document.to_xml(), "");
    }

    #[test]
    fn duplicate_copies_the_subtree_next_to_it() {
        let mut document = LayoutDocument::parse(SAMPLE);
        let path = document.duplicate(&[0]).unwrap();
        assert_eq!(path, vec![1]);
        assert_eq!(document.root().unwrap().children().len(), 4);
        assert_eq!(document.element(&[1]).unwrap().tag(), "TextView");
        // The copy keeps the id, so validation reports it.
        assert!(document
            .validate()
            .iter()
            .any(|issue| issue.kind == IssueKind::DuplicateId));
        assert_eq!(document.duplicate(&[]), Err(EditError::NoParent));
    }

    #[test]
    fn attributes_are_edited_through_the_document() {
        let mut document = LayoutDocument::parse(SAMPLE);
        document
            .set_attribute(&[0], "android:layout_width", "120dp")
            .unwrap();
        assert_eq!(
            document.element(&[0]).unwrap().attribute("android:layout_width"),
            Some("120dp")
        );
        document.set_attribute(&[0], "tools:text", "Preview").unwrap();
        assert_eq!(
            document.element(&[0]).unwrap().attribute("tools:text"),
            Some("Preview")
        );
        let removed = document.remove_attribute(&[0], "tools:text").unwrap();
        assert_eq!(removed.map(|attribute| attribute.name().to_string()), Some("tools:text".to_string()));
        assert_eq!(
            document.set_attribute(&[9], "android:text", "x"),
            Err(EditError::NoSuchElement(vec![9]))
        );
        assert_eq!(
            document.set_attribute(&[0], "bad name", "x"),
            Err(EditError::InvalidAttributeName("bad name".to_string()))
        );
    }

    #[test]
    fn undo_and_redo_walk_the_history() {
        let mut document = LayoutDocument::new();
        assert!(!document.undo());
        assert!(!document.redo());
        document.insert(&[], 0, Element::new("Root")).unwrap();
        document.insert(&[], 0, Element::new("A")).unwrap();
        document.insert(&[], 0, Element::new("B")).unwrap();
        assert_eq!(document.root().unwrap().children().len(), 2);
        assert!(document.undo());
        assert_eq!(document.root().unwrap().children().len(), 1);
        assert!(document.undo());
        assert_eq!(document.root().unwrap().children().len(), 0);
        assert!(document.redo());
        assert_eq!(document.root().unwrap().children().len(), 1);
        // A new edit drops the redo branch.
        document.insert(&[], 0, Element::new("C")).unwrap();
        assert!(!document.can_redo());
        assert!(document.can_undo());
    }

    #[test]
    fn the_undo_limit_bounds_the_history() {
        let mut document = LayoutDocument::new();
        document.set_undo_limit(2);
        document.insert(&[], 0, Element::new("Root")).unwrap();
        document.insert(&[], 0, Element::new("A")).unwrap();
        document.insert(&[], 0, Element::new("B")).unwrap();
        assert!(document.undo());
        assert!(document.undo());
        assert!(!document.undo());
        assert_eq!(document.undo_limit(), 2);
        document.set_undo_limit(0);
        assert!(!document.can_undo());
        assert!(!document.can_redo());
    }

    #[test]
    fn validation_reports_structural_problems() {
        let xml = r#"<LinearLayout>
            <TextView android:id="@+id/title" />
            <Button android:id="@id/title" />
            <include />
        </LinearLayout>"#;
        let document = LayoutDocument::parse(xml);
        let issues = document.validate();
        assert!(issues.iter().any(|issue| issue.kind == IssueKind::DuplicateId));
        assert!(issues
            .iter()
            .any(|issue| issue.kind == IssueKind::IncludeWithoutLayout));
        // A clean document has no issues.
        assert!(LayoutDocument::parse(SAMPLE).validate().is_empty());
        // Names are validated even when the tree was built by hand.
        let mut messy = Element::new("bad tag");
        messy.set_attribute("bad name", "x");
        let issues = LayoutDocument::from_root(messy).validate();
        assert!(issues.iter().any(|issue| issue.kind == IssueKind::InvalidTag));
        assert!(issues
            .iter()
            .any(|issue| issue.kind == IssueKind::InvalidAttributeName));
    }

    #[test]
    fn find_by_id_normalizes_prefixes() {
        let document = LayoutDocument::parse(SAMPLE);
        assert_eq!(document.find_by_id("@+id/action"), Some(vec![2, 0]));
        assert_eq!(document.find_by_id("@id/action"), Some(vec![2, 0]));
        assert_eq!(document.find_by_id("action"), Some(vec![2, 0]));
        assert_eq!(document.find_by_id("missing"), None);
    }

    #[test]
    fn walk_visits_every_element_in_pre_order() {
        let document = LayoutDocument::parse(SAMPLE);
        let walked = document.walk();
        assert_eq!(walked.len(), 5);
        assert_eq!(walked[0].0, Vec::<usize>::new());
        assert_eq!(walked[0].1.tag(), "LinearLayout");
        assert_eq!(walked[4].0, vec![2, 0]);
        assert_eq!(walked[4].1.tag(), "Button");
        assert_eq!(document.len(), walked.len());
    }

    #[test]
    fn element_helpers_count_and_find() {
        let tree = Element::new("LinearLayout");
        let document = LayoutDocument::from_root(tree);
        let root = document.root().unwrap();
        assert_eq!(root.height(), 1);
        assert_eq!(root.descendant_count(), 0);
        assert_eq!(root.element_count(), 1);

        let mut tree = Element::new("A");
        let mut b = Element::new("B");
        b.push_child(Element::new("C"));
        tree.push_child(b);
        assert_eq!(tree.height(), 3);
        assert_eq!(tree.descendant_count(), 2);
        assert_eq!(tree.child(0).unwrap().tag(), "B");
        assert!(tree.child(1).is_none());
    }

    #[test]
    fn element_child_operations_are_checked() {
        let mut parent = Element::new("L");
        assert_eq!(
            parent.insert_child(1, Element::new("X")),
            Err(EditError::IndexOutOfBounds { index: 1, len: 0 })
        );
        parent.insert_child(0, Element::new("A")).unwrap();
        parent.insert_child(1, Element::new("B")).unwrap();
        assert_eq!(parent.remove_child(0).unwrap().tag(), "A");
        assert!(parent.remove_child(9).is_none());
        assert_eq!(parent.children()[0].tag(), "B");
    }

    #[test]
    fn an_empty_document_is_quiet() {
        let document = LayoutDocument::new();
        assert!(document.is_empty());
        assert_eq!(document.len(), 0);
        assert_eq!(document.to_xml(), "");
        assert_eq!(document.walk().len(), 0);
        assert!(document.validate().is_empty());
        assert_eq!(document.find_by_id("anything"), None);
        assert_eq!(document.element(&[]), None);
    }
}
