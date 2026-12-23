//! Assign a view id to an element in an Android layout.
//!
//! The "Assign a view ID" action derives an id from the view type, makes it
//! unique in the document and writes it as `android:id="@+id/..."`. The id
//! must be a valid Java identifier because aapt exposes it as an `R.id`
//! field, so the same rules are checked here before anything is written.
//!
//! Offsets are CHARACTER offsets, matching the editor caret model used by the
//! rest of the project; byte offsets would drift once a layout contains
//! non-ASCII text.
//!
//! This module is std-only and self-contained so it can be compiled and tested
//! on its own (`rustc --edition 2021 --test src/viewid.rs`).

/// One attribute of a start tag, as character ranges into the document.
#[derive(Clone, Debug)]
struct Attribute {
    /// Attribute name, e.g. `android:id`.
    name: String,
    /// First character of the name.
    start: usize,
    /// Just after the closing quote (or after the name for a boolean
    /// attribute), so replacing `start..end` removes the whole attribute.
    end: usize,
    /// First character of the text between the quotes.
    value_start: usize,
    /// Just after the text between the quotes.
    value_end: usize,
}

/// Every id referenced in `xml`, as bare names.
///
/// Both `@+id/name` (a declaration) and `@id/name` (a reference) count; the
/// result is sorted and deduplicated so it can be used directly for
/// uniqueness checks.
pub fn existing_ids(xml: &str) -> Vec<String> {
    let chars: Vec<char> = xml.chars().collect();
    id_names(&chars, None)
}

/// Id names in the document, skipping tokens that start inside `skip`.
///
/// `skip` is the value range of the element's own `android:id`: that value is
/// about to be replaced, so it must not force a `_2` suffix on itself.
fn id_names(chars: &[char], skip: Option<(usize, usize)>) -> Vec<String> {
    let mut names = Vec::new();
    let mut index = 0;
    while index < chars.len() {
        let prefix_len = if starts_with(chars, index, "@+id/") {
            Some("@+id/".len())
        } else if starts_with(chars, index, "@id/") {
            Some("@id/".len())
        } else {
            None
        };
        let Some(prefix_len) = prefix_len else {
            index += 1;
            continue;
        };
        let name_start = index + prefix_len;
        let mut end = name_start;
        while end < chars.len() && is_id_char(chars[end]) {
            end += 1;
        }
        let skipped = skip.is_some_and(|(start, stop)| index >= start && index < stop);
        if !skipped && end > name_start {
            names.push(chars[name_start..end].iter().collect());
        }
        // Jump past the name so a prefix inside it cannot be matched again.
        index = end;
    }
    names.sort();
    names.dedup();
    names
}

/// Whether `needle` occurs in `chars` at `at`.
fn starts_with(chars: &[char], at: usize, needle: &str) -> bool {
    needle
        .chars()
        .enumerate()
        .all(|(offset, ch)| chars.get(at + offset) == Some(&ch))
}

/// Characters an id name may contain.
fn is_id_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_'
}

/// A unique id for `tag`, avoiding every name in `existing`.
///
/// `textView` and `TextView` both become `text_view`; when that is taken the
/// suffix counts up (`text_view_2`, `text_view_3`, ...).
pub fn suggest(tag: &str, existing: &[String]) -> String {
    let base = base_id(tag);
    if !existing.iter().any(|id| id == &base) {
        return base;
    }
    // Why: `_1` would read like a deliberate sequence, so the first
    // alternative is `_2`.
    let mut suffix = 2u32;
    loop {
        let candidate = format!("{base}_{suffix}");
        if !existing.iter().any(|id| id == &candidate) {
            return candidate;
        }
        suffix += 1;
    }
}

/// The first candidate for a tag: snake_case, made into a legal identifier.
fn base_id(tag: &str) -> String {
    let mut base = snake_case(tag);
    if base.is_empty() {
        // Why: a tag made only of separators must still produce a usable id.
        base.push_str("view");
    }
    if base.starts_with(|ch: char| ch.is_ascii_digit()) {
        // Java identifiers cannot start with a digit.
        base.insert_str(0, "view_");
    }
    if validate(&base).is_err() {
        // Why: a view called `Class` would otherwise suggest the Java
        // keyword `class`, which cannot become an `R.id` field.
        base.push_str("_view");
    }
    base
}

/// `TextView` / `textView` -> `text_view`.
///
/// A qualified tag (`androidx.constraintlayout.widget.ConstraintLayout`)
/// keeps only its last segment; dots, spaces and dashes collapse into one
/// underscore.
fn snake_case(tag: &str) -> String {
    let simple = tag.rsplit('.').next().unwrap_or(tag);
    let chars: Vec<char> = simple.chars().collect();
    let mut out = String::new();
    for (index, &current) in chars.iter().enumerate() {
        if current.is_ascii_uppercase() {
            if index > 0 && needs_underscore(&chars, index) {
                out.push('_');
            }
            out.push(current.to_ascii_lowercase());
        } else if current.is_ascii_alphanumeric() {
            out.push(current.to_ascii_lowercase());
        } else if !out.is_empty() && !out.ends_with('_') {
            out.push('_');
        }
    }
    out.trim_end_matches('_').to_string()
}

/// Whether the uppercase character at `index` starts a new word.
fn needs_underscore(chars: &[char], index: usize) -> bool {
    let previous = chars[index - 1];
    let next_is_lower = chars
        .get(index + 1)
        .is_some_and(|next| next.is_ascii_lowercase());
    previous.is_ascii_lowercase()
        || previous.is_ascii_digit()
        || (previous.is_ascii_uppercase() && next_is_lower)
}

/// Check that `id` can be written as an `R.id` field.
///
/// Java identifier rules: a letter, `_` or `$` first, then letters, digits,
/// `_` or `$`; reserved words and literals are rejected.
pub fn validate(id: &str) -> Result<(), String> {
    let mut chars = id.chars();
    let Some(first) = chars.next() else {
        return Err("id must not be empty".to_string());
    };
    if !(first.is_alphabetic() || first == '_' || first == '$') {
        return Err(format!(
            "id must start with a letter, '_' or '$', not '{}'",
            first
        ));
    }
    for ch in chars {
        if !(ch.is_alphanumeric() || ch == '_' || ch == '$') {
            return Err(format!("id must not contain '{}'", ch));
        }
    }
    if JAVA_RESERVED.contains(&id) {
        return Err(format!("'{}' is reserved in Java", id));
    }
    Ok(())
}

/// Java keywords and literals, plus `_` which is reserved since Java 9.
const JAVA_RESERVED: &[&str] = &[
    "abstract",
    "assert",
    "boolean",
    "break",
    "byte",
    "case",
    "catch",
    "char",
    "class",
    "const",
    "continue",
    "default",
    "do",
    "double",
    "else",
    "enum",
    "extends",
    "final",
    "finally",
    "float",
    "for",
    "goto",
    "if",
    "implements",
    "import",
    "instanceof",
    "int",
    "interface",
    "long",
    "native",
    "new",
    "package",
    "private",
    "protected",
    "public",
    "return",
    "short",
    "static",
    "strictfp",
    "super",
    "switch",
    "synchronized",
    "this",
    "throw",
    "throws",
    "transient",
    "try",
    "void",
    "volatile",
    "while",
    "true",
    "false",
    "null",
    "_",
];

/// Assign a unique `android:id` to the element starting at `element_start`.
///
/// `element_start` is the character offset of the element's `<`. The id is
/// derived from `tag` (`TextView` -> `text_view`) and made unique against
/// every other id in the document. An existing `android:id` on the element is
/// replaced; its own name is not counted, so re-assigning the same view keeps
/// its id instead of producing `text_view_2`.
///
/// Returns `(id, updated_xml)`, or `None` when the offset is not the start of
/// an element.
pub fn assign(xml: &str, element_start: usize, tag: &str) -> Option<(String, String)> {
    let chars: Vec<char> = xml.chars().collect();
    if chars.get(element_start) != Some(&'<') {
        return None;
    }
    // Why: declarations, comments and closing tags have no attributes to
    // assign, and a tag needs a name before an attribute can follow it.
    if matches!(
        chars.get(element_start + 1),
        Some('?') | Some('!') | Some('/') | Some('>')
    ) || chars
        .get(element_start + 1)
        .is_none_or(|ch| ch.is_whitespace())
    {
        return None;
    }
    let tag_end = start_tag(&chars, element_start)?;
    let attrs = attributes(&chars, element_start);
    let existing = attrs
        .iter()
        .find(|attribute| attribute.name == "android:id");
    // Why: the attribute is about to be replaced, so its own id must not
    // force a suffix on the generated one.
    let taken = id_names(
        &chars,
        existing.map(|attribute| (attribute.value_start, attribute.value_end)),
    );
    let id = suggest(tag, &taken);
    let attribute_text = format!("android:id=\"@+id/{}\"", id);
    let updated = if let Some(attribute) = existing {
        // Replace the whole attribute so quotes and spacing are normalized
        // to exactly `android:id="@+id/..."`.
        let mut out: String = chars[..attribute.start].iter().collect();
        out.push_str(&attribute_text);
        out.extend(chars[attribute.end..].iter());
        out
    } else {
        // Insert before the closing `>` or `/>`, keeping the whitespace and
        // indentation that already precedes it.
        let mut close = tag_end - 1; // at '>'
        if close > element_start && chars[close - 1] == '/' {
            close -= 1;
        }
        let mut at = close;
        while at > element_start && chars[at - 1].is_whitespace() {
            at -= 1;
        }
        let mut out: String = chars[..at].iter().collect();
        out.push(' ');
        out.push_str(&attribute_text);
        out.extend(chars[at..].iter());
        out
    };
    Some((id, updated))
}

/// End offset (just after `>`) of the start tag at `tag_start`, quote-aware.
fn start_tag(chars: &[char], tag_start: usize) -> Option<usize> {
    let mut index = tag_start + 1;
    // Skip the tag name.
    while index < chars.len() && !chars[index].is_whitespace() && !matches!(chars[index], '>' | '/')
    {
        index += 1;
    }
    let mut quote: Option<char> = None;
    while index < chars.len() {
        let ch = chars[index];
        match quote {
            // Why: `>` inside an attribute value is legal XML and must not
            // end the tag.
            Some(q) if ch == q => quote = None,
            Some(_) => {}
            None if ch == '"' || ch == '\'' => quote = Some(ch),
            None if ch == '>' => return Some(index + 1),
            None => {}
        }
        index += 1;
    }
    None
}

/// Attributes of the start tag at `tag_start`, with character ranges.
fn attributes(chars: &[char], tag_start: usize) -> Vec<Attribute> {
    let mut out = Vec::new();
    let mut index = tag_start + 1;
    // Skip the tag name.
    while index < chars.len() && !chars[index].is_whitespace() && !matches!(chars[index], '>' | '/')
    {
        index += 1;
    }
    while index < chars.len() {
        while index < chars.len() && chars[index].is_whitespace() {
            index += 1;
        }
        if index >= chars.len() || matches!(chars[index], '>' | '/') {
            break;
        }
        let start = index;
        while index < chars.len()
            && !chars[index].is_whitespace()
            && !matches!(chars[index], '=' | '>' | '/')
        {
            index += 1;
        }
        let name_end = index;
        let name: String = chars[start..name_end].iter().collect();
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
                start,
                end: name_end,
                value_start: name_end,
                value_end: name_end,
            });
            continue;
        }
        index += 1;
        while index < chars.len() && chars[index].is_whitespace() {
            index += 1;
        }
        let Some(quote) = chars
            .get(index)
            .copied()
            .filter(|c| *c == '"' || *c == '\'')
        else {
            out.push(Attribute {
                name,
                start,
                end: index,
                value_start: index,
                value_end: index,
            });
            continue;
        };
        index += 1;
        let value_start = index;
        while index < chars.len() && chars[index] != quote {
            index += 1;
        }
        let value_end = index;
        if index < chars.len() {
            index += 1; // Past the closing quote.
        }
        out.push(Attribute {
            name,
            start,
            end: index,
            value_start,
            value_end,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Character offset of `needle` in `text`.
    fn at(text: &str, needle: &str) -> usize {
        text[..text.find(needle).expect("needle in text")]
            .chars()
            .count()
    }

    #[test]
    fn existing_ids_reads_both_forms_sorted_and_deduped() {
        let xml = r#"<A android:id="@+id/zebra" />
<B android:id="@id/alpha" />
<C android:id="@+id/zebra" />
<D android:id="@id/middle" />"#;
        assert_eq!(existing_ids(xml), vec!["alpha", "middle", "zebra"]);
    }

    #[test]
    fn suggest_uses_snake_case() {
        assert_eq!(suggest("TextView", &[]), "text_view");
        assert_eq!(suggest("textView", &[]), "text_view");
        assert_eq!(suggest("ImageButton", &[]), "image_button");
        assert_eq!(
            suggest("androidx.constraintlayout.widget.ConstraintLayout", &[]),
            "constraint_layout"
        );
        // A Java keyword gets a suffix so the result is still a legal id.
        assert_eq!(suggest("Class", &[]), "class_view");
    }

    #[test]
    fn suggest_counts_up_when_taken() {
        let taken = vec!["text_view".to_string()];
        assert_eq!(suggest("TextView", &taken), "text_view_2");
        let taken = vec!["text_view".to_string(), "text_view_2".to_string()];
        assert_eq!(suggest("TextView", &taken), "text_view_3");
    }

    #[test]
    fn assign_inserts_missing_id() {
        let xml = "<LinearLayout>\n    <Button android:text=\"Save\" />\n</LinearLayout>";
        let start = at(xml, "<Button");
        let (id, updated) = assign(xml, start, "Button").unwrap();
        assert_eq!(id, "button");
        assert_eq!(
            updated,
            "<LinearLayout>\n    <Button android:text=\"Save\" android:id=\"@+id/button\" />\n</LinearLayout>"
        );
    }

    #[test]
    fn assign_replaces_existing_id() {
        let xml = r#"<TextView android:id="@id/old" android:text="Hi" />"#;
        let (id, updated) = assign(xml, 0, "TextView").unwrap();
        assert_eq!(id, "text_view");
        assert_eq!(
            updated,
            r#"<TextView android:id="@+id/text_view" android:text="Hi" />"#
        );
    }

    #[test]
    fn assign_avoids_other_ids_but_not_its_own() {
        let xml = r#"<TextView android:id="@+id/text_view" /><TextView />"#;
        // Re-assigning the first element keeps its own name...
        let (id, _) = assign(xml, 0, "TextView").unwrap();
        assert_eq!(id, "text_view");
        // ...while the second element must not reuse it.
        let start = at(xml, "<TextView />");
        let (id, updated) = assign(xml, start, "TextView").unwrap();
        assert_eq!(id, "text_view_2");
        assert!(updated.contains(r#"android:id="@+id/text_view_2""#));
    }

    #[test]
    fn assign_rejects_offsets_that_are_not_an_element_start() {
        let xml = "<Button />";
        assert!(assign(xml, 100, "Button").is_none());
        assert!(assign(xml, 1, "Button").is_none());
        assert!(assign("</Button>", 0, "Button").is_none());
        assert!(assign(r#"<?xml version="1.0"?>"#, 0, "View").is_none());
    }

    #[test]
    fn assign_uses_character_offsets() {
        // The comment holds a multi-byte character, so byte and character
        // offsets differ; the editor speaks characters.
        let xml = "<!-- é --><Button />";
        let start = at(xml, "<Button");
        assert_ne!(start, xml.find("<Button").unwrap());
        let (id, updated) = assign(xml, start, "Button").unwrap();
        assert_eq!(id, "button");
        assert_eq!(updated, "<!-- é --><Button android:id=\"@+id/button\" />");
    }

    #[test]
    fn validate_accepts_java_identifiers() {
        for id in ["button", "textView", "view_2", "_private", "a1", "$id"] {
            assert!(validate(id).is_ok(), "{id} should be valid");
        }
    }

    #[test]
    fn validate_rejects_bad_ids() {
        for id in ["", "2fast", "my-id", "@+id/button", "has space", "class"] {
            assert!(validate(id).is_err(), "{id} should be invalid");
        }
    }

    #[test]
    fn empty_xml_has_nothing_to_assign() {
        assert!(existing_ids("").is_empty());
        assert!(assign("", 0, "Button").is_none());
        assert_eq!(suggest("Button", &[]), "button");
    }
}
