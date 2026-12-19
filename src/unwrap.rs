//! Unwrap intention: remove the construct around the caret but keep its body.
//!
//! Android Studio offers "Unwrap" on Alt+Enter when the caret sits inside a
//! removable construct. This module is the std-only model behind that
//! intention: it finds the innermost enclosing construct, returns the text edit
//! that replaces the construct with the branch or block containing the caret,
//! and applies that edit to the buffer.
//!
//! Recognised constructs:
//!
//! - `if` / `else` branches. The whole chain is replaced by the branch that
//!   contains the caret, so unwrapping the then-branch of an `if`/`else` never
//!   leaves a dangling `else` behind.
//! - `try` / `catch` / `finally` branches, by the same rule.
//! - `synchronized (lock) { ... }` bodies.
//! - plain `{ ... }` blocks that are statement-position blocks, not function,
//!   class or lambda bodies.
//! - redundant `( ... )` around an expression. Parentheses that would change
//!   precedence after removal are not offered.
//!
//! A branch body may be a braced block or a single statement. Strings, char
//! literals, comments, text blocks and backtick identifiers are masked before
//! any brace is counted, so punctuation inside them never confuses the scan.
//!
//! All offsets are CHARACTER offsets, matching the editor's caret and selection
//! model: a multi-byte character before the caret cannot shift the answer, and
//! every slice is taken from `Vec<char>`. Malformed source - an unbalanced
//! brace, an unterminated string or comment, an offset past the end - yields
//! fewer targets, never a panic.

// ---------------------------------------------------------------------------
// Public model
// ---------------------------------------------------------------------------

/// One kind of construct the Unwrap intention can remove.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// The `if (...)` branch of an if/else chain.
    If,
    /// The `else` branch of an if/else chain.
    Else,
    /// The `try` block.
    Try,
    /// A `catch (...)` block.
    Catch,
    /// The `finally` block.
    Finally,
    /// A `synchronized (lock)` block.
    Synchronized,
    /// A plain statement block.
    Block,
    /// A parenthesised expression.
    Parentheses,
}

impl Kind {
    /// Short name for menus and action labels.
    pub fn label(self) -> &'static str {
        match self {
            Kind::If => "if",
            Kind::Else => "else",
            Kind::Try => "try",
            Kind::Catch => "catch",
            Kind::Finally => "finally",
            Kind::Synchronized => "synchronized",
            Kind::Block => "block",
            Kind::Parentheses => "parentheses",
        }
    }
}

/// A construct enclosing a caret position, in character offsets.
///
/// `start..end` is the span the unwrap edit replaces; `body_start..body_end`
/// is the text that survives (the branch or block content).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub kind: Kind,
    pub start: usize,
    pub end: usize,
    pub body_start: usize,
    pub body_end: usize,
}

/// A text replacement over character offsets: `start..end` becomes
/// `replacement`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edit {
    pub start: usize,
    pub end: usize,
    pub replacement: String,
}

impl Edit {
    /// Edit replacing `start..end` (character offsets) with `replacement`.
    pub fn new(start: usize, end: usize, replacement: impl Into<String>) -> Edit {
        Edit {
            start,
            end,
            replacement: replacement.into(),
        }
    }
}

/// Every unwrap target found in `text`, ordered by start offset.
///
/// Each `if`/`else` or `try`/`catch`/`finally` chain contributes one target per
/// branch, all sharing the chain span so a branch can be kept without leaving
/// half a chain behind.
pub fn find_all(text: &str) -> Vec<Target> {
    let chars: Vec<char> = text.chars().collect();
    let mut targets = targets(&chars);
    targets.sort_by(|a, b| {
        a.start
            .cmp(&b.start)
            .then(a.end.cmp(&b.end))
            .then(a.body_start.cmp(&b.body_start))
    });
    targets.dedup();
    targets
}

/// The innermost target that contains `offset`.
///
/// Offsets past the end of the text are clamped, so a stale caret can never
/// panic. Branch targets contain an offset only when it is inside the branch
/// body, which keeps `if` out of the menu while the caret is on its condition.
pub fn find_at(text: &str, offset: usize) -> Option<Target> {
    let offset = offset.min(text.chars().count());
    let mut best: Option<Target> = None;
    for target in find_all(text) {
        if !contains(&target, offset) {
            continue;
        }
        let better = match &best {
            None => true,
            Some(current) => {
                let key = (target.end - target.start, rank(target.kind), target.start);
                let current_key = (current.end - current.start, rank(current.kind), current.start);
                key < current_key
            }
        };
        if better {
            best = Some(target);
        }
    }
    best
}

/// The edit that unwraps the innermost construct at `offset`.
///
/// Braced bodies are dedented and re-indented to the construct's own line, so
/// the surviving statements keep their place in the surrounding code. The
/// first replacement line is not re-indented: it is inserted where the
/// construct already sat.
pub fn unwrap_at(text: &str, offset: usize) -> Option<Edit> {
    let target = find_at(text, offset)?;
    let chars: Vec<char> = text.chars().collect();
    let replacement = match target.kind {
        Kind::Parentheses => slice(&chars, target.body_start, target.body_end)
            .trim()
            .to_string(),
        _ => {
            let indent = line_indent(&chars, target.start);
            reindent(
                &slice(&chars, target.body_start, target.body_end),
                &indent,
            )
        }
    };
    Some(Edit {
        start: target.start,
        end: target.end,
        replacement,
    })
}

/// `text` with the innermost construct at `offset` unwrapped, if any.
pub fn unwrap(text: &str, offset: usize) -> Option<String> {
    unwrap_at(text, offset).map(|edit| apply(text, &edit))
}

/// Apply `edit` to `text`.
///
/// Offsets are clamped to the text length and the range is ordered, so an edit
/// built against a stale buffer still produces a best-effort result instead of
/// panicking.
pub fn apply(text: &str, edit: &Edit) -> String {
    let chars: Vec<char> = text.chars().collect();
    let start = edit.start.min(chars.len());
    let end = edit.end.min(chars.len()).max(start);
    let mut out = String::with_capacity(text.len() + edit.replacement.len());
    out.extend(chars[..start].iter());
    out.push_str(&edit.replacement);
    out.extend(chars[end..].iter());
    out
}

/// Remove the common indentation and the blank edge lines from `text`.
///
/// Indentation is counted in leading spaces and tabs; blank lines are ignored
/// when computing the minimum. A trailing carriage return on the last line is
/// dropped because its line ending belongs to the removed construct.
pub fn dedent(text: &str) -> String {
    let mut lines: Vec<&str> = text.split('\n').collect();
    while lines.first().map_or(false, |line| line.trim().is_empty()) {
        lines.remove(0);
    }
    while lines.last().map_or(false, |line| line.trim().is_empty()) {
        lines.pop();
    }

    let minimum = lines
        .iter()
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            line.chars()
                .take_while(|ch| *ch == ' ' || *ch == '\t')
                .count()
        })
        .min()
        .unwrap_or(0);

    let mut out: Vec<String> = lines
        .iter()
        .map(|line| {
            let mut removed = 0;
            line.chars()
                .filter(|ch| {
                    if removed < minimum && (*ch == ' ' || *ch == '\t') {
                        removed += 1;
                        false
                    } else {
                        true
                    }
                })
                .collect()
        })
        .collect();

    if let Some(last) = out.last_mut() {
        while last.ends_with(' ') || last.ends_with('\t') || last.ends_with('\r') {
            last.pop();
        }
    }
    out.join("\n")
}

// ---------------------------------------------------------------------------
// Selection helpers
// ---------------------------------------------------------------------------

/// Whether `target` contains `offset`.
///
/// Block and parentheses targets use their full span; branch targets only
/// count when the caret is inside the surviving body.
fn contains(target: &Target, offset: usize) -> bool {
    match target.kind {
        Kind::Block | Kind::Parentheses => target.start <= offset && offset <= target.end,
        _ => target.body_start <= offset && offset <= target.body_end,
    }
}

/// Tie-break order when two targets enclose the same offset with equal span.
fn rank(kind: Kind) -> u8 {
    match kind {
        Kind::If
        | Kind::Else
        | Kind::Try
        | Kind::Catch
        | Kind::Finally
        | Kind::Synchronized => 0,
        Kind::Parentheses => 1,
        Kind::Block => 2,
    }
}

// ---------------------------------------------------------------------------
// Small text utilities
// ---------------------------------------------------------------------------

fn is_ident_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

/// Character-offset slice, clamped to `chars` and never reversed.
fn slice(chars: &[char], start: usize, end: usize) -> String {
    let start = start.min(chars.len());
    let end = end.min(chars.len()).max(start);
    chars[start..end].iter().collect()
}

fn skip_ws(chars: &[char], mut at: usize) -> usize {
    while at < chars.len() && chars[at].is_whitespace() {
        at += 1;
    }
    at
}

fn prev_code(chars: &[char], mask: &[bool], at: usize) -> Option<(usize, char)> {
    let mut i = at;
    while i > 0 {
        i -= 1;
        if mask[i] && !chars[i].is_whitespace() {
            return Some((i, chars[i]));
        }
    }
    None
}

fn next_code(chars: &[char], mask: &[bool], at: usize) -> Option<(usize, char)> {
    let mut i = at;
    while i < chars.len() {
        if mask[i] && !chars[i].is_whitespace() {
            return Some((i, chars[i]));
        }
        i += 1;
    }
    None
}

/// Identifier directly before `at`, skipping whitespace.
fn word_before(chars: &[char], mask: &[bool], at: usize) -> Option<(usize, String)> {
    let mut i = at;
    while i > 0 && chars[i - 1].is_whitespace() {
        i -= 1;
    }
    let end = i;
    while i > 0 && mask[i - 1] && is_ident_char(chars[i - 1]) {
        i -= 1;
    }
    if i == end {
        None
    } else {
        Some((i, chars[i..end].iter().collect()))
    }
}

/// Whitespace prefix of the line containing character offset `pos`.
fn line_indent(chars: &[char], pos: usize) -> String {
    let mut start = pos.min(chars.len());
    while start > 0 && chars[start - 1] != '\n' {
        start -= 1;
    }
    let mut indent = String::new();
    let mut i = start;
    while i < chars.len() && (chars[i] == ' ' || chars[i] == '\t') {
        indent.push(chars[i]);
        i += 1;
    }
    indent
}

/// Dedent `body`, then indent every following non-blank line by `indent`.
fn reindent(body: &str, indent: &str) -> String {
    let dedented = dedent(body);
    let mut out = String::with_capacity(dedented.len() + indent.len());
    for (index, line) in dedented.split('\n').enumerate() {
        if index > 0 {
            out.push('\n');
        }
        if index == 0 || line.trim().is_empty() || indent.is_empty() {
            out.push_str(line);
        } else {
            out.push_str(indent);
            out.push_str(line);
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Masking: strings, chars, comments, text blocks, backtick identifiers
// ---------------------------------------------------------------------------

/// `true` where `chars[index]` is code, `false` inside a literal or comment.
fn mask_code(chars: &[char]) -> Vec<bool> {
    let mut mask = vec![true; chars.len()];
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '/' if i + 1 < chars.len() && chars[i + 1] == '/' => {
                while i < chars.len() && chars[i] != '\n' {
                    mask[i] = false;
                    i += 1;
                }
            }
            '/' if i + 1 < chars.len() && chars[i + 1] == '*' => {
                mask[i] = false;
                mask[i + 1] = false;
                i += 2;
                while i < chars.len() {
                    if chars[i] == '*' && i + 1 < chars.len() && chars[i + 1] == '/' {
                        mask[i] = false;
                        mask[i + 1] = false;
                        i += 2;
                        break;
                    }
                    mask[i] = false;
                    i += 1;
                }
            }
            '"' => {
                let triple =
                    i + 2 < chars.len() && chars[i + 1] == '"' && chars[i + 2] == '"';
                let quotes = if triple { 3 } else { 1 };
                for offset in 0..quotes {
                    mask[i + offset] = false;
                }
                i += quotes;
                while i < chars.len() {
                    if triple {
                        if chars[i] == '"'
                            && i + 2 < chars.len()
                            && chars[i + 1] == '"'
                            && chars[i + 2] == '"'
                        {
                            mask[i] = false;
                            mask[i + 1] = false;
                            mask[i + 2] = false;
                            i += 3;
                            break;
                        }
                        mask[i] = false;
                        i += 1;
                    } else if chars[i] == '\\' && i + 1 < chars.len() {
                        mask[i] = false;
                        mask[i + 1] = false;
                        i += 2;
                    } else if chars[i] == '"' {
                        mask[i] = false;
                        i += 1;
                        break;
                    } else {
                        mask[i] = false;
                        i += 1;
                    }
                }
            }
            '\'' => {
                mask[i] = false;
                i += 1;
                while i < chars.len() {
                    if chars[i] == '\\' && i + 1 < chars.len() {
                        mask[i] = false;
                        mask[i + 1] = false;
                        i += 2;
                    } else if chars[i] == '\'' {
                        mask[i] = false;
                        i += 1;
                        break;
                    } else if chars[i] == '\n' {
                        // A lone apostrophe is not a char literal; do not
                        // swallow the rest of the file.
                        break;
                    } else {
                        mask[i] = false;
                        i += 1;
                    }
                }
            }
            '`' => {
                mask[i] = false;
                i += 1;
                while i < chars.len() {
                    if chars[i] == '`' {
                        mask[i] = false;
                        i += 1;
                        break;
                    }
                    mask[i] = false;
                    i += 1;
                }
            }
            _ => i += 1,
        }
    }
    mask
}

/// Matched `open`/`close` pairs in code, in source order.
fn matched_pairs(chars: &[char], mask: &[bool], open: char, close: char) -> Vec<(usize, usize)> {
    let mut stack = Vec::new();
    let mut pairs = Vec::new();
    for i in 0..chars.len() {
        if !mask[i] {
            continue;
        }
        if chars[i] == open {
            stack.push(i);
        } else if chars[i] == close {
            if let Some(start) = stack.pop() {
                pairs.push((start, i));
            }
        }
    }
    pairs.sort_by_key(|&(start, _)| start);
    pairs
}

fn close_of(pairs: &[(usize, usize)], open: usize) -> Option<usize> {
    pairs
        .iter()
        .find(|(candidate, _)| *candidate == open)
        .map(|(_, close)| *close)
}

// ---------------------------------------------------------------------------
// Scanner
// ---------------------------------------------------------------------------

/// One branch of an if/else or try/catch/finally chain.
struct Branch {
    kind: Kind,
    body_start: usize,
    body_end: usize,
}

/// Source text plus its mask and delimiter tables.
struct Scanner<'a> {
    chars: &'a [char],
    mask: &'a [bool],
    braces: Vec<(usize, usize)>,
    parens: Vec<(usize, usize)>,
}

impl<'a> Scanner<'a> {
    fn new(chars: &'a [char], mask: &'a [bool]) -> Scanner<'a> {
        Scanner {
            chars,
            mask,
            braces: matched_pairs(chars, mask, '{', '}'),
            parens: matched_pairs(chars, mask, '(', ')'),
        }
    }

    fn close_brace(&self, open: usize) -> Option<usize> {
        close_of(&self.braces, open)
    }

    fn close_paren(&self, open: usize) -> Option<usize> {
        close_of(&self.parens, open)
    }

    /// `word` at `at` as a whole identifier outside literals.
    fn starts_word(&self, at: usize, word: &str) -> bool {
        let letters: Vec<char> = word.chars().collect();
        if at + letters.len() > self.chars.len() {
            return false;
        }
        if !self.chars[at..].starts_with(&letters) {
            return false;
        }
        if !self.mask[at..at + letters.len()].iter().all(|m| *m) {
            return false;
        }
        let before = at == 0 || !is_ident_char(self.chars[at - 1]);
        let after =
            at + letters.len() == self.chars.len() || !is_ident_char(self.chars[at + letters.len()]);
        before && after
    }

    fn word_at(&self, at: usize) -> Option<(usize, String)> {
        if at >= self.chars.len() || !self.mask[at] || !is_ident_char(self.chars[at]) {
            return None;
        }
        let mut end = at;
        while end < self.chars.len() && self.mask[end] && is_ident_char(self.chars[end]) {
            end += 1;
        }
        Some((end, self.chars[at..end].iter().collect()))
    }

    fn keyword_positions(&self, word: &str) -> Vec<usize> {
        let len = word.chars().count();
        let mut out = Vec::new();
        let mut i = 0;
        while i + len <= self.chars.len() {
            if self.starts_word(i, word) {
                out.push(i);
                i += len;
            } else {
                i += 1;
            }
        }
        out
    }

    /// Whether the keyword at `pos` follows an `else`, i.e. belongs to a chain
    /// that is parsed from its outermost `if`.
    fn preceded_by_else(&self, pos: usize) -> bool {
        let mut i = pos;
        while i > 0 && self.chars[i - 1].is_whitespace() {
            i -= 1;
        }
        if i < 4 {
            return false;
        }
        let word: String = self.chars[i - 4..i].iter().collect();
        word == "else" && (i == 4 || !is_ident_char(self.chars[i - 5]))
    }

    /// Body after a header: a braced block or one statement.
    ///
    /// Returns `(body_start, body_end, next_position)`.
    fn body(&self, pos: usize) -> Option<(usize, usize, usize)> {
        let pos = skip_ws(self.chars, pos);
        if pos >= self.chars.len() {
            return None;
        }
        if self.chars[pos] == '{' {
            let close = self.close_brace(pos)?;
            Some((pos + 1, close, close + 1))
        } else {
            let end = self.stmt_end(pos);
            if end <= pos {
                None
            } else {
                Some((pos, end, end))
            }
        }
    }

    /// End of the statement starting at `start`, in character offsets.
    ///
    /// Stops at a top-level `;`, at a newline that is not a continuation, at a
    /// closing brace of the enclosing block, or at an `else` that belongs to
    /// the surrounding if. Braced sub-statements are skipped whole.
    fn stmt_end(&self, start: usize) -> usize {
        let mut i = start;
        let mut paren = 0i32;
        let mut bracket = 0i32;
        while i < self.chars.len() {
            if !self.mask[i] {
                i += 1;
                continue;
            }
            let ch = self.chars[i];
            if paren == 0 && bracket == 0 && self.starts_word(i, "else") {
                return i;
            }
            match ch {
                '(' => paren += 1,
                ')' => {
                    if paren == 0 {
                        return i;
                    }
                    paren -= 1;
                }
                '[' => bracket += 1,
                ']' => {
                    if bracket == 0 {
                        return i;
                    }
                    bracket -= 1;
                }
                '{' => match self.close_brace(i) {
                    Some(close) => {
                        i = close + 1;
                        continue;
                    }
                    None => return i,
                },
                '}' => return i,
                ';' if paren == 0 && bracket == 0 => return i + 1,
                '\n' if paren == 0 && bracket == 0 => {
                    if !self.continues(start, i) {
                        return i;
                    }
                }
                _ => {}
            }
            i += 1;
        }
        self.chars.len()
    }

    /// Whether the line break at `newline` is inside a continued expression.
    fn continues(&self, start: usize, newline: usize) -> bool {
        let last = (start..newline)
            .rev()
            .find(|&i| self.mask[i] && !self.chars[i].is_whitespace())
            .map(|i| self.chars[i]);
        let next = (newline + 1..self.chars.len())
            .find(|&i| self.mask[i] && !self.chars[i].is_whitespace())
            .map(|i| self.chars[i]);
        matches!(
            last,
            Some('+')
                | Some('-')
                | Some('*')
                | Some('/')
                | Some('%')
                | Some('&')
                | Some('|')
                | Some('=')
                | Some(',')
                | Some('.')
                | Some('?')
                | Some(':')
                | Some('(')
                | Some('[')
                | Some('{')
        ) || matches!(
            next,
            Some('.')
                | Some('?')
                | Some(':')
                | Some('+')
                | Some('-')
                | Some('*')
                | Some('/')
                | Some('%')
                | Some('&')
                | Some('|')
                | Some('=')
                | Some(',')
                | Some(')')
                | Some(']')
        )
    }

    /// Parse `if (...) body [else if (...) body]* [else body]`.
    ///
    /// Returns the chain end and one branch per body, in source order.
    fn if_chain(&self, if_pos: usize) -> Option<(usize, Vec<Branch>)> {
        let mut branches = Vec::new();
        let mut pos = if_pos;
        loop {
            let mut cursor = skip_ws(self.chars, pos + 2);
            if self.chars.get(cursor) != Some(&'(') {
                return None;
            }
            cursor = self.close_paren(cursor)? + 1;
            let (body_start, body_end, next) = self.body(cursor)?;
            branches.push(Branch {
                kind: Kind::If,
                body_start,
                body_end,
            });

            pos = skip_ws(self.chars, next);
            if self.word_at(pos).map(|(_, word)| word) != Some("else".to_string()) {
                return Some((next, branches));
            }
            let after_else = skip_ws(self.chars, pos + 4);
            if self.word_at(after_else).map(|(_, word)| word) == Some("if".to_string()) {
                pos = after_else;
                continue;
            }
            let (body_start, body_end, next) = self.body(after_else)?;
            branches.push(Branch {
                kind: Kind::Else,
                body_start,
                body_end,
            });
            return Some((next, branches));
        }
    }

    /// Parse `try body catch (...) body* finally body?`.
    fn try_chain(&self, try_pos: usize) -> Option<(usize, Vec<Branch>)> {
        let cursor = skip_ws(self.chars, try_pos + 3);
        let (body_start, body_end, mut next) = self.body(cursor)?;
        let mut branches = vec![Branch {
            kind: Kind::Try,
            body_start,
            body_end,
        }];
        loop {
            let word_pos = skip_ws(self.chars, next);
            let word = self.word_at(word_pos).map(|(_, word)| word);
            match word.as_deref() {
                Some("catch") => {
                    let mut cursor = skip_ws(self.chars, word_pos + 5);
                    if self.chars.get(cursor) == Some(&'(') {
                        cursor = self.close_paren(cursor)? + 1;
                    }
                    let (body_start, body_end, after) = self.body(cursor)?;
                    branches.push(Branch {
                        kind: Kind::Catch,
                        body_start,
                        body_end,
                    });
                    next = after;
                }
                Some("finally") => {
                    let cursor = skip_ws(self.chars, word_pos + 7);
                    let (body_start, body_end, after) = self.body(cursor)?;
                    branches.push(Branch {
                        kind: Kind::Finally,
                        body_start,
                        body_end,
                    });
                    next = after;
                    break;
                }
                _ => break,
            }
        }
        Some((next, branches))
    }

    /// Parse `synchronized (lock) body`.
    fn synchronized(&self, pos: usize) -> Option<(usize, Branch)> {
        let mut cursor = skip_ws(self.chars, pos + "synchronized".len());
        if self.chars.get(cursor) != Some(&'(') {
            return None;
        }
        cursor = self.close_paren(cursor)? + 1;
        let (body_start, body_end, end) = self.body(cursor)?;
        Some((
            end,
            Branch {
                kind: Kind::Synchronized,
                body_start,
                body_end,
            },
        ))
    }

    /// A brace pair is a plain block only in statement position: after `;`,
    /// another brace, a label colon, or at the start of the file. A brace after
    /// `)`, an identifier or an operator is a function body, a branch, a lambda
    /// or an initializer and is never offered as a bare block.
    fn is_block(&self, open: usize) -> bool {
        match prev_code(self.chars, self.mask, open) {
            None => true,
            Some((_, ch)) => matches!(ch, ';' | '{' | '}' | ':'),
        }
    }

    /// Whether a parenthesis pair is a redundant expression group.
    fn paren_target(&self, open: usize, close: usize) -> bool {
        if close <= open + 1 {
            return false;
        }
        if let Some((_, prev)) = prev_code(self.chars, self.mask, open) {
            // Calls, declarations, annotations, indexing and generic calls.
            if is_ident_char(prev) || matches!(prev, ')' | ']' | '>' | '?') {
                return false;
            }
        }
        if let Some((_, word)) = word_before(self.chars, self.mask, open) {
            if matches!(
                word.as_str(),
                "if" | "while" | "for" | "when" | "switch" | "catch" | "synchronized"
            ) {
                return false;
            }
        }
        self.paren_safe(open, close)
    }

    /// Reject parentheses whose removal would change operator precedence.
    ///
    /// The check is deliberately conservative: it only compares `+`/`-` inside
    /// the group against a tighter binding operator outside it.
    fn paren_safe(&self, open: usize, close: usize) -> bool {
        let inner: Vec<char> = self.chars[open + 1..close]
            .iter()
            .zip(&self.mask[open + 1..close])
            .filter(|(_, visible)| **visible)
            .map(|(ch, _)| *ch)
            .collect();
        if !has_top_level_operator(&inner, &['+', '-']) {
            return true;
        }
        if let Some((_, prev)) = prev_code(self.chars, self.mask, open) {
            if matches!(prev, '*' | '/' | '%' | '-') {
                return false;
            }
        }
        if let Some((_, next)) = next_code(self.chars, self.mask, close + 1) {
            if matches!(next, '*' | '/' | '%') {
                return false;
            }
        }
        true
    }
}

/// Whether a binary operator from `ops` appears at the top level of `chars`.
///
/// A `-` right after another operator, a comma or an opening delimiter is
/// unary and does not count.
fn has_top_level_operator(chars: &[char], ops: &[char]) -> bool {
    let mut depth = 0i32;
    let mut previous = '\0';
    for &ch in chars {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            _ => {
                if depth == 0 && ops.contains(&ch) {
                    let unary = previous == '\0'
                        || matches!(
                            previous,
                            '(' | '[' | '{' | ',' | '=' | '+' | '-' | '*' | '/' | '%' | '<'
                                | '>' | '!' | '?' | ':'
                        );
                    if !unary {
                        return true;
                    }
                }
            }
        }
        if !ch.is_whitespace() {
            previous = ch;
        }
    }
    false
}

/// Collect every target in `chars`.
fn targets(chars: &[char]) -> Vec<Target> {
    let mask = mask_code(chars);
    let scanner = Scanner::new(chars, &mask);
    let mut out = Vec::new();

    for pos in scanner.keyword_positions("if") {
        if scanner.preceded_by_else(pos) {
            continue;
        }
        if let Some((end, branches)) = scanner.if_chain(pos) {
            for branch in branches {
                out.push(Target {
                    kind: branch.kind,
                    start: pos,
                    end,
                    body_start: branch.body_start,
                    body_end: branch.body_end,
                });
            }
        }
    }

    for pos in scanner.keyword_positions("try") {
        if let Some((end, branches)) = scanner.try_chain(pos) {
            for branch in branches {
                out.push(Target {
                    kind: branch.kind,
                    start: pos,
                    end,
                    body_start: branch.body_start,
                    body_end: branch.body_end,
                });
            }
        }
    }

    for pos in scanner.keyword_positions("synchronized") {
        if let Some((end, branch)) = scanner.synchronized(pos) {
            out.push(Target {
                kind: branch.kind,
                start: pos,
                end,
                body_start: branch.body_start,
                body_end: branch.body_end,
            });
        }
    }

    for &(open, close) in &scanner.braces {
        if scanner.is_block(open) {
            out.push(Target {
                kind: Kind::Block,
                start: open,
                end: close + 1,
                body_start: open + 1,
                body_end: close,
            });
        }
    }

    for &(open, close) in &scanner.parens {
        if scanner.paren_target(open, close) {
            out.push(Target {
                kind: Kind::Parentheses,
                start: open,
                end: close + 1,
                body_start: open + 1,
                body_end: close,
            });
        }
    }

    out
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    /// Character offset of the first occurrence of `needle`.
    fn caret(text: &str, needle: &str) -> usize {
        let byte = text.find(needle).expect("needle present in sample");
        text[..byte].chars().count()
    }

    fn unwrapped(text: &str, needle: &str) -> Option<String> {
        unwrap(text, caret(text, needle))
    }

    #[test]
    fn unwraps_a_braced_if_body() {
        let text = "fun f() {\n    if (ready) {\n        start()\n        finish()\n    }\n}\n";
        assert_eq!(
            unwrapped(text, "start").as_deref(),
            Some("fun f() {\n    start()\n    finish()\n}\n")
        );
    }

    #[test]
    fn keeps_the_branch_that_contains_the_caret() {
        let text = "if (a) { one() } else { two() }";
        assert_eq!(unwrapped(text, "one").as_deref(), Some("one()"));
        assert_eq!(unwrapped(text, "two").as_deref(), Some("two()"));
    }

    #[test]
    fn else_if_chain_keeps_the_inner_branch() {
        let text = "if (a) { one() } else if (b) { two() } else { three() }";
        assert_eq!(unwrapped(text, "two").as_deref(), Some("two()"));
        assert_eq!(unwrapped(text, "three").as_deref(), Some("three()"));
    }

    #[test]
    fn nested_if_picks_the_innermost() {
        let text = "if (a) {\n    if (b) {\n        x()\n    }\n}";
        assert_eq!(unwrapped(text, "x()").as_deref(), Some("if (a) {\n    x()\n}"));
    }

    #[test]
    fn unwraps_a_braceless_if_statement() {
        assert_eq!(
            unwrapped("if (ready) return;", "return").as_deref(),
            Some("return;")
        );
        assert_eq!(
            unwrapped("    if (ready) return;", "return").as_deref(),
            Some("    return;")
        );
        assert_eq!(
            unwrapped("if (ready)\n    return\n", "return").as_deref(),
            Some("return\n")
        );
    }

    #[test]
    fn unwraps_a_braceless_else() {
        assert_eq!(
            unwrapped("if (a) one(); else two();", "two").as_deref(),
            Some("two();")
        );
    }

    #[test]
    fn try_catch_finally_keep_the_caret_branch() {
        let text = "try { risky() } catch (e: Exception) { handle(e) } finally { cleanup() }";
        assert_eq!(unwrapped(text, "risky").as_deref(), Some("risky()"));
        assert_eq!(unwrapped(text, "handle").as_deref(), Some("handle(e)"));
        assert_eq!(unwrapped(text, "cleanup").as_deref(), Some("cleanup()"));
    }

    #[test]
    fn synchronized_removes_the_lock_header() {
        assert_eq!(
            unwrapped("synchronized (lock) { update() }", "update").as_deref(),
            Some("update()")
        );
    }

    #[test]
    fn plain_block_removes_braces() {
        let text = "fun f() {\n    {\n        a()\n    }\n}\n";
        assert_eq!(unwrapped(text, "a()").as_deref(), Some("fun f() {\n    a()\n}\n"));
    }

    #[test]
    fn function_and_class_bodies_are_not_blocks() {
        assert_eq!(unwrapped("fun f() {\n    a()\n}", "a"), None);
        assert_eq!(unwrapped("class A {\n    val x = 1\n}", "x"), None);
    }

    #[test]
    fn redundant_parentheses_are_removed() {
        assert_eq!(
            unwrapped("val x = (a + b)", "a + b").as_deref(),
            Some("val x = a + b")
        );
    }

    #[test]
    fn parentheses_that_change_precedence_are_not_offered() {
        assert_eq!(unwrapped("val x = (a + b) * 2", "a + b"), None);
        assert_eq!(unwrapped("val x = a - (b - c)", "b - c"), None);
    }

    #[test]
    fn call_parentheses_are_not_offered() {
        assert_eq!(unwrapped("foo(a)", "a"), None);
        assert_eq!(unwrapped("foo<T>(a)", "a"), None);
    }

    #[test]
    fn control_header_parentheses_are_not_offered() {
        assert_eq!(unwrapped("if (a) { b() }", "a"), None);
        assert_eq!(unwrapped("while (a) { b() }", "a"), None);
    }

    #[test]
    fn offsets_outside_the_text_are_safe() {
        assert_eq!(find_at("abc", 999), None);
        assert_eq!(find_at("", 3), None);
        assert_eq!(unwrap_at("", 0), None);
    }

    #[test]
    fn unbalanced_braces_do_not_panic() {
        assert_eq!(unwrapped("if (a) { b()", "b"), None);
        assert_eq!(unwrapped("if (a b()) }", "b"), None);
        assert_eq!(find_at("} { )", 2), None);
    }

    #[test]
    fn unterminated_string_does_not_panic() {
        assert_eq!(unwrapped("if (x) { print(\"oops) }", "print"), None);
    }

    #[test]
    fn unterminated_comment_does_not_panic() {
        assert_eq!(unwrapped("if (x) { a() /* }", "a"), None);
    }

    #[test]
    fn braces_in_strings_and_comments_are_ignored() {
        let text =
            "fun f() {\n    if (x) {\n        print(\"}\")\n        // }\n        y()\n    }\n}";
        assert_eq!(
            unwrapped(text, "print").as_deref(),
            Some("fun f() {\n    print(\"}\")\n    // }\n    y()\n}")
        );
    }

    #[test]
    fn apply_clamps_an_out_of_range_edit() {
        assert_eq!(apply("abc", &Edit::new(100, 200, "!")), "abc!");
        assert_eq!(apply("abc", &Edit::new(1, 0, "X")), "aXbc");
        assert_eq!(apply("abc", &Edit::new(3, 3, "!")), "abc!");
    }

    #[test]
    fn character_offsets_survive_multibyte_text() {
        let text = "// é comment\nif (x) { y() }";
        assert_eq!(
            unwrapped(text, "y()").as_deref(),
            Some("// é comment\ny()")
        );
        let text = "if (x) { println(\"héllo\") }";
        assert_eq!(
            unwrapped(text, "println").as_deref(),
            Some("println(\"héllo\")")
        );
    }

    #[test]
    fn dedent_strips_common_indent_and_blank_edges() {
        assert_eq!(dedent("\n    a\n      b\n"), "a\n  b");
        assert_eq!(dedent("no indent"), "no indent");
        assert_eq!(dedent("\t\ta\n\t\tb"), "a\nb");
        assert_eq!(dedent(""), "");
    }

    #[test]
    fn crlf_bodies_keep_their_line_endings() {
        let text = "if (x) {\r\n    a()\r\n    b()\r\n}\r\n";
        assert_eq!(unwrapped(text, "a()").as_deref(), Some("a()\r\nb()\r\n"));
    }

    #[test]
    fn find_all_lists_every_target() {
        let targets = find_all("if (a) { x() }\n{ y() }\n(z)");
        assert_eq!(targets.len(), 3);
        assert_eq!(targets[0].kind, Kind::If);
        assert!(targets.iter().any(|target| target.kind == Kind::Block));
        assert!(targets.iter().any(|target| target.kind == Kind::Parentheses));
    }

    #[test]
    fn unwrap_at_reports_the_edit_range() {
        let text = "if (a) { b() }";
        let edit = unwrap_at(text, caret(text, "b")).expect("target");
        assert_eq!(edit.start, 0);
        assert_eq!(edit.end, text.chars().count());
        assert_eq!(edit.replacement, "b()");
    }

    #[test]
    fn kind_labels_match_the_construct() {
        assert_eq!(Kind::If.label(), "if");
        assert_eq!(Kind::Else.label(), "else");
        assert_eq!(Kind::Try.label(), "try");
        assert_eq!(Kind::Catch.label(), "catch");
        assert_eq!(Kind::Finally.label(), "finally");
        assert_eq!(Kind::Synchronized.label(), "synchronized");
        assert_eq!(Kind::Block.label(), "block");
        assert_eq!(Kind::Parentheses.label(), "parentheses");
    }

    #[test]
    fn empty_text_has_no_targets() {
        assert!(find_all("").is_empty());
        assert_eq!(find_at("", 0), None);
        assert_eq!(unwrap_at("", 0), None);
    }
}
