//! Duplicate string detection for heap captures (RS-659).
//!
//! A supported heap capture lists one object per line as `id "value"`, for
//! example `456 "hello"`. The value is quoted and may contain escaped quotes
//! (`\"`), so the closing quote is the last quote on the line rather than the
//! first one after the opening quote. Tools here group equal values so the
//! same text stored in several objects can be reported once with all of its
//! object IDs.

use std::collections::{BTreeMap, BTreeSet};

/// One string object from a heap capture.
pub struct StringObject {
    pub id: u64,
    pub value: String,
}

/// Parse `id "value"` lines into string objects, sorted by id.
///
/// Lines that do not have a numeric id followed by a quoted value are
/// skipped: captures mix object kinds and only the string records matter
/// here. Sorting by id makes the result independent of capture order.
pub fn parse(text: &str) -> Vec<StringObject> {
    let mut objects: Vec<StringObject> = text.lines().filter_map(parse_line).collect();
    objects.sort_by_key(|object| object.id);
    objects
}

fn parse_line(line: &str) -> Option<StringObject> {
    let line = line.trim();
    let (id, rest) = line.split_once(|ch: char| ch.is_whitespace())?;
    let id: u64 = id.parse().ok()?;
    let value = quoted(rest.trim())?;
    Some(StringObject { id, value })
}

/// Read a quoted value, unescaping it.
fn quoted(text: &str) -> Option<String> {
    let text = text.strip_prefix('"')?;
    // The last quote closes the value; escaped quotes inside are still part
    // of it, so searching from the end is what makes them safe.
    let end = text.rfind('"')?;
    Some(unescape(&text[..end]))
}

fn unescape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        match chars.next() {
            // Heap captures escape the quote and the backslash itself.
            Some('"') => out.push('"'),
            Some('\\') => out.push('\\'),
            // Unknown escapes keep their backslash so no data is lost.
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out
}

/// Group equal values, returning each value with its distinct sorted ids.
///
/// Only groups with more than one object are returned. A `BTreeMap` of
/// `BTreeSet`s gives sorted values and sorted ids without a second pass.
pub fn duplicates(objects: &[StringObject]) -> Vec<(String, Vec<u64>)> {
    let mut groups: BTreeMap<&str, BTreeSet<u64>> = BTreeMap::new();
    for object in objects {
        groups
            .entry(object.value.as_str())
            .or_default()
            .insert(object.id);
    }
    groups
        .into_iter()
        .filter(|(_, ids)| ids.len() > 1)
        .map(|(value, ids)| (value.to_string(), ids.into_iter().collect()))
        .collect()
}

/// Number of unique string values.
pub fn distinct(objects: &[StringObject]) -> usize {
    let values: BTreeSet<&str> = objects.iter().map(|object| object.value.as_str()).collect();
    values.len()
}

/// Estimated bytes held by the string values themselves.
///
/// Counts characters, not encoded bytes: the estimate is about the text
/// content, and callers compare it across objects rather than against a
/// real allocator size.
pub fn total_bytes_estimate(objects: &[StringObject]) -> u64 {
    objects
        .iter()
        .map(|object| object.value.chars().count() as u64)
        .sum()
}

/// One-line overview: `5 string(s), 3 distinct, 2 duplicate group(s)`.
pub fn summary(objects: &[StringObject]) -> String {
    format!(
        "{} string(s), {} distinct, {} duplicate group(s)",
        objects.len(),
        distinct(objects),
        duplicates(objects).len()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn object(id: u64, value: &str) -> StringObject {
        StringObject {
            id,
            value: value.to_string(),
        }
    }

    #[test]
    fn parse_sorts_by_id() {
        let parsed = parse("9 \"b\"\n3 \"a\"\n");
        let ids: Vec<u64> = parsed.iter().map(|object| object.id).collect();
        let values: Vec<&str> = parsed.iter().map(|object| object.value.as_str()).collect();
        assert_eq!(ids, vec![3, 9]);
        assert_eq!(values, vec!["a", "b"]);
    }

    #[test]
    fn parse_handles_escaped_quote() {
        let parsed = parse("7 \"say \\\"hi\\\"\"\n");
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].id, 7);
        assert_eq!(parsed[0].value, "say \"hi\"");
    }

    #[test]
    fn duplicates_groups_equal_values() {
        let objects = vec![
            object(3, "x"),
            object(2, "x"),
            object(4, "y"),
            object(1, "y"),
            object(5, "z"),
        ];
        assert_eq!(
            duplicates(&objects),
            vec![("x".to_string(), vec![2, 3]), ("y".to_string(), vec![1, 4]),]
        );
    }

    #[test]
    fn duplicates_none_when_values_differ() {
        let objects = vec![object(1, "a"), object(2, "b"), object(3, "c")];
        assert!(duplicates(&objects).is_empty());
    }

    #[test]
    fn distinct_counts_unique_values() {
        let objects = vec![
            object(1, "x"),
            object(2, "y"),
            object(3, "y"),
            object(4, "z"),
        ];
        assert_eq!(distinct(&objects), 3);
    }

    #[test]
    fn total_bytes_estimate_counts_chars() {
        let objects = vec![object(1, "abc"), object(2, ""), object(3, "de")];
        assert_eq!(total_bytes_estimate(&objects), 5);

        // A multi-byte character counts once: the estimate is text length.
        let unicode = vec![object(1, "ñ")];
        assert_eq!(total_bytes_estimate(&unicode), 1);
    }

    #[test]
    fn summary_reports_counts() {
        let objects = vec![
            object(1, "x"),
            object(2, "x"),
            object(3, "y"),
            object(4, "y"),
            object(5, "z"),
        ];
        assert_eq!(
            summary(&objects),
            "5 string(s), 3 distinct, 2 duplicate group(s)"
        );
    }

    #[test]
    fn empty_input_yields_empty_results() {
        let objects = parse("");
        assert!(objects.is_empty());
        assert!(duplicates(&objects).is_empty());
        assert_eq!(distinct(&objects), 0);
        assert_eq!(total_bytes_estimate(&objects), 0);
        assert_eq!(
            summary(&objects),
            "0 string(s), 0 distinct, 0 duplicate group(s)"
        );
    }
}
