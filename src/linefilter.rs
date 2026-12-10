//! IntelliJ-style "Filter lines" editor actions.
//!
//! Every surviving line is copied together with its original terminator, so
//! filtering a CRLF file does not silently rewrite it to LF. Matching looks at
//! the line body only: the terminator (including CRLF's `\r`) never
//! participates. Keeping the terminator attached also means the filter never
//! invents a final newline - the last kept line carries the ending it had.
//!
//! The query is a plain substring, not a regex: the editor action treats what
//! the user typed literally. An empty query is a no-op.

/// Keep only lines whose body contains `query`.
pub fn keep_lines_containing(text: &str, query: &str, case_sensitive: bool) -> String {
    filter_lines(text, query, case_sensitive, true)
}

/// Remove lines whose body contains `query`.
pub fn remove_lines_containing(text: &str, query: &str, case_sensitive: bool) -> String {
    filter_lines(text, query, case_sensitive, false)
}

/// Shared walk: `keep_matches` selects which side of the filter survives.
fn filter_lines(text: &str, query: &str, case_sensitive: bool, keep_matches: bool) -> String {
    if query.is_empty() {
        return text.to_string();
    }
    // Fold the query once, not once per line. Lowercasing is std's simple case
    // mapping, which is enough for an editor substring filter.
    let folded_query = if case_sensitive {
        None
    } else {
        Some(query.to_lowercase())
    };
    let mut out = String::with_capacity(text.len());
    for (body, terminator) in split_lines(text) {
        let matches = match &folded_query {
            Some(folded) => body.to_lowercase().contains(folded),
            None => body.contains(query),
        };
        if matches == keep_matches {
            out.push_str(body);
            out.push_str(terminator);
        }
    }
    out
}

/// Split into `(body, terminator)` pairs.
///
/// Hand-rolled instead of `str::lines` because the terminator must stay
/// attached to its line: it is the part that preserves the file's line-ending
/// style. LF, CRLF and a lone CR are each one break, never two.
fn split_lines(text: &str) -> Vec<(&str, &str)> {
    let bytes = text.as_bytes();
    let mut lines = Vec::new();
    let mut start = 0;
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'\r' => {
                let body_end = index;
                index += if bytes.get(index + 1) == Some(&b'\n') {
                    2
                } else {
                    1
                };
                lines.push((&text[start..body_end], &text[body_end..index]));
                start = index;
            }
            b'\n' => {
                let body_end = index;
                index += 1;
                lines.push((&text[start..body_end], &text[body_end..index]));
                start = index;
            }
            _ => index += 1,
        }
    }
    // A trailing break was already consumed as the previous line's
    // terminator; only a non-empty remainder forms one more line.
    if start < bytes.len() {
        lines.push((&text[start..], ""));
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    const BLOCK: &str = "alpha\nBeta value\ngamma\nbeta again";

    #[test]
    fn keep_lines_containing_filters_a_mixed_block() {
        assert_eq!(
            keep_lines_containing(BLOCK, "beta", false),
            "Beta value\nbeta again"
        );
        assert_eq!(keep_lines_containing(BLOCK, "beta", true), "beta again");
    }

    #[test]
    fn remove_lines_containing_filters_a_mixed_block() {
        // `gamma` keeps the newline that separated it from the removed last
        // line, so the result still ends with a break.
        assert_eq!(
            remove_lines_containing(BLOCK, "beta", false),
            "alpha\ngamma\n"
        );
        assert_eq!(
            remove_lines_containing(BLOCK, "beta", true),
            "alpha\nBeta value\ngamma\n"
        );
    }

    #[test]
    fn empty_query_returns_the_text_unchanged() {
        assert_eq!(keep_lines_containing(BLOCK, "", true), BLOCK);
        assert_eq!(remove_lines_containing(BLOCK, "", false), BLOCK);
        assert_eq!(keep_lines_containing("", "", true), "");
    }

    #[test]
    fn matching_respects_case_sensitivity() {
        let text = "Apple\napple\n";
        assert_eq!(keep_lines_containing(text, "Apple", true), "Apple\n");
        assert_eq!(
            keep_lines_containing(text, "Apple", false),
            "Apple\napple\n"
        );
    }

    #[test]
    fn crlf_lines_keep_their_terminators_and_match_without_the_cr() {
        let text = "first\r\nsecond\r\nthird\r\n";
        assert_eq!(
            keep_lines_containing(text, "second", true),
            "second\r\n"
        );
        assert_eq!(
            remove_lines_containing(text, "second", true),
            "first\r\nthird\r\n"
        );
        // The CR belongs to the terminator, so it is not part of the match.
        assert_eq!(keep_lines_containing(text, "second\r", true), "");
    }

    #[test]
    fn no_match_keeps_nothing_or_removes_everything() {
        let text = "one\ntwo\n";
        assert_eq!(keep_lines_containing(text, "missing", true), "");
        assert_eq!(remove_lines_containing(text, "missing", true), text);
    }

    #[test]
    fn unicode_is_matched_as_text_not_bytes() {
        let text = "café\nCAFÉ\nnaïve\n";
        assert_eq!(keep_lines_containing(text, "é", true), "café\n");
        assert_eq!(
            keep_lines_containing(text, "é", false),
            "café\nCAFÉ\n"
        );
        assert_eq!(keep_lines_containing(text, "ï", true), "naïve\n");
    }

    #[test]
    fn the_final_newline_follows_the_last_kept_line() {
        // The last line is kept, so its own newline survives.
        assert_eq!(
            keep_lines_containing("drop\nkeep\n", "keep", true),
            "keep\n"
        );
        // The last line had no newline; filtering must not invent one.
        assert_eq!(keep_lines_containing("drop\nkeep", "keep", true), "keep");
        // Removing the final line leaves the earlier line's terminator intact.
        assert_eq!(
            remove_lines_containing("keep\ndrop\n", "drop", true),
            "keep\n"
        );
    }
}
