//! Introduce a return wrapper around a method's result.
//!
//! Wrapping a return type changes the contract of a method: callers no longer
//! receive the value directly, they receive a `Result` or an `Optional` and must
//! unwrap it. This module parses the wrapper, rewrites the signature and the
//! return statements, and updates external consumers. The work is text based on
//! purpose: the IDE applies it to source that may not compile yet.

/// A return wrapper: `Result<T, E>` or `Optional<T>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wrapper {
    /// Outer type name (`Result`, `Optional`), or empty for a bare type.
    pub name: String,
    /// First type argument of the wrapper, or the whole text for a bare type.
    pub inner: String,
}

/// Parse the wrapper out of a return type.
///
/// Only `Result` and `Optional` are wrappers this refactoring knows how to
/// unwrap; every other type is kept as a bare type so callers can decide.
pub fn parse_wrapper(text: &str) -> Wrapper {
    let text = text.trim();
    for name in ["Result", "Optional"] {
        if let Some(inner) = type_argument(text, name) {
            return Wrapper {
                name: name.to_string(),
                inner,
            };
        }
    }
    Wrapper {
        name: String::new(),
        inner: text.to_string(),
    }
}

/// Extract the first type argument of `name<...>`, if `text` has that shape.
fn type_argument(text: &str, name: &str) -> Option<String> {
    let rest = text.strip_prefix(name)?;
    let rest = rest.trim_start().strip_prefix('<')?;
    let rest = rest.strip_suffix('>')?;
    Some(first_argument(rest))
}

/// First type argument, ignoring commas nested inside generics.
fn first_argument(args: &str) -> String {
    let mut depth = 0usize;
    for (index, ch) in args.char_indices() {
        match ch {
            '<' => depth += 1,
            '>' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => return args[..index].trim().to_string(),
            _ => {}
        }
    }
    args.trim().to_string()
}

/// Rewrite the return type of a signature line so it returns the wrapper.
///
/// Handles Kotlin (`fun foo(): T`) and Java (`T foo(`) declarations. Returns
/// `None` when the line has no return type, such as a constructor.
pub fn wrap_signature(line: &str, wrapper: &Wrapper) -> Option<String> {
    if find_word(line, "fun").is_some() {
        return wrap_kotlin_signature(line, wrapper);
    }
    wrap_java_signature(line, wrapper)
}

/// Kotlin puts the return type after the parameter list, introduced by a colon.
fn wrap_kotlin_signature(line: &str, wrapper: &Wrapper) -> Option<String> {
    let fun = find_word(line, "fun")?;
    let colon = kotlin_return_colon(line, fun)?;
    let after_colon = &line[colon + 1..];
    let type_start = colon + 1 + (after_colon.len() - after_colon.trim_start().len());
    let rest = &line[type_start..];
    let type_end = type_start + type_span(rest);
    let ty = line[type_start..type_end].trim();
    if ty.is_empty() {
        return None;
    }
    let type_end = type_start + line[type_start..type_end].trim_end().len();
    Some(format!(
        "{}{}{}",
        &line[..type_start],
        apply(wrapper, ty),
        &line[type_end..]
    ))
}

/// Find the colon that introduces the return type.
///
/// Colons inside parameter lists, generic bounds and default values are not it,
/// so the scan tracks both parenthesis and angle-bracket depth.
fn kotlin_return_colon(line: &str, fun: usize) -> Option<usize> {
    let mut parens = 0usize;
    let mut angles = 0usize;
    for (offset, ch) in line[fun..].char_indices() {
        match ch {
            '(' => parens += 1,
            ')' => parens = parens.saturating_sub(1),
            '<' => angles += 1,
            '>' => angles = angles.saturating_sub(1),
            ':' if parens == 0 && angles == 0 => return Some(fun + offset),
            '{' | '=' if parens == 0 && angles == 0 => return None,
            _ => {}
        }
    }
    None
}

/// Length of the return type text, stopping at the body or a trailing comment.
fn type_span(rest: &str) -> usize {
    let mut end = rest.len();
    for marker in ["{", "=", "//"] {
        if let Some(index) = rest.find(marker) {
            end = end.min(index);
        }
    }
    end
}

/// Java puts the return type before the method name.
fn wrap_java_signature(line: &str, wrapper: &Wrapper) -> Option<String> {
    let open = line.find('(')?;
    let before_open = &line[..open];
    let name_end = before_open.trim_end().len();
    let name_start = before_open[..name_end]
        .rfind(|c: char| !is_ident(c))
        .map(|index| index + 1)
        .unwrap_or(0);
    if name_start == name_end {
        return None; // constructor: no return type
    }

    let prefix_end = line[..name_start].trim_end().len();
    if prefix_end == 0 {
        return None;
    }
    let type_start = type_start(&line[..prefix_end])?;
    let ty = &line[type_start..prefix_end];
    // A call like `obj.foo(` or `return foo(` is not a declaration.
    if ty.ends_with('.') || is_expression_keyword(ty) {
        return None;
    }
    Some(format!(
        "{}{}{}",
        &line[..type_start],
        apply(wrapper, ty),
        &line[prefix_end..]
    ))
}

/// Start of the type expression that ends at the end of `text`.
fn type_start(text: &str) -> Option<usize> {
    let mut end = text.len();

    // Arrays are suffixes: `String[][]` still names `String`.
    while text[..end].ends_with(']') {
        end = text[..end].rfind('[')?;
    }

    // Generic arguments are suffixes too: `Map<String, Int>` names `Map`.
    if text[..end].ends_with('>') {
        let mut depth = 0usize;
        let mut angle = None;
        for (index, ch) in text[..end].char_indices().rev() {
            match ch {
                '>' => depth += 1,
                '<' => {
                    if depth == 0 {
                        return None;
                    }
                    depth -= 1;
                    if depth == 0 {
                        angle = Some(index);
                        break;
                    }
                }
                _ => {}
            }
        }
        end = angle?;
    }

    let start = text[..end]
        .rfind(|c: char| !(is_ident(c) || c == '.'))
        .map(|index| index + 1)
        .unwrap_or(0);
    if start == end {
        None
    } else {
        Some(start)
    }
}

/// Wrap one return statement or expression body.
pub fn wrap_return(statement: &str, wrapper: &Wrapper) -> String {
    if let Some((prefix, value)) = split_return(statement) {
        return format!("{prefix}{}", wrap_value(value, wrapper));
    }
    if let Some((prefix, value)) = split_expression_body(statement) {
        return format!("{prefix}{}", wrap_value(value, wrapper));
    }
    statement.to_string()
}

/// Split `return value` into the keyword and the value, including its spacing.
fn split_return(statement: &str) -> Option<(&str, &str)> {
    let index = find_word(statement, "return")?;
    let after = index + "return".len();
    let value = &statement[after..];
    if value.trim().is_empty() {
        return None;
    }
    Some((&statement[..after], value))
}

/// Split an expression body `= value` into the equals sign and the value.
fn split_expression_body(statement: &str) -> Option<(&str, &str)> {
    let trimmed = statement.trim_start();
    let offset = statement.len() - trimmed.len();
    let mut chars = trimmed.chars();
    if chars.next()? != '=' || matches!(chars.next(), Some('=') | Some('>')) {
        return None;
    }
    let value = &trimmed[1..];
    if value.trim().is_empty() {
        return None;
    }
    Some((&statement[..offset + 1], value))
}

/// Wrap a value, preserving indentation, a statement terminator and line ending.
fn wrap_value(value: &str, wrapper: &Wrapper) -> String {
    let trimmed = value.trim();
    if trimmed.is_empty() || already_wrapped(trimmed, &wrapper.name) {
        return value.to_string();
    }

    let leading_len = value.len() - value.trim_start().len();
    let leading = &value[..leading_len];
    let trailing = &value[leading_len + trimmed.len()..];

    // Keep `;` outside the call: `return Ok(x);`, not `return Ok(x;);`.
    let (core, terminator) = match trimmed.strip_suffix(';') {
        Some(core) => (core.trim_end(), ";"),
        None => (trimmed, ""),
    };

    let wrapped = match wrapper.name.as_str() {
        "Result" => format!("Ok({core})"),
        "Optional" => format!("Optional.of({core})"),
        _ => return value.to_string(),
    };
    format!("{leading}{wrapped}{terminator}{trailing}")
}

/// True when the value already has the wrapper's shape.
fn already_wrapped(expression: &str, name: &str) -> bool {
    match name {
        "Result" => {
            starts_call(expression, "Ok")
                || starts_call(expression, "Err")
                || expression.starts_with("Result.")
        }
        "Optional" => expression.starts_with("Optional."),
        _ => false,
    }
}

/// True when `expression` starts with a call to `callee`.
fn starts_call(expression: &str, callee: &str) -> bool {
    expression
        .strip_prefix(callee)
        .map(|rest| rest.trim_start().starts_with('('))
        .unwrap_or(false)
}

/// Apply the wrapper to a type: `String` becomes `Result<String>`.
fn apply(wrapper: &Wrapper, ty: &str) -> String {
    if wrapper.name.is_empty() {
        ty.to_string()
    } else {
        format!("{}<{}>", wrapper.name, ty)
    }
}

/// Wrap every return line in a method body.
pub fn wrap_body(body: &str, wrapper: &Wrapper) -> String {
    map_lines(body, |line| wrap_return(line, wrapper))
}

/// Rewrite external calls of `method` to unwrap the new return value.
///
/// The declaration itself is left alone: its return type is what the wrapper
/// changed. Calls that already unwrap are not wrapped twice.
pub fn update_consumers(text: &str, method: &str, wrapper: &Wrapper) -> String {
    let accessor = match wrapper.name.as_str() {
        "Result" => ".getOrThrow()",
        "Optional" => ".orElseThrow()",
        _ => return text.to_string(),
    };
    map_lines(text, |line| {
        if declares_method(line, method) {
            line.to_string()
        } else {
            replace_calls(line, method, accessor)
        }
    })
}

/// One-line report for the refactoring result.
pub fn summary(callers: usize) -> String {
    format!("{callers} consumer(s) updated")
}

/// Apply `map` to each line while keeping the original line endings.
fn map_lines(text: &str, mut map: impl FnMut(&str) -> String) -> String {
    let mut out = String::with_capacity(text.len());
    let mut start = 0;
    for (index, ch) in text.char_indices() {
        if ch == '\n' {
            out.push_str(&map(&text[start..index]));
            out.push('\n');
            start = index + 1;
        }
    }
    out.push_str(&map(&text[start..]));
    out
}

/// True when the line declares `method` rather than calling it.
fn declares_method(line: &str, method: &str) -> bool {
    let trimmed = line.trim_start();
    if trimmed.starts_with("//") || trimmed.starts_with('*') || trimmed.starts_with("/*") {
        return false;
    }
    let Some(index) = find_call(trimmed, method) else {
        return false;
    };
    let prefix = trimmed[..index].trim_end();
    if prefix.is_empty() {
        return false;
    }
    // Kotlin marks declarations with `fun`, whatever the receiver or generics.
    if prefix.split_whitespace().any(|word| word == "fun") {
        return true;
    }
    // A Java-style declaration ends in the return type before the method name.
    if prefix.ends_with('.') || prefix.contains('=') || prefix.contains('(') {
        return false;
    }
    let last = prefix.split_whitespace().last().unwrap_or("");
    !is_expression_keyword(last)
}

/// Replace `method()` calls, skipping ones that already unwrap.
fn replace_calls(line: &str, method: &str, accessor: &str) -> String {
    let needle = format!("{method}()");
    let mut out = String::with_capacity(line.len());
    let mut rest = line;

    while let Some(index) = find_call(rest, method) {
        let end = index + needle.len();
        out.push_str(&rest[..end]);
        let after = &rest[end..];
        if !after.starts_with(".getOrThrow()") && !after.starts_with(".orElseThrow()") {
            out.push_str(accessor);
        }
        rest = after;
    }
    out.push_str(rest);
    out
}

/// Index of the first `method()` call that is not part of a longer identifier.
fn find_call(text: &str, method: &str) -> Option<usize> {
    let needle = format!("{method}()");
    text.match_indices(&needle).find_map(|(index, _)| {
        let before = text[..index].chars().next_back();
        if before.map_or(true, |c| !is_ident(c)) {
            Some(index)
        } else {
            None
        }
    })
}

/// Index of `word` as a whole identifier.
fn find_word(text: &str, word: &str) -> Option<usize> {
    text.match_indices(word).find_map(|(index, _)| {
        let before = text[..index].chars().next_back();
        let after = text[index + word.len()..].chars().next();
        let boundary = |c: Option<char>| c.map_or(true, |c| !is_ident(c));
        if boundary(before) && boundary(after) {
            Some(index)
        } else {
            None
        }
    })
}

/// Characters that may appear inside a source identifier.
fn is_ident(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}

/// Keywords that can precede a call but never a return type.
fn is_expression_keyword(word: &str) -> bool {
    matches!(
        word,
        "return"
            | "new"
            | "throw"
            | "if"
            | "else"
            | "while"
            | "for"
            | "switch"
            | "case"
            | "catch"
            | "assert"
            | "yield"
            | "await"
            | "do"
            | "try"
            | "in"
            | "is"
            | "as"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn result() -> Wrapper {
        Wrapper {
            name: "Result".to_string(),
            inner: "String".to_string(),
        }
    }

    fn optional() -> Wrapper {
        Wrapper {
            name: "Optional".to_string(),
            inner: "String".to_string(),
        }
    }

    #[test]
    fn parses_result_wrapper() {
        assert_eq!(
            parse_wrapper("Result<String, Error>"),
            Wrapper {
                name: "Result".to_string(),
                inner: "String".to_string(),
            }
        );
        // A comma inside the success type must not split the wrapper.
        assert_eq!(
            parse_wrapper(" Result<Map<String, Int>, Error> ").inner,
            "Map<String, Int>"
        );
    }

    #[test]
    fn parses_optional_wrapper() {
        assert_eq!(parse_wrapper("Optional<String>"), optional());
    }

    #[test]
    fn parses_bare_type() {
        assert_eq!(
            parse_wrapper("String"),
            Wrapper {
                name: String::new(),
                inner: "String".to_string(),
            }
        );
    }

    #[test]
    fn wraps_kotlin_signature() {
        assert_eq!(
            wrap_signature("fun find(id: Int): String {", &result()).as_deref(),
            Some("fun find(id: Int): Result<String> {")
        );
        assert_eq!(
            wrap_signature("fun find(id: Int): String = load(id)", &optional()).as_deref(),
            Some("fun find(id: Int): Optional<String> = load(id)")
        );
    }

    #[test]
    fn wraps_java_signature() {
        assert_eq!(
            wrap_signature("public String find(int id) {", &result()).as_deref(),
            Some("public Result<String> find(int id) {")
        );
    }

    #[test]
    fn signature_without_return_type_is_none() {
        assert_eq!(wrap_signature("fun ping() {", &result()), None);
        assert_eq!(wrap_signature("ping()", &result()), None);
        assert_eq!(wrap_signature("Ping()", &result()), None);
    }

    #[test]
    fn wraps_return_for_result_and_optional() {
        assert_eq!(wrap_return("return value", &result()), "return Ok(value)");
        assert_eq!(
            wrap_return("return value", &optional()),
            "return Optional.of(value)"
        );
        assert_eq!(
            wrap_return("    = compute()", &result()),
            "    = Ok(compute())"
        );
        assert_eq!(wrap_return("return value;", &result()), "return Ok(value);");
    }

    #[test]
    fn leaves_already_wrapped_returns_alone() {
        assert_eq!(
            wrap_return("return Ok(value)", &result()),
            "return Ok(value)"
        );
        assert_eq!(
            wrap_return("return Optional.of(value)", &optional()),
            "return Optional.of(value)"
        );
    }

    #[test]
    fn wraps_every_return_line_in_body() {
        let body = "val a = 1\r\nreturn a\r\nif (a > 0) {\r\n    return a + 1\r\n}\r\n";
        assert_eq!(
            wrap_body(body, &result()),
            "val a = 1\r\nreturn Ok(a)\r\nif (a > 0) {\r\n    return Ok(a + 1)\r\n}\r\n"
        );
    }

    #[test]
    fn updates_consumers_but_not_the_declaration() {
        let text =
            "fun load(): String {\n    return value\n}\n\nval a = load()\nval b = load().length()\n";
        let updated = update_consumers(text, "load", &result());
        assert!(updated.contains("fun load(): String"));
        assert!(updated.contains("val a = load().getOrThrow()"));
        assert!(updated.contains("val b = load().getOrThrow().length()"));
    }

    #[test]
    fn updates_consumers_for_optional() {
        let text = "Optional<String> find() {\n    return Optional.of(value);\n}\n\nfind();\n";
        let updated = update_consumers(text, "find", &optional());
        assert!(updated.contains("Optional<String> find()"));
        assert!(updated.contains("find().orElseThrow();"));
    }

    #[test]
    fn summarises_updated_consumers() {
        assert_eq!(summary(3), "3 consumer(s) updated");
        assert_eq!(summary(1), "1 consumer(s) updated");
    }
}
