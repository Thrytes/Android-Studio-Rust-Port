//! Smart Step Into: choosing one call out of several on the same line.
//!
//! When the debugger stops on a line such as `foo(bar(), baz())`, "step into"
//! is ambiguous, so the IDE asks which call to enter. This module finds the
//! call candidates on a line and picks a sensible default for a caret position.
//!
//! Offsets are character offsets inside the line, matching the editor's caret
//! model: a multi-byte character before a call must not shift it.

/// One callable expression on a line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallSite {
    /// Character offset of the callee's first character.
    pub start: usize,
    /// Character offset just after the call's closing parenthesis.
    pub end: usize,
    /// The called name: `b` in `a.b(`, `foo` in `foo<T>(`.
    pub callee: String,
}

/// Keywords that look like calls but introduce statements or expressions.
const CONTROL_KEYWORDS: [&str; 10] = [
    "if", "for", "while", "when", "switch", "catch", "return", "new", "else", "try",
];

fn is_ident_start(ch: char) -> bool {
    ch.is_alphabetic() || ch == '_'
}

fn is_ident_continue(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

fn is_control_keyword(word: &str) -> bool {
    CONTROL_KEYWORDS.contains(&word)
}

/// Every `identifier(` occurrence on the line, in source order.
///
/// Method calls keep only the method name (`a.b(` reports `b`), a balanced
/// generic argument list is allowed between the name and `(` (`foo<T>(` reports
/// `foo`), and nested calls each count. String literals and comments are
/// opaque: a `(` inside them never starts a call.
pub fn calls_on_line(line: &str) -> Vec<CallSite> {
    let chars: Vec<char> = line.chars().collect();
    let mut calls = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        // Skip literals and comments wholesale; their contents are not code.
        if ch == '/' && chars.get(i + 1) == Some(&'/') {
            break;
        }
        if ch == '/' && chars.get(i + 1) == Some(&'*') {
            i = skip_block_comment(&chars, i);
            continue;
        }
        if ch == '"' {
            i = skip_string(&chars, i);
            continue;
        }
        if ch == '\'' {
            i = skip_char_literal(&chars, i);
            continue;
        }
        if is_ident_start(ch) {
            let start = i;
            i += 1;
            while i < chars.len() && is_ident_continue(chars[i]) {
                i += 1;
            }
            let callee: String = chars[start..i].iter().collect();
            if !is_control_keyword(&callee) {
                if let Some(end) = call_end(&chars, i) {
                    calls.push(CallSite { start, end, callee });
                }
            }
            continue;
        }
        i += 1;
    }
    calls
}

/// End offset of the call whose identifier ends at `after_ident`, if any.
fn call_end(chars: &[char], after_ident: usize) -> Option<usize> {
    let mut i = skip_whitespace(chars, after_ident);
    // `foo<T>(`: the generic list belongs to the callee, but only accept it
    // when a `(` follows so `a < b` comparisons stay quiet.
    if chars.get(i) == Some(&'<') {
        i = skip_whitespace(chars, skip_generic_args(chars, i)?);
    }
    if chars.get(i) == Some(&'(') {
        Some(matching_paren(chars, i))
    } else {
        None
    }
}

/// Offset just after the parenthesis matching the `(` at `open`.
///
/// An unbalanced call (still being typed) ends at the end of the line so the
/// candidate is not lost while the user edits.
fn matching_paren(chars: &[char], open: usize) -> usize {
    let mut depth = 0usize;
    let mut i = open;
    while i < chars.len() {
        let ch = chars[i];
        if ch == '(' {
            depth += 1;
        } else if ch == ')' {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                return i + 1;
            }
        } else if ch == '"' {
            i = skip_string(chars, i);
            continue;
        } else if ch == '\'' {
            i = skip_char_literal(chars, i);
            continue;
        } else if ch == '/' && chars.get(i + 1) == Some(&'/') {
            // The rest of the line is commented out; no closer can follow.
            return chars.len();
        } else if ch == '/' && chars.get(i + 1) == Some(&'*') {
            i = skip_block_comment(chars, i);
            continue;
        }
        i += 1;
    }
    chars.len()
}

/// Offset just after the `>` matching the `<` at `open`, if it balances.
fn skip_generic_args(chars: &[char], open: usize) -> Option<usize> {
    let mut depth = 0usize;
    let mut i = open;
    while i < chars.len() {
        match chars[i] {
            '<' => depth += 1,
            '>' => {
                // `->` in a function type is not the end of the argument list.
                if i > open && chars[i - 1] == '-' {
                    i += 1;
                    continue;
                }
                depth -= 1;
                if depth == 0 {
                    return Some(i + 1);
                }
            }
            '"' => {
                i = skip_string(chars, i);
                continue;
            }
            // A generic list cannot span these; give up instead of guessing.
            ')' | ';' => return None,
            _ => {}
        }
        i += 1;
    }
    None
}

fn skip_whitespace(chars: &[char], from: usize) -> usize {
    let mut i = from;
    while i < chars.len() && chars[i].is_whitespace() {
        i += 1;
    }
    i
}

/// Offset just after the string literal starting at `start` (a `"`).
fn skip_string(chars: &[char], start: usize) -> usize {
    // Raw strings (Kotlin `"""..."""`) may contain quotes, escapes and parens.
    if chars.get(start + 1) == Some(&'"') && chars.get(start + 2) == Some(&'"') {
        let mut i = start + 3;
        while i + 2 < chars.len() {
            if chars[i] == '"' && chars[i + 1] == '"' && chars[i + 2] == '"' {
                return i + 3;
            }
            i += 1;
        }
        return chars.len();
    }
    let mut i = start + 1;
    while i < chars.len() {
        match chars[i] {
            // An escape consumes the next character, whatever it is.
            '\\' => i += 2,
            '"' => return i + 1,
            _ => i += 1,
        }
    }
    chars.len()
}

/// Offset just after the character literal starting at `start` (a `'`).
fn skip_char_literal(chars: &[char], start: usize) -> usize {
    let mut i = start + 1;
    while i < chars.len() {
        match chars[i] {
            '\\' => i += 2,
            '\'' => return i + 1,
            _ => i += 1,
        }
    }
    chars.len()
}

/// Offset just after the block comment starting at `start` (`/*`).
fn skip_block_comment(chars: &[char], start: usize) -> usize {
    let mut i = start + 2;
    while i + 1 < chars.len() {
        if chars[i] == '*' && chars[i + 1] == '/' {
            return i + 2;
        }
        i += 1;
    }
    chars.len()
}

/// The call at `index`, if the candidate list is that long.
pub fn choose(calls: &[CallSite], index: usize) -> Option<&CallSite> {
    calls.get(index)
}

/// Popup text for one candidate: `foo() at column 4` (column is 1-based).
pub fn label(site: &CallSite, _line: &str) -> String {
    // `start` is already a character offset into the line, so the column is
    // one-based without re-measuring; the line stays in the signature so the
    // caller can pass the buffer the offsets came from.
    format!("{}() at column {}", site.callee, site.start + 1)
}

/// Callee names without duplicates, keeping first-seen order.
pub fn unique_callees(calls: &[CallSite]) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    let mut unique = Vec::new();
    for call in calls {
        if seen.insert(call.callee.as_str()) {
            unique.push(call.callee.clone());
        }
    }
    unique
}

/// Candidate to preselect for a caret position.
///
/// Prefers the innermost call containing the caret (deepest nesting wins),
/// then the first call starting to its right, then the last call on the line.
pub fn default_index(calls: &[CallSite], caret: usize) -> Option<usize> {
    if calls.is_empty() {
        return None;
    }
    // Half-open span: the caret just after `)` is outside, matching how the
    // editor addresses characters between offsets.
    let containing = calls
        .iter()
        .enumerate()
        .filter(|(_, call)| call.start <= caret && caret < call.end)
        .max_by(|(_, a), (_, b)| a.start.cmp(&b.start).then(b.end.cmp(&a.end)))
        .map(|(index, _)| index);
    if containing.is_some() {
        return containing;
    }
    let after = calls
        .iter()
        .enumerate()
        .filter(|(_, call)| call.start > caret)
        .min_by_key(|(_, call)| call.start)
        .map(|(index, _)| index);
    after.or_else(|| calls.len().checked_sub(1))
}

/// Keyboard-addressable popup for choosing one call on a line.
///
/// `open` collects the candidates and preselects the one under the caret;
/// `move_by` walks the list, `rows` renders it with a marker and `confirm`
/// hands the chosen call back to the debugger.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepPopup {
    calls: Vec<CallSite>,
    selected: usize,
}

impl StepPopup {
    /// Open on a line, preselecting the candidate at `caret`.
    ///
    /// `None` when the line has no call to step into.
    pub fn open(line: &str, caret: usize) -> Option<Self> {
        let calls = calls_on_line(line);
        let selected = default_index(&calls, caret)?;
        Some(Self { calls, selected })
    }

    /// The candidates, in source order.
    pub fn calls(&self) -> &[CallSite] {
        &self.calls
    }

    /// Index of the highlighted candidate.
    pub fn selected(&self) -> usize {
        self.selected
    }

    /// The highlighted candidate.
    pub fn selected_call(&self) -> Option<&CallSite> {
        self.calls.get(self.selected)
    }

    /// Popup rows, the selected one marked with `>`.
    pub fn rows(&self) -> Vec<String> {
        self.calls
            .iter()
            .enumerate()
            .map(|(index, site)| {
                let marker = if index == self.selected { ">" } else { " " };
                format!("{marker} {}", label(site, ""))
            })
            .collect()
    }

    /// Move the highlight by `delta`, clamped to the list.
    ///
    /// Returns whether the selection changed.
    pub fn move_by(&mut self, delta: isize) -> bool {
        let Some(last) = self.calls.len().checked_sub(1) else {
            return false;
        };
        let next = self.selected.saturating_add_signed(delta).min(last);
        if next == self.selected {
            return false;
        }
        self.selected = next;
        true
    }

    /// The call to step into.
    pub fn confirm(&self) -> Option<&CallSite> {
        self.selected_call()
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    fn callees(line: &str) -> Vec<String> {
        calls_on_line(line)
            .into_iter()
            .map(|call| call.callee)
            .collect()
    }

    #[test]
    fn finds_two_calls_on_one_line() {
        let calls = calls_on_line("foo(a); bar(b)");
        assert_eq!(calls.len(), 2);
        assert_eq!((calls[0].start, calls[0].end), (0, 6));
        assert_eq!((calls[1].start, calls[1].end), (8, 14));
    }

    #[test]
    fn method_call_keeps_only_the_method_name() {
        let calls = calls_on_line("obj.method(1)");
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].callee, "method");
        assert_eq!(calls[0].start, 4);
        assert_eq!(calls[0].end, 13);
    }

    #[test]
    fn generic_call_reports_the_name_before_the_arguments() {
        let calls = calls_on_line("foo<T>(x)");
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].callee, "foo");
        assert_eq!(calls[0].end, 9);
    }

    #[test]
    fn control_keywords_are_not_calls() {
        assert_eq!(callees("if (x) return foo()"), vec!["foo"]);
        assert!(callees("while (a) { for (b) { when (c) { } } }").is_empty());
    }

    #[test]
    fn strings_and_comments_hide_their_contents() {
        assert_eq!(callees(r#"foo("bar()")"#), vec!["foo"]);
        assert_eq!(calls_on_line(r#"foo("bar()")"#)[0].end, 12);
        assert_eq!(callees("foo() // bar()"), vec!["foo"]);
        assert_eq!(callees("foo(/* bar() */)"), vec!["foo"]);
    }

    #[test]
    fn nested_calls_have_balanced_ends() {
        let calls = calls_on_line("outer(inner())");
        assert_eq!(calls.len(), 2);
        assert_eq!(
            (calls[0].callee.as_str(), calls[0].start, calls[0].end),
            ("outer", 0, 14)
        );
        assert_eq!(
            (calls[1].callee.as_str(), calls[1].start, calls[1].end),
            ("inner", 6, 13)
        );
    }

    #[test]
    fn choose_indexes_the_candidate_list() {
        let calls = calls_on_line("a(); b()");
        assert_eq!(choose(&calls, 1).map(|c| c.callee.as_str()), Some("b"));
        assert!(choose(&calls, 2).is_none());
    }

    #[test]
    fn label_shows_a_one_based_column() {
        let calls = calls_on_line("x = foo()");
        assert_eq!(label(&calls[0], "x = foo()"), "foo() at column 5");
    }

    #[test]
    fn unique_callees_dedupes_in_order() {
        let calls = calls_on_line("a(); b(); a()");
        assert_eq!(unique_callees(&calls), vec!["a", "b"]);
    }

    #[test]
    fn default_index_prefers_the_innermost_call() {
        let calls = calls_on_line("outer(inner(x))");
        // Caret inside inner's arguments: the deeper call wins.
        assert_eq!(default_index(&calls, 8), Some(1));
        // Caret on outer's parenthesis, before inner starts.
        assert_eq!(default_index(&calls, 5), Some(0));
    }

    #[test]
    fn default_index_falls_back_to_neighbours() {
        let calls = calls_on_line("a(); b()");
        // Between the calls: the next one to the right.
        assert_eq!(default_index(&calls, 4), Some(1));
        // Past every call: the last one.
        assert_eq!(default_index(&calls, 99), Some(1));
        assert_eq!(default_index(&[], 0), None);
    }

    #[test]
    fn popup_opens_on_the_call_under_the_caret() {
        let popup = StepPopup::open("outer(inner(x)); other()", 8).unwrap();
        assert_eq!(popup.calls().len(), 3);
        assert_eq!(popup.selected_call().unwrap().callee, "inner");
        assert_eq!(
            popup.rows(),
            vec![
                "  outer() at column 1".to_string(),
                "> inner() at column 7".to_string(),
                "  other() at column 18".to_string(),
            ]
        );
        assert_eq!(StepPopup::open("plain text", 0), None);
    }

    #[test]
    fn popup_moves_within_the_list() {
        let mut popup = StepPopup::open("a(); b()", 0).unwrap();
        assert_eq!(popup.selected(), 0);
        assert!(popup.move_by(1));
        assert_eq!(popup.selected(), 1);
        // Already at the end: clamped, nothing changes.
        assert!(!popup.move_by(1));
        assert_eq!(popup.selected(), 1);
        assert!(popup.move_by(-9));
        assert_eq!(popup.selected(), 0);
    }

    #[test]
    fn popup_confirms_the_highlighted_call() {
        let mut popup = StepPopup::open("a(); b()", 0).unwrap();
        assert_eq!(popup.confirm().unwrap().callee, "a");
        popup.move_by(1);
        assert_eq!(popup.confirm().unwrap().callee, "b");
    }
}
