//! Convert a Kotlin expression function body to a block body (parity RS-492).
//!
//! An expression body (`fun f(): Int = a + 1`) is shorthand: the block form
//! needs `return` when the expression yields a value, but a statement such as
//! an assignment or a loop stays bare or the result no longer compiles. The
//! conversion is text based on purpose: the IDE runs it on source that may not
//! compile yet, and it must leave everything outside the body untouched.

/// Split `fun foo(a: Int): Int = a + 1` into the signature and the expression.
///
/// Only the top-level `=` introduces the body: an `=` inside a parameter list
/// (a default value) or a comparison operator is not it. Returns `None` when
/// the text has no expression body.
pub fn parse_expression_body(text: &str) -> Option<(String, String)> {
    let text = text.trim();
    let equals = body_equals(text)?;
    let signature = text[..equals].trim_end();
    let expression = text[equals + 1..].trim();
    if signature.is_empty() || expression.is_empty() {
        return None;
    }
    Some((signature.to_string(), expression.to_string()))
}

/// Offset of the `=` that starts the expression body, if any.
fn body_equals(text: &str) -> Option<usize> {
    let mut depth = 0i32;
    let mut previous = None;
    for (index, ch) in text.char_indices() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            '=' if depth == 0 => {
                let after = text[index + 1..].chars().next();
                // `==`, `!=`, `<=` and `>=` are comparisons, not the body.
                if !matches!(previous, Some('=' | '!' | '<' | '>')) && !matches!(after, Some('=')) {
                    return Some(index);
                }
            }
            _ => {}
        }
        previous = Some(ch);
    }
    None
}

/// Whether the block body must keep the value with an explicit `return`.
///
/// A `Unit` (or inferred) function whose expression is a statement stays bare;
/// everything else produces a value and needs `return` to keep its meaning.
pub fn needs_return(expression: &str, return_type: Option<&str>) -> bool {
    if !is_unit(return_type) {
        return true;
    }
    !is_statement(expression)
}

/// Whether the declared return type is `Unit` or absent (hence inferred).
fn is_unit(return_type: Option<&str>) -> bool {
    match return_type {
        None => true,
        Some(ty) => {
            let ty = ty.trim();
            ty.is_empty() || ty == "Unit" || ty == "kotlin.Unit"
        }
    }
}

/// Whether the expression can stand alone as a statement.
fn is_statement(expression: &str) -> bool {
    let expression = expression.trim();
    (starts_call(expression, "if") && !has_top_level_word(expression, "else"))
        // A `when`'s `else` lives inside its braces, so depth does not help here.
        || (starts_call(expression, "when") && !has_word(expression, "else"))
        || starts_call(expression, "for")
        || starts_call(expression, "while")
        || is_assignment(expression)
}

/// Whether `expression` starts with `keyword (...)`.
fn starts_call(expression: &str, keyword: &str) -> bool {
    let Some(rest) = expression.strip_prefix(keyword) else {
        return false;
    };
    // `iffy(...)` starts with `if` but is a call, not a control structure.
    if rest.chars().next().is_some_and(is_ident) {
        return false;
    }
    rest.trim_start().starts_with('(')
}

/// Whether the expression is an assignment statement (`x = 1`, `x += 1`).
fn is_assignment(expression: &str) -> bool {
    let mut depth = 0i32;
    let mut previous = None;
    for (index, ch) in expression.char_indices() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            '=' if depth == 0 => {
                let after = expression[index + 1..].chars().next();
                let comparison = matches!(previous, Some('=' | '!' | '<' | '>'))
                    || matches!(after, Some('=' | '>'));
                if !comparison {
                    return true;
                }
            }
            _ => {}
        }
        previous = Some(ch);
    }
    false
}

/// Whether `word` appears at bracket depth zero, e.g. the `else` of an `if`.
fn has_top_level_word(text: &str, word: &str) -> bool {
    let mut depth = 0i32;
    let mut index = 0usize;
    while index < text.len() {
        let ch = text[index..].chars().next().unwrap_or_default();
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            _ => {}
        }
        if depth == 0 && text[index..].starts_with(word) {
            let before = text[..index].chars().next_back();
            let after = text[index + word.len()..].chars().next();
            let bounded = |c: Option<char>| c.is_none_or(|c| !is_ident(c));
            if bounded(before) && bounded(after) {
                return true;
            }
        }
        index += ch.len_utf8();
    }
    false
}

/// Whether `word` appears anywhere, at any depth.
fn has_word(text: &str, word: &str) -> bool {
    text.split(|c: char| !is_ident(c)).any(|part| part == word)
}

/// Identifier character, used for keyword boundaries.
fn is_ident(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Rewrite an expression body as a block, adding `return` only when required.
pub fn to_block(signature: &str, expression: &str) -> String {
    let signature = signature.trim_end();
    let expression = expression.trim();
    let return_type = return_type_of(signature);
    let body = if needs_return(expression, return_type.as_deref()) {
        format!("    return {expression}")
    } else {
        format!("    {expression}")
    };
    format!("{signature} {{\n{body}\n}}")
}

/// Declared return type of a Kotlin signature, if it has one.
fn return_type_of(signature: &str) -> Option<String> {
    // A `where` clause carries its own colons; the return type ends before it.
    let text = signature.split(" where ").next().unwrap_or(signature);
    let mut parens = 0i32;
    let mut angles = 0i32;
    let mut colon = None;
    for (index, ch) in text.char_indices() {
        match ch {
            '(' => parens += 1,
            ')' => parens -= 1,
            '<' => angles += 1,
            '>' => angles -= 1,
            ':' if parens == 0 && angles == 0 => colon = Some(index),
            _ => {}
        }
    }
    let colon = colon?;
    let ty = text[colon + 1..].trim();
    if ty.is_empty() {
        None
    } else {
        Some(ty.to_string())
    }
}

/// Rewrite a block whose body is a single statement as an expression body.
///
/// The result keeps the usual `=\n    expr` layout so a long expression stays
/// readable. A block with several statements (or none) is left alone, since
/// collapsing it would change behaviour.
pub fn from_block(text: &str) -> Option<String> {
    let text = text.trim();
    if !text.ends_with('}') {
        return None;
    }
    let open = text.find('{')?;
    let signature = text[..open].trim_end();
    if signature.is_empty() {
        return None;
    }
    // The final `}` closes the block opened by the first `{`.
    let body = text[open + 1..text.len() - 1].trim();
    let expression = single_expression(body)?;
    Some(format!("{signature} =\n    {expression}"))
}

/// The expression of a one-statement block body, without a leading `return`.
fn single_expression(body: &str) -> Option<&str> {
    let expression = strip_return(body);
    if expression.is_empty() || has_second_statement(expression) {
        return None;
    }
    Some(expression)
}

/// Drop a leading `return` (and its label), keeping the returned expression.
fn strip_return(body: &str) -> &str {
    let body = body.trim();
    let Some(rest) = body.strip_prefix("return") else {
        return body;
    };
    // `returns(...)` is a call, not a return statement.
    if rest.chars().next().is_some_and(is_ident) {
        return body;
    }
    let rest = rest.trim_start();
    match rest.strip_prefix('@') {
        // `return@label expr` leaves the lambda, so only the expression remains.
        Some(after) => after.trim_start_matches(is_ident).trim_start(),
        None => rest,
    }
}

/// Whether a body holds more than one statement.
///
/// Depth is tracked so a multiline expression (a `when`, a lambda, a call
/// spread over lines) is still one statement; at the top level only a line
/// that cannot continue the previous one starts a second statement.
fn has_second_statement(body: &str) -> bool {
    let mut depth = 0i32;
    let mut previous = None;
    for (index, ch) in body.char_indices() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            ';' if depth == 0 => return true,
            '\n' if depth == 0 => {
                let next = body[index + 1..].trim_start();
                if !next.is_empty() && !continues(next, previous) {
                    return true;
                }
            }
            _ => {}
        }
        if !ch.is_whitespace() {
            previous = Some(ch);
        }
    }
    false
}

/// Whether a line starting with `next` continues a line ending in `previous`.
fn continues(next: &str, previous: Option<char>) -> bool {
    let trailing = matches!(
        previous,
        Some('+' | '-' | '*' | '/' | '%' | '&' | '|' | '=' | '<' | '>' | ',' | '.' | ':' | '?')
    );
    trailing
        || next.starts_with('.')
        || next.starts_with("else")
        || next.starts_with("catch")
        || next.starts_with("finally")
}

/// One-line description of a conversion, e.g. `2 line(s) -> 4 line(s)`.
pub fn summary(before: &str, after: &str) -> String {
    format!(
        "{} line(s) -> {} line(s)",
        before.lines().count(),
        after.lines().count()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_expression_body() {
        assert_eq!(
            parse_expression_body("fun foo(a: Int): Int = a + 1"),
            Some(("fun foo(a: Int): Int".to_string(), "a + 1".to_string()))
        );
        // A default value contains `=`, but it is not the body.
        assert_eq!(
            parse_expression_body("fun foo(a: Int = 1): Int = a + 1"),
            Some(("fun foo(a: Int = 1): Int".to_string(), "a + 1".to_string()))
        );
        // A comparison is not the body either.
        assert_eq!(
            parse_expression_body("fun eq(a: Int) = a == 1"),
            Some(("fun eq(a: Int)".to_string(), "a == 1".to_string()))
        );
    }

    #[test]
    fn parse_none() {
        assert_eq!(parse_expression_body("fun foo() {\n    return 1\n}"), None);
        assert_eq!(parse_expression_body("fun foo(a: Int = 1)"), None);
        assert_eq!(parse_expression_body("fun foo() ="), None);
    }

    #[test]
    fn needs_return_true() {
        assert!(needs_return("a + 1", Some("Int")));
        assert!(needs_return("a + 1", None));
        assert!(needs_return("if (a) b() else c()", None));
        assert!(needs_return("when (a) { 1 -> b(); else -> c() }", None));
    }

    #[test]
    fn needs_return_unit_statement_false() {
        assert!(!needs_return("x = 1", None));
        assert!(!needs_return("x = 1", Some("Unit")));
        assert!(!needs_return("for (i in 0..3) println(i)", None));
        assert!(!needs_return("while (x) step()", None));
        assert!(!needs_return("when (x) { 1 -> a() }", None));
        // A declared value type still needs the return, even for a statement.
        assert!(needs_return("x = 1", Some("Int")));
    }

    #[test]
    fn unit_if_false() {
        assert!(!needs_return("if (a) b()", Some("Unit")));
        assert!(!needs_return("if (a) b()", None));
        assert!(needs_return("if (a) b() else c()", Some("Unit")));
    }

    #[test]
    fn to_block_with_return() {
        assert_eq!(
            to_block("fun foo(a: Int): Int", "a + 1"),
            "fun foo(a: Int): Int {\n    return a + 1\n}"
        );
        assert_eq!(
            to_block("fun list(): List<Int>", "items"),
            "fun list(): List<Int> {\n    return items\n}"
        );
    }

    #[test]
    fn to_block_without_return() {
        assert_eq!(to_block("fun foo()", "x = 1"), "fun foo() {\n    x = 1\n}");
        assert_eq!(
            to_block("fun foo(): Unit", "if (a) b()"),
            "fun foo(): Unit {\n    if (a) b()\n}"
        );
    }

    #[test]
    fn converts_from_block() {
        assert_eq!(
            from_block("fun foo(a: Int): Int {\n    return a + 1\n}"),
            Some("fun foo(a: Int): Int =\n    a + 1".to_string())
        );
        assert_eq!(
            from_block("fun foo() {\n    println(1)\n}"),
            Some("fun foo() =\n    println(1)".to_string())
        );
    }

    #[test]
    fn from_block_none() {
        assert_eq!(
            from_block("fun foo() {\n    println(1)\n    println(2)\n}"),
            None
        );
        assert_eq!(from_block("fun foo() = a + 1"), None);
        assert_eq!(from_block("fun foo() {\n}"), None);
    }

    #[test]
    fn summarizes_line_counts() {
        assert_eq!(summary("a\nb", "a\nb\nc\nd"), "2 line(s) -> 4 line(s)");
        assert_eq!(summary("a", "a"), "1 line(s) -> 1 line(s)");
    }

    #[test]
    fn empty() {
        assert_eq!(parse_expression_body(""), None);
        assert_eq!(from_block(""), None);
        assert_eq!(summary("", ""), "0 line(s) -> 0 line(s)");
    }
}
