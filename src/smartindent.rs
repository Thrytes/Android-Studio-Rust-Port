//! Smart indentation for Enter in Kotlin, Java and XML (parity catalog RS-036).
//!
//! `indent_for` looks at the line above the caret and at the line being
//! started, so it can open a level (`{`, `(`, an XML start tag) and close one
//! (`}`, `)`, `</tag>`). Braces inside strings and comments are ignored, and
//! an unfinished `/*` block keeps the conventional ` * ` alignment instead of
//! treating comment text as code. `apply` re-indents one existing line and
//! preserves every byte it does not touch, including CRLF endings.

/// One indentation level. Android Studio's Kotlin/XML defaults use four spaces.
const INDENT: &str = "    ";

/// Indent for `current` given the `previous_line` above it.
///
/// The base is the previous line's leading whitespace. A line that opens a
/// block adds one level, and a line that starts with a closing delimiter
/// removes one, so `{` followed by `}` lands back at the opener's column.
/// Continuation lines (unclosed parentheses, trailing operators, an XML tag
/// split over lines) add a level too. A blank `current` is fine: this function
/// only computes the prefix, it does not insert a newline.
pub fn indent_for(previous_line: &str, current: &str) -> String {
    let base = leading_ws(previous_line).to_string();
    let prev_code = code_only(previous_line);
    let prev_trim = prev_code.trim();
    let cur_trim = current.trim_start();

    // A block comment is aligned by hand: `/*` at the opener's column, ` * `
    // one column in, and ` */` back at the opener's column. The comment body
    // is not code, so braces inside it must not change the level.
    match comment_state(previous_line, prev_trim) {
        CommentState::Open => {
            return if cur_trim.starts_with("*/") {
                base
            } else {
                format!("{base} ")
            };
        }
        CommentState::Star => {
            return if cur_trim.starts_with("*/") {
                dedent(&base, 1)
            } else {
                base
            };
        }
        CommentState::Closed => return dedent(&base, 1),
        CommentState::None => {}
    }

    let mut level = 0i32;
    if starts_with_closer(cur_trim) {
        level -= 1;
    }
    let opened = opens_level(&prev_code);
    if opened {
        level += 1;
    }
    // Only add a continuation level when an opener did not already add one:
    // `foo(` is both a continuation and an opening parenthesis, and the
    // closing line of a block must not re-open it through the `{`.
    if !opened && level == 0 && is_continuation(previous_line) {
        level += 1;
    }
    shift(&base, level)
}

/// Re-indent one line of `text`, counting from 1.
///
/// The line keeps its content from the first non-whitespace character. Blank
/// lines are left untouched so re-indenting never creates trailing spaces,
/// and every other byte, including CRLF endings, is preserved. Line 1 has no
/// previous line, and lines past the end, so both return `text` unchanged.
pub fn apply(text: &str, line: usize) -> String {
    if line < 2 {
        return text.to_string();
    }
    let index = line - 1;
    let parts: Vec<&str> = text.split('\n').collect();
    if index >= parts.len() {
        return text.to_string();
    }
    let content = parts[index].trim_end_matches('\r');
    if content.trim().is_empty() {
        return text.to_string();
    }
    let previous = parts[index - 1].trim_end_matches('\r');
    let indent = indent_for(previous, content);

    let mut out = String::with_capacity(text.len() + indent.len());
    for (i, part) in parts.iter().enumerate() {
        if i > 0 {
            out.push('\n');
        }
        if i == index {
            out.push_str(&indent);
            out.push_str(content.trim_start());
            if part.ends_with('\r') {
                out.push('\r');
            }
        } else {
            out.push_str(part);
        }
    }
    out
}

/// Whether `line` clearly continues on the next line.
///
/// This is true for an unclosed bracket or XML tag, a trailing operator or
/// comma, and an open block comment. Text inside strings and comments is
/// ignored first, so `println("(")` is not a continuation.
pub fn is_continuation(line: &str) -> bool {
    let code = code_only(line);
    let trim = code.trim_end();
    if trim.is_empty() {
        return ends_in_block_comment(line);
    }

    // A tag or comment still waiting for its `>` continues on the next line.
    let start = code.trim_start();
    if start.starts_with('<') && !start.contains('>') {
        return true;
    }
    if start.starts_with("<!--") && !start.contains("-->") {
        return true;
    }

    let mut depth = 0i32;
    for ch in trim.chars() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            _ => {}
        }
    }
    if depth > 0 {
        return true;
    }
    if trim.ends_with('\\') {
        return true;
    }
    // `-->` closes an XML comment; only a real arrow continues a line.
    if (trim.ends_with("->") && !trim.ends_with("-->")) || trim.ends_with("=>") {
        return true;
    }
    matches!(
        trim.chars().last(),
        Some(',')
            | Some('+')
            | Some('-')
            | Some('*')
            | Some('/')
            | Some('%')
            | Some('=')
            | Some(':')
            | Some('?')
            | Some('.')
            | Some('&')
            | Some('|')
            | Some('!')
            | Some('<')
    )
}

/// Leading spaces and tabs of a line.
fn leading_ws(line: &str) -> &str {
    let trimmed = line.trim_start_matches(|c: char| c == ' ' || c == '\t');
    &line[..line.len() - trimmed.len()]
}

/// Remove up to `width` whitespace characters from the end of `indent`.
///
/// Tabs count as one character: the editor's indent unit is four spaces, and
/// a mixed tab/space prefix only needs to lose the same visual step.
fn dedent(indent: &str, width: usize) -> String {
    let keep = indent.chars().count().saturating_sub(width);
    indent.chars().take(keep).collect()
}

/// Move `indent` by `levels` four-space steps, clamping at column zero.
fn shift(indent: &str, levels: i32) -> String {
    if levels > 0 {
        let mut out = indent.to_string();
        for _ in 0..levels {
            out.push_str(INDENT);
        }
        out
    } else if levels < 0 {
        dedent(indent, levels.unsigned_abs() as usize * INDENT.len())
    } else {
        indent.to_string()
    }
}

/// State of a block comment at the end of the previous line.
enum CommentState {
    None,
    /// `/*` is still open.
    Open,
    /// The line is a ` * ...` continuation.
    Star,
    /// The line is the lone ` */` closer.
    Closed,
}

/// Classify how the previous line leaves a block comment.
fn comment_state(previous_line: &str, prev_trim: &str) -> CommentState {
    if ends_in_block_comment(previous_line) {
        return CommentState::Open;
    }
    if prev_trim.starts_with("*/") && prev_trim[2..].trim().is_empty() {
        return CommentState::Closed;
    }
    if prev_trim.starts_with('*') && !prev_trim.starts_with("*/") {
        return CommentState::Star;
    }
    CommentState::None
}

/// Whether a (possibly nested) `/*` is still open at the end of `line`.
fn ends_in_block_comment(line: &str) -> bool {
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut chars = line.chars().peekable();
    while let Some(ch) = chars.next() {
        if let Some(open) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == open {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' => quote = Some(ch),
            '/' if chars.peek() == Some(&'*') => {
                chars.next();
                depth += 1;
            }
            '*' if chars.peek() == Some(&'/') => {
                chars.next();
                depth = depth.saturating_sub(1);
            }
            _ => {}
        }
    }
    depth > 0
}

/// The line with comments removed and string/char literal bodies blanked.
///
/// Keeping one space where a literal was preserves token separation, so
/// `"{"` never looks like an opening brace. Kotlin block comments nest, so the
/// scanner counts depth instead of stopping at the first `*/`.
fn code_only(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars().peekable();
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    while let Some(ch) = chars.next() {
        if depth > 0 {
            if ch == '/' && chars.peek() == Some(&'*') {
                chars.next();
                depth += 1;
            } else if ch == '*' && chars.peek() == Some(&'/') {
                chars.next();
                depth -= 1;
            }
            continue;
        }
        if let Some(open) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == open {
                quote = None;
            }
            continue;
        }
        match ch {
            '/' if chars.peek() == Some(&'/') => break,
            '/' if chars.peek() == Some(&'*') => {
                chars.next();
                depth = 1;
            }
            '"' | '\'' => {
                quote = Some(ch);
                out.push(' ');
            }
            _ => out.push(ch),
        }
    }
    out
}

/// Whether the current line starts by closing a block.
fn starts_with_closer(trim: &str) -> bool {
    matches!(trim.chars().next(), Some('}') | Some(')') | Some(']'))
        || trim.starts_with("</")
        || trim.starts_with("-->")
}

/// Whether the previous line opens a level that the next line should enter.
fn opens_level(code: &str) -> bool {
    let trim = code.trim_end();
    if matches!(trim.chars().last(), Some('{') | Some('(') | Some('[')) {
        return true;
    }

    let start = code.trim_start();
    if start.starts_with("<!--") {
        return !start.contains("-->");
    }
    if start.starts_with("<!") {
        // A doctype or declaration only opens a level while it waits for `>`.
        return !start.contains('>');
    }
    if start.starts_with('<') && !start.starts_with("</") && !start.starts_with("<?") {
        if !start.contains('>') {
            return true;
        }
        // A complete start tag opens a level unless it closes itself.
        return !trim.ends_with("/>");
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opens_after_brace_and_paren() {
        assert_eq!(indent_for("    if (x) {", ""), "        ");
        assert_eq!(indent_for("foo(", ""), "    ");
        assert_eq!(indent_for("\tif (x) {", ""), "\t    ");
    }

    #[test]
    fn closing_line_dedents() {
        assert_eq!(indent_for("    if (x) {", "}"), "    ");
        assert_eq!(indent_for("        }", "}"), "    ");
        assert_eq!(indent_for("", "}"), "");
    }

    #[test]
    fn line_after_a_closer_keeps_the_closer_column() {
        // The statement after a nested block still belongs to the outer one.
        assert_eq!(indent_for("    }", "next()"), "    ");
    }

    #[test]
    fn xml_tags_open_and_close() {
        assert_eq!(indent_for("<LinearLayout>", ""), "    ");
        assert_eq!(indent_for("    <TextView>", "</TextView>"), "    ");
        assert_eq!(indent_for("    </LinearLayout>", "next"), "    ");
        assert_eq!(indent_for("    <View />", ""), "    ");
        assert_eq!(indent_for("<!--", ""), "    ");
        assert_eq!(indent_for("    <!-- note -->", ""), "    ");
    }

    #[test]
    fn block_comments_keep_star_alignment() {
        assert_eq!(indent_for("    /*", ""), "     ");
        assert_eq!(indent_for("     * note", ""), "     ");
        assert_eq!(indent_for("     * note", "     */"), "    ");
        assert_eq!(indent_for("     */", "next()"), "    ");
    }

    #[test]
    fn braces_in_strings_and_comments_are_ignored() {
        assert_eq!(indent_for("    println(\"{\")", ""), "    ");
        assert_eq!(indent_for("    // {", ""), "    ");
        assert_eq!(indent_for("    /* { */", ""), "    ");
    }

    #[test]
    fn continuation_lines_indent() {
        assert_eq!(indent_for("    val x =", ""), "        ");
        assert_eq!(indent_for("    a +", ""), "        ");
        assert_eq!(indent_for("    listOf(1,", ""), "        ");
        assert_eq!(indent_for("    <tag", ""), "        ");
    }

    #[test]
    fn is_continuation_classifies_lines() {
        assert!(is_continuation("foo("));
        assert!(is_continuation("a +"));
        assert!(is_continuation("a,"));
        assert!(is_continuation("x ="));
        assert!(is_continuation("<tag"));
        assert!(is_continuation("/*"));
        assert!(!is_continuation("done"));
        assert!(!is_continuation("x = 1"));
        assert!(!is_continuation("<tag>"));
        assert!(!is_continuation("</tag>"));
        assert!(!is_continuation("// ("));
        assert!(!is_continuation("println(\"(\")"));
    }

    #[test]
    fn apply_reindents_one_line_and_preserves_crlf() {
        let text = "if (x) {\r\nbody()\r\n}\r\n";
        assert_eq!(
            apply(text, 2),
            "if (x) {\r\n    body()\r\n}\r\n"
        );
        assert_eq!(
            apply(text, 3),
            "if (x) {\r\nbody()\r\n}\r\n"
        );
    }

    #[test]
    fn apply_keeps_blank_and_out_of_range_lines() {
        let text = "if (x) {\n\n}\n";
        assert_eq!(apply(text, 2), text);
        assert_eq!(apply(text, 1), text);
        assert_eq!(apply(text, 99), text);
    }

    #[test]
    fn apply_preserves_content_after_the_indent() {
        let text = "fun f() {\n        val x = 1\n}";
        assert_eq!(apply(text, 2), "fun f() {\n    val x = 1\n}");
    }
}
