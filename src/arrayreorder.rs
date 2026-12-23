//! Reorder `<string-array>` items and report the runtime index order.
//!
//! Android resolves string-array items by position, so the index a resource
//! lookup returns is simply the order the `<item>` elements appear in the XML.
//! This module parses that order, moves one item without disturbing the other
//! entries, and describes the index -> value mapping.
//!
//! Standalone by design: it uses only `std` and no crate-level helpers, so it
//! can be compiled as its own crate root (`rustc --test src/arrayreorder.rs`).

/// Values of the first `<string-array>`, in document order and trimmed.
pub fn parse(text: &str) -> Vec<String> {
    let Some((start, end)) = array_bounds(text) else {
        return Vec::new();
    };
    let body = &text[start..end];
    item_spans(body)
        .into_iter()
        .map(|(_, value_start, value_end, _)| body[value_start..value_end].trim().to_string())
        .collect()
}

/// Move the item at `from` to `to`, keeping every other item.
///
/// Only item blocks change places: the separators between slots stay where
/// they are, so the document keeps its original indentation and line layout.
pub fn move_item(text: &str, from: usize, to: usize) -> Result<String, String> {
    let Some((start, end)) = array_bounds(text) else {
        return Err("no <string-array> element found".to_string());
    };
    let body = &text[start..end];
    let spans = item_spans(body);
    let len = spans.len();

    if from >= len {
        return Err(format!(
            "from index {from} is out of range for {len} item(s)"
        ));
    }
    if to >= len {
        return Err(format!("to index {to} is out of range for {len} item(s)"));
    }
    if from == to {
        // Nothing moves; returning the input verbatim avoids reformatting.
        return Ok(text.to_string());
    }

    // Slot -> source item. Slots are positions in the original layout, so
    // separators can be reused even when the moved items have different sizes.
    let mut order: Vec<usize> = (0..len).collect();
    let moved = order.remove(from);
    order.insert(to, moved);

    let mut reordered = String::with_capacity(body.len());
    for (slot, &source) in order.iter().enumerate() {
        let separator_start = if slot == 0 { 0 } else { spans[slot - 1].3 };
        reordered.push_str(&body[separator_start..spans[slot].0]);
        reordered.push_str(&body[spans[source].0..spans[source].3]);
    }
    // Whatever followed the last item (usually the closing tag's indent).
    reordered.push_str(&body[spans[len - 1].3..]);

    let mut out = String::with_capacity(text.len());
    out.push_str(&text[..start]);
    out.push_str(&reordered);
    out.push_str(&text[end..]);
    Ok(out)
}

/// Pair every item with its zero-based runtime index.
pub fn index_order(items: &[String]) -> Vec<(usize, String)> {
    items
        .iter()
        .enumerate()
        .map(|(index, item)| (index, item.clone()))
        .collect()
}

/// Check that the text holds exactly one `<string-array>` and that it closes.
pub fn validate(text: &str) -> Result<(), String> {
    let opens = text.matches("<string-array").count();
    let closes = text.matches("</string-array>").count();

    if opens == 0 {
        return Err("missing <string-array> element".to_string());
    }
    if opens > 1 {
        return Err(format!("expected one <string-array>, found {opens}"));
    }
    if closes == 0 {
        return Err("missing </string-array> closing tag".to_string());
    }
    if closes > 1 {
        return Err(format!("expected one </string-array>, found {closes}"));
    }
    // Counts alone would accept a closing tag placed before the opening one.
    let open = text.find("<string-array").unwrap_or(0);
    let close = text.find("</string-array>").unwrap_or(0);
    if close < open {
        return Err("</string-array> appears before <string-array>".to_string());
    }
    Ok(())
}

/// One-line description: `3 item(s): 0 = a, 1 = b, 2 = c`.
pub fn summary(text: &str) -> String {
    let items = parse(text);
    let listed = index_order(&items)
        .into_iter()
        .map(|(index, item)| format!("{index} = {item}"))
        .collect::<Vec<_>>()
        .join(", ");
    if listed.is_empty() {
        format!("{} item(s):", items.len())
    } else {
        format!("{} item(s): {listed}", items.len())
    }
}

/// Byte range of the first array's body, between its opening and closing tags.
fn array_bounds(text: &str) -> Option<(usize, usize)> {
    let open = text.find("<string-array")?;
    // Skip the rest of the opening tag; attributes may contain spaces.
    let body_start = open + text[open..].find('>')? + 1;
    let body_len = text[body_start..].find("</string-array>")?;
    Some((body_start, body_start + body_len))
}

/// Byte spans of each `<item ...>value</item>` inside an array body, as
/// `(item_start, value_start, value_end, item_end)`.
///
/// Items may carry attributes (`translatable="false"`), so the value starts
/// after the start tag's `>` rather than after a fixed `<item>` length.
fn item_spans(body: &str) -> Vec<(usize, usize, usize, usize)> {
    let mut spans = Vec::new();
    let mut rest = 0;
    while let Some(open) = body[rest..].find("<item") {
        let open = rest + open;
        let after = open + "<item".len();
        // Reject tags such as <items>, which share the prefix.
        let is_item = body[after..]
            .chars()
            .next()
            .is_some_and(|c| c.is_whitespace() || c == '>');
        if !is_item {
            rest = after;
            continue;
        }
        let Some(tag_end) = body[after..].find('>') else {
            break;
        };
        let value_start = after + tag_end + 1;
        let Some(close) = body[value_start..].find("</item>") else {
            // An unclosed item is left out rather than guessed at.
            break;
        };
        let value_end = value_start + close;
        let end = value_end + "</item>".len();
        spans.push((open, value_start, value_end, end));
        rest = end;
    }
    spans
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<resources>
    <string-array name="letters">
        <item>a</item>
        <item>b</item>
        <item>c</item>
    </string-array>
</resources>"#;

    fn strings(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| (*item).to_string()).collect()
    }

    #[test]
    fn parse_three_items() {
        assert_eq!(parse(SAMPLE), strings(&["a", "b", "c"]));
    }

    #[test]
    fn move_middle_to_first() {
        let moved = move_item(SAMPLE, 1, 0).expect("move should succeed");
        assert_eq!(parse(&moved), strings(&["b", "a", "c"]));
    }

    #[test]
    fn move_first_to_last() {
        let moved = move_item(SAMPLE, 0, 2).expect("move should succeed");
        assert_eq!(parse(&moved), strings(&["b", "c", "a"]));
    }

    #[test]
    fn move_out_of_range_is_err() {
        assert!(move_item(SAMPLE, 0, 3).is_err());
        assert!(move_item(SAMPLE, 3, 0).is_err());
    }

    #[test]
    fn index_order_pairs_position_with_item() {
        let items = strings(&["a", "b", "c"]);
        assert_eq!(
            index_order(&items),
            vec![
                (0, "a".to_string()),
                (1, "b".to_string()),
                (2, "c".to_string()),
            ]
        );
    }

    #[test]
    fn validate_accepts_one_closed_array() {
        assert!(validate(SAMPLE).is_ok());
    }

    #[test]
    fn validate_rejects_missing_close() {
        assert!(validate("<string-array name=\"x\"><item>a</item>").is_err());
    }

    #[test]
    fn summary_lists_index_and_value() {
        assert_eq!(summary(SAMPLE), "3 item(s): 0 = a, 1 = b, 2 = c");
    }

    #[test]
    fn empty_text_is_handled() {
        assert!(parse("").is_empty());
        assert_eq!(summary(""), "0 item(s):");
        assert!(validate("").is_err());
        assert!(move_item("", 0, 0).is_err());
    }

    #[test]
    fn items_with_attributes_are_reordered_too() {
        let text = "<resources>\n    <string-array name=\"x\">\n        <item translatable=\"false\">a</item>\n        <item>b</item>\n    </string-array>\n</resources>";
        assert_eq!(parse(text), strings(&["a", "b"]));
        let moved = move_item(text, 1, 0).expect("move should succeed");
        assert_eq!(parse(&moved), strings(&["b", "a"]));
        assert!(
            moved.contains("<item translatable=\"false\">a</item>"),
            "{moved}"
        );
    }
}
