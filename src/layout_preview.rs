//! Mobile-style layout preview: read an Android layout XML subset and flatten
//! it into placed boxes on a virtual screen, no emulator required.
//!
//! The XML reader is deliberately tolerant (single or double quotes, comments,
//! declarations, self-closing tags, unclosed tags) because layout files are
//! often hand-edited while the preview is open. The box model applies
//! padding, margin, match/wrap/fixed sizes, LinearLayout weights, gravity and
//! linear or stacked (frame-like) placement. Weighted children split the space
//! left after unweighted ones; gravity shifts a child inside the content box.
//! Density is ignored - `dp`, `dip` and `px` all mean one preview pixel - so
//! this is a structural preview, not a pixel-perfect port of the platform's
//! measure/layout passes.
//!
//! All arithmetic is saturating `u32`: XML input is untrusted and a preview
//! helper must never panic.

/// Recursion cap shared by parsing and layout.
const MAX_DEPTH: usize = 32;

/// How a view asks to be sized by its parent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dimension {
    /// Fill the space the parent offers (`match_parent` / `fill_parent`).
    MatchParent,
    /// Ask for the content size, clamped to the space offered.
    WrapContent,
    /// Ask for an exact size in preview pixels.
    Fixed(u32),
}

/// Parse an Android dimension string, returning `fallback` when unsure.
///
/// `dp`, `dip` and `px` all map to the same number because the preview canvas
/// is already measured in pixels. A bare number is accepted too: hand-written
/// snippets often omit the unit.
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
    /// No orientation was given: containers fall back to stacked placement.
    Unknown,
}

/// How a parent aligns a child inside the space that is left over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gravity {
    /// Top/left edge of the content box.
    Start,
    /// Centered in the content box.
    Center,
    /// Bottom/right edge of the content box.
    End,
}

/// One parsed view: a tag plus the Android attributes the preview understands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViewNode {
    pub tag: String,
    pub id: Option<String>,
    pub width: Dimension,
    pub height: Dimension,
    pub orientation: Orientation,
    pub text: Option<String>,
    pub padding: u32,
    pub margin: u32,
    /// `android:layout_weight` in thousandths (`1.5` becomes `1500`).
    pub weight: u32,
    /// `android:gravity`: how this view aligns its own children.
    pub gravity: Gravity,
    /// `android:layout_gravity`: how this view is aligned by its parent.
    pub layout_gravity: Option<Gravity>,
    pub children: Vec<ViewNode>,
}

/// A node with every optional attribute unset.
fn blank_node(tag: &str) -> ViewNode {
    ViewNode {
        tag: tag.to_string(),
        id: None,
        width: Dimension::WrapContent,
        height: Dimension::WrapContent,
        orientation: Orientation::Unknown,
        text: None,
        padding: 0,
        margin: 0,
        weight: 0,
        gravity: Gravity::Start,
        layout_gravity: None,
        children: Vec::new(),
    }
}

/// Parse an Android layout XML subset into a [`ViewNode`] tree.
///
/// The parser accepts malformed input instead of rejecting it: attributes may
/// be single or double quoted (or unquoted), tags may be self-closing or left
/// unclosed, and stray text or closing tags are ignored. Unknown elements and
/// attributes are kept as generic nodes or ignored. The first root element
/// wins; an empty document yields a generic `root` node.
pub fn parse_layout(xml: &str) -> ViewNode {
    match parse_elements(xml).first() {
        Some(element) => view_node(element, 0),
        None => blank_node("root"),
    }
}

/// Map one parsed element (and its children, within the depth cap) to a view.
fn view_node(element: &Element, depth: usize) -> ViewNode {
    let mut node = blank_node(&element.tag);
    for (key, value) in &element.attributes {
        match key.as_str() {
            "android:layout_width" => {
                node.width = parse_dimension(value, Dimension::WrapContent)
            }
            "android:layout_height" => {
                node.height = parse_dimension(value, Dimension::WrapContent)
            }
            "android:orientation" => node.orientation = parse_orientation(value),
            "android:id" => {
                let id = strip_id_prefix(value);
                // An id that is only a prefix carries no name; treat it as absent.
                if !id.is_empty() {
                    node.id = Some(id.to_string());
                }
            }
            "android:text" => node.text = Some(value.clone()),
            "android:padding" => node.padding = parse_size(value),
            "android:layout_margin" => node.margin = parse_size(value),
            "android:layout_weight" => node.weight = parse_weight(value),
            "android:gravity" => node.gravity = parse_gravity(value),
            "android:layout_gravity" => node.layout_gravity = Some(parse_gravity(value)),
            _ => {}
        }
    }
    // Android's LinearLayout defaults to horizontal when orientation is omitted.
    if node.orientation == Orientation::Unknown && node.tag.eq_ignore_ascii_case("LinearLayout") {
        node.orientation = Orientation::Horizontal;
    }
    if depth < MAX_DEPTH {
        node.children = element
            .children
            .iter()
            .map(|child| view_node(child, depth + 1))
            .collect();
    }
    node
}

fn parse_orientation(value: &str) -> Orientation {
    match value.trim().to_ascii_lowercase().as_str() {
        "horizontal" => Orientation::Horizontal,
        "vertical" => Orientation::Vertical,
        _ => Orientation::Unknown,
    }
}

/// Parse `android:layout_weight` into thousandths so the tree stays `Eq`.
///
/// Negative, non-finite or unreadable weights collapse to zero (unweighted).
fn parse_weight(value: &str) -> u32 {
    match value.trim().parse::<f32>() {
        Ok(weight) if weight.is_finite() && weight > 0.0 => {
            let scaled = (weight * 1000.0).round();
            // Float-to-int casts saturate, but NaN was filtered above.
            scaled as u32
        }
        _ => 0,
    }
}

/// Map an Android gravity value onto the preview's three-way alignment.
///
/// Compound values are accepted: `center` wins over everything, then `end`,
/// `right` and `bottom` collapse to [`Gravity::End`], anything else is start.
fn parse_gravity(value: &str) -> Gravity {
    let mut gravity = Gravity::Start;
    for token in value
        .trim()
        .to_ascii_lowercase()
        .split(|c: char| c == '|' || c.is_whitespace())
        .filter(|token| !token.is_empty())
    {
        if token.contains("center") {
            return Gravity::Center;
        }
        if token == "end" || token == "right" || token == "bottom" {
            gravity = Gravity::End;
        }
    }
    gravity
}

/// Turn `@+id/name` (or `@id/name`) into `name`; other values pass through.
fn strip_id_prefix(value: &str) -> &str {
    let value = value.trim();
    value
        .strip_prefix("@+id/")
        .or_else(|| value.strip_prefix("@id/"))
        .unwrap_or(value)
}

/// Padding and margin are plain pixel counts; `match_parent` and friends are
/// meaningless there, so they collapse to zero.
fn parse_size(value: &str) -> u32 {
    match parse_dimension(value, Dimension::Fixed(0)) {
        Dimension::Fixed(size) => size,
        _ => 0,
    }
}

// ---------------------------------------------------------------------------
// Tolerant XML subset reader
// ---------------------------------------------------------------------------

/// One raw XML element before it is mapped to a [`ViewNode`].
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
            // Comments carry no layout information.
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
            // Doctype or similar declaration.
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
                        // `<>` or similar noise: skip it and keep scanning.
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
/// left open above it. A stray closing tag with no match is ignored.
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

/// Find the `>` that ends the opening tag starting at byte 0, skipping quoted
/// attribute values that may themselves contain `>`.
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
/// Byte scanning is safe because it only ever stops on ASCII bytes, which are
/// always char boundaries, so the slices below cannot split a UTF-8 character.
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
                    position += 1; // consume the closing quote
                }
                if !key.is_empty() {
                    attributes.push((key.to_string(), value.to_string()));
                }
            } else {
                // Unquoted value: everything up to the next whitespace.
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
// Box model
// ---------------------------------------------------------------------------

/// A placed box in screen coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

/// One flattened node with its label and box.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Placed {
    pub label: String,
    pub rect: Rect,
}

/// Flatten `root` into placed boxes on a screen of the given size.
///
/// Order is depth-first: a node appears before its children. The root always
/// gets the whole screen; every other node is measured inside the space its
/// parent offers, so `match_parent` fills that space, `fixed` is clamped to
/// it, and `wrap_content` asks for the content size, clamped the same way.
pub fn layout(root: &ViewNode, screen_width: u32, screen_height: u32) -> Vec<Placed> {
    let mut placed = Vec::new();
    placed.push(Placed {
        label: label(root),
        rect: Rect {
            x: 0,
            y: 0,
            width: screen_width,
            height: screen_height,
        },
    });
    place_children(root, 0, 0, screen_width, screen_height, 0, &mut placed);
    placed
}

/// `tag#id`, or just `tag` when the view has no id.
fn label(node: &ViewNode) -> String {
    match &node.id {
        Some(id) if !id.is_empty() => format!("{}#{}", node.tag, id),
        _ => node.tag.clone(),
    }
}

/// Emit an already measured box and lay out its children inside it.
fn emit(
    node: &ViewNode,
    x: u32,
    y: u32,
    width: u32,
    height: u32,
    depth: usize,
    placed: &mut Vec<Placed>,
) {
    placed.push(Placed {
        label: label(node),
        rect: Rect {
            x,
            y,
            width,
            height,
        },
    });
    place_children(node, x, y, width, height, depth, placed);
}

/// Lay out the children of `node` inside its already resolved box.
fn place_children(
    node: &ViewNode,
    x: u32,
    y: u32,
    width: u32,
    height: u32,
    depth: usize,
    placed: &mut Vec<Placed>,
) {
    if node.children.is_empty() || depth >= MAX_DEPTH {
        return;
    }
    let padding = node.padding;
    let content_x = x.saturating_add(padding);
    let content_y = y.saturating_add(padding);
    let content_width = width.saturating_sub(padding.saturating_mul(2));
    let content_height = height.saturating_sub(padding.saturating_mul(2));
    match node.orientation {
        Orientation::Vertical => place_linear(
            node,
            content_x,
            content_y,
            content_width,
            content_height,
            depth,
            placed,
            true,
        ),
        Orientation::Horizontal => place_linear(
            node,
            content_x,
            content_y,
            content_width,
            content_height,
            depth,
            placed,
            false,
        ),
        // FrameLayout / ConstraintLayout approximation: every child gets the
        // same content box, so match_parent children overlap fully.
        Orientation::Unknown => place_stacked(
            node,
            content_x,
            content_y,
            content_width,
            content_height,
            depth,
            placed,
        ),
    }
}

/// Shift inside `free` pixels according to a gravity.
fn gravity_offset(gravity: Gravity, free: u32) -> u32 {
    match gravity {
        Gravity::Start => 0,
        Gravity::Center => free / 2,
        Gravity::End => free,
    }
}

/// Place children in a linear stack, honouring weights and gravity.
fn place_linear(
    node: &ViewNode,
    content_x: u32,
    content_y: u32,
    content_width: u32,
    content_height: u32,
    depth: usize,
    placed: &mut Vec<Placed>,
    vertical: bool,
) {
    if node.children.iter().any(|child| child.weight > 0) {
        place_weighted(
            node,
            content_x,
            content_y,
            content_width,
            content_height,
            depth,
            placed,
            vertical,
        );
        return;
    }
    let mut cursor = 0u32;
    for child in &node.children {
        let margin = child.margin;
        let outer = margin.saturating_mul(2);
        let available_width = if vertical {
            content_width.saturating_sub(outer)
        } else {
            content_width.saturating_sub(cursor).saturating_sub(outer)
        };
        let available_height = if vertical {
            content_height.saturating_sub(cursor).saturating_sub(outer)
        } else {
            content_height.saturating_sub(outer)
        };
        let (child_width, child_height) =
            measure(child, available_width, available_height, depth + 1);
        let gravity = child.layout_gravity.unwrap_or(node.gravity);
        let (child_x, child_y) = if vertical {
            let free = content_width
                .saturating_sub(outer)
                .saturating_sub(child_width);
            (
                content_x
                    .saturating_add(margin)
                    .saturating_add(gravity_offset(gravity, free)),
                content_y.saturating_add(cursor).saturating_add(margin),
            )
        } else {
            let free = content_height
                .saturating_sub(outer)
                .saturating_sub(child_height);
            (
                content_x.saturating_add(cursor).saturating_add(margin),
                content_y
                    .saturating_add(margin)
                    .saturating_add(gravity_offset(gravity, free)),
            )
        };
        emit(
            child,
            child_x,
            child_y,
            child_width,
            child_height,
            depth + 1,
            placed,
        );
        cursor = if vertical {
            cursor.saturating_add(outer).saturating_add(child_height)
        } else {
            cursor.saturating_add(outer).saturating_add(child_width)
        };
    }
}

/// Distribute the main-axis space left by unweighted children proportionally
/// to `android:layout_weight`.
///
/// Weighted children are sized like `0dp` children: they take their share of
/// the leftover space instead of their declared main-axis dimension. The last
/// weighted child absorbs the rounding remainder so the shares always add up.
fn place_weighted(
    node: &ViewNode,
    content_x: u32,
    content_y: u32,
    content_width: u32,
    content_height: u32,
    depth: usize,
    placed: &mut Vec<Placed>,
    vertical: bool,
) {
    let content_main = if vertical {
        content_height
    } else {
        content_width
    };
    let content_cross = if vertical {
        content_width
    } else {
        content_height
    };
    let total_margin = node.children.iter().fold(0u32, |total, child| {
        total.saturating_add(child.margin.saturating_mul(2))
    });
    let total_weight = node
        .children
        .iter()
        .fold(0u32, |total, child| total.saturating_add(child.weight));
    let base = content_main.saturating_sub(total_margin);
    let mut sizes: Vec<(u32, u32)> = Vec::with_capacity(node.children.len());
    let mut consumed = 0u32;
    for child in &node.children {
        if child.weight > 0 {
            sizes.push((0, 0));
            continue;
        }
        let outer = child.margin.saturating_mul(2);
        let available_main = base.saturating_sub(consumed);
        let available_cross = content_cross.saturating_sub(outer);
        let (width, height) = if vertical {
            measure(child, available_cross, available_main, depth + 1)
        } else {
            measure(child, available_main, available_cross, depth + 1)
        };
        consumed = consumed.saturating_add(if vertical { height } else { width });
        sizes.push((width, height));
    }
    let remaining = base.saturating_sub(consumed);
    let weighted: Vec<usize> = node
        .children
        .iter()
        .enumerate()
        .filter(|(_, child)| child.weight > 0)
        .map(|(index, _)| index)
        .collect();
    let mut distributed = 0u32;
    for (position, &index) in weighted.iter().enumerate() {
        let child = &node.children[index];
        let share = if position + 1 == weighted.len() {
            remaining.saturating_sub(distributed)
        } else {
            // `remaining * weight` fits in u64 because both factors are u32.
            let numerator = u64::from(remaining).saturating_mul(u64::from(child.weight));
            u32::try_from(numerator / u64::from(total_weight)).unwrap_or(u32::MAX)
        };
        distributed = distributed.saturating_add(share);
        let available_cross = content_cross.saturating_sub(child.margin.saturating_mul(2));
        sizes[index] = if vertical {
            let (width, _) = measure(child, available_cross, share, depth + 1);
            (width, share)
        } else {
            let (_, height) = measure(child, share, available_cross, depth + 1);
            (share, height)
        };
    }
    let mut cursor = 0u32;
    for (child, (child_width, child_height)) in node.children.iter().zip(sizes) {
        let margin = child.margin;
        let outer = margin.saturating_mul(2);
        let gravity = child.layout_gravity.unwrap_or(node.gravity);
        let (child_x, child_y) = if vertical {
            let free = content_width
                .saturating_sub(outer)
                .saturating_sub(child_width);
            (
                content_x
                    .saturating_add(margin)
                    .saturating_add(gravity_offset(gravity, free)),
                content_y.saturating_add(cursor).saturating_add(margin),
            )
        } else {
            let free = content_height
                .saturating_sub(outer)
                .saturating_sub(child_height);
            (
                content_x.saturating_add(cursor).saturating_add(margin),
                content_y
                    .saturating_add(margin)
                    .saturating_add(gravity_offset(gravity, free)),
            )
        };
        emit(
            child,
            child_x,
            child_y,
            child_width,
            child_height,
            depth + 1,
            placed,
        );
        cursor = if vertical {
            cursor.saturating_add(outer).saturating_add(child_height)
        } else {
            cursor.saturating_add(outer).saturating_add(child_width)
        };
    }
}

/// Stack children at the same origin (FrameLayout-like), honouring gravity.
fn place_stacked(
    node: &ViewNode,
    content_x: u32,
    content_y: u32,
    content_width: u32,
    content_height: u32,
    depth: usize,
    placed: &mut Vec<Placed>,
) {
    for child in &node.children {
        let margin = child.margin;
        let outer = margin.saturating_mul(2);
        let available_width = content_width.saturating_sub(outer);
        let available_height = content_height.saturating_sub(outer);
        let (child_width, child_height) =
            measure(child, available_width, available_height, depth + 1);
        let gravity = child.layout_gravity.unwrap_or(node.gravity);
        let free_x = available_width.saturating_sub(child_width);
        let free_y = available_height.saturating_sub(child_height);
        let child_x = content_x
            .saturating_add(margin)
            .saturating_add(gravity_offset(gravity, free_x));
        let child_y = content_y
            .saturating_add(margin)
            .saturating_add(gravity_offset(gravity, free_y));
        emit(
            child,
            child_x,
            child_y,
            child_width,
            child_height,
            depth + 1,
            placed,
        );
    }
}

/// Resolve a node's size inside `max_width` x `max_height` without emitting.
fn measure(node: &ViewNode, max_width: u32, max_height: u32, depth: usize) -> (u32, u32) {
    let padding = node.padding;
    let content_max_width = max_width.saturating_sub(padding.saturating_mul(2));
    let content_max_height = max_height.saturating_sub(padding.saturating_mul(2));
    let (intrinsic_width, intrinsic_height) = if node.children.is_empty() {
        text_extent(node)
    } else if depth >= MAX_DEPTH {
        (0, 0)
    } else {
        children_extent(node, content_max_width, content_max_height, depth)
    };
    let intrinsic_width = intrinsic_width.saturating_add(padding.saturating_mul(2));
    let intrinsic_height = intrinsic_height.saturating_add(padding.saturating_mul(2));
    (
        resolve_dimension(node.width, max_width, intrinsic_width),
        resolve_dimension(node.height, max_height, intrinsic_height),
    )
}

/// Intrinsic size of a container's children, margins included.
fn children_extent(
    node: &ViewNode,
    content_max_width: u32,
    content_max_height: u32,
    depth: usize,
) -> (u32, u32) {
    match node.orientation {
        Orientation::Vertical => {
            let mut total_height = 0u32;
            let mut widest = 0u32;
            for child in &node.children {
                let outer = child.margin.saturating_mul(2);
                let available_width = content_max_width.saturating_sub(outer);
                let available_height = content_max_height
                    .saturating_sub(total_height)
                    .saturating_sub(outer);
                let (width, height) = measure(child, available_width, available_height, depth + 1);
                widest = widest.max(width.saturating_add(outer));
                total_height = total_height.saturating_add(height).saturating_add(outer);
            }
            (widest, total_height)
        }
        Orientation::Horizontal => {
            let mut total_width = 0u32;
            let mut tallest = 0u32;
            for child in &node.children {
                let outer = child.margin.saturating_mul(2);
                let available_width = content_max_width
                    .saturating_sub(total_width)
                    .saturating_sub(outer);
                let available_height = content_max_height.saturating_sub(outer);
                let (width, height) = measure(child, available_width, available_height, depth + 1);
                tallest = tallest.max(height.saturating_add(outer));
                total_width = total_width.saturating_add(width).saturating_add(outer);
            }
            (total_width, tallest)
        }
        Orientation::Unknown => {
            let mut widest = 0u32;
            let mut tallest = 0u32;
            for child in &node.children {
                let outer = child.margin.saturating_mul(2);
                let available_width = content_max_width.saturating_sub(outer);
                let available_height = content_max_height.saturating_sub(outer);
                let (width, height) = measure(child, available_width, available_height, depth + 1);
                widest = widest.max(width.saturating_add(outer));
                tallest = tallest.max(height.saturating_add(outer));
            }
            (widest, tallest)
        }
    }
}

/// Apply a declared dimension to the space offered and the content size.
fn resolve_dimension(dimension: Dimension, available: u32, intrinsic: u32) -> u32 {
    match dimension {
        Dimension::MatchParent => available,
        Dimension::WrapContent => intrinsic.min(available),
        Dimension::Fixed(value) => value.min(available),
    }
}

/// Text leaves are estimated, not shaped: 7 px per character, 18 px tall.
fn text_extent(node: &ViewNode) -> (u32, u32) {
    match &node.text {
        Some(text) if !text.is_empty() => {
            // `count` is a usize; the cast must not trap on absurd input.
            let chars = u32::try_from(text.chars().count()).unwrap_or(u32::MAX);
            (chars.saturating_mul(7), 18)
        }
        _ => (0, 0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect_of(placed: &[Placed], label: &str) -> Rect {
        placed
            .iter()
            .find(|item| item.label == label)
            .unwrap_or_else(|| panic!("missing placed label {label}"))
            .rect
    }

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
            parse_dimension(" 16dp ", Dimension::WrapContent),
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
    }

    #[test]
    fn parse_layout_reads_attributes_and_ids() {
        let xml = r##"
            <?xml version="1.0" encoding="utf-8"?>
            <LinearLayout xmlns:android="http://schemas.android.com/apk/res/android"
                android:id="@+id/screen"
                android:layout_width="match_parent"
                android:layout_height="match_parent"
                android:orientation="vertical"
                android:padding="8dp">
              <!-- a comment -->
              <TextView
                  android:id='@+id/title'
                  android:text='Hello'
                  android:layout_width="wrap_content"
                  android:layout_height="wrap_content"/>
              <com.example.CustomView
                  android:layout_width="24px"
                  android:layout_height="12dip"
                  android:layout_margin="4dp"/>
            </LinearLayout>
        "##;
        let root = parse_layout(xml);
        assert_eq!(root.tag, "LinearLayout");
        assert_eq!(root.id.as_deref(), Some("screen"));
        assert_eq!(root.width, Dimension::MatchParent);
        assert_eq!(root.height, Dimension::MatchParent);
        assert_eq!(root.orientation, Orientation::Vertical);
        assert_eq!(root.padding, 8);
        assert_eq!(root.children.len(), 2);
        let title = &root.children[0];
        assert_eq!(title.tag, "TextView");
        assert_eq!(title.id.as_deref(), Some("title"));
        assert_eq!(title.text.as_deref(), Some("Hello"));
        let custom = &root.children[1];
        assert_eq!(custom.tag, "com.example.CustomView");
        assert_eq!(custom.width, Dimension::Fixed(24));
        assert_eq!(custom.height, Dimension::Fixed(12));
        assert_eq!(custom.margin, 4);
    }

    #[test]
    fn vertical_linear_layout_stacks_match_wrap_and_fixed() {
        let xml = r#"
            <LinearLayout
                android:orientation="vertical"
                android:layout_width="match_parent"
                android:layout_height="match_parent">
              <TextView android:text="Hi"
                  android:layout_width="wrap_content"
                  android:layout_height="wrap_content"/>
              <Button
                  android:layout_width="match_parent"
                  android:layout_height="48dp"/>
            </LinearLayout>
        "#;
        let placed = layout(&parse_layout(xml), 100, 200);
        assert_eq!(placed.len(), 3);
        assert_eq!(
            rect_of(&placed, "LinearLayout"),
            Rect { x: 0, y: 0, width: 100, height: 200 }
        );
        // "Hi" = 2 chars * 7 px, one text line tall.
        assert_eq!(
            rect_of(&placed, "TextView"),
            Rect { x: 0, y: 0, width: 14, height: 18 }
        );
        assert_eq!(
            rect_of(&placed, "Button"),
            Rect { x: 0, y: 18, width: 100, height: 48 }
        );
    }

    #[test]
    fn horizontal_linear_layout_stacks_on_x() {
        let xml = r#"
            <LinearLayout
                android:orientation="horizontal"
                android:layout_width="match_parent"
                android:layout_height="match_parent">
              <View android:layout_width="30dp" android:layout_height="match_parent"/>
              <TextView android:text="abc"
                  android:layout_width="wrap_content"
                  android:layout_height="10dp"/>
            </LinearLayout>
        "#;
        let placed = layout(&parse_layout(xml), 200, 100);
        assert_eq!(
            rect_of(&placed, "View"),
            Rect { x: 0, y: 0, width: 30, height: 100 }
        );
        assert_eq!(
            rect_of(&placed, "TextView"),
            Rect { x: 30, y: 0, width: 21, height: 10 }
        );
    }

    #[test]
    fn nested_layouts_place_children_inside_parents() {
        let xml = r#"
            <LinearLayout
                android:orientation="vertical"
                android:layout_width="match_parent"
                android:layout_height="match_parent">
              <FrameLayout android:id="@+id/card"
                  android:layout_width="match_parent"
                  android:layout_height="100dp"
                  android:padding="10dp">
                <TextView android:text="ok"
                    android:layout_width="match_parent"
                    android:layout_height="match_parent"/>
              </FrameLayout>
            </LinearLayout>
        "#;
        let placed = layout(&parse_layout(xml), 200, 300);
        assert_eq!(
            rect_of(&placed, "FrameLayout#card"),
            Rect { x: 0, y: 0, width: 200, height: 100 }
        );
        // Match-parent child fills the card's content box.
        assert_eq!(
            rect_of(&placed, "TextView"),
            Rect { x: 10, y: 10, width: 180, height: 80 }
        );
    }

    #[test]
    fn frame_layout_stacks_children_at_the_same_origin() {
        let xml = r#"
            <FrameLayout
                android:layout_width="match_parent"
                android:layout_height="match_parent">
              <View android:id="@+id/back"
                  android:layout_width="match_parent"
                  android:layout_height="match_parent"/>
              <View android:id="@+id/front"
                  android:layout_width="50dp"
                  android:layout_height="50dp"/>
            </FrameLayout>
        "#;
        let placed = layout(&parse_layout(xml), 120, 90);
        assert_eq!(
            rect_of(&placed, "View#back"),
            Rect { x: 0, y: 0, width: 120, height: 90 }
        );
        assert_eq!(
            rect_of(&placed, "View#front"),
            Rect { x: 0, y: 0, width: 50, height: 50 }
        );
    }

    #[test]
    fn padding_and_margin_shift_children() {
        let xml = r#"
            <LinearLayout
                android:orientation="vertical"
                android:layout_width="match_parent"
                android:layout_height="match_parent"
                android:padding="10dp">
              <View android:id="@+id/first"
                  android:layout_width="match_parent"
                  android:layout_height="20dp"
                  android:layout_margin="5dp"/>
              <View android:id="@+id/second"
                  android:layout_width="match_parent"
                  android:layout_height="20dp"/>
            </LinearLayout>
        "#;
        let placed = layout(&parse_layout(xml), 100, 200);
        // Content origin (10, 10); the margin insets the first child on all sides.
        assert_eq!(
            rect_of(&placed, "View#first"),
            Rect { x: 15, y: 15, width: 70, height: 20 }
        );
        // Cursor after the first child: 5 + 20 + 5 = 30.
        assert_eq!(
            rect_of(&placed, "View#second"),
            Rect { x: 10, y: 40, width: 80, height: 20 }
        );
    }

    #[test]
    fn text_leaf_uses_character_estimate() {
        let xml = r#"
            <FrameLayout
                android:layout_width="match_parent"
                android:layout_height="match_parent">
              <TextView android:text="abcd" android:padding="3dp"
                  android:layout_width="wrap_content"
                  android:layout_height="wrap_content"/>
            </FrameLayout>
        "#;
        let placed = layout(&parse_layout(xml), 100, 100);
        // 4 chars * 7 px and 18 px tall, plus 3 px padding on every side.
        assert_eq!(
            rect_of(&placed, "TextView"),
            Rect { x: 0, y: 0, width: 34, height: 24 }
        );
    }

    #[test]
    fn wrap_content_is_clamped_to_available_space() {
        let xml = r#"
            <FrameLayout
                android:layout_width="match_parent"
                android:layout_height="match_parent">
              <TextView android:text="0123456789"
                  android:layout_width="wrap_content"
                  android:layout_height="wrap_content"/>
            </FrameLayout>
        "#;
        // 10 chars request 70x18; the 40x10 screen clamps both axes.
        let placed = layout(&parse_layout(xml), 40, 10);
        assert_eq!(
            rect_of(&placed, "TextView"),
            Rect { x: 0, y: 0, width: 40, height: 10 }
        );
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
        ];
        for sample in samples {
            let root = parse_layout(sample);
            let placed = layout(&root, 50, 50);
            assert!(!placed.is_empty());
        }
    }

    #[test]
    fn deep_nesting_is_capped() {
        let deep = format!(
            "{}{}",
            "<FrameLayout>".repeat(100),
            "</FrameLayout>".repeat(100)
        );
        let placed = layout(&parse_layout(&deep), 100, 100);
        assert_eq!(placed.len(), MAX_DEPTH + 1);
    }

    #[test]
    fn layout_stops_at_the_depth_limit_for_hand_built_trees() {
        let mut root = blank_node("leaf");
        for _ in 0..100 {
            let mut parent = blank_node("wrap");
            parent.children.push(root);
            root = parent;
        }
        let placed = layout(&root, 10, 10);
        assert_eq!(placed.len(), MAX_DEPTH + 1);
    }

    #[test]
    fn match_parent_child_fills_content_box() {
        let xml = r#"
            <FrameLayout
                android:layout_width="match_parent"
                android:layout_height="match_parent"
                android:padding="12dp">
              <View android:id="@+id/fill"
                  android:layout_width="match_parent"
                  android:layout_height="match_parent"/>
            </FrameLayout>
        "#;
        let placed = layout(&parse_layout(xml), 100, 80);
        assert_eq!(
            rect_of(&placed, "View#fill"),
            Rect { x: 12, y: 12, width: 76, height: 56 }
        );
    }

    #[test]
    fn wrap_content_container_measures_children() {
        let xml = r#"
            <FrameLayout
                android:layout_width="match_parent"
                android:layout_height="match_parent">
              <LinearLayout android:id="@+id/row"
                  android:orientation="horizontal"
                  android:layout_width="wrap_content"
                  android:layout_height="wrap_content"
                  android:padding="5dp">
                <View android:id="@+id/a"
                    android:layout_width="30dp"
                    android:layout_height="10dp"/>
                <View android:id="@+id/b"
                    android:layout_width="20dp"
                    android:layout_height="14dp"
                    android:layout_margin="3dp"/>
              </LinearLayout>
            </FrameLayout>
        "#;
        let placed = layout(&parse_layout(xml), 200, 300);
        // Width: 30 + 20 + 2*3 margin + 2*5 padding = 66.
        // Height: tallest child 14 + 2*3 margin + 2*5 padding = 30.
        assert_eq!(
            rect_of(&placed, "LinearLayout#row"),
            Rect { x: 0, y: 0, width: 66, height: 30 }
        );
        assert_eq!(
            rect_of(&placed, "View#a"),
            Rect { x: 5, y: 5, width: 30, height: 10 }
        );
        assert_eq!(
            rect_of(&placed, "View#b"),
            Rect { x: 38, y: 8, width: 20, height: 14 }
        );
    }

    #[test]
    fn padding_insets_fixed_child() {
        let xml = r#"
            <FrameLayout
                android:layout_width="match_parent"
                android:layout_height="match_parent"
                android:padding="9dp">
              <View android:id="@+id/box"
                  android:layout_width="20dp"
                  android:layout_height="20dp"/>
            </FrameLayout>
        "#;
        let placed = layout(&parse_layout(xml), 100, 100);
        assert_eq!(
            rect_of(&placed, "View#box"),
            Rect { x: 9, y: 9, width: 20, height: 20 }
        );
    }

    #[test]
    fn linear_weights_split_leftover_space() {
        let xml = r#"
            <LinearLayout
                android:orientation="horizontal"
                android:layout_width="match_parent"
                android:layout_height="match_parent">
              <View android:id="@+id/one"
                  android:layout_width="0dp"
                  android:layout_height="match_parent"
                  android:layout_weight="1"/>
              <View android:id="@+id/three"
                  android:layout_width="0dp"
                  android:layout_height="match_parent"
                  android:layout_weight="3"/>
            </LinearLayout>
        "#;
        let placed = layout(&parse_layout(xml), 100, 40);
        assert_eq!(
            rect_of(&placed, "View#one"),
            Rect { x: 0, y: 0, width: 25, height: 40 }
        );
        assert_eq!(
            rect_of(&placed, "View#three"),
            Rect { x: 25, y: 0, width: 75, height: 40 }
        );
    }

    #[test]
    fn weights_respect_margins_and_fixed_siblings() {
        let xml = r#"
            <LinearLayout
                android:orientation="horizontal"
                android:layout_width="match_parent"
                android:layout_height="match_parent">
              <View android:id="@+id/fixed"
                  android:layout_width="20dp"
                  android:layout_height="10dp"/>
              <View android:id="@+id/one"
                  android:layout_width="0dp"
                  android:layout_height="10dp"
                  android:layout_weight="1"
                  android:layout_margin="5dp"/>
              <View android:id="@+id/two"
                  android:layout_width="0dp"
                  android:layout_height="10dp"
                  android:layout_weight="1"/>
            </LinearLayout>
        "#;
        let placed = layout(&parse_layout(xml), 100, 40);
        // Base = 100 - 10 margin = 90; fixed takes 20; the rest splits 35/35.
        assert_eq!(
            rect_of(&placed, "View#fixed"),
            Rect { x: 0, y: 0, width: 20, height: 10 }
        );
        assert_eq!(
            rect_of(&placed, "View#one"),
            Rect { x: 25, y: 5, width: 35, height: 10 }
        );
        assert_eq!(
            rect_of(&placed, "View#two"),
            Rect { x: 65, y: 0, width: 35, height: 10 }
        );
    }

    #[test]
    fn gravity_centers_and_ends_children() {
        let centered_xml = r#"
            <FrameLayout
                android:layout_width="match_parent"
                android:layout_height="match_parent"
                android:gravity="center">
              <View android:id="@+id/centered"
                  android:layout_width="40dp"
                  android:layout_height="20dp"/>
            </FrameLayout>
        "#;
        let placed = layout(&parse_layout(centered_xml), 100, 100);
        assert_eq!(
            rect_of(&placed, "View#centered"),
            Rect { x: 30, y: 40, width: 40, height: 20 }
        );

        let ended_xml = r#"
            <LinearLayout
                android:orientation="vertical"
                android:layout_width="match_parent"
                android:layout_height="match_parent"
                android:gravity="end">
              <View android:id="@+id/right"
                  android:layout_width="30dp"
                  android:layout_height="10dp"/>
            </LinearLayout>
        "#;
        let placed = layout(&parse_layout(ended_xml), 100, 100);
        assert_eq!(
            rect_of(&placed, "View#right"),
            Rect { x: 70, y: 0, width: 30, height: 10 }
        );
    }

    #[test]
    fn nested_layout_measures_inside_padding() {
        let xml = r#"
            <FrameLayout
                android:layout_width="match_parent"
                android:layout_height="match_parent"
                android:padding="10dp">
              <LinearLayout android:id="@+id/column"
                  android:orientation="vertical"
                  android:layout_width="match_parent"
                  android:layout_height="wrap_content">
                <View android:id="@+id/top"
                    android:layout_width="match_parent"
                    android:layout_height="20dp"/>
                <View android:id="@+id/bottom"
                    android:layout_width="match_parent"
                    android:layout_height="30dp"/>
              </LinearLayout>
            </FrameLayout>
        "#;
        let placed = layout(&parse_layout(xml), 200, 300);
        assert_eq!(
            rect_of(&placed, "LinearLayout#column"),
            Rect { x: 10, y: 10, width: 180, height: 50 }
        );
        assert_eq!(
            rect_of(&placed, "View#top"),
            Rect { x: 10, y: 10, width: 180, height: 20 }
        );
        assert_eq!(
            rect_of(&placed, "View#bottom"),
            Rect { x: 10, y: 30, width: 180, height: 30 }
        );
    }

    #[test]
    fn weight_and_gravity_attributes_are_parsed() {
        let xml = r#"
            <LinearLayout
                android:orientation="vertical"
                android:gravity="center"
                android:layout_width="match_parent"
                android:layout_height="match_parent">
              <View android:layout_weight="1.5"
                  android:layout_gravity="end"
                  android:layout_width="0dp"
                  android:layout_height="0dp"/>
            </LinearLayout>
        "#;
        let root = parse_layout(xml);
        assert_eq!(root.gravity, Gravity::Center);
        assert_eq!(root.children[0].weight, 1500);
        assert_eq!(root.children[0].layout_gravity, Some(Gravity::End));
    }
}
