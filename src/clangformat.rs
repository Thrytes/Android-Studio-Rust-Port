//! Re-indent a selected C++ range the way `clang-format` would.
//!
//! [`Style`] is a small, forgiving reader for `.clang-format` files: known keys
//! are interpreted, unknown keys are kept, and malformed numbers fall back to
//! the default instead of failing. [`format_range`] re-indents only the chosen
//! 1-based lines, by brace depth measured from the top of the file, so the
//! result can be spliced back into an editor buffer without touching anything
//! outside the selection. [`verify`] is the guard for exactly that splice.
//!
//! This module is deliberately standalone: it uses only `std`, so it can also
//! be compiled as its own crate root.

/// Indent width assumed when the style file does not say otherwise.
const DEFAULT_INDENT_WIDTH: u32 = 4;

/// Base style assumed when the style file does not say otherwise.
const DEFAULT_BASED_ON: &str = "LLVM";

/// The parts of a `.clang-format` file this formatter understands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Style {
    /// Spaces per nesting level (`IndentWidth`).
    pub indent_width: u32,
    /// Style the file derives from (`BasedOnStyle`), e.g. `Google`.
    pub based_on: String,
    /// Every other `Key: Value` pair, sorted by key for a stable order.
    pub extra: Vec<(String, String)>,
}

/// Read the subset of a `.clang-format` file this formatter needs.
///
/// The file is YAML-ish in practice: `Key: Value` lines, full-line `#`
/// comments and `---` document markers. Unknown keys are kept so a caller can
/// inspect or round-trip them. A bad `IndentWidth` keeps the default rather
/// than failing, because a style file is a hint, not input to validate.
pub fn parse_style(text: &str) -> Style {
    let mut style = Style {
        indent_width: DEFAULT_INDENT_WIDTH,
        based_on: String::from(DEFAULT_BASED_ON),
        extra: Vec::new(),
    };
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') || line == "---" || line == "..." {
            continue;
        }
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let key = key.trim();
        if key.is_empty() {
            continue;
        }
        let value = unquote(value.trim());
        match key {
            "IndentWidth" => {
                // A non-numeric width must not become 0, which would silently
                // flatten every line onto column zero.
                if let Ok(width) = value.parse::<u32>() {
                    style.indent_width = width;
                }
            }
            "BasedOnStyle" => style.based_on = value.to_string(),
            _ => style.extra.push((key.to_string(), value.to_string())),
        }
    }
    style.extra.sort_by(|left, right| left.0.cmp(&right.0));
    style
}

/// Re-indent one line at `depth`, using the style's indent width.
///
/// The line's own surrounding whitespace is discarded: clang-format owns
/// indentation, so keeping the old prefix would double it. A blank line stays
/// blank instead of turning into trailing whitespace.
pub fn reindent(line: &str, depth: u32, style: &Style) -> String {
    let content = line.trim();
    if content.is_empty() {
        return String::new();
    }
    let spaces = (depth as usize).saturating_mul(style.indent_width as usize);
    let mut out = " ".repeat(spaces);
    out.push_str(content);
    out
}

/// Re-indent lines `start_line..=end_line` (1-based) and leave the rest intact.
///
/// Brace depth is tracked from the first line, so a selection in the middle of
/// a file starts at the right depth. Only leading whitespace on selected lines
/// can change; line endings and every unselected line are copied byte for byte.
pub fn format_range(text: &str, start_line: usize, end_line: usize, style: &Style) -> String {
    let mut out = String::with_capacity(text.len());
    let mut depth = 0u32;
    let mut in_block_comment = false;
    let mut line_number = 0usize;
    for raw in lines(text) {
        line_number += 1;
        let (content, ending) = split_ending(raw);
        if line_number >= start_line && line_number <= end_line {
            // A line that closes a block belongs to the outer level, even
            // though the depth before it is still the inner one.
            let dedent = if in_block_comment {
                0
            } else {
                leading_closers(content)
            };
            let line_depth = depth.saturating_sub(dedent);
            out.push_str(&reindent(content, line_depth, style));
            out.push_str(ending);
        } else {
            out.push_str(raw);
        }
        let delta = brace_delta(content, &mut in_block_comment);
        depth = (i64::from(depth) + delta).max(0) as u32;
    }
    out
}

/// True when every line outside `start_line..=end_line` is byte-identical.
///
/// This is the safety check before writing a formatted range back into a
/// buffer: the formatter may change the selection, and nothing else.
pub fn verify(original: &str, formatted: &str, start_line: usize, end_line: usize) -> bool {
    outside(original, start_line, end_line) == outside(formatted, start_line, end_line)
}

/// Human-readable count of differing lines, e.g. `2 line(s) changed`.
///
/// Lines are compared together with their endings, so a line whose newline
/// changed also counts as changed.
pub fn summary(original: &str, formatted: &str) -> String {
    let before = lines(original);
    let after = lines(formatted);
    let shared = before.len().min(after.len());
    let mut changed = before.len().abs_diff(after.len());
    for index in 0..shared {
        if before[index] != after[index] {
            changed += 1;
        }
    }
    format!("{changed} line(s) changed")
}

/// Strip one layer of matching YAML quotes from a scalar.
fn unquote(value: &str) -> &str {
    let bytes = value.as_bytes();
    if bytes.len() >= 2 {
        let first = bytes[0];
        let last = bytes[bytes.len() - 1];
        if (first == b'"' && last == b'"') || (first == b'\'' && last == b'\'') {
            return &value[1..value.len() - 1];
        }
    }
    value
}

/// Split `text` into lines that keep their `\n` (or `\r\n`) endings.
///
/// `str::lines` drops the endings, but formatting must not rewrite them, so
/// each ending travels with its line.
fn lines(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = text;
    while !rest.is_empty() {
        match rest.find('\n') {
            Some(index) => {
                out.push(&rest[..=index]);
                rest = &rest[index + 1..];
            }
            None => {
                out.push(rest);
                rest = "";
            }
        }
    }
    out
}

/// Split a line into its content and its original line ending.
fn split_ending(line: &str) -> (&str, &str) {
    if let Some(content) = line.strip_suffix("\r\n") {
        (content, "\r\n")
    } else if let Some(content) = line.strip_suffix('\n') {
        (content, "\n")
    } else {
        (line, "")
    }
}

/// Concatenate every line not covered by the 1-based range.
fn outside(text: &str, start_line: usize, end_line: usize) -> String {
    let mut out = String::new();
    for (index, line) in lines(text).into_iter().enumerate() {
        let line_number = index + 1;
        if line_number < start_line || line_number > end_line {
            out.push_str(line);
        }
    }
    out
}

/// Number of closing braces that begin the line.
///
/// `} else {` closes one level before opening another, so it is indented at the
/// outer level even though its net brace delta is zero.
fn leading_closers(line: &str) -> u32 {
    let mut count = 0;
    for ch in line.trim_start().chars() {
        match ch {
            '}' => count += 1,
            space if space.is_whitespace() => {}
            _ => break,
        }
    }
    count
}

/// Net `{` minus `}` on one line, ignoring braces in strings and comments.
///
/// `in_block_comment` carries the multi-line comment state between calls, so a
/// brace inside a comment spanning several lines is never counted.
fn brace_delta(line: &str, in_block_comment: &mut bool) -> i64 {
    let mut delta = 0i64;
    let mut chars = line.chars().peekable();
    while let Some(ch) = chars.next() {
        if *in_block_comment {
            if ch == '*' && chars.peek() == Some(&'/') {
                chars.next();
                *in_block_comment = false;
            }
            continue;
        }
        match ch {
            '/' if chars.peek() == Some(&'/') => break,
            '/' if chars.peek() == Some(&'*') => {
                chars.next();
                *in_block_comment = true;
            }
            '"' => skip_quoted(&mut chars, '"'),
            '\'' => skip_quoted(&mut chars, '\''),
            '{' => delta += 1,
            '}' => delta -= 1,
            _ => {}
        }
    }
    delta
}

/// Consume the rest of a string or character literal.
fn skip_quoted(chars: &mut std::iter::Peekable<std::str::Chars<'_>>, quote: char) {
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            // The escaped character cannot terminate the literal.
            chars.next();
        } else if ch == quote {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn style(text: &str) -> Style {
        parse_style(text)
    }

    #[test]
    fn parses_style_file() {
        let parsed =
            style("# native style\n---\nBasedOnStyle: Google\nIndentWidth: 2\nUseTab: false\n");
        assert_eq!(parsed.based_on, "Google");
        assert_eq!(parsed.indent_width, 2);
        assert_eq!(parsed.extra, [("UseTab".to_string(), "false".to_string())]);
    }

    #[test]
    fn parse_defaults() {
        let parsed = style("");
        assert_eq!(parsed.indent_width, 4);
        assert_eq!(parsed.based_on, "LLVM");
        assert!(parsed.extra.is_empty());

        // A malformed width must not collapse indentation to zero.
        assert_eq!(style("IndentWidth: wide\n").indent_width, 4);
    }

    #[test]
    fn extra_keys_are_sorted() {
        let parsed = style("ColumnLimit: 100\nAlignAfterOpenBracket: Align\nLanguage: Cpp\n");
        let keys: Vec<&str> = parsed.extra.iter().map(|(key, _)| key.as_str()).collect();
        assert_eq!(keys, ["AlignAfterOpenBracket", "ColumnLimit", "Language"]);
        assert_eq!(parsed.extra[1].1, "100");
    }

    #[test]
    fn reindents_a_line() {
        let parsed = style("IndentWidth: 3\n");
        assert_eq!(reindent("      int x;   ", 2, &parsed), "      int x;");
        assert_eq!(reindent("int x;", 0, &parsed), "int x;");
        assert_eq!(reindent("  \t ", 4, &parsed), "");
    }

    #[test]
    fn format_range_reindents_selected() {
        let source = "int main() {\n        int x = 0;\n}\n";
        let parsed = style("IndentWidth: 4\n");
        let formatted = format_range(source, 2, 2, &parsed);
        assert_eq!(formatted, "int main() {\n    int x = 0;\n}\n");
    }

    #[test]
    fn outside_unchanged() {
        let source = "int main() {   \n        int x = 0;\n  }\n";
        let parsed = style("IndentWidth: 4\n");
        let formatted = format_range(source, 2, 2, &parsed);
        let kept: Vec<&str> = formatted.lines().collect();
        assert_eq!(kept[0], "int main() {   ");
        assert_eq!(kept[2], "  }");
    }

    #[test]
    fn deeper_block_indents_more() {
        let source = "void f() {\nif (x) {\ny();\n}\n}\n";
        let parsed = style("IndentWidth: 4\n");
        let formatted = format_range(source, 1, 5, &parsed);
        assert_eq!(
            formatted,
            "void f() {\n    if (x) {\n        y();\n    }\n}\n"
        );
    }

    #[test]
    fn braces_in_literals_do_not_change_depth() {
        let source = "void f() {\n  const char* brace = \"{\";\n  /* }\n     { */\n  g();\n}\n";
        let parsed = style("IndentWidth: 4\n");
        let formatted = format_range(source, 5, 5, &parsed);
        assert_eq!(
            formatted,
            "void f() {\n  const char* brace = \"{\";\n  /* }\n     { */\n    g();\n}\n"
        );
    }

    #[test]
    fn verify_true_and_false() {
        let source = "int main() {\n  int x = 0;\n}\n";
        let parsed = style("IndentWidth: 4\n");
        let formatted = format_range(source, 2, 2, &parsed);
        assert!(verify(source, &formatted, 2, 2));
        // The same pair fails once the claimed range excludes the changed line.
        assert!(!verify(source, &formatted, 1, 1));

        assert!(verify("a\nb\n", "a\nc\n", 2, 2));
        assert!(!verify("a\nb\n", "a\nc\n", 1, 1));
    }

    #[test]
    fn summary_reports_changed_lines() {
        assert_eq!(summary("a\nb\n", "a\nc\n"), "1 line(s) changed");
        assert_eq!(summary("a\nb\n", "x\ny\n"), "2 line(s) changed");
        assert_eq!(summary("a\n", "a\nb\n"), "1 line(s) changed");
        assert_eq!(summary("same\n", "same\n"), "0 line(s) changed");
    }

    #[test]
    fn keeps_crlf_line_endings() {
        let source = "int main() {\r\n        int x = 0;\r\n}\r\n";
        let parsed = style("IndentWidth: 4\n");
        let formatted = format_range(source, 2, 2, &parsed);
        assert_eq!(formatted, "int main() {\r\n    int x = 0;\r\n}\r\n");
        assert!(verify(source, &formatted, 2, 2));
    }

    #[test]
    fn empty_input_is_unchanged() {
        let parsed = style("");
        assert_eq!(format_range("", 1, 10, &parsed), "");
        assert!(verify("", "", 1, 10));
        assert_eq!(summary("", ""), "0 line(s) changed");
        assert_eq!(reindent("", 2, &parsed), "");
    }
}
