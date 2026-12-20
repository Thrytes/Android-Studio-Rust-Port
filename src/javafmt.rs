//! Context-aware JVM formatting for the editor's Reformat Code command.
//!
//! `format_java` re-indents a whole document by brace depth, while
//! `format_selection` formats only the selected lines and splices the result
//! back into the untouched document, so the surrounding source stays
//! byte-identical. Braces inside strings, characters, text blocks and comments
//! never affect the depth, and a prefix/suffix line comparison feeds the
//! status message shown after formatting.
//!
//! `format_kotlin` and `format_kotlin_selection` reuse the same brace scanner
//! (Kotlin raw strings are the scanner's text-block state) but keep every line
//! that starts inside a raw string byte-for-byte, because whitespace there is
//! part of the string value.
//!
//! Selection offsets are character offsets (Unicode scalar values), matching
//! what the editor reports for a caret or selection range.

const INDENT: &str = "    ";

/// Format a whole Java document with four-space brace indentation.
///
/// Every line keeps its content apart from leading indentation and trailing
/// whitespace. Runs of blank lines collapse to a single blank line, and the
/// presence of a final line break is preserved.
pub fn format_java(text: &str) -> String {
    format_block(text, Scanner::new(0))
}

/// Format only the lines touched by `start..end` and leave the rest alone.
///
/// `start` and `end` are character offsets; the range is expanded to whole
/// lines. The returned document keeps the prefix before the first selected
/// line and the suffix after the last selected line byte-identical, and the
/// selected block is indented relative to the brace depth already open at
/// that point.
pub fn format_selection(text: &str, start: usize, end: usize) -> String {
    splice_selection(text, start, end, format_block)
}

/// Format a whole Kotlin document with four-space brace indentation.
///
/// The scanner treats Kotlin raw strings (`"""`) like Java text blocks, so
/// braces inside them never change the depth. Lines inside a raw string are
/// kept byte-for-byte: their whitespace is part of the string value.
pub fn format_kotlin(text: &str) -> String {
    format_block_kotlin(text, Scanner::new(0))
}

/// Format only the Kotlin lines touched by `start..end`, leaving the rest alone.
///
/// Like [`format_selection`] the range expands to whole lines and the prefix
/// and suffix stay byte-identical; raw string contents are never edited.
pub fn format_kotlin_selection(text: &str, start: usize, end: usize) -> String {
    splice_selection(text, start, end, format_block_kotlin)
}

/// Splice the formatted selected lines back into the untouched document.
fn splice_selection(
    text: &str,
    start: usize,
    end: usize,
    format: impl Fn(&str, Scanner) -> String,
) -> String {
    let (first, last) = selected_lines(text, start, end);
    let spans = line_spans(text);
    let (Some(&(block_start, _)), Some(&(_, block_end))) =
        (spans.get(first - 1), spans.get(last - 1))
    else {
        return text.to_string();
    };

    let mut scanner = Scanner::new(0);
    scanner.feed(&text[..block_start]);
    let formatted = format(&text[block_start..block_end], scanner);

    let mut out = String::with_capacity(text.len());
    out.push_str(&text[..block_start]);
    out.push_str(&formatted);
    out.push_str(&text[block_end..]);
    out
}

/// Return the 1-based, inclusive line range covered by `start..end`.
///
/// Offsets are character offsets and are clamped to the document. An empty
/// range selects the line containing `start`, which lets the editor format the
/// current line when the caret sits on it.
pub fn selected_lines(text: &str, start: usize, end: usize) -> (usize, usize) {
    let (start, end) = if start <= end {
        (start, end)
    } else {
        (end, start)
    };
    let start_byte = char_offset_to_byte(text, start);
    let end_byte = char_offset_to_byte(text, end);
    let first = line_number_at(text, start_byte);
    let last_byte = if end_byte > start_byte {
        end_byte - 1
    } else {
        start_byte
    };
    (first, line_number_at(text, last_byte))
}

/// Map a file path to the editor language id it should be formatted as.
pub fn language_of(path: &str) -> &'static str {
    let Some((_, extension)) = path.rsplit_once('.') else {
        return "unknown";
    };
    match extension.to_ascii_lowercase().as_str() {
        "java" => "java",
        "kt" | "kts" => "kotlin",
        "xml" => "xml",
        _ => "unknown",
    }
}

/// Summarize the line diff between two documents for the status bar.
///
/// Common leading and trailing lines are ignored; the remaining block is
/// reported as the larger of the removed and added line counts, so replacing
/// one line with another counts as one changed line.
pub fn summary(before: &str, after: &str) -> String {
    let old: Vec<&str> = before.lines().collect();
    let new: Vec<&str> = after.lines().collect();
    let prefix = old
        .iter()
        .zip(new.iter())
        .take_while(|(a, b)| a == b)
        .count();
    let suffix = old[prefix..]
        .iter()
        .rev()
        .zip(new[prefix..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let removed = old.len() - prefix - suffix;
    let added = new.len() - prefix - suffix;
    format!("{} line(s) changed", removed.max(added))
}

/// Re-indent `text` starting from the depth and lexical state in `scanner`.
fn format_block(text: &str, mut scanner: Scanner) -> String {
    let final_newline = text.ends_with('\n');
    let mut lines: Vec<String> = Vec::new();
    let mut blank_pending = false;

    for raw in text.split('\n') {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        let content = line.trim();
        if content.is_empty() {
            // Only remember a blank when it separates real content; leading
            // and trailing blank lines are dropped.
            if !lines.is_empty() {
                blank_pending = true;
            }
            continue;
        }
        if blank_pending {
            lines.push(String::new());
            blank_pending = false;
        }

        let indent = if content.starts_with('}') {
            scanner.depth.saturating_sub(1)
        } else {
            scanner.depth
        };
        scanner.feed(content);

        let mut formatted = String::with_capacity(indent * INDENT.len() + content.len());
        for _ in 0..indent {
            formatted.push_str(INDENT);
        }
        formatted.push_str(content);
        lines.push(formatted);
    }

    let mut result = lines.join("\n");
    if result.is_empty() {
        return if final_newline && !text.is_empty() {
            "\n".to_string()
        } else {
            String::new()
        };
    }
    if final_newline {
        result.push('\n');
    }
    result
}

/// Re-indent Kotlin `text` without ever editing a raw string's contents.
///
/// Only leading whitespace is replaced on ordinary lines; trailing whitespace
/// is kept because it can be the start of a raw string's value. A line that
/// begins inside a raw string is copied through untouched, blank lines
/// included.
fn format_block_kotlin(text: &str, mut scanner: Scanner) -> String {
    let final_newline = text.ends_with('\n');
    let mut lines: Vec<String> = Vec::new();
    let mut blank_pending = false;

    for raw in text.split('\n') {
        // Whitespace inside a raw string is part of its value: no trimming,
        // no re-indenting, no CRLF normalization on these lines.
        if scanner.state == State::TextBlock {
            if blank_pending {
                lines.push(String::new());
                blank_pending = false;
            }
            lines.push(raw.to_string());
            scanner.feed(raw);
            continue;
        }

        let line = raw.strip_suffix('\r').unwrap_or(raw);
        let content = line.trim_start();
        if content.trim().is_empty() {
            if !lines.is_empty() {
                blank_pending = true;
            }
            continue;
        }
        if blank_pending {
            lines.push(String::new());
            blank_pending = false;
        }

        let indent = if content.starts_with('}') {
            scanner.depth.saturating_sub(1)
        } else {
            scanner.depth
        };
        scanner.feed(content);

        let mut formatted = String::with_capacity(indent * INDENT.len() + content.len());
        for _ in 0..indent {
            formatted.push_str(INDENT);
        }
        formatted.push_str(content);
        lines.push(formatted);
    }

    let mut result = lines.join("\n");
    if result.is_empty() {
        return if final_newline && !text.is_empty() {
            "\n".to_string()
        } else {
            String::new()
        };
    }
    if final_newline {
        result.push('\n');
    }
    result
}

/// Byte offset of the `offset`-th character, clamped to the end of `text`.
fn char_offset_to_byte(text: &str, offset: usize) -> usize {
    text.char_indices()
        .nth(offset)
        .map(|(index, _)| index)
        .unwrap_or(text.len())
}

/// 1-based line number containing `byte`.
fn line_number_at(text: &str, byte: usize) -> usize {
    let byte = byte.min(text.len());
    1 + text.as_bytes()[..byte]
        .iter()
        .filter(|&&b| b == b'\n')
        .count()
}

/// Byte spans of each line, including its line terminator when present.
fn line_spans(text: &str) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    let mut start = 0;
    for (index, byte) in text.bytes().enumerate() {
        if byte == b'\n' {
            spans.push((start, index + 1));
            start = index + 1;
        }
    }
    if start < text.len() {
        spans.push((start, text.len()));
    }
    spans
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Code,
    BlockComment,
    String,
    Char,
    TextBlock,
}

/// Tracks brace depth while skipping braces inside literals and comments.
#[derive(Clone, Copy)]
struct Scanner {
    depth: usize,
    state: State,
}

impl Scanner {
    fn new(base_depth: usize) -> Self {
        Self {
            depth: base_depth,
            state: State::Code,
        }
    }

    fn feed(&mut self, text: &str) {
        let mut chars = text.chars().peekable();
        while let Some(c) = chars.next() {
            match self.state {
                State::Code => match c {
                    '{' => self.depth += 1,
                    '}' => self.depth = self.depth.saturating_sub(1),
                    '/' => match chars.peek() {
                        Some('/') => {
                            chars.next();
                            while let Some(&next) = chars.peek() {
                                if next == '\n' {
                                    break;
                                }
                                chars.next();
                            }
                        }
                        Some('*') => {
                            chars.next();
                            self.state = State::BlockComment;
                        }
                        _ => {}
                    },
                    '"' => {
                        let mut probe = chars.clone();
                        if probe.next() == Some('"') && probe.next() == Some('"') {
                            chars.next();
                            chars.next();
                            self.state = State::TextBlock;
                        } else {
                            self.state = State::String;
                        }
                    }
                    '\'' => self.state = State::Char,
                    _ => {}
                },
                State::BlockComment => {
                    if c == '*' && chars.peek() == Some(&'/') {
                        chars.next();
                        self.state = State::Code;
                    }
                }
                State::String => match c {
                    '\\' => {
                        if chars.peek() != Some(&'\n') {
                            chars.next();
                        }
                    }
                    '"' => self.state = State::Code,
                    '\n' => self.state = State::Code,
                    _ => {}
                },
                State::Char => match c {
                    '\\' => {
                        if chars.peek() != Some(&'\n') {
                            chars.next();
                        }
                    }
                    '\'' => self.state = State::Code,
                    '\n' => self.state = State::Code,
                    _ => {}
                },
                State::TextBlock => {
                    if c == '\\' {
                        chars.next();
                    } else if c == '"' {
                        let mut probe = chars.clone();
                        if probe.next() == Some('"') && probe.next() == Some('"') {
                            chars.next();
                            chars.next();
                            self.state = State::Code;
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reindents_by_brace_depth() {
        let input = "class A {\nvoid f() {\nint x = 1;\n}\n}\n";
        let expected = "class A {\n    void f() {\n        int x = 1;\n    }\n}\n";
        assert_eq!(format_java(input), expected);
    }

    #[test]
    fn dedents_closing_braces() {
        let input = "class A {\nvoid f() {\nif (x) {\ny();\n}\n}\n}\n";
        let expected =
            "class A {\n    void f() {\n        if (x) {\n            y();\n        }\n    }\n}\n";
        assert_eq!(format_java(input), expected);
    }

    #[test]
    fn ignores_braces_in_strings_chars_and_comments() {
        let input =
            "class A {\nString s = \"{\";\nchar c = '}';\n// }\n/* { */\nint x;\n}\n";
        let expected = "class A {\n    String s = \"{\";\n    char c = '}';\n    // }\n    /* { */\n    int x;\n}\n";
        assert_eq!(format_java(input), expected);
    }

    #[test]
    fn ignores_braces_in_text_blocks() {
        let input = "class A {\nString s = \"\"\"\n{\n\"\"\";\nint x;\n}\n";
        let expected = "class A {\n    String s = \"\"\"\n    {\n    \"\"\";\n    int x;\n}\n";
        assert_eq!(format_java(input), expected);
    }

    #[test]
    fn collapses_blank_line_runs() {
        let input = "\n\nclass A {   \n\n\n\nint x;  \n\n}\n\n\n";
        let expected = "class A {\n\n    int x;\n\n}\n";
        assert_eq!(format_java(input), expected);
    }

    #[test]
    fn trims_trailing_whitespace_and_normalizes_crlf() {
        let input = "class A {\r\nint x;   \r\n}\r\n";
        assert_eq!(format_java(input), "class A {\n    int x;\n}\n");
    }

    #[test]
    fn is_idempotent() {
        let input = "class A {\nvoid f() {\nif (x) {\ny();\n}\n}\n}\n";
        let once = format_java(input);
        assert_eq!(format_java(&once), once);
    }

    #[test]
    fn all_blank_input_collapses_to_one_break() {
        assert_eq!(format_java("\n\n\n"), "\n");
        assert_eq!(format_java("   "), "");
        assert_eq!(format_java(""), "");
    }

    #[test]
    fn selection_formats_only_selected_lines() {
        let input = "class A {\nvoid f() {\nint x = 1;\n}\nvoid g() {  }\n}\n";
        let start = input.find("void f").unwrap();
        let end = input.find("void g").unwrap();
        let expected =
            "class A {\n    void f() {\n        int x = 1;\n    }\nvoid g() {  }\n}\n";
        assert_eq!(format_selection(input, start, end), expected);
    }

    #[test]
    fn selection_preserves_surrounding_source() {
        let input = "  messy {   \nint a;\nint b;\n}   \n";
        let start = input.find("int a").unwrap();
        let end = input.find("}   ").unwrap();
        let out = format_selection(input, start, end);
        assert!(out.starts_with("  messy {   \n"));
        assert!(out.ends_with("}   \n"));
        assert!(out.contains("    int a;\n    int b;\n"));
    }

    #[test]
    fn selection_uses_prefix_depth() {
        let input = "class A {\nclass B {\nvoid f() {\nint x;\n}\n}\n}\n";
        let start = input.find("void f").unwrap();
        let end = input.find("}\n}\n").unwrap() + 2;
        let expected = "class A {\nclass B {\n        void f() {\n            int x;\n        }\n}\n}\n";
        assert_eq!(format_selection(input, start, end), expected);
    }

    #[test]
    fn selection_offsets_are_character_offsets() {
        let input = "// \u{e9}\nclass A {\nvoid f() {\n}\n}\n";
        let start_byte = input.find("void f").unwrap();
        let end_byte = input.find("}\n}\n").unwrap() + 1;
        let start = input[..start_byte].chars().count();
        let end = input[..end_byte].chars().count();
        let expected = "// \u{e9}\nclass A {\n    void f() {\n    }\n}\n";
        assert_eq!(format_selection(input, start, end), expected);
    }

    #[test]
    fn empty_range_formats_the_current_line() {
        let input = "class A {\nint x;\n}\n";
        let offset = input.find("int x").unwrap();
        assert_eq!(format_selection(input, offset, offset), "class A {\n    int x;\n}\n");
    }

    #[test]
    fn selected_lines_is_one_based_and_inclusive() {
        let text = "a\nbb\nccc\nd\n";
        assert_eq!(selected_lines(text, 0, 0), (1, 1));
        assert_eq!(selected_lines(text, 2, 6), (2, 3));
        assert_eq!(selected_lines(text, 2, 3), (2, 2));
        assert_eq!(selected_lines(text, 0, text.len()), (1, 4));
        assert_eq!(selected_lines(text, 6, 2), (2, 3));
    }

    #[test]
    fn language_of_detects_known_extensions() {
        assert_eq!(language_of("Main.java"), "java");
        assert_eq!(language_of("C:\\src\\Main.KT"), "kotlin");
        assert_eq!(language_of("build.gradle.kts"), "kotlin");
        assert_eq!(language_of("res/layout/main.xml"), "xml");
        assert_eq!(language_of("README.md"), "unknown");
        assert_eq!(language_of("noext"), "unknown");
    }

    #[test]
    fn summary_reports_changed_lines() {
        assert_eq!(summary("", ""), "0 line(s) changed");
        assert_eq!(summary("a\nb\n", "a\nb\n"), "0 line(s) changed");
        assert_eq!(summary("a\nb\n", "a\nc\n"), "1 line(s) changed");
        assert_eq!(summary("a\nb\n", "a\nb\nc\n"), "1 line(s) changed");
        assert_eq!(summary("a\nb\nc\n", "a\nc\n"), "1 line(s) changed");
        assert_eq!(summary("a\nb\nc\nd\n", "a\nX\nY\nd\n"), "2 line(s) changed");
    }

    #[test]
    fn kotlin_reindents_when_blocks_and_lambdas() {
        let input = "fun f(x: Int) {\nwhen (x) {\n1 -> {\na()\n}\nelse -> b()\n}\nlist.map { it }\n}\n";
        let expected = "fun f(x: Int) {\n    when (x) {\n        1 -> {\n            a()\n        }\n        else -> b()\n    }\n    list.map { it }\n}\n";
        assert_eq!(format_kotlin(input), expected);
    }

    #[test]
    fn kotlin_raw_string_contents_are_untouched() {
        let input = "fun f() {\nval s = \"\"\"\n  keep\n{\n}\n\"\"\"\ng()\n}\n";
        let expected = "fun f() {\n    val s = \"\"\"\n  keep\n{\n}\n\"\"\"\n    g()\n}\n";
        assert_eq!(format_kotlin(input), expected);
    }

    #[test]
    fn kotlin_raw_string_keeps_crlf_and_blank_lines() {
        let input = "fun f() {\r\nval s = \"\"\"\r\n\r\n  a  \r\n\"\"\"\r\n}\r\n";
        let out = format_kotlin(input);
        // Blank line, trailing spaces and CRLF inside the raw string survive.
        assert!(out.contains("\n\r\n  a  \r\n\"\"\"\r\n"), "{out:?}");
    }

    #[test]
    fn kotlin_string_templates_do_not_change_depth() {
        let input = "fun f() {\nval a = \"${x}\"\nval b = \"}{\"\n}\n";
        let expected = "fun f() {\n    val a = \"${x}\"\n    val b = \"}{\"\n}\n";
        assert_eq!(format_kotlin(input), expected);
    }

    #[test]
    fn kotlin_selection_preserves_surrounding_source() {
        let input = "fun f() {\nval x = 1\n}\nfun g() {  }\n";
        let start = input.find("val x").unwrap();
        let end = input.find("fun g").unwrap();
        let out = format_kotlin_selection(input, start, end);
        assert_eq!(
            out,
            "fun f() {\n    val x = 1\n}\nfun g() {  }\n"
        );
    }

    #[test]
    fn kotlin_selection_offsets_are_character_offsets() {
        let input = "// \u{1F600}\nfun f() {\nval x = 1\n}\n";
        let start_byte = input.find("val x").unwrap();
        let end_byte = input.find("}\n").unwrap() + 1;
        let start = input[..start_byte].chars().count();
        let end = input[..end_byte].chars().count();
        assert_eq!(
            format_kotlin_selection(input, start, end),
            "// \u{1F600}\nfun f() {\n    val x = 1\n}\n"
        );
    }
}
