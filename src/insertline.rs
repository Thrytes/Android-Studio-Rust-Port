//! Insert line above/below (parity catalog RS-437).
//!
//! Shift+Enter in the middle of a statement opens an indented blank line
//! instead of splitting the statement, matching Android Studio's "Insert line
//! above". The new line copies the leading spaces/tabs of the caret's line and
//! the caret lands at the end of that indentation, ready for typing.
//!
//! Offsets are character offsets, matching the editor's caret model: the
//! buffer may hold multi-byte characters, so an offset is converted to a byte
//! index only at the point where a slice is taken. The inserted line break
//! follows the document: CRLF when it already uses Windows endings.

/// Character offset of the start of the line containing `caret`.
///
/// A caret past the end is clamped to the last line; a caret sitting on a
/// line break still belongs to the line before it.
pub fn line_start(text: &str, caret: usize) -> usize {
    let caret = caret.min(text.chars().count());
    let mut start = 0;
    for (index, ch) in text.chars().enumerate().take(caret) {
        if ch == '\n' {
            start = index + 1;
        }
    }
    start
}

/// Leading spaces and tabs of `line`.
pub fn indent_of(line: &str) -> String {
    line.chars()
        .take_while(|ch| *ch == ' ' || *ch == '\t')
        .collect()
}

/// Insert an indented blank line above the caret's line.
///
/// Returns the new text and the caret at the end of the inserted indentation.
pub fn insert_above(text: &str, caret: usize) -> (String, usize) {
    let start = line_start(text, caret);
    let indent = indent_of(line_at(text, caret));
    let indent_len = indent.chars().count();
    let byte = byte_of(text, start);

    let mut out = String::with_capacity(text.len() + indent.len() + 2);
    out.push_str(&text[..byte]);
    out.push_str(&indent);
    out.push_str(line_break(text));
    out.push_str(&text[byte..]);

    // The caret sits after the copied indent, before the new line break.
    (out, start + indent_len)
}

/// Insert an indented blank line below the caret's line.
///
/// Returns the new text and the caret at the end of the inserted indentation.
pub fn insert_below(text: &str, caret: usize) -> (String, usize) {
    let total = text.chars().count();
    let end = line_end(text, caret);
    let indent = indent_of(line_at(text, caret));
    let indent_len = indent.chars().count();
    let newline = line_break(text);
    let has_break = end < total;
    // Insert after the existing line break when there is one; the last line
    // without a break first needs one before the new line.
    let at = if has_break { end + 1 } else { end };
    let byte = byte_of(text, at);

    let mut out = String::with_capacity(text.len() + indent.len() + 2);
    out.push_str(&text[..byte]);
    if has_break {
        out.push_str(&indent);
        out.push_str(newline);
    } else {
        out.push_str(newline);
        out.push_str(&indent);
    }
    out.push_str(&text[byte..]);

    let new_start = at
        + if has_break {
            0
        } else {
            newline.chars().count()
        };
    (out, new_start + indent_len)
}

/// One-line description of the caret position, e.g. `line 3 of 10, indent 4`.
///
/// The line count includes a trailing empty line after a final line break,
/// like the editor's own line numbers.
pub fn summary(text: &str, caret: usize) -> String {
    let caret = caret.min(text.chars().count());
    let before = text.chars().take(caret).filter(|ch| *ch == '\n').count();
    let total = text.chars().filter(|ch| *ch == '\n').count() + 1;
    let indent = indent_of(line_at(text, caret)).chars().count();
    format!("line {} of {}, indent {}", before + 1, total, indent)
}

/// Line break this document already uses: CRLF when present, LF otherwise.
fn line_break(text: &str) -> &'static str {
    if text.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    }
}

/// Byte index of a character offset, clamped to the end of `text`.
///
/// Slicing needs bytes while the editor speaks characters; converting at the
/// boundary keeps multi-byte characters intact.
fn byte_of(text: &str, char_offset: usize) -> usize {
    text.char_indices()
        .nth(char_offset)
        .map_or(text.len(), |(byte, _)| byte)
}

/// Character offset just past the end of the caret's line, excluding the
/// line break itself.
fn line_end(text: &str, caret: usize) -> usize {
    let total = text.chars().count();
    let caret = caret.min(total);
    text.chars()
        .enumerate()
        .skip(caret)
        .find(|(_, ch)| *ch == '\n')
        .map_or(total, |(index, _)| index)
}

/// Body of the caret's line, without its line break.
fn line_at(text: &str, caret: usize) -> &str {
    let start = line_start(text, caret);
    let end = line_end(text, caret);
    &text[byte_of(text, start)..byte_of(text, end)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_start_from_the_middle_of_a_line() {
        let text = "first\n  second\nthird";
        assert_eq!(line_start(text, 9), 6);
        assert_eq!(line_start(text, 6), 6);
        // A caret on the line break still belongs to the line before it.
        assert_eq!(line_start(text, 5), 0);
    }

    #[test]
    fn line_start_clamps_past_the_end() {
        let text = "a\nb";
        assert_eq!(line_start(text, 0), 0);
        assert_eq!(line_start(text, 2), 2);
        assert_eq!(line_start(text, 99), 2);
    }

    #[test]
    fn indent_reads_spaces_and_tabs() {
        assert_eq!(indent_of("    let x = 1;"), "    ");
        assert_eq!(indent_of("\t\tfn main() {"), "\t\t");
        assert_eq!(indent_of(" \t mixed"), " \t ");
        assert_eq!(indent_of("no indent"), "");
        assert_eq!(indent_of(""), "");
    }

    #[test]
    fn insert_above_from_the_middle_of_a_statement() {
        let text = "fn main() {\n    let x = 1;\n}";
        let (out, caret) = insert_above(text, 20);
        assert_eq!(out, "fn main() {\n    \n    let x = 1;\n}");
        assert_eq!(caret, 16);
    }

    #[test]
    fn insert_above_at_line_start() {
        let text = "    foo\nbar";
        let (out, caret) = insert_above(text, 4);
        assert_eq!(out, "    \n    foo\nbar");
        assert_eq!(caret, 4);
    }

    #[test]
    fn insert_below_middle_line() {
        let text = "  foo\n  bar\nbaz";
        let (out, caret) = insert_below(text, 8);
        assert_eq!(out, "  foo\n  bar\n  \nbaz");
        assert_eq!(caret, 14);
    }

    #[test]
    fn insert_below_last_line_without_break() {
        let text = "  foo";
        let (out, caret) = insert_below(text, 3);
        assert_eq!(out, "  foo\n  ");
        assert_eq!(caret, 8);
    }

    #[test]
    fn indentation_is_copied_from_the_caret_line() {
        let text = "\tif x {\n\t\tbody();\n\t}";
        let (out, _) = insert_above(text, 12);
        assert_eq!(out, "\tif x {\n\t\t\n\t\tbody();\n\t}");
        let (out, _) = insert_below(text, 12);
        assert_eq!(out, "\tif x {\n\t\tbody();\n\t\t\n\t}");
    }

    #[test]
    fn caret_lands_at_the_end_of_the_new_indent() {
        let text = "    one\n    two";
        let (out, caret) = insert_above(text, 12);
        assert_eq!(out, "    one\n    \n    two");
        assert_eq!(caret, 12);
        assert!(out[..caret].ends_with("    "));
        assert!(out[caret..].starts_with('\n'));
    }

    #[test]
    fn crlf_documents_keep_windows_endings() {
        let text = "fn main() {\r\n    let x = 1;\r\n}";
        let (out, caret) = insert_above(text, 22);
        assert_eq!(out, "fn main() {\r\n    \r\n    let x = 1;\r\n}");
        assert_eq!(caret, 17);
        let (out, caret) = insert_below(text, 22);
        assert_eq!(out, "fn main() {\r\n    let x = 1;\r\n    \r\n}");
        assert_eq!(caret, 33);
    }

    #[test]
    fn summary_reports_line_total_and_indent() {
        let text = "one\n  two\nthree";
        assert_eq!(summary(text, 0), "line 1 of 3, indent 0");
        assert_eq!(summary(text, 5), "line 2 of 3, indent 2");
        assert_eq!(summary(text, 11), "line 3 of 3, indent 0");
        // A final break shows the editor's trailing empty line.
        assert_eq!(summary("one\n", 4), "line 2 of 2, indent 0");
    }

    #[test]
    fn first_and_last_line() {
        let text = "  first\nsecond\n  last";
        // First line: the blank line goes above everything.
        let (out, caret) = insert_above(text, 3);
        assert_eq!(out, "  \n  first\nsecond\n  last");
        assert_eq!(caret, 2);
        // Last line: the blank line goes below everything, with its indent.
        let (out, caret) = insert_below(text, 15);
        assert_eq!(out, "  first\nsecond\n  last\n  ");
        assert_eq!(caret, 24);
    }

    #[test]
    fn offsets_are_characters_not_bytes() {
        // Each emoji is one character but four UTF-8 bytes.
        let text = "😀\n  😀x";
        assert_eq!(line_start(text, 3), 2);
        let (out, caret) = insert_above(text, 4);
        assert_eq!(out, "😀\n  \n  😀x");
        assert_eq!(caret, 4);
    }
}
