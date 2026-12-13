//! Insert a locale-specific quantity into an Android `<plurals>` resource.
//!
//! Android requires every `<plurals>` block to keep an `other` item, so this
//! module treats a missing `other` as an error rather than producing a resource
//! that would fail at build time. It is deliberately standalone: only `std` is
//! used, and text is handled as untrusted input - malformed input is an error,
//! never a panic.

/// Canonical Android plural quantities, in the order the platform documents.
pub fn quantities() -> &'static [&'static str] {
    &["zero", "one", "two", "few", "many", "other"]
}

/// Position of `quantity` in the canonical order; unknown names sort last.
fn rank(quantity: &str) -> usize {
    quantities()
        .iter()
        .position(|candidate| *candidate == quantity)
        .unwrap_or(usize::MAX)
}

/// Byte ranges of `<plurals>...</plurals>` blocks, as `(start, end)`.
fn plural_regions(text: &str) -> Vec<(usize, usize)> {
    let mut regions = Vec::new();
    let mut search = 0;
    while let Some(relative) = text[search..].find("<plurals") {
        let start = search + relative;
        if let Some(close_relative) = text[start..].find("</plurals>") {
            let end = start + close_relative;
            regions.push((start, end));
            search = end + "</plurals>".len();
        } else {
            // An unclosed block still owns the rest of the text.
            regions.push((start, text.len()));
            break;
        }
    }
    regions
}

/// Value of `name` in an XML start tag, accepting single or double quotes.
fn attribute(tag: &str, name: &str) -> Option<String> {
    let mut search = 0;
    while let Some(relative) = tag[search..].find(name) {
        let start = search + relative;
        // Only match a whole attribute name, not a suffix of another one.
        let boundary = start == 0
            || tag[..start]
                .chars()
                .next_back()
                .map_or(false, char::is_whitespace);
        if boundary {
            let after = tag[start + name.len()..].trim_start();
            if let Some(after) = after.strip_prefix('=') {
                let after = after.trim_start();
                let quote = after.chars().next().filter(|c| *c == '"' || *c == '\'');
                if let Some(quote) = quote {
                    let rest = &after[1..];
                    let end = rest.find(quote)?;
                    return Some(rest[..end].to_string());
                }
                // Unquoted attribute value: ends at whitespace or tag close.
                let end = after
                    .find(|c: char| c.is_whitespace() || c == '>')
                    .unwrap_or(after.len());
                return Some(after[..end].to_string());
            }
        }
        search = start + name.len();
    }
    None
}

/// `(quantity, value_start, value_end)` for every plural item, in document order.
fn item_spans(text: &str) -> Vec<(String, usize, usize)> {
    let mut items = Vec::new();
    for (region_start, region_end) in plural_regions(text) {
        let region = &text[region_start..region_end];
        let mut search = 0;
        while let Some(relative) = region[search..].find("<item") {
            let tag_start = search + relative;
            let name_end = tag_start + "<item".len();
            // Reject tags such as <items>, which share the prefix.
            let is_item = region[name_end..]
                .chars()
                .next()
                .map_or(false, |c| c.is_whitespace() || c == '>');
            if !is_item {
                search = name_end;
                continue;
            }
            let Some(tag_end_relative) = region[name_end..].find('>') else {
                break;
            };
            let tag_end = name_end + tag_end_relative + 1;
            let Some(quantity) = attribute(&region[tag_start..tag_end], "quantity") else {
                search = tag_end;
                continue;
            };
            let Some(close_relative) = region[tag_end..].find("</item>") else {
                break;
            };
            let value_end = tag_end + close_relative;
            items.push((quantity, region_start + tag_end, region_start + value_end));
            search = value_end + "</item>".len();
        }
    }
    items
}

/// Quantity/value pairs from `<plurals>` items, sorted by canonical quantity order.
pub fn parse(text: &str) -> Vec<(String, String)> {
    let mut items: Vec<(String, String)> = item_spans(text)
        .into_iter()
        .map(|(quantity, start, end)| (quantity, text[start..end].trim().to_string()))
        .collect();
    // Stable sort: items with the same (or unknown) quantity keep file order.
    items.sort_by_key(|(quantity, _)| rank(quantity));
    items
}

/// Whether the text contains the `other` item Android requires.
pub fn has_other(text: &str) -> bool {
    parse(text)
        .iter()
        .any(|(quantity, _)| quantity == "other")
}

/// Indentation of the first `<item>` line, when it starts its own line.
fn first_item_indent(text: &str) -> Option<String> {
    let start = text.find("<item")?;
    let line_start = text[..start].rfind('\n').map_or(0, |index| index + 1);
    let leading = &text[line_start..start];
    if leading.chars().all(char::is_whitespace) {
        Some(leading.to_string())
    } else {
        None
    }
}

/// Add an item line just before `</plurals>`, matching the file's indentation.
fn add_item(text: &str, quantity: &str, value: &str) -> Result<String, String> {
    let close = text
        .find("</plurals>")
        .ok_or_else(|| "input has no </plurals> closing tag".to_string())?;
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let line_start = text[..close].rfind('\n').map_or(0, |index| index + 1);
    let leading = &text[line_start..close];
    let item_indent =
        first_item_indent(text).unwrap_or_else(|| format!("{leading}    "));
    let item = format!("{item_indent}<item quantity=\"{quantity}\">{value}</item>");

    // On its own line the closing tag keeps its indentation, so insert at the
    // start of that line; inline, fall back to a new line before the tag.
    if leading.trim().is_empty() {
        Ok(format!(
            "{}{}{}{}",
            &text[..line_start],
            item,
            newline,
            &text[line_start..]
        ))
    } else {
        Ok(format!(
            "{}{}{}{}",
            &text[..close],
            newline,
            item,
            &text[close..]
        ))
    }
}

/// Replace an existing quantity item or add one, always keeping `other`.
pub fn insert(text: &str, quantity: &str, value: &str) -> Result<String, String> {
    if !quantities().contains(&quantity) {
        return Err(format!(
            "unknown quantity '{quantity}' (expected one of: {})",
            quantities().join(", ")
        ));
    }
    if !has_other(text) {
        return Err("input has no 'other' plural item".to_string());
    }

    let spans = item_spans(text);
    let updated = if let Some((_, start, end)) =
        spans.iter().find(|(existing, _, _)| existing == quantity)
    {
        format!("{}{}{}", &text[..*start], value, &text[*end..])
    } else {
        add_item(text, quantity, value)?
    };

    if !has_other(&updated) {
        return Err("result has no 'other' plural item".to_string());
    }
    Ok(updated)
}

/// One-line report such as `3 quantity(ies): one, other, two`.
pub fn summary(text: &str) -> String {
    let names: Vec<String> = parse(text)
        .into_iter()
        .map(|(quantity, _)| quantity)
        .collect();
    format!("{} quantity(ies): {}", names.len(), names.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;

    const BLOCK: &str = r#"<resources>
  <plurals name="count">
    <item quantity="other">%d items</item>
    <item quantity="one">%d item</item>
  </plurals>
</resources>
"#;

    #[test]
    fn parse_two_items_in_canonical_order() {
        assert_eq!(
            parse(BLOCK),
            vec![
                ("one".to_string(), "%d item".to_string()),
                ("other".to_string(), "%d items".to_string()),
            ]
        );
    }

    #[test]
    fn insert_adds_new_quantity() {
        let updated = insert(BLOCK, "two", "%d pairs").unwrap();
        assert!(updated.contains(r#"<item quantity="two">%d pairs</item>"#));
        let names: Vec<String> = parse(&updated)
            .into_iter()
            .map(|(quantity, _)| quantity)
            .collect();
        assert_eq!(names, vec!["one", "two", "other"]);
    }

    #[test]
    fn insert_replaces_existing_quantity() {
        let updated = insert(BLOCK, "one", "%d single").unwrap();
        assert!(updated.contains(r#"<item quantity="one">%d single</item>"#));
        assert!(!updated.contains("%d item<"));
        assert_eq!(
            parse(&updated)
                .iter()
                .filter(|(quantity, _)| quantity == "one")
                .count(),
            1
        );
    }

    #[test]
    fn insert_keeps_required_other_entry() {
        let updated = insert(BLOCK, "few", "%d few").unwrap();
        assert!(updated.contains(r#"<item quantity="other">%d items</item>"#));
        assert!(has_other(&updated));
    }

    #[test]
    fn insert_errors_when_other_missing() {
        let text = "<plurals name=\"count\">\n  <item quantity=\"one\">%d item</item>\n</plurals>\n";
        assert!(insert(text, "two", "%d pairs").is_err());
    }

    #[test]
    fn insert_errors_for_unknown_quantity() {
        assert!(insert(BLOCK, "lots", "x").is_err());
    }

    #[test]
    fn has_other_detects_required_entry() {
        assert!(has_other(BLOCK));
        assert!(!has_other("<plurals name=\"count\"></plurals>"));
        assert!(!has_other(""));
    }

    #[test]
    fn summary_lists_quantities_in_canonical_order() {
        let updated = insert(BLOCK, "two", "%d pairs").unwrap();
        assert_eq!(summary(&updated), "3 quantity(ies): one, two, other");
        assert_eq!(summary(""), "0 quantity(ies): ");
    }

    #[test]
    fn insert_errors_on_empty_text() {
        assert!(insert("", "one", "x").is_err());
    }
}
