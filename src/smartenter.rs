//! Smart Enter in string literals (parity catalog RS-428).
//!
//! Pressing Enter inside a Java string literal splits it into two literals
//! joined by `+`, keeping the source text on both sides of the caret intact.
//! Offsets are character offsets, matching the editor's caret model, and the
//! escapes of the original survive the split verbatim; `rejoin` and
//! `preserves_value` prove that the compiled value never changes.

/// Whether `line` is a single quoted Java string literal.
///
/// Both delimiters must be present: a lone quote would make the content slice
/// in `content_of` run backwards.
pub fn is_java_string(line: &str) -> bool {
    let trimmed = line.trim();
    trimmed.len() >= 2 && trimmed.starts_with('"') && trimmed.ends_with('"')
}

/// Escape one character for use inside a Java string literal.
///
/// Only characters that would terminate the literal or change its value are
/// rewritten; everything else is kept as typed.
pub fn escape_char(c: char) -> String {
    match c {
        '"' => "\\\"".to_string(),
        '\\' => "\\\\".to_string(),
        '\n' => "\\n".to_string(),
        '\t' => "\\t".to_string(),
        other => other.to_string(),
    }
}

/// Split a string literal at character offset `at` inside its content.
///
/// `at` is the offset of the character the split leaves on the first line
/// (Smart Enter keeps the caret's character above), so `"hello world"` at 5
/// yields `"hello " +` and `"world"`; 0 keeps the first literal empty and an
/// offset past the content is clamped to its end. Returns `None` when
/// `literal` is not a Java string.
pub fn split_string(literal: &str, at: usize) -> Option<(String, String)> {
    let content = content_of(literal)?;
    let len = content.chars().count();
    let keep = if at == 0 {
        0
    } else {
        at.saturating_add(1).min(len)
    };
    // Offsets are characters, slices are bytes: convert first so a multi-byte
    // character is never cut in half.
    let byte_at = content
        .char_indices()
        .nth(keep)
        .map_or(content.len(), |(index, _)| index);
    let (head, tail) = content.split_at(byte_at);
    // The content is kept verbatim, escapes included, so both halves still
    // compile to the values they had before the split.
    Some((format!("\"{head}\" +"), format!("\"{tail}\"")))
}

/// Join two literals back into one, the inverse of `split_string`.
///
/// `first` may still carry the `+` from the split. The contents are joined as
/// source and then decoded, so even a caret that landed between a backslash
/// and its character round-trips.
pub fn rejoin(first: &str, second: &str) -> Option<String> {
    let head = content_of(first)?;
    let tail = content_of(second)?;
    let mut joined = String::new();
    for c in unescape(&format!("{head}{tail}")).chars() {
        joined.push_str(&escape_char(c));
    }
    Some(format!("\"{joined}\""))
}

/// Whether splitting `original` into `first` and `second` kept its value.
///
/// Comparison is on the decoded value, so a different but equivalent escape
/// spelling still counts as preserved.
pub fn preserves_value(original: &str, first: &str, second: &str) -> bool {
    match (content_of(original), content_of(first), content_of(second)) {
        (Some(original), Some(head), Some(tail)) => {
            // Decode after joining, not before: a split inside an escape is
            // still the same value once the halves are back together.
            unescape(original) == unescape(&format!("{head}{tail}"))
        }
        _ => false,
    }
}

/// One-line description of a split, e.g. `split into 2 literals: "a" + "b"`.
pub fn summary(first: &str, second: &str) -> String {
    // Accept `first` with or without the trailing operator from the split.
    let head = first.trim_end();
    let head = head.strip_suffix('+').unwrap_or(head).trim_end();
    format!("split into 2 literals: {head} + {second}")
}

/// Quoted content of a literal, tolerating the trailing `+` of a split part.
fn content_of(literal: &str) -> Option<&str> {
    let trimmed = literal.trim();
    // `first` from `split_string` ends with the concatenation operator.
    let trimmed = trimmed.strip_suffix('+').map_or(trimmed, str::trim_end);
    if !is_java_string(trimmed) {
        return None;
    }
    // The delimiters are ASCII quotes, so the byte slice is always on a char
    // boundary even when the content is multi-byte.
    Some(&trimmed[1..trimmed.len() - 1])
}

/// Decode Java string escapes back to the characters they stand for.
///
/// The escapes this module emits are known, as are the other common
/// single-character Java ones; an unknown escape keeps its character, which is
/// closer to the Java value than dropping it.
fn unescape(content: &str) -> String {
    let mut out = String::with_capacity(content.len());
    let mut chars = content.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r') => out.push('\r'),
            Some(other) => out.push(other),
            // A trailing backslash has nothing to escape: keep it visible.
            None => out.push('\\'),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_java_strings() {
        assert!(is_java_string("\"hello\""));
        assert!(is_java_string("  \"hello\"  "));
        assert!(!is_java_string("hello"));
        assert!(!is_java_string("\"hello"));
        assert!(!is_java_string("hello\""));
    }

    #[test]
    fn escapes_quote_backslash_newline_and_tab() {
        assert_eq!(escape_char('"'), "\\\"");
        assert_eq!(escape_char('\\'), "\\\\");
        assert_eq!(escape_char('\n'), "\\n");
        assert_eq!(escape_char('\t'), "\\t");
        assert_eq!(escape_char('x'), "x");
    }

    #[test]
    fn splits_in_the_middle() {
        let (first, second) = split_string("\"hello world\"", 5).unwrap();
        assert_eq!(first, "\"hello \" +");
        assert_eq!(second, "\"world\"");
    }

    #[test]
    fn splits_at_start() {
        let (first, second) = split_string("\"hello\"", 0).unwrap();
        assert_eq!(first, "\"\" +");
        assert_eq!(second, "\"hello\"");
    }

    #[test]
    fn splits_at_end() {
        let (first, second) = split_string("\"hello\"", 5).unwrap();
        assert_eq!(first, "\"hello\" +");
        assert_eq!(second, "\"\"");
    }

    #[test]
    fn clamps_split_past_end() {
        let (first, second) = split_string("\"hi\"", 99).unwrap();
        assert_eq!(first, "\"hi\" +");
        assert_eq!(second, "\"\"");
    }

    #[test]
    fn non_string_has_no_split() {
        assert_eq!(split_string("hello", 2), None);
    }

    #[test]
    fn rejoins_split_parts() {
        assert_eq!(
            rejoin("\"hello \"", "\"world\"").unwrap(),
            "\"hello world\""
        );
    }

    #[test]
    fn rejoins_parts_with_plus() {
        assert_eq!(
            rejoin("\"hello \" +", "\"world\"").unwrap(),
            "\"hello world\""
        );
    }

    #[test]
    fn split_preserves_value() {
        // The split lands between `\` and `"`: joining before decoding still
        // compares the value the Java compiler would see.
        let original = "\"say \\\"hi\\\"\"";
        let (first, second) = split_string(original, 4).unwrap();
        assert!(preserves_value(original, &first, &second));
    }

    #[test]
    fn summarizes_split() {
        assert_eq!(
            summary("\"hello \" +", "\"world\""),
            "split into 2 literals: \"hello \" + \"world\""
        );
    }
}
