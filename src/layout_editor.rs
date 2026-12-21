//! Shared selection model for the layout editor's three views.
//!
//! The Design preview, the component tree and the Code editor all point at the
//! same XML element, so they share one [`EditorState`] instead of each keeping
//! its own index. An index alone is not an identity: two `<Button>`s can have
//! the same text, the same id (or no id at all), and any edit shifts every
//! offset. The state therefore remembers the selected [`ElementRef`] and
//! re-resolves it against the new element list:
//!
//! * an id that was unique before and is still unique now identifies the
//!   element even when it moved or was reordered;
//! * otherwise the nearest start offset wins, but only among elements with the
//!   same tag name - a removed button must not become a text view;
//! * when nothing plausibly matches, the selection is dropped and reported as
//!   stale instead of silently pointing somewhere else.
//!
//! `start` and `end` are character offsets, matching the caret positions the
//! code editor reports. Nothing here slices text, so multi-byte documents are
//! safe by construction.
//!
//! Canvas geometry lives beside the selection: a [`Placement`] is an
//! element's rectangle in dp, moved with [`drag`], clamped with [`resize`],
//! and written to or read back from the XML with [`persist_xml`] and [`load`].
//! All offsets remain character offsets.

/// One nesting level for widgets inserted by [`insert_widget`].
const INDENT: &str = "    ";

/// One XML element as the three views see it: a tag, an optional id and the
/// `[start, end)` character offsets of the whole element in the document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ElementRef {
    pub tag: String,
    pub id: Option<String>,
    pub start: usize,
    pub end: usize,
}

/// Selection shared by the preview, the tree and the code editor.
#[derive(Debug, Clone)]
pub struct EditorState {
    elements: Vec<ElementRef>,
    /// Index into `elements`; always in range while it is `Some`.
    selected: Option<usize>,
    /// True after an edit dropped the selection. Cleared by `select`/`refresh`.
    stale: bool,
}

impl EditorState {
    pub fn new() -> Self {
        Self {
            elements: Vec::new(),
            selected: None,
            stale: false,
        }
    }

    /// Replace the element list and re-resolve the selection through it.
    ///
    /// A refresh is a trusted resync (the caller just re-parsed the document),
    /// so it clears staleness whether or not the old element survived.
    pub fn refresh(&mut self, elements: Vec<ElementRef>) {
        self.selected = self.remap_into(&elements);
        self.elements = elements;
        self.stale = false;
    }

    /// Select an element by its position in the current list.
    pub fn select(&mut self, index: usize) {
        // An out-of-range index selects nothing instead of clamping to a
        // neighbour, which would silently point at the wrong element.
        self.selected = if index < self.elements.len() {
            Some(index)
        } else {
            None
        };
        self.stale = false;
    }

    pub fn selected(&self) -> Option<&ElementRef> {
        self.elements.get(self.selected?)
    }

    pub fn selected_index(&self) -> Option<usize> {
        self.selected.filter(|&index| index < self.elements.len())
    }

    /// Apply a new element list after the XML changed, keeping the selection
    /// on the same element when it can be identified.
    pub fn after_edit(&mut self, elements: Vec<ElementRef>) {
        let had_selection = self.selected.is_some();
        let remapped = self.remap_into(&elements);
        self.selected = remapped;
        // Losing the element is not the same as "nothing was selected": stay
        // stale until the user selects again or a refresh resyncs the list.
        if had_selection && remapped.is_none() {
            self.stale = true;
        }
        self.elements = elements;
    }

    /// True when an edit dropped the selection and nothing replaced it yet.
    pub fn is_stale(&self) -> bool {
        self.stale
    }

    pub fn elements(&self) -> &[ElementRef] {
        &self.elements
    }

    /// Select the innermost element containing an XML caret offset.
    ///
    /// This is the code editor -> tree/canvas direction. An offset outside
    /// every element clears the selection (and the stale warning) and returns
    /// `None`, matching [`xml_to_tree`].
    pub fn select_at_xml(&mut self, offset: usize) -> Option<usize> {
        let index = xml_to_tree(&self.elements, offset);
        self.selected = index;
        self.stale = false;
        index
    }

    /// Select the element a canvas placement belongs to.
    ///
    /// A placement stores the element's XML start offset, so this is the
    /// canvas -> tree/code direction of the same innermost-element rule.
    pub fn select_at_canvas(&mut self, placement: &Placement) -> Option<usize> {
        self.select_at_xml(placement.element)
    }

    /// `[start, end)` of the selected element in XML.
    ///
    /// The code editor focuses this range when the tree or canvas picked the
    /// element, so all three views point at the same text.
    pub fn selected_xml_range(&self) -> Option<(usize, usize)> {
        self.selected().map(|element| (element.start, element.end))
    }

    /// Resolve the current selection in `next`, if there is one.
    fn remap_into(&self, next: &[ElementRef]) -> Option<usize> {
        let old = self.selected()?;
        remap(old, &self.elements, next)
    }
}

impl Default for EditorState {
    fn default() -> Self {
        Self::new()
    }
}

/// Find `old` in `next`, using the previous list to judge whether its id can
/// be trusted as an identity.
fn remap(old: &ElementRef, previous: &[ElementRef], next: &[ElementRef]) -> Option<usize> {
    follow_unique_id(old, previous, next).or_else(|| nearest_by_start(old, next))
}

/// Follow the id only when it named exactly one element on each side.
///
/// A duplicate id cannot tell twins apart, and following it would silently
/// move the selection to a different element - exactly what the state must
/// never do. Ambiguity falls through to the offset rule, which deliberately
/// ignores ids so a twin's id cannot bias the choice.
fn follow_unique_id(
    old: &ElementRef,
    previous: &[ElementRef],
    next: &[ElementRef],
) -> Option<usize> {
    let id = old.id.as_deref()?;
    if count_with_id(previous, id) != 1 {
        return None;
    }
    let mut matches = next
        .iter()
        .enumerate()
        .filter(|(_, element)| element.id.as_deref() == Some(id));
    let (index, _) = matches.next()?;
    // The id was unique before but is not anymore: the first match could be a
    // twin, so leave the decision to the offsets.
    if matches.next().is_some() {
        return None;
    }
    Some(index)
}

fn count_with_id(elements: &[ElementRef], id: &str) -> usize {
    elements
        .iter()
        .filter(|element| element.id.as_deref() == Some(id))
        .count()
}

/// Nearest start offset among elements with the same tag.
///
/// Ties break on the smaller start and then on list order so every view that
/// remaps the same list agrees on the result.
fn nearest_by_start(old: &ElementRef, next: &[ElementRef]) -> Option<usize> {
    let mut best: Option<(usize, usize, usize)> = None;
    for (index, element) in next.iter().enumerate() {
        if element.tag != old.tag {
            continue;
        }
        let candidate = (element.start.abs_diff(old.start), element.start, index);
        if best.is_none_or(|best| candidate < best) {
            best = Some(candidate);
        }
    }
    best.map(|(_, _, index)| index)
}

/// One selection shared between the component tree and the XML editor.
///
/// `selection_index` is the tree row and `xml_offset` is the start offset of
/// the same element in the document, so focusing either view can focus the
/// other without re-parsing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sync {
    pub selection_index: usize,
    pub xml_offset: usize,
}

/// XML start offset for a tree row, or `None` when the row is out of range.
pub fn tree_to_xml(elements: &[ElementRef], selected: usize) -> Option<usize> {
    elements.get(selected).map(|element| element.start)
}

/// Tree row containing `offset`, or `None` when no element spans it.
///
/// Ranges are half-open `[start, end)` and nested elements overlap, so the
/// innermost element wins: the one with the greatest start, then the smallest
/// span. A caret inside a child therefore focuses the child row, not its
/// ancestor, and an offset in the whitespace between siblings belongs to the
/// surrounding layout.
pub fn xml_to_tree(elements: &[ElementRef], offset: usize) -> Option<usize> {
    let mut best: Option<(usize, usize, usize)> = None; // (start, span, index)
    for (index, element) in elements.iter().enumerate() {
        if element.start > offset || offset >= element.end {
            continue;
        }
        let candidate = (element.start, element.end - element.start, index);
        let better = match best {
            None => true,
            Some((start, span, _)) => {
                candidate.0 > start || (candidate.0 == start && candidate.1 < span)
            }
        };
        if better {
            best = Some(candidate);
        }
    }
    best.map(|(_, _, index)| index)
}

/// True when selecting `index` in the tree and reading its XML offset back
/// lands on the same row.
pub fn round_trip(elements: &[ElementRef], index: usize) -> bool {
    tree_to_xml(elements, index).and_then(|offset| xml_to_tree(elements, offset)) == Some(index)
}

/// One element's rectangle on the design canvas, in dp.
///
/// `element` is the element's start offset, so a placement stays tied to the
/// same identity the selection model uses.
#[derive(Debug, Clone, PartialEq)]
pub struct Placement {
    pub element: usize,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// Move a placement by `(dx, dy)`.
///
/// The canvas has no negative coordinates: each axis is clamped at zero, so a
/// drag past the origin parks the element on the edge instead of off-canvas.
pub fn drag(placement: &Placement, dx: f32, dy: f32) -> Placement {
    Placement {
        element: placement.element,
        x: (placement.x + dx).max(0.0),
        y: (placement.y + dy).max(0.0),
        width: placement.width,
        height: placement.height,
    }
}

/// Grow or shrink a placement, never below `min` on either axis.
pub fn resize(placement: &Placement, dw: f32, dh: f32, min: f32) -> Placement {
    Placement {
        element: placement.element,
        x: placement.x,
        y: placement.y,
        width: (placement.width + dw).max(min),
        height: (placement.height + dh).max(min),
    }
}

/// Write a placement into the element's start tag as dp attributes.
///
/// Sets `android:layout_marginStart`, `android:layout_marginTop`,
/// `android:layout_width` and `android:layout_height`, replacing existing
/// values or inserting the attributes before the tag closes. Everything else
/// in the document is preserved verbatim. `None` when `element_start` is not
/// a start tag.
pub fn persist_xml(xml: &str, element_start: usize, placement: &Placement) -> Option<String> {
    let attributes = [
        ("android:layout_marginStart", placement.x),
        ("android:layout_marginTop", placement.y),
        ("android:layout_width", placement.width),
        ("android:layout_height", placement.height),
    ];
    let mut out = xml.to_string();
    for (name, value) in attributes {
        out = set_attribute(&out, element_start, name, &dp(value))?;
    }
    Some(out)
}

/// Read a placement back from the attributes written by [`persist_xml`].
///
/// `None` when any of the four attributes is missing or not a dp length.
pub fn load(xml: &str, element_start: usize) -> Option<Placement> {
    Some(Placement {
        element: element_start,
        x: parse_dp(&attribute_value(
            xml,
            element_start,
            "android:layout_marginStart",
        )?)?,
        y: parse_dp(&attribute_value(
            xml,
            element_start,
            "android:layout_marginTop",
        )?)?,
        width: parse_dp(&attribute_value(
            xml,
            element_start,
            "android:layout_width",
        )?)?,
        height: parse_dp(&attribute_value(
            xml,
            element_start,
            "android:layout_height",
        )?)?,
    })
}

/// Whether `tag` is a plain XML element name.
///
/// Insertion only accepts these, so a widget name can never inject markup.
pub fn is_valid_tag(tag: &str) -> bool {
    let mut chars = tag.chars();
    match chars.next() {
        Some(first) if first.is_ascii_alphabetic() || first == '_' => {}
        _ => return false,
    }
    chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
}

/// Place a widget as the last child of the element at `parent_start`.
///
/// The new `<tag />` carries the placement attributes written by
/// [`persist_xml`], and the returned offset is its start tag, so [`load`]
/// reads the rectangle back. A self-closing parent (`<FrameLayout />`) is
/// expanded to hold the child, and the document's own line ending is used.
/// `None` when `tag` is not a valid element name, `parent_start` is not a
/// start tag, or the parent has no closing tag.
pub fn insert_widget(
    xml: &str,
    parent_start: usize,
    tag: &str,
    placement: &Placement,
) -> Option<(String, usize)> {
    if !is_valid_tag(tag) {
        return None;
    }
    let chars: Vec<char> = xml.chars().collect();
    let (start, end) = start_tag_range(&chars, parent_start)?;
    let parent_tag = tag_name_at(&chars, start)?;
    let parent_indent = line_indent(&chars, start);
    let child_indent = format!("{parent_indent}{INDENT}");
    let newline = if xml.contains("\r\n") { "\r\n" } else { "\n" };
    let child = format!("<{tag} />");

    let (document, child_start) = if tag_is_self_closing(&chars, start, end) {
        // Expand `<Parent />` into `<Parent> child </Parent>`.
        let mut slash = end - 1;
        while slash > start && chars[slash] != '/' {
            slash -= 1;
        }
        let mut head_end = slash;
        while head_end > start && chars[head_end - 1].is_whitespace() {
            head_end -= 1;
        }
        let mut out: String = chars[..head_end].iter().collect();
        out.push('>');
        out.push_str(newline);
        out.push_str(&child_indent);
        let child_start = out.chars().count();
        out.push_str(&child);
        out.push_str(newline);
        out.push_str(&parent_indent);
        out.push_str(&format!("</{parent_tag}>"));
        out.extend(chars[end..].iter());
        (out, child_start)
    } else {
        let close = matching_close(&chars, end, &parent_tag)?;
        let line_start = chars[..close]
            .iter()
            .rposition(|c| *c == '\n')
            .map(|index| index + 1)
            .unwrap_or(0);
        let before_close: String = chars[line_start..close].iter().collect();
        let at_line_start = before_close.chars().all(char::is_whitespace);
        let insert_at = if at_line_start { line_start } else { close };

        let mut inserted = String::new();
        if !at_line_start {
            inserted.push_str(newline);
        }
        inserted.push_str(&child_indent);
        let child_start = insert_at + inserted.chars().count();
        inserted.push_str(&child);
        inserted.push_str(newline);
        if !at_line_start {
            inserted.push_str(&parent_indent);
        }

        let mut out: String = chars[..insert_at].iter().collect();
        out.push_str(&inserted);
        out.extend(chars[insert_at..].iter());
        (out, child_start)
    };

    let xml = persist_xml(&document, child_start, placement)?;
    Some((xml, child_start))
}

/// Drag a placed widget and write its new rectangle back into the XML.
///
/// Returns the updated document and the moved placement. `None` when the
/// element has no complete rectangle yet (place it with [`insert_widget`]
/// first) or is not a start tag.
pub fn move_and_persist(
    xml: &str,
    element_start: usize,
    dx: f32,
    dy: f32,
) -> Option<(String, Placement)> {
    let moved = drag(&load(xml, element_start)?, dx, dy);
    let updated = persist_xml(xml, element_start, &moved)?;
    Some((updated, moved))
}

/// Element name of the start tag at `tag_start`.
fn tag_name_at(chars: &[char], tag_start: usize) -> Option<String> {
    let (start, end) = start_tag_range(chars, tag_start)?;
    let mut index = start + 1;
    while index < end && !chars[index].is_whitespace() && !matches!(chars[index], '>' | '/') {
        index += 1;
    }
    Some(chars[start + 1..index].iter().collect())
}

/// True when the start tag spanning `[start, end)` ends in `/>`.
fn tag_is_self_closing(chars: &[char], start: usize, end: usize) -> bool {
    let mut index = end.saturating_sub(2);
    while index > start && chars[index].is_whitespace() {
        index -= 1;
    }
    chars.get(index) == Some(&'/')
}

/// Leading whitespace of the line that contains `position`.
fn line_indent(chars: &[char], position: usize) -> String {
    let line_start = chars[..position]
        .iter()
        .rposition(|c| *c == '\n')
        .map(|index| index + 1)
        .unwrap_or(0);
    chars[line_start..position]
        .iter()
        .take_while(|c| c.is_whitespace())
        .collect()
}

/// Offset of the `</tag>` that closes the start tag ending at `from`.
///
/// Nested elements with the same name are counted, so the outer close is
/// found for the outer layout; comments are skipped as a whole.
fn matching_close(chars: &[char], from: usize, tag: &str) -> Option<usize> {
    let mut depth = 1usize;
    let mut index = from;
    while index < chars.len() {
        if chars[index] != '<' {
            index += 1;
            continue;
        }
        if chars.get(index + 1) == Some(&'!') {
            if chars.get(index + 2..index + 4) == Some(&['-', '-'][..]) {
                let mut end = index + 4;
                while end + 2 < chars.len()
                    && !(chars[end] == '-' && chars[end + 1] == '-' && chars[end + 2] == '>')
                {
                    end += 1;
                }
                index = (end + 3).min(chars.len());
                continue;
            }
            while index < chars.len() && chars[index] != '>' {
                index += 1;
            }
            index += 1;
            continue;
        }

        let closing = chars.get(index + 1) == Some(&'/');
        let mut quote: Option<char> = None;
        let mut end = index + 1;
        while end < chars.len() {
            let ch = chars[end];
            match quote {
                Some(q) if ch == q => quote = None,
                Some(_) => {}
                None if ch == '"' || ch == '\'' => quote = Some(ch),
                None if ch == '>' => {
                    end += 1;
                    break;
                }
                None => {}
            }
            end += 1;
        }

        let name_start = index + if closing { 2 } else { 1 };
        let mut name_end = name_start;
        while name_end < end
            && !chars[name_end].is_whitespace()
            && !matches!(chars[name_end], '>' | '/')
        {
            name_end += 1;
        }
        let name: String = chars[name_start..name_end.min(end)].iter().collect();
        if name == tag {
            if closing {
                depth -= 1;
                if depth == 0 {
                    return Some(index);
                }
            } else if !tag_is_self_closing(chars, index, end) {
                depth += 1;
            }
        }
        index = end;
    }
    None
}

/// Format a dp length, trimming float noise from accumulated drags.
fn dp(value: f32) -> String {
    let rounded = (value * 1000.0).round() / 1000.0;
    format!("{}dp", rounded)
}

fn parse_dp(text: &str) -> Option<f32> {
    let text = text.trim();
    text.strip_suffix("dp").unwrap_or(text).trim().parse().ok()
}

/// `[start, end)` of the start tag at `tag_start`, or `None` when the offset
/// is not a start tag (declaration, comment, closing tag, out of range).
fn start_tag_range(chars: &[char], tag_start: usize) -> Option<(usize, usize)> {
    if chars.get(tag_start) != Some(&'<')
        || matches!(
            chars.get(tag_start + 1),
            Some('?') | Some('!') | Some('/') | None
        )
    {
        return None;
    }
    let mut quote: Option<char> = None;
    let mut index = tag_start + 1;
    while index < chars.len() {
        let ch = chars[index];
        match quote {
            Some(q) if ch == q => quote = None,
            Some(_) => {}
            None if ch == '"' || ch == '\'' => quote = Some(ch),
            None if ch == '>' => return Some((tag_start, index + 1)),
            None => {}
        }
        index += 1;
    }
    None
}

/// Value range of `name` inside the start tag at `tag_start`.
fn attribute_range(chars: &[char], tag_start: usize, name: &str) -> Option<(usize, usize)> {
    let (_, end) = start_tag_range(chars, tag_start)?;
    let mut index = tag_start + 1;
    // Skip the tag name.
    while index < end && !chars[index].is_whitespace() && !matches!(chars[index], '>' | '/') {
        index += 1;
    }
    while index < end {
        while index < end && chars[index].is_whitespace() {
            index += 1;
        }
        if index >= end || matches!(chars[index], '>' | '/') {
            break;
        }
        let name_start = index;
        while index < end
            && !chars[index].is_whitespace()
            && !matches!(chars[index], '=' | '>' | '/')
        {
            index += 1;
        }
        let attribute_name: String = chars[name_start..index].iter().collect();
        while index < end && chars[index].is_whitespace() {
            index += 1;
        }
        if chars.get(index) != Some(&'=') {
            if attribute_name == name {
                return Some((index, index));
            }
            continue;
        }
        index += 1;
        while index < end && chars[index].is_whitespace() {
            index += 1;
        }
        let quote = match chars.get(index) {
            Some(&quote) if quote == '"' || quote == '\'' => quote,
            _ => continue,
        };
        index += 1;
        let value_start = index;
        while index < end && chars[index] != quote {
            index += 1;
        }
        if attribute_name == name {
            return Some((value_start, index));
        }
        if index < end {
            index += 1;
        }
    }
    None
}

fn attribute_value(xml: &str, tag_start: usize, name: &str) -> Option<String> {
    let chars: Vec<char> = xml.chars().collect();
    let (start, end) = attribute_range(&chars, tag_start, name)?;
    Some(chars[start..end].iter().collect())
}

/// Set one attribute on the start tag at `tag_start`, touching only its value
/// range (or inserting the attribute before the tag closes).
///
/// Values written here are dp lengths, so no XML escaping is needed.
fn set_attribute(xml: &str, tag_start: usize, name: &str, value: &str) -> Option<String> {
    let chars: Vec<char> = xml.chars().collect();
    let (tag_start, tag_end) = start_tag_range(&chars, tag_start)?;
    if let Some((value_start, value_end)) = attribute_range(&chars, tag_start, name) {
        let mut out: String = chars[..value_start].iter().collect();
        out.push_str(value);
        out.extend(chars[value_end..].iter());
        return Some(out);
    }
    // Insert before the tag's `>` (or `/>`), replacing the whitespace there so
    // exactly one space separates it from the previous attribute.
    let mut close = tag_end - 1; // at '>'
    if close > tag_start && chars[close - 1] == '/' {
        close -= 1;
    }
    while close > tag_start && chars[close - 1].is_whitespace() {
        close -= 1;
    }
    let mut out: String = chars[..close].iter().collect();
    out.push(' ');
    out.push_str(name);
    out.push_str("=\"");
    out.push_str(value);
    out.push('"');
    out.extend(chars[close..].iter());
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn element(tag: &str, id: Option<&str>, start: usize, end: usize) -> ElementRef {
        ElementRef {
            tag: tag.to_string(),
            id: id.map(str::to_string),
            start,
            end,
        }
    }

    #[test]
    fn select_by_index_tracks_the_same_element_in_every_view() {
        let mut state = EditorState::new();
        let elements = vec![
            element("LinearLayout", Some("root"), 0, 100),
            element("Button", Some("ok"), 10, 30),
            element("TextView", None, 40, 60),
        ];
        state.refresh(elements.clone());
        assert_eq!(state.selected(), None);
        state.select(1);
        assert_eq!(state.selected_index(), Some(1));
        assert_eq!(state.selected(), Some(&elements[1]));
        assert_eq!(state.elements(), elements.as_slice());
    }

    #[test]
    fn unique_id_survives_reordering() {
        let mut state = EditorState::new();
        state.refresh(vec![
            element("Button", Some("ok"), 0, 10),
            element("Button", Some("cancel"), 20, 30),
        ]);
        state.select(1);
        state.after_edit(vec![
            element("Button", Some("cancel"), 200, 210),
            element("Button", Some("ok"), 0, 10),
        ]);
        assert_eq!(state.selected_index(), Some(0));
        assert_eq!(
            state.selected().and_then(|element| element.id.as_deref()),
            Some("cancel")
        );
        assert!(!state.is_stale());
    }

    #[test]
    fn no_id_selection_follows_the_nearest_offset() {
        let mut state = EditorState::new();
        state.refresh(vec![
            element("TextView", None, 10, 20),
            element("TextView", None, 100, 110),
        ]);
        state.select(0);
        // Reordered: the old element is second now, but still the nearest.
        state.after_edit(vec![
            element("TextView", None, 100, 110),
            element("TextView", None, 14, 24),
        ]);
        assert_eq!(state.selected_index(), Some(1));
    }

    #[test]
    fn nearest_offset_wins_over_list_order() {
        let mut state = EditorState::new();
        state.refresh(vec![element("Button", None, 50, 60)]);
        state.select(0);
        // Two same-tag candidates: the first one in the list is far away, the
        // second is the element that actually moved a little.
        state.after_edit(vec![
            element("Button", None, 0, 10),
            element("Button", None, 45, 55),
        ]);
        assert_eq!(state.selected_index(), Some(1));
    }

    #[test]
    fn removed_element_drops_the_selection_and_reports_stale() {
        let mut state = EditorState::new();
        state.refresh(vec![
            element("Button", None, 10, 20),
            element("TextView", None, 30, 40),
        ]);
        state.select(0);
        // The Button is gone; the remaining TextView must not inherit it.
        state.after_edit(vec![element("TextView", None, 10, 20)]);
        assert_eq!(state.selected(), None);
        assert_eq!(state.selected_index(), None);
        assert!(state.is_stale());
        // A refresh is a trusted resync and clears the warning.
        state.refresh(vec![element("TextView", None, 10, 20)]);
        assert!(!state.is_stale());
    }

    #[test]
    fn duplicate_ids_do_not_jump_to_a_twin() {
        let mut state = EditorState::new();
        state.refresh(vec![
            element("Button", Some("save"), 0, 10),
            element("Button", Some("save"), 40, 50),
        ]);
        state.select(1);
        // The twin moved next to the old selection; following the id by first
        // match would land on it. Offsets keep the selection on its own twin.
        state.after_edit(vec![
            element("Button", Some("save"), 5, 15),
            element("Button", Some("save"), 42, 52),
        ]);
        assert_eq!(state.selected_index(), Some(1));
    }

    #[test]
    fn refresh_keeps_the_selection_by_the_same_rules() {
        let mut state = EditorState::new();
        state.refresh(vec![
            element("Button", Some("ok"), 0, 10),
            element("Button", Some("cancel"), 20, 30),
        ]);
        state.select(1);
        state.refresh(vec![
            element("Button", Some("cancel"), 200, 210),
            element("Button", Some("ok"), 0, 10),
        ]);
        assert_eq!(state.selected_index(), Some(0));
        assert_eq!(
            state.selected().and_then(|element| element.id.as_deref()),
            Some("cancel")
        );
        assert!(!state.is_stale());
    }

    // --- canvas placement ---------------------------------------------------

    const LAYOUT: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<!-- canvas -->
<LinearLayout xmlns:android="http://schemas.android.com/apk/res/android">
    <Button android:id="@+id/ok" android:text="OK" />
</LinearLayout>
"#;

    fn placement(element: usize, x: f32, y: f32, width: f32, height: f32) -> Placement {
        Placement {
            element,
            x,
            y,
            width,
            height,
        }
    }

    /// Character offset of `needle`, so multi-byte fixtures stay honest.
    fn char_offset(xml: &str, needle: &str) -> usize {
        let byte = xml.find(needle).expect("fixture contains needle");
        xml[..byte].chars().count()
    }

    #[test]
    fn drag_moves_the_rectangle_and_keeps_its_size() {
        let start = placement(3, 10.0, 20.0, 100.0, 40.0);
        assert_eq!(
            drag(&start, 5.5, -8.0),
            placement(3, 15.5, 12.0, 100.0, 40.0)
        );
    }

    #[test]
    fn drag_never_leaves_the_canvas() {
        let start = placement(0, 4.0, 4.0, 10.0, 10.0);
        assert_eq!(
            drag(&start, -20.0, -20.0),
            placement(0, 0.0, 0.0, 10.0, 10.0)
        );
        // A positive drag from an already negative position still clamps.
        let odd = placement(0, -5.0, -5.0, 10.0, 10.0);
        assert_eq!(drag(&odd, 2.0, 2.0), placement(0, 0.0, 0.0, 10.0, 10.0));
    }

    #[test]
    fn resize_clamps_to_the_minimum() {
        let start = placement(1, 7.0, 9.0, 50.0, 30.0);
        let bigger = resize(&start, 10.0, 20.0, 8.0);
        assert_eq!((bigger.width, bigger.height), (60.0, 50.0));
        let tiny = resize(&start, -100.0, -100.0, 8.0);
        assert_eq!((tiny.width, tiny.height), (8.0, 8.0));
        // Position and element are untouched.
        assert_eq!((tiny.x, tiny.y, tiny.element), (7.0, 9.0, 1));
    }

    #[test]
    fn persist_then_load_round_trips_the_placement() {
        let start = char_offset(LAYOUT, "<Button");
        let placed = placement(start, 16.0, 24.5, 120.0, 48.0);
        let updated = persist_xml(LAYOUT, start, &placed).unwrap();
        assert!(updated.contains(r#"android:layout_marginStart="16dp""#));
        assert!(updated.contains(r#"android:layout_marginTop="24.5dp""#));
        assert!(updated.contains(r#"android:layout_width="120dp""#));
        assert!(updated.contains(r#"android:layout_height="48dp""#));
        assert_eq!(load(&updated, start), Some(placed));
        // The rest of the document survives untouched.
        assert!(updated.contains("<!-- canvas -->"));
        assert!(updated.contains(r#"android:id="@+id/ok""#));
        assert!(updated.contains(r#"android:text="OK""#));
    }

    #[test]
    fn persist_replaces_existing_attributes_in_place() {
        let xml =
            r#"<View android:layout_width="match_parent" android:layout_marginStart="4dp" />"#;
        let placed = placement(0, 8.0, 2.0, 64.0, 32.0);
        let updated = persist_xml(xml, 0, &placed).unwrap();
        assert_eq!(updated.matches("android:layout_width").count(), 1);
        assert_eq!(updated.matches("android:layout_marginStart").count(), 1);
        assert!(updated.contains(r#"android:layout_width="64dp""#));
        assert!(updated.contains(r#"android:layout_marginStart="8dp""#));
        assert_eq!(load(&updated, 0), Some(placed));
    }

    #[test]
    fn load_requires_all_four_attributes() {
        let xml = r#"<View android:layout_marginStart="4dp" android:layout_marginTop="2dp" />"#;
        assert_eq!(load(xml, 0), None);
        // A non-dp width cannot become a placement either.
        let xml = r#"<View android:layout_marginStart="4dp" android:layout_marginTop="2dp" android:layout_width="match_parent" android:layout_height="8dp" />"#;
        assert_eq!(load(xml, 0), None);
    }

    #[test]
    fn persist_rejects_non_start_tag_offsets() {
        let placed = placement(0, 1.0, 1.0, 1.0, 1.0);
        assert_eq!(persist_xml(LAYOUT, 0, &placed), None);
        let closing = char_offset(LAYOUT, "</LinearLayout>");
        assert_eq!(persist_xml(LAYOUT, closing, &placed), None);
    }

    #[test]
    fn element_offsets_count_characters_not_bytes() {
        let xml = "<!-- é --><Button />";
        let start = char_offset(xml, "<Button");
        assert_eq!(start, 10);
        let placed = placement(start, 1.0, 2.0, 3.0, 4.0);
        let updated = persist_xml(xml, start, &placed).unwrap();
        assert!(updated.starts_with("<!-- é --><Button "));
        assert!(updated.contains(r#"android:layout_width="3dp""#));
        assert_eq!(load(&updated, start), Some(placed));
    }

    #[test]
    fn dragged_position_survives_a_round_trip() {
        let start = char_offset(LAYOUT, "<Button");
        let placed = drag(&placement(start, 4.0, 4.0, 40.0, 20.0), 6.0, -10.0);
        let xml = persist_xml(LAYOUT, start, &placed).unwrap();
        assert_eq!(load(&xml, start), Some(placed));
    }

    // --- widget placement ---------------------------------------------------

    #[test]
    fn insert_widget_appends_a_child_with_its_placement() {
        let xml = "<LinearLayout>\n    <Button />\n</LinearLayout>\n";
        let parent = char_offset(xml, "<LinearLayout");
        let placed = placement(parent, 12.0, 8.0, 96.0, 40.0);
        let (updated, child) =
            insert_widget(xml, parent, "TextView", &placed).expect("widget inserts");
        assert_eq!(
            updated,
            "<LinearLayout>\n    <Button />\n    <TextView android:layout_marginStart=\"12dp\" android:layout_marginTop=\"8dp\" android:layout_width=\"96dp\" android:layout_height=\"40dp\" />\n</LinearLayout>\n"
        );
        let read_back = load(&updated, child).expect("placement reads back");
        assert_eq!(
            (read_back.x, read_back.y, read_back.width, read_back.height),
            (12.0, 8.0, 96.0, 40.0)
        );

        // The document's own line ending is used for inserted lines.
        let crlf = "<LinearLayout>\r\n</LinearLayout>\r\n";
        let (updated, _) =
            insert_widget(crlf, 0, "Button", &placement(0, 0.0, 0.0, 1.0, 1.0)).unwrap();
        assert!(updated.contains("    <Button "));
        assert!(updated.contains("\r\n</LinearLayout>"));
        assert!(!updated.replace("\r\n", "").contains('\n'));
    }

    #[test]
    fn insert_widget_finds_the_matching_close_tag() {
        let xml = "<LinearLayout>\n    <LinearLayout>\n        <Button />\n    </LinearLayout>\n</LinearLayout>";
        let parent = char_offset(xml, "<LinearLayout");
        let placed = placement(parent, 0.0, 0.0, 10.0, 10.0);
        let (updated, child) = insert_widget(xml, parent, "TextView", &placed).unwrap();
        let inner_close = updated.find("</LinearLayout>").unwrap();
        let outer_close = updated.rfind("</LinearLayout>").unwrap();
        // ASCII fixture, so character and byte offsets agree.
        assert!(child > inner_close && child < outer_close, "{updated}");
    }

    #[test]
    fn insert_widget_expands_a_self_closing_parent() {
        let xml = "<LinearLayout>\n  <FrameLayout android:id=\"@+id/canvas\" />\n</LinearLayout>";
        let parent = char_offset(xml, "<FrameLayout");
        let placed = placement(parent, 1.0, 2.0, 3.0, 4.0);
        let (updated, child) = insert_widget(xml, parent, "Button", &placed).unwrap();
        assert!(
            updated.contains("<FrameLayout android:id=\"@+id/canvas\">"),
            "{updated}"
        );
        assert!(updated.contains("</FrameLayout>"), "{updated}");
        assert_eq!(updated.matches("<Button").count(), 1);
        let read_back = load(&updated, child).unwrap();
        assert_eq!((read_back.x, read_back.width), (1.0, 3.0));
    }

    #[test]
    fn insert_widget_rejects_bad_input() {
        let placed = placement(0, 0.0, 0.0, 1.0, 1.0);
        let xml = "<LinearLayout>\n</LinearLayout>";
        assert_eq!(insert_widget(xml, 0, "1Bad", &placed), None);
        assert_eq!(insert_widget(xml, 0, "Bad Tag", &placed), None);
        assert_eq!(insert_widget(xml, 0, "", &placed), None);
        // A closing-tag offset is not a parent.
        let close = char_offset(xml, "</LinearLayout>");
        assert_eq!(insert_widget(xml, close, "Button", &placed), None);
        // An unclosed parent has nowhere to insert.
        assert_eq!(insert_widget("<LinearLayout>", 0, "Button", &placed), None);

        assert!(is_valid_tag("Button"));
        assert!(is_valid_tag("androidx.constraintlayout.ConstraintLayout"));
        assert!(!is_valid_tag("-leading"));
        assert!(!is_valid_tag("with space"));
    }

    #[test]
    fn move_and_persist_updates_the_canvas_position() {
        let start = char_offset(LAYOUT, "<Button");
        let placed = placement(start, 10.0, 20.0, 50.0, 30.0);
        let xml = persist_xml(LAYOUT, start, &placed).unwrap();
        let (moved_xml, moved) = move_and_persist(&xml, start, 5.0, -4.0).expect("moves");
        assert_eq!((moved.x, moved.y), (15.0, 16.0));
        assert_eq!(load(&moved_xml, start), Some(moved));
        // Without a stored rectangle there is nothing to move.
        assert_eq!(move_and_persist(LAYOUT, start, 1.0, 1.0), None);
    }

    // --- bidirectional tree <-> XML sync -----------------------------------

    /// Nested rows: the layouts wrap the button and the text view.
    fn nested_elements() -> Vec<ElementRef> {
        vec![
            element("LinearLayout", Some("root"), 0, 200),
            element("LinearLayout", Some("inner"), 20, 120),
            element("Button", Some("ok"), 40, 70),
            element("TextView", None, 140, 170),
        ]
    }

    #[test]
    fn sync_pairs_a_tree_row_with_its_xml_offset() {
        let sync = Sync {
            selection_index: 2,
            xml_offset: 40,
        };
        assert_eq!(sync.selection_index, 2);
        assert_eq!(sync.xml_offset, 40);
        // Copyable, so both views can keep their own value.
        let other = sync;
        assert_eq!(other, sync);
    }

    #[test]
    fn tree_to_xml_returns_the_row_start() {
        let elements = nested_elements();
        assert_eq!(tree_to_xml(&elements, 0), Some(0));
        assert_eq!(tree_to_xml(&elements, 2), Some(40));
        assert_eq!(tree_to_xml(&elements, elements.len()), None);
    }

    #[test]
    fn xml_to_tree_finds_the_innermost_row() {
        let elements = nested_elements();
        assert_eq!(xml_to_tree(&elements, 0), Some(0)); // inside the root only
        assert_eq!(xml_to_tree(&elements, 30), Some(1)); // inside the inner layout
        assert_eq!(xml_to_tree(&elements, 45), Some(2)); // inside the button
        assert_eq!(xml_to_tree(&elements, 150), Some(3)); // inside the text view
    }

    #[test]
    fn xml_to_tree_respects_half_open_ranges() {
        let elements = nested_elements();
        // The button ends at 70; 70 belongs to the surrounding layout again.
        assert_eq!(xml_to_tree(&elements, 70), Some(1));
        assert_eq!(xml_to_tree(&elements, 199), Some(0));
        assert_eq!(xml_to_tree(&elements, 200), None); // end of the root
        assert_eq!(xml_to_tree(&elements, 500), None);
    }

    #[test]
    fn round_trip_holds_for_every_nested_row() {
        let elements = nested_elements();
        for index in 0..elements.len() {
            assert!(
                round_trip(&elements, index),
                "row {index} did not round-trip"
            );
        }
        assert!(!round_trip(&elements, elements.len()));
    }

    #[test]
    fn xml_caret_selects_the_innermost_row_and_reports_its_range() {
        let mut state = EditorState::new();
        state.refresh(nested_elements());
        assert_eq!(state.select_at_xml(45), Some(2)); // inside the button
        assert_eq!(state.selected_index(), Some(2));
        assert_eq!(state.selected_xml_range(), Some((40, 70)));
        // Half-open: offset 70 is the surrounding layout again.
        assert_eq!(state.select_at_xml(70), Some(1));
        assert_eq!(state.selected_xml_range(), Some((20, 120)));
        // Whitespace between siblings belongs to the surrounding layout.
        assert_eq!(state.select_at_xml(130), Some(0));
        assert_eq!(state.selected_xml_range(), Some((0, 200)));
        // Outside every element: nothing selected.
        assert_eq!(state.select_at_xml(500), None);
        assert_eq!(state.selected(), None);
        assert!(!state.is_stale());
    }

    #[test]
    fn canvas_placement_selects_the_same_element_in_xml() {
        let mut state = EditorState::new();
        state.refresh(nested_elements());
        let placed = placement(140, 1.0, 2.0, 10.0, 10.0);
        assert_eq!(state.select_at_canvas(&placed), Some(3));
        assert_eq!(state.selected_xml_range(), Some((140, 170)));
        // A placement whose element is gone clears the selection.
        assert_eq!(
            state.select_at_canvas(&placement(999, 0.0, 0.0, 1.0, 1.0)),
            None
        );
        assert_eq!(state.selected_index(), None);
    }

    #[test]
    fn xml_selection_clears_the_stale_warning() {
        let mut state = EditorState::new();
        state.refresh(vec![element("Button", None, 10, 20)]);
        state.select(0);
        state.after_edit(vec![element("TextView", None, 10, 20)]);
        assert!(state.is_stale());
        assert_eq!(state.select_at_xml(12), Some(0));
        assert!(!state.is_stale());
    }
}
