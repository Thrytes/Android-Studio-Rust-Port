//! Source-range XML editing for the layout editor.
//!
//! The Design panel never rewrites a whole document: it finds the selected
//! element's start tag, then replaces exactly one attribute's value range (or
//! inserts the attribute before the tag closes). Everything else - comments,
//! namespaces, sibling elements, formatting - is preserved byte for byte.
//!
//! All offsets are CHARACTER offsets.

/// One attribute inside a start tag. `value_start..value_end` is the text
/// between the quotes (equal for a boolean attribute).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Attribute {
    pub name: String,
    pub value: String,
    pub value_start: usize,
    pub value_end: usize,
}

/// A start tag found in a document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Element {
    pub tag: String,
    pub id: Option<String>,
    /// Char offset of the `<`.
    pub start: usize,
    /// Char offset just after the closing `>`.
    pub end: usize,
}

/// A generated view id written to one element.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AssignedId {
    /// Bare id without the `@+id/` prefix.
    pub id: String,
    /// Document with `android:id="@+id/<id>"` on the selected element.
    pub xml: String,
}

/// Escape an attribute value so it cannot break the XML.
pub fn escape_xml(value: &str) -> String {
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

/// Every start tag in document order (skips comments, declarations and
/// closing tags).
pub fn elements(xml: &str) -> Vec<Element> {
    let chars: Vec<char> = xml.chars().collect();
    let mut out = Vec::new();
    let mut index = 0;
    while index < chars.len() {
        if chars[index] != '<' {
            index += 1;
            continue;
        }
        match chars.get(index + 1) {
            Some('!') | Some('?') | Some('/') => {
                // Skip to the end of the comment/declaration/closing tag.
                while index < chars.len() && chars[index] != '>' {
                    index += 1;
                }
                index += 1;
            }
            _ => {
                let start = index;
                let (end, tag) = start_tag(&chars, start).unwrap_or((start + 1, String::new()));
                let id = attributes(&chars, start)
                    .into_iter()
                    .find(|attribute| attribute.name == "android:id")
                    .map(|attribute| attribute.value.trim_start_matches("@+id/").to_string());
                if !tag.is_empty() {
                    out.push(Element {
                        tag,
                        id,
                        start,
                        end,
                    });
                }
                index = end;
            }
        }
    }
    out
}

/// The start tag at `tag_start` (which must be `<`): (end offset, tag name).
fn start_tag(chars: &[char], tag_start: usize) -> Option<(usize, String)> {
    let mut index = tag_start + 1;
    let mut tag = String::new();
    while index < chars.len() {
        let ch = chars[index];
        if ch.is_whitespace() || ch == '>' || ch == '/' {
            break;
        }
        tag.push(ch);
        index += 1;
    }
    let mut quote: Option<char> = None;
    while index < chars.len() {
        let ch = chars[index];
        match quote {
            Some(q) if ch == q => quote = None,
            Some(_) => {}
            None if ch == '"' || ch == '\'' => quote = Some(ch),
            None if ch == '>' => return Some((index + 1, tag)),
            None => {}
        }
        index += 1;
    }
    None
}

/// Attributes of the start tag beginning at `tag_start`.
pub fn attributes(chars: &[char], tag_start: usize) -> Vec<Attribute> {
    let mut out = Vec::new();
    let mut index = tag_start + 1;
    // Skip the tag name.
    while index < chars.len() && !chars[index].is_whitespace() && !matches!(chars[index], '>' | '/') {
        index += 1;
    }
    while index < chars.len() {
        while index < chars.len() && chars[index].is_whitespace() {
            index += 1;
        }
        if index >= chars.len() || matches!(chars[index], '>' | '/') {
            break;
        }
        let name_start = index;
        while index < chars.len()
            && !chars[index].is_whitespace()
            && !matches!(chars[index], '=' | '>' | '/')
        {
            index += 1;
        }
        let name: String = chars[name_start..index].iter().collect();
        if name.is_empty() {
            index += 1;
            continue;
        }
        while index < chars.len() && chars[index].is_whitespace() {
            index += 1;
        }
        if chars.get(index) != Some(&'=') {
            // Boolean attribute: the value range collapses at the name end.
            out.push(Attribute {
                name,
                value: String::new(),
                value_start: index,
                value_end: index,
            });
            continue;
        }
        index += 1;
        while index < chars.len() && chars[index].is_whitespace() {
            index += 1;
        }
        let Some(quote) = chars.get(index).copied().filter(|c| *c == '"' || *c == '\'') else {
            continue;
        };
        index += 1;
        let value_start = index;
        while index < chars.len() && chars[index] != quote {
            index += 1;
        }
        let value: String = chars[value_start..index].iter().collect();
        out.push(Attribute {
            name,
            value,
            value_start,
            value_end: index,
        });
        if index < chars.len() {
            index += 1;
        }
    }
    out
}

/// The attribute with this name on the element at `tag_start`.
pub fn attribute(xml: &str, tag_start: usize, name: &str) -> Option<Attribute> {
    let chars: Vec<char> = xml.chars().collect();
    attributes(&chars, tag_start)
        .into_iter()
        .find(|attribute| attribute.name == name)
}

/// Set one attribute on the element at `tag_start`, touching only its value
/// range (or inserting the attribute before the tag closes). `None` means the
/// offset is not a start tag.
pub fn set_attribute(xml: &str, tag_start: usize, name: &str, value: &str) -> Option<String> {
    let chars: Vec<char> = xml.chars().collect();
    // Only a real start tag: not a declaration, comment or closing tag.
    if chars.get(tag_start) != Some(&'<')
        || matches!(chars.get(tag_start + 1), Some('?') | Some('!') | Some('/'))
    {
        return None;
    }
    let escaped = escape_xml(value);
    let existing = attributes(&chars, tag_start)
        .into_iter()
        .find(|attribute| attribute.name == name);
    if let Some(attribute) = existing {
        // Replace only the value text; the quotes and the attribute name stay.
        let mut out: String = chars[..attribute.value_start].iter().collect();
        out.push_str(&escaped);
        out.extend(chars[attribute.value_end..].iter());
        return Some(out);
    }
    // Insert before the tag's `>` (or `/>`), replacing the whitespace there so
    // exactly one space separates it from the previous attribute.
    let (end, _) = start_tag(&chars, tag_start)?;
    let mut close = end - 1; // at '>'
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
    out.push_str(&escaped);
    out.push('"');
    out.extend(chars[close..].iter());
    Some(out)
}

/// True for an Android view id: a lowercase letter, then lowercase letters,
/// digits or `_`.
pub fn valid_id(id: &str) -> bool {
    let mut chars = id.chars();
    matches!(chars.next(), Some(first) if first.is_ascii_lowercase())
        && chars.all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '_')
}

/// Generate a unique, valid view id for the element at `tag_start`.
///
/// `hint` seeds the name when it is not empty; otherwise the tag name is used.
/// CamelCase becomes `snake_case`, separators collapse to `_`, a leading digit
/// gets a `view_` prefix, and `_2`, `_3`... is appended until no other element
/// in the document uses the id. The selected element's own id is ignored
/// because it is the one being replaced. Returns the bare id.
pub fn generate_id(xml: &str, tag_start: usize, hint: &str) -> Option<String> {
    let element = elements(xml)
        .into_iter()
        .find(|element| element.start == tag_start)?;
    let hint = hint.trim();
    let source = if hint.is_empty() {
        element.tag.as_str()
    } else {
        bare_id(hint)
    };
    let base = id_base(source);
    let used = existing_ids(xml, tag_start);
    let free = |candidate: &str| !used.iter().any(|id| id.eq_ignore_ascii_case(candidate));
    if free(&base) {
        return Some(base);
    }
    let mut suffix = 2u32;
    loop {
        let candidate = format!("{base}_{suffix}");
        if free(&candidate) {
            return Some(candidate);
        }
        suffix = suffix.checked_add(1)?;
    }
}

/// Generate an id and write it as `android:id="@+id/<id>"`.
///
/// `None` means `tag_start` is not a start tag. Existing ids elsewhere in the
/// document are never duplicated.
pub fn assign_id(xml: &str, tag_start: usize, hint: &str) -> Option<AssignedId> {
    let id = generate_id(xml, tag_start, hint)?;
    let xml = set_attribute(xml, tag_start, "android:id", &format!("@+id/{id}"))?;
    Some(AssignedId { id, xml })
}

/// Ids already used by elements other than the one at `skip`, lowercased.
fn existing_ids(xml: &str, skip: usize) -> Vec<String> {
    let chars: Vec<char> = xml.chars().collect();
    let mut ids = Vec::new();
    for element in elements(xml) {
        if element.start == skip {
            continue;
        }
        for attribute in attributes(&chars, element.start) {
            if attribute.name == "android:id" {
                ids.push(bare_id(&attribute.value).to_ascii_lowercase());
            }
        }
    }
    ids
}

/// Strip an id reference prefix (`@+id/`, `@id/`, framework ids).
fn bare_id(value: &str) -> &str {
    let value = value.trim();
    for prefix in ["@+android:id/", "@android:id/", "@+id/", "@id/"] {
        if let Some(rest) = value.strip_prefix(prefix) {
            return rest;
        }
    }
    value
}

/// Fold arbitrary text into a lowercase Android resource name.
fn id_base(source: &str) -> String {
    let name = source
        .rsplit(|ch| ch == '.' || ch == ':' || ch == '/')
        .next()
        .unwrap_or(source);
    let mut out = String::new();
    let mut previous_was_lower_or_digit = false;
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            if ch.is_ascii_uppercase() && previous_was_lower_or_digit && !out.ends_with('_') {
                out.push('_');
            }
            out.push(ch.to_ascii_lowercase());
            previous_was_lower_or_digit = ch.is_ascii_lowercase() || ch.is_ascii_digit();
        } else {
            if !out.is_empty() && !out.ends_with('_') {
                out.push('_');
            }
            previous_was_lower_or_digit = false;
        }
    }
    let mut out = out.trim_matches('_').to_string();
    if out.is_empty() {
        out.push_str("view");
    }
    if !out.starts_with(|ch: char| ch.is_ascii_alphabetic()) {
        out.insert_str(0, "view_");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const LAYOUT: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<!-- two buttons -->
<LinearLayout xmlns:android="http://schemas.android.com/apk/res/android"
    android:id="@+id/root"
    android:orientation="vertical">
    <Button android:id="@+id/first" android:text="Save" />
    <Button
        android:text="Save"
        android:padding="4dp" />
</LinearLayout>
"#;

    #[test]
    fn elements_are_found_in_order_with_ids() {
        let found = elements(LAYOUT);
        let tags: Vec<&str> = found.iter().map(|e| e.tag.as_str()).collect();
        // Closing tags are skipped: three start tags.
        assert_eq!(tags, vec!["LinearLayout", "Button", "Button"]);
        assert_eq!(found[0].id.as_deref(), Some("root"));
        assert_eq!(found[1].id.as_deref(), Some("first"));
        assert_eq!(found[2].id, None);
    }

    #[test]
    fn attributes_keep_namespaces_and_quotes() {
        let elements = elements(LAYOUT);
        let attrs = attribute(&LAYOUT, elements[0].start, "xmlns:android").unwrap();
        assert_eq!(attrs.value, "http://schemas.android.com/apk/res/android");
    }

    #[test]
    fn set_existing_attribute_changes_only_its_value() {
        let found = elements(LAYOUT);
        let second = &found[2];
        // Same-length value so the document length is a useful invariant.
        let updated = set_attribute(LAYOUT, second.start, "android:padding", "8dp").unwrap();
        assert!(updated.contains("android:padding=\"8dp\""));
        // The first button is untouched.
        assert_eq!(updated.matches("android:padding").count(), 1);
        // Everything outside the value is identical.
        let before: Vec<char> = LAYOUT.chars().collect();
        let after: Vec<char> = updated.chars().collect();
        assert_eq!(before.len(), after.len());
    }

    #[test]
    fn set_missing_attribute_inserts_before_the_tag_end() {
        let elements = elements(LAYOUT);
        let first = &elements[1];
        let updated = set_attribute(LAYOUT, first.start, "android:padding", "8dp").unwrap();
        assert!(updated.contains("android:padding=\"8dp\" />"));
    }

    #[test]
    fn set_on_self_closing_and_open_tags() {
        let xml = "<Button android:text=\"a\"/>";
        let found = elements(xml);
        let updated = set_attribute(xml, found[0].start, "android:text", "b").unwrap();
        assert_eq!(updated, "<Button android:text=\"b\"/>");

        let xml = "<LinearLayout android:orientation=\"vertical\">";
        let found = elements(xml);
        let updated = set_attribute(xml, found[0].start, "android:padding", "2dp").unwrap();
        assert_eq!(
            updated,
            "<LinearLayout android:orientation=\"vertical\" android:padding=\"2dp\">"
        );
    }

    #[test]
    fn values_are_escaped() {
        assert_eq!(escape_xml("a<b&c>\"d\""), "a&lt;b&amp;c&gt;&quot;d&quot;");
        let xml = "<TextView android:text=\"old\" />";
        let elements = elements(xml);
        let updated = set_attribute(xml, elements[0].start, "android:text", "a & b").unwrap();
        assert_eq!(updated, "<TextView android:text=\"a &amp; b\" />");
    }

    #[test]
    fn single_quotes_and_gt_inside_values_do_not_confuse_the_scan() {
        let xml = "<View android:tag='a > b' android:text=\"x\" />";
        let elements = elements(xml);
        assert_eq!(elements.len(), 1);
        let tag = attribute(xml, elements[0].start, "android:tag").unwrap();
        assert_eq!(tag.value, "a > b");
        let text = attribute(xml, elements[0].start, "android:text").unwrap();
        assert_eq!(text.value, "x");
    }

    #[test]
    fn bad_offsets_return_none() {
        assert!(set_attribute(LAYOUT, 0, "android:text", "x").is_none());
        assert!(attribute(LAYOUT, 0, "android:text").is_none());
    }

    #[test]
    fn assign_id_generates_and_writes_a_valid_id() {
        let found = elements(LAYOUT);
        let assigned = assign_id(LAYOUT, found[2].start, "").unwrap();
        assert_eq!(assigned.id, "button");
        assert!(valid_id(&assigned.id));
        assert!(assigned.xml.contains("android:id=\"@+id/button\""));
        // Existing ids are untouched and no id is duplicated.
        assert!(assigned.xml.contains("android:id=\"@+id/root\""));
        assert!(assigned.xml.contains("android:id=\"@+id/first\""));
        assert_eq!(assigned.xml.matches("android:id=").count(), 3);
    }

    #[test]
    fn generated_ids_avoid_collisions() {
        let xml = "<Button/><Button/>";
        let found = elements(xml);
        let first = assign_id(xml, found[0].start, "").unwrap();
        let found = elements(&first.xml);
        let second = assign_id(&first.xml, found[1].start, "").unwrap();
        assert_eq!(second.id, "button_2");
    }

    #[test]
    fn collision_sequence_skips_used_suffixes() {
        let xml = "<a android:id=\"@+id/button\"/><a android:id=\"@+id/button_2\"/><a/>";
        let found = elements(xml);
        assert_eq!(
            generate_id(xml, found[2].start, "button").as_deref(),
            Some("button_3")
        );
    }

    #[test]
    fn existing_id_prefixes_are_normalized() {
        let xml = "<a android:id=\"@id/button\"/><a android:id=\"@android:id/button\"/><a/>";
        let found = elements(xml);
        assert_eq!(
            generate_id(xml, found[2].start, "button").as_deref(),
            Some("button_2")
        );
    }

    #[test]
    fn selected_elements_own_id_is_replaceable() {
        let xml = "<Button android:id=\"@+id/button\"/>";
        let found = elements(xml);
        let assigned = assign_id(xml, found[0].start, "button").unwrap();
        assert_eq!(assigned.id, "button");
        assert_eq!(assigned.xml, xml);
    }

    #[test]
    fn hints_are_sanitized_to_valid_ids() {
        assert_eq!(
            generate_id("<View/>", 0, "Save Button!").as_deref(),
            Some("save_button")
        );
        assert_eq!(
            generate_id("<View/>", 0, "1st item").as_deref(),
            Some("view_1st_item")
        );
        assert_eq!(
            generate_id("<View/>", 0, "@+id/custom").as_deref(),
            Some("custom")
        );
        assert_eq!(generate_id("<View/>", 0, "café").as_deref(), Some("caf"));
    }

    #[test]
    fn custom_view_tags_become_snake_case() {
        assert_eq!(
            generate_id("<com.example.CustomView/>", 0, "").as_deref(),
            Some("custom_view")
        );
    }

    #[test]
    fn typed_ids_are_validated() {
        assert!(valid_id("button_2"));
        assert!(!valid_id(""));
        assert!(!valid_id("2button"));
        assert!(!valid_id("Button"));
        assert!(!valid_id("my-id"));
        assert!(!valid_id("my id"));
    }

    #[test]
    fn assign_id_rejects_non_element_offsets() {
        assert!(assign_id(LAYOUT, 0, "").is_none());
    }

    #[test]
    fn other_attribute_values_do_not_count_as_ids() {
        let xml = "<a android:text=\"@+id/button\"/><a/>";
        let found = elements(xml);
        assert_eq!(
            generate_id(xml, found[1].start, "button").as_deref(),
            Some("button")
        );
    }

    #[test]
    fn assign_id_inserts_into_an_open_tag() {
        let xml = "<LinearLayout android:orientation=\"vertical\">";
        let found = elements(xml);
        let assigned = assign_id(xml, found[0].start, "").unwrap();
        assert_eq!(assigned.id, "linear_layout");
        assert!(assigned.xml.contains("android:id=\"@+id/linear_layout\">"));
    }
}
