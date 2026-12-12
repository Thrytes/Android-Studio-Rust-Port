//! Complete Current Statement (RS-427).
//!
//! Finishes a partially typed Java control statement: `if (x` becomes
//! `if (x) {` with an empty body, and the caret lands inside that body.
//!
//! The editor speaks character offsets, so the public functions take character
//! indices and convert to byte boundaries before slicing. A caret past the end
//! of the document clamps instead of panicking.

/// Statement prefixes that can be completed, longest first.
const PREFIXES: &[(&str, &str)] = &[
    ("else if (", "else if"),
    ("if (", "if"),
    ("for (", "for"),
    ("while (", "while"),
];

/// Scanner state for skipping string literals and line comments.
#[derive(Default)]
struct ScanState {
    in_string: bool,
    escaped: bool,
    in_line_comment: bool,
    previous: char,
}

impl ScanState {
    /// Returns `Some(c)` when `c` is code, `None` when it sits inside a string
    /// literal or a `//` comment. Only brackets matter to callers, so anything
    /// that is not code can be dropped.
    fn feed(&mut self, c: char) -> Option<char> {
        if self.in_line_comment {
            if c == '\n' {
                self.in_line_comment = false;
            }
            self.previous = c;
            return None;
        }
        if self.in_string {
            if self.escaped {
                self.escaped = false;
            } else if c == '\\' {
                self.escaped = true;
            } else if c == '"' {
                self.in_string = false;
            }
            self.previous = c;
            return None;
        }
        if c == '/' && self.previous == '/' {
            self.in_line_comment = true;
            self.previous = c;
            return None;
        }
        if c == '"' {
            self.in_string = true;
            self.previous = c;
            return None;
        }
        self.previous = c;
        Some(c)
    }
}

/// `(character index, code character)` pairs outside strings and line comments.
fn code_chars(text: &str) -> impl Iterator<Item = (usize, char)> + '_ {
    let mut state = ScanState::default();
    text.chars()
        .enumerate()
        .filter_map(move |(index, c)| state.feed(c).map(|c| (index, c)))
}

fn char_count(text: &str) -> usize {
    text.chars().count()
}

/// Byte index of a character offset, clamped to the end of `text`.
fn byte_index(text: &str, char_offset: usize) -> usize {
    text.char_indices()
        .nth(char_offset)
        .map_or(text.len(), |(byte, _)| byte)
}

/// Slice `text` by character offsets.
fn slice_chars(text: &str, start: usize, end: usize) -> &str {
    &text[byte_index(text, start)..byte_index(text, end)]
}

/// Character range of the line containing `caret`, excluding the newline.
fn line_bounds(text: &str, caret: usize) -> (usize, usize) {
    let caret = caret.min(char_count(text));
    let mut start = 0;
    for (index, c) in text.chars().enumerate() {
        if index >= caret {
            break;
        }
        if c == '\n' {
            start = index + 1;
        }
    }
    let end = text
        .chars()
        .skip(caret)
        .position(|c| c == '\n')
        .map_or(char_count(text), |offset| caret + offset);
    (start, end)
}

/// Open parens minus close parens, ignoring strings and `//` comments.
pub fn balance(text: &str) -> i32 {
    code_chars(text).fold(0i32, |depth, (_, c)| match c {
        '(' => depth + 1,
        ')' => depth - 1,
        _ => depth,
    })
}

/// Character index of the `)` matching the first `(` in `line`.
fn matching_paren(line: &str) -> Option<usize> {
    let mut depth = 0i32;
    let mut opened = false;
    for (index, c) in code_chars(line) {
        match c {
            '(' => {
                depth += 1;
                opened = true;
            }
            ')' if opened => {
                depth -= 1;
                if depth == 0 {
                    return Some(index);
                }
            }
            _ => {}
        }
    }
    None
}

/// Whether a `{` follows `close` in `line` (ignoring strings and comments).
fn has_brace_after(line: &str, close: usize) -> bool {
    code_chars(line).any(|(index, c)| index > close && c == '{')
}

/// Completion keyword of a line prefix, if any.
fn keyword(line: &str) -> Option<&'static str> {
    let trimmed = line.trim_start();
    PREFIXES
        .iter()
        .find(|(prefix, _)| trimmed.starts_with(*prefix))
        .map(|(_, name)| *name)
}

/// Whether the statement at `caret` still needs its `)` or `{`.
pub fn needs_completion(text: &str, caret: usize) -> bool {
    let (start, end) = line_bounds(text, caret);
    let line = slice_chars(text, start, end);
    if keyword(line).is_none() {
        return false;
    }
    if balance(line) != 0 {
        return true;
    }
    // Balanced condition: the body brace must come after the matching `)`.
    match matching_paren(line) {
        Some(close) => !has_brace_after(line, close),
        None => false,
    }
}

/// Completion keyword for the line being typed (the last line of `text`).
pub fn suggestion(text: &str) -> Option<&'static str> {
    keyword(text.rsplit('\n').next().unwrap_or(text))
}

/// Finish the line at `caret`, returning the new text and the caret offset
/// inside the inserted body.
pub fn complete(text: &str, caret: usize) -> Option<(String, usize)> {
    if !needs_completion(text, caret) {
        return None;
    }
    let (line_start, line_end) = line_bounds(text, caret);
    let line = slice_chars(text, line_start, line_end);
    let indent: String = line
        .chars()
        .take_while(|c| *c == ' ' || *c == '\t')
        .collect();

    let mut head = line.trim_end().to_string();
    let missing = balance(&head);
    if missing > 0 {
        // A brace typed before the `)` belongs after it, not inside the condition.
        if head.ends_with('{') {
            head.pop();
            head = head.trim_end().to_string();
        }
        for _ in 0..missing {
            head.push(')');
        }
    }
    let needs_brace = match matching_paren(&head) {
        Some(close) => !has_brace_after(&head, close),
        None => true,
    };
    if needs_brace {
        head.push_str(" {");
    }

    let body_indent = format!("{indent}    ");
    let mut closing = indent.clone();
    closing.push('}');
    let block = format!("{head}\n{body_indent}\n{closing}");

    let before = slice_chars(text, 0, line_start);
    let after = slice_chars(text, line_end, char_count(text));
    let result = format!("{before}{block}{after}");
    let caret = line_start + head.chars().count() + 1;
    Some((result, caret))
}

/// Caret offset right after the ` {` line inserted by [`complete`].
pub fn caret_in_body(result: &str) -> usize {
    let mut previous = '\0';
    for (index, c) in result.chars().enumerate() {
        if c == '\n' && previous == '{' {
            return index + 1;
        }
        previous = c;
    }
    char_count(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn balance_ignores_strings_and_comments() {
        assert_eq!(balance("if (x)"), 0);
        assert_eq!(balance("if (x"), 1);
        assert_eq!(balance("f(\"(\")"), 0);
        assert_eq!(balance("f(\"(\") // ("), 0);
        assert_eq!(balance("// (\n("), 1);
    }

    #[test]
    fn needs_completion_when_parens_are_unbalanced() {
        assert!(needs_completion("if (x", 5));
        assert!(needs_completion("while (x > 0", 11));
    }

    #[test]
    fn needs_completion_when_body_brace_is_missing() {
        assert!(needs_completion("if (x)", 6));
        assert!(needs_completion("for (int i = 0; i < n; i++)", 27));
    }

    #[test]
    fn needs_completion_is_false_for_a_finished_statement() {
        assert!(!needs_completion("if (x) {", 8));
        assert!(!needs_completion("if (x) { y(); }", 14));
    }

    #[test]
    fn suggestion_reads_each_statement_prefix() {
        assert_eq!(suggestion("if (x"), Some("if"));
        assert_eq!(suggestion("else if (x"), Some("else if"));
        assert_eq!(suggestion("for (;;"), Some("for"));
        assert_eq!(suggestion("while (x"), Some("while"));
        assert_eq!(suggestion("x = 1;"), None);
    }

    #[test]
    fn complete_closes_an_if_header() {
        let (out, caret) = complete("if (x", 5).expect("if header should complete");
        assert_eq!(out, "if (x) {\n    \n}");
        assert_eq!(caret, 9);
    }

    #[test]
    fn complete_closes_a_for_header() {
        let (out, _) =
            complete("for (int i = 0; i < n; i++)", 27).expect("for header should complete");
        assert_eq!(out, "for (int i = 0; i < n; i++) {\n    \n}");
    }

    #[test]
    fn caret_lands_in_the_inserted_body() {
        let (out, caret) = complete("if (x", 5).expect("if header should complete");
        assert_eq!(caret_in_body(&out), caret);
    }

    #[test]
    fn complete_preserves_indentation() {
        let (out, caret) = complete("    if (x", 9).expect("indented header should complete");
        assert_eq!(out, "    if (x) {\n        \n    }");
        assert_eq!(caret_in_body(&out), caret);
        assert_eq!(caret, 13);
    }

    #[test]
    fn char_offsets_survive_a_multibyte_prefix() {
        let (out, caret) = complete("// é\nif (x", 10).expect("if header should complete");
        assert_eq!(out, "// é\nif (x) {\n    \n}");
        assert_eq!(caret_in_body(&out), caret);
    }

    #[test]
    fn plain_statement_is_not_completed() {
        assert_eq!(complete("x = 1;", 6), None);
        assert_eq!(complete("if (x) {", 8), None);
    }
}
