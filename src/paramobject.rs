//! Introduce Parameter Object: group related arguments into one type.
//!
//! Android Studio's Introduce Parameter Object refactoring takes parameters
//! that travel together, declares a small data class for them, and rewrites the
//! declaration plus every call. This module keeps the text half: parse Kotlin
//! (`name: Type`) and Java (`Type name`) signatures, choose the trailing
//! parameters to group, render the data class, and rewrite signatures and calls
//! consistently.

/// One parameter: its source name and declared type (generics kept verbatim).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Param {
    pub name: String,
    pub ty: String,
}

/// Object name used by [`summary`], which has no class-name argument.
const SUMMARY_OBJECT: &str = "FooParams";

/// Split `text` on top-level commas.
///
/// A comma inside `<...>` generics, `(...)` function types, `[...]` arrays or a
/// string literal belongs to one parameter, so `Map<String, Int>` and
/// `(Int, String) -> Unit` stay whole.
fn split_top_level(text: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut angle = 0usize;
    let mut paren = 0usize;
    let mut bracket = 0usize;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut previous = '\0';

    for ch in text.chars() {
        if let Some(q) = quote {
            current.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == q {
                quote = None;
            }
            previous = ch;
            continue;
        }
        match ch {
            '"' | '\'' => {
                quote = Some(ch);
                current.push(ch);
            }
            '<' => {
                angle += 1;
                current.push(ch);
            }
            '>' => {
                // `->` is an arrow in a function type, not a generic close.
                if previous != '-' {
                    angle = angle.saturating_sub(1);
                }
                current.push(ch);
            }
            '(' => {
                paren += 1;
                current.push(ch);
            }
            ')' => {
                paren = paren.saturating_sub(1);
                current.push(ch);
            }
            '[' => {
                bracket += 1;
                current.push(ch);
            }
            ']' => {
                bracket = bracket.saturating_sub(1);
                current.push(ch);
            }
            ',' if angle == 0 && paren == 0 && bracket == 0 => {
                parts.push(current.trim().to_string());
                current.clear();
            }
            _ => current.push(ch),
        }
        previous = ch;
    }
    parts.push(current.trim().to_string());
    parts
}

/// Byte index of the first `target` outside generics, parentheses, brackets
/// and string literals.
fn find_top_level(text: &str, target: char) -> Option<usize> {
    let mut angle = 0usize;
    let mut paren = 0usize;
    let mut bracket = 0usize;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut previous = '\0';

    for (index, ch) in text.char_indices() {
        if let Some(q) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == q {
                quote = None;
            }
            previous = ch;
            continue;
        }
        if ch == target && angle == 0 && paren == 0 && bracket == 0 {
            return Some(index);
        }
        match ch {
            '"' | '\'' => quote = Some(ch),
            '<' => angle += 1,
            '>' => {
                if previous != '-' {
                    angle = angle.saturating_sub(1);
                }
            }
            '(' => paren += 1,
            ')' => paren = paren.saturating_sub(1),
            '[' => bracket += 1,
            ']' => bracket = bracket.saturating_sub(1),
            _ => {}
        }
        previous = ch;
    }
    None
}

/// Byte index of the `)` matching the `(` at `open`, skipping string literals.
fn matching_paren(text: &str, open: usize) -> Option<usize> {
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut escaped = false;

    for (offset, ch) in text[open..].char_indices() {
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
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(open + offset);
                }
            }
            _ => {}
        }
    }
    None
}

/// The identifier immediately before the parameter list.
///
/// `fun foo(` and `void foo(` both end in the method name; a generic method
/// (`foo<T>(`) and an extension receiver (`String.foo(`) keep only `foo`.
fn function_name(prefix: &str) -> Option<String> {
    let word = prefix.split_whitespace().next_back()?;
    let word = word.split('<').next().unwrap_or(word);
    let word = word.rsplit('.').next().unwrap_or(word);
    if word.is_empty()
        || !word
            .chars()
            .all(|ch| ch.is_alphanumeric() || ch == '_' || ch == '$')
    {
        return None;
    }
    Some(word.to_string())
}

/// The declared name before a Kotlin `:`.
///
/// Modifiers and annotations (`val`, `vararg`, `@Inject`) may precede the name,
/// so the last word is the parameter itself.
fn kotlin_param_name(text: &str) -> Option<String> {
    let name = text.split_whitespace().next_back()?.trim();
    if name.is_empty() {
        None
    } else {
        Some(name.to_string())
    }
}

/// Parse one parameter, Kotlin `name: Type` or Java `Type name`.
///
/// A Kotlin default after a top-level `=` is dropped: it belongs to the
/// declaration, not to the parameter's type.
fn parse_param(text: &str) -> Option<Param> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    if let Some(colon) = find_top_level(text, ':') {
        let name = kotlin_param_name(&text[..colon])?;
        let rest = &text[colon + 1..];
        let ty = match find_top_level(rest, '=') {
            Some(equals) => rest[..equals].trim(),
            None => rest.trim(),
        };
        if ty.is_empty() {
            return None;
        }
        return Some(Param {
            name,
            ty: ty.to_string(),
        });
    }
    // Java: the last word is the name, so `Map<String, Integer> map` keeps its
    // generic type intact.
    let mut words = text.rsplitn(2, char::is_whitespace);
    let name = words.next()?.trim();
    let ty = words.next()?.trim();
    if name.is_empty() || ty.is_empty() {
        return None;
    }
    Some(Param {
        name: name.to_string(),
        ty: ty.to_string(),
    })
}

/// Parameter name from one raw parameter text, if it parses.
fn param_name(text: &str) -> Option<String> {
    parse_param(text).map(|param| param.name)
}

/// Parse `fun foo(a: Int, b: String)` or `void foo(int a, String b)`.
///
/// Returns the method name and its parameters; `None` when the parentheses are
/// unbalanced or a parameter is not valid in either grammar.
pub fn parse_signature(line: &str) -> Option<(String, Vec<Param>)> {
    let open = find_top_level(line, '(')?;
    let close = matching_paren(line, open)?;
    let name = function_name(&line[..open])?;
    let mut params = Vec::new();
    for part in split_top_level(&line[open + 1..close]) {
        let part = part.trim();
        // Trailing commas are legal in Kotlin parameter lists.
        if part.is_empty() {
            continue;
        }
        params.push(parse_param(part)?);
    }
    Some((name, params))
}

/// Split off the last `count` parameters as the object's fields.
///
/// Returns `(fields, remaining)`. Zero fields is not a parameter object and a
/// count beyond the list has no meaning, so both are `None`.
pub fn group(params: &[Param], count: usize) -> Option<(Vec<Param>, Vec<Param>)> {
    if count == 0 || count > params.len() {
        return None;
    }
    let split = params.len() - count;
    Some((params[split..].to_vec(), params[..split].to_vec()))
}

/// Render the parameter object as a Kotlin data class.
pub fn data_class(name: &str, fields: &[Param]) -> String {
    let fields: Vec<String> = fields
        .iter()
        .map(|field| format!("val {}: {}", field.name, field.ty))
        .collect();
    format!("data class {name}({})", fields.join(", "))
}

/// Replace the grouped parameters in a declaration with `params: <Object>`.
///
/// Parameters are matched by name and untouched ones keep their original
/// spelling, so a Java declaration stays Java. `None` when any grouped name is
/// absent from the signature.
pub fn rewrite_signature(line: &str, object: &str, grouped: &[Param]) -> Option<String> {
    let open = find_top_level(line, '(')?;
    let close = matching_paren(line, open)?;
    if grouped.is_empty() {
        return Some(line.to_string());
    }
    let mut found = vec![false; grouped.len()];
    let mut rewritten: Vec<String> = Vec::new();
    let mut inserted = false;
    for part in split_top_level(&line[open + 1..close]) {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let index = param_name(part)
            .and_then(|name| grouped.iter().position(|param| param.name == name));
        match index {
            Some(index) => {
                found[index] = true;
                // Keep the replacement where the first grouped parameter was.
                if !inserted {
                    rewritten.push(format!("params: {object}"));
                    inserted = true;
                }
            }
            None => rewritten.push(part.to_string()),
        }
    }
    if found.iter().any(|seen| !seen) {
        return None;
    }
    Some(format!(
        "{}{}{}",
        &line[..open + 1],
        rewritten.join(", "),
        &line[close..]
    ))
}

/// Split a named argument (`a = 1`) into its name and value.
///
/// Comparisons (`==`, `<=`) and compound assignments (`+=`) also contain `=`,
/// so the character before it and the text after it decide.
fn named_arg(arg: &str) -> Option<(&str, &str)> {
    let equals = find_top_level(arg, '=')?;
    let before = arg[..equals].trim_end();
    let after = &arg[equals + 1..];
    if after.trim_start().starts_with('=') {
        return None;
    }
    let previous = before.chars().next_back()?;
    if matches!(
        previous,
        '=' | '!' | '<' | '>' | '+' | '-' | '*' | '/' | '%' | '&' | '|' | '^'
    ) {
        return None;
    }
    let name = before.trim();
    if name.is_empty()
        || !name
            .chars()
            .all(|ch| ch.is_alphanumeric() || ch == '_' || ch == '$')
    {
        return None;
    }
    Some((name, after.trim()))
}

/// Wrap the grouped arguments of a call in the parameter object.
///
/// Positional arguments are matched through `all_params`; named arguments are
/// matched by name and keep their `name =` spelling inside the object. The
/// object replaces the first grouped argument, so untouched arguments keep
/// their order. `None` when any grouped argument is missing from the call.
pub fn rewrite_call(
    call: &str,
    object: &str,
    grouped: &[Param],
    all_params: &[Param],
) -> Option<String> {
    let open = find_top_level(call, '(')?;
    let close = matching_paren(call, open)?;
    if grouped.is_empty() {
        return Some(call.to_string());
    }
    let mut found = vec![false; grouped.len()];
    let mut outer: Vec<String> = Vec::new();
    let mut object_args: Vec<String> = Vec::new();
    let mut object_at: Option<usize> = None;
    let mut position = 0usize;

    for arg in split_top_level(&call[open + 1..close]) {
        let arg = arg.trim();
        if arg.is_empty() {
            continue;
        }
        let name = match named_arg(arg) {
            Some((name, _)) => Some(name.to_string()),
            None => {
                let name = all_params.get(position).map(|param| param.name.clone());
                // Only positional arguments consume a parameter slot.
                position += 1;
                name
            }
        };
        let index = name
            .as_deref()
            .and_then(|name| grouped.iter().position(|param| param.name == name));
        match index {
            Some(index) => {
                found[index] = true;
                if object_at.is_none() {
                    object_at = Some(outer.len());
                    outer.push(String::new());
                }
                object_args.push(arg.to_string());
            }
            None => outer.push(arg.to_string()),
        }
    }

    if found.iter().any(|seen| !seen) {
        return None;
    }
    if let Some(index) = object_at {
        outer[index] = format!("{object}({})", object_args.join(", "));
    }
    Some(format!(
        "{}{}{}",
        &call[..open + 1],
        outer.join(", "),
        &call[close..]
    ))
}

/// One-line view of the object: `FooParams(a: Int, b: String)`.
pub fn summary(fields: &[Param]) -> String {
    let fields: Vec<String> = fields
        .iter()
        .map(|field| format!("{}: {}", field.name, field.ty))
        .collect();
    format!("{SUMMARY_OBJECT}({})", fields.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn param(name: &str, ty: &str) -> Param {
        Param {
            name: name.to_string(),
            ty: ty.to_string(),
        }
    }

    fn three() -> Vec<Param> {
        vec![param("a", "Int"), param("b", "String"), param("c", "Int")]
    }

    #[test]
    fn parses_a_kotlin_signature() {
        let (name, params) =
            parse_signature("fun foo(a: Int, b: String, c: Int)").expect("signature");
        assert_eq!(name, "foo");
        assert_eq!(
            params,
            vec![param("a", "Int"), param("b", "String"), param("c", "Int")]
        );
    }

    #[test]
    fn parses_a_java_signature() {
        let (name, params) =
            parse_signature("public void foo(int a, String b)").expect("signature");
        assert_eq!(name, "foo");
        assert_eq!(params, vec![param("a", "int"), param("b", "String")]);
    }

    #[test]
    fn invalid_signatures_are_none() {
        assert_eq!(parse_signature("not a signature"), None);
        assert_eq!(parse_signature("fun foo(a: Int"), None);
        assert_eq!(parse_signature("void foo(int)"), None);
    }

    #[test]
    fn groups_the_last_two_parameters() {
        let all = three();
        let (fields, rest) = group(&all, 2).expect("group");
        assert_eq!(fields, vec![param("b", "String"), param("c", "Int")]);
        assert_eq!(rest, vec![param("a", "Int")]);
    }

    #[test]
    fn grouping_zero_is_none() {
        assert_eq!(group(&three(), 0), None);
    }

    #[test]
    fn grouping_more_than_the_list_is_none() {
        assert_eq!(group(&three(), 4), None);
    }

    #[test]
    fn renders_a_data_class() {
        let fields = vec![param("a", "Int"), param("b", "String")];
        assert_eq!(
            data_class("FooParams", &fields),
            "data class FooParams(val a: Int, val b: String)"
        );
    }

    #[test]
    fn rewrites_a_signature() {
        let all = three();
        let (grouped, _) = group(&all, 2).expect("group");
        assert_eq!(
            rewrite_signature("fun foo(a: Int, b: String, c: Int)", "FooParams", &grouped),
            Some("fun foo(a: Int, params: FooParams)".to_string())
        );
    }

    #[test]
    fn rewriting_a_signature_with_a_missing_parameter_is_none() {
        let all = three();
        let (grouped, _) = group(&all, 2).expect("group");
        assert_eq!(
            rewrite_signature("fun foo(a: Int)", "FooParams", &grouped),
            None
        );
    }

    #[test]
    fn rewrites_a_positional_call() {
        let all = three();
        let grouped = vec![param("a", "Int"), param("b", "String")];
        assert_eq!(
            rewrite_call("foo(1, \"x\", 2)", "FooParams", &grouped, &all),
            Some("foo(FooParams(1, \"x\"), 2)".to_string())
        );
    }

    #[test]
    fn rewrites_a_named_call() {
        let all = three();
        let grouped = vec![param("a", "Int"), param("b", "String")];
        assert_eq!(
            rewrite_call("foo(a = 1, b = \"x\", c = 2)", "FooParams", &grouped, &all),
            Some("foo(FooParams(a = 1, b = \"x\"), c = 2)".to_string())
        );
    }

    #[test]
    fn rewriting_a_call_with_a_missing_argument_is_none() {
        let all = three();
        let (grouped, _) = group(&all, 2).expect("group");
        assert_eq!(
            rewrite_call("foo(1, 2)", "FooParams", &grouped, &all),
            None
        );
    }

    #[test]
    fn summarizes_the_object_fields() {
        let fields = vec![param("a", "Int"), param("b", "String")];
        assert_eq!(summary(&fields), "FooParams(a: Int, b: String)");
    }
}
