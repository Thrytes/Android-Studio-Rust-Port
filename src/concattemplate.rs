//! Convert Kotlin string concatenation into a string template (`RS-494`).
//!
//! `"Hello, " + name + "!"` becomes `"Hello, ${name}!"`. Only a top-level `+`
//! chain whose leftmost operand is a plain string literal is converted: in
//! Kotlin that makes every `+` a `String.plus`, so the evaluated string is the
//! same. Everything else is refused rather than guessed, because a wrong
//! rewrite changes runtime output silently:
//!
//! - raw (`"""`) and multi-line strings are refused,
//! - two adjacent literals are refused (a trailing `$name` in the first could
//!   absorb the start of the second),
//! - unbalanced brackets or an unterminated `${...}` are refused,
//! - a `$` that does not already start a template is escaped as `\$`.

/// Convert one Kotlin concatenation expression into a template.
///
/// Returns `None` when `expression` is not a top-level `+` chain that starts
/// with a plain string literal, or when the rewrite cannot be proven to keep
/// the evaluated string identical.
pub fn convert(expression: &str) -> Option<String> {
    let operands = split_plus_chain(expression)?;
    if operands.len() < 2 || !is_plain_literal(operands[0].trim()) {
        return None;
    }
    let mut out = String::from("\"");
    let mut previous_was_literal = false;
    for (index, operand) in operands.iter().enumerate() {
        let operand = operand.trim();
        if operand.is_empty() {
            return None;
        }
        if is_plain_literal(operand) {
            if previous_was_literal {
                // Splicing two literals can turn a trailing `$name` into a
                // different template, so this case is never guessed.
                return None;
            }
            out.push_str(&embed_literal(&operand[1..operand.len() - 1])?);
            previous_was_literal = true;
        } else {
            // A comment inside `${...}` could swallow the closing brace, so
            // commented operands are refused instead of guessed.
            if index == 0
                || !balanced(operand)
                || operand.contains("//")
                || operand.contains("/*")
            {
                return None;
            }
            out.push_str("${");
            out.push_str(operand);
            out.push('}');
            previous_was_literal = false;
        }
    }
    out.push('"');
    Some(out)
}

/// Copy a literal's inner text into the template, escaping bare dollar signs.
///
/// Existing `$name` and `${...}` templates are kept verbatim: they evaluate
/// the same inside the merged string. A `$` that starts neither is escaped so
/// it stays literal. Escapes such as `\"` and `\$` are copied untouched.
fn embed_literal(inner: &str) -> Option<String> {
    let chars: Vec<char> = inner.chars().collect();
    let mut out = String::with_capacity(inner.len());
    let mut index = 0;
    while index < chars.len() {
        let c = chars[index];
        if c == '\\' {
            // Keep the escape and the escaped character exactly as written.
            out.push(c);
            index += 1;
            if let Some(next) = chars.get(index) {
                out.push(*next);
                index += 1;
            }
            continue;
        }
        if c != '$' {
            out.push(c);
            index += 1;
            continue;
        }
        match chars.get(index + 1) {
            Some('{') => {
                let end = matching_brace(&chars, index + 1)?;
                for ch in &chars[index..=end] {
                    out.push(*ch);
                }
                index = end + 1;
            }
            Some(next) if is_identifier_start(*next) => {
                out.push('$');
                index += 1;
                while index < chars.len() && is_identifier_part(chars[index]) {
                    out.push(chars[index]);
                    index += 1;
                }
            }
            _ => {
                // A lone dollar (end of text, digit, space, ...) is literal.
                out.push('\\');
                out.push('$');
                index += 1;
            }
        }
    }
    Some(out)
}

/// Index of the `}` closing the `{` at `open`, honouring nested braces and
/// strings inside the template expression.
fn matching_brace(chars: &[char], open: usize) -> Option<usize> {
    let mut depth = 0usize;
    let mut index = open;
    while index < chars.len() {
        match chars[index] {
            '{' => depth += 1,
            '}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(index);
                }
            }
            '"' => index = skip_string(chars, index)?,
            '\'' => index = skip_char(chars, index)?,
            _ => {}
        }
        index += 1;
    }
    None
}

/// Split on top-level `+`, ignoring strings, chars, comments and brackets.
fn split_plus_chain(expression: &str) -> Option<Vec<String>> {
    let chars: Vec<char> = expression.chars().collect();
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut depth = 0usize;
    let mut index = 0;
    while index < chars.len() {
        let c = chars[index];
        match c {
            '"' => {
                let end = skip_string(&chars, index)?;
                for ch in &chars[index..=end] {
                    current.push(*ch);
                }
                index = end + 1;
                continue;
            }
            '\'' => {
                let end = skip_char(&chars, index)?;
                for ch in &chars[index..=end] {
                    current.push(*ch);
                }
                index = end + 1;
                continue;
            }
            '/' if chars.get(index + 1) == Some(&'/') => {
                while index < chars.len() && chars[index] != '\n' {
                    current.push(chars[index]);
                    index += 1;
                }
                continue;
            }
            '/' if chars.get(index + 1) == Some(&'*') => {
                let mut closed = false;
                while index < chars.len() {
                    current.push(chars[index]);
                    if chars[index] == '*' && chars.get(index + 1) == Some(&'/') {
                        current.push('/');
                        index += 2;
                        closed = true;
                        break;
                    }
                    index += 1;
                }
                if !closed {
                    return None;
                }
                continue;
            }
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => {
                depth = depth.checked_sub(1)?;
            }
            '+' if depth == 0 => {
                parts.push(current.clone());
                current.clear();
                index += 1;
                continue;
            }
            _ => {}
        }
        current.push(c);
        index += 1;
    }
    if depth != 0 {
        return None;
    }
    parts.push(current);
    Some(parts)
}

/// Whether `text` is exactly one plain (non-raw, single-line) string literal.
fn is_plain_literal(text: &str) -> bool {
    if !text.starts_with('"') || !text.ends_with('"') || text.starts_with("\"\"\"") {
        return false;
    }
    let chars: Vec<char> = text.chars().collect();
    if chars.len() < 2 {
        return false;
    }
    match skip_string(&chars, 0) {
        Some(end) => end == chars.len() - 1,
        None => false,
    }
}

/// Whether every bracket and string in an operand expression is closed.
fn balanced(expression: &str) -> bool {
    split_plus_chain(expression).is_some()
}

/// Index of the closing quote of the string starting at `open`.
///
/// Handles `"..."` with escapes and `"""..."""` raw strings.
fn skip_string(chars: &[char], open: usize) -> Option<usize> {
    let raw = chars.get(open + 1) == Some(&'"') && chars.get(open + 2) == Some(&'"');
    if raw {
        let mut index = open + 3;
        while index + 2 < chars.len() {
            if chars[index] == '"' && chars[index + 1] == '"' && chars[index + 2] == '"' {
                return Some(index + 2);
            }
            index += 1;
        }
        return None;
    }
    let mut index = open + 1;
    while index < chars.len() {
        match chars[index] {
            '\\' => index += 2,
            '"' => return Some(index),
            _ => index += 1,
        }
    }
    None
}

/// Index of the closing quote of the char literal starting at `open`.
fn skip_char(chars: &[char], open: usize) -> Option<usize> {
    let mut index = open + 1;
    while index < chars.len() {
        match chars[index] {
            '\\' => index += 2,
            '\'' => return Some(index),
            '\n' => return None,
            _ => index += 1,
        }
    }
    None
}

fn is_identifier_start(c: char) -> bool {
    c.is_alphabetic() || c == '_'
}

fn is_identifier_part(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_prefix_and_suffix() {
        assert_eq!(
            convert(r#""Hello, " + name + "!""#).unwrap(),
            r#""Hello, ${name}!""#
        );
    }

    #[test]
    fn converts_two_expressions() {
        assert_eq!(convert(r#""a" + b + c"#).unwrap(), r#""a${b}${c}""#);
    }

    #[test]
    fn keeps_an_existing_template_in_a_literal() {
        assert_eq!(
            convert(r#""$name: " + value"#).unwrap(),
            r#""$name: ${value}""#
        );
        assert_eq!(
            convert(r#""${a.b}" + c"#).unwrap(),
            r#""${a.b}${c}""#
        );
    }

    #[test]
    fn escapes_a_bare_dollar() {
        assert_eq!(convert(r#""$" + price"#).unwrap(), r#""\$${price}""#);
        assert_eq!(convert(r#""cost $ " + n"#).unwrap(), r#""cost \$ ${n}""#);
    }

    #[test]
    fn keeps_an_already_escaped_dollar() {
        assert_eq!(convert(r#""\$" + x"#).unwrap(), r#""\$${x}""#);
    }

    #[test]
    fn a_plus_inside_a_string_is_not_a_split() {
        assert_eq!(convert(r#""a+b" + c"#).unwrap(), r#""a+b${c}""#);
    }

    #[test]
    fn a_parenthesized_operand_stays_grouped() {
        assert_eq!(convert(r#""a" + (b + c)"#).unwrap(), r#""a${(b + c)}""#);
    }

    #[test]
    fn refuses_when_the_first_operand_is_not_a_string() {
        assert_eq!(convert(r#"count + " items""#), None);
    }

    #[test]
    fn refuses_a_single_literal() {
        assert_eq!(convert(r#""only""#), None);
    }

    #[test]
    fn refuses_raw_strings() {
        assert_eq!(convert(r#" """a""" + b"#), None);
    }

    #[test]
    fn refuses_adjacent_literals() {
        // `"$name" + "tail"` would splice into `"$nametail"` if merged.
        assert_eq!(convert(r#""$name" + "tail""#), None);
        assert_eq!(convert(r#""a" + "b""#), None);
    }

    #[test]
    fn refuses_unbalanced_input() {
        assert_eq!(convert(r#""a" + (b"#), None);
        assert_eq!(convert(r#""a" + b)"#), None);
        assert_eq!(convert(r#""a" +"#), None);
    }

    #[test]
    fn refuses_an_unterminated_template_in_a_literal() {
        assert_eq!(convert(r#""${name" + x"#), None);
    }

    #[test]
    fn refuses_commented_operands() {
        assert_eq!(convert("\"a\" + b // + c\n"), None);
        assert_eq!(convert("\"a\" + /* b */ c"), None);
    }
}
