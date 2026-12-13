//! Introduce variable refactoring (parity catalog RS-070).
//!
//! Extracts a repeated expression from one statement into a local `val` and
//! replaces every use on that statement with the new name. This is a
//! heuristic, not a parser: the expression is the trimmed selection, and
//! anything that could reorder or repeat a side effect (increments,
//! assignments, calls) is refused instead of guessed at.
//!
//! Offsets are character offsets, matching the editor's selection model, so
//! every slice goes through `Vec<char>`: a multi-byte character before the
//! selection must not shift the answer or split a character.

/// One introduced local variable and the rewritten document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Introduction {
    /// Rewritten document, with the new `val` line before the statement.
    pub text: String,
    /// Name of the introduced variable.
    pub name: String,
    /// Extracted expression, trimmed.
    pub expression: String,
    /// Occurrences on the statement line replaced by `name`.
    pub replaced: usize,
}

/// Introduce `name` for the selected expression, or `None` when unusable.
pub fn introduce(text: &str, start: usize, end: usize, name: &str) -> Option<Introduction> {
    let chars: Vec<char> = text.chars().collect();
    let start = start.min(chars.len());
    let end = end.min(chars.len());
    if start >= end {
        return None;
    }

    let selection: String = chars[start..end].iter().collect();
    // A statement is one line; a selection crossing lines has no single
    // insertion point that keeps evaluation order obvious.
    if selection.contains('\n') || selection.contains('\r') {
        return None;
    }
    let expression = selection.trim();
    if expression.is_empty() {
        return None;
    }
    let name = name.trim();
    if name.is_empty() {
        return None;
    }
    // Repeating or reordering a side effect would change behaviour.
    if has_side_effects(expression) {
        return None;
    }
    // `val value = value` introduces nothing.
    if expression == name && is_identifier(expression) {
        return None;
    }

    // The statement line is the line containing the selection start.
    let line_start = chars[..start]
        .iter()
        .rposition(|ch| *ch == '\n')
        .map_or(0, |newline| newline + 1);
    let line_end = chars[start..]
        .iter()
        .position(|ch| *ch == '\n')
        .map_or(chars.len(), |offset| start + offset);

    let indent: String = chars[line_start..]
        .iter()
        .take_while(|ch| **ch == ' ' || **ch == '\t')
        .collect();
    let line: Vec<char> = chars[line_start..line_end].to_vec();
    let needle: Vec<char> = expression.chars().collect();
    let (rewritten, replaced) = replace_all(&line, &needle, name);
    // The selection sat inside a larger identifier, so it was not really an
    // occurrence of an expression and there is nothing meaningful to extract.
    if replaced == 0 {
        return None;
    }

    // Insert before the statement, so the value is computed before its uses.
    let mut out = String::with_capacity(text.len() + expression.len() + name.len() + 8);
    out.extend(chars[..line_start].iter());
    out.push_str(&indent);
    out.push_str("val ");
    out.push_str(name);
    out.push_str(" = ");
    out.push_str(expression);
    out.push('\n');
    out.push_str(&rewritten);
    out.extend(chars[line_end..].iter());

    Some(Introduction {
        text: out,
        name: name.to_string(),
        expression: expression.to_string(),
        replaced,
    })
}

/// Identifier at character offset `offset`, for suggesting a variable name.
pub fn name_at(text: &str, offset: usize) -> Option<String> {
    let chars: Vec<char> = text.chars().collect();
    if offset >= chars.len() || !is_ident_char(chars[offset]) {
        return None;
    }
    let mut start = offset;
    while start > 0 && is_ident_char(chars[start - 1]) {
        start -= 1;
    }
    let mut end = offset + 1;
    while end < chars.len() && is_ident_char(chars[end]) {
        end += 1;
    }
    // A number scans like a word but cannot name a variable.
    if chars[start].is_alphabetic() || chars[start] == '_' {
        Some(chars[start..end].iter().collect())
    } else {
        None
    }
}

/// How many standalone occurrences of `expression` appear in `text`.
pub fn repeated_calls(text: &str, expression: &str) -> usize {
    let chars: Vec<char> = text.chars().collect();
    let needle: Vec<char> = expression.trim().chars().collect();
    let mut count = 0;
    let mut cursor = 0;
    while let Some(index) = find_occurrence(&chars, &needle, cursor) {
        count += 1;
        cursor = index + needle.len();
    }
    count
}

/// Whether character offset `offset` sits inside a braced `if`, `else` or
/// `when` body. The region starts after the opening brace and ends with its
/// matching close; a nested block inside it still counts as the branch.
pub fn inside_branch(text: &str, offset: usize) -> bool {
    let chars: Vec<char> = text.chars().collect();
    open_blocks(&chars, offset)
        .iter()
        .any(|block| block.branch)
}

/// Whether `start..end` stays inside one block, so the introduced variable can
/// be declared in the narrowest enclosing block and serve every occurrence.
/// An expression that spans an `if` and an `else` body (or any two sibling
/// blocks) is refused.
pub fn scope_ok(text: &str, start: usize, end: usize) -> Result<(), String> {
    let chars: Vec<char> = text.chars().collect();
    let start = start.min(chars.len());
    let end = end.min(chars.len());
    if start >= end {
        return Err("selection is empty".to_string());
    }
    let first = open_blocks(&chars, start);
    let last = open_blocks(&chars, end - 1);
    let same_block = match (first.last(), last.last()) {
        (None, None) => true,
        (Some(a), Some(b)) => a.at == b.at,
        _ => false,
    };
    if !same_block {
        return Err("expression spans two blocks; introduce it inside one branch".to_string());
    }
    Ok(())
}

/// Whether evaluating `expression` once cannot change behaviour. A call,
/// including a trailing-lambda call, is unsafe: a repeated call must run
/// exactly as many times as it did before.
pub fn evaluation_order_safe(expression: &str) -> bool {
    !calls_something(expression)
}

/// Rewrite `text` with one `val name = expression` declaration, or explain
/// why the introduction is unsafe.
pub fn plan(text: &str, start: usize, end: usize, name: &str) -> Result<String, String> {
    scope_ok(text, start, end)?;
    let chars: Vec<char> = text.chars().collect();
    let start = start.min(chars.len());
    let end = end.min(chars.len());
    let selection: String = chars[start..end].iter().collect();
    let expression = selection.trim();
    if expression.is_empty() {
        return Err("selection is empty".to_string());
    }
    if !evaluation_order_safe(expression) {
        return Err(format!(
            "`{expression}` calls something; extracting it would change how often it runs"
        ));
    }
    introduce(text, start, end, name)
        .map(|introduction| introduction.text)
        .ok_or_else(|| format!("`{expression}` cannot be introduced on one statement"))
}

/// Whether `expression` can have a side effect or read an assignment.
fn has_side_effects(expression: &str) -> bool {
    if expression.contains("++") || expression.contains("--") || expression.contains('=') {
        return true;
    }
    // A call is an identifier immediately followed by `(`; a grouping
    // parenthesis has an operator, a space or nothing before it.
    let chars: Vec<char> = expression.chars().collect();
    chars
        .windows(2)
        .any(|pair| pair[1] == '(' && (pair[0].is_alphanumeric() || pair[0] == '_'))
}

/// Whether `text` is a single identifier.
fn is_identifier(text: &str) -> bool {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) if first.is_alphabetic() || first == '_' => chars.all(is_ident_char),
        _ => false,
    }
}

/// Whether `ch` can appear inside an identifier.
fn is_ident_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

/// One open brace block.
#[derive(Debug, Clone, Copy)]
struct OpenBlock {
    /// Character offset of the opening brace, identifying the block.
    at: usize,
    /// Whether a branch keyword (`if`, `else`, `when`) precedes the brace.
    branch: bool,
}

/// Open brace blocks at `offset`, outermost first. Braces inside strings,
/// character literals and comments do not count. A brace is a branch body
/// when an `if`, `else` or `when` keyword was seen since the previous brace.
fn open_blocks(chars: &[char], offset: usize) -> Vec<OpenBlock> {
    let mut stack: Vec<OpenBlock> = Vec::new();
    let mut pending_branch = false;
    let limit = offset.min(chars.len());
    let mut index = 0;
    while index < limit {
        if chars[index] == '/' && index + 1 < limit && chars[index + 1] == '/' {
            index += 2;
            while index < limit && chars[index] != '\n' {
                index += 1;
            }
            continue;
        }
        if chars[index] == '/' && index + 1 < limit && chars[index + 1] == '*' {
            index += 2;
            let mut depth = 1;
            while index < limit && depth > 0 {
                if chars[index] == '/' && index + 1 < limit && chars[index + 1] == '*' {
                    depth += 1;
                    index += 2;
                } else if chars[index] == '*' && index + 1 < limit && chars[index + 1] == '/' {
                    depth -= 1;
                    index += 2;
                } else {
                    index += 1;
                }
            }
            continue;
        }
        if let Some(next) = skip_literal(chars, index) {
            index = next;
            continue;
        }
        match chars[index] {
            '{' => {
                stack.push(OpenBlock {
                    at: index,
                    branch: pending_branch,
                });
                pending_branch = false;
            }
            '}' => {
                stack.pop();
                pending_branch = false;
            }
            ch if ch.is_alphabetic() || ch == '_' => {
                let start = index;
                while index < limit && is_ident_char(chars[index]) {
                    index += 1;
                }
                let word: String = chars[start..index].iter().collect();
                if word == "if" || word == "else" || word == "when" {
                    pending_branch = true;
                }
                continue;
            }
            _ => {}
        }
        index += 1;
    }
    stack
}

/// Index just past the string or character literal starting at `index`, or
/// `None` when `chars[index]` does not start one. Kotlin raw strings (`"""`)
/// and escapes are handled; an unterminated literal runs to the end.
fn skip_literal(chars: &[char], index: usize) -> Option<usize> {
    match chars[index] {
        '"' => {
            if index + 2 < chars.len() && chars[index + 1] == '"' && chars[index + 2] == '"' {
                let mut end = index + 3;
                while end + 2 < chars.len() {
                    if chars[end] == '"' && chars[end + 1] == '"' && chars[end + 2] == '"' {
                        return Some(end + 3);
                    }
                    end += 1;
                }
                Some(chars.len())
            } else {
                let mut end = index + 1;
                while end < chars.len() {
                    if chars[end] == '\\' {
                        end += 2;
                    } else if chars[end] == '"' {
                        return Some(end + 1);
                    } else {
                        end += 1;
                    }
                }
                Some(chars.len())
            }
        }
        '\'' => {
            let mut end = index + 1;
            while end < chars.len() {
                if chars[end] == '\\' {
                    end += 2;
                } else if chars[end] == '\'' {
                    return Some(end + 1);
                } else {
                    end += 1;
                }
            }
            Some(chars.len())
        }
        _ => None,
    }
}

/// Whether `expression` contains a call: an identifier (or a closing `)`/`]`)
/// immediately followed by `(`, or an identifier followed by a lambda brace.
fn calls_something(expression: &str) -> bool {
    let chars: Vec<char> = expression.chars().collect();
    let mut index = 0;
    while index < chars.len() {
        if let Some(next) = skip_literal(&chars, index) {
            index = next;
            continue;
        }
        let ch = chars[index];
        if ch == '(' || ch == '{' {
            let mut back = index;
            while back > 0 && chars[back - 1].is_whitespace() {
                back -= 1;
            }
            if back > 0 {
                let previous = chars[back - 1];
                if ch == '(' && (previous == ')' || previous == ']') {
                    return true;
                }
                if is_ident_char(previous) {
                    let mut word_start = back - 1;
                    while word_start > 0 && is_ident_char(chars[word_start - 1]) {
                        word_start -= 1;
                    }
                    let word: String = chars[word_start..back].iter().collect();
                    if !is_control_keyword(&word) {
                        return true;
                    }
                }
            }
        }
        index += 1;
    }
    false
}

/// Keyword that is followed by `(` or `{` without being a call.
fn is_control_keyword(word: &str) -> bool {
    matches!(
        word,
        "if" | "else"
            | "when"
            | "while"
            | "for"
            | "return"
            | "is"
            | "as"
            | "in"
            | "try"
            | "catch"
            | "finally"
    )
}

/// Replace standalone occurrences of `needle` in `line` with `replacement`.
fn replace_all(line: &[char], needle: &[char], replacement: &str) -> (String, usize) {
    let mut out = String::with_capacity(line.len());
    let mut replaced = 0;
    let mut cursor = 0;
    while let Some(index) = find_occurrence(line, needle, cursor) {
        out.extend(line[cursor..index].iter());
        out.push_str(replacement);
        cursor = index + needle.len();
        replaced += 1;
    }
    out.extend(line[cursor..].iter());
    (out, replaced)
}

/// Next occurrence of `needle` at or after `from` that is not embedded in a
/// longer identifier.
fn find_occurrence(line: &[char], needle: &[char], from: usize) -> Option<usize> {
    if needle.is_empty() {
        return None;
    }
    let mut index = from;
    while index + needle.len() <= line.len() {
        if &line[index..index + needle.len()] == needle
            && has_word_boundaries(line, index, needle.len())
        {
            return Some(index);
        }
        index += 1;
    }
    None
}

/// Whether the match at `start..start+len` stands alone as a word. An edge
/// that is not an identifier character (a quote, a parenthesis) imposes no
/// boundary on that side.
fn has_word_boundaries(line: &[char], start: usize, len: usize) -> bool {
    let end = start + len;
    let before_ok = !is_ident_char(line[start]) || start == 0 || !is_ident_char(line[start - 1]);
    let after_ok = !is_ident_char(line[end - 1]) || end == line.len() || !is_ident_char(line[end]);
    before_ok && after_ok
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Character span of the first `needle` in `text`.
    fn span(text: &str, needle: &str) -> (usize, usize) {
        let byte = text.find(needle).expect("needle should be present");
        let start = text[..byte].chars().count();
        (start, start + needle.chars().count())
    }

    #[test]
    fn repeated_arithmetic_replaces_every_occurrence() {
        let text = "    val total = price * count + price * count;";
        let (start, end) = span(text, "price * count");
        let intro = introduce(text, start, end, "unit").expect("introduction should succeed");
        assert_eq!(intro.expression, "price * count");
        assert_eq!(intro.replaced, 2);
        assert_eq!(
            intro.text,
            "    val unit = price * count\n    val total = unit + unit;"
        );
    }

    #[test]
    fn string_literal_expression_is_extracted() {
        let text = "val greeting = \"hello\" + \"hello\"";
        let (start, end) = span(text, "\"hello\"");
        let intro = introduce(text, start, end, "word").expect("introduction should succeed");
        assert_eq!(intro.expression, "\"hello\"");
        assert_eq!(intro.replaced, 2);
        assert_eq!(intro.text, "val word = \"hello\"\nval greeting = word + word");
    }

    #[test]
    fn expression_with_a_call_is_refused() {
        let text = "val x = compute(a) + compute(a)";
        let (start, end) = span(text, "compute(a)");
        assert_eq!(introduce(text, start, end, "value"), None);
    }

    #[test]
    fn multiline_selection_is_refused() {
        let text = "val x = a +\n    b";
        let (start, end) = span(text, "a +\n    b");
        assert_eq!(introduce(text, start, end, "sum"), None);
    }

    #[test]
    fn empty_selection_is_refused() {
        assert_eq!(introduce("val x = 1", 4, 4, "value"), None);
        assert_eq!(introduce("val x = 1", 3, 4, "value"), None);
    }

    #[test]
    fn statement_indentation_is_reused() {
        let text = "        val x = foo + foo;";
        let (start, end) = span(text, "foo");
        let intro = introduce(text, start, end, "bar").expect("introduction should succeed");
        assert_eq!(intro.text, "        val bar = foo\n        val x = bar + bar;");
    }

    #[test]
    fn single_use_is_replaced_once() {
        let text = "val y = width * 2";
        let (start, end) = span(text, "width * 2");
        let intro = introduce(text, start, end, "double").expect("introduction should succeed");
        assert_eq!(intro.replaced, 1);
        assert_eq!(intro.text, "val double = width * 2\nval y = double");
    }

    #[test]
    fn name_at_suggests_the_identifier_under_the_offset() {
        assert_eq!(
            name_at("val total = price * count", 4),
            Some("total".to_string())
        );
        assert_eq!(
            name_at("val total = price * count", 6),
            Some("total".to_string())
        );
        assert_eq!(name_at("val total = price * count", 3), None);
        assert_eq!(name_at("val total = price * count", 99), None);
    }

    #[test]
    fn bare_identifier_equal_to_name_is_refused() {
        let text = "val x = value + value";
        let (start, end) = span(text, "value");
        assert_eq!(introduce(text, start, end, "value"), None);
    }

    #[test]
    fn assignment_expression_is_refused() {
        let text = "val x = a == b";
        let (start, end) = span(text, "a == b");
        assert_eq!(introduce(text, start, end, "same"), None);
    }

    #[test]
    fn only_the_statement_line_is_rewritten() {
        let text = "val a = x + x\nval b = x + x";
        let (start, end) = span(text, "x + x");
        let intro = introduce(text, start, end, "sum").expect("introduction should succeed");
        assert_eq!(intro.text, "val sum = x + x\nval a = sum\nval b = x + x");
    }

    #[test]
    fn unicode_selection_uses_character_offsets() {
        let text = "val café = crème + crème";
        let (start, end) = span(text, "crème");
        let intro = introduce(text, start, end, "twice").expect("introduction should succeed");
        assert_eq!(intro.text, "val twice = crème\nval café = twice + twice");
    }

    #[test]
    fn longer_identifier_is_not_part_of_the_expression() {
        let text = "val x = count + counter";
        let (start, end) = span(text, "count");
        let intro = introduce(text, start, end, "c").expect("introduction should succeed");
        assert_eq!(intro.replaced, 1);
        assert_eq!(intro.text, "val c = count\nval x = c + counter");
    }

    #[test]
    fn repeated_calls_counts_standalone_occurrences() {
        let text = "val x = price * count + price * count\nval y = price";
        assert_eq!(repeated_calls(text, "price * count"), 2);
        assert_eq!(repeated_calls(text, "price"), 3);
        assert_eq!(repeated_calls(text, "counter"), 0);
        assert_eq!(repeated_calls(text, ""), 0);
    }

    #[test]
    fn inside_branch_detects_if_else_and_when_bodies() {
        let text = "fun f() {\n    if (cond) {\n        alpha\n    } else {\n        beta\n    }\n    when (mode) {\n        1 -> {\n            gamma\n        }\n    }\n    delta\n}";
        assert!(!inside_branch(text, span(text, "cond").0));
        assert!(inside_branch(text, span(text, "alpha").0));
        assert!(inside_branch(text, span(text, "beta").0));
        assert!(inside_branch(text, span(text, "gamma").0));
        assert!(!inside_branch(text, span(text, "delta").0));
    }

    #[test]
    fn inside_branch_ignores_braces_in_strings() {
        let text = "if (x) {\n    val s = \"}\"\n    alpha\n}";
        assert!(inside_branch(text, span(text, "alpha").0));
    }

    #[test]
    fn scope_ok_accepts_one_branch_and_rejects_two() {
        let text = "if (c) {\n    a + a\n} else {\n    b\n}";
        let (start, end) = span(text, "a + a");
        assert_eq!(scope_ok(text, start, end), Ok(()));

        let branches = "if (c) {\n    left\n} else {\n    right\n}";
        let start = span(branches, "left").0;
        let end = span(branches, "right").1;
        assert!(scope_ok(branches, start, end).is_err());
        assert!(scope_ok("val x = 1", 4, 4).is_err());
    }

    #[test]
    fn evaluation_order_is_unsafe_for_calls() {
        assert!(!evaluation_order_safe("compute(a)"));
        assert!(!evaluation_order_safe("compute (a)"));
        assert!(!evaluation_order_safe("items.map { it }"));
        assert!(evaluation_order_safe("price * count"));
        assert!(evaluation_order_safe("(a + b) * c"));
        assert!(evaluation_order_safe("obj.value"));
        assert!(evaluation_order_safe("\"call(\""));
        assert!(evaluation_order_safe("if (a) b else c"));
    }

    #[test]
    fn plan_rewrites_a_pure_repeated_expression_once() {
        let text = "    val total = price * count + price * count;";
        let (start, end) = span(text, "price * count");
        let planned = plan(text, start, end, "unit").expect("plan should succeed");
        assert_eq!(
            planned,
            "    val unit = price * count\n    val total = unit + unit;"
        );

        let branch = "if (c) {\n    val x = a + a\n}";
        let (start, end) = span(branch, "a + a");
        let planned = plan(branch, start, end, "sum").expect("plan should succeed");
        assert_eq!(planned, "if (c) {\n    val sum = a + a\n    val x = sum\n}");
    }

    #[test]
    fn plan_rejects_calls_and_cross_branch_expressions() {
        let text = "val x = compute(a) + compute(a)";
        let (start, end) = span(text, "compute(a)");
        assert!(plan(text, start, end, "value").is_err());

        let branches = "if (c) {\n    left\n} else {\n    right\n}";
        let start = span(branches, "left").0;
        let end = span(branches, "right").1;
        assert!(plan(branches, start, end, "value").is_err());

        assert!(plan("val x = 1", 4, 4, "value").is_err());
    }
}
