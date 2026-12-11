//! Selection levels: extending and shrinking a text selection.
//!
//! A selection walks a chain of nested ranges around an offset, smallest
//! first: the word (or one character when there is no word), the quoted
//! literal or identifier run, the contents and then the delimiters of every
//! enclosing bracket pair, the line and finally the whole text.
//!
//! All offsets are character offsets (Unicode scalar values), not bytes, so
//! the results line up with how the editor counts columns.

/// Clamp a character range to `len` and order it low..high.
///
/// The two entry points must accept whatever selection state the editor holds,
/// including a reversed range or one past the end of a document that changed
/// underneath it.
fn clamp_range(len: usize, start: usize, end: usize) -> (usize, usize) {
    let mut start = start.min(len);
    let mut end = end.min(len);
    if start > end {
        std::mem::swap(&mut start, &mut end);
    }
    (start, end)
}

fn is_identifier_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Maximal run of characters matching `pred` that touches `offset`.
///
/// The character *before* the cursor counts too: after selecting a word the
/// offset sits on its trailing boundary, and shrinking from there must still
/// see the word.
fn run_at(chars: &[char], offset: usize, pred: impl Fn(char) -> bool) -> Option<(usize, usize)> {
    let anchor = if offset < chars.len() && pred(chars[offset]) {
        offset
    } else if offset > 0 && pred(chars[offset - 1]) {
        offset - 1
    } else {
        return None;
    };
    let mut start = anchor;
    while start > 0 && pred(chars[start - 1]) {
        start -= 1;
    }
    let mut end = anchor + 1;
    while end < chars.len() && pred(chars[end]) {
        end += 1;
    }
    Some((start, end))
}

/// Quoted literals, including their quotes.
///
/// Brackets inside a literal are text, not structure, so the bracket matcher
/// needs this too. Single quotes are only accepted for short runs: `'a` is a
/// lifetime and must not swallow the rest of the line looking for a partner.
fn string_literals(chars: &[char]) -> Vec<(usize, usize)> {
    let mut literals = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let quote = chars[i];
        if quote != '"' && quote != '\'' {
            i += 1;
            continue;
        }
        let open = i;
        let mut j = i + 1;
        let mut closed = false;
        while j < chars.len() {
            match chars[j] {
                '\\' => j += 2,
                '\n' => break,
                c if c == quote => {
                    closed = true;
                    break;
                }
                _ => j += 1,
            }
        }
        let short_enough = quote != '\'' || j - open <= 4;
        if closed && short_enough {
            literals.push((open, j + 1));
            i = j + 1;
        } else {
            i += 1;
        }
    }
    literals
}

fn is_pair(open: char, close: char) -> bool {
    matches!((open, close), ('(', ')') | ('[', ']') | ('{', '}'))
}

/// Matched bracket pairs as `(open, close)`, in closing order, which is
/// innermost first.
fn bracket_pairs(chars: &[char], literals: &[(usize, usize)]) -> Vec<(usize, usize)> {
    let mut in_literal = vec![false; chars.len()];
    for &(open, close) in literals {
        for slot in &mut in_literal[open..close] {
            *slot = true;
        }
    }
    let mut stack: Vec<(char, usize)> = Vec::new();
    let mut pairs = Vec::new();
    for (i, &c) in chars.iter().enumerate() {
        if in_literal[i] {
            continue;
        }
        match c {
            '(' | '[' | '{' => stack.push((c, i)),
            ')' | ']' | '}' => {
                if let Some(&(open_c, open_i)) = stack.last() {
                    if is_pair(open_c, c) {
                        stack.pop();
                        pairs.push((open_i, i));
                    }
                }
            }
            _ => {}
        }
    }
    pairs
}

/// Every selection level at `offset`, smallest first.
pub fn levels(text: &str, offset: usize) -> Vec<(usize, usize)> {
    let chars: Vec<char> = text.chars().collect();
    let len = chars.len();
    let offset = offset.min(len);
    let mut out = Vec::new();

    // Smallest level: the word, or the single character when there is none.
    if let Some(run) = run_at(&chars, offset, char::is_alphanumeric) {
        out.push(run);
    } else if len > 0 {
        let start = offset.min(len - 1);
        out.push((start, start + 1));
    } else {
        out.push((0, 0));
    }

    let literals = string_literals(&chars);

    // Inside a literal the next level is the literal itself; otherwise the
    // identifier run (which adds `_` and joins letter/digit runs).
    if let Some(&literal) = literals.iter().find(|&&(a, b)| a <= offset && offset <= b) {
        out.push(literal);
    } else if let Some(run) = run_at(&chars, offset, is_identifier_char) {
        out.push(run);
    }

    // Bracket levels alternate contents, delimiters, contents, delimiters...
    // from the innermost pair outwards.
    for (open, close) in bracket_pairs(&chars, &literals) {
        if open + 1 <= offset && offset <= close {
            out.push((open + 1, close));
        }
        if open <= offset && offset <= close + 1 {
            out.push((open, close + 1));
        }
    }

    let line_start = chars[..offset]
        .iter()
        .rposition(|&c| c == '\n')
        .map_or(0, |i| i + 1);
    let line_end = chars[offset..]
        .iter()
        .position(|&c| c == '\n')
        .map_or(len, |i| offset + i);
    out.push((line_start, line_end));
    out.push((0, len));

    // All candidates nest, so shortest-first is also innermost-first.
    out.sort_by_key(|&(a, b)| (b - a, a));
    out.dedup();
    out
}

/// The next larger selection around `start..end`.
pub fn expand(text: &str, start: usize, end: usize) -> (usize, usize) {
    let len = text.chars().count();
    let (start, end) = clamp_range(len, start, end);
    let chain = levels(text, start);
    if start == end {
        // A bare cursor grows to the first non-empty level.
        for &(a, b) in &chain {
            if b > a {
                return (a, b);
            }
        }
        return (start, end);
    }
    for &(a, b) in &chain {
        if a <= start && b >= end && (a < start || b > end) {
            return (a, b);
        }
    }
    (start, end)
}

/// The next smaller selection inside `start..end`.
pub fn shrink(text: &str, start: usize, end: usize) -> (usize, usize) {
    let len = text.chars().count();
    let (start, end) = clamp_range(len, start, end);
    if start == end {
        return (start, end);
    }

    // A bracket selection shrinks straight to its contents; this is the exact
    // inverse of expanding contents to delimiters.
    let chars: Vec<char> = text.chars().collect();
    if end - start > 2 && is_pair(chars[start], chars[end - 1]) {
        return (start + 1, end - 1);
    }

    // Anchor at both edges: a bracket selection has its contents ending at
    // `end - 1`, while a word selection is best found at `start`.
    let mut best: Option<(usize, usize)> = None;
    for offset in [start, end - 1] {
        for (a, b) in levels(text, offset) {
            let inside = a >= start && b <= end && (a > start || b < end);
            if !inside {
                continue;
            }
            let better = match best {
                None => true,
                Some((best_a, best_b)) => b - a > best_b - best_a,
            };
            if better {
                best = Some((a, b));
            }
        }
    }
    best.unwrap_or((start, end))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn word_at_offset() {
        assert_eq!(levels("hello world", 2)[0], (0, 5));
        assert_eq!(levels("hello world", 7)[0], (6, 11));
        assert_eq!(expand("hello world", 2, 2), (0, 5));
    }

    #[test]
    fn expand_from_word_to_brackets() {
        let text = "( hello )";
        assert_eq!(levels(text, 2)[0], (2, 7));
        assert_eq!(expand(text, 2, 7), (1, 8)); // word -> contents
        assert_eq!(expand(text, 1, 8), (0, 9)); // contents -> delimiters
    }

    #[test]
    fn expand_to_line_then_text() {
        let text = "first (x)\nsecond";
        assert_eq!(expand(text, 6, 9), (0, 9)); // bracket pair -> line
        assert_eq!(expand(text, 0, 9), (0, 16)); // line -> text
    }

    #[test]
    fn shrink_reverses_expand() {
        let text = "((foo)) tail";
        let chain = [(2, 5), (1, 6), (0, 7), (0, 12)];
        for pair in chain.windows(2) {
            assert_eq!(expand(text, pair[0].0, pair[0].1), pair[1]);
        }
        for pair in chain.windows(2).rev() {
            assert_eq!(shrink(text, pair[1].0, pair[1].1), pair[0]);
        }
    }

    #[test]
    fn reversed_range_is_swapped() {
        let text = "foo(bar)";
        assert_eq!(expand(text, 7, 4), expand(text, 4, 7));
        assert_eq!(shrink(text, 8, 3), shrink(text, 3, 8));
    }

    #[test]
    fn offset_on_whitespace() {
        let text = "( x )";
        let found = levels(text, 1);
        assert_eq!(found[0], (1, 2)); // one character, no word
        assert!(found.contains(&(1, 4))); // contents
        assert!(found.contains(&(0, 5))); // delimiters
        assert_eq!(expand(text, 1, 1), (1, 2));
        // Empty text still has one (empty) level.
        assert_eq!(levels("", 0), vec![(0, 0)]);
    }

    #[test]
    fn nested_brackets_give_multiple_levels() {
        let text = "a(b[c]d)e";
        let found = levels(text, 4);
        assert_eq!(found[0], (4, 5)); // word
        assert!(found.contains(&(3, 6))); // [c]
        assert!(found.contains(&(2, 7))); // contents of ( )
        assert!(found.contains(&(1, 8))); // ( )
        assert_eq!(expand(text, 4, 5), (3, 6));
        assert_eq!(expand(text, 3, 6), (2, 7));
        assert_eq!(expand(text, 2, 7), (1, 8));
    }

    #[test]
    fn word_expands_to_string_literal() {
        let text = "let s = \"hi there\";";
        assert_eq!(levels(text, 9)[0], (9, 11));
        assert_eq!(expand(text, 9, 11), (8, 18)); // word -> literal
        assert_eq!(expand(text, 8, 18), (0, 19)); // literal -> line
    }

    #[test]
    fn brackets_inside_strings_are_plain_text() {
        let text = "\"()\" + x";
        let found = levels(text, 2);
        // The `()` sits inside the literal, so it is not a bracket pair.
        assert!(!found.contains(&(1, 3)));
        assert!(found.contains(&(0, 4))); // the literal itself
        assert_eq!(found[0], (2, 3)); // single character `)`
    }

    #[test]
    fn unicode_offsets_are_characters() {
        let text = "héllo wörld";
        assert_eq!(text.chars().count(), 11);
        assert_eq!(levels(text, 1)[0], (0, 5));
        assert_eq!(expand(text, 1, 1), (0, 5));
        assert_eq!(levels(text, 7)[0], (6, 11));
        let bracketed = "a(é)";
        assert_eq!(expand(bracketed, 2, 3), (1, 4));
        assert_eq!(shrink(bracketed, 1, 4), (2, 3));
    }
}
