//! Bracket matching for the editor.
//!
//! The editor stores caret and selection positions as character offsets, so
//! every index here counts `char`s rather than bytes: a multi-byte character
//! before a bracket must not shift the answer. Lookups go through
//! `slice::get`, so a stale offset from an older document version returns
//! `None` instead of panicking.

/// How many characters `bracket_pair` may inspect from the end of the text.
const PAIR_SCAN_LIMIT: usize = 4096;

/// The opening bracket that `ch` closes, if `ch` is a closing bracket.
fn opener_for(ch: char) -> Option<char> {
    match ch {
        ')' => Some('('),
        ']' => Some('['),
        '}' => Some('{'),
        _ => None,
    }
}

/// The closing bracket that `ch` opens, if `ch` is an opening bracket.
fn closer_for(ch: char) -> Option<char> {
    match ch {
        '(' => Some(')'),
        '[' => Some(']'),
        '{' => Some('}'),
        _ => None,
    }
}

/// Character offset of the partner of the bracket at `offset`.
///
/// Returns `None` when `offset` is out of range, points at something that is
/// not a bracket, or the bracket is unbalanced.
pub fn matching_bracket(text: &str, offset: usize) -> Option<usize> {
    let chars: Vec<char> = text.chars().collect();
    let ch = *chars.get(offset)?;
    if let Some(close) = closer_for(ch) {
        scan_forward(&chars, offset, close)
    } else if let Some(open) = opener_for(ch) {
        scan_backward(&chars, offset, open)
    } else {
        None
    }
}

/// Walk right from an opening bracket, tracking nesting.
///
/// A stack of still-needed closers (rather than a plain depth counter) is what
/// rejects mismatched types such as `(]` and crossed pairs such as `([)]`.
fn scan_forward(chars: &[char], offset: usize, close: char) -> Option<usize> {
    let mut needed = vec![close];
    for (index, &ch) in chars.iter().enumerate().skip(offset + 1) {
        if let Some(expected) = closer_for(ch) {
            needed.push(expected);
        } else if opener_for(ch).is_some() {
            if needed.pop() != Some(ch) {
                return None;
            }
            if needed.is_empty() {
                return Some(index);
            }
        }
    }
    None
}

/// Walk left from a closing bracket, tracking nesting in reverse.
fn scan_backward(chars: &[char], offset: usize, open: char) -> Option<usize> {
    let mut needed = vec![open];
    for index in (0..offset).rev() {
        let ch = chars[index];
        if let Some(expected) = opener_for(ch) {
            needed.push(expected);
        } else if closer_for(ch).is_some() {
            if needed.pop() != Some(ch) {
                return None;
            }
            if needed.is_empty() {
                return Some(index);
            }
        }
    }
    None
}

/// Innermost matched bracket pair nearest the end of `text`.
///
/// Scans backward over at most [`PAIR_SCAN_LIMIT`] characters so a highlight
/// refresh stays cheap on large files. The first opener that balances the
/// nearest unmatched closer wins, so `"a(b[c])"` reports the `[c]` pair rather
/// than the outer one. Unbalanced or crossed tails report `None`.
pub fn bracket_pair(text: &str) -> Option<(usize, usize)> {
    let chars: Vec<char> = text.chars().collect();
    let start = chars.len().saturating_sub(PAIR_SCAN_LIMIT);
    // Closers seen while walking left, plus the opener each one expects.
    let mut pending: Vec<(char, usize)> = Vec::new();
    for offset in (start..chars.len()).rev() {
        let ch = chars[offset];
        if let Some(opener) = opener_for(ch) {
            pending.push((opener, offset));
        } else if let Some(close) = closer_for(ch) {
            let Some((expected, close_offset)) = pending.pop() else {
                // A lone opener in the tail cannot pair with anything to its right.
                continue;
            };
            if ch != expected {
                return None;
            }
            // Re-check forward so crossed pairs such as `(a[b)c]` are rejected.
            if scan_forward(&chars, offset, close) == Some(close_offset) {
                return Some((offset, close_offset));
            }
            return None;
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn simple_pairs_match_in_both_directions() {
        for text in ["()", "[]", "{}"] {
            assert_eq!(matching_bracket(text, 0), Some(1), "{text}");
            assert_eq!(matching_bracket(text, 1), Some(0), "{text}");
        }
    }

    #[test]
    fn nested_pairs_match_their_own_level() {
        let text = "([{}])";
        assert_eq!(matching_bracket(text, 0), Some(5));
        assert_eq!(matching_bracket(text, 1), Some(4));
        assert_eq!(matching_bracket(text, 2), Some(3));
        assert_eq!(matching_bracket(text, 3), Some(2));
        assert_eq!(matching_bracket(text, 4), Some(1));
        assert_eq!(matching_bracket(text, 5), Some(0));
    }

    #[test]
    fn mismatched_types_have_no_partner() {
        assert_eq!(matching_bracket("(]", 0), None);
        assert_eq!(matching_bracket("(]", 1), None);
        assert_eq!(matching_bracket("([)]", 0), None);
        assert_eq!(matching_bracket("([)]", 1), None);
    }

    #[test]
    fn non_bracket_offset_has_no_partner() {
        assert_eq!(matching_bracket("hello", 1), None);
    }

    #[test]
    fn offset_past_end_returns_none() {
        assert_eq!(matching_bracket("", 0), None);
        assert_eq!(matching_bracket("()", 2), None);
        assert_eq!(matching_bracket("()", usize::MAX), None);
    }

    #[test]
    fn unicode_before_bracket_keeps_character_offsets() {
        // Byte offsets would shift after é and ö; character offsets must not.
        let text = "héllo (wörld)";
        assert_eq!(matching_bracket(text, 6), Some(12));
        assert_eq!(matching_bracket(text, 12), Some(6));
        assert_eq!(bracket_pair("éé(x)"), Some((2, 4)));
    }

    #[test]
    fn unpaired_brackets_return_none() {
        assert_eq!(matching_bracket("((", 0), None);
        assert_eq!(matching_bracket("((", 1), None);
        assert_eq!(matching_bracket("())", 1), Some(0));
        assert_eq!(matching_bracket("())", 2), None);
    }

    #[test]
    fn bracket_pair_finds_the_innermost_pair() {
        assert_eq!(bracket_pair("(hello)"), Some((0, 6)));
        assert_eq!(bracket_pair("a(b[c])"), Some((3, 5)));
        assert_eq!(bracket_pair("foo(bar) baz"), Some((3, 7)));
        assert_eq!(bracket_pair("((a))"), Some((1, 3)));
    }

    #[test]
    fn bracket_pair_needs_a_complete_pair() {
        assert_eq!(bracket_pair(""), None);
        assert_eq!(bracket_pair("no brackets here"), None);
        assert_eq!(bracket_pair("(unclosed"), None);
        assert_eq!(bracket_pair("(]"), None);
        assert_eq!(bracket_pair("([)]"), None);
    }

    #[test]
    fn bracket_pair_only_scans_the_tail() {
        // The opener sits just outside the 4096-character window.
        let far = format!("({})", "x".repeat(PAIR_SCAN_LIMIT));
        assert_eq!(bracket_pair(&far), None);
        // The whole pair fits inside the window.
        let near = format!("{}(y)", "x".repeat(PAIR_SCAN_LIMIT));
        assert_eq!(
            bracket_pair(&near),
            Some((PAIR_SCAN_LIMIT, PAIR_SCAN_LIMIT + 2))
        );
    }
}
