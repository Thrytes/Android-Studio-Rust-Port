//! Explicit Kotlin type materialization.
//!
//! Kotlin lets a property omit its type when the initializer makes it obvious.
//! This module recovers that type from the initializer and re-inserts it, which
//! is what the IDE's "Add explicit type" quick fix does. The analysis is
//! deliberately shape-based: literals and the common collection builders are
//! classified, and anything unrecognized falls back to `Any` rather than
//! guessing.

/// Infer the type of a Kotlin initializer expression.
///
/// Collections are handled before literals so `listOf(...)` is not mistaken
/// for a plain call, and unknown shapes degrade to `Any`.
pub fn infer(initializer: &str) -> String {
    let init = initializer.trim();
    if init.is_empty() {
        return "Any".to_string();
    }

    if let Some(generic) = generic_of(init) {
        return generic;
    }
    if let Some((name, args)) = call_parts(init) {
        if name == "mutableListOf" {
            return format!("MutableList<{}>", first_element_type(args));
        }
    }

    literal_type(init).unwrap_or_else(|| "Any".to_string())
}

/// Materialize the generic type of a collection factory call.
///
/// Only calls whose element type is knowable from their arguments are
/// answered; anything else is `None` so callers can fall back to [`infer`].
pub fn generic_of(call: &str) -> Option<String> {
    let (name, args) = call_parts(call)?;
    match name {
        "listOf" => Some(format!("List<{}>", first_element_type(args))),
        "mapOf" => Some(map_type(args)),
        _ => None,
    }
}

/// Insert an explicit type into a property declaration.
///
/// `val name = 42` becomes `val name: Int = 42`, preserving any modifiers
/// (`private`, annotations, ...) that precede the name. `None` means the
/// declaration already has a type or has nothing to infer from.
pub fn add_type(declaration: &str) -> Option<String> {
    let eq = initializer_eq(declaration)?;
    let left = declaration[..eq].trim_end();
    let initializer = declaration[eq + 1..].trim();
    if initializer.is_empty() {
        return None;
    }

    // A `:` on the left means the type is already explicit; a second one would
    // not compile, so leave the declaration alone.
    if left.contains(':') {
        return None;
    }

    // The property name is the last token before `=`; everything before it is
    // modifiers and keywords, which are copied back verbatim.
    let (prefix, name) = match left.char_indices().rev().find(|(_, c)| c.is_whitespace()) {
        Some((i, c)) => (&left[..i], &left[i + c.len_utf8()..]),
        None => ("", left),
    };
    if name.is_empty() {
        return None;
    }

    let ty = infer(initializer);
    let prefix = prefix.trim_end();
    if prefix.is_empty() {
        Some(format!("{}: {} = {}", name, ty, initializer))
    } else {
        Some(format!("{} {}: {} = {}", prefix, name, ty, initializer))
    }
}

/// Whether a declaration line is visible outside its module.
pub fn is_public(line: &str) -> bool {
    const HIDDEN: [&str; 3] = ["private", "protected", "internal"];
    // Split into words so `privateKey` is public while `private val` is not.
    !line
        .split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .any(|word| HIDDEN.contains(&word))
}

/// Describe the type that was added between two versions of a declaration.
///
/// Returns an empty string when nothing changed, so callers can skip logging.
pub fn summary(before: &str, after: &str) -> String {
    let after = after.trim();
    if after.is_empty() || before.trim() == after {
        return String::new();
    }

    // Drop the initializer: the interesting part is the declaration with its
    // newly materialized type.
    let declaration = match initializer_eq(after) {
        Some(eq) => after[..eq].trim_end(),
        None => after,
    };
    if declaration.is_empty() {
        return String::new();
    }
    format!("{} added", declaration)
}

/// Classify a literal initializer, if it is one.
fn literal_type(value: &str) -> Option<String> {
    if value.len() >= 2 && value.starts_with('"') && value.ends_with('"') {
        return Some("String".to_string());
    }
    match value {
        "true" | "false" => return Some("Boolean".to_string()),
        _ => {}
    }

    // Kotlin allows `_` as a digit separator; strip it before parsing.
    let cleaned = value.replace('_', "");
    if cleaned.parse::<i64>().is_ok() {
        return Some("Int".to_string());
    }
    if cleaned.parse::<f64>().is_ok() {
        return Some("Double".to_string());
    }
    None
}

/// Split `name(args)` into its callee and argument text.
///
/// The closing paren must match the first opening one and end the input, so
/// `listOf(1) + listOf(2)` is rejected instead of being half-parsed.
fn call_parts(call: &str) -> Option<(&str, &str)> {
    let call = call.trim();
    let open = call.find('(')?;
    let name = call[..open].trim();
    if name.is_empty() {
        return None;
    }

    let mut depth = 0i32;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for (i, ch) in call[open..].char_indices() {
        if let Some(q) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == q {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' => quote = Some(ch),
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    let end = open + i;
                    if end != call.len() - 1 {
                        return None;
                    }
                    return Some((name, &call[open + 1..end]));
                }
            }
            _ => {}
        }
    }
    None
}

/// Type of the first element of a comma-separated argument list.
fn first_element_type(args: &str) -> String {
    let first = split_top_level(args, ',')
        .into_iter()
        .next()
        .unwrap_or("")
        .trim();
    if first.is_empty() {
        "Any".to_string()
    } else {
        infer(first)
    }
}

/// Build `Map<K, V>` from the first entry of a `mapOf(...)` argument list.
fn map_type(args: &str) -> String {
    let entry = split_top_level(args, ',')
        .into_iter()
        .next()
        .unwrap_or("")
        .trim();
    match split_pair(entry) {
        Some((key, value)) => format!("Map<{}, {}>", infer(key), infer(value)),
        // `mapOf()` or an entry we cannot split: keep the shape but admit
        // ignorance about the element types.
        None => "Map<Any, Any>".to_string(),
    }
}

/// Split on `separator`, ignoring separators inside quotes or brackets.
fn split_top_level(text: &str, separator: char) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0i32;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut start = 0;

    for (i, ch) in text.char_indices() {
        if let Some(q) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == q {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' => quote = Some(ch),
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            _ if ch == separator && depth == 0 => {
                parts.push(&text[start..i]);
                start = i + ch.len_utf8();
            }
            _ => {}
        }
    }
    parts.push(&text[start..]);
    parts
}

/// Split a `key to value` pair at the first top-level `to` word.
fn split_pair(entry: &str) -> Option<(&str, &str)> {
    let mut depth = 0i32;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut i = 0;

    while i < entry.len() {
        let ch = entry[i..].chars().next()?;
        if let Some(q) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == q {
                quote = None;
            }
            i += ch.len_utf8();
            continue;
        }
        match ch {
            '"' | '\'' => {
                quote = Some(ch);
                i += ch.len_utf8();
            }
            '(' | '[' | '{' => {
                depth += 1;
                i += ch.len_utf8();
            }
            ')' | ']' | '}' => {
                depth -= 1;
                i += ch.len_utf8();
            }
            c if c.is_alphanumeric() || c == '_' => {
                let start = i;
                while i < entry.len() {
                    let Some(c) = entry[i..].chars().next() else {
                        break;
                    };
                    if c.is_alphanumeric() || c == '_' {
                        i += c.len_utf8();
                    } else {
                        break;
                    }
                }
                // `to` is Kotlin's infix pair builder; only a whole word at the
                // top level separates the key from the value.
                if depth == 0 && &entry[start..i] == "to" {
                    let key = entry[..start].trim();
                    let value = entry[i..].trim();
                    if key.is_empty() || value.is_empty() {
                        return None;
                    }
                    return Some((key, value));
                }
            }
            _ => i += ch.len_utf8(),
        }
    }
    None
}

/// Byte offset of the assignment `=`, skipping comparisons and arrows.
fn initializer_eq(declaration: &str) -> Option<usize> {
    let mut depth = 0i32;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut prev = ' ';

    for (i, ch) in declaration.char_indices() {
        if let Some(q) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == q {
                quote = None;
            }
            prev = ch;
            continue;
        }
        match ch {
            '"' | '\'' => quote = Some(ch),
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            '=' if depth == 0 => {
                let next = declaration[i + 1..].chars().next().unwrap_or(' ');
                // `==`, `!=`, `<=`, `>=` and `=>` are operators, not the start
                // of an initializer.
                if !matches!(prev, '=' | '!' | '<' | '>') && !matches!(next, '=' | '>') {
                    return Some(i);
                }
            }
            _ => {}
        }
        prev = ch;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn infers_string_literal() {
        assert_eq!(infer("\"hello\""), "String");
    }

    #[test]
    fn infers_integer_literal() {
        assert_eq!(infer("42"), "Int");
        assert_eq!(infer("-7"), "Int");
    }

    #[test]
    fn infers_decimal_literal() {
        assert_eq!(infer("3.14"), "Double");
    }

    #[test]
    fn infers_boolean_literal() {
        assert_eq!(infer("true"), "Boolean");
        assert_eq!(infer("false"), "Boolean");
    }

    #[test]
    fn infers_list_from_first_element() {
        assert_eq!(infer("listOf(1, 2)"), "List<Int>");
        assert_eq!(infer("listOf(\"a\")"), "List<String>");
    }

    #[test]
    fn infers_map_from_first_pair() {
        assert_eq!(infer("mapOf(1 to \"a\")"), "Map<Int, String>");
    }

    #[test]
    fn infers_mutable_list() {
        assert_eq!(infer("mutableListOf(2.5)"), "MutableList<Double>");
    }

    #[test]
    fn infers_unknown_initializer_as_any() {
        assert_eq!(infer("compute()"), "Any");
    }

    #[test]
    fn infers_empty_initializer_as_any() {
        assert_eq!(infer(""), "Any");
        assert_eq!(infer("   "), "Any");
    }

    #[test]
    fn materializes_list_generic() {
        assert_eq!(
            generic_of("listOf(\"a\", \"b\")"),
            Some("List<String>".to_string())
        );
    }

    #[test]
    fn materializes_map_generic() {
        assert_eq!(
            generic_of("mapOf(1 to \"a\")"),
            Some("Map<Int, String>".to_string())
        );
    }

    #[test]
    fn unknown_call_has_no_generic() {
        assert_eq!(generic_of("setOf(1)"), None);
        assert_eq!(generic_of("not a call"), None);
    }

    #[test]
    fn adds_explicit_type() {
        assert_eq!(
            add_type("val name = 42"),
            Some("val name: Int = 42".to_string())
        );
    }

    #[test]
    fn add_type_keeps_modifiers() {
        assert_eq!(
            add_type("private val name = 1"),
            Some("private val name: Int = 1".to_string())
        );
        assert_eq!(
            add_type("internal var count = listOf(1)"),
            Some("internal var count: List<Int> = listOf(1)".to_string())
        );
    }

    #[test]
    fn add_type_refuses_when_type_present() {
        assert_eq!(add_type("val name: Int = 42"), None);
    }

    #[test]
    fn add_type_refuses_without_initializer() {
        assert_eq!(add_type("val name"), None);
        assert_eq!(add_type("val name ="), None);
    }

    #[test]
    fn public_without_visibility_modifier() {
        assert!(is_public("val name = 1"));
        assert!(is_public("public fun run() {}"));
        assert!(is_public(""));
    }

    #[test]
    fn not_public_with_restricted_visibility() {
        assert!(!is_public("private val name = 1"));
        assert!(!is_public("protected open fun run() {}"));
        assert!(!is_public("internal class Helper"));
    }

    #[test]
    fn summarizes_added_type() {
        assert_eq!(
            summary("val name = 42", "val name: Int = 42"),
            "val name: Int added"
        );
    }

    #[test]
    fn summary_of_empty_inputs_is_empty() {
        assert_eq!(summary("", ""), "");
        assert_eq!(summary("val name = 42", "val name = 42"), "");
    }
}
