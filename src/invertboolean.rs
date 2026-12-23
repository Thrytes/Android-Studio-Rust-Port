//! Invert a boolean method's contract and update its call sites.
//!
//! Flipping a boolean is three edits that must agree: the method name gains a
//! negation prefix, its returned expression is negated, and every caller is
//! negated too. Everything here is text-level and std-only, so it works on
//! Kotlin and Java snippets alike; when no method declaration is recognised
//! the rewrite returns `None` instead of guessing.

/// Flip a boolean name: `isVisible` -> `isNotVisible`, `hasFocus` ->
/// `hasNoFocus`, `canGo` -> `cannotGo`, and anything else gets a `not` prefix
/// (`enabled` -> `notEnabled`).
pub fn invert_name(name: &str) -> String {
    // Prefix forms keep the rest of the name as written, so camelCase stays
    // camelCase and an already-capitalised X is not lowercased.
    if let Some(rest) = name.strip_prefix("is") {
        if !rest.is_empty() {
            return format!("isNot{rest}");
        }
    }
    if let Some(rest) = name.strip_prefix("has") {
        if !rest.is_empty() {
            return format!("hasNo{rest}");
        }
    }
    if let Some(rest) = name.strip_prefix("can") {
        if !rest.is_empty() {
            return format!("cannot{rest}");
        }
    }
    // A bare adjective reads as `notEnabled`, not `notenabled`: capitalise the
    // first character after the prefix.
    format!("not{}", capitalize(name))
}

/// Uppercase the first character and leave the rest alone.
fn capitalize(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

/// One boolean method found in source text.
///
/// Byte spans are kept for the name and the return expression so a rewrite can
/// replace exactly those ranges and leave modifiers, parameters and the body
/// punctuation untouched.
struct Method<'a> {
    name: &'a str,
    name_start: usize,
    name_end: usize,
    expression: &'a str,
    expression_start: usize,
    expression_end: usize,
}

/// Extract `(method name, return expression)` from a Kotlin expression body
/// (`fun isVisible(): Boolean = x > 0`) or a Java-style block body
/// (`boolean isVisible() { return x > 0; }`).
pub fn parse(text: &str) -> Option<(String, String)> {
    let method = analyze(text)?;
    Some((method.name.to_string(), method.expression.to_string()))
}

/// Negate an expression, unwrapping one existing `!(...)` layer first.
///
/// Unwrapping only when the outer parenthesis really closes at the end keeps
/// `!(a) && b` intact: it becomes `!(!(a) && b)`, not the wrong `a) && b`.
pub fn invert_expression(expression: &str) -> String {
    let expression = expression.trim();
    match unwrap_negation(expression) {
        Some(inner) => inner.trim().to_string(),
        None => format!("!({expression})"),
    }
}

/// If `expression` is exactly `!(...)`, return the inner text.
fn unwrap_negation(expression: &str) -> Option<&str> {
    let rest = expression.strip_prefix("!(")?;
    let mut depth = 0usize;
    for (offset, ch) in expression.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    // The paren that opened after `!` must be the last char;
                    // otherwise the negation covers more than this group.
                    return if offset + 1 == expression.len() {
                        Some(&rest[..offset - 2])
                    } else {
                        None
                    };
                }
            }
            _ => {}
        }
    }
    None
}

/// Rename the method and negate its return expression, keeping the original
/// style: expression body stays after `=`, block body stays a `return`.
pub fn invert_method(text: &str) -> Option<String> {
    let method = analyze(text)?;
    let name = invert_name(method.name);
    let expression = invert_expression(method.expression);
    let mut rewritten = text.to_owned();
    // Replace the later range first so the earlier name span stays valid.
    rewritten.replace_range(method.expression_start..method.expression_end, &expression);
    rewritten.replace_range(method.name_start..method.name_end, &name);
    Some(rewritten)
}

/// Rename every call to `old_name` and prefix it with `!`.
///
/// The declaration line is left alone: adding a bang there is invalid syntax,
/// and the rename is applied separately by [`invert_method`].
pub fn update_callers(text: &str, old_name: &str, new_name: &str) -> String {
    let mut updated = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        if is_declaration_line(line, old_name) {
            updated.push_str(line);
        } else {
            let (rewritten, _) = rewrite_calls(line, old_name, new_name);
            updated.push_str(&rewritten);
        }
    }
    updated
}

/// One-line record of an inversion, e.g.
/// `isVisible -> isNotVisible, 2 caller(s) updated`.
pub fn summary(before: &str, after: &str) -> String {
    let old_name = method_name(before);
    let new_name = invert_name(&old_name);
    let callers = count_calls(after, &new_name);
    format!("{old_name} -> {new_name}, {callers} caller(s) updated")
}

/// Best-effort method name from a declaration, or a bare identifier.
fn method_name(text: &str) -> String {
    if let Some((name, _)) = parse(text) {
        return name;
    }
    let trimmed = text.trim();
    if !trimmed.is_empty() && trimmed.chars().all(is_identifier_char) {
        return trimmed.to_string();
    }
    String::new()
}

/// Locate the method name and its return expression in one declaration.
fn analyze(text: &str) -> Option<Method<'_>> {
    let (name_start, name_end) = name_span(text)?;
    let name = &text[name_start..name_end];
    let close = matching_paren(text, name_end)?;
    let assign = assignment(text, close + 1);
    let brace = text[close + 1..].find('{').map(|offset| close + 1 + offset);

    // A body starting with `{` before any `=` is a block; otherwise the text
    // after `=` is the expression. Comparing positions handles both styles and
    // lambdas in an expression body (`= run { ... }`).
    let block = match (brace, assign) {
        (Some(brace), Some(assign)) => brace < assign,
        (Some(_), None) => true,
        _ => false,
    };

    let (expression_start, expression_end) = if block {
        block_expression(text, brace?)?
    } else {
        expression_body(text, assign?)?
    };
    Some(Method {
        name,
        name_start,
        name_end,
        expression: &text[expression_start..expression_end],
        expression_start,
        expression_end,
    })
}

/// Span of the identifier immediately before the method's `(`.
fn name_span(text: &str) -> Option<(usize, usize)> {
    // Start after `fun` when present so an annotation like `@Foo(1)` before
    // the declaration cannot be mistaken for the parameter list.
    let from = find_word(text, "fun", 0).unwrap_or(0);
    let open = from + text[from..].find('(')?;
    let mut start = open;
    for (index, ch) in text[..open].char_indices().rev() {
        if is_identifier_char(ch) {
            start = index;
        } else {
            break;
        }
    }
    if start == open {
        return None;
    }
    Some((start, open))
}

/// Byte index of the `)` that closes the `(` at `open`.
fn matching_paren(text: &str, open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (offset, ch) in text[open..].char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(open + offset);
                }
            }
            _ => {}
        }
    }
    None
}

/// Byte index of the assignment `=`, skipping comparison and arrow operators.
fn assignment(text: &str, from: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    for index in from..bytes.len() {
        if bytes[index] != b'=' {
            continue;
        }
        let previous = index.checked_sub(1).map(|before| bytes[before]);
        let next = bytes.get(index + 1).copied();
        if next == Some(b'=')
            || next == Some(b'>')
            || matches!(previous, Some(b'=' | b'!' | b'<' | b'>' | b'-'))
        {
            continue;
        }
        return Some(index);
    }
    None
}

/// Span of an expression body: everything after `=`, without a trailing `;`.
fn expression_body(text: &str, assign: usize) -> Option<(usize, usize)> {
    let start = skip_whitespace(text, assign + 1);
    let mut expression = text[start..].trim_end();
    if let Some(stripped) = expression.strip_suffix(';') {
        expression = stripped.trim_end();
    }
    if expression.is_empty() {
        return None;
    }
    Some((start, start + expression.len()))
}

/// Span of the expression after `return` inside a block body.
fn block_expression(text: &str, brace: usize) -> Option<(usize, usize)> {
    let return_at = find_word(text, "return", brace + 1)?;
    let start = skip_whitespace(text, return_at + "return".len());
    let mut end = text.len();
    let mut depth = 0usize;
    for (offset, ch) in text[start..].char_indices() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' => depth = depth.saturating_sub(1),
            '}' => {
                if depth == 0 {
                    end = start + offset;
                    break;
                }
                depth -= 1;
            }
            ';' if depth == 0 => {
                end = start + offset;
                break;
            }
            _ => {}
        }
    }
    let raw = &text[start..end];
    let expression = raw.trim();
    if expression.is_empty() {
        return None;
    }
    let leading = raw.len() - raw.trim_start().len();
    Some((start + leading, start + leading + expression.len()))
}

/// Advance past whitespace, returning a char boundary.
fn skip_whitespace(text: &str, from: usize) -> usize {
    let mut index = from;
    while let Some(ch) = text[index..].chars().next() {
        if !ch.is_whitespace() {
            break;
        }
        index += ch.len_utf8();
    }
    index
}

/// Byte index of `word` at or after `from`, requiring word boundaries.
fn find_word(text: &str, word: &str, from: usize) -> Option<usize> {
    let mut search = from;
    while let Some(offset) = text[search..].find(word) {
        let start = search + offset;
        let end = start + word.len();
        let before_ok = text[..start]
            .chars()
            .next_back()
            .is_none_or(|ch| !is_identifier_char(ch));
        let after_ok = text[end..]
            .chars()
            .next()
            .is_none_or(|ch| !is_identifier_char(ch));
        if before_ok && after_ok {
            return Some(start);
        }
        search = end;
    }
    None
}

/// True for characters that can continue an identifier.
fn is_identifier_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

/// Whether the line declares `name` rather than calling it.
fn is_declaration_line(line: &str, name: &str) -> bool {
    let chars: Vec<char> = line.chars().collect();
    let needle: Vec<char> = name.chars().collect();
    if needle.is_empty() {
        return false;
    }
    let mut index = 0;
    while index < chars.len() {
        if matches_at(&chars, index, &needle) && is_whole_word(&chars, index, index + needle.len())
        {
            let mut after = index + needle.len();
            while after < chars.len() && chars[after].is_whitespace() {
                after += 1;
            }
            if after < chars.len() && chars[after] == '(' {
                let before: String = chars[..index].iter().collect();
                // `fun` may be separated from the name by a receiver or
                // modifiers, so any `fun` token before the name counts.
                if before.split_whitespace().any(|token| token == "fun") {
                    return true;
                }
                if let Some(previous) = before.split_whitespace().last() {
                    if matches!(previous, "boolean" | "Boolean" | "bool") {
                        return true;
                    }
                }
            }
        }
        index += 1;
    }
    false
}

/// Rewrite call sites on one line, returning the text and the number changed.
fn rewrite_calls(line: &str, old_name: &str, new_name: &str) -> (String, usize) {
    let chars: Vec<char> = line.chars().collect();
    let needle: Vec<char> = old_name.chars().collect();
    if needle.is_empty() {
        return (line.to_owned(), 0);
    }
    let mut output = String::with_capacity(line.len() + 8);
    let mut count = 0;
    let mut index = 0;
    while index < chars.len() {
        if matches_at(&chars, index, &needle) && is_whole_word(&chars, index, index + needle.len())
        {
            let mut after = index + needle.len();
            while after < chars.len() && chars[after].is_whitespace() {
                after += 1;
            }
            // A call is the name followed by `(`; a bare reference is not
            // renamed because adding `!` there could change a value's type.
            if after < chars.len() && chars[after] == '(' {
                // Do not stack bangs if the call was already negated.
                if output.chars().rev().find(|ch| !ch.is_whitespace()) != Some('!') {
                    output.push('!');
                }
                output.push_str(new_name);
                count += 1;
                index += needle.len();
                continue;
            }
        }
        output.push(chars[index]);
        index += 1;
    }
    (output, count)
}

/// Count calls to `name` outside its declaration line.
fn count_calls(text: &str, name: &str) -> usize {
    if name.is_empty() {
        return 0;
    }
    text.split_inclusive('\n')
        .filter(|line| !is_declaration_line(line, name))
        .map(|line| rewrite_calls(line, name, name).1)
        .sum()
}

/// Whether `needle` starts at `index`.
fn matches_at(chars: &[char], index: usize, needle: &[char]) -> bool {
    index + needle.len() <= chars.len() && chars[index..index + needle.len()] == *needle
}

/// Whole-word check: neither neighbour may continue an identifier.
fn is_whole_word(chars: &[char], start: usize, end: usize) -> bool {
    let before = start.checked_sub(1).map(|index| chars[index]);
    let after = chars.get(end).copied();
    !before.is_some_and(is_identifier_char) && !after.is_some_and(is_identifier_char)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inverts_each_boolean_prefix() {
        assert_eq!(invert_name("isVisible"), "isNotVisible");
        assert_eq!(invert_name("hasFocus"), "hasNoFocus");
        assert_eq!(invert_name("canGo"), "cannotGo");
        assert_eq!(invert_name("enabled"), "notEnabled");
        assert_eq!(invert_name("Visible"), "notVisible");
    }

    #[test]
    fn parses_expression_body() {
        assert_eq!(
            parse("fun isVisible(): Boolean = x > 0"),
            Some(("isVisible".to_string(), "x > 0".to_string()))
        );
    }

    #[test]
    fn parses_block_body() {
        assert_eq!(
            parse("boolean isVisible() { return x > 0; }"),
            Some(("isVisible".to_string(), "x > 0".to_string()))
        );
    }

    #[test]
    fn inverts_expression_simple_and_double() {
        assert_eq!(invert_expression("x > 0"), "!(x > 0)");
        assert_eq!(invert_expression("!(x > 0)"), "x > 0");
        // Double negation returns the original expression.
        assert_eq!(invert_expression(&invert_expression("x > 0")), "x > 0");
        // Only an outer group is unwrapped, never a prefix of a larger one.
        assert_eq!(invert_expression("!(a) && b"), "!(!(a) && b)");
    }

    #[test]
    fn inverts_method_in_both_styles() {
        assert_eq!(
            invert_method("fun isVisible(): Boolean = x > 0"),
            Some("fun isNotVisible(): Boolean = !(x > 0)".to_string())
        );
        assert_eq!(
            invert_method("boolean isVisible() { return x > 0; }"),
            Some("boolean isNotVisible() { return !(x > 0); }".to_string())
        );
        // An already-negated method loses the negation instead of doubling it.
        assert_eq!(
            invert_method("fun isVisible(): Boolean = !(x > 0)"),
            Some("fun isNotVisible(): Boolean = x > 0".to_string())
        );
    }

    #[test]
    fn update_callers_adds_bang() {
        assert_eq!(
            update_callers("if (isVisible()) { }", "isVisible", "isNotVisible"),
            "if (!isNotVisible()) { }"
        );
        // A call that is already negated is renamed without a second bang.
        assert_eq!(
            update_callers("if (!isVisible()) { }", "isVisible", "isNotVisible"),
            "if (!isNotVisible()) { }"
        );
    }

    #[test]
    fn update_callers_skips_declaration() {
        let text = "fun isVisible(): Boolean = x > 0\nval shown = isVisible()";
        assert_eq!(
            update_callers(text, "isVisible", "isNotVisible"),
            "fun isVisible(): Boolean = x > 0\nval shown = !isNotVisible()"
        );
        // Java-style declaration lines are skipped too.
        let java = "boolean isVisible() { return x > 0; }\nif (isVisible()) { }";
        assert_eq!(
            update_callers(java, "isVisible", "isNotVisible"),
            "boolean isVisible() { return x > 0; }\nif (!isNotVisible()) { }"
        );
    }

    #[test]
    fn summary_names_rename_and_count() {
        let before =
            "fun isVisible(): Boolean = x > 0\nif (isVisible()) {}\nwhile (isVisible()) {}";
        let after = update_callers(before, "isVisible", "isNotVisible");
        assert_eq!(
            summary(before, &after),
            "isVisible -> isNotVisible, 2 caller(s) updated"
        );
    }

    #[test]
    fn no_method_is_none() {
        assert_eq!(parse("val x = 1"), None);
        assert_eq!(invert_method("val x = 1"), None);
        // A block without `return` has no expression to invert.
        assert_eq!(parse("boolean isVisible() { x > 0 }"), None);
    }
}
