//! Per-side margins for the layout editor.
//!
//! The properties form used to edit `android:layout_margin` as a whole, which
//! replaced every side at once. This module treats each side independently:
//! changing `start` only touches `android:layout_marginStart`, leaving the
//! other margin attributes byte for byte identical. Reading a side falls back
//! to the all-sides margin when that side is not set.
//!
//! All offsets are CHARACTER offsets, like the rest of the layout editor.

/// One side of a view's margin.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Start,
    Top,
    End,
    Bottom,
}

/// Fallback margin when neither the side nor `android:layout_margin` is set.
const DEFAULT_MARGIN: &str = "0dp";

// `all` must hand out a `'static` slice, so the array lives in a static.
static ALL_SIDES: [Side; 4] = [Side::Start, Side::Top, Side::End, Side::Bottom];

/// The XML attribute that stores `side`'s margin.
pub fn attribute(side: Side) -> &'static str {
    match side {
        Side::Start => "android:layout_marginStart",
        Side::Top => "android:layout_marginTop",
        Side::End => "android:layout_marginEnd",
        Side::Bottom => "android:layout_marginBottom",
    }
}

/// Every side, in the order the properties panel shows them.
pub fn all() -> &'static [Side] {
    &ALL_SIDES
}

/// Short label used in [`summary`].
fn label(side: Side) -> &'static str {
    match side {
        Side::Start => "start",
        Side::Top => "top",
        Side::End => "end",
        Side::Bottom => "bottom",
    }
}

/// True for the margin attributes this module models.
fn is_margin_attribute(name: &str) -> bool {
    name == "android:layout_margin" || all().iter().any(|side| attribute(*side) == name)
}

/// One attribute inside a start tag. `value_start..value_end` are character
/// indices of the text between the quotes.
struct Attribute {
    name: String,
    value: String,
    value_start: usize,
    value_end: usize,
}

/// A parsed start tag.
struct StartTag {
    /// Character index just past the element name.
    name_end: usize,
    attrs: Vec<Attribute>,
}

/// Parse the start tag at `element_start`, if there is one.
///
/// Returns `None` for anything that is not an opening tag (closing tags,
/// comments, declarations, malformed markup) so callers can treat the offset
/// as invalid instead of editing the wrong span.
fn parse_start_tag(chars: &[char], element_start: usize) -> Option<StartTag> {
    if chars.get(element_start) != Some(&'<') {
        return None;
    }
    let mut index = element_start + 1;
    match chars.get(index) {
        Some(ch) if !ch.is_whitespace() && *ch != '/' && *ch != '!' && *ch != '?' && *ch != '>' => {}
        _ => return None,
    }
    while let Some(ch) = chars.get(index) {
        if ch.is_whitespace() || *ch == '>' || *ch == '/' {
            break;
        }
        index += 1;
    }
    let name_end = index;
    let mut attrs = Vec::new();
    loop {
        while chars.get(index).map_or(false, |ch| ch.is_whitespace()) {
            index += 1;
        }
        match chars.get(index) {
            Some(&'>') => return Some(StartTag { name_end, attrs }),
            Some(&'/') => {
                // Only `/>` may close a start tag.
                return if chars.get(index + 1) == Some(&'>') {
                    Some(StartTag { name_end, attrs })
                } else {
                    None
                };
            }
            Some(_) => {
                let name_start = index;
                while let Some(ch) = chars.get(index) {
                    if ch.is_whitespace() || *ch == '=' || *ch == '>' || *ch == '/' {
                        break;
                    }
                    index += 1;
                }
                let name: String = chars[name_start..index].iter().collect();
                if name.is_empty() {
                    return None;
                }
                while chars.get(index).map_or(false, |ch| ch.is_whitespace()) {
                    index += 1;
                }
                if chars.get(index) != Some(&'=') {
                    return None;
                }
                index += 1;
                while chars.get(index).map_or(false, |ch| ch.is_whitespace()) {
                    index += 1;
                }
                let quote = match chars.get(index) {
                    Some(&'"') => '"',
                    Some(&'\'') => '\'',
                    _ => return None,
                };
                index += 1;
                let value_start = index;
                // A `>` inside the quotes belongs to the value, not the tag.
                while let Some(ch) = chars.get(index) {
                    if *ch == quote {
                        break;
                    }
                    index += 1;
                }
                if chars.get(index) != Some(&quote) {
                    return None;
                }
                let value: String = chars[value_start..index].iter().collect();
                attrs.push(Attribute {
                    name,
                    value,
                    value_start,
                    value_end: index,
                });
                index += 1;
            }
            None => return None,
        }
    }
}

/// Escape a raw value so it cannot break the attribute it is written into.
fn escape_value(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            other => out.push(other),
        }
    }
    out
}

/// Every margin attribute on the element, sorted by name.
///
/// An invalid offset yields an empty list, which keeps the panel empty rather
/// than showing stale margins from another element.
pub fn current(xml: &str, element_start: usize) -> Vec<(String, String)> {
    let chars: Vec<char> = xml.chars().collect();
    let tag = match parse_start_tag(&chars, element_start) {
        Some(tag) => tag,
        None => return Vec::new(),
    };
    let mut margins: Vec<(String, String)> = tag
        .attrs
        .into_iter()
        .filter(|attr| is_margin_attribute(&attr.name))
        .map(|attr| (attr.name, attr.value))
        .collect();
    // Sort by name so the list is stable regardless of document order.
    margins.sort_by(|left, right| left.0.cmp(&right.0));
    margins
}

/// Replace or insert only `side`'s margin attribute.
///
/// Returns `None` when `element_start` is not the start of an opening tag.
pub fn set_side(xml: &str, element_start: usize, side: Side, value: &str) -> Option<String> {
    let chars: Vec<char> = xml.chars().collect();
    let tag = parse_start_tag(&chars, element_start)?;
    let name = attribute(side);

    if let Some(attr) = tag.attrs.iter().rev().find(|attr| attr.name == name) {
        // Replace only the characters between the quotes: every other
        // attribute, including the other margins, stays byte-identical.
        let mut out = String::with_capacity(xml.len() + value.len());
        out.extend(chars[..attr.value_start].iter().copied());
        out.push_str(&escape_value(value));
        out.extend(chars[attr.value_end..].iter().copied());
        return Some(out);
    }

    // Insert after the last attribute (or the tag name) so the existing
    // `... />` spacing and line breaks are preserved.
    let insert_at = match tag.attrs.last() {
        Some(attr) => attr.value_end + 1,
        None => tag.name_end,
    };
    let mut out = String::with_capacity(xml.len() + name.len() + value.len() + 4);
    out.extend(chars[..insert_at].iter().copied());
    out.push(' ');
    out.push_str(name);
    out.push_str("=\"");
    out.push_str(&escape_value(value));
    out.push('"');
    out.extend(chars[insert_at..].iter().copied());
    Some(out)
}

/// The effective margin for `side`.
///
/// A side-specific value wins; otherwise `android:layout_margin` applies to
/// every side; otherwise the margin is `0dp`.
pub fn effective(xml: &str, element_start: usize, side: Side) -> String {
    let chars: Vec<char> = xml.chars().collect();
    let tag = match parse_start_tag(&chars, element_start) {
        Some(tag) => tag,
        None => return DEFAULT_MARGIN.to_string(),
    };
    // A later attribute overrides an earlier one with the same name, like XML.
    if let Some(attr) = tag
        .attrs
        .iter()
        .rev()
        .find(|attr| attr.name == attribute(side))
    {
        return attr.value.clone();
    }
    if let Some(attr) = tag
        .attrs
        .iter()
        .rev()
        .find(|attr| attr.name == "android:layout_margin")
    {
        return attr.value.clone();
    }
    DEFAULT_MARGIN.to_string()
}

/// One-line description of all four effective margins.
pub fn summary(xml: &str, element_start: usize) -> String {
    let parts: Vec<String> = all()
        .iter()
        .map(|side| format!("{} {}", label(*side), effective(xml, element_start, *side)))
        .collect();
    format!("margins: {}", parts.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ELEMENT: &str = r#"<TextView
    android:layout_width="wrap_content"
    android:layout_marginStart="8dp"
    android:layout_marginTop="4dp"
    android:layout_marginEnd="8dp" />"#;

    #[test]
    fn set_one_side_keeps_other_margins() {
        let updated = set_side(ELEMENT, 0, Side::Bottom, "16dp").expect("element is valid");
        assert_eq!(
            updated,
            r#"<TextView
    android:layout_width="wrap_content"
    android:layout_marginStart="8dp"
    android:layout_marginTop="4dp"
    android:layout_marginEnd="8dp" android:layout_marginBottom="16dp" />"#
        );
    }

    #[test]
    fn insert_missing_side_keeps_existing_attributes() {
        let xml = r#"<View android:layout_width="1dp" />"#;
        let updated = set_side(xml, 0, Side::Start, "8dp").expect("element is valid");
        assert_eq!(
            updated,
            r#"<View android:layout_width="1dp" android:layout_marginStart="8dp" />"#
        );
    }

    #[test]
    fn replace_existing_side_value() {
        let xml = r#"<View android:layout_marginStart="4dp" android:layout_marginTop="2dp" />"#;
        let updated = set_side(xml, 0, Side::Start, "8dp").expect("element is valid");
        assert_eq!(
            updated,
            r#"<View android:layout_marginStart="8dp" android:layout_marginTop="2dp" />"#
        );
    }

    #[test]
    fn effective_falls_back_to_all_margin() {
        let xml = r#"<View android:layout_margin="6dp" />"#;
        for side in all() {
            assert_eq!(effective(xml, 0, *side), "6dp");
        }
        // A side-specific value overrides the all-sides fallback.
        let xml = r#"<View android:layout_margin="6dp" android:layout_marginTop="2dp" />"#;
        assert_eq!(effective(xml, 0, Side::Top), "2dp");
    }

    #[test]
    fn effective_defaults_to_zero() {
        assert_eq!(effective(r#"<View />"#, 0, Side::End), "0dp");
    }

    #[test]
    fn current_lists_margins_sorted() {
        let xml = r#"<View android:layout_marginStart="8dp" android:layout_margin="4dp" android:layout_marginBottom="2dp" />"#;
        assert_eq!(
            current(xml, 0),
            vec![
                ("android:layout_margin".to_string(), "4dp".to_string()),
                (
                    "android:layout_marginBottom".to_string(),
                    "2dp".to_string()
                ),
                (
                    "android:layout_marginStart".to_string(),
                    "8dp".to_string()
                ),
            ]
        );
    }

    #[test]
    fn invalid_offset_returns_none() {
        assert_eq!(set_side("not an element", 0, Side::Start, "8dp"), None);
        // Offset inside the tag, not at its `<`.
        assert_eq!(set_side(ELEMENT, 3, Side::Start, "8dp"), None);
        // Closing tags are not editable.
        assert_eq!(set_side("</View>", 0, Side::Start, "8dp"), None);
    }

    #[test]
    fn summary_reports_every_side() {
        let xml = r#"<View android:layout_marginStart="8dp" android:layout_marginEnd="8dp" />"#;
        assert_eq!(
            summary(xml, 0),
            "margins: start 8dp, top 0dp, end 8dp, bottom 0dp"
        );
    }

    #[test]
    fn empty_element_has_no_margins() {
        let xml = r#"<View />"#;
        assert!(current(xml, 0).is_empty());
        assert_eq!(
            summary(xml, 0),
            "margins: start 0dp, top 0dp, end 0dp, bottom 0dp"
        );
        assert_eq!(
            set_side(xml, 0, Side::Top, "4dp").as_deref(),
            Some(r#"<View android:layout_marginTop="4dp" />"#)
        );
        assert!(current("", 0).is_empty());
        assert_eq!(set_side("", 0, Side::Start, "8dp"), None);
    }
}
