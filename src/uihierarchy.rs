//! Layout Inspector: parse `adb shell uiautomator dump` window XML.
//!
//! `uiautomator dump` writes the accessibility window hierarchy as XML: a
//! `<hierarchy>` root wrapping nested `<node>` elements. Each node carries
//! `class`, `text`, `resource-id`, `package`, `clickable`, `enabled` and
//! `bounds="[left,top][right,bottom]"` attributes, plus many more that the
//! inspector ignores.
//!
//! The parser is std-only and tolerant because the dump comes from a device:
//! attribute order is irrelevant, XML entities are decoded, and malformed
//! markup degrades to the best tree it can build instead of panicking. Nesting
//! is capped so untrusted input cannot exhaust the stack.

/// Maximum node nesting kept from a dump; deeper nodes are dropped.
const MAX_DEPTH: usize = 256;

/// A rectangle in screen pixels, as printed in a node's `bounds` attribute.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Bounds {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Bounds {
    /// Parse the `[left,top][right,bottom]` form.
    ///
    /// Whitespace around the numbers is accepted and offsets may be negative;
    /// anything else (a missing bracket or comma, a non-number, a value that
    /// overflows `i32`) returns `None`.
    pub fn parse(value: &str) -> Option<Bounds> {
        let value = value.trim();
        let rest = value.strip_prefix('[')?;
        let close = rest.find(']')?;
        let (left, top) = parse_pair(&rest[..close])?;
        let rest = rest[close + 1..].trim_start();
        let rest = rest.strip_prefix('[')?;
        let close = rest.find(']')?;
        let (right, bottom) = parse_pair(&rest[..close])?;
        Some(Bounds {
            left,
            top,
            right,
            bottom,
        })
    }

    /// Horizontal extent, clamped at zero for inverted rectangles.
    pub fn width(&self) -> i32 {
        self.right.saturating_sub(self.left).max(0)
    }

    /// Vertical extent, clamped at zero for inverted rectangles.
    pub fn height(&self) -> i32 {
        self.bottom.saturating_sub(self.top).max(0)
    }

    /// True when the rectangle encloses no area (zero or inverted).
    pub fn is_empty(&self) -> bool {
        self.width() <= 0 || self.height() <= 0
    }

    /// Point test with half-open edges: `left <= x < right`, same for `y`.
    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.left && x < self.right && y >= self.top && y < self.bottom
    }

    /// True when both rectangles share a positive-area region. Touching edges
    /// and empty rectangles never intersect.
    pub fn intersects(&self, other: &Bounds) -> bool {
        !self.is_empty()
            && !other.is_empty()
            && self.left < other.right
            && other.left < self.right
            && self.top < other.bottom
            && other.top < self.bottom
    }

    /// Smallest rectangle covering both.
    pub fn union(&self, other: &Bounds) -> Bounds {
        Bounds {
            left: self.left.min(other.left),
            top: self.top.min(other.top),
            right: self.right.max(other.right),
            bottom: self.bottom.max(other.bottom),
        }
    }
}

/// One view in the dumped window hierarchy.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UiNode {
    /// Fully qualified view class, e.g. `android.widget.Button`.
    pub class: String,
    /// Visible text; `None` when the device reported an empty string.
    pub text: Option<String>,
    /// `resource-id`, e.g. `com.example.app:id/pay_button`.
    pub resource_id: Option<String>,
    /// Owning application package.
    pub package: Option<String>,
    pub clickable: bool,
    pub enabled: bool,
    pub bounds: Bounds,
    /// Nesting level; the returned root is 0.
    pub depth: usize,
    pub children: Vec<UiNode>,
}

/// Parse a `uiautomator dump` document into a view tree.
///
/// The document's `<hierarchy>` element is located (a bare `<node>` root is
/// accepted too) and its view nodes are converted, keeping each node's depth.
/// A hierarchy with a single top-level node returns that node; several
/// top-level nodes are wrapped in a synthetic `hierarchy` node whose bounds
/// cover all of them.
///
/// Missing or malformed attributes are defaulted rather than rejected: an
/// unparsable `bounds` becomes an empty rectangle, `enabled` defaults to
/// `true` (the Android default) and `clickable` to `false`. Only a document
/// with no hierarchy/node element at all is an error. Never panics.
pub fn parse(xml: &str) -> Result<UiNode, String> {
    let roots = parse_elements(xml);
    if roots.is_empty() {
        return Err("no elements found in XML".to_string());
    }
    if let Some(hierarchy) = find_element(&roots, "hierarchy") {
        let nodes: Vec<&Element> = hierarchy
            .children
            .iter()
            .filter(|child| child.name == "node")
            .collect();
        return match nodes.as_slice() {
            [] => match find_element(&hierarchy.children, "node") {
                Some(node) => Ok(ui_node(node, 0)),
                None => Err("<hierarchy> contains no <node> elements".to_string()),
            },
            [node] => Ok(ui_node(node, 0)),
            nodes => {
                let children: Vec<UiNode> =
                    nodes.iter().copied().map(|node| ui_node(node, 1)).collect();
                let mut bounds = match children.first() {
                    Some(first) => first.bounds,
                    None => Bounds::default(),
                };
                for child in children.iter().skip(1) {
                    bounds = bounds.union(&child.bounds);
                }
                Ok(UiNode {
                    class: "hierarchy".to_string(),
                    text: None,
                    resource_id: None,
                    package: None,
                    clickable: false,
                    enabled: true,
                    bounds,
                    depth: 0,
                    children,
                })
            }
        };
    }
    if let Some(node) = find_element(&roots, "node") {
        return Ok(ui_node(node, 0));
    }
    Err("no <hierarchy> or <node> element found".to_string())
}

/// Every node in the subtree, self first, in pre-order.
pub fn flatten(node: &UiNode) -> Vec<&UiNode> {
    let mut out = Vec::new();
    let mut stack = vec![node];
    while let Some(current) = stack.pop() {
        out.push(current);
        for child in current.children.iter().rev() {
            stack.push(child);
        }
    }
    out
}

/// Nodes whose text contains `needle`, case-insensitively.
///
/// An empty (or whitespace-only) needle matches nothing.
pub fn find_by_text<'a>(node: &'a UiNode, needle: &str) -> Vec<&'a UiNode> {
    let needle = needle.trim().to_lowercase();
    if needle.is_empty() {
        return Vec::new();
    }
    flatten(node)
        .into_iter()
        .filter(|candidate| {
            candidate
                .text
                .as_deref()
                .is_some_and(|text| text.to_lowercase().contains(&needle))
        })
        .collect()
}

/// Nodes whose `resource-id` matches `id`.
///
/// A node matches when its id equals `id` exactly or when the last `/`
/// segment equals it, so `title`, `id/title` and `com.example.app:id/title`
/// are all valid ways to ask for the same view (only the last form matches
/// `id/title`). Matching is case-sensitive. An empty id matches nothing.
pub fn find_by_id<'a>(node: &'a UiNode, id: &str) -> Vec<&'a UiNode> {
    let needle = id.trim();
    if needle.is_empty() {
        return Vec::new();
    }
    flatten(node)
        .into_iter()
        .filter(|candidate| {
            candidate.resource_id.as_deref().is_some_and(|stored| {
                stored == needle || stored.rsplit('/').next() == Some(needle)
            })
        })
        .collect()
}

/// Pairs of clickable siblings whose bounds overlap.
///
/// Every node in the subtree is inspected: for each parent, all pairs of
/// clickable children are tested and pairs sharing a positive-area region are
/// reported in child order `(earlier, later)`. Parents are visited in
/// pre-order, so parent-level pairs come before nested ones. Touching edges
/// and non-clickable children do not count.
pub fn overlapping_siblings(node: &UiNode) -> Vec<(Bounds, Bounds)> {
    let mut out = Vec::new();
    let mut stack = vec![node];
    while let Some(current) = stack.pop() {
        let clickable: Vec<&UiNode> = current
            .children
            .iter()
            .filter(|child| child.clickable)
            .collect();
        for i in 0..clickable.len() {
            for j in (i + 1)..clickable.len() {
                let first = clickable[i].bounds;
                let second = clickable[j].bounds;
                if first.intersects(&second) {
                    out.push((first, second));
                }
            }
        }
        for child in current.children.iter().rev() {
            stack.push(child);
        }
    }
    out
}

/// Nodes that occupy no area on screen (zero or inverted width/height).
///
/// A rectangle like `[40,40][40,40]` usually means a view that is collapsed,
/// clipped or laid out off-screen, which is what a Layout Inspector wants to
/// surface. The returned nodes keep pre-order; callers can refine further by
/// `text`, `clickable` or `enabled` when they only care about visible content.
pub fn zero_size_nodes(node: &UiNode) -> Vec<&UiNode> {
    flatten(node)
        .into_iter()
        .filter(|candidate| candidate.bounds.is_empty())
        .collect()
}

/// Deepest node containing the device point, topmost child first.
///
/// Children are painted in order, so a later sibling sits above an earlier one
/// when their bounds overlap; the search tries them in reverse. `None` when the
/// point is outside the tree.
pub fn node_at(node: &UiNode, x: i32, y: i32) -> Option<&UiNode> {
    if !node.bounds.contains(x, y) {
        return None;
    }
    for child in node.children.iter().rev() {
        if let Some(hit) = node_at(child, x, y) {
            return Some(hit);
        }
    }
    Some(node)
}

/// Child-index path from `node` to `target`, when `target` is in its subtree.
///
/// Identity is the node's address, so two nodes with equal fields are still
/// distinguished; pass a reference obtained from [`flatten`].
pub fn path_of(node: &UiNode, target: &UiNode) -> Option<Vec<usize>> {
    if std::ptr::eq(node, target) {
        return Some(Vec::new());
    }
    for (index, child) in node.children.iter().enumerate() {
        if let Some(mut path) = path_of(child, target) {
            path.insert(0, index);
            return Some(path);
        }
    }
    None
}

/// Select the view at a device point: its index path and the node itself.
pub fn locate(node: &UiNode, x: i32, y: i32) -> Option<(Vec<usize>, &UiNode)> {
    let hit = node_at(node, x, y)?;
    let path = path_of(node, hit)?;
    Some((path, hit))
}

/// Displayable properties of one node, in a stable order.
///
/// Optional fields are included only when present; booleans, bounds and depth
/// are always shown so the inspector can explain layout and hit testing.
pub fn attributes(node: &UiNode) -> Vec<(String, String)> {
    let mut rows = vec![
        ("class".to_string(), node.class.clone()),
        ("bounds".to_string(), format_bounds(node.bounds)),
        ("clickable".to_string(), node.clickable.to_string()),
        ("enabled".to_string(), node.enabled.to_string()),
        ("depth".to_string(), node.depth.to_string()),
    ];
    if let Some(text) = &node.text {
        rows.insert(1, ("text".to_string(), text.clone()));
    }
    if let Some(id) = &node.resource_id {
        rows.insert(1, ("resource-id".to_string(), id.clone()));
    }
    if let Some(package) = &node.package {
        rows.insert(1, ("package".to_string(), package.clone()));
    }
    rows
}

/// Attributes whose name or value contains `query`, case-insensitively.
///
/// An empty query keeps everything, which is what an unfiltered panel shows.
pub fn search_attributes(node: &UiNode, query: &str) -> Vec<(String, String)> {
    let needle = query.trim().to_lowercase();
    attributes(node)
        .into_iter()
        .filter(|(name, value)| {
            needle.is_empty()
                || name.to_lowercase().contains(&needle)
                || value.to_lowercase().contains(&needle)
        })
        .collect()
}

/// `[l,t][r,b]`, the uiautomator form.
fn format_bounds(bounds: Bounds) -> String {
    format!(
        "[{},{}][{},{}]",
        bounds.left, bounds.top, bounds.right, bounds.bottom
    )
}

// ---------------------------------------------------------------------------
// XML scanning
// ---------------------------------------------------------------------------

/// One XML element before it is mapped to [`UiNode`].
#[derive(Debug)]
struct Element {
    name: String,
    attributes: Vec<(String, String)>,
    children: Vec<Element>,
}

/// Parse the document into a forest of elements, tolerating broken markup.
///
/// Comments, declarations and CDATA are skipped. Unclosed elements are folded
/// into their parent at end of input and stray closing tags are ignored, so a
/// truncated dump still yields its prefix tree.
fn parse_elements(xml: &str) -> Vec<Element> {
    let bytes = xml.as_bytes();
    let mut roots = Vec::new();
    let mut stack: Vec<Element> = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] != b'<' {
            index += 1;
            continue;
        }
        let rest = &xml[index..];
        if let Some(comment) = rest.strip_prefix("<!--") {
            match comment.find("-->") {
                Some(end) => index += 4 + end + 3,
                None => break,
            }
        } else if let Some(cdata) = rest.strip_prefix("<![CDATA[") {
            match cdata.find("]]>") {
                Some(end) => index += 9 + end + 3,
                None => break,
            }
        } else if let Some(pi) = rest.strip_prefix("<?") {
            match pi.find("?>") {
                Some(end) => index += 2 + end + 2,
                None => break,
            }
        } else if let Some(decl) = rest.strip_prefix("<!") {
            match decl.find('>') {
                Some(end) => index += 2 + end + 1,
                None => break,
            }
        } else if let Some(closing) = rest.strip_prefix("</") {
            match closing.find('>') {
                Some(end) => {
                    let name = closing[..end].trim();
                    close_element(&mut stack, &mut roots, name);
                    index += 2 + end + 1;
                }
                None => break,
            }
        } else {
            match start_tag(xml, index) {
                Some((element, next, self_closing)) => {
                    index = next;
                    if self_closing {
                        attach(&mut stack, &mut roots, element);
                    } else {
                        stack.push(element);
                    }
                }
                // Not a real tag (`<>`, a lone `<`): skip it and keep going.
                None => index += 1,
            }
        }
    }
    while let Some(element) = stack.pop() {
        attach(&mut stack, &mut roots, element);
    }
    roots
}

/// Close the innermost open element named `name`, folding any elements opened
/// after it into it. Unknown names (stray closing tags) are ignored.
fn close_element(stack: &mut Vec<Element>, roots: &mut Vec<Element>, name: &str) {
    let position = match stack.iter().rposition(|element| element.name == name) {
        Some(position) => position,
        None => return,
    };
    while stack.len() > position + 1 {
        if let Some(child) = stack.pop() {
            if let Some(parent) = stack.last_mut() {
                parent.children.push(child);
            }
        }
    }
    if let Some(element) = stack.pop() {
        attach(stack, roots, element);
    }
}

/// Push a finished element onto its parent, or the forest when there is none.
fn attach(stack: &mut [Element], roots: &mut Vec<Element>, element: Element) {
    match stack.last_mut() {
        Some(parent) => parent.children.push(element),
        None => roots.push(element),
    }
}

/// Scan one start tag beginning at `start` (which must be `<`).
///
/// Returns the element, the index just past the tag and whether it was
/// self-closing. An unterminated tag is returned as open so the caller can
/// keep the elements it did contain.
fn start_tag(xml: &str, start: usize) -> Option<(Element, usize, bool)> {
    let bytes = xml.as_bytes();
    let mut index = start + 1;
    let name_start = index;
    while index < bytes.len()
        && !is_space(bytes[index])
        && bytes[index] != b'>'
        && bytes[index] != b'/'
    {
        index += 1;
    }
    if index == name_start {
        return None;
    }
    let name = xml[name_start..index].to_string();
    let mut attributes = Vec::new();
    loop {
        while index < bytes.len() && is_space(bytes[index]) {
            index += 1;
        }
        if index >= bytes.len() {
            return Some((
                Element {
                    name,
                    attributes,
                    children: Vec::new(),
                },
                index,
                false,
            ));
        }
        match bytes[index] {
            b'>' => {
                return Some((
                    Element {
                        name,
                        attributes,
                        children: Vec::new(),
                    },
                    index + 1,
                    false,
                ));
            }
            b'/' => {
                index += 1;
                if index < bytes.len() && bytes[index] == b'>' {
                    return Some((
                        Element {
                            name,
                            attributes,
                            children: Vec::new(),
                        },
                        index + 1,
                        true,
                    ));
                }
            }
            _ => {
                let attribute_start = index;
                while index < bytes.len()
                    && !is_space(bytes[index])
                    && !matches!(bytes[index], b'=' | b'>' | b'/')
                {
                    index += 1;
                }
                let attribute_name = xml[attribute_start..index].to_string();
                if attribute_name.is_empty() {
                    index += 1;
                    continue;
                }
                while index < bytes.len() && is_space(bytes[index]) {
                    index += 1;
                }
                if index < bytes.len() && bytes[index] == b'=' {
                    index += 1;
                    while index < bytes.len() && is_space(bytes[index]) {
                        index += 1;
                    }
                    if index < bytes.len() && (bytes[index] == b'"' || bytes[index] == b'\'') {
                        let quote = bytes[index];
                        index += 1;
                        let value_start = index;
                        while index < bytes.len() && bytes[index] != quote {
                            index += 1;
                        }
                        attributes.push((
                            attribute_name,
                            xml[value_start..index].to_string(),
                        ));
                        if index < bytes.len() {
                            index += 1;
                        }
                    } else {
                        // Unquoted value: read to whitespace or the tag end,
                        // stopping before the `/` of a self-closing tag.
                        let value_start = index;
                        while index < bytes.len()
                            && !is_space(bytes[index])
                            && !matches!(bytes[index], b'>' | b'/')
                        {
                            index += 1;
                        }
                        attributes.push((
                            attribute_name,
                            xml[value_start..index].to_string(),
                        ));
                    }
                } else {
                    // Boolean attribute with no value.
                    attributes.push((attribute_name, String::new()));
                }
            }
        }
    }
}

fn is_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | b'\r')
}

/// First element named `name`, searched breadth-first over the forest.
fn find_element<'a>(elements: &'a [Element], name: &str) -> Option<&'a Element> {
    let mut stack: Vec<&Element> = elements.iter().rev().collect();
    while let Some(element) = stack.pop() {
        if element.name == name {
            return Some(element);
        }
        stack.extend(element.children.iter().rev());
    }
    None
}

// ---------------------------------------------------------------------------
// Node conversion
// ---------------------------------------------------------------------------

/// Map one XML element and its `node` children to a [`UiNode`].
fn ui_node(element: &Element, depth: usize) -> UiNode {
    let mut node = UiNode {
        class: String::new(),
        text: None,
        resource_id: None,
        package: None,
        clickable: false,
        enabled: true,
        bounds: Bounds::default(),
        depth,
        children: Vec::new(),
    };
    for (name, value) in &element.attributes {
        match name.as_str() {
            "class" => node.class = decode_entities(value),
            "text" => node.text = non_empty(decode_entities(value)),
            "resource-id" => node.resource_id = non_empty(decode_entities(value)),
            "package" => node.package = non_empty(decode_entities(value)),
            "clickable" => node.clickable = parse_bool(value, false),
            "enabled" => node.enabled = parse_bool(value, true),
            "bounds" => node.bounds = Bounds::parse(value).unwrap_or_default(),
            _ => {}
        }
    }
    if depth < MAX_DEPTH {
        node.children = element
            .children
            .iter()
            .filter(|child| child.name == "node")
            .map(|child| ui_node(child, depth + 1))
            .collect();
    }
    node
}

/// `true`/`1`/`yes` and `false`/`0`/`no`, case-insensitively; otherwise the
/// Android-style fallback.
fn parse_bool(value: &str, fallback: bool) -> bool {
    match value.trim().to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" => true,
        "false" | "0" | "no" => false,
        _ => fallback,
    }
}

/// Empty attribute strings mean "absent" in a uiautomator dump.
fn non_empty(value: String) -> Option<String> {
    if value.is_empty() {
        None
    } else {
        Some(value)
    }
}

/// Parse `left,top` or `right,bottom`.
fn parse_pair(text: &str) -> Option<(i32, i32)> {
    let (first, second) = text.split_once(',')?;
    Some((first.trim().parse().ok()?, second.trim().parse().ok()?))
}

// ---------------------------------------------------------------------------
// Entities
// ---------------------------------------------------------------------------

/// Decode the XML entities uiautomator emits (`&amp;`, `&lt;`, `&gt;`,
/// `&quot;`, `&apos;`) plus numeric references (`&#233;`, `&#xE9;`).
///
/// Unknown entities are kept literally, so no text silently disappears.
fn decode_entities(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut rest = value;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        let decoded = after.find(';').and_then(|end| {
            // Entity names are short; a distant ';' is ordinary text.
            if end > 12 {
                return None;
            }
            decode_entity(&after[..end]).map(|ch| (ch, end + 1))
        });
        match decoded {
            Some((ch, consumed)) => {
                out.push(ch);
                rest = &after[consumed..];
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
            let number = entity.strip_prefix('#')?;
            let code = match number.strip_prefix('x').or_else(|| number.strip_prefix('X')) {
                Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                None => number.parse::<u32>().ok()?,
            };
            char::from_u32(code)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DUMP: &str = r#"<?xml version='1.0' encoding='UTF-8' standalone='yes' ?>
<hierarchy rotation="0">
<node index="0" text="" resource-id="" class="android.widget.FrameLayout" package="com.example.shop" content-desc="" checkable="false" checked="false" clickable="false" enabled="true" focusable="false" focused="false" scrollable="false" long-clickable="false" password="false" selected="false" bounds="[0,0][1080,1920]">
  <node index="0" text="Checkout" resource-id="com.example.shop:id/toolbar_title" class="android.widget.TextView" package="com.example.shop" content-desc="" checkable="false" checked="false" clickable="false" enabled="true" focusable="false" focused="false" scrollable="false" long-clickable="false" password="false" selected="false" bounds="[48,72][400,144]" />
  <node index="1" text="Pay now" resource-id="com.example.shop:id/pay_button" class="android.widget.Button" package="com.example.shop" content-desc="" checkable="false" checked="false" clickable="true" enabled="true" focusable="true" focused="false" scrollable="false" long-clickable="false" password="false" selected="false" bounds="[48,1600][1032,1720]">
    <node index="0" text="Pay now" resource-id="com.example.shop:id/pay_label" class="android.widget.TextView" package="com.example.shop" content-desc="" checkable="false" checked="false" clickable="false" enabled="true" focusable="false" focused="false" scrollable="false" long-clickable="false" password="false" selected="false" bounds="[100,1630][500,1690]" />
  </node>
</node>
</hierarchy>"#;

    const OVERLAPS: &str = r#"<hierarchy rotation="0">
<node class="android.widget.FrameLayout" bounds="[0,0][200,200]">
  <node class="android.widget.Button" clickable="true" bounds="[10,10][60,60]"/>
  <node class="android.widget.Button" clickable="true" bounds="[50,50][100,100]"/>
  <node class="android.widget.Button" clickable="true" bounds="[120,10][180,60]"/>
  <node class="android.widget.TextView" clickable="false" bounds="[10,10][60,60]"/>
  <node class="android.widget.LinearLayout" clickable="false" bounds="[0,100][200,200]">
    <node class="android.widget.Button" clickable="true" bounds="[10,110][80,180]"/>
    <node class="android.widget.Button" clickable="true" bounds="[70,170][150,190]"/>
  </node>
</node>
</hierarchy>"#;

    #[test]
    fn parses_a_realistic_uiautomator_dump() {
        let root = parse(DUMP).expect("realistic dump parses");
        assert_eq!(root.class, "android.widget.FrameLayout");
        assert_eq!(root.package.as_deref(), Some("com.example.shop"));
        assert_eq!(
            root.bounds,
            Bounds {
                left: 0,
                top: 0,
                right: 1080,
                bottom: 1920
            }
        );
        assert_eq!(root.depth, 0);
        assert_eq!(root.children.len(), 2);
        assert!(root.enabled);
        assert!(!root.clickable);
        assert_eq!(root.text, None);
        assert_eq!(root.resource_id, None);
    }

    #[test]
    fn nested_children_keep_order_and_depth() {
        let root = parse(DUMP).unwrap();
        let button = &root.children[1];
        assert_eq!(button.class, "android.widget.Button");
        assert!(button.clickable);
        assert_eq!(button.depth, 1);
        assert_eq!(button.children.len(), 1);
        let label = &button.children[0];
        assert_eq!(label.text.as_deref(), Some("Pay now"));
        assert_eq!(label.depth, 2);
        assert_eq!(
            label.resource_id.as_deref(),
            Some("com.example.shop:id/pay_label")
        );
        let classes: Vec<&str> = flatten(&root).into_iter().map(|n| n.class.as_str()).collect();
        assert_eq!(
            classes,
            vec![
                "android.widget.FrameLayout",
                "android.widget.TextView",
                "android.widget.Button",
                "android.widget.TextView",
            ]
        );
    }

    #[test]
    fn attribute_order_does_not_matter() {
        let first = r#"<hierarchy><node class="A" text="hi" bounds="[1,2][3,4]" clickable="true" enabled="false"/></hierarchy>"#;
        let second = r#"<hierarchy><node bounds="[1,2][3,4]" enabled="false" clickable="true" text="hi" class="A"/></hierarchy>"#;
        let a = parse(first).unwrap();
        let b = parse(second).unwrap();
        assert_eq!(a, b);
        assert_eq!(a.class, "A");
        assert!(a.clickable);
        assert!(!a.enabled);
    }

    #[test]
    fn unicode_text_and_entities_are_decoded() {
        let xml = r#"<hierarchy><node class="android.widget.TextView" text="Caf&#233; &amp; cr&#xE8;me 🦀 &lt;ok&gt; &quot;q&quot;" resource-id="app:id/title" bounds="[0,0][10,10]"/></hierarchy>"#;
        let root = parse(xml).unwrap();
        assert_eq!(root.text.as_deref(), Some("Café & crème 🦀 <ok> \"q\""));
        // Unknown entities stay literal instead of vanishing.
        let xml = r#"<hierarchy><node class="X" text="a &bogus; b" bounds="[0,0][1,1]"/></hierarchy>"#;
        assert_eq!(parse(xml).unwrap().text.as_deref(), Some("a &bogus; b"));
    }

    #[test]
    fn empty_optional_attributes_become_none() {
        let root = parse(
            r#"<hierarchy><node class="X" text="" resource-id="" package="" bounds="[0,0][1,1]"/></hierarchy>"#,
        )
        .unwrap();
        assert_eq!(root.text, None);
        assert_eq!(root.resource_id, None);
        assert_eq!(root.package, None);
        // Missing booleans fall back to the Android defaults.
        assert!(!root.clickable);
        assert!(root.enabled);
    }

    #[test]
    fn bounds_parses_the_standard_form() {
        let bounds = Bounds::parse("[0,0][1080,1920]").unwrap();
        assert_eq!(
            bounds,
            Bounds {
                left: 0,
                top: 0,
                right: 1080,
                bottom: 1920
            }
        );
        assert_eq!(bounds.width(), 1080);
        assert_eq!(bounds.height(), 1920);
        assert!(!bounds.is_empty());
    }

    #[test]
    fn bounds_accepts_spaces_and_negative_offsets() {
        let bounds = Bounds::parse(" [ -10 , 20 ] [ 30 , 40 ] ").unwrap();
        assert_eq!(
            bounds,
            Bounds {
                left: -10,
                top: 20,
                right: 30,
                bottom: 40
            }
        );
        assert_eq!(bounds.width(), 40);
        assert_eq!(bounds.height(), 20);
    }

    #[test]
    fn bounds_rejects_malformed_values() {
        for value in [
            "",
            "0,0][1,1",
            "[0,0]",
            "[0,0][1,1",
            "[0,0][1]",
            "[a,b][c,d]",
            "[,][,]",
            "[0,0][99999999999,1]",
        ] {
            assert_eq!(Bounds::parse(value), None, "{value:?} should not parse");
        }
    }

    #[test]
    fn bounds_contains_uses_half_open_edges() {
        let bounds = Bounds {
            left: 10,
            top: 20,
            right: 30,
            bottom: 40,
        };
        assert!(bounds.contains(10, 20));
        assert!(bounds.contains(29, 39));
        assert!(!bounds.contains(30, 40));
        assert!(!bounds.contains(9, 20));
        let empty = Bounds {
            left: 5,
            top: 5,
            right: 5,
            bottom: 5,
        };
        assert!(empty.is_empty());
        assert!(!empty.contains(5, 5));
    }

    #[test]
    fn bounds_intersects_only_over_positive_area() {
        let a = Bounds {
            left: 0,
            top: 0,
            right: 10,
            bottom: 10,
        };
        let b = Bounds {
            left: 5,
            top: 5,
            right: 15,
            bottom: 15,
        };
        let touching = Bounds {
            left: 10,
            top: 0,
            right: 20,
            bottom: 10,
        };
        let inside = Bounds {
            left: 2,
            top: 2,
            right: 8,
            bottom: 8,
        };
        assert!(a.intersects(&b));
        assert!(b.intersects(&a));
        assert!(a.intersects(&inside));
        assert!(!a.intersects(&touching));
        assert!(!a.intersects(&Bounds::default()));
    }

    #[test]
    fn malformed_xml_returns_errors_instead_of_panicking() {
        assert!(parse("").is_err());
        assert!(parse("not xml at all").is_err());
        assert!(parse("<hierarchy rotation=\"0\"></hierarchy>").is_err());
        assert!(parse("<hierarchy rotation=\"0\"/>").is_err());
        assert!(parse("<other><thing/></other>").is_err());
    }

    #[test]
    fn unclosed_nodes_are_folded_into_their_parents() {
        let xml = r#"<hierarchy><node class="A" bounds="[0,0][10,10]"><node class="B" bounds="[1,1][9,9]"><node class="C" bounds="[2,2][8,8]"/>"#;
        let root = parse(xml).unwrap();
        assert_eq!(root.class, "A");
        assert_eq!(root.children.len(), 1);
        assert_eq!(root.children[0].class, "B");
        assert_eq!(root.children[0].children[0].class, "C");
        assert_eq!(root.children[0].children[0].depth, 2);
    }

    #[test]
    fn stray_closing_tags_and_junk_are_ignored() {
        let xml = r#"<hierarchy><node class="A" bounds="[0,0][10,10]"><node class="B" bounds="[1,1][9,9]"/></wrong><garbage></hierarchy>"#;
        let root = parse(xml).unwrap();
        assert_eq!(root.class, "A");
        assert_eq!(root.children.len(), 1);
        assert_eq!(root.children[0].class, "B");
    }

    #[test]
    fn a_bare_node_root_is_accepted() {
        let root = parse(r#"<node class="android.widget.FrameLayout" bounds="[0,0][100,200]"/>"#)
            .unwrap();
        assert_eq!(root.class, "android.widget.FrameLayout");
        assert_eq!(
            root.bounds,
            Bounds {
                left: 0,
                top: 0,
                right: 100,
                bottom: 200
            }
        );
        assert!(root.children.is_empty());
        // A node nested under an unknown wrapper is still found.
        let wrapped =
            parse(r#"<hierarchy><wrapper><node class="X" bounds="[0,0][1,1]"/></wrapper></hierarchy>"#)
                .unwrap();
        assert_eq!(wrapped.class, "X");
    }

    #[test]
    fn multiple_top_level_nodes_get_a_synthetic_root() {
        let xml = r#"<hierarchy rotation="0"><node class="A" bounds="[0,0][10,10]"/><node class="B" bounds="[20,20][30,30]"/></hierarchy>"#;
        let root = parse(xml).unwrap();
        assert_eq!(root.class, "hierarchy");
        assert_eq!(root.depth, 0);
        assert_eq!(root.children.len(), 2);
        assert_eq!(root.children[0].depth, 1);
        assert_eq!(
            root.bounds,
            Bounds {
                left: 0,
                top: 0,
                right: 30,
                bottom: 30
            }
        );
    }

    #[test]
    fn comments_declarations_and_cdata_are_skipped() {
        let xml = r#"<?xml version="1.0"?><!-- a dump --><hierarchy rotation="0"><![CDATA[ignored text]]><node class="A" bounds="[0,0][10,10]"><!-- child comment --><node class="B" bounds="[1,1][2,2]"/></node></hierarchy>"#;
        let root = parse(xml).unwrap();
        assert_eq!(root.class, "A");
        assert_eq!(root.children.len(), 1);
        assert_eq!(root.children[0].class, "B");
    }

    #[test]
    fn find_by_text_matches_case_insensitive_substrings() {
        let root = parse(DUMP).unwrap();
        let found = find_by_text(&root, "pay");
        assert_eq!(found.len(), 2);
        assert!(found
            .iter()
            .all(|node| node.text.as_deref().unwrap().contains("Pay")));
        assert!(find_by_text(&root, "").is_empty());
        assert!(find_by_text(&root, "no such label").is_empty());
    }

    #[test]
    fn find_by_id_accepts_the_full_id_or_the_last_segment() {
        let root = parse(DUMP).unwrap();
        assert_eq!(find_by_id(&root, "com.example.shop:id/pay_button").len(), 1);
        assert_eq!(find_by_id(&root, "pay_button").len(), 1);
        assert_eq!(
            find_by_id(&root, "toolbar_title")[0].class,
            "android.widget.TextView"
        );
        assert!(find_by_id(&root, "missing").is_empty());
        assert!(find_by_id(&root, "").is_empty());
    }

    #[test]
    fn overlapping_clickable_siblings_are_reported() {
        let root = parse(OVERLAPS).unwrap();
        let pairs = overlapping_siblings(&root);
        // One pair among the top-level buttons, one among the nested ones.
        assert_eq!(pairs.len(), 2);
        assert_eq!(
            pairs[0],
            (
                Bounds {
                    left: 10,
                    top: 10,
                    right: 60,
                    bottom: 60
                },
                Bounds {
                    left: 50,
                    top: 50,
                    right: 100,
                    bottom: 100
                },
            )
        );
        assert_eq!(
            pairs[1],
            (
                Bounds {
                    left: 10,
                    top: 110,
                    right: 80,
                    bottom: 180
                },
                Bounds {
                    left: 70,
                    top: 170,
                    right: 150,
                    bottom: 190
                },
            )
        );
    }

    #[test]
    fn touching_or_non_clickable_siblings_do_not_overlap() {
        let xml = r#"<hierarchy><node class="Root" bounds="[0,0][100,100]">
            <node class="A" clickable="true" bounds="[0,0][50,50]"/>
            <node class="B" clickable="true" bounds="[50,50][100,100]"/>
        </node></hierarchy>"#;
        assert!(overlapping_siblings(&parse(xml).unwrap()).is_empty());
    }

    #[test]
    fn zero_size_nodes_are_reported() {
        let xml = r#"<hierarchy><node class="Root" bounds="[0,0][100,100]">
            <node class="Hidden" bounds="[0,0][0,0]"/>
            <node class="NoWidth" bounds="[5,5][5,50]"/>
            <node class="Visible" bounds="[10,10][20,20]"/>
            <node class="Inverted" bounds="[30,30][20,20]"/>
        </node></hierarchy>"#;
        let root = parse(xml).unwrap();
        let classes: Vec<&str> = zero_size_nodes(&root)
            .into_iter()
            .map(|n| n.class.as_str())
            .collect();
        assert_eq!(classes, vec!["Hidden", "NoWidth", "Inverted"]);
    }

    #[test]
    fn very_deep_nesting_is_capped() {
        let mut xml = String::from("<hierarchy>");
        for _ in 0..(MAX_DEPTH + 10) {
            xml.push_str(r#"<node class="X" bounds="[0,0][1,1]">"#);
        }
        for _ in 0..(MAX_DEPTH + 10) {
            xml.push_str("</node>");
        }
        xml.push_str("</hierarchy>");
        let root = parse(&xml).unwrap();
        assert_eq!(flatten(&root).len(), MAX_DEPTH + 1);
    }

    #[test]
    fn truncated_input_never_panics() {
        for (index, _) in DUMP.char_indices() {
            let _ = parse(&DUMP[..index]);
        }
        for cut in [
            "<",
            "</",
            "<!--",
            "<![CDATA[",
            "<node class=\"",
            "<node class=\"x",
            "&#",
            "&amp",
        ] {
            let _ = parse(cut);
        }
    }

    #[test]
    fn unquoted_and_unterminated_attributes_do_not_panic() {
        let root =
            parse(r#"<hierarchy><node class=A bounds=[0,0][5,5] enabled=false/></hierarchy>"#)
                .unwrap();
        assert_eq!(root.class, "A");
        assert_eq!(
            root.bounds,
            Bounds {
                left: 0,
                top: 0,
                right: 5,
                bottom: 5
            }
        );
        assert!(!root.enabled);
        // An unterminated quote swallows the rest of the tag; no panic.
        let _ = parse(r#"<hierarchy><node class="A bounds="[0,0][5,5]"/></hierarchy>"#);
    }

    #[test]
    fn missing_or_invalid_bounds_default_to_empty() {
        let invalid =
            parse(r#"<hierarchy><node class="A" bounds="nonsense"/></hierarchy>"#).unwrap();
        assert!(invalid.bounds.is_empty());
        let missing = parse(r#"<hierarchy><node class="B"/></hierarchy>"#).unwrap();
        assert_eq!(missing.bounds, Bounds::default());
    }

    #[test]
    fn a_point_selects_the_deepest_view() {
        let root = parse(DUMP).unwrap();
        // Inside the pay label, which is nested in the button.
        let hit = node_at(&root, 200, 1650).unwrap();
        assert_eq!(
            hit.resource_id.as_deref(),
            Some("com.example.shop:id/pay_label")
        );
        // Outside every child: the toolbar title.
        assert_eq!(
            node_at(&root, 100, 100).unwrap().text.as_deref(),
            Some("Checkout")
        );
        // Not on any node.
        assert!(node_at(&root, 5000, 5000).is_none());
    }

    #[test]
    fn the_topmost_overlapping_sibling_wins() {
        let xml = r#"<hierarchy><node class="Root" bounds="[0,0][100,100]"><node class="Below" bounds="[0,0][50,50]"/><node class="Above" bounds="[0,0][50,50]"/></node></hierarchy>"#;
        let root = parse(xml).unwrap();
        // Later children are painted above earlier ones.
        assert_eq!(node_at(&root, 10, 10).unwrap().class, "Above");
    }

    #[test]
    fn locate_returns_the_index_path() {
        let root = parse(DUMP).unwrap();
        let (path, hit) = locate(&root, 200, 1650).unwrap();
        assert_eq!(path, vec![1, 0]);
        assert_eq!(
            hit.resource_id.as_deref(),
            Some("com.example.shop:id/pay_label")
        );
        assert!(locate(&root, 5000, 5000).is_none());

        // A node outside the tree has no path.
        let other = parse(r#"<hierarchy><node class="X" bounds="[0,0][10,10]"/></hierarchy>"#).unwrap();
        assert_eq!(path_of(&root, &other), None);
        assert_eq!(path_of(&root, &root), Some(Vec::new()));
    }

    #[test]
    fn attributes_list_the_node_properties() {
        let root = parse(DUMP).unwrap();
        let rows = attributes(&root.children[1]);
        let names: Vec<&str> = rows.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "class",
                "package",
                "resource-id",
                "text",
                "bounds",
                "clickable",
                "enabled",
                "depth",
            ]
        );
        assert_eq!(rows[4].1, "[48,1600][1032,1720]");
        assert_eq!(rows[5].1, "true");
    }

    #[test]
    fn attribute_search_filters_name_and_value() {
        let root = parse(DUMP).unwrap();
        let button = &root.children[1];

        let by_name = search_attributes(button, "BOUND");
        assert_eq!(by_name.len(), 1);
        assert_eq!(by_name[0].0, "bounds");

        let by_value = search_attributes(button, "pay");
        assert_eq!(by_value.len(), 2); // resource-id and text

        // Empty keeps everything; a miss is empty.
        assert_eq!(search_attributes(button, "  ").len(), attributes(button).len());
        assert!(search_attributes(button, "no such thing").is_empty());
    }
}
