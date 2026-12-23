//! Introduce variable refactoring (parity catalog RS-070).
//!
//! Extracts a repeated expression from one statement into a local `val` and
//! replaces every use on that statement with the new name. This is a
//! heuristic, not a parser: the expression is the trimmed selection, every
//! occurrence must resolve in one scope, and anything that could reorder or
//! repeat a side effect (increments, assignments, calls, short-circuit guards)
//! is refused instead of guessed at.
//!
//! Offsets are character offsets, matching the editor's selection model, so
//! every slice goes through `Vec<char>`: a multi-byte character before the
//! selection must not shift the answer or split a character.

/// One introduced local variable and the rewritten document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Introduction {
    /// Rewritten document, with the new `val` line before the first use.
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
    introduce_checked(text, start, end, name).ok()
}

/// Introduce `name`, or explain why doing so would not preserve behaviour.
fn introduce_checked(
    text: &str,
    start: usize,
    end: usize,
    name: &str,
) -> Result<Introduction, String> {
    let chars: Vec<char> = text.chars().collect();
    let start = start.min(chars.len());
    let end = end.min(chars.len());
    if start >= end {
        return Err("selection is empty".to_string());
    }

    let selection: String = chars[start..end].iter().collect();
    // A statement is one line; a selection crossing lines has no single
    // insertion point that keeps evaluation order obvious.
    if selection.contains('\n') || selection.contains('\r') {
        return Err("selection spans more than one line".to_string());
    }
    let leading = selection
        .chars()
        .take_while(|ch| ch.is_whitespace())
        .count();
    let expression = selection.trim();
    if expression.is_empty() {
        return Err("selection is empty".to_string());
    }
    let name = name.trim();
    if name.is_empty() {
        return Err("the new name is empty".to_string());
    }
    // Repeating or reordering a side effect would change behaviour. Calls are
    // refused even with whitespace before `(` and even when repeated.
    if has_side_effects(expression) || calls_something(expression) {
        return Err(format!(
            "`{expression}` has a side effect; extracting it would change how often it runs"
        ));
    }
    // `val value = value` introduces nothing.
    if expression == name && is_identifier(expression) {
        return Err(format!("`{expression}` is already named `{name}`"));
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

    let line: Vec<char> = chars[line_start..line_end].to_vec();
    let needle: Vec<char> = expression.chars().collect();
    let protected = protected_ranges(&line);
    let occurrences = occurrences(&line, &needle, &protected);
    // The selection sat inside a larger identifier or a literal, so it was
    // not really an occurrence of an expression.
    let selection_offset = start + leading - line_start;
    if !occurrences.contains(&selection_offset) {
        return Err(format!(
            "`{expression}` is not a standalone expression on this statement"
        ));
    }

    // Every replaced occurrence must resolve in the selection's own scope: a
    // name declared in one branch cannot serve another branch.
    let scope = innermost_block(&chars, start + leading);
    for &offset in &occurrences {
        if innermost_block(&chars, line_start + offset) != scope {
            return Err(format!(
                "`{expression}` occurs in more than one scope; introduce it on one line of one block"
            ));
        }
    }

    // An occurrence that is written or declared, not just read, cannot become
    // the new name: `x = 1`, `x++`, `x ->` and `x: Type` would break or rename.
    for &offset in &occurrences {
        if writes_or_binds(&chars, line_start + offset + needle.len()) {
            return Err(format!(
                "`{expression}` is written or declared here, not only read; introducing a variable would retarget it"
            ));
        }
    }

    // Insert before the first use, but never above a guard that would make the
    // expression run earlier or when it used to be skipped (short circuit,
    // condition, branch arrow, loop header, earlier call).
    let first_use = line_start + occurrences[0];
    let insert_at = statement_start(&chars, line_start, first_use);
    if let Some(guard) = hoist_guard(&chars, insert_at, first_use) {
        return Err(format!(
            "`{expression}` is used after {guard}; hoisting it there would change evaluation order"
        ));
    }

    // Every later occurrence gets the same checks: no guard between it and the
    // previous use (a branch, short circuit or elvis would now run earlier),
    // and no mutation in between (one value would be reused).
    let mut previous_end = first_use + needle.len();
    for &offset in &occurrences[1..] {
        let occurrence = line_start + offset;
        if let Some(guard) = hoist_guard(&chars, previous_end, occurrence) {
            return Err(format!(
                "`{expression}` is used after {guard}; introducing it earlier would change evaluation order"
            ));
        }
        if mutates_between(&chars, previous_end, occurrence) {
            return Err(format!(
                "`{expression}` is separated by an assignment or call; one value would be reused"
            ));
        }
        previous_end = occurrence + needle.len();
    }

    let rewritten = replace_occurrences(&line, &occurrences, needle.len(), name);
    let indent: String = chars[line_start..]
        .iter()
        .take_while(|ch| **ch == ' ' || **ch == '\t')
        .collect();

    let mut out: Vec<char> = chars[..insert_at].to_vec();
    if insert_at == line_start {
        out.extend(indent.chars());
        out.extend(format!("val {name} = {expression}\n").chars());
        out.extend(rewritten.iter().copied());
    } else {
        out.extend(format!("val {name} = {expression}\n").chars());
        out.extend(indent.chars());
        out.extend(rewritten[insert_at - line_start..].iter().copied());
    }
    out.extend(chars[line_end..].iter());

    Ok(Introduction {
        text: out.into_iter().collect(),
        name: name.to_string(),
        expression: expression.to_string(),
        replaced: occurrences.len(),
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
    occurrences(&chars, &needle, &protected_ranges(&chars)).len()
}

/// Whether character offset `offset` sits inside a braced `if`, `else` or
/// `when` body. The region starts after the opening brace and ends with its
/// matching close; a nested block inside it still counts as the branch.
pub fn inside_branch(text: &str, offset: usize) -> bool {
    let chars: Vec<char> = text.chars().collect();
    open_blocks(&chars, offset).iter().any(|block| block.branch)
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

    // Every occurrence on the selection's line must resolve in that same
    // block, otherwise one declaration cannot serve them all.
    let selection: String = chars[start..end].iter().collect();
    let expression = selection.trim();
    if expression.is_empty() {
        return Ok(());
    }
    let leading = selection
        .chars()
        .take_while(|ch| ch.is_whitespace())
        .count();
    let line_start = chars[..start]
        .iter()
        .rposition(|ch| *ch == '\n')
        .map_or(0, |newline| newline + 1);
    let line_end = chars[start..]
        .iter()
        .position(|ch| *ch == '\n')
        .map_or(chars.len(), |offset| start + offset);
    let line: Vec<char> = chars[line_start..line_end].to_vec();
    let needle: Vec<char> = expression.chars().collect();
    let scope = innermost_block(&chars, start + leading);
    for offset in occurrences(&line, &needle, &protected_ranges(&line)) {
        if innermost_block(&chars, line_start + offset) != scope {
            return Err("expression occurs in more than one scope".to_string());
        }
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
    introduce_checked(text, start, end, name).map(|introduction| introduction.text)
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

/// Innermost open brace block at `offset`, if any.
fn innermost_block(chars: &[char], offset: usize) -> Option<usize> {
    open_blocks(chars, offset).last().map(|block| block.at)
}

/// Ranges of string/character literals and comments in `chars`.
fn protected_ranges(chars: &[char]) -> Vec<(usize, usize)> {
    let mut ranges = Vec::new();
    let mut index = 0;
    while index < chars.len() {
        if chars[index] == '/' && index + 1 < chars.len() && chars[index + 1] == '/' {
            let start = index;
            index += 2;
            while index < chars.len() && chars[index] != '\n' {
                index += 1;
            }
            ranges.push((start, index));
            continue;
        }
        if chars[index] == '/' && index + 1 < chars.len() && chars[index + 1] == '*' {
            let start = index;
            index += 2;
            let mut depth = 1;
            while index < chars.len() && depth > 0 {
                if chars[index] == '/' && index + 1 < chars.len() && chars[index + 1] == '*' {
                    depth += 1;
                    index += 2;
                } else if chars[index] == '*' && index + 1 < chars.len() && chars[index + 1] == '/'
                {
                    depth -= 1;
                    index += 2;
                } else {
                    index += 1;
                }
            }
            ranges.push((start, index));
            continue;
        }
        if let Some(next) = skip_literal(chars, index) {
            ranges.push((index, next));
            index = next;
            continue;
        }
        index += 1;
    }
    ranges
}

/// Whether `index` starts strictly inside a literal or comment. A match that
/// starts at the literal itself (extracting `"hello"`) is still allowed.
fn starts_inside_protected(index: usize, ranges: &[(usize, usize)]) -> bool {
    ranges
        .iter()
        .any(|&(start, end)| index > start && index < end)
}

/// All standalone occurrences of `needle`, skipping literal and comment text.
fn occurrences(line: &[char], needle: &[char], protected: &[(usize, usize)]) -> Vec<usize> {
    let mut found = Vec::new();
    let mut cursor = 0;
    while let Some(index) = find_occurrence(line, needle, cursor) {
        if !starts_inside_protected(index, protected) {
            found.push(index);
        }
        cursor = index + needle.len();
    }
    found
}

/// Start of the statement containing the first use: just after the last `;`
/// at that statement's own brace depth or the innermost `{` still open there,
/// so the declaration is not hoisted above an earlier statement on the same
/// line and not pushed into a lambda that already closed before the use.
fn statement_start(chars: &[char], line_start: usize, first_use: usize) -> usize {
    let prefix: Vec<char> = chars[line_start..first_use].to_vec();
    let protected = protected_ranges(&prefix);
    let mut open: Vec<usize> = Vec::new();
    let mut semicolons: Vec<(usize, usize)> = Vec::new();
    let mut depth = 0usize;
    for (index, ch) in prefix.iter().enumerate() {
        if starts_inside_protected(index, &protected) {
            continue;
        }
        match ch {
            '{' => {
                open.push(index);
                depth += 1;
            }
            '}' => {
                open.pop();
                depth = depth.saturating_sub(1);
            }
            ';' => semicolons.push((index, depth)),
            _ => {}
        }
    }
    let brace = open.last().copied();
    let semicolon = semicolons
        .iter()
        .rev()
        .find(|&&(_, at_depth)| at_depth == depth)
        .map(|&(index, _)| index);
    let boundary = match (brace, semicolon) {
        (Some(brace), Some(semicolon)) => Some(brace.max(semicolon)),
        (brace, semicolon) => brace.or(semicolon),
    };
    match boundary {
        Some(index) => {
            let mut at = line_start + index + 1;
            while at < first_use && (chars[at] == ' ' || chars[at] == '\t') {
                at += 1;
            }
            at
        }
        None => line_start,
    }
}

/// Guard between `insert` and the first use that the declaration would skip:
/// a short-circuit operator, condition, branch arrow or earlier call.
fn hoist_guard(chars: &[char], insert: usize, use_at: usize) -> Option<&'static str> {
    let mut index = insert;
    while index < use_at {
        if chars[index] == '/' && index + 1 < use_at && chars[index + 1] == '/' {
            index += 2;
            while index < use_at && chars[index] != '\n' {
                index += 1;
            }
            continue;
        }
        if chars[index] == '/' && index + 1 < use_at && chars[index + 1] == '*' {
            index += 2;
            let mut depth = 1;
            while index < use_at && depth > 0 {
                if chars[index] == '/' && index + 1 < use_at && chars[index + 1] == '*' {
                    depth += 1;
                    index += 2;
                } else if chars[index] == '*' && index + 1 < use_at && chars[index + 1] == '/' {
                    depth -= 1;
                    index += 2;
                } else {
                    index += 1;
                }
            }
            continue;
        }
        if let Some(next) = skip_literal(chars, index) {
            index = next.min(use_at);
            continue;
        }
        let ch = chars[index];
        let next = chars.get(index + 1).copied();
        if (ch == '&' && next == Some('&')) || (ch == '|' && next == Some('|')) {
            return Some("a short-circuit operator");
        }
        if ch == '?' && next == Some(':') {
            return Some("an elvis fallback");
        }
        if ch == '-' && next == Some('>') {
            return Some("a branch arrow");
        }
        if (ch == '+' || ch == '-') && next == Some(ch) {
            return Some("an increment or decrement");
        }
        if (ch == '(' || ch == '{') && call_at(chars, index, insert) {
            return Some("a call");
        }
        if ch.is_alphabetic() || ch == '_' {
            let start = index;
            while index < use_at && is_ident_char(chars[index]) {
                index += 1;
            }
            let word: String = chars[start..index].iter().collect();
            match word.as_str() {
                "if" | "while" | "when" => return Some("a condition"),
                "for" => return Some("a loop header"),
                _ => {}
            }
            continue;
        }
        index += 1;
    }
    None
}

/// Whether the `(`/`{` at `index` opens a call rather than grouping or a
/// control-flow body.
fn call_at(chars: &[char], index: usize, floor: usize) -> bool {
    let mut back = index;
    while back > floor && chars[back - 1].is_whitespace() {
        back -= 1;
    }
    if back == floor {
        return false;
    }
    let previous = chars[back - 1];
    if chars[index] == '(' && (previous == ')' || previous == ']') {
        return true;
    }
    if is_ident_char(previous) {
        let mut word_start = back - 1;
        while word_start > floor && is_ident_char(chars[word_start - 1]) {
            word_start -= 1;
        }
        let word: String = chars[word_start..back].iter().collect();
        return !is_control_keyword(&word);
    }
    false
}

/// Whether anything between `from` and `to` could change what the expression
/// evaluates to: an assignment, increment/decrement or a call.
fn mutates_between(chars: &[char], from: usize, to: usize) -> bool {
    let mut index = from;
    while index < to {
        if chars[index] == '/' && index + 1 < to && chars[index + 1] == '/' {
            index += 2;
            while index < to && chars[index] != '\n' {
                index += 1;
            }
            continue;
        }
        if chars[index] == '/' && index + 1 < to && chars[index + 1] == '*' {
            index += 2;
            let mut depth = 1;
            while index < to && depth > 0 {
                if chars[index] == '/' && index + 1 < to && chars[index + 1] == '*' {
                    depth += 1;
                    index += 2;
                } else if chars[index] == '*' && index + 1 < to && chars[index + 1] == '/' {
                    depth -= 1;
                    index += 2;
                } else {
                    index += 1;
                }
            }
            continue;
        }
        if let Some(next) = skip_literal(chars, index) {
            index = next.min(to);
            continue;
        }
        let ch = chars[index];
        let next = chars.get(index + 1).copied();
        if (ch == '+' || ch == '-') && next == Some(ch) {
            return true;
        }
        if ch == '=' {
            let previous = if index > from { chars[index - 1] } else { ' ' };
            let following = next.unwrap_or(' ');
            if previous != '='
                && previous != '!'
                && previous != '<'
                && previous != '>'
                && following != '='
                && !is_declaration_equals(chars, index, from)
            {
                return true;
            }
        }
        if (ch == '(' || ch == '{') && call_at(chars, index, from) {
            return true;
        }
        index += 1;
    }
    false
}

/// Whether the text right after an occurrence turns it into a target rather
/// than a read: `x =`, `x +=`, `x++`, `x--`, a lambda parameter `x ->` or a
/// typed declaration `x: Type`. `x == y`, `x != y` and `x::ref` stay reads.
fn writes_or_binds(chars: &[char], after: usize) -> bool {
    let mut index = after;
    while index < chars.len() && (chars[index] == ' ' || chars[index] == '\t') {
        index += 1;
    }
    let next = chars.get(index).copied();
    let following = chars.get(index + 1).copied();
    match next {
        Some('+') => following == Some('+') || following == Some('='),
        Some('-') => following == Some('-') || following == Some('=') || following == Some('>'),
        Some('*') | Some('/') | Some('%') => following == Some('='),
        Some('=') => {
            let previous = if index > 0 { chars[index - 1] } else { ' ' };
            following != Some('=')
                && previous != '='
                && previous != '!'
                && previous != '<'
                && previous != '>'
        }
        Some(':') => following != Some(':'),
        _ => false,
    }
}

/// Whether the `=` at `equals` belongs to a `val`/`var` declaration rather
/// than to an assignment.
fn is_declaration_equals(chars: &[char], equals: usize, floor: usize) -> bool {
    let mut index = equals;
    while index > floor && chars[index - 1].is_whitespace() {
        index -= 1;
    }
    while index > floor && is_ident_char(chars[index - 1]) {
        index -= 1;
    }
    while index > floor && chars[index - 1].is_whitespace() {
        index -= 1;
    }
    let end = index;
    while index > floor && is_ident_char(chars[index - 1]) {
        index -= 1;
    }
    let word: String = chars[index..end].iter().collect();
    word == "val" || word == "var"
}

/// Replace the given occurrences of a needle with `replacement`.
fn replace_occurrences(
    line: &[char],
    occurrences: &[usize],
    needle_len: usize,
    replacement: &str,
) -> Vec<char> {
    let mut out = Vec::with_capacity(line.len());
    let mut cursor = 0;
    for &index in occurrences {
        if index < cursor {
            continue;
        }
        out.extend_from_slice(&line[cursor..index]);
        out.extend(replacement.chars());
        cursor = index + needle_len;
    }
    out.extend_from_slice(&line[cursor..]);
    out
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
        assert_eq!(
            intro.text,
            "val word = \"hello\"\nval greeting = word + word"
        );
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
        assert_eq!(
            intro.text,
            "        val bar = foo\n        val x = bar + bar;"
        );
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

    #[test]
    fn repeated_pure_expression_is_extracted_before_first_use() {
        let text = "log(); val total = price * count + price * count";
        let (start, end) = span(text, "price * count");
        let intro = introduce(text, start, end, "unit").expect("introduction should succeed");
        assert_eq!(intro.replaced, 2);
        assert_eq!(
            intro.text,
            "log(); val unit = price * count\nval total = unit + unit"
        );
    }

    #[test]
    fn hoisting_above_a_short_circuit_is_refused() {
        let text = "val ok = list != null && list.size > 0";
        let (start, end) = span(text, "list.size");
        assert_eq!(introduce(text, start, end, "size"), None);
        assert!(plan(text, start, end, "size").is_err());

        let elvis = "val name = user ?: fallback.name";
        let (start, end) = span(elvis, "fallback.name");
        assert_eq!(introduce(elvis, start, end, "who"), None);
    }

    #[test]
    fn hoisting_out_of_an_unbraced_branch_is_refused() {
        let text = "val x = if (ready) value else value";
        let (start, end) = span(text, "value");
        assert_eq!(introduce(text, start, end, "v"), None);
        assert!(plan(text, start, end, "v").is_err());
    }

    #[test]
    fn side_effecting_call_is_refused_even_when_spaced() {
        let text = "val x = next() + next()";
        let (start, end) = span(text, "next()");
        assert_eq!(introduce(text, start, end, "n"), None);
        assert!(plan(text, start, end, "n").is_err());

        let spaced = "val x = next () + next ()";
        let (start, end) = span(spaced, "next ()");
        assert_eq!(introduce(spaced, start, end, "n"), None);
    }

    #[test]
    fn occurrences_in_two_branches_are_refused() {
        let text = "if (c) { a } else { a }";
        let (start, _) = span(text, "a }");
        let end = start + 1;
        assert_eq!(introduce(text, start, end, "x"), None);
        assert!(scope_ok(text, start, end).is_err());
    }

    #[test]
    fn string_contents_are_not_occurrences() {
        let text = "val s = \"a\" + a + a";
        let (start, end) = span(text, "a + a");
        let intro = introduce(text, start, end, "sum").expect("introduction should succeed");
        assert_eq!(intro.text, "val sum = a + a\nval s = \"a\" + sum");

        assert_eq!(repeated_calls("val s = \"price\" + price", "price"), 1);
    }

    #[test]
    fn mutation_between_occurrences_is_refused() {
        let text = "val a = x + x; x = 1; val b = x + x";
        let (start, end) = span(text, "x + x");
        assert_eq!(introduce(text, start, end, "sum"), None);
    }

    #[test]
    fn cross_statement_occurrences_without_mutation_are_extracted() {
        let text = "val a = x + x; val b = x + x";
        let (start, end) = span(text, "x + x");
        let intro = introduce(text, start, end, "sum").expect("introduction should succeed");
        assert_eq!(intro.text, "val sum = x + x\nval a = sum; val b = sum");
    }

    #[test]
    fn declaration_lands_in_the_block_that_contains_the_use() {
        // The brace and its semicolon close before the use, so neither is a
        // statement boundary: the declaration must stay at the outer level.
        let text = "val a = { it } + x + x";
        let (start, end) = span(text, "x + x");
        let intro = introduce(text, start, end, "v").expect("introduction should succeed");
        assert_eq!(intro.text, "val v = x + x\nval a = { it } + v");

        let text = "val a = { val y = 1; 1 } + x + x";
        let (start, end) = span(text, "x + x");
        let intro = introduce(text, start, end, "v").expect("introduction should succeed");
        assert_eq!(intro.text, "val v = x + x\nval a = { val y = 1; 1 } + v");
    }

    #[test]
    fn written_or_declared_occurrences_are_refused() {
        // A postfix increment on the last occurrence would become `v++`.
        let text = "val a = x + x++";
        let (start, end) = span(text, "x");
        assert_eq!(introduce(text, start, end, "v"), None);
        assert_eq!(introduce("val a = x++", 8, 9, "v"), None);
        // Assignment and compound assignment targets.
        let text = "val a = x; x = 1";
        let (start, end) = span(text, "x");
        assert_eq!(introduce(text, start, end, "v"), None);
        let text = "val a = x; x += 1";
        let (start, end) = span(text, "x");
        assert_eq!(introduce(text, start, end, "v"), None);
        // A lambda parameter and a typed declaration name.
        let lambda = "val a = list.map { x -> 1 }";
        let (start, end) = span(lambda, "x");
        assert_eq!(introduce(lambda, start, end, "v"), None);
        let caught = "try { 1 } catch (e: Exception) { }";
        let (start, _) = span(caught, "e:");
        assert_eq!(introduce(caught, start, start + 1, "v"), None);
        // Equality and method references stay reads.
        let text = "val a = x == 1";
        let (start, end) = span(text, "x");
        assert!(introduce(text, start, end, "v").is_some());
    }

    #[test]
    fn guard_between_occurrences_is_refused() {
        // The second `x.length` only ran when the first comparison failed.
        let text = "val ok = x.length > 0 || x.length > 5";
        let (start, end) = span(text, "x.length");
        assert_eq!(introduce(text, start, end, "len"), None);
        // The second `x` only ran inside the branch.
        let text = "val a = x + if (c) x else 0";
        let (start, end) = span(text, "x");
        assert_eq!(introduce(text, start, end, "v"), None);
        // Both uses inside one braced branch stay extractable.
        let text = "if (c) {\n    x + x\n}";
        let (start, end) = span(text, "x + x");
        assert!(introduce(text, start, end, "v").is_some());
    }

    #[test]
    fn loop_header_variable_is_refused_but_loop_body_is_not() {
        assert_eq!(introduce("for (x in list) { }", 5, 6, "v"), None);
        let text = "for (i in 0..n) { x + x }";
        let (start, end) = span(text, "x + x");
        let intro = introduce(text, start, end, "v").expect("introduction should succeed");
        assert_eq!(intro.text, "for (i in 0..n) { val v = x + x\nv }");
    }
}
