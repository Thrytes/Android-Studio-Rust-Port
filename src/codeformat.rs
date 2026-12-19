//! Context-aware Java/Kotlin block formatting (catalog RS-023).
//!
//! The catalog acceptance check is "reformat a selected Java or Kotlin block
//! while preserving surrounding source". [`format_selection`] therefore never
//! rewrites bytes outside the selection: it only re-indents the complete lines
//! the selection touches. To know the right indentation for the first selected
//! line it scans (but does not rewrite) everything before it, so a block taken
//! out of a nested method keeps the surrounding brace depth, an open block
//! comment or an unfinished text block intact.
//!
//! The formatter is a line-oriented lexer plus a small indentation model:
//!
//! * Braces drive block depth. A line that starts with `}` is de-indented
//!   before it is measured, and the brace is applied afterwards, so `} else {`
//!   stays on the `if` level.
//! * Open parentheses/brackets, a trailing operator or a leading `.` request
//!   one continuation indent for the next line.
//! * Inside `switch`/`when`, `case`/`default` labels sit one level in and the
//!   statements after a label one level further.
//! * Strings, char literals, line comments, block comments and text/raw strings
//!   are lexed so braces inside them never change the depth. Lines that
//!   continue a Java text block or Kotlin raw string are preserved verbatim.
//!
//! Only indentation, trailing whitespace and runs of blank lines are changed;
//! token spacing and line breaks inside a line are left alone. Malformed input
//! (unbalanced braces, unterminated strings or comments) is tolerated: the
//! formatter is total and never panics.

use std::ops::Range;

/// Knobs for [`format_block`] and [`format_selection`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FormatOptions {
    /// Spaces per block indent level. Defaults to 4.
    pub indent_width: usize,
    /// Indent block levels with tabs instead of spaces. Continuation indents
    /// stay spaces. Defaults to false.
    pub use_tabs: bool,
    /// Extra columns for wrapped arguments, chained calls and lines that
    /// continue an expression. Defaults to 8.
    pub continuation_indent: usize,
    /// Keep at most this many consecutive blank lines (0 removes them all).
    /// Defaults to 1.
    pub max_blank_lines: usize,
    /// Strip whitespace at the end of every reformatted line. Defaults to true.
    pub trim_trailing_whitespace: bool,
}

impl Default for FormatOptions {
    fn default() -> Self {
        FormatOptions {
            indent_width: 4,
            use_tabs: false,
            continuation_indent: 8,
            max_blank_lines: 1,
            trim_trailing_whitespace: true,
        }
    }
}

/// Reformat a standalone snippet as if it started at top level.
///
/// A selected Java/Kotlin block that still carries the indentation of its
/// origin is re-based to column zero and re-indented from there. This is
/// [`format_selection`] over the whole text.
pub fn format_block(code: &str, options: &FormatOptions) -> String {
    format_selection(code, 0..code.len(), options)
}

/// Reformat the complete lines touched by `range` and leave every other byte
/// of `source` untouched.
///
/// `range` is a byte range; offsets inside a multi-byte character or past the
/// end of the text are clamped to the nearest boundary. A partial line
/// selection is widened to whole lines so a line is never rewritten half-way.
/// An empty range formats the line the caret is on, mirroring the editor's
/// "reformat current line" behaviour. Reversed ranges are accepted.
pub fn format_selection(source: &str, range: Range<usize>, options: &FormatOptions) -> String {
    let lines = split_lines(source);
    if lines.is_empty() {
        return String::new();
    }

    let (raw_start, raw_end) = if range.start <= range.end {
        (range.start, range.end)
    } else {
        (range.end, range.start)
    };
    let start = floor_boundary(source, raw_start);
    let end = ceil_boundary(source, raw_end);
    if start >= source.len() {
        // Caret at (or past) the end: the current line is the empty one after
        // the final newline, so there is nothing to rewrite.
        return source.to_string();
    }

    let first = lines
        .iter()
        .position(|line| line.start <= start && start < line.end())
        .unwrap_or(lines.len() - 1);
    // `end - 1` keeps a selection that stops exactly at a line start from
    // pulling in the line after it.
    let probe = if end > start { end - 1 } else { start };
    let last = lines
        .iter()
        .rposition(|line| line.start <= probe)
        .unwrap_or(first)
        .max(first);

    let mut engine = Engine::new(options);
    // Rebuild context from the untouched prefix so the first selected line is
    // indented as if the whole document had been formatted.
    for line in &lines[..first] {
        engine.advance(line.text);
    }

    let mut out = String::with_capacity(source.len() + 32);
    out.push_str(&source[..lines[first].start]);
    for line in &lines[first..=last] {
        if let Some(text) = engine.advance(line.text) {
            out.push_str(&text);
            out.push_str(line.eol);
        }
    }
    out.push_str(&source[lines[last].end()..]);
    out
}

/// One physical line with its original terminator kept for round-tripping.
struct Line<'a> {
    start: usize,
    text: &'a str,
    eol: &'a str,
}

impl Line<'_> {
    fn end(&self) -> usize {
        self.start + self.text.len() + self.eol.len()
    }
}

/// Split on `\n` while keeping each line's own `\r\n` or `\n` terminator.
fn split_lines(source: &str) -> Vec<Line<'_>> {
    let bytes = source.as_bytes();
    let mut lines = Vec::new();
    let mut start = 0;
    for (i, &byte) in bytes.iter().enumerate() {
        if byte != b'\n' {
            continue;
        }
        let text_end = if i > start && bytes[i - 1] == b'\r' {
            i - 1
        } else {
            i
        };
        lines.push(Line {
            start,
            text: &source[start..text_end],
            eol: &source[text_end..=i],
        });
        start = i + 1;
    }
    if start < source.len() {
        lines.push(Line {
            start,
            text: &source[start..],
            eol: "",
        });
    }
    lines
}

fn floor_boundary(text: &str, index: usize) -> usize {
    let mut i = index.min(text.len());
    while i > 0 && !text.is_char_boundary(i) {
        i -= 1;
    }
    i
}

fn ceil_boundary(text: &str, index: usize) -> usize {
    let mut i = index.min(text.len());
    while i < text.len() && !text.is_char_boundary(i) {
        i += 1;
    }
    i
}

/// A `switch`/`when` block that is currently open.
struct SwitchFrame {
    /// Brace depth of the switch body (the depth just after its `{`).
    depth: i32,
    /// Whether a `case`/`default` label has been seen and its body is active.
    case_active: bool,
}

/// Everything that can carry from one line to the next.
#[derive(Default)]
struct State {
    brace_depth: i32,
    paren_depth: i32,
    switches: Vec<SwitchFrame>,
    /// Previous line ended in a way that expects a continuation.
    continuation: bool,
    /// Previous line was a braceless control statement, so the next statement
    /// belongs one block level deeper.
    block_continuation: bool,
    /// A `switch`/`when` keyword was seen but its `{` is not on that line.
    pending_switch: bool,
    /// Inside a `/* ... */` comment.
    block_comment: bool,
    /// Inside a Java text block or Kotlin raw string (`""" ... """`).
    text_block: bool,
}

/// Line-by-line formatting state machine shared by the prefix scan and the
/// rewritten selection.
struct Engine<'a> {
    options: &'a FormatOptions,
    state: State,
    blank_run: usize,
}

impl<'a> Engine<'a> {
    fn new(options: &'a FormatOptions) -> Self {
        Engine {
            options,
            state: State::default(),
            blank_run: 0,
        }
    }

    /// Format one line, or return `None` when a blank-line run was collapsed.
    /// The state is advanced either way.
    fn advance(&mut self, line: &str) -> Option<String> {
        let started_in_text_block = self.state.text_block;
        let comment_at_start = self.state.block_comment;
        let paren_at_start = self.state.paren_depth;
        let scan = scan_line(line, &mut self.state.block_comment, &mut self.state.text_block);

        if started_in_text_block {
            // Text block / raw string contents are data, not code: keep the
            // line byte for byte.
            if !line.trim().is_empty() {
                self.blank_run = 0;
            }
            self.update(&scan);
            return Some(line.to_string());
        }

        if line.trim().is_empty() {
            if self.blank_run >= self.options.max_blank_lines {
                return None;
            }
            self.blank_run += 1;
            return Some(String::new());
        }
        self.blank_run = 0;

        let effective = (self.state.brace_depth - scan.leading_closes as i32).max(0);
        let mut level = effective;

        // The body of a braceless `if`/`for`/`else` is one block level in.
        // Chained controls (`else if (...)`) keep their parent's level.
        if self.state.block_continuation
            && scan.leading_closes == 0
            && !scan.starts_case
            && !scan.starts_control
        {
            level += 1;
        }

        // A case body is one level deeper than its label, but only while we
        // are directly in the switch body (a nested `{` already adds its own).
        if let Some(top) = self.state.switches.last() {
            if top.case_active
                && effective == top.depth
                && scan.leading_closes == 0
                && !scan.starts_case
            {
                level += 1;
            }
        }

        let continuation = if scan.leading_closes > 0 || scan.starts_closing_paren {
            0
        } else if paren_at_start > 0 {
            self.options.continuation_indent
        } else if self.state.continuation || scan.starts_with_dot {
            self.options.continuation_indent
        } else {
            0
        };

        let indent = self.indent(level, continuation);
        let content = line.trim_start();
        let content = if self.options.trim_trailing_whitespace {
            content.trim_end()
        } else {
            content
        };

        // Keep ` * ...` continuation lines of a block comment aligned under
        // the opening `/*`.
        let text = if comment_at_start && content.starts_with('*') {
            format!("{indent} {content}")
        } else {
            format!("{indent}{content}")
        };

        self.update(&scan);
        Some(text)
    }

    fn indent(&self, level: i32, continuation: usize) -> String {
        let level = level.max(0) as usize;
        if self.options.use_tabs {
            let mut text = "\t".repeat(level);
            text.push_str(&" ".repeat(continuation));
            text
        } else {
            " ".repeat(level * self.options.indent_width + continuation)
        }
    }

    fn update(&mut self, scan: &Scan) {
        let after = (self.state.brace_depth + scan.opens as i32 - scan.closes as i32).max(0);
        self.state.brace_depth = after;

        if scan.has_switch {
            if scan.opens > scan.closes {
                self.state.switches.push(SwitchFrame {
                    depth: after,
                    case_active: false,
                });
            } else {
                // `switch (x)` with the brace on a later line.
                self.state.pending_switch = true;
            }
        } else if self.state.pending_switch && scan.opens > scan.closes {
            self.state.switches.push(SwitchFrame {
                depth: after,
                case_active: false,
            });
            self.state.pending_switch = false;
        }

        while self
            .state
            .switches
            .last()
            .map_or(false, |frame| frame.depth > after)
        {
            self.state.switches.pop();
        }

        if scan.starts_case {
            if let Some(top) = self.state.switches.last_mut() {
                top.case_active = true;
            }
        }

        self.state.paren_depth = (self.state.paren_depth + scan.paren_delta).max(0);
        if scan.has_code {
            self.state.continuation = scan.ends_continuation;
            self.state.block_continuation = scan.indents_next;
        }
    }
}

/// What a single line contributes to the indentation model.
#[derive(Default)]
struct Scan {
    /// `{` count outside strings and comments.
    opens: usize,
    /// `}` count outside strings and comments.
    closes: usize,
    /// `}` count before any other code token, used to de-indent a line early.
    leading_closes: usize,
    /// `(` and `[` minus `)` and `]`.
    paren_delta: i32,
    /// First code token is a `case`/`default` label.
    starts_case: bool,
    /// First code token is `.` (method chain).
    starts_with_dot: bool,
    /// First code token is `)` or `]`.
    starts_closing_paren: bool,
    /// The line expects a continuation line after it.
    ends_continuation: bool,
    /// The line is a braceless control statement; the next statement belongs
    /// one block level deeper.
    indents_next: bool,
    /// First code token is a control keyword (`if`, `else`, `for`, ...).
    starts_control: bool,
    /// The line contains at least one code token (not only a comment).
    has_code: bool,
    /// A `switch` or `when` keyword appears in code.
    has_switch: bool,
}

/// Lex one line, updating the cross-line comment/text-block flags.
///
/// Tolerant by design: an unterminated normal string or char literal simply
/// ends at the line break (as in the languages themselves), and braces inside
/// any literal or comment are never counted.
fn scan_line(line: &str, in_block_comment: &mut bool, in_text_block: &mut bool) -> Scan {
    let chars: Vec<char> = line.chars().collect();
    let len = chars.len();
    let mut scan = Scan::default();
    let mut head = String::new();
    let mut last_code: Option<char> = None;
    let mut still_leading = true;
    let mut i = 0;

    while i < len {
        if *in_block_comment {
            if chars[i] == '*' && i + 1 < len && chars[i + 1] == '/' {
                *in_block_comment = false;
                i += 2;
            } else {
                i += 1;
            }
            continue;
        }
        if *in_text_block {
            if chars[i] == '"'
                && i + 2 < len
                && chars[i + 1] == '"'
                && chars[i + 2] == '"'
                && !escaped(&chars, i)
            {
                *in_text_block = false;
                i += 3;
            } else {
                i += 1;
            }
            continue;
        }

        let c = chars[i];
        if c.is_whitespace() {
            push_head(&mut head, ' ');
            i += 1;
            continue;
        }
        if c == '/' && i + 1 < len && chars[i + 1] == '/' {
            break;
        }
        if c == '/' && i + 1 < len && chars[i + 1] == '*' {
            *in_block_comment = true;
            i += 2;
            continue;
        }
        if c == '"' {
            scan.has_code = true;
            if i + 2 < len && chars[i + 1] == '"' && chars[i + 2] == '"' {
                *in_text_block = true;
                push_head(&mut head, '"');
                last_code = Some('"');
                still_leading = false;
                i += 3;
                continue;
            }
            push_head(&mut head, '"');
            last_code = Some('"');
            still_leading = false;
            i += 1;
            while i < len {
                if chars[i] == '\\' {
                    i += 2;
                    continue;
                }
                if chars[i] == '"' {
                    i += 1;
                    break;
                }
                i += 1;
            }
            continue;
        }
        if c == '\'' {
            scan.has_code = true;
            push_head(&mut head, '\'');
            last_code = Some('\'');
            still_leading = false;
            i += 1;
            while i < len {
                if chars[i] == '\\' {
                    i += 2;
                    continue;
                }
                if chars[i] == '\'' {
                    i += 1;
                    break;
                }
                i += 1;
            }
            continue;
        }
        if c.is_alphanumeric() || c == '_' || c == '$' {
            scan.has_code = true;
            let start = i;
            while i < len && (chars[i].is_alphanumeric() || chars[i] == '_' || chars[i] == '$') {
                i += 1;
            }
            let word: String = chars[start..i].iter().collect();
            if word == "switch" || word == "when" {
                scan.has_switch = true;
            }
            for ch in &chars[start..i] {
                push_head(&mut head, *ch);
            }
            last_code = Some(chars[i - 1]);
            still_leading = false;
            continue;
        }

        push_head(&mut head, c);
        scan.has_code = true;
        match c {
            '{' => scan.opens += 1,
            '}' => {
                scan.closes += 1;
                if still_leading {
                    scan.leading_closes += 1;
                }
            }
            '(' | '[' => scan.paren_delta += 1,
            ')' | ']' => scan.paren_delta -= 1,
            _ => {}
        }
        if c != '}' {
            still_leading = false;
        }
        last_code = Some(c);
        i += 1;
    }

    let head = head.trim_start();
    let word_end = head
        .find(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$'))
        .unwrap_or(head.len());
    let word = &head[..word_end];
    let rest = head[word_end..].trim_start();
    scan.starts_case = word == "case" || (word == "default" && rest.starts_with(':'));
    scan.starts_with_dot = head.starts_with('.') || head.starts_with("?.");
    scan.starts_closing_paren = head.starts_with(')') || head.starts_with(']');
    scan.starts_control = matches!(
        word,
        "if" | "else" | "for" | "while" | "do" | "try" | "catch" | "finally" | "switch" | "when"
    );

    if !scan.starts_case {
        scan.ends_continuation = last_code.map_or(false, is_continuation_char);
        // A braceless control statement indents the statement it controls.
        if scan.starts_control && scan.opens == 0 && last_code != Some(';') {
            scan.indents_next = true;
        }
    }
    scan
}

fn push_head(head: &mut String, c: char) {
    if head.len() >= 48 {
        return;
    }
    if c == ' ' && (head.is_empty() || head.ends_with(' ')) {
        return;
    }
    head.push(c);
}

/// Odd number of backslashes directly before `index`.
fn escaped(chars: &[char], index: usize) -> bool {
    let mut count = 0;
    let mut j = index;
    while j > 0 && chars[j - 1] == '\\' {
        count += 1;
        j -= 1;
    }
    count % 2 == 1
}

fn is_continuation_char(c: char) -> bool {
    matches!(
        c,
        '+' | '-'
            | '*'
            | '/'
            | '%'
            | '&'
            | '|'
            | '^'
            | '='
            | '<'
            | '>'
            | '?'
            | ':'
            | ','
            | '.'
            | '!'
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fmt(code: &str) -> String {
        format_block(code, &FormatOptions::default())
    }

    #[test]
    fn java_class_and_if_else_are_reindented() {
        let input = "class A {\nvoid f() {\nif (x) {\nfoo();\n} else {\nbar();\n}\n}\n}\n";
        let expected = "class A {\n    void f() {\n        if (x) {\n            foo();\n        } else {\n            bar();\n        }\n    }\n}\n";
        assert_eq!(fmt(input), expected);
    }

    #[test]
    fn java_switch_case_bodies_get_an_extra_level() {
        let input = "switch (v) {\ncase 1:\na();\nbreak;\ndefault:\nb();\n}\n";
        let expected = "switch (v) {\n    case 1:\n        a();\n        break;\n    default:\n        b();\n}\n";
        assert_eq!(fmt(input), expected);
    }

    #[test]
    fn kotlin_when_and_consecutive_closers() {
        let input = "fun greet(name: String) {\nwhen (name) {\n\"a\" -> println(\"hi\")\nelse -> {\nprintln(\"other\")\n}\n}\n}\n";
        let expected = "fun greet(name: String) {\n    when (name) {\n        \"a\" -> println(\"hi\")\n        else -> {\n            println(\"other\")\n        }\n    }\n}\n";
        assert_eq!(fmt(input), expected);
    }

    #[test]
    fn selection_leaves_prefix_and_suffix_byte_identical() {
        let source = "class A {\n    int keep = 1;\n        void f() {\nint x = 2;\n        }\n    int tail = 3;\n}\n";
        let start = source.find("        void f").unwrap();
        let end = source.find("    int tail").unwrap();
        let out = format_selection(source, start..end, &FormatOptions::default());
        let expected = "class A {\n    int keep = 1;\n    void f() {\n        int x = 2;\n    }\n    int tail = 3;\n}\n";
        assert_eq!(out, expected);
        assert_eq!(&out[..start], &source[..start]);
        assert!(out.ends_with("    int tail = 3;\n}\n"));
    }

    #[test]
    fn selection_gets_context_from_unformatted_prefix() {
        // The method is selected, but its depth comes from the prefix.
        let source = "class A {\n  int x;\n  void f() {\nint y;\n}\n}\n";
        let start = source.find("  void f").unwrap();
        let end = source.find("}\n}\n").unwrap() + 2;
        let out = format_selection(source, start..end, &FormatOptions::default());
        assert_eq!(out, "class A {\n  int x;\n    void f() {\n        int y;\n    }\n}\n");
    }

    #[test]
    fn wrapped_arguments_use_continuation_indent() {
        let input = "foo(a,\nb,\nc);\n";
        let expected = "foo(a,\n        b,\n        c);\n";
        assert_eq!(fmt(input), expected);
    }

    #[test]
    fn closing_paren_line_returns_to_block_indent() {
        let input = "class A {\nfoo(\na\n);\n}\n";
        let expected = "class A {\n    foo(\n            a\n    );\n}\n";
        assert_eq!(fmt(input), expected);
    }

    #[test]
    fn trailing_operator_continues_the_expression() {
        let input = "val x = a +\nb\nval y = 1\n";
        let expected = "val x = a +\n        b\nval y = 1\n";
        assert_eq!(fmt(input), expected);
    }

    #[test]
    fn method_chain_after_dot_is_continuation() {
        let input = "val s = list\n.map { it }\n.filter { it > 0 }\n";
        let expected = "val s = list\n        .map { it }\n        .filter { it > 0 }\n";
        assert_eq!(fmt(input), expected);
    }

    #[test]
    fn braceless_if_controls_next_statement() {
        let input = "if (ready)\nrun()\ndone()\n";
        let expected = "if (ready)\n    run()\ndone()\n";
        assert_eq!(fmt(input), expected);
    }

    #[test]
    fn braces_in_strings_chars_and_comments_are_ignored() {
        let input = "class A {\nString s = \"}{\";\nchar c = '{';\n// } {\n/* } { */\nint x;\n}\n";
        let expected = "class A {\n    String s = \"}{\";\n    char c = '{';\n    // } {\n    /* } { */\n    int x;\n}\n";
        assert_eq!(fmt(input), expected);
    }

    #[test]
    fn multi_line_block_comment_stays_aligned() {
        let input = "class A {\n/*\n* one\n*/ int x;\n}\n";
        let expected = "class A {\n    /*\n     * one\n     */ int x;\n}\n";
        assert_eq!(fmt(input), expected);
    }

    #[test]
    fn text_block_contents_are_preserved_verbatim() {
        let input = "class A {\nString s = \"\"\"\n  keep   this\n    { not code }\n\"\"\";\nint x;\n}\n";
        let expected = "class A {\n    String s = \"\"\"\n  keep   this\n    { not code }\n\"\"\";\n    int x;\n}\n";
        assert_eq!(fmt(input), expected);
    }

    #[test]
    fn kotlin_string_template_braces_do_not_change_depth() {
        let input = "fun f() {\nval s = \"${x { y }}\"\nval t = 1\n}\n";
        let expected = "fun f() {\n    val s = \"${x { y }}\"\n    val t = 1\n}\n";
        assert_eq!(fmt(input), expected);
    }

    #[test]
    fn blank_line_runs_are_collapsed() {
        let input = "class A {\n\n\n\n    int x;\n}\n";
        let expected = "class A {\n\n    int x;\n}\n";
        assert_eq!(fmt(input), expected);

        let zero = FormatOptions {
            max_blank_lines: 0,
            ..FormatOptions::default()
        };
        assert_eq!(
            format_block("a\n\n\nb\n", &zero),
            "a\nb\n"
        );
    }

    #[test]
    fn tabs_option_indents_blocks_with_tabs() {
        let options = FormatOptions {
            use_tabs: true,
            ..FormatOptions::default()
        };
        assert_eq!(
            format_block("class A {\nint x;\n}\n", &options),
            "class A {\n\tint x;\n}\n"
        );
    }

    #[test]
    fn crlf_line_endings_are_preserved() {
        let input = "class A {\r\nint x;\r\n}\r\n";
        let expected = "class A {\r\n    int x;\r\n}\r\n";
        assert_eq!(fmt(input), expected);
    }

    #[test]
    fn trailing_whitespace_is_trimmed_by_default() {
        assert_eq!(fmt("class A {   \nint x;  \n}\n"), "class A {\n    int x;\n}\n");
        let keep = FormatOptions {
            trim_trailing_whitespace: false,
            ..FormatOptions::default()
        };
        assert_eq!(
            format_block("int x;  \n", &keep),
            "int x;  \n"
        );
    }

    #[test]
    fn formatting_is_idempotent() {
        let messy = "package a\nobject O {\nfun f(x: Int) = when (x) {\n1 -> {\nprintln(\"one\")\n}\nelse -> println(\"other\")\n}\n}\n";
        let once = fmt(messy);
        let twice = fmt(&once);
        assert_eq!(once, twice);
    }

    #[test]
    fn malformed_input_never_panics() {
        let inputs = [
            "",
            "{{{{",
            "}}}}",
            "class A { \"unterminated",
            "class A { 'x",
            "/* unterminated",
            "\"\"\" unterminated",
            "case",
            "switch (",
            "fun f( {",
            "}\n}\n}\n",
            "class Ä {\nint x;\n}",
            "a\r\nb\r\nc",
        ];
        for input in inputs {
            let out = fmt(input);
            // Re-running on the output must also be safe and stable.
            let again = fmt(&out);
            assert_eq!(out, again, "not idempotent for {input:?}");
        }
    }

    #[test]
    fn out_of_range_and_reversed_selections_are_clamped() {
        let source = "class A {\nint x;\n}\n";
        let options = FormatOptions::default();
        assert_eq!(format_selection(source, 100..200, &options), source);
        assert_eq!(
            format_selection(source, 0..source.len(), &options),
            format_block(source, &options)
        );
        // Reversed range equals the forward range.
        assert_eq!(
            format_selection(source, 5..2, &options),
            format_selection(source, 2..5, &options)
        );
    }

    #[test]
    fn selection_inside_multibyte_text_is_safe() {
        let source = "// héllo wörld\nint x;\n";
        let out = format_selection(source, 4..6, &FormatOptions::default());
        assert_eq!(out, "// héllo wörld\nint x;\n");
    }

    #[test]
    fn empty_source_stays_empty() {
        assert_eq!(fmt(""), "");
        assert_eq!(format_selection("", 0..0, &FormatOptions::default()), "");
    }
}
