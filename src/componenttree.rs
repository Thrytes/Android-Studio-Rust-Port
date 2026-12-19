//! Component tree model for the layout editor (catalog RS-125).
//!
//! The design canvas, the component tree and the XML editor are three views of
//! one layout document. Whichever view the user drives - clicking a box on the
//! canvas, picking a row in the tree, or moving the caret inside a tag - the
//! other two must focus the same element. This module is the headless half of
//! that feature: it parses a layout into a hierarchy and answers the mapping
//! questions both directions need. There is no egui, no measurement and no file
//! access here.
//!
//! # XML subset
//!
//! The reader is deliberately tolerant, because a layout is parsed while it is
//! being edited. Comments, the XML declaration, processing instructions,
//! DOCTYPE, CDATA, single or double quotes, unquoted values, valueless
//! attributes, self-closing tags, unclosed tags, stray closing tags and
//! duplicate attributes are all accepted. The five predefined entities and
//! numeric character references are decoded in attribute values. Text content
//! is not represented - an Android layout is a tree of elements, not mixed
//! content.
//!
//! # Offsets
//!
//! Every offset is a **character** offset (the unit the code editor's caret
//! uses), never a byte offset, so multi-byte text is handled by construction.
//! Element ranges are half-open `[start, end)`: `start` is the `<` of the start
//! tag and `end` is just past the `>` of the closing tag (or of the start tag
//! when self-closing). [`ComponentTree::source`] converts a range back to a
//! `&str` safely.
//!
//! [`TreeNode::line`] and [`TreeNode::column`] are 1-based; the column counts
//! characters from the start of the line.
//!
//! # The tree
//!
//! [`ComponentTree`] is an arena of [`TreeNode`]s. Nodes are appended in
//! document order, so a node's index is also its pre-order position and a
//! parent always has a smaller index than its children. Each node stores its
//! parent index and its children indices; a document with several top-level
//! elements (or a malformed fragment) simply has several roots.
//!
//! # Bidirectional mappings
//!
//! * XML to tree: [`ComponentTree::node_at_offset`] finds the innermost element
//!   containing a caret offset and [`ComponentTree::attribute_at_offset`] finds
//!   the attribute whose value contains it.
//! * Tree to XML: [`ComponentTree::source`] returns an element's text and
//!   [`ComponentTree::path`] / [`ComponentTree::breadcrumb`] locate it.
//! * Canvas to tree: [`ComponentTree::node_at_point`] hit-tests measured
//!   rectangles, preferring the deepest and then the last drawn element.
//! * Tree to canvas: the same node indices are used by the caller's
//!   `(index, Rect)` list, so no parallel identity is needed.
//!
//! # Guarantees
//!
//! Everything here is `std`-only. Nesting is capped at [`MAX_DEPTH`], node
//! count at [`MAX_NODES`] and issue lists at [`MAX_ISSUES`], and every
//! traversal is iterative, so no document - however deep or malformed - can
//! panic, overflow the stack or grow the tree without bound.

use std::collections::BTreeMap;
use std::fmt;

/// Maximum element nesting represented in the tree.
///
/// Elements deeper than this are skipped (their closing tags are still
/// consumed) and one [`IssueKind::DepthLimit`] issue is reported.
pub const MAX_DEPTH: usize = 128;

/// Maximum number of nodes kept in one tree.
///
/// Elements beyond the limit are skipped and one [`IssueKind::NodeLimit`]
/// issue is reported.
pub const MAX_NODES: usize = 100_000;

/// Maximum number of parse issues kept.
///
/// Further problems are silently dropped: the tree is still valid, only the
/// diagnostics are truncated.
pub const MAX_ISSUES: usize = 100;

/// One attribute of a start tag.
///
/// `value` is entity-decoded. `value_start` and `value_end` are the character
/// offsets of the raw value in the source (inside the quotes for a quoted
/// value), so an editor can highlight or replace exactly the value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attribute {
    /// Attribute name as written, including any namespace prefix
    /// (`android:id`, `app:layout_constraintTop_toTopOf`).
    pub name: String,
    /// Entity-decoded attribute value.
    pub value: String,
    /// Character offset of the first value character.
    pub value_start: usize,
    /// Character offset just past the last value character.
    pub value_end: usize,
}

/// One element of the parsed layout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeNode {
    /// Element name as written (`LinearLayout`, `TextView`, `include`).
    pub tag: String,
    /// Attributes in source order; duplicates are preserved.
    pub attributes: Vec<Attribute>,
    /// Normalised view id (`@+id/title` becomes `title`), if the element has one.
    pub id: Option<String>,
    /// Character offset of the `<` that opens the element.
    pub start: usize,
    /// Character offset just past the `>` of the start tag.
    pub open_end: usize,
    /// Character offset just past the end of the whole element.
    pub end: usize,
    /// 1-based line of the start tag.
    pub line: usize,
    /// 1-based character column of the start tag.
    pub column: usize,
    /// Nesting depth; the roots are at depth 0.
    pub depth: usize,
    /// Index of the parent node, `None` for a root.
    pub parent: Option<usize>,
    /// Child indices in document order.
    pub children: Vec<usize>,
}

impl TreeNode {
    /// The last value of `name`, or `None`.
    ///
    /// Duplicate attributes are kept in [`TreeNode::attributes`]; lookup uses
    /// the last occurrence, matching how Android's own parser behaves.
    pub fn attribute(&self, name: &str) -> Option<&str> {
        self.attributes
            .iter()
            .rev()
            .find(|attribute| attribute.name == name)
            .map(|attribute| attribute.value.as_str())
    }

    /// The last attribute entry named `name`, including its source range.
    pub fn attribute_entry(&self, name: &str) -> Option<&Attribute> {
        self.attributes
            .iter()
            .rev()
            .find(|attribute| attribute.name == name)
    }

    /// True when the element has at least one attribute called `name`.
    pub fn has_attribute(&self, name: &str) -> bool {
        self.attribute_entry(name).is_some()
    }
}

/// An axis-aligned rectangle in canvas coordinates, half-open on both axes.
///
/// `right` and `bottom` are exclusive, matching Android's view bounds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    /// Build a rectangle from its edges.
    pub fn new(left: i32, top: i32, right: i32, bottom: i32) -> Rect {
        Rect {
            left,
            top,
            right,
            bottom,
        }
    }

    /// Width, never negative.
    pub fn width(&self) -> i32 {
        self.right.saturating_sub(self.left).max(0)
    }

    /// Height, never negative.
    pub fn height(&self) -> i32 {
        self.bottom.saturating_sub(self.top).max(0)
    }

    /// Area, never negative; `i64` so huge rectangles cannot overflow.
    pub fn area(&self) -> i64 {
        i64::from(self.width()) * i64::from(self.height())
    }

    /// True when `(x, y)` lies inside the half-open rectangle.
    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.left && x < self.right && y >= self.top && y < self.bottom
    }
}

/// One element as a flat list entry, shaped like the selection models the
/// editor uses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FlatElement {
    /// Element name.
    pub tag: String,
    /// Normalised view id.
    pub id: Option<String>,
    /// Character offset of the `<`.
    pub start: usize,
    /// Character offset just past the element.
    pub end: usize,
    /// Nesting depth.
    pub depth: usize,
    /// 1-based line of the start tag.
    pub line: usize,
}

/// What kind of problem a [`ParseIssue`] describes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IssueKind {
    /// An element was still open at end of input.
    UnclosedTag,
    /// A closing tag had no matching open element.
    StrayClosingTag,
    /// A closing tag matched an outer element while inner ones were open.
    MisnestedTag,
    /// The same attribute name appeared twice in one start tag.
    DuplicateAttribute,
    /// Nesting exceeded [`MAX_DEPTH`]; deeper elements were skipped.
    DepthLimit,
    /// The tree reached [`MAX_NODES`]; further elements were skipped.
    NodeLimit,
}

impl fmt::Display for IssueKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let label = match self {
            IssueKind::UnclosedTag => "unclosed tag",
            IssueKind::StrayClosingTag => "stray closing tag",
            IssueKind::MisnestedTag => "misnested tag",
            IssueKind::DuplicateAttribute => "duplicate attribute",
            IssueKind::DepthLimit => "depth limit",
            IssueKind::NodeLimit => "node limit",
        };
        formatter.write_str(label)
    }
}

/// One diagnostic produced while parsing.
///
/// Issues never abort the parse: the tree is always returned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseIssue {
    /// Category of the problem.
    pub kind: IssueKind,
    /// Character offset the problem refers to.
    pub offset: usize,
    /// 1-based line of `offset`.
    pub line: usize,
    /// Human-readable explanation.
    pub message: String,
}

/// A parsed layout hierarchy with the bidirectional mappings the layout
/// editor needs.
///
/// Build one with [`parse`] (or [`ComponentTree::parse`]); navigate it with the
/// methods below. All indices are positions in [`ComponentTree::nodes`].
#[derive(Debug, Clone, Default)]
pub struct ComponentTree {
    nodes: Vec<TreeNode>,
    roots: Vec<usize>,
    issues: Vec<ParseIssue>,
}

impl ComponentTree {
    /// Parse layout XML; see the module documentation for the accepted subset.
    pub fn parse(xml: &str) -> ComponentTree {
        parse_document(xml)
    }

    /// An empty tree.
    pub fn new() -> ComponentTree {
        ComponentTree::default()
    }

    /// Number of elements in the tree.
    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    /// True when no element was parsed.
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// Every node, in document order.
    pub fn nodes(&self) -> &[TreeNode] {
        &self.nodes
    }

    /// One node by arena index.
    pub fn node(&self, index: usize) -> Option<&TreeNode> {
        self.nodes.get(index)
    }

    /// Indices of the top-level elements.
    pub fn roots(&self) -> &[usize] {
        &self.roots
    }

    /// The first top-level element, if any.
    pub fn root(&self) -> Option<usize> {
        self.roots.first().copied()
    }

    /// Parse issues, capped at [`MAX_ISSUES`].
    pub fn issues(&self) -> &[ParseIssue] {
        &self.issues
    }

    /// Parent of a node.
    pub fn parent(&self, index: usize) -> Option<usize> {
        self.nodes.get(index).and_then(|node| node.parent)
    }

    /// Children of a node in document order; empty for an unknown index.
    pub fn children(&self, index: usize) -> &[usize] {
        match self.nodes.get(index) {
            Some(node) => &node.children,
            None => &[],
        }
    }

    /// Nesting depth of a node.
    pub fn depth(&self, index: usize) -> Option<usize> {
        self.nodes.get(index).map(|node| node.depth)
    }

    /// Strict ancestors of a node, nearest first.
    pub fn ancestors(&self, index: usize) -> Vec<usize> {
        let mut chain = Vec::new();
        let mut current = self.parent(index);
        while let Some(parent) = current {
            chain.push(parent);
            current = self.parent(parent);
        }
        chain
    }

    /// The node itself and all its descendants, in pre-order.
    pub fn subtree(&self, index: usize) -> Vec<usize> {
        if index >= self.nodes.len() {
            return Vec::new();
        }
        let mut order = Vec::new();
        let mut stack = vec![index];
        while let Some(current) = stack.pop() {
            order.push(current);
            for &child in self.nodes[current].children.iter().rev() {
                stack.push(child);
            }
        }
        order
    }

    /// All descendants of a node, in pre-order, excluding the node itself.
    pub fn descendants(&self, index: usize) -> Vec<usize> {
        let mut order = self.subtree(index);
        if !order.is_empty() {
            order.remove(0);
        }
        order
    }

    /// Every node of the forest, in pre-order.
    pub fn flatten(&self) -> Vec<usize> {
        let mut order = Vec::new();
        for &root in &self.roots {
            order.extend(self.subtree(root));
        }
        order
    }

    /// Address of `index` in the forest, e.g. `[0, 2, 1]`.
    ///
    /// The first number selects a top-level element and every following
    /// number a child position, so the address is unambiguous even when the
    /// document has several roots. For the single-root documents the design
    /// surface edits, dropping the leading root position yields the document
    /// model's own path.
    pub fn path(&self, index: usize) -> Option<Vec<usize>> {
        self.nodes.get(index)?;
        let mut steps = Vec::new();
        let mut current = index;
        while let Some(parent) = self.nodes[current].parent {
            let position = self.nodes[parent]
                .children
                .iter()
                .position(|&child| child == current)?;
            steps.push(position);
            current = parent;
        }
        let root_position = self.roots.iter().position(|&root| root == current)?;
        steps.push(root_position);
        steps.reverse();
        Some(steps)
    }

    /// Resolve a forest address produced by [`ComponentTree::path`].
    ///
    /// An empty path resolves to `None`; a path that does not fit the tree
    /// resolves to `None` instead of clamping to a neighbour.
    pub fn at_path(&self, path: &[usize]) -> Option<usize> {
        let (&first, rest) = path.split_first()?;
        let mut current = *self.roots.get(first)?;
        for &position in rest {
            current = *self.nodes[current].children.get(position)?;
        }
        Some(current)
    }

    /// The root-to-node chain, root first.
    pub fn breadcrumb(&self, index: usize) -> Vec<usize> {
        let mut chain = self.ancestors(index);
        chain.reverse();
        if self.nodes.get(index).is_some() {
            chain.push(index);
        }
        chain
    }

    /// True when `ancestor` is a strict ancestor of `node`.
    pub fn is_ancestor(&self, ancestor: usize, node: usize) -> bool {
        let mut current = self.parent(node);
        while let Some(parent) = current {
            if parent == ancestor {
                return true;
            }
            current = self.parent(parent);
        }
        false
    }

    /// Every node whose id is `id`, in document order.
    ///
    /// The query may be written `title`, `@id/title` or `@+id/title`.
    pub fn by_id(&self, id: &str) -> Vec<usize> {
        let wanted = normalize_id(id).unwrap_or(id);
        self.nodes
            .iter()
            .enumerate()
            .filter(|(_, node)| node.id.as_deref() == Some(wanted))
            .map(|(index, _)| index)
            .collect()
    }

    /// Ids used by more than one element, sorted by id.
    ///
    /// Duplicate ids are legal XML but break `findViewById` and the generated
    /// binding classes, so the editor flags them.
    pub fn duplicate_ids(&self) -> Vec<(String, Vec<usize>)> {
        let mut grouped: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
        for (index, node) in self.nodes.iter().enumerate() {
            if let Some(id) = node.id.as_deref() {
                grouped.entry(id).or_default().push(index);
            }
        }
        grouped
            .into_iter()
            .filter(|(_, indices)| indices.len() > 1)
            .map(|(id, indices)| (id.to_string(), indices))
            .collect()
    }

    /// Elements without an id, in document order.
    ///
    /// Helper tags (`merge`, `requestFocus`, `tag`, ...) are included; the
    /// caller decides which ones actually need an id.
    pub fn nodes_without_id(&self) -> Vec<usize> {
        self.nodes
            .iter()
            .enumerate()
            .filter(|(_, node)| node.id.is_none())
            .map(|(index, _)| index)
            .collect()
    }

    /// Nodes whose tag or id contains `query`, case-insensitively.
    ///
    /// A blank query matches every node, which is what a tree filter wants.
    pub fn search(&self, query: &str) -> Vec<usize> {
        let needle = query.trim().to_lowercase();
        if needle.is_empty() {
            return (0..self.nodes.len()).collect();
        }
        self.nodes
            .iter()
            .enumerate()
            .filter(|(_, node)| {
                node.tag.to_lowercase().contains(&needle)
                    || node
                        .id
                        .as_deref()
                        .map_or(false, |id| id.to_lowercase().contains(&needle))
            })
            .map(|(index, _)| index)
            .collect()
    }

    /// The innermost element whose `[start, end)` range contains `offset`.
    ///
    /// A caret just after an element's closing `>` belongs to its parent, not
    /// to the element, because ranges are half-open.
    pub fn node_at_offset(&self, offset: usize) -> Option<usize> {
        let mut best: Option<usize> = None;
        for (index, node) in self.nodes.iter().enumerate() {
            if offset < node.start || offset >= node.end {
                continue;
            }
            match best {
                Some(current) => {
                    let current_len = self.nodes[current].end.saturating_sub(self.nodes[current].start);
                    let candidate_len = node.end.saturating_sub(node.start);
                    if candidate_len <= current_len {
                        best = Some(index);
                    }
                }
                None => best = Some(index),
            }
        }
        best
    }

    /// The element and attribute whose raw value range contains `offset`.
    ///
    /// The returned pair is `(node index, attribute position)`.
    pub fn attribute_at_offset(&self, offset: usize) -> Option<(usize, usize)> {
        for (index, node) in self.nodes.iter().enumerate() {
            for (position, attribute) in node.attributes.iter().enumerate() {
                if offset >= attribute.value_start && offset < attribute.value_end {
                    return Some((index, position));
                }
            }
        }
        None
    }

    /// The element hit by `(x, y)` in the given `(node, bounds)` list.
    ///
    /// Rectangles are half-open. Overlapping candidates are ordered by depth
    /// first and then by node index, so the element drawn last on top wins -
    /// exactly what the canvas shows. Entries with unknown node indices are
    /// ignored.
    pub fn node_at_point(&self, rects: &[(usize, Rect)], x: i32, y: i32) -> Option<usize> {
        let mut best: Option<usize> = None;
        for &(index, rect) in rects {
            let node = match self.nodes.get(index) {
                Some(node) => node,
                None => continue,
            };
            if !rect.contains(x, y) {
                continue;
            }
            best = match best {
                Some(current) => {
                    let current_node = &self.nodes[current];
                    if (node.depth, index) > (current_node.depth, current) {
                        Some(index)
                    } else {
                        Some(current)
                    }
                }
                None => Some(index),
            };
        }
        best
    }

    /// The flat element list, in pre-order.
    pub fn flat(&self) -> Vec<FlatElement> {
        self.nodes
            .iter()
            .map(|node| FlatElement {
                tag: node.tag.clone(),
                id: node.id.clone(),
                start: node.start,
                end: node.end,
                depth: node.depth,
                line: node.line,
            })
            .collect()
    }

    /// An indented outline, one line per element (`Tag#id`), for logs and
    /// tests.
    pub fn outline(&self) -> String {
        let mut out = String::new();
        for node in &self.nodes {
            for _ in 0..node.depth {
                out.push_str("  ");
            }
            out.push_str(&node.tag);
            if let Some(id) = &node.id {
                out.push('#');
                out.push_str(id);
            }
            out.push('\n');
        }
        out
    }

    /// The source text of one element, sliced by character offsets.
    ///
    /// Returns `None` for an unknown node or when `text` is not the document
    /// the tree was parsed from (its character count is too short).
    pub fn source<'a>(&self, text: &'a str, index: usize) -> Option<&'a str> {
        let node = self.node(index)?;
        let start = byte_of_char(text, node.start)?;
        let end = byte_of_char(text, node.end)?;
        text.get(start..end)
    }
}

/// Parse layout XML into a [`ComponentTree`].
///
/// Never fails: malformed input produces a best-effort tree plus
/// [`ParseIssue`]s. See the module documentation for the accepted subset and
/// the limits.
pub fn parse(xml: &str) -> ComponentTree {
    parse_document(xml)
}

/// Normalise an Android id reference to its bare name.
///
/// ```text
/// @+id/title          title
/// @id/title           title
/// @android:id/text1   text1
/// title               (no @ prefix: None)
/// @string/app_name    None  (not an id)
/// @null               None
/// ```
pub fn normalize_id(value: &str) -> Option<&str> {
    let raw = value.trim().strip_prefix('@')?;
    let raw = raw.strip_prefix('+').unwrap_or(raw);
    let raw = raw.rsplit(':').next().unwrap_or(raw);
    let name = raw.strip_prefix("id/")?;
    if name.is_empty() {
        None
    } else {
        Some(name)
    }
}

/// Decode the five predefined XML entities and numeric character references.
///
/// Unknown or unterminated entities are kept literally, so malformed input
/// round-trips instead of disappearing.
pub fn decode_entities(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut rest = value;
    while let Some(position) = rest.find('&') {
        out.push_str(&rest[..position]);
        let tail = &rest[position..];
        if let Some(semicolon) = tail.find(';') {
            if semicolon <= 12 {
                if let Some(decoded) = decode_entity(&tail[1..semicolon]) {
                    out.push(decoded);
                    rest = &tail[semicolon + 1..];
                    continue;
                }
            }
        }
        out.push('&');
        rest = &tail[1..];
    }
    out.push_str(rest);
    out
}

fn decode_entity(body: &str) -> Option<char> {
    match body {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        _ => {
            if let Some(hex) = body.strip_prefix("#x").or_else(|| body.strip_prefix("#X")) {
                u32::from_str_radix(hex, 16).ok().and_then(char::from_u32)
            } else if let Some(decimal) = body.strip_prefix('#') {
                decimal.parse::<u32>().ok().and_then(char::from_u32)
            } else {
                None
            }
        }
    }
}

fn parse_document(xml: &str) -> ComponentTree {
    let chars: Vec<char> = xml.chars().collect();
    let len = chars.len();
    let line_starts = compute_line_starts(&chars);
    let mut tree = ComponentTree::default();
    let mut stack: Vec<usize> = Vec::new();
    // Open elements that were not represented because a limit was reached.
    let mut skipped_open = 0usize;
    let mut depth_reported = false;
    let mut nodes_reported = false;
    let mut i = 0usize;

    while i < len {
        if chars[i] != '<' {
            i += 1;
            continue;
        }

        if starts_with_at(&chars, i, "<!--") {
            i = find_seq(&chars, i + 4, "-->").map_or(len, |position| position + 3);
            continue;
        }
        if starts_with_at(&chars, i, "<![CDATA[") {
            i = find_seq(&chars, i + 9, "]]>").map_or(len, |position| position + 3);
            continue;
        }
        if starts_with_at(&chars, i, "<?") {
            i = find_seq(&chars, i + 2, "?>").map_or(len, |position| position + 2);
            continue;
        }
        if starts_with_at(&chars, i, "<!") {
            i = find_seq(&chars, i + 2, ">").map_or(len, |position| position + 1);
            continue;
        }

        if starts_with_at(&chars, i, "</") {
            let tag_start = i;
            i += 2;
            skip_ws(&chars, &mut i);
            let name_start = i;
            while i < len && !is_tag_name_end(chars[i]) {
                i += 1;
            }
            let name: String = chars[name_start..i].iter().collect();
            while i < len && chars[i] != '>' {
                i += 1;
            }
            let close_end = if i < len { i + 1 } else { len };
            i = close_end;

            if name.is_empty() {
                push_issue(
                    &mut tree,
                    IssueKind::StrayClosingTag,
                    tag_start,
                    &line_starts,
                    "empty closing tag",
                );
                continue;
            }
            if skipped_open > 0 {
                skipped_open -= 1;
                continue;
            }
            match stack.last().copied() {
                Some(top) if tree.nodes[top].tag == name => {
                    stack.pop();
                    tree.nodes[top].end = close_end;
                }
                Some(_) => {
                    let position = stack
                        .iter()
                        .rposition(|&candidate| tree.nodes[candidate].tag == name);
                    match position {
                        Some(position) => {
                            while stack.len() > position + 1 {
                                if let Some(inner) = stack.pop() {
                                    tree.nodes[inner].end = tag_start;
                                }
                            }
                            if let Some(outer) = stack.pop() {
                                tree.nodes[outer].end = close_end;
                            }
                            push_issue(
                                &mut tree,
                                IssueKind::MisnestedTag,
                                tag_start,
                                &line_starts,
                                format!("</{}> closes an outer element while inner elements are open", name),
                            );
                        }
                        None => push_issue(
                            &mut tree,
                            IssueKind::StrayClosingTag,
                            tag_start,
                            &line_starts,
                            format!("</{}> has no matching open tag", name),
                        ),
                    }
                }
                None => push_issue(
                    &mut tree,
                    IssueKind::StrayClosingTag,
                    tag_start,
                    &line_starts,
                    format!("</{}> has no matching open tag", name),
                ),
            }
            continue;
        }

        // Start tag.
        let tag_start = i;
        i += 1;
        let tag_name_start = i;
        while i < len && !is_tag_name_end(chars[i]) {
            i += 1;
        }
        let tag: String = chars[tag_name_start..i].iter().collect();
        if tag.is_empty() {
            // A lone '<': treat it as text.
            continue;
        }

        let mut attributes: Vec<Attribute> = Vec::new();
        let mut self_closing = false;
        let open_end: usize = loop {
            skip_ws(&chars, &mut i);
            if i >= len {
                break len;
            }
            if chars[i] == '>' {
                i += 1;
                break i;
            }
            if chars[i] == '/' {
                if chars.get(i + 1) == Some(&'>') {
                    i += 2;
                    self_closing = true;
                    break i;
                }
                i += 1;
                continue;
            }

            let attribute_start = i;
            while i < len && !is_attribute_name_end(chars[i]) {
                i += 1;
            }
            let name: String = chars[attribute_start..i].iter().collect();
            if name.is_empty() {
                // Unknown punctuation: consume one character so the loop
                // always makes progress.
                i += 1;
                continue;
            }
            skip_ws(&chars, &mut i);

            let mut value = String::new();
            let mut value_start = i;
            let mut value_end = i;
            let mut glued_close = false;
            if i < len && chars[i] == '=' {
                i += 1;
                skip_ws(&chars, &mut i);
                if i < len && (chars[i] == '"' || chars[i] == '\'') {
                    let quote = chars[i];
                    i += 1;
                    value_start = i;
                    while i < len && chars[i] != quote {
                        i += 1;
                    }
                    value_end = i;
                    if i < len {
                        i += 1;
                    }
                } else {
                    value_start = i;
                    while i < len && !chars[i].is_whitespace() && chars[i] != '>' {
                        i += 1;
                    }
                    value_end = i;
                    // `attr=value/>`: the slash belongs to the tag, not the
                    // value.
                    if i < len && chars[i] == '>' && value_end > value_start && chars[value_end - 1] == '/' {
                        value_end -= 1;
                        i += 1;
                        glued_close = true;
                    }
                }
                value = chars[value_start..value_end].iter().collect();
                value = decode_entities(&value);
            }

            if attributes.iter().any(|existing| existing.name == name) {
                push_issue(
                    &mut tree,
                    IssueKind::DuplicateAttribute,
                    attribute_start,
                    &line_starts,
                    format!("duplicate attribute '{}'", name),
                );
            }
            attributes.push(Attribute {
                name,
                value,
                value_start,
                value_end,
            });

            if glued_close {
                self_closing = true;
                break i;
            }
        };

        let over_depth = stack.len() >= MAX_DEPTH;
        let over_nodes = tree.nodes.len() >= MAX_NODES;
        if over_depth || over_nodes {
            if !self_closing {
                skipped_open += 1;
            }
            if over_depth && !depth_reported {
                depth_reported = true;
                push_issue(
                    &mut tree,
                    IssueKind::DepthLimit,
                    tag_start,
                    &line_starts,
                    format!("nesting deeper than {} levels is skipped", MAX_DEPTH),
                );
            } else if over_nodes && !nodes_reported {
                nodes_reported = true;
                push_issue(
                    &mut tree,
                    IssueKind::NodeLimit,
                    tag_start,
                    &line_starts,
                    format!("more than {} elements; the rest is skipped", MAX_NODES),
                );
            }
            continue;
        }

        let id = element_id(&attributes);
        let (line, column) = line_col(&line_starts, tag_start);
        let index = tree.nodes.len();
        let parent = stack.last().copied();
        tree.nodes.push(TreeNode {
            tag,
            attributes,
            id,
            start: tag_start,
            open_end,
            end: open_end,
            line,
            column,
            depth: stack.len(),
            parent,
            children: Vec::new(),
        });
        match parent {
            Some(parent) => tree.nodes[parent].children.push(index),
            None => tree.roots.push(index),
        }
        if !self_closing {
            stack.push(index);
        }
    }

    while let Some(index) = stack.pop() {
        tree.nodes[index].end = len;
        let start = tree.nodes[index].start;
        let tag = tree.nodes[index].tag.clone();
        push_issue(
            &mut tree,
            IssueKind::UnclosedTag,
            start,
            &line_starts,
            format!("<{}> is never closed", tag),
        );
    }

    tree
}

fn element_id(attributes: &[Attribute]) -> Option<String> {
    attributes
        .iter()
        .rev()
        .find(|attribute| attribute.name == "android:id")
        .or_else(|| {
            attributes
                .iter()
                .rev()
                .find(|attribute| attribute.name == "id" || attribute.name.ends_with(":id"))
        })
        .and_then(|attribute| normalize_id(&attribute.value))
        .map(str::to_string)
}

fn push_issue(
    tree: &mut ComponentTree,
    kind: IssueKind,
    offset: usize,
    line_starts: &[usize],
    message: impl Into<String>,
) {
    if tree.issues.len() >= MAX_ISSUES {
        return;
    }
    let (line, _) = line_col(line_starts, offset);
    tree.issues.push(ParseIssue {
        kind,
        offset,
        line,
        message: message.into(),
    });
}

fn compute_line_starts(chars: &[char]) -> Vec<usize> {
    let mut starts = vec![0];
    for (index, &character) in chars.iter().enumerate() {
        if character == '\n' {
            starts.push(index + 1);
        }
    }
    starts
}

fn line_col(line_starts: &[usize], offset: usize) -> (usize, usize) {
    let line = line_starts.partition_point(|&start| start <= offset);
    let line_start = line_starts[line.saturating_sub(1)];
    (line.max(1), offset.saturating_sub(line_start) + 1)
}

fn starts_with_at(chars: &[char], at: usize, word: &str) -> bool {
    let mut index = at;
    for expected in word.chars() {
        if chars.get(index) != Some(&expected) {
            return false;
        }
        index += 1;
    }
    true
}

fn find_seq(chars: &[char], from: usize, needle: &str) -> Option<usize> {
    let needle: Vec<char> = needle.chars().collect();
    if needle.is_empty() || chars.len() < needle.len() {
        return None;
    }
    let last = chars.len() - needle.len();
    let mut start = from;
    while start <= last {
        if chars[start..start + needle.len()] == needle[..] {
            return Some(start);
        }
        start += 1;
    }
    None
}

fn skip_ws(chars: &[char], index: &mut usize) {
    while *index < chars.len() && chars[*index].is_whitespace() {
        *index += 1;
    }
}

fn is_tag_name_end(character: char) -> bool {
    character.is_whitespace() || matches!(character, '>' | '/' | '<' | '=')
}

fn is_attribute_name_end(character: char) -> bool {
    character.is_whitespace() || matches!(character, '=' | '>' | '/' | '<')
}

/// Byte offset of character `index`, or `None` when the text is shorter.
fn byte_of_char(text: &str, index: usize) -> Option<usize> {
    if index == 0 {
        return Some(0);
    }
    let mut count = 0;
    for (byte, _) in text.char_indices() {
        if count == index {
            return Some(byte);
        }
        count += 1;
    }
    if index == count {
        Some(text.len())
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ACTIVITY: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<!-- Main screen -->
<LinearLayout
    xmlns:android="http://schemas.android.com/apk/res/android"
    xmlns:tools="http://schemas.android.com/tools"
    android:id="@+id/root"
    android:layout_width="match_parent"
    android:layout_height="match_parent"
    android:orientation="vertical">

    <TextView
        android:id="@+id/title"
        android:layout_width="wrap_content"
        android:layout_height="wrap_content"
        android:text="Hello" />

    <FrameLayout
        android:id="@+id/content"
        android:layout_width="match_parent"
        android:layout_height="0dp"
        android:layout_weight="1">

        <ImageView
            android:id="@+id/icon"
            android:layout_width="48dp"
            android:layout_height="48dp" />

        <Button
            android:id="@+id/action"
            android:layout_width="wrap_content"
            android:layout_height="wrap_content"
            android:text="Go" />
    </FrameLayout>
</LinearLayout>
"#;

    #[test]
    fn parses_real_activity_layout() {
        let tree = parse(ACTIVITY);
        assert_eq!(tree.len(), 5);
        assert!(!tree.is_empty());
        assert_eq!(tree.roots(), &[0]);
        assert_eq!(tree.root(), Some(0));

        let root = tree.node(0).unwrap();
        assert_eq!(root.tag, "LinearLayout");
        assert_eq!(root.id.as_deref(), Some("root"));
        assert_eq!(root.depth, 0);
        assert_eq!(root.parent, None);
        assert_eq!(root.line, 3);

        let title = tree.node(1).unwrap();
        assert_eq!(title.tag, "TextView");
        assert_eq!(title.depth, 1);
        assert_eq!(title.parent, Some(0));
        assert_eq!(title.line, 11);

        let content = tree.node(2).unwrap();
        assert_eq!(content.tag, "FrameLayout");
        assert_eq!(content.children, vec![3, 4]);
        assert_eq!(tree.node(3).unwrap().depth, 2);
        assert_eq!(tree.node(4).unwrap().depth, 2);

        assert!(tree.issues().is_empty(), "{:?}", tree.issues());

        let root_source = tree.source(ACTIVITY, 0).unwrap();
        assert!(root_source.starts_with("<LinearLayout"));
        assert!(root_source.ends_with("</LinearLayout>"));
        assert_eq!(root_source.chars().count(), root.end - root.start);

        let title_source = tree.source(ACTIVITY, 1).unwrap();
        assert!(title_source.starts_with("<TextView"));
        assert!(title_source.ends_with("/>"));
    }

    #[test]
    fn multibyte_text_keeps_character_offsets() {
        let xml = "<TextView android:id=\"@+id/emoji\" android:text=\"😀 café\">Héllo 😀</TextView>";
        let tree = parse(xml);
        assert_eq!(tree.len(), 1);
        let node = tree.node(0).unwrap();
        assert_eq!(node.id.as_deref(), Some("emoji"));
        assert_eq!(node.attribute("android:text"), Some("😀 café"));
        assert_eq!(node.end, xml.chars().count());
        assert_eq!(tree.source(xml, 0), Some(xml));
        assert!(tree.issues().is_empty());
    }

    #[test]
    fn ids_are_normalized() {
        assert_eq!(normalize_id("@+id/title"), Some("title"));
        assert_eq!(normalize_id("@id/title"), Some("title"));
        assert_eq!(normalize_id("@android:id/text1"), Some("text1"));
        assert_eq!(normalize_id("  @+id/spaced  "), Some("spaced"));
        assert_eq!(normalize_id("@string/app_name"), None);
        assert_eq!(normalize_id("@null"), None);
        assert_eq!(normalize_id("title"), None);
        assert_eq!(normalize_id("@+id/"), None);

        let tree = parse("<View android:id=\"@id/plain\"/><View android:id=\"@+id/plus\"/>");
        assert_eq!(tree.by_id("plain"), vec![0]);
        assert_eq!(tree.by_id("@+id/plus"), vec![1]);
        assert_eq!(tree.by_id("missing"), Vec::<usize>::new());
    }

    #[test]
    fn duplicate_ids_are_grouped() {
        let tree = parse(
            "<LinearLayout><TextView android:id=\"@+id/title\"/><TextView android:id=\"@+id/title\"/><Button android:id=\"@+id/ok\"/></LinearLayout>",
        );
        assert_eq!(tree.by_id("title"), vec![1, 2]);
        let duplicates = tree.duplicate_ids();
        assert_eq!(duplicates.len(), 1);
        assert_eq!(duplicates[0].0, "title");
        assert_eq!(duplicates[0].1, vec![1, 2]);
    }

    #[test]
    fn nodes_without_id_lists_unlabeled_views() {
        let tree = parse("<merge><View/><View android:id=\"@+id/a\"/><tag/></merge>");
        assert_eq!(tree.nodes_without_id(), vec![0, 1, 3]);
    }

    #[test]
    fn path_and_at_path_roundtrip() {
        let tree = parse(ACTIVITY);
        for index in tree.flatten() {
            let path = tree.path(index).unwrap();
            assert_eq!(tree.at_path(&path), Some(index), "node {index} path {path:?}");
        }
        assert_eq!(tree.path(4), Some(vec![0, 1, 1]));
        assert_eq!(tree.path(0), Some(vec![0]));
        assert_eq!(tree.at_path(&[]), None);
        assert_eq!(tree.at_path(&[0, 9]), None);
        assert_eq!(tree.path(99), None);
    }

    #[test]
    fn breadcrumb_and_ancestors_agree() {
        let tree = parse(ACTIVITY);
        assert_eq!(tree.ancestors(4), vec![2, 0]);
        assert_eq!(tree.breadcrumb(4), vec![0, 2, 4]);
        assert!(tree.is_ancestor(0, 4));
        assert!(tree.is_ancestor(2, 4));
        assert!(!tree.is_ancestor(4, 4));
        assert!(!tree.is_ancestor(1, 4));
        assert!(!tree.is_ancestor(0, 99));
    }

    #[test]
    fn subtree_is_preorder_and_descendants_exclude_self() {
        let tree = parse(ACTIVITY);
        assert_eq!(tree.subtree(2), vec![2, 3, 4]);
        assert_eq!(tree.descendants(2), vec![3, 4]);
        assert_eq!(tree.subtree(99), Vec::<usize>::new());
        assert_eq!(tree.descendants(99), Vec::<usize>::new());
        assert_eq!(tree.flatten().len(), tree.len());
        // Document order: every index appears exactly once.
        let mut sorted = tree.flatten();
        sorted.sort_unstable();
        assert_eq!(sorted, (0..tree.len()).collect::<Vec<_>>());
    }

    #[test]
    fn node_at_offset_finds_innermost_element() {
        let tree = parse("<LinearLayout><TextView/></LinearLayout>");
        let child = tree.node(1).unwrap();
        let root = tree.node(0).unwrap();
        assert_eq!(tree.node_at_offset(root.start), Some(0));
        assert_eq!(tree.node_at_offset(child.start), Some(1));
        assert_eq!(tree.node_at_offset(child.end - 1), Some(1));
        assert_eq!(tree.node_at_offset(child.end), Some(0));
        assert_eq!(tree.node_at_offset(root.end), None);
    }

    #[test]
    fn attribute_at_offset_maps_value_spans() {
        let xml = "<View android:id=\"@+id/a\" android:text=\"hi\"/>";
        let tree = parse(xml);
        let attribute = tree.node(0).unwrap().attribute_entry("android:text").unwrap();
        assert_eq!(attribute.value, "hi");
        assert_eq!(tree.attribute_at_offset(attribute.value_start), Some((0, 1)));
        assert_eq!(tree.attribute_at_offset(attribute.value_end), None);
        let id_attribute = tree.node(0).unwrap().attribute_entry("android:id").unwrap();
        assert_eq!(tree.attribute_at_offset(id_attribute.value_start), Some((0, 0)));
        assert_eq!(tree.attribute_at_offset(0), None);
    }

    #[test]
    fn node_at_point_prefers_deepest_then_latest() {
        let tree = parse("<FrameLayout><View/><View/></FrameLayout>");
        let rects = [
            (0, Rect::new(0, 0, 100, 100)),
            (1, Rect::new(0, 0, 100, 50)),
            (2, Rect::new(0, 0, 100, 50)),
        ];
        assert_eq!(tree.node_at_point(&rects, 10, 10), Some(2));
        assert_eq!(tree.node_at_point(&rects, 10, 75), Some(0));
        assert_eq!(tree.node_at_point(&rects, 100, 10), None);
        assert_eq!(tree.node_at_point(&rects, 500, 500), None);
        assert_eq!(tree.node_at_point(&[], 1, 1), None);
        assert_eq!(tree.node_at_point(&[(99, Rect::new(0, 0, 10, 10))], 1, 1), None);
    }

    #[test]
    fn rect_geometry_is_saturating() {
        let rect = Rect::new(10, 20, 40, 60);
        assert_eq!((rect.width(), rect.height()), (30, 40));
        assert_eq!(rect.area(), 1200);
        assert!(rect.contains(10, 20));
        assert!(!rect.contains(40, 20));
        assert!(!rect.contains(10, 60));
        let inverted = Rect::new(40, 60, 10, 20);
        assert_eq!((inverted.width(), inverted.height()), (0, 0));
        assert_eq!(inverted.area(), 0);
        assert!(!inverted.contains(30, 30));
    }

    #[test]
    fn search_matches_tag_and_id_case_insensitively() {
        let tree = parse(ACTIVITY);
        assert_eq!(tree.search("textview"), vec![1]);
        assert_eq!(tree.search("CONTENT"), vec![2]);
        assert_eq!(tree.search("  button "), vec![4]);
        assert_eq!(tree.search("").len(), tree.len());
        assert_eq!(tree.search("missing"), Vec::<usize>::new());
    }

    #[test]
    fn flat_mirrors_preorder_with_depth_and_line() {
        let tree = parse("<LinearLayout><TextView/><FrameLayout><Button/></FrameLayout></LinearLayout>");
        let flat = tree.flat();
        assert_eq!(flat.len(), 4);
        assert_eq!(
            flat.iter().map(|element| element.tag.as_str()).collect::<Vec<_>>(),
            vec!["LinearLayout", "TextView", "FrameLayout", "Button"]
        );
        assert_eq!(
            flat.iter().map(|element| element.depth).collect::<Vec<_>>(),
            vec![0, 1, 1, 2]
        );
        assert_eq!(flat[3].line, 1);
        assert_eq!(flat[3].id, None);
    }

    #[test]
    fn outline_indents_by_depth() {
        let tree = parse("<LinearLayout><TextView android:id=\"@+id/t\"/><FrameLayout><Button/></FrameLayout></LinearLayout>");
        assert_eq!(
            tree.outline(),
            "LinearLayout\n  TextView#t\n  FrameLayout\n    Button\n"
        );
    }

    #[test]
    fn unclosed_tags_are_closed_at_eof() {
        let xml = "<LinearLayout><TextView>";
        let tree = parse(xml);
        assert_eq!(tree.len(), 2);
        assert_eq!(tree.issues().len(), 2);
        assert!(tree.issues().iter().all(|issue| issue.kind == IssueKind::UnclosedTag));
        let char_count = xml.chars().count();
        assert_eq!(tree.node(0).unwrap().end, char_count);
        assert_eq!(tree.node(1).unwrap().end, char_count);
        assert_eq!(tree.children(0), &[1]);
    }

    #[test]
    fn stray_and_misnested_closing_tags_are_reported() {
        let tree = parse("<a><b></a></b>");
        assert_eq!(tree.len(), 2);
        assert!(tree.issues().iter().any(|issue| issue.kind == IssueKind::MisnestedTag));
        assert!(tree
            .issues()
            .iter()
            .any(|issue| issue.kind == IssueKind::StrayClosingTag));
        let a = tree.node(0).unwrap();
        let b = tree.node(1).unwrap();
        assert!(b.end <= a.end);

        let stray = parse("</Nothing>");
        assert!(stray.is_empty());
        assert_eq!(stray.issues().len(), 1);
        assert_eq!(stray.issues()[0].kind, IssueKind::StrayClosingTag);
        assert_eq!(stray.issues()[0].line, 1);
    }

    #[test]
    fn comments_cdata_doctype_and_pi_are_ignored() {
        let xml = "<?xml version=\"1.0\"?><!DOCTYPE layout><!-- <Fake/> --><Root><![CDATA[<NotAnElement/>]]><?pi <also not> ?><Child/></Root>";
        let tree = parse(xml);
        assert_eq!(tree.len(), 2);
        assert_eq!(tree.node(0).unwrap().tag, "Root");
        assert_eq!(tree.node(1).unwrap().tag, "Child");
        assert!(tree.issues().is_empty());
    }

    #[test]
    fn quotes_unquoted_values_and_duplicate_attributes() {
        let xml = "<View android:id=\"@+id/a\" android:id='@+id/b' android:layout_width=match_parent android:text='single'/>";
        let tree = parse(xml);
        let node = tree.node(0).unwrap();
        assert_eq!(node.attributes.len(), 4);
        assert_eq!(node.attribute("android:layout_width"), Some("match_parent"));
        assert_eq!(node.attribute("android:text"), Some("single"));
        assert_eq!(node.id.as_deref(), Some("b"));
        assert!(tree
            .issues()
            .iter()
            .any(|issue| issue.kind == IssueKind::DuplicateAttribute));
        assert_eq!(tree.issues()[0].line, 1);
    }

    #[test]
    fn entities_are_decoded_and_unknown_ones_kept() {
        assert_eq!(decode_entities("a &amp; b"), "a & b");
        assert_eq!(decode_entities("&lt;View&gt;"), "<View>");
        assert_eq!(decode_entities("&#36; &#x1F600;"), "$ 😀");
        assert_eq!(decode_entities("&bogus; &amp"), "&bogus; &amp");
        assert_eq!(decode_entities("plain"), "plain");
        assert_eq!(decode_entities(""), "");

        let tree = parse("<TextView android:text=\"a &amp; b\"/>");
        assert_eq!(tree.node(0).unwrap().attribute("android:text"), Some("a & b"));
    }

    #[test]
    fn self_closing_tag_has_no_children() {
        let xml = "<View android:layout_width=48dp/>";
        let tree = parse(xml);
        let node = tree.node(0).unwrap();
        assert_eq!(node.tag, "View");
        assert_eq!(node.attribute("android:layout_width"), Some("48dp"));
        assert!(node.children.is_empty());
        assert_eq!(node.end, node.open_end);
        assert!(tree.source(xml, 0).unwrap().ends_with("/>"));
        assert!(tree.issues().is_empty());
    }

    #[test]
    fn depth_limit_stops_runaway_nesting() {
        let xml = format!("{}{}", "<a>".repeat(200), "</a>".repeat(200));
        let tree = parse(&xml);
        assert_eq!(tree.len(), MAX_DEPTH);
        assert!(tree
            .issues()
            .iter()
            .any(|issue| issue.kind == IssueKind::DepthLimit));
        assert_eq!(tree.depth(MAX_DEPTH - 1), Some(MAX_DEPTH - 1));
        // Traversals stay iterative and bounded even at the limit.
        assert_eq!(tree.flatten().len(), MAX_DEPTH);
        assert_eq!(tree.subtree(0).len(), MAX_DEPTH);
    }

    #[test]
    fn empty_input_is_an_empty_tree() {
        let tree = parse("");
        assert!(tree.is_empty());
        assert_eq!(tree.len(), 0);
        assert_eq!(tree.root(), None);
        assert!(tree.roots().is_empty());
        assert!(tree.flatten().is_empty());
        assert!(tree.outline().is_empty());
        assert!(tree.issues().is_empty());
        assert_eq!(tree.node_at_offset(0), None);
        assert_eq!(tree.search(""), Vec::<usize>::new());
    }

    #[test]
    fn multiple_roots_are_kept() {
        let tree = parse("<merge><View/></merge>\n<include layout=\"@layout/footer\"/>");
        assert_eq!(tree.roots(), &[0, 2]);
        assert_eq!(tree.len(), 3);
        assert_eq!(tree.node(2).unwrap().tag, "include");
        assert_eq!(tree.node(2).unwrap().line, 2);
    }

    #[test]
    fn malformed_input_never_panics() {
        let cases = [
            "",
            "<",
            ">",
            "</>",
            "<a",
            "<a b",
            "<a b=",
            "<a b='",
            "<a b=c/>",
            "<a><b></a></b>",
            "<a></b>",
            "<!--",
            "<![CDATA[",
            "<?xml",
            "<!DOCTYPE",
            "😀<View/>",
            "<a a=1 a=2><b/></a>",
            "<a><b><c></a>",
            "<a b=\"unterminated><b/></a>",
            "<a/></a><b>",
        ];
        for case in cases {
            let tree = parse(case);
            let char_count = case.chars().count();
            for (index, node) in tree.nodes().iter().enumerate() {
                assert!(node.start <= node.end, "{case:?} node {index}");
                assert!(node.end <= char_count, "{case:?} node {index}");
                if let Some(parent) = node.parent {
                    assert!(parent < index, "{case:?} node {index}");
                }
                assert_eq!(tree.depth(index), Some(node.depth));
                let source = tree.source(case, index);
                assert!(source.is_some(), "{case:?} node {index}");
                assert_eq!(source.unwrap().chars().count(), node.end - node.start);
                assert_eq!(tree.at_path(&tree.path(index).unwrap()), Some(index));
            }
            let mut sorted = tree.flatten();
            sorted.sort_unstable();
            assert_eq!(sorted, (0..tree.len()).collect::<Vec<_>>(), "{case:?}");
        }
    }
}
