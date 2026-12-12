//! Syntax-aware statement movement.
//!
//! Reordering code from the keyboard must move a whole statement, not a line:
//! a multi-line `if` block travels as one unit and the comments that document
//! it travel with it. Parsing is line-oriented and only tracks bracket depth
//! outside strings and comments, which is enough to find statement boundaries
//! without a full language parser.

use std::iter::Peekable;
use std::str::CharIndices;

/// One brace-balanced statement, with inclusive 1-based line numbers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Statement {
    pub start_line: usize,
    pub end_line: usize,
    pub text: String,
}

/// Line suffixes that mean the statement continues on the next line.
const CONTINUATION_SUFFIXES: &[&str] = &[
    ",", "+", "-", "*", "/", "%", "=", "==", "!=", "<=", ">=", "&&", "||", "&", "|", "^",
    "<<", ">>", ".", "::", "=>", "->", "(", "[", "{", ":", "?", "\\",
];

/// Cross-line scanner state: only block comments can span lines here.
#[derive(Clone, Copy, Default)]
struct ScanState {
    in_block_comment: bool,
}

/// Bracket positions in `line`, ignoring brackets inside strings and comments.
fn code_events(line: &str, state: &mut ScanState) -> Vec<(usize, char)> {
    let mut events = Vec::new();
    let mut chars = line.char_indices().peekable();
    while let Some((index, ch)) = chars.next() {
        if state.in_block_comment {
            if ch == '*' && matches!(chars.peek(), Some((_, '/'))) {
                chars.next();
                state.in_block_comment = false;
            }
            continue;
        }
        match ch {
            '/' => match chars.peek() {
                Some((_, '/')) => break,
                Some((_, '*')) => {
                    chars.next();
                    state.in_block_comment = true;
                }
                _ => {}
            },
            '"' => skip_string(&mut chars),
            // A brace inside `'{'` is data, not structure; lifetimes stay put.
            '\'' => skip_char_literal(&mut chars),
            '{' | '}' | '(' | ')' | '[' | ']' => events.push((index, ch)),
            _ => {}
        }
    }
    events
}

fn skip_string(chars: &mut Peekable<CharIndices<'_>>) {
    while let Some((_, ch)) = chars.next() {
        match ch {
            '\\' => {
                chars.next();
            }
            '"' => break,
            _ => {}
        }
    }
}

/// Consume a character literal such as `'{'`, but leave `'a` lifetimes alone.
fn skip_char_literal(chars: &mut Peekable<CharIndices<'_>>) {
    let mut look = chars.clone();
    let Some((_, first)) = look.next() else {
        return;
    };
    let consumed = if first == '\\' {
        look.next();
        if matches!(look.next(), Some((_, '\''))) {
            3
        } else {
            return;
        }
    } else if matches!(look.next(), Some((_, '\''))) {
        2
    } else {
        return;
    };
    for _ in 0..consumed {
        chars.next();
    }
}

/// 0-based line indexes of the first `{` and its matching `}`.
fn block_bounds(lines: &[&str]) -> Option<(usize, usize)> {
    let mut state = ScanState::default();
    let mut depth = 0usize;
    let mut open_line = None;
    for (line_index, line) in lines.iter().enumerate() {
        for (_, ch) in code_events(line, &mut state) {
            match ch {
                '{' => {
                    open_line.get_or_insert(line_index);
                    depth += 1;
                }
                '}' if depth > 0 => {
                    depth -= 1;
                    if depth == 0 {
                        if let Some(open) = open_line {
                            return Some((open, line_index));
                        }
                    }
                }
                _ => {}
            }
        }
    }
    None
}

/// Bracket nesting while walking a statement line by line.
#[derive(Clone, Copy, Default)]
struct Depth {
    braces: usize,
    parens: usize,
    brackets: usize,
    scan: ScanState,
}

impl Depth {
    fn is_open(self) -> bool {
        self.braces + self.parens + self.brackets > 0 || self.scan.in_block_comment
    }
}

fn scan_line(line: &str, depth: &mut Depth) {
    for (_, ch) in code_events(line, &mut depth.scan) {
        match ch {
            '{' => depth.braces += 1,
            '}' => depth.braces = depth.braces.saturating_sub(1),
            '(' => depth.parens += 1,
            ')' => depth.parens = depth.parens.saturating_sub(1),
            '[' => depth.brackets += 1,
            ']' => depth.brackets = depth.brackets.saturating_sub(1),
            _ => {}
        }
    }
}

fn line_needs_more(line: &str) -> bool {
    let trimmed = line.trim_end();
    !trimmed.is_empty()
        && CONTINUATION_SUFFIXES
            .iter()
            .any(|suffix| trimmed.ends_with(suffix))
}

/// Whether the next non-blank line continues this statement.
fn next_starts_continuation(lines: &[&str], index: usize, limit: usize) -> bool {
    let Some(next) = lines[index + 1..limit]
        .iter()
        .map(|line| line.trim())
        .find(|line| !line.is_empty())
    else {
        return false;
    };
    if next.starts_with('{') {
        return opens_block(lines[index].trim());
    }
    next.starts_with("else")
        || next.starts_with('.')
        || next.starts_with('?')
        || next.starts_with(')')
        || next.starts_with(']')
        || next.starts_with("&&")
        || next.starts_with("||")
        || next.starts_with("as ")
        || next.starts_with("where")
}

/// A line that introduces a block may put its `{` on the following line.
fn opens_block(line: &str) -> bool {
    const KEYWORDS: &[&str] = &[
        "if", "else", "for", "while", "loop", "match", "fn", "impl", "trait", "struct",
        "enum", "union", "mod", "unsafe", "extern",
    ];
    line.split_whitespace()
        .any(|word| KEYWORDS.contains(&word.trim_end_matches('(')))
}

/// 0-based last line of the statement starting at `start`.
fn statement_end(lines: &[&str], start: usize, limit: usize) -> usize {
    let mut depth = Depth::default();
    let mut end = start;
    for index in start..limit {
        scan_line(lines[index], &mut depth);
        end = index;
        if depth.is_open() {
            continue;
        }
        if line_needs_more(lines[index]) || next_starts_continuation(lines, index, limit) {
            continue;
        }
        break;
    }
    end
}

/// Statements of the outermost block body.
///
/// Leading `//` comments belong to the statement they document, so a moved
/// statement keeps its explanation. Blank lines separate statements and are
/// not part of any statement.
pub fn statements(text: &str) -> Vec<Statement> {
    let lines: Vec<&str> = text.split('\n').collect();
    let Some((open, close)) = block_bounds(&lines) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    let mut index = open + 1;
    let mut comments: Vec<usize> = Vec::new();
    while index < close {
        let trimmed = lines[index].trim();
        if trimmed.is_empty() {
            comments.clear();
            index += 1;
            continue;
        }
        if trimmed.starts_with("//") {
            comments.push(index);
            index += 1;
            continue;
        }
        let end = statement_end(&lines, index, close);
        let start = comments.first().copied().unwrap_or(index);
        found.push(Statement {
            start_line: start + 1,
            end_line: end + 1,
            text: lines[start..=end].join("\n"),
        });
        comments.clear();
        index = end + 1;
    }
    found
}

/// The statement whose inclusive line range contains `line`.
pub fn statement_at(text: &str, line: usize) -> Option<Statement> {
    statements(text)
        .into_iter()
        .find(|statement| statement.start_line <= line && line <= statement.end_line)
}

/// Extended range of `statement`, including contiguous `//` lines above it.
pub fn with_comments(text: &str, statement: &Statement) -> (usize, usize) {
    let lines: Vec<&str> = text.split('\n').collect();
    let mut start = statement.start_line.max(1);
    while start > 1 {
        let Some(previous) = lines.get(start - 2) else {
            break;
        };
        if previous.trim().starts_with("//") {
            start -= 1;
        } else {
            break;
        }
    }
    (start, statement.end_line)
}

/// Move the statement at `line` above its previous sibling.
pub fn move_up(text: &str, line: usize) -> Option<String> {
    let all = statements(text);
    let index = all
        .iter()
        .position(|statement| statement.start_line <= line && line <= statement.end_line)?;
    if index == 0 {
        return None;
    }
    let previous = &all[index - 1];
    let current = &all[index];
    let (previous_start, previous_end) = with_comments(text, previous);
    let (current_start, current_end) = with_comments(text, current);
    swap_blocks(
        text,
        previous_start,
        previous_end,
        current_start,
        current_end,
    )
}

/// Move the statement at `line` below its next sibling.
pub fn move_down(text: &str, line: usize) -> Option<String> {
    let all = statements(text);
    let index = all
        .iter()
        .position(|statement| statement.start_line <= line && line <= statement.end_line)?;
    if index + 1 >= all.len() {
        return None;
    }
    let current = &all[index];
    let next = &all[index + 1];
    let (current_start, current_end) = with_comments(text, current);
    let (next_start, next_end) = with_comments(text, next);
    swap_blocks(text, current_start, current_end, next_start, next_end)
}

/// Replace two ordered line blocks with the second followed by the first.
///
/// Lines between the blocks (usually blank separators) stay between them, and
/// everything outside the two blocks is copied unchanged.
fn swap_blocks(
    text: &str,
    first_start: usize,
    first_end: usize,
    second_start: usize,
    second_end: usize,
) -> Option<String> {
    let lines: Vec<&str> = text.split('\n').collect();
    if first_start == 0
        || second_start == 0
        || first_start > first_end
        || first_end >= second_start
        || second_end < second_start
        || second_end > lines.len()
    {
        return None;
    }
    let first = &lines[first_start - 1..first_end];
    let gap = &lines[first_end..second_start - 1];
    let second = &lines[second_start - 1..second_end];
    let mut out = Vec::with_capacity(lines.len());
    out.extend_from_slice(&lines[..first_start - 1]);
    out.extend_from_slice(second);
    out.extend_from_slice(gap);
    out.extend_from_slice(first);
    out.extend_from_slice(&lines[second_end..]);
    Some(out.join("\n"))
}

/// Short human-readable count for the status bar.
pub fn summary(text: &str) -> String {
    format!("{} statement(s) in block", statements(text).len())
}

#[cfg(test)]
mod tests {
    use super::*;

    const TWO: &str = "fn main() {\n    let a = 1;\n    let b = 2;\n}\n";

    #[test]
    fn two_simple_statements() {
        let found = statements(TWO);
        assert_eq!(found.len(), 2);
        assert_eq!((found[0].start_line, found[0].end_line), (2, 2));
        assert_eq!(found[0].text, "    let a = 1;");
        assert_eq!((found[1].start_line, found[1].end_line), (3, 3));
    }

    #[test]
    fn multi_line_if_block_is_one_statement() {
        let text = "fn main() {\n    if x {\n        a();\n    }\n    b();\n}\n";
        let found = statements(text);
        assert_eq!(found.len(), 2);
        assert_eq!((found[0].start_line, found[0].end_line), (2, 4));
        assert_eq!((found[1].start_line, found[1].end_line), (5, 5));
    }

    #[test]
    fn nested_braces_are_counted() {
        let text = "fn main() {\n    if x {\n        while y {\n            z();\n        }\n    }\n    done();\n}\n";
        let found = statements(text);
        assert_eq!(found.len(), 2);
        assert_eq!((found[0].start_line, found[0].end_line), (2, 6));
    }

    #[test]
    fn comments_are_attached_to_the_following_statement() {
        let text = "fn main() {\n    // first\n    // second\n    let a = 1;\n    let b = 2;\n}\n";
        let found = statements(text);
        assert_eq!(found.len(), 2);
        assert_eq!((found[0].start_line, found[0].end_line), (2, 4));
        assert!(found[0].text.contains("// first"));
        assert!(found[0].text.contains("// second"));
        assert_eq!(with_comments(text, &found[0]), (2, 4));
        assert_eq!(with_comments(text, &found[1]), (5, 5));
    }

    #[test]
    fn move_up_swaps_with_previous_sibling() {
        let expected = "fn main() {\n    let b = 2;\n    let a = 1;\n}\n";
        assert_eq!(move_up(TWO, 3), Some(expected.to_string()));
    }

    #[test]
    fn move_up_first_statement_is_none() {
        assert_eq!(move_up(TWO, 2), None);
        assert_eq!(move_up(TWO, 99), None);
    }

    #[test]
    fn move_down_swaps_with_next_sibling() {
        let expected = "fn main() {\n    let b = 2;\n    let a = 1;\n}\n";
        assert_eq!(move_down(TWO, 2), Some(expected.to_string()));
    }

    #[test]
    fn move_down_last_statement_is_none() {
        assert_eq!(move_down(TWO, 3), None);
    }

    #[test]
    fn statement_at_a_line_inside_the_block() {
        let found = statement_at(TWO, 2).expect("line 2 is in the first statement");
        assert_eq!(found.text, "    let a = 1;");
        assert!(statement_at(TWO, 1).is_none());
        assert!(statement_at(TWO, 4).is_none());
    }

    #[test]
    fn summary_counts_statements() {
        assert_eq!(summary(TWO), "2 statement(s) in block");
        assert_eq!(summary(""), "0 statement(s) in block");
    }

    #[test]
    fn empty_text_has_no_statements() {
        assert!(statements("").is_empty());
        assert!(statement_at("", 1).is_none());
        assert_eq!(move_up("", 1), None);
        assert_eq!(move_down("", 1), None);
    }
}
