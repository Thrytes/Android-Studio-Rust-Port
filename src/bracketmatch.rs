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

/// The partner of `ch` in either direction.
///
/// `(` -> `)`, `{` -> `}`, `[` -> `]`, `<` -> `>` and the reverse. Any other
/// character has no partner.
pub fn pair_of(ch: char) -> Option<char> {
    match ch {
        '<' => Some('>'),
        '>' => Some('<'),
        _ => closer_for(ch).or_else(|| opener_for(ch)),
    }
}

/// Character offset of the partner of the bracket at `offset`.
///
/// Returns `None` when `offset` is out of range, points at something that is
/// not a bracket, sits inside a string or comment, or the bracket is
/// unbalanced.
pub fn matching_bracket(text: &str, offset: usize) -> Option<usize> {
    let chars: Vec<char> = text.chars().collect();
    let code = code_mask(&chars);
    match_bracket(&chars, &code, offset)
}

/// Shared matching used by [`matching_bracket`], [`jump_target`] and
/// [`enclosing`].
fn match_bracket(chars: &[char], code: &[bool], offset: usize) -> Option<usize> {
    let ch = *chars.get(offset)?;
    if !code.get(offset).copied().unwrap_or(false) {
        return None;
    }
    match ch {
        '<' => scan_forward(chars, code, offset, '>'),
        '>' => scan_backward(chars, code, offset, '<'),
        _ => {
            if let Some(close) = closer_for(ch) {
                scan_forward(chars, code, offset, close)
            } else if let Some(open) = opener_for(ch) {
                scan_backward(chars, code, offset, open)
            } else {
                None
            }
        }
    }
}

/// Marks every character that is ordinary code, clearing literals and
/// comments.
///
/// Recognised forms are `"..."` strings with backslash escapes, `'...'` char
/// literals, `r#"..."#` raw strings, `//` line comments and nested
/// `/* ... */` block comments. An unterminated literal or comment hides the
/// rest of the text, mirroring how the editor colours it.
fn code_mask(chars: &[char]) -> Vec<bool> {
    let mut code = vec![true; chars.len()];
    let mut index = 0;
    while index < chars.len() {
        let ch = chars[index];
        let next = chars.get(index + 1).copied();
        if ch == '/' && next == Some('/') {
            while index < chars.len() && chars[index] != '\n' {
                code[index] = false;
                index += 1;
            }
        } else if ch == '/' && next == Some('*') {
            index = skip_block_comment(chars, &mut code, index);
        } else if ch == 'r' && matches!(next, Some('"') | Some('#')) {
            match raw_string_end(chars, index) {
                Some(end) => {
                    code[index..end].fill(false);
                    index = end;
                }
                None => index += 1,
            }
        } else if ch == 'b' && matches!(next, Some('"') | Some('\'') | Some('r')) {
            // Byte string or byte char prefix; the quote branch handles the rest.
            code[index] = false;
            index += 1;
        } else if ch == '"' {
            index = skip_quoted(chars, &mut code, index);
        } else if ch == '\'' {
            match char_literal_end(chars, index) {
                Some(end) => {
                    code[index..end].fill(false);
                    index = end;
                }
                None => index += 1,
            }
        } else {
            index += 1;
        }
    }
    code
}

/// Skips a `"..."` string, marking it and its escapes as non-code.
fn skip_quoted(chars: &[char], code: &mut [bool], start: usize) -> usize {
    let mut index = start;
    code[index] = false;
    index += 1;
    while index < chars.len() {
        let ch = chars[index];
        code[index] = false;
        index += 1;
        if ch == '\\' {
            if index < chars.len() {
                code[index] = false;
                index += 1;
            }
        } else if ch == '"' {
            break;
        }
    }
    index
}

/// Skips a (possibly nested) `/* ... */` block comment.
fn skip_block_comment(chars: &[char], code: &mut [bool], start: usize) -> usize {
    let mut depth = 0usize;
    let mut index = start;
    while index < chars.len() {
        if chars[index] == '/' && chars.get(index + 1) == Some(&'*') {
            depth += 1;
            code[index] = false;
            code[index + 1] = false;
            index += 2;
        } else if chars[index] == '*' && chars.get(index + 1) == Some(&'/') {
            depth = depth.saturating_sub(1);
            code[index] = false;
            code[index + 1] = false;
            index += 2;
            if depth == 0 {
                break;
            }
        } else {
            code[index] = false;
            index += 1;
        }
    }
    index
}

/// End offset (exclusive) of the raw string starting at `start`, if any.
fn raw_string_end(chars: &[char], start: usize) -> Option<usize> {
    let mut index = start + 1;
    let mut hashes = 0;
    while chars.get(index) == Some(&'#') {
        hashes += 1;
        index += 1;
    }
    if chars.get(index) != Some(&'"') {
        return None;
    }
    index += 1;
    while index < chars.len() {
        if chars[index] == '"' {
            let mut close = index + 1;
            let mut seen = 0;
            while seen < hashes && chars.get(close) == Some(&'#') {
                seen += 1;
                close += 1;
            }
            if seen == hashes {
                return Some(close);
            }
        }
        index += 1;
    }
    None
}

/// End offset (exclusive) of the char literal starting at `start`, if any.
///
/// Only a single character or one escape is accepted, so a lifetime such as
/// `'a` is not mistaken for an unterminated literal.
fn char_literal_end(chars: &[char], start: usize) -> Option<usize> {
    let first = *chars.get(start + 1)?;
    if first == '\\' {
        let mut index = start + 2;
        if chars.get(index) == Some(&'u') && chars.get(index + 1) == Some(&'{') {
            index += 2;
            while index < chars.len() && chars[index] != '}' {
                index += 1;
            }
            index += 1;
        } else {
            index += 1;
        }
        if chars.get(index) == Some(&'\'') {
            Some(index + 1)
        } else {
            None
        }
    } else if first != '\'' && chars.get(start + 2) == Some(&'\'') {
        Some(start + 3)
    } else {
        None
    }
}

/// Walk right from an opening bracket, tracking nesting.
///
/// A stack of still-needed closers (rather than a plain depth counter) is what
/// rejects mismatched types such as `(]` and crossed pairs such as `([)]`.
/// Angle brackets are only tracked when `close` is `>`, because `<` and `>` are
/// also comparison operators.
fn scan_forward(chars: &[char], code: &[bool], offset: usize, close: char) -> Option<usize> {
    let angles = close == '>';
    let mut needed = vec![close];
    for (index, &ch) in chars.iter().enumerate().skip(offset + 1) {
        if !code[index] {
            continue;
        }
        if angles {
            if ch == '<' {
                needed.push('>');
            } else if ch == '>' {
                needed.pop()?;
                if needed.is_empty() {
                    return Some(index);
                }
            }
            continue;
        }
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
fn scan_backward(chars: &[char], code: &[bool], offset: usize, open: char) -> Option<usize> {
    let angles = open == '<';
    let mut needed = vec![open];
    for index in (0..offset).rev() {
        if !code[index] {
            continue;
        }
        let ch = chars[index];
        if angles {
            if ch == '>' {
                needed.push('<');
            } else if ch == '<' {
                needed.pop()?;
                if needed.is_empty() {
                    return Some(index);
                }
            }
            continue;
        }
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
    let code = code_mask(&chars);
    let start = chars.len().saturating_sub(PAIR_SCAN_LIMIT);
    // Closers seen while walking left, plus the opener each one expects.
    let mut pending: Vec<(char, usize)> = Vec::new();
    for offset in (start..chars.len()).rev() {
        if !code[offset] {
            continue;
        }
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
            if scan_forward(&chars, &code, offset, close) == Some(close_offset) {
                return Some((offset, close_offset));
            }
            return None;
        }
    }
    None
}

/// Matching delimiter for the bracket at or before the caret.
///
/// The character under `caret` wins; when it is not a bracket the character
/// just before the caret is tried, so the command works with the caret both on
/// and after a delimiter. Brackets inside strings and comments have no target,
/// and unbalanced brackets return `None`.
pub fn jump_target(text: &str, caret: usize) -> Option<usize> {
    let chars: Vec<char> = text.chars().collect();
    let code = code_mask(&chars);
    let bracket_at = |offset: usize| {
        code.get(offset).copied().unwrap_or(false)
            && chars.get(offset).copied().and_then(pair_of).is_some()
    };
    let offset = if bracket_at(caret) {
        caret
    } else {
        let before = caret.checked_sub(1)?;
        if bracket_at(before) {
            before
        } else {
            return None;
        }
    };
    match_bracket(&chars, &code, offset)
}

/// Innermost matched pair that surrounds the caret.
///
/// A pair surrounds the caret when its opener is at or before `caret` and its
/// closer is at or after it, so the answer also works with the caret sitting on
/// either delimiter. Brackets inside strings and comments are ignored.
pub fn enclosing(text: &str, caret: usize) -> Option<(usize, usize)> {
    let chars: Vec<char> = text.chars().collect();
    if caret > chars.len() {
        return None;
    }
    let code = code_mask(&chars);
    let last = caret.min(chars.len().checked_sub(1)?);
    for offset in (0..=last).rev() {
        if !code[offset] {
            continue;
        }
        let ch = chars[offset];
        if !matches!(ch, '(' | '[' | '{' | '<') {
            continue;
        }
        let Some(close) = pair_of(ch) else { continue };
        if let Some(close_offset) = scan_forward(&chars, &code, offset, close) {
            if close_offset >= caret {
                return Some((offset, close_offset));
            }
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

    #[test]
    fn bracket_pair_ignores_brackets_in_strings() {
        // Without the code mask the `)` in the string would close the paren early.
        assert_eq!(bracket_pair("(\")\")"), Some((0, 4)));
    }

    #[test]
    fn pair_of_maps_every_delimiter_both_ways() {
        for (open, close) in [('(', ')'), ('[', ']'), ('{', '}'), ('<', '>')] {
            assert_eq!(pair_of(open), Some(close), "{open}");
            assert_eq!(pair_of(close), Some(open), "{close}");
        }
        assert_eq!(pair_of('x'), None);
        assert_eq!(pair_of('"'), None);
    }

    #[test]
    fn jump_target_uses_the_bracket_at_or_before_the_caret() {
        let text = "a(b)c";
        assert_eq!(jump_target(text, 1), Some(3)); // caret on the opener
        assert_eq!(jump_target(text, 2), Some(3)); // caret before the closer
        assert_eq!(jump_target(text, 3), Some(1)); // caret on the closer
        assert_eq!(jump_target(text, 4), Some(1)); // caret just past the closer
        assert_eq!(jump_target(text, 0), None); // nothing at or before 0
        assert_eq!(jump_target("", 0), None);
        assert_eq!(jump_target("()", usize::MAX), None);
    }

    #[test]
    fn jump_target_is_nested_aware() {
        let text = "([{}])";
        assert_eq!(jump_target(text, 0), Some(5));
        assert_eq!(jump_target(text, 3), Some(2));
        assert_eq!(jump_target(text, 4), Some(1));
        let angles = "Vec<Vec<T>>";
        assert_eq!(jump_target(angles, 3), Some(10));
        assert_eq!(jump_target(angles, 9), Some(7));
        assert_eq!(jump_target(angles, 10), Some(3));
    }

    #[test]
    fn jump_target_skips_strings_and_comments() {
        // The closer inside the string is invisible: the paren pairs with the last one.
        assert_eq!(jump_target("(\")\")", 0), Some(4));
        // A bracket inside a literal has no target of its own.
        assert_eq!(jump_target("\"(\"", 1), None);
        assert_eq!(jump_target("'('", 1), None);
        assert_eq!(jump_target("r\"(\"", 2), None);
        assert_eq!(jump_target("// (", 3), None);
        assert_eq!(jump_target("/* ( */", 3), None);
        // Nested block comments hide the inner closer and the `]` after it.
        assert_eq!(jump_target("( /* /* ) */ ] */ )", 0), Some(18));
        // A comment does not hide the code that follows it.
        assert_eq!(jump_target("/* ) */ (x)", 8), Some(10));
    }

    #[test]
    fn jump_target_returns_none_when_unbalanced() {
        assert_eq!(jump_target("((", 0), None);
        assert_eq!(jump_target("(]", 1), None);
        assert_eq!(jump_target("([)]", 0), None);
        assert_eq!(jump_target("no brackets", 5), None);
    }

    #[test]
    fn jump_target_keeps_character_offsets() {
        assert_eq!(jump_target("é(x)", 1), Some(3));
        assert_eq!(jump_target("é(x)", 3), Some(1));
    }

    #[test]
    fn enclosing_finds_the_innermost_pair() {
        let text = "(a[b]c)";
        assert_eq!(enclosing(text, 3), Some((2, 4))); // on b
        assert_eq!(enclosing(text, 4), Some((2, 4))); // on ]
        assert_eq!(enclosing(text, 1), Some((0, 6))); // on a
        assert_eq!(enclosing("()", 0), Some((0, 1)));
        assert_eq!(enclosing("()", 1), Some((0, 1)));
        assert_eq!(enclosing("Vec<T>", 4), Some((3, 5)));
    }

    #[test]
    fn enclosing_needs_a_complete_pair_around_the_caret() {
        assert_eq!(enclosing("(a)", 3), None); // caret past the closer
        assert_eq!(enclosing("(unclosed", 3), None);
        assert_eq!(enclosing("(]", 1), None);
        assert_eq!(enclosing("", 0), None);
        assert_eq!(enclosing("()", 2), None);
        assert_eq!(enclosing("(a)", usize::MAX), None);
    }

    #[test]
    fn enclosing_ignores_brackets_in_strings_and_comments() {
        // The `[` in the string must not win over the surrounding parens.
        assert_eq!(enclosing("(\"[\")", 2), Some((0, 4)));
        // A closer inside a comment cannot close the paren before the caret.
        assert_eq!(enclosing("( /* ) */ x", 2), None);
        // Brackets after a comment are normal code again.
        assert_eq!(enclosing("/* [ */ (x)", 9), Some((8, 10)));
    }
}
