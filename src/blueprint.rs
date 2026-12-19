//! Blueprint view model for the layout editor (catalog RS-127).
//!
//! Android Studio's design surface can hide the rendered skin of a layout and
//! draw only its skeleton: the bounds of every view, the margins and padding
//! that separate them, and the ConstraintLayout anchors that position them.
//! That mode is the Blueprint view. This module is its headless half - the
//! model a GUI paints from:
//!
//! 1. [`parse_layout`] reads an Android layout XML subset into a tree.
//! 2. [`place`] resolves that tree with a small box model on a virtual screen.
//! 3. [`blueprint`] flattens the placement into ordered wireframe [`Shape`]s.
//!
//! # XML subset
//!
//! The reader is deliberately tolerant, because layout files are edited while
//! the preview is open. Comments, the declaration, single or double quotes,
//! unquoted values, self-closing tags and unclosed tags are all accepted.
//! Recognised attributes:
//!
//! - `android:id`, `android:visibility`, `android:text`
//! - `android:layout_width`, `android:layout_height`, `android:orientation`
//! - `android:layout_margin` plus `Left`/`Right`/`Start`/`End`/`Top`/`Bottom`
//!   and the `Horizontal`/`Vertical` shorthands
//! - `android:padding` plus the same per-side variants
//! - `app:layout_constraint<Side>_to<Side>Of` anchors
//!
//! `<Side>` is `Top`, `Bottom`, `Left`, `Right`, `Start`, `End` or `Baseline`.
//! The target is `parent` or a view id (`@+id/name`, `@id/name` or a bare
//! name). Unknown tags and attributes are ignored, never rejected.
//!
//! # Guarantees
//!
//! Everything is `std`-only. All arithmetic saturates and nesting stops at
//! [`MAX_DEPTH`], so no document - however malformed - can panic the parser,
//! the layout pass or the blueprint builder.

/// Deepest nesting the parser and the layout pass follow.
///
/// The root is depth 0, so a chain of 100 wrappers still places
/// `MAX_DEPTH + 1` nodes.
pub const MAX_DEPTH: usize = 32;

/// Number of distinct depth colours the blueprint palette cycles through.
pub const DEPTH_COLORS: usize = 6;

// ---------------------------------------------------------------------------
// Geometry
// ---------------------------------------------------------------------------

/// A point in preview pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Point {
    pub x: u32,
    pub y: u32,
}

impl Point {
    /// Build a point.
    pub fn new(x: u32, y: u32) -> Point {
        Point { x, y }
    }
}

/// An axis-aligned rectangle in preview pixels.
///
/// The origin is the top-left corner of the screen, `x` grows right and `y`
/// grows down. `width` and `height` may be zero: a zero-size view still exists
/// in the hierarchy and still receives a label.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl Rect {
    /// Build a rectangle.
    pub fn new(x: u32, y: u32, width: u32, height: u32) -> Rect {
        Rect {
            x,
            y,
            width,
            height,
        }
    }

    /// First column past the rectangle, saturating at [`u32::MAX`].
    pub fn right(&self) -> u32 {
        self.x.saturating_add(self.width)
    }

    /// First row past the rectangle, saturating at [`u32::MAX`].
    pub fn bottom(&self) -> u32 {
        self.y.saturating_add(self.height)
    }

    /// True when the rectangle encloses no area.
    pub fn is_empty(&self) -> bool {
        self.width == 0 || self.height == 0
    }

    /// True when `point` lies inside the half-open range
    /// `[x, right) x [y, bottom)`.
    pub fn contains(&self, point: Point) -> bool {
        point.x >= self.x
            && point.x < self.right()
            && point.y >= self.y
            && point.y < self.bottom()
    }

    /// Shrink the rectangle by the given insets, saturating at zero.
    pub fn inset(&self, edges: Edges) -> Rect {
        Rect {
            x: self.x.saturating_add(edges.left),
            y: self.y.saturating_add(edges.top),
            width: self
                .width
                .saturating_sub(edges.left.saturating_add(edges.right)),
            height: self
                .height
                .saturating_sub(edges.top.saturating_add(edges.bottom)),
        }
    }

    /// Grow the rectangle by the given insets (used for the margin box).
    pub fn expand(&self, edges: Edges) -> Rect {
        Rect {
            x: self.x.saturating_sub(edges.left),
            y: self.y.saturating_sub(edges.top),
            width: self
                .width
                .saturating_add(edges.left)
                .saturating_add(edges.right),
            height: self
                .height
                .saturating_add(edges.top)
                .saturating_add(edges.bottom),
        }
    }

    /// Overlap of two rectangles, or `None` when they only touch.
    pub fn intersect(&self, other: &Rect) -> Option<Rect> {
        let x = self.x.max(other.x);
        let y = self.y.max(other.y);
        let right = self.right().min(other.right());
        let bottom = self.bottom().min(other.bottom());
        if right <= x || bottom <= y {
            None
        } else {
            Some(Rect::new(x, y, right - x, bottom - y))
        }
    }
}

/// Per-side pixel insets, used for both margins and padding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Edges {
    pub left: u32,
    pub top: u32,
    pub right: u32,
    pub bottom: u32,
}

impl Edges {
    /// No inset on any side.
    pub const ZERO: Edges = Edges {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };

    /// The same value on all four sides.
    pub fn all(value: u32) -> Edges {
        Edges {
            left: value,
            top: value,
            right: value,
            bottom: value,
        }
    }

    /// True when every side is zero.
    pub fn is_zero(&self) -> bool {
        *self == Edges::ZERO
    }

    /// Left plus right.
    pub fn horizontal(&self) -> u32 {
        self.left.saturating_add(self.right)
    }

    /// Top plus bottom.
    pub fn vertical(&self) -> u32 {
        self.top.saturating_add(self.bottom)
    }
}

// ---------------------------------------------------------------------------
// Parsed layout model
// ---------------------------------------------------------------------------

/// How a view asks to be sized by its parent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dimension {
    /// Fill the space offered (`match_parent` or `fill_parent`).
    MatchParent,
    /// Ask for the content size, clamped to the space offered.
    WrapContent,
    /// Ask for an exact size in preview pixels.
    Fixed(u32),
}

/// Parse an Android dimension string, returning `fallback` when unsure.
///
/// `dp`, `dip` and `px` all map to the same number: the preview canvas is
/// already measured in pixels. A bare number is accepted too, because
/// hand-written snippets often omit the unit. Negative and non-numeric values
/// fall back instead of failing.
pub fn parse_dimension(value: &str, fallback: Dimension) -> Dimension {
    let lowered = value.trim().to_ascii_lowercase();
    match lowered.as_str() {
        "match_parent" | "fill_parent" => return Dimension::MatchParent,
        "wrap_content" => return Dimension::WrapContent,
        _ => {}
    }
    let number = ["dip", "dp", "px"]
        .into_iter()
        .find_map(|unit| lowered.strip_suffix(unit))
        .unwrap_or(lowered.as_str());
    match number.trim().parse::<u32>() {
        Ok(size) => Dimension::Fixed(size),
        Err(_) => fallback,
    }
}

/// Main axis of a container.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Orientation {
    /// Children are laid out left to right.
    Horizontal,
    /// Children are laid out top to bottom.
    Vertical,
    /// Children share the same box (FrameLayout, ConstraintLayout, ...).
    Overlay,
}

/// The three Android visibility states.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Visibility {
    /// Laid out and drawn.
    Visible,
    /// Laid out, occupies space, not drawn.
    Invisible,
    /// Not laid out at all: no space, no box.
    Gone,
}

/// One side of a view used by a constraint anchor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnchorSide {
    Top,
    Bottom,
    Start,
    End,
    /// Baseline anchors align text baselines; the model approximates the
    /// baseline with the bottom edge because it does not shape text.
    Baseline,
}

impl AnchorSide {
    /// Lower-case name used in labels.
    pub fn as_str(self) -> &'static str {
        match self {
            AnchorSide::Top => "top",
            AnchorSide::Bottom => "bottom",
            AnchorSide::Start => "start",
            AnchorSide::End => "end",
            AnchorSide::Baseline => "baseline",
        }
    }
}

/// What a constraint is attached to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConstraintTarget {
    /// The direct parent of the constrained view.
    Parent,
    /// Another view, by its id without the `@+id/` prefix.
    View(String),
}

/// One `app:layout_constraint<From>_to<To>Of` attribute.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Constraint {
    /// Side of the constrained view.
    pub side: AnchorSide,
    /// Side of the target.
    pub target_side: AnchorSide,
    /// Parent or another view.
    pub target: ConstraintTarget,
    /// Margin recorded for this side, from `android:layout_margin*`.
    pub margin: u32,
}

/// One parsed view: a tag plus the attributes the Blueprint view understands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LayoutNode {
    /// Element name, e.g. `TextView` or `com.example.MyView`.
    pub tag: String,
    /// Id without the `@+id/` prefix.
    pub id: Option<String>,
    pub visibility: Visibility,
    pub width: Dimension,
    pub height: Dimension,
    pub orientation: Orientation,
    pub margin: Edges,
    pub padding: Edges,
    /// `android:text`, kept only to estimate a text leaf's size.
    pub text: Option<String>,
    /// ConstraintLayout anchors declared on this element.
    pub constraints: Vec<Constraint>,
    pub children: Vec<LayoutNode>,
}

/// A node with every optional attribute unset.
fn blank_node(tag: &str) -> LayoutNode {
    LayoutNode {
        tag: tag.to_string(),
        id: None,
        visibility: Visibility::Visible,
        width: Dimension::WrapContent,
        height: Dimension::WrapContent,
        orientation: Orientation::Overlay,
        margin: Edges::ZERO,
        padding: Edges::ZERO,
        text: None,
        constraints: Vec::new(),
        children: Vec::new(),
    }
}

/// Parse an Android layout XML subset into a [`LayoutNode`] tree.
///
/// Malformed input is accepted, never rejected: stray text and closing tags
/// are ignored, unclosed elements are closed implicitly, and an empty
/// document yields a generic `root` node. The first root element wins.
pub fn parse_layout(xml: &str) -> LayoutNode {
    match parse_elements(xml).first() {
        Some(element) => node_from_element(element, 0),
        None => blank_node("root"),
    }
}

/// Find the first node with the given id (prefix already stripped).
pub fn find_by_id<'a>(node: &'a LayoutNode, id: &str) -> Option<&'a LayoutNode> {
    if node.id.as_deref() == Some(id) {
        return Some(node);
    }
    node.children
        .iter()
        .find_map(|child| find_by_id(child, id))
}

/// Turn `@+id/name` or `@id/name` into `name`; other values pass through.
fn strip_id_prefix(value: &str) -> &str {
    let value = value.trim();
    value
        .strip_prefix("@+id/")
        .or_else(|| value.strip_prefix("@id/"))
        .unwrap_or(value)
}

/// Map one raw element (and its children, within the depth cap) to a node.
fn node_from_element(element: &Element, depth: usize) -> LayoutNode {
    let mut node = blank_node(&element.tag);
    for (key, value) in &element.attributes {
        match key.as_str() {
            "android:id" => {
                let id = strip_id_prefix(value);
                if !id.is_empty() {
                    node.id = Some(id.to_string());
                }
            }
            "android:visibility" => node.visibility = parse_visibility(value),
            "android:text" => node.text = Some(value.clone()),
            "android:layout_width" => {
                node.width = parse_dimension(value, Dimension::WrapContent)
            }
            "android:layout_height" => {
                node.height = parse_dimension(value, Dimension::WrapContent)
            }
            "android:orientation" => match parse_orientation(value) {
                Some(orientation) => node.orientation = orientation,
                None => {}
            },
            "android:padding" => node.padding = Edges::all(parse_size(value)),
            "android:paddingLeft" | "android:paddingStart" => {
                node.padding.left = parse_size(value)
            }
            "android:paddingTop" => node.padding.top = parse_size(value),
            "android:paddingRight" | "android:paddingEnd" => {
                node.padding.right = parse_size(value)
            }
            "android:paddingBottom" => node.padding.bottom = parse_size(value),
            "android:paddingHorizontal" => {
                let size = parse_size(value);
                node.padding.left = size;
                node.padding.right = size;
            }
            "android:paddingVertical" => {
                let size = parse_size(value);
                node.padding.top = size;
                node.padding.bottom = size;
            }
            "android:layout_margin" => node.margin = Edges::all(parse_size(value)),
            "android:layout_marginLeft" | "android:layout_marginStart" => {
                node.margin.left = parse_size(value)
            }
            "android:layout_marginTop" => node.margin.top = parse_size(value),
            "android:layout_marginRight" | "android:layout_marginEnd" => {
                node.margin.right = parse_size(value)
            }
            "android:layout_marginBottom" => node.margin.bottom = parse_size(value),
            "android:layout_marginHorizontal" => {
                let size = parse_size(value);
                node.margin.left = size;
                node.margin.right = size;
            }
            "android:layout_marginVertical" => {
                let size = parse_size(value);
                node.margin.top = size;
                node.margin.bottom = size;
            }
            _ => {
                if let Some(constraint) = parse_constraint(key, value, &node.margin) {
                    node.constraints.push(constraint);
                }
            }
        }
    }
    // A LinearLayout without an orientation is horizontal on Android.
    if node.tag.eq_ignore_ascii_case("LinearLayout")
        && node.orientation == Orientation::Overlay
    {
        node.orientation = Orientation::Horizontal;
    }
    if depth < MAX_DEPTH {
        node.children = element
            .children
            .iter()
            .map(|child| node_from_element(child, depth + 1))
            .collect();
    }
    node
}

fn parse_visibility(value: &str) -> Visibility {
    match value.trim().to_ascii_lowercase().as_str() {
        "gone" => Visibility::Gone,
        "invisible" => Visibility::Invisible,
        _ => Visibility::Visible,
    }
}

fn parse_orientation(value: &str) -> Option<Orientation> {
    match value.trim().to_ascii_lowercase().as_str() {
        "horizontal" => Some(Orientation::Horizontal),
        "vertical" => Some(Orientation::Vertical),
        _ => None,
    }
}

/// Padding and margin are plain pixel counts; `match_parent` and friends are
/// meaningless there, so they collapse to zero.
fn parse_size(value: &str) -> u32 {
    match parse_dimension(value, Dimension::Fixed(0)) {
        Dimension::Fixed(size) => size,
        _ => 0,
    }
}

/// Recognise `app:layout_constraint<From>_to<To>Of` and build a constraint.
fn parse_constraint(key: &str, value: &str, margin: &Edges) -> Option<Constraint> {
    let rest = key.strip_prefix("app:layout_constraint")?;
    let (from, to) = rest.split_once("_to")?;
    let to = to.strip_suffix("Of")?;
    let side = anchor_side(from)?;
    let target_side = anchor_side(to)?;
    let raw = value.trim();
    let target = if raw.eq_ignore_ascii_case("parent") {
        ConstraintTarget::Parent
    } else {
        let id = strip_id_prefix(raw);
        if id.is_empty() {
            return None;
        }
        ConstraintTarget::View(id.to_string())
    };
    let margin = match side {
        AnchorSide::Top => margin.top,
        AnchorSide::Bottom => margin.bottom,
        AnchorSide::Start => margin.left,
        AnchorSide::End => margin.right,
        AnchorSide::Baseline => 0,
    };
    Some(Constraint {
        side,
        target_side,
        target,
        margin,
    })
}

fn anchor_side(name: &str) -> Option<AnchorSide> {
    match name {
        "Top" => Some(AnchorSide::Top),
        "Bottom" => Some(AnchorSide::Bottom),
        "Start" | "Left" => Some(AnchorSide::Start),
        "End" | "Right" => Some(AnchorSide::End),
        "Baseline" => Some(AnchorSide::Baseline),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// Tolerant XML subset reader
// ---------------------------------------------------------------------------

/// One raw XML element before it is mapped to a [`LayoutNode`].
struct Element {
    tag: String,
    attributes: Vec<(String, String)>,
    children: Vec<Element>,
}

/// Read every top-level element from `xml`, never failing.
fn parse_elements(xml: &str) -> Vec<Element> {
    let mut roots = Vec::new();
    let mut stack: Vec<Element> = Vec::new();
    let mut rest = xml;
    while let Some(offset) = rest.find('<') {
        rest = &rest[offset..];
        if let Some(remainder) = rest.strip_prefix("<!--") {
            match remainder.find("-->") {
                Some(end) => rest = &remainder[end + 3..],
                None => break,
            }
        } else if let Some(remainder) = rest.strip_prefix("<?") {
            match remainder.find("?>") {
                Some(end) => rest = &remainder[end + 2..],
                None => break,
            }
        } else if let Some(remainder) = rest.strip_prefix("<!") {
            match remainder.find('>') {
                Some(end) => rest = &remainder[end + 1..],
                None => break,
            }
        } else if let Some(remainder) = rest.strip_prefix("</") {
            match remainder.find('>') {
                Some(end) => {
                    close_element(&mut roots, &mut stack, remainder[..end].trim());
                    rest = &remainder[end + 1..];
                }
                None => break,
            }
        } else {
            match find_tag_end(rest) {
                Some(end) => {
                    let inner = &rest[1..end];
                    rest = &rest[end + 1..];
                    let self_closing = inner.trim_end().ends_with('/');
                    let inner = inner.trim_end().trim_end_matches('/');
                    let (tag, attributes) = parse_tag(inner);
                    if tag.is_empty() {
                        continue;
                    }
                    let element = Element {
                        tag,
                        attributes,
                        children: Vec::new(),
                    };
                    if self_closing {
                        attach(&mut roots, &mut stack, element);
                    } else {
                        stack.push(element);
                    }
                }
                None => break,
            }
        }
    }
    // Unclosed elements are closed implicitly, innermost first.
    while let Some(element) = stack.pop() {
        match stack.last_mut() {
            Some(parent) => parent.children.push(element),
            None => roots.push(element),
        }
    }
    roots
}

/// Attach a finished element to its parent, or to the root list.
fn attach(roots: &mut Vec<Element>, stack: &mut [Element], element: Element) {
    match stack.last_mut() {
        Some(parent) => parent.children.push(element),
        None => roots.push(element),
    }
}

/// Close the nearest open element named `name`, implicitly closing anything
/// left open above it. A stray closing tag is ignored.
fn close_element(roots: &mut Vec<Element>, stack: &mut Vec<Element>, name: &str) {
    let index = match stack.iter().rposition(|element| element.tag == name) {
        Some(index) => index,
        None => return,
    };
    while stack.len() > index {
        if let Some(element) = stack.pop() {
            match stack.last_mut() {
                Some(parent) => parent.children.push(element),
                None => roots.push(element),
            }
        }
    }
}

/// Find the `>` ending the opening tag at byte 0, skipping quoted values.
fn find_tag_end(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut quote: Option<u8> = None;
    let mut index = 1;
    while index < bytes.len() {
        let byte = bytes[index];
        match quote {
            Some(open) => {
                if byte == open {
                    quote = None;
                }
            }
            None => {
                if byte == b'"' || byte == b'\'' {
                    quote = Some(byte);
                } else if byte == b'>' {
                    return Some(index);
                }
            }
        }
        index += 1;
    }
    None
}

/// Split the inside of an opening tag into its name and attributes.
///
/// Byte scanning only stops on ASCII bytes, which are always UTF-8 character
/// boundaries, so the slices below cannot split a multi-byte character.
fn parse_tag(inner: &str) -> (String, Vec<(String, String)>) {
    let bytes = inner.as_bytes();
    let mut attributes = Vec::new();
    let mut position = 0;
    while position < bytes.len() && bytes[position].is_ascii_whitespace() {
        position += 1;
    }
    let name_start = position;
    while position < bytes.len()
        && !bytes[position].is_ascii_whitespace()
        && bytes[position] != b'='
    {
        position += 1;
    }
    let tag = inner[name_start..position].to_string();
    while position < bytes.len() {
        while position < bytes.len() && bytes[position].is_ascii_whitespace() {
            position += 1;
        }
        if position >= bytes.len() {
            break;
        }
        let key_start = position;
        while position < bytes.len()
            && !bytes[position].is_ascii_whitespace()
            && bytes[position] != b'='
        {
            position += 1;
        }
        let key = &inner[key_start..position];
        while position < bytes.len() && bytes[position].is_ascii_whitespace() {
            position += 1;
        }
        if position < bytes.len() && bytes[position] == b'=' {
            position += 1;
            while position < bytes.len() && bytes[position].is_ascii_whitespace() {
                position += 1;
            }
            if position < bytes.len() && (bytes[position] == b'"' || bytes[position] == b'\'') {
                let quote = bytes[position];
                position += 1;
                let value_start = position;
                while position < bytes.len() && bytes[position] != quote {
                    position += 1;
                }
                let value = &inner[value_start..position];
                if position < bytes.len() {
                    position += 1; // closing quote
                }
                if !key.is_empty() {
                    attributes.push((key.to_string(), value.to_string()));
                }
            } else {
                let value_start = position;
                while position < bytes.len() && !bytes[position].is_ascii_whitespace() {
                    position += 1;
                }
                if !key.is_empty() {
                    attributes.push((key.to_string(), inner[value_start..position].to_string()));
                }
            }
        } else if !key.is_empty() {
            // Bare attribute without a value.
            attributes.push((key.to_string(), String::new()));
        }
    }
    (tag, attributes)
}

// ---------------------------------------------------------------------------
// Layout pass
// ---------------------------------------------------------------------------

/// One placed view: the border box plus the boxes around and inside it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Placed {
    pub tag: String,
    pub id: Option<String>,
    /// Nesting depth, root = 0.
    pub depth: usize,
    /// Border box: the view itself, margins excluded.
    pub bounds: Rect,
    /// Outer box including the margins.
    pub margin_box: Rect,
    /// Inner box after padding.
    pub content: Rect,
    pub margin: Edges,
    pub padding: Edges,
    pub visibility: Visibility,
    pub constraints: Vec<Constraint>,
}

impl Placed {
    /// `Class#id`, or just `Class` when the view has no id.
    pub fn label(&self) -> String {
        let class = short_tag(&self.tag);
        match &self.id {
            Some(id) if !id.is_empty() => format!("{}#{}", class, id),
            _ => class.to_string(),
        }
    }
}

/// The last segment of a fully qualified class name.
fn short_tag(tag: &str) -> &str {
    tag.rsplit('.').next().unwrap_or(tag)
}

/// Place `root` on a virtual screen, depth first: a node comes before its
/// children.
///
/// The root always receives the whole screen. A `Gone` root produces no
/// boxes at all; a `Gone` child is skipped entirely while an `Invisible`
/// child still takes space. Match-parent fills the offered space, fixed is
/// clamped to it, and wrap-content asks for its content size.
pub fn place(root: &LayoutNode, screen_width: u32, screen_height: u32) -> Vec<Placed> {
    if root.visibility == Visibility::Gone {
        return Vec::new();
    }
    let mut placed = Vec::new();
    emit(
        root,
        Rect::new(0, 0, screen_width, screen_height),
        Edges::ZERO,
        0,
        &mut placed,
    );
    placed
}

/// Record one node and lay out its children inside its content box.
fn emit(node: &LayoutNode, bounds: Rect, margin: Edges, depth: usize, placed: &mut Vec<Placed>) {
    let content = bounds.inset(node.padding);
    placed.push(Placed {
        tag: node.tag.clone(),
        id: node.id.clone(),
        depth,
        bounds,
        margin_box: bounds.expand(margin),
        content,
        margin,
        padding: node.padding,
        visibility: node.visibility,
        constraints: node.constraints.clone(),
    });
    place_children(node, content, depth, placed);
}

/// Lay out the non-`Gone` children of `node` inside its content box.
fn place_children(node: &LayoutNode, content: Rect, depth: usize, placed: &mut Vec<Placed>) {
    if node.children.is_empty() || depth >= MAX_DEPTH {
        return;
    }
    match node.orientation {
        Orientation::Vertical => {
            let mut cursor = 0u32;
            for child in &node.children {
                if child.visibility == Visibility::Gone {
                    continue;
                }
                let margin = child.margin;
                let available_width = content.width.saturating_sub(margin.horizontal());
                let available_height = content
                    .height
                    .saturating_sub(cursor)
                    .saturating_sub(margin.vertical());
                let (width, height) = measure(child, available_width, available_height, depth + 1);
                let bounds = Rect::new(
                    content.x.saturating_add(margin.left),
                    content.y.saturating_add(cursor).saturating_add(margin.top),
                    width,
                    height,
                );
                emit(child, bounds, margin, depth + 1, placed);
                cursor = cursor
                    .saturating_add(margin.top)
                    .saturating_add(height)
                    .saturating_add(margin.bottom);
            }
        }
        Orientation::Horizontal => {
            let mut cursor = 0u32;
            for child in &node.children {
                if child.visibility == Visibility::Gone {
                    continue;
                }
                let margin = child.margin;
                let available_width = content
                    .width
                    .saturating_sub(cursor)
                    .saturating_sub(margin.horizontal());
                let available_height = content.height.saturating_sub(margin.vertical());
                let (width, height) = measure(child, available_width, available_height, depth + 1);
                let bounds = Rect::new(
                    content.x.saturating_add(cursor).saturating_add(margin.left),
                    content.y.saturating_add(margin.top),
                    width,
                    height,
                );
                emit(child, bounds, margin, depth + 1, placed);
                cursor = cursor
                    .saturating_add(margin.left)
                    .saturating_add(width)
                    .saturating_add(margin.right);
            }
        }
        Orientation::Overlay => {
            for child in &node.children {
                if child.visibility == Visibility::Gone {
                    continue;
                }
                let margin = child.margin;
                let available_width = content.width.saturating_sub(margin.horizontal());
                let available_height = content.height.saturating_sub(margin.vertical());
                let (width, height) = measure(child, available_width, available_height, depth + 1);
                let bounds = Rect::new(
                    content.x.saturating_add(margin.left),
                    content.y.saturating_add(margin.top),
                    width,
                    height,
                );
                emit(child, bounds, margin, depth + 1, placed);
            }
        }
    }
}

/// Resolve a node's size inside `max_width` x `max_height` without recording.
fn measure(node: &LayoutNode, max_width: u32, max_height: u32, depth: usize) -> (u32, u32) {
    let padding = node.padding;
    let content_max_width = max_width.saturating_sub(padding.horizontal());
    let content_max_height = max_height.saturating_sub(padding.vertical());
    let (intrinsic_width, intrinsic_height) = if node.children.is_empty() {
        text_extent(node)
    } else if depth >= MAX_DEPTH {
        (0, 0)
    } else {
        children_extent(node, content_max_width, content_max_height, depth)
    };
    let intrinsic_width = intrinsic_width
        .saturating_add(padding.left)
        .saturating_add(padding.right);
    let intrinsic_height = intrinsic_height
        .saturating_add(padding.top)
        .saturating_add(padding.bottom);
    (
        resolve_dimension(node.width, max_width, intrinsic_width),
        resolve_dimension(node.height, max_height, intrinsic_height),
    )
}

/// Intrinsic size of a container's visible children, margins included.
fn children_extent(
    node: &LayoutNode,
    content_max_width: u32,
    content_max_height: u32,
    depth: usize,
) -> (u32, u32) {
    match node.orientation {
        Orientation::Vertical => {
            let mut total_height = 0u32;
            let mut widest = 0u32;
            for child in &node.children {
                if child.visibility == Visibility::Gone {
                    continue;
                }
                let margin = child.margin;
                let available_width = content_max_width.saturating_sub(margin.horizontal());
                let available_height = content_max_height
                    .saturating_sub(total_height)
                    .saturating_sub(margin.vertical());
                let (width, height) = measure(child, available_width, available_height, depth + 1);
                widest = widest.max(width.saturating_add(margin.horizontal()));
                total_height = total_height
                    .saturating_add(height)
                    .saturating_add(margin.vertical());
            }
            (widest, total_height)
        }
        Orientation::Horizontal => {
            let mut total_width = 0u32;
            let mut tallest = 0u32;
            for child in &node.children {
                if child.visibility == Visibility::Gone {
                    continue;
                }
                let margin = child.margin;
                let available_width = content_max_width
                    .saturating_sub(total_width)
                    .saturating_sub(margin.horizontal());
                let available_height = content_max_height.saturating_sub(margin.vertical());
                let (width, height) = measure(child, available_width, available_height, depth + 1);
                tallest = tallest.max(height.saturating_add(margin.vertical()));
                total_width = total_width
                    .saturating_add(width)
                    .saturating_add(margin.horizontal());
            }
            (total_width, tallest)
        }
        Orientation::Overlay => {
            let mut widest = 0u32;
            let mut tallest = 0u32;
            for child in &node.children {
                if child.visibility == Visibility::Gone {
                    continue;
                }
                let margin = child.margin;
                let available_width = content_max_width.saturating_sub(margin.horizontal());
                let available_height = content_max_height.saturating_sub(margin.vertical());
                let (width, height) = measure(child, available_width, available_height, depth + 1);
                widest = widest.max(width.saturating_add(margin.horizontal()));
                tallest = tallest.max(height.saturating_add(margin.vertical()));
            }
            (widest, tallest)
        }
    }
}

/// Apply a declared dimension to the offered space and the content size.
fn resolve_dimension(dimension: Dimension, available: u32, intrinsic: u32) -> u32 {
    match dimension {
        Dimension::MatchParent => available,
        Dimension::WrapContent => intrinsic.min(available),
        Dimension::Fixed(value) => value.min(available),
    }
}

/// Text leaves are estimated, not shaped: 7 px per character, 18 px tall.
fn text_extent(node: &LayoutNode) -> (u32, u32) {
    match &node.text {
        Some(text) if !text.is_empty() => {
            let chars = u32::try_from(text.chars().count()).unwrap_or(u32::MAX);
            (chars.saturating_mul(7), 18)
        }
        _ => (0, 0),
    }
}

// ---------------------------------------------------------------------------
// Blueprint plan
// ---------------------------------------------------------------------------

/// Which wireframe layers the plan includes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Options {
    /// Draw the outer margin box of views that have margins.
    pub show_margins: bool,
    /// Draw the content box of views that have padding.
    pub show_padding: bool,
    /// Draw constraint anchor lines.
    pub show_constraints: bool,
    /// Draw `Class#id` labels.
    pub show_labels: bool,
}

impl Default for Options {
    fn default() -> Options {
        Options {
            show_margins: true,
            show_padding: true,
            show_constraints: true,
            show_labels: true,
        }
    }
}

/// What one [`Shape`] represents.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShapeKind {
    /// Outer margin box: the ring between it and the outline is the margin.
    Margin,
    /// Content box: the ring between the outline and it is the padding.
    Padding,
    /// The view's border box.
    Outline,
    /// A constraint anchor line from one view side to a target side.
    Anchor,
    /// A text label.
    Label,
}

/// One wireframe primitive, in paint order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shape {
    pub kind: ShapeKind,
    /// Bounding box: the box itself for `Margin`, `Padding`, `Outline` and
    /// `Label`, the line's bounding box for `Anchor`.
    pub rect: Rect,
    /// Start point (`Anchor`) or label origin; equal to the top-left of
    /// `rect` otherwise.
    pub from: Point,
    /// End point for `Anchor`; equal to `from` otherwise.
    pub to: Point,
    /// Nesting depth of the view that produced the shape.
    pub depth: usize,
    /// Visibility of the view that produced the shape.
    pub visibility: Visibility,
    /// Outline and label text, or a description of the anchor.
    pub text: String,
}

/// Shape totals, e.g. for a status line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Counts {
    pub margins: usize,
    pub paddings: usize,
    pub outlines: usize,
    pub anchors: usize,
    pub labels: usize,
}

/// The flattened Blueprint view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Blueprint {
    /// The virtual screen the layout was placed on.
    pub screen: Rect,
    /// Shapes in paint order: parents before children, anchors last.
    pub shapes: Vec<Shape>,
    /// Constraints whose target view was not placed (missing or gone).
    pub unresolved_anchors: usize,
}

impl Blueprint {
    /// Totals by shape kind.
    pub fn counts(&self) -> Counts {
        let mut counts = Counts::default();
        for shape in &self.shapes {
            match shape.kind {
                ShapeKind::Margin => counts.margins += 1,
                ShapeKind::Padding => counts.paddings += 1,
                ShapeKind::Outline => counts.outlines += 1,
                ShapeKind::Anchor => counts.anchors += 1,
                ShapeKind::Label => counts.labels += 1,
            }
        }
        counts
    }

    /// Outlines in paint order.
    pub fn outlines(&self) -> impl Iterator<Item = &Shape> {
        self.shapes
            .iter()
            .filter(|shape| shape.kind == ShapeKind::Outline)
    }

    /// Anchor lines.
    pub fn anchors(&self) -> impl Iterator<Item = &Shape> {
        self.shapes
            .iter()
            .filter(|shape| shape.kind == ShapeKind::Anchor)
    }

    /// Topmost outline under `point`, i.e. the view the user would select.
    ///
    /// Outlines are stored parents-first, so scanning backwards returns the
    /// deepest (last drawn) match. Zero-size views never match.
    pub fn hit_test(&self, point: Point) -> Option<&Shape> {
        self.shapes.iter().rev().find(|shape| {
            shape.kind == ShapeKind::Outline && shape.rect.contains(point)
        })
    }
}

/// Flatten a placement into the Blueprint wireframe.
///
/// `screen` is the preview surface; it is the parent of the root view and is
/// used to clip labels. Shapes are emitted depth first per view - margin box,
/// padding box, outline, label - and all anchor lines are appended after the
/// outlines so they stay visible. Labels are placed greedily (inside, above,
/// second line, below) and dropped when every candidate would overlap an
/// earlier label or leave the screen.
pub fn blueprint(placed: &[Placed], screen: Rect, options: Options) -> Blueprint {
    let mut shapes = Vec::new();
    let mut occupied: Vec<Rect> = Vec::new();

    // Direct parent of each placed view, recovered from depth-first order.
    let mut parents = Vec::with_capacity(placed.len());
    let mut stack: Vec<Rect> = Vec::new();
    for node in placed {
        stack.truncate(node.depth);
        parents.push(stack.last().copied().unwrap_or(screen));
        stack.push(node.bounds);
    }

    for node in placed {
        if options.show_margins && !node.margin.is_zero() {
            shapes.push(Shape {
                kind: ShapeKind::Margin,
                rect: node.margin_box,
                from: Point::new(node.margin_box.x, node.margin_box.y),
                to: Point::new(node.margin_box.x, node.margin_box.y),
                depth: node.depth,
                visibility: node.visibility,
                text: String::from("margin"),
            });
        }
        if options.show_padding && !node.padding.is_zero() {
            shapes.push(Shape {
                kind: ShapeKind::Padding,
                rect: node.content,
                from: Point::new(node.content.x, node.content.y),
                to: Point::new(node.content.x, node.content.y),
                depth: node.depth,
                visibility: node.visibility,
                text: String::from("padding"),
            });
        }
        shapes.push(Shape {
            kind: ShapeKind::Outline,
            rect: node.bounds,
            from: Point::new(node.bounds.x, node.bounds.y),
            to: Point::new(node.bounds.x, node.bounds.y),
            depth: node.depth,
            visibility: node.visibility,
            text: node.label(),
        });
        if options.show_labels {
            push_label(&mut shapes, &mut occupied, screen, node);
        }
    }

    let mut unresolved_anchors = 0;
    if options.show_constraints {
        for (index, node) in placed.iter().enumerate() {
            for constraint in &node.constraints {
                let target_rect = match &constraint.target {
                    ConstraintTarget::Parent => Some(parents[index]),
                    ConstraintTarget::View(id) => placed
                        .iter()
                        .find(|candidate| candidate.id.as_deref() == Some(id.as_str()))
                        .map(|candidate| candidate.bounds),
                };
                let target_rect = match target_rect {
                    Some(rect) => rect,
                    None => {
                        unresolved_anchors += 1;
                        continue;
                    }
                };
                let from = anchor_point(&node.bounds, constraint.side);
                let to = anchor_point(&target_rect, constraint.target_side);
                let target_name = match &constraint.target {
                    ConstraintTarget::Parent => String::from("parent"),
                    ConstraintTarget::View(id) => id.clone(),
                };
                let mut text = format!(
                    "{}->{} {}",
                    constraint.side.as_str(),
                    constraint.target_side.as_str(),
                    target_name
                );
                if constraint.margin > 0 {
                    text.push_str(&format!(" m={}", constraint.margin));
                }
                shapes.push(Shape {
                    kind: ShapeKind::Anchor,
                    rect: line_rect(from, to),
                    from,
                    to,
                    depth: node.depth,
                    visibility: node.visibility,
                    text,
                });
            }
        }
    }

    Blueprint {
        screen,
        shapes,
        unresolved_anchors,
    }
}

/// The midpoint of one side of a rectangle.
fn anchor_point(rect: &Rect, side: AnchorSide) -> Point {
    match side {
        AnchorSide::Top => Point::new(rect.x.saturating_add(rect.width / 2), rect.y),
        AnchorSide::Bottom => Point::new(
            rect.x.saturating_add(rect.width / 2),
            rect.y.saturating_add(rect.height),
        ),
        AnchorSide::Start => Point::new(rect.x, rect.y.saturating_add(rect.height / 2)),
        AnchorSide::End => Point::new(
            rect.x.saturating_add(rect.width),
            rect.y.saturating_add(rect.height / 2),
        ),
        // No text shaping: the bottom edge stands in for the baseline.
        AnchorSide::Baseline => Point::new(
            rect.x.saturating_add(rect.width / 2),
            rect.y.saturating_add(rect.height),
        ),
    }
}

/// Bounding box of a line between two points.
fn line_rect(from: Point, to: Point) -> Rect {
    let x = from.x.min(to.x);
    let y = from.y.min(to.y);
    Rect::new(x, y, from.x.max(to.x) - x, from.y.max(to.y) - y)
}

/// Try to place a non-overlapping label for `node`, dropping it if impossible.
fn push_label(shapes: &mut Vec<Shape>, occupied: &mut Vec<Rect>, screen: Rect, node: &Placed) {
    let text = node.label();
    let width = u32::try_from(text.chars().count())
        .unwrap_or(u32::MAX)
        .saturating_mul(7)
        .saturating_add(4);
    let height = 12u32;
    let bounds = node.bounds;
    let candidates = [
        Point::new(bounds.x.saturating_add(2), bounds.y.saturating_add(2)),
        Point::new(bounds.x, bounds.y.saturating_sub(height)),
        Point::new(bounds.x.saturating_add(2), bounds.y.saturating_add(14)),
        Point::new(bounds.x, bounds.bottom().saturating_add(1)),
    ];
    for at in candidates {
        let rect = Rect::new(at.x, at.y, width, height);
        if screen.intersect(&rect) != Some(rect) {
            continue;
        }
        if occupied
            .iter()
            .any(|taken| taken.intersect(&rect).is_some())
        {
            continue;
        }
        occupied.push(rect);
        shapes.push(Shape {
            kind: ShapeKind::Label,
            rect,
            from: at,
            to: at,
            depth: node.depth,
            visibility: node.visibility,
            text,
        });
        return;
    }
}

/// Palette slot for a nesting depth, cycling every [`DEPTH_COLORS`] levels.
pub fn depth_color(depth: usize) -> usize {
    depth % DEPTH_COLORS
}

#[cfg(test)]
mod tests {
    use super::*;

    fn find<'a>(placed: &'a [Placed], id: &str) -> &'a Placed {
        placed
            .iter()
            .find(|node| node.id.as_deref() == Some(id))
            .unwrap_or_else(|| panic!("missing placed node {id}"))
    }

    const REALISTIC: &str = r##"
        <?xml version="1.0" encoding="utf-8"?>
        <LinearLayout xmlns:android="http://schemas.android.com/apk/res/android"
            android:id="@+id/root"
            android:layout_width="match_parent"
            android:layout_height="match_parent"
            android:orientation="vertical"
            android:padding="8dp">
          <!-- Title -->
          <TextView
              android:id='@+id/title'
              android:text='Hello'
              android:layout_width="wrap_content"
              android:layout_height="wrap_content"
              android:layout_margin="4dp"/>
          <FrameLayout
              android:id="@+id/card"
              android:layout_width="match_parent"
              android:layout_height="100dp"
              android:padding="10dp">
            <View
                android:layout_width="match_parent"
                android:layout_height="match_parent"/>
          </FrameLayout>
        </LinearLayout>
    "##;

    const CONSTRAINED: &str = r#"
        <androidx.constraintlayout.widget.ConstraintLayout
            android:layout_width="match_parent"
            android:layout_height="match_parent">
          <TextView
              android:id="@+id/title"
              android:layout_width="120dp"
              android:layout_height="40dp"
              android:layout_marginTop="16dp"
              app:layout_constraintTop_toTopOf="parent"
              app:layout_constraintStart_toStartOf="parent"/>
          <Button
              android:id="@+id/action"
              android:layout_width="80dp"
              android:layout_height="32dp"
              app:layout_constraintTop_toBottomOf="@+id/title"
              app:layout_constraintStart_toStartOf="@id/title"/>
        </androidx.constraintlayout.widget.ConstraintLayout>
    "#;

    #[test]
    fn dimension_strings_map_to_variants() {
        assert_eq!(
            parse_dimension("match_parent", Dimension::Fixed(1)),
            Dimension::MatchParent
        );
        assert_eq!(
            parse_dimension("fill_parent", Dimension::Fixed(1)),
            Dimension::MatchParent
        );
        assert_eq!(
            parse_dimension("wrap_content", Dimension::Fixed(1)),
            Dimension::WrapContent
        );
        assert_eq!(
            parse_dimension("48dp", Dimension::WrapContent),
            Dimension::Fixed(48)
        );
        assert_eq!(
            parse_dimension("48dip", Dimension::WrapContent),
            Dimension::Fixed(48)
        );
        assert_eq!(
            parse_dimension("48px", Dimension::WrapContent),
            Dimension::Fixed(48)
        );
        assert_eq!(
            parse_dimension(" 16 ", Dimension::WrapContent),
            Dimension::Fixed(16)
        );
        // Unknown and negative values fall back instead of panicking.
        assert_eq!(
            parse_dimension("huge", Dimension::Fixed(9)),
            Dimension::Fixed(9)
        );
        assert_eq!(
            parse_dimension("-4dp", Dimension::Fixed(9)),
            Dimension::Fixed(9)
        );
        assert_eq!(
            parse_dimension("", Dimension::Fixed(2)),
            Dimension::Fixed(2)
        );
    }

    #[test]
    fn parse_reads_ids_visibility_and_edges() {
        let xml = r#"
            <LinearLayout android:id="@+id/root"
                android:orientation="vertical"
                android:paddingLeft="1dp" android:paddingTop="2dp"
                android:paddingRight="3dp" android:paddingBottom="4dp"
                android:layout_marginHorizontal="5dp">
              <TextView android:id="@+id/hidden"
                  android:visibility="invisible"
                  android:layout_marginTop="6dp"/>
              <View android:id="@id/gone" android:visibility="gone"/>
            </LinearLayout>
        "#;
        let root = parse_layout(xml);
        assert_eq!(root.id.as_deref(), Some("root"));
        assert_eq!(root.orientation, Orientation::Vertical);
        assert_eq!(
            root.padding,
            Edges {
                left: 1,
                top: 2,
                right: 3,
                bottom: 4
            }
        );
        assert_eq!(root.margin.left, 5);
        assert_eq!(root.margin.right, 5);
        assert_eq!(root.children[0].visibility, Visibility::Invisible);
        assert_eq!(root.children[0].margin.top, 6);
        assert_eq!(root.children[1].visibility, Visibility::Gone);
        assert_eq!(root.children[1].id.as_deref(), Some("gone"));
    }

    #[test]
    fn linear_layout_defaults_to_horizontal() {
        assert_eq!(
            parse_layout("<LinearLayout/>").orientation,
            Orientation::Horizontal
        );
        assert_eq!(
            parse_layout("<FrameLayout/>").orientation,
            Orientation::Overlay
        );
    }

    #[test]
    fn constraints_are_parsed_with_sides_targets_and_margins() {
        let root = parse_layout(CONSTRAINED);
        let title = find_by_id(&root, "title").expect("title");
        assert_eq!(title.constraints.len(), 2);
        let top = &title.constraints[0];
        assert_eq!(top.side, AnchorSide::Top);
        assert_eq!(top.target_side, AnchorSide::Top);
        assert_eq!(top.target, ConstraintTarget::Parent);
        assert_eq!(top.margin, 16);
        let start = &title.constraints[1];
        assert_eq!(start.side, AnchorSide::Start);
        assert_eq!(start.target, ConstraintTarget::Parent);
        let action = find_by_id(&root, "action").expect("action");
        assert_eq!(
            action.constraints[0].target,
            ConstraintTarget::View(String::from("title"))
        );
        assert_eq!(action.constraints[0].target_side, AnchorSide::Bottom);
    }

    #[test]
    fn non_constraint_app_attributes_are_ignored() {
        let xml = r#"
            <View
                app:layout_constraintWidth_default="percent"
                app:layout_constraintCircle="@+id/other"
                app:layout_goneMarginTop="8dp"/>
        "#;
        assert!(parse_layout(xml).constraints.is_empty());
    }

    #[test]
    fn vertical_stack_advances_by_height_and_margins() {
        let xml = r#"
            <LinearLayout android:orientation="vertical"
                android:layout_width="match_parent" android:layout_height="match_parent">
              <View android:id="@+id/first" android:layout_width="match_parent"
                    android:layout_height="20dp" android:layout_marginTop="5dp"
                    android:layout_marginBottom="3dp"/>
              <View android:id="@+id/second" android:layout_width="match_parent"
                    android:layout_height="10dp"/>
            </LinearLayout>
        "#;
        let placed = place(&parse_layout(xml), 100, 200);
        assert_eq!(find(&placed, "first").bounds, Rect::new(0, 5, 100, 20));
        // 5 top margin + 20 height + 3 bottom margin.
        assert_eq!(find(&placed, "second").bounds, Rect::new(0, 28, 100, 10));
    }

    #[test]
    fn horizontal_stack_advances_by_width() {
        let xml = r#"
            <LinearLayout android:orientation="horizontal"
                android:layout_width="match_parent" android:layout_height="match_parent">
              <View android:id="@+id/a" android:layout_width="30dp" android:layout_height="match_parent"/>
              <View android:id="@+id/b" android:layout_width="15dp" android:layout_height="10dp"/>
            </LinearLayout>
        "#;
        let placed = place(&parse_layout(xml), 200, 100);
        assert_eq!(find(&placed, "a").bounds, Rect::new(0, 0, 30, 100));
        assert_eq!(find(&placed, "b").bounds, Rect::new(30, 0, 15, 10));
    }

    #[test]
    fn overlay_children_share_the_same_origin() {
        let xml = r#"
            <FrameLayout android:layout_width="match_parent" android:layout_height="match_parent">
              <View android:id="@+id/back" android:layout_width="match_parent" android:layout_height="match_parent"/>
              <View android:id="@+id/front" android:layout_width="50dp" android:layout_height="50dp"/>
            </FrameLayout>
        "#;
        let placed = place(&parse_layout(xml), 120, 90);
        assert_eq!(find(&placed, "back").bounds, Rect::new(0, 0, 120, 90));
        assert_eq!(find(&placed, "front").bounds, Rect::new(0, 0, 50, 50));
    }

    #[test]
    fn gone_child_takes_no_space_and_no_box() {
        let xml = r#"
            <LinearLayout android:orientation="vertical"
                android:layout_width="match_parent" android:layout_height="match_parent">
              <View android:id="@+id/first" android:layout_width="match_parent" android:layout_height="20dp"/>
              <View android:id="@+id/gone" android:visibility="gone"
                    android:layout_width="match_parent" android:layout_height="50dp"
                    android:layout_margin="7dp"/>
              <View android:id="@+id/last" android:layout_width="match_parent" android:layout_height="10dp"/>
            </LinearLayout>
        "#;
        let placed = place(&parse_layout(xml), 100, 200);
        assert!(placed.iter().all(|node| node.id.as_deref() != Some("gone")));
        assert_eq!(find(&placed, "last").bounds, Rect::new(0, 20, 100, 10));
    }

    #[test]
    fn invisible_child_still_takes_space() {
        let xml = r#"
            <LinearLayout android:orientation="vertical"
                android:layout_width="match_parent" android:layout_height="match_parent">
              <View android:id="@+id/first" android:layout_width="match_parent" android:layout_height="20dp"/>
              <View android:id="@+id/hidden" android:visibility="invisible"
                    android:layout_width="match_parent" android:layout_height="50dp"/>
              <View android:id="@+id/last" android:layout_width="match_parent" android:layout_height="10dp"/>
            </LinearLayout>
        "#;
        let placed = place(&parse_layout(xml), 100, 200);
        assert_eq!(find(&placed, "hidden").bounds, Rect::new(0, 20, 100, 50));
        assert_eq!(find(&placed, "last").bounds, Rect::new(0, 70, 100, 10));
    }

    #[test]
    fn padding_shifts_children_and_shrinks_the_content_box() {
        let xml = r#"
            <FrameLayout android:padding="10dp"
                android:layout_width="match_parent" android:layout_height="match_parent">
              <View android:id="@+id/inside" android:layout_width="match_parent"
                    android:layout_height="match_parent"/>
            </FrameLayout>
        "#;
        let placed = place(&parse_layout(xml), 100, 80);
        let root = &placed[0];
        assert_eq!(root.content, Rect::new(10, 10, 80, 60));
        assert_eq!(find(&placed, "inside").bounds, Rect::new(10, 10, 80, 60));
    }

    #[test]
    fn wrap_content_uses_the_text_estimate() {
        let xml = r#"
            <FrameLayout android:layout_width="match_parent" android:layout_height="match_parent">
              <TextView android:text="café 😀" android:padding="3dp"
                  android:layout_width="wrap_content" android:layout_height="wrap_content"/>
            </FrameLayout>
        "#;
        // 6 characters * 7 px and 18 px tall, plus 3 px padding on each side.
        let placed = place(&parse_layout(xml), 100, 100);
        let text = placed
            .iter()
            .find(|node| node.tag == "TextView")
            .expect("text view");
        assert_eq!(text.bounds, Rect::new(0, 0, 48, 24));
    }

    #[test]
    fn wrap_content_is_clamped_to_available_space() {
        let xml = r#"
            <FrameLayout android:layout_width="match_parent" android:layout_height="match_parent">
              <TextView android:text="0123456789"
                  android:layout_width="wrap_content" android:layout_height="wrap_content"/>
            </FrameLayout>
        "#;
        let placed = place(&parse_layout(xml), 40, 10);
        let text = placed
            .iter()
            .find(|node| node.tag == "TextView")
            .expect("text view");
        assert_eq!(text.bounds, Rect::new(0, 0, 40, 10));
    }

    #[test]
    fn gone_root_places_nothing() {
        let root = parse_layout(r#"<FrameLayout android:visibility="gone"/>"#);
        assert!(place(&root, 100, 100).is_empty());
    }

    #[test]
    fn blueprint_emits_parents_before_children() {
        let placed = place(&parse_layout(REALISTIC), 360, 640);
        let plan = blueprint(&placed, Rect::new(0, 0, 360, 640), Options::default());
        let depths: Vec<usize> = plan
            .outlines()
            .map(|shape| shape.depth)
            .collect();
        assert_eq!(depths, vec![0, 1, 1, 2]);
        assert_eq!(plan.counts().outlines, 4);
    }

    #[test]
    fn blueprint_margin_and_padding_boxes() {
        let xml = r#"
            <FrameLayout android:padding="10dp"
                android:layout_width="match_parent" android:layout_height="match_parent">
              <View android:id="@+id/box" android:layout_width="100dp"
                    android:layout_height="50dp" android:layout_margin="2dp"
                    android:padding="5dp"/>
            </FrameLayout>
        "#;
        let placed = place(&parse_layout(xml), 200, 100);
        let plan = blueprint(&placed, Rect::new(0, 0, 200, 100), Options::default());
        let margin = plan
            .shapes
            .iter()
            .find(|shape| shape.kind == ShapeKind::Margin)
            .expect("margin shape");
        assert_eq!(margin.rect, Rect::new(10, 10, 104, 54));
        let padding = plan
            .shapes
            .iter()
            .find(|shape| shape.kind == ShapeKind::Padding && shape.depth == 1)
            .expect("padding shape");
        assert_eq!(padding.rect, Rect::new(17, 17, 90, 40));
        let outline = plan
            .outlines()
            .find(|shape| shape.text.contains("box"))
            .expect("box outline");
        assert_eq!(outline.rect, Rect::new(12, 12, 100, 50));
    }

    #[test]
    fn blueprint_anchors_resolve_to_parent_and_siblings() {
        let placed = place(&parse_layout(CONSTRAINED), 300, 600);
        let plan = blueprint(&placed, Rect::new(0, 0, 300, 600), Options::default());
        assert_eq!(plan.unresolved_anchors, 0);
        let anchors: Vec<&Shape> = plan.anchors().collect();
        assert_eq!(anchors.len(), 4);
        // Title's top starts at y=16 and anchors to the parent's top edge (0).
        let title_top = anchors
            .iter()
            .find(|shape| shape.text.starts_with("top->top parent"))
            .expect("title top anchor");
        assert_eq!(title_top.from.y, 16);
        assert_eq!(title_top.to.y, 0);
        // Action's top anchors to the title's bottom edge (16 + 40 = 56).
        let action_top = anchors
            .iter()
            .find(|shape| shape.text.starts_with("top->bottom title"))
            .expect("action top anchor");
        assert_eq!(action_top.to.y, 56);
    }

    #[test]
    fn blueprint_anchor_to_missing_view_is_counted_not_drawn() {
        let xml = r#"
            <FrameLayout android:layout_width="match_parent" android:layout_height="match_parent">
              <View android:id="@+id/box"
                  android:layout_width="10dp" android:layout_height="10dp"
                  app:layout_constraintTop_toTopOf="@+id/nowhere"/>
            </FrameLayout>
        "#;
        let placed = place(&parse_layout(xml), 100, 100);
        let plan = blueprint(&placed, Rect::new(0, 0, 100, 100), Options::default());
        assert_eq!(plan.unresolved_anchors, 1);
        assert_eq!(plan.counts().anchors, 0);
    }

    #[test]
    fn blueprint_hit_test_returns_the_topmost_view() {
        let xml = r#"
            <FrameLayout android:layout_width="match_parent" android:layout_height="match_parent">
              <View android:id="@+id/back" android:layout_width="match_parent" android:layout_height="match_parent"/>
              <View android:id="@+id/front" android:layout_width="50dp" android:layout_height="50dp"/>
            </FrameLayout>
        "#;
        let placed = place(&parse_layout(xml), 120, 90);
        let plan = blueprint(&placed, Rect::new(0, 0, 120, 90), Options::default());
        let hit = plan.hit_test(Point::new(10, 10)).expect("hit");
        assert_eq!(hit.text, "View#front");
        let hit = plan.hit_test(Point::new(80, 80)).expect("hit");
        assert_eq!(hit.text, "View#back");
        assert!(plan.hit_test(Point::new(200, 200)).is_none());
    }

    #[test]
    fn blueprint_labels_never_overlap() {
        let placed = place(&parse_layout(REALISTIC), 360, 640);
        let plan = blueprint(&placed, Rect::new(0, 0, 360, 640), Options::default());
        let labels: Vec<Rect> = plan
            .shapes
            .iter()
            .filter(|shape| shape.kind == ShapeKind::Label)
            .map(|shape| shape.rect)
            .collect();
        assert!(!labels.is_empty());
        for (index, first) in labels.iter().enumerate() {
            for second in &labels[index + 1..] {
                assert_eq!(first.intersect(second), None);
            }
        }
    }

    #[test]
    fn options_turn_layers_off() {
        let placed = place(&parse_layout(CONSTRAINED), 300, 600);
        let bare = Options {
            show_margins: false,
            show_padding: false,
            show_constraints: false,
            show_labels: false,
        };
        let plan = blueprint(&placed, Rect::new(0, 0, 300, 600), bare);
        let counts = plan.counts();
        assert_eq!(counts.margins, 0);
        assert_eq!(counts.paddings, 0);
        assert_eq!(counts.anchors, 0);
        assert_eq!(counts.labels, 0);
        assert_eq!(counts.outlines, 3);
    }

    #[test]
    fn depth_color_cycles_through_the_palette() {
        for depth in 0..DEPTH_COLORS {
            assert_eq!(depth_color(depth), depth);
        }
        assert_eq!(depth_color(DEPTH_COLORS), 0);
        assert_eq!(depth_color(DEPTH_COLORS * 3 + 4), 4);
    }

    #[test]
    fn rect_geometry_is_saturating() {
        let rect = Rect::new(10, 20, 30, 40);
        assert_eq!(rect.right(), 40);
        assert_eq!(rect.bottom(), 60);
        assert!(rect.contains(Point::new(10, 20)));
        assert!(!rect.contains(Point::new(40, 60)));
        assert_eq!(
            rect.intersect(&Rect::new(20, 30, 30, 40)),
            Some(Rect::new(20, 30, 20, 30))
        );
        assert_eq!(rect.intersect(&Rect::new(40, 60, 5, 5)), None);
        let huge = Rect::new(u32::MAX - 1, u32::MAX - 1, 10, 10);
        assert_eq!(huge.right(), u32::MAX);
        assert_eq!(huge.bottom(), u32::MAX);
    }

    #[test]
    fn malformed_xml_never_panics() {
        let samples = [
            "",
            "<",
            "<>",
            "</LinearLayout>",
            "<LinearLayout",
            "<LinearLayout android:text='unterminated>",
            "<FrameLayout><TextView></FrameLayout>",
            "not xml at all",
            "<LinearLayout><LinearLayout><LinearLayout></LinearLayout>",
            "<?xml version=\"1.0\"?><!-- only a comment -->",
            "<a b=c d='e' f=\"g><h\"/>",
            "<!-- unterminated",
            "<TextView android:text=\"caf\u{e9} \u{1f600}\"/>",
            "<View app:layout_constraintTop_toTopOf=\"\"/>",
            "<View app:layout_constraint_to=\"parent\"/>",
            "<View android:layout_margin=\"match_parent\"/>",
        ];
        for sample in samples {
            let root = parse_layout(sample);
            let placed = place(&root, 50, 50);
            let plan = blueprint(&placed, Rect::new(0, 0, 50, 50), Options::default());
            // The plan is allowed to be empty (a Gone or empty root), but
            // building it must never panic.
            let _ = plan.counts();
            let _ = plan.hit_test(Point::new(1, 1));
        }
    }

    #[test]
    fn deep_nesting_is_capped() {
        let deep = format!(
            "{}{}",
            "<FrameLayout>".repeat(100),
            "</FrameLayout>".repeat(100)
        );
        let placed = place(&parse_layout(&deep), 100, 100);
        assert_eq!(placed.len(), MAX_DEPTH + 1);
        let plan = blueprint(&placed, Rect::new(0, 0, 100, 100), Options::default());
        assert_eq!(plan.counts().outlines, MAX_DEPTH + 1);
    }

    #[test]
    fn empty_document_yields_a_generic_root() {
        let root = parse_layout("");
        assert_eq!(root.tag, "root");
        assert_eq!(root.children.len(), 0);
        let placed = place(&root, 10, 10);
        assert_eq!(placed.len(), 1);
        assert_eq!(placed[0].bounds, Rect::new(0, 0, 10, 10));
    }
}
