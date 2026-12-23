//! Line-oriented text operations: sort, dedupe, trim, indent and line endings.
//!
//! The editor buffer stores text with `\n` endings, so every operation here
//! treats CRLF, LF and a lone CR as one logical line break and re-emits `\n`.
//! [`convert_line_endings`] is the explicit way to pick a different style.
//!
//! All operations preserve the final-line-break property: text that ended with
//! a line break still does. Rewriting a selection must never silently glue the
//! last line onto whatever follows it.

use std::collections::HashSet;

/// Split `text` into line bodies plus whether it ended with a line break.
///
/// Hand-rolled instead of `str::lines` because that only splits on `\n` (and
/// strips one CR before it), leaving a lone `\r` from old Mac files inside a
/// line. The trailing flag is separate from the bodies so a final break is not
/// mistaken for an extra empty line.
fn split_lines(text: &str) -> (Vec<&str>, bool) {
    let bytes = text.as_bytes();
    let mut lines = Vec::new();
    let mut start = 0;
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'\r' => {
                lines.push(&text[start..index]);
                // CRLF is one break, not two.
                index += if bytes.get(index + 1) == Some(&b'\n') {
                    2
                } else {
                    1
                };
                start = index;
            }
            b'\n' => {
                lines.push(&text[start..index]);
                index += 1;
                start = index;
            }
            _ => index += 1,
        }
    }
    if start < bytes.len() {
        lines.push(&text[start..]);
    }
    let trailing = text.ends_with('\n') || text.ends_with('\r');
    (lines, trailing)
}

/// Join line bodies with `ending`, re-adding the final break if the input had one.
fn join_lines<S: AsRef<str>>(lines: &[S], trailing: bool, ending: &str) -> String {
    let mut out = String::new();
    for (index, line) in lines.iter().enumerate() {
        if index > 0 {
            out.push_str(ending);
        }
        out.push_str(line.as_ref());
    }
    if trailing {
        out.push_str(ending);
    }
    out
}

/// Sort lines ascending. Equal lines keep their input order (stable sort).
pub fn sort_lines(text: &str, case_sensitive: bool) -> String {
    let (mut lines, trailing) = split_lines(text);
    if case_sensitive {
        lines.sort();
    } else {
        // Compare lowercased keys, not the lines themselves, so "Apple" and
        // "apple" tie and the stable sort keeps whichever came first.
        lines.sort_by_key(|line| line.to_lowercase());
    }
    join_lines(&lines, trailing, "\n")
}

/// Sort lines descending; ties keep their input order like [`sort_lines`].
pub fn sort_lines_descending(text: &str, case_sensitive: bool) -> String {
    let (mut lines, trailing) = split_lines(text);
    if case_sensitive {
        // Reversed comparator rather than reversing the result: reversing
        // would also reverse equal lines and lose stability.
        lines.sort_by(|a, b| b.cmp(a));
    } else {
        lines.sort_by_key(|a| std::cmp::Reverse(a.to_lowercase()));
    }
    join_lines(&lines, trailing, "\n")
}

/// Drop later copies of a line, keeping the first occurrence in place.
pub fn remove_duplicate_lines(text: &str) -> String {
    let (lines, trailing) = split_lines(text);
    let mut seen = HashSet::new();
    let unique: Vec<&str> = lines
        .into_iter()
        .filter(|line| seen.insert(*line))
        .collect();
    join_lines(&unique, trailing, "\n")
}

/// Strip spaces and tabs before each line break and at the very end.
pub fn trim_trailing_whitespace(text: &str) -> String {
    let (lines, trailing) = split_lines(text);
    let trimmed: Vec<&str> = lines
        .iter()
        .map(|line| line.trim_end_matches([' ', '\t']))
        .collect();
    join_lines(&trimmed, trailing, "\n")
}

/// Normalize every CRLF/LF/CR break to `\r\n` (`crlf`) or `\n`.
pub fn convert_line_endings(text: &str, crlf: bool) -> String {
    let (lines, trailing) = split_lines(text);
    let ending = if crlf { "\r\n" } else { "\n" };
    join_lines(&lines, trailing, ending)
}

/// Add `unit` in front of every non-empty line, or remove one leading `unit`.
///
/// Unindenting only removes an exact unit at the start: a line indented with
/// fewer spaces than the unit is left alone rather than half-eaten, because
/// shrinking indentation by a partial unit usually breaks alignment.
pub fn indent_lines(text: &str, unit: &str, unindent: bool) -> String {
    let (lines, trailing) = split_lines(text);
    let changed: Vec<String> = lines
        .into_iter()
        .map(|line| {
            if line.is_empty() {
                return String::new();
            }
            if unindent {
                line.strip_prefix(unit).unwrap_or(line).to_string()
            } else {
                format!("{unit}{line}")
            }
        })
        .collect();
    join_lines(&changed, trailing, "\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_input_stays_empty() {
        assert_eq!(sort_lines("", true), "");
        assert_eq!(sort_lines_descending("", true), "");
        assert_eq!(remove_duplicate_lines(""), "");
        assert_eq!(trim_trailing_whitespace(""), "");
        assert_eq!(convert_line_endings("", true), "");
        assert_eq!(indent_lines("", "  ", false), "");
        assert_eq!(indent_lines("", "  ", true), "");
    }

    #[test]
    fn every_operation_preserves_a_trailing_newline() {
        let text = "b\na\n";
        let outputs = [
            sort_lines(text, true),
            sort_lines_descending(text, true),
            remove_duplicate_lines(text),
            trim_trailing_whitespace(text),
            convert_line_endings(text, true),
            indent_lines(text, "  ", false),
            indent_lines(text, "  ", true),
        ];
        for output in outputs {
            assert!(output.ends_with('\n'), "lost trailing newline: {output:?}");
        }
    }

    #[test]
    fn every_operation_preserves_absence_of_a_trailing_newline() {
        let text = "b\na";
        let outputs = [
            sort_lines(text, true),
            sort_lines_descending(text, true),
            remove_duplicate_lines(text),
            trim_trailing_whitespace(text),
            convert_line_endings(text, true),
            indent_lines(text, "  ", false),
            indent_lines(text, "  ", true),
        ];
        for output in outputs {
            assert!(
                !output.ends_with('\n') && !output.ends_with('\r'),
                "invented a trailing break: {output:?}"
            );
        }
    }

    #[test]
    fn sort_lines_is_ascending_and_stable() {
        assert_eq!(sort_lines("b\nA\na\n", true), "A\na\nb\n");
        // "a" and "A" tie when case is ignored, so their order must not flip.
        assert_eq!(sort_lines("a\nA\n", false), "a\nA\n");
    }

    #[test]
    fn sort_lines_handles_unicode_and_mixed_endings() {
        let text = "éclair\r\napple\nüber\r";
        assert_eq!(sort_lines(text, true), "apple\néclair\nüber\n");
    }

    #[test]
    fn sort_lines_descending_is_descending_and_stable() {
        assert_eq!(sort_lines_descending("b\nA\na\n", true), "b\na\nA\n");
        assert_eq!(sort_lines_descending("a\nA\n", false), "a\nA\n");
    }

    #[test]
    fn remove_duplicate_lines_keeps_the_first_occurrence() {
        assert_eq!(remove_duplicate_lines("b\na\nb\nc\na\n"), "b\na\nc\n");
    }

    #[test]
    fn remove_duplicate_lines_handles_blank_lines_and_mixed_endings() {
        // Blank lines are lines too: only the first one survives.
        assert_eq!(remove_duplicate_lines("a\r\n\r\nb\n\r\na"), "a\n\nb");
    }

    #[test]
    fn remove_duplicate_lines_compares_unicode_exactly() {
        assert_eq!(remove_duplicate_lines("héllo\nhéllo\n🌍\n"), "héllo\n🌍\n");
    }

    #[test]
    fn trim_trailing_whitespace_strips_before_newlines_and_at_the_end() {
        assert_eq!(trim_trailing_whitespace("a  \nb\t\t\nc   "), "a\nb\nc");
    }

    #[test]
    fn trim_trailing_whitespace_handles_mixed_endings_and_keeps_the_last_break() {
        assert_eq!(trim_trailing_whitespace("a \t\r\nb \r c  \n"), "a\nb\n c\n");
    }

    #[test]
    fn convert_line_endings_normalizes_mixed_input_to_crlf() {
        assert_eq!(
            convert_line_endings("a\nb\r\nc\rd", true),
            "a\r\nb\r\nc\r\nd"
        );
    }

    #[test]
    fn convert_line_endings_normalizes_mixed_input_to_lf() {
        assert_eq!(
            convert_line_endings("a\r\nb\rc\nd\r\n", false),
            "a\nb\nc\nd\n"
        );
    }

    #[test]
    fn convert_line_endings_keeps_an_existing_trailing_break() {
        assert_eq!(convert_line_endings("a\r", true), "a\r\n");
        assert_eq!(convert_line_endings("a\r\n", false), "a\n");
    }

    #[test]
    fn indent_lines_adds_one_unit_to_non_empty_lines() {
        assert_eq!(indent_lines("a\n\nb\n", "  ", false), "  a\n\n  b\n");
    }

    #[test]
    fn indent_lines_removes_one_unit() {
        assert_eq!(indent_lines("  a\n\n  b\n", "  ", true), "a\n\nb\n");
    }

    #[test]
    fn indent_lines_unindent_leaves_a_partial_unit_alone() {
        // Half a unit is not a unit: do not eat indentation the user did not ask for.
        assert_eq!(indent_lines(" a\n", "    ", true), " a\n");
    }

    #[test]
    fn indent_lines_works_with_tabs_unicode_and_mixed_endings() {
        let text = "α\r\nβ\r";
        assert_eq!(indent_lines(text, "\t", false), "\tα\n\tβ\n");
        assert_eq!(indent_lines("\tα\n\tβ\n", "\t", true), "α\nβ\n");
    }
}
