//! Next/previous method navigation for the editor.
//!
//! "Navigate to next method" moves between sibling method declarations of a
//! class. The hard part is deciding which `fun`/`void` lines are siblings: a
//! local function inside a method body, or a helper declared inside a lambda,
//! is not a sibling and must be skipped.
//!
//! The scanner keeps a stack of brace contexts instead of a plain depth
//! counter. Every `{` is classified as function-like (method body, lambda) or
//! structural (class, object, interface). A declaration counts only when no
//! enclosing context is function-like, so nested locals fall out naturally.
//! Lines are 1-based, matching the editor gutter.

/// Keywords that mark a brace as a type body rather than a function body.
const TYPE_KEYWORDS: &[&str] = &["class", "interface", "object"];

/// Kotlin/JVM modifiers that may precede a declaration.
const MODIFIERS: &[&str] = &[
    "public",
    "private",
    "protected",
    "internal",
    "static",
    "final",
    "abstract",
    "override",
    "open",
    "suspend",
    "inline",
    "tailrec",
    "operator",
    "infix",
    "external",
    "expect",
    "actual",
    "sealed",
    "synchronized",
    "native",
    "default",
    "strictfp",
    "data",
    "inner",
    "enum",
    "annotation",
];

/// Scope functions whose trailing brace always opens a lambda.
const SCOPE_FUNCTIONS: &[&str] = &[
    "run",
    "let",
    "apply",
    "also",
    "with",
    "use",
    "repeat",
    "forEach",
    "map",
    "filter",
    "flatMap",
    "fold",
    "onEach",
    "takeIf",
    "takeUnless",
    "any",
    "all",
    "none",
    "sortedBy",
    "groupBy",
    "sumOf",
    "firstOrNull",
    "lastOrNull",
];

/// Words that introduce a block rather than a call with a trailing lambda.
const CONTROL_KEYWORDS: &[&str] = &[
    "if", "else", "for", "while", "when", "try", "catch", "finally", "do", "switch", "case",
];

/// Where the line scanner is inside multi-line comments and raw strings.
#[derive(Clone, Copy)]
enum ScanState {
    Normal,
    BlockComment,
    RawString,
}

/// Strip comments and string contents so braces there never affect depth.
///
/// The state carries across lines because block comments and Kotlin raw
/// strings may span many lines.
fn clean_line(line: &str, state: &mut ScanState) -> String {
    let chars: Vec<char> = line.chars().collect();
    let mut out = String::new();
    let mut index = 0;
    while index < chars.len() {
        match state {
            ScanState::BlockComment => {
                if chars[index] == '*' && chars.get(index + 1) == Some(&'/') {
                    *state = ScanState::Normal;
                    index += 2;
                } else {
                    index += 1;
                }
            }
            ScanState::RawString => {
                if chars[index] == '"'
                    && chars.get(index + 1) == Some(&'"')
                    && chars.get(index + 2) == Some(&'"')
                {
                    *state = ScanState::Normal;
                    index += 3;
                } else {
                    index += 1;
                }
            }
            ScanState::Normal => {
                let ch = chars[index];
                if ch == '/' && chars.get(index + 1) == Some(&'/') {
                    break;
                } else if ch == '/' && chars.get(index + 1) == Some(&'*') {
                    *state = ScanState::BlockComment;
                    index += 2;
                } else if ch == '"'
                    && chars.get(index + 1) == Some(&'"')
                    && chars.get(index + 2) == Some(&'"')
                {
                    *state = ScanState::RawString;
                    out.push(' ');
                    index += 3;
                } else if ch == '"' {
                    out.push(' ');
                    index += 1;
                    while index < chars.len() {
                        if chars[index] == '\\' {
                            index += 2;
                        } else if chars[index] == '"' {
                            index += 1;
                            break;
                        } else {
                            index += 1;
                        }
                    }
                } else if ch == '\'' {
                    out.push(' ');
                    index += 1;
                    while index < chars.len() {
                        if chars[index] == '\\' {
                            index += 2;
                        } else if chars[index] == '\'' {
                            index += 1;
                            break;
                        } else {
                            index += 1;
                        }
                    }
                } else {
                    out.push(ch);
                    index += 1;
                }
            }
        }
    }
    out
}

/// Whether the text declares a class, object or interface body.
fn declares_type(text: &str) -> bool {
    text.split_whitespace()
        .any(|token| TYPE_KEYWORDS.contains(&token))
}

/// Whether the token is a declaration modifier.
fn is_modifier(token: &str) -> bool {
    MODIFIERS.contains(&token)
}

/// Whether the token is a plain identifier (method name).
fn is_identifier(token: &str) -> bool {
    let mut chars = token.chars();
    match chars.next() {
        Some(first) if first.is_alphabetic() || first == '_' => {}
        _ => return false,
    }
    chars.all(|c| c.is_alphanumeric() || c == '_' || c == '$')
}

/// Whether the token can be part of a Java type (`List<String>[]`).
fn is_type_token(token: &str) -> bool {
    !token.is_empty()
        && token
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '<' | '>' | ',' | '.' | '[' | ']' | '?'))
}

/// Whether the token looks like a return type on its own.
fn is_type_name(token: &str) -> bool {
    matches!(
        token,
        "void" | "int" | "long" | "short" | "byte" | "char" | "boolean" | "float" | "double"
    ) || token
        .chars()
        .next()
        .map_or(false, |c| c.is_uppercase())
}

/// Kotlin declaration: optional modifiers, `fun`, a name and `(`.
fn kotlin_method_name(line: &str) -> Option<String> {
    let tokens: Vec<&str> = line.split_whitespace().collect();
    let fun_at = tokens.iter().position(|&token| token == "fun")?;
    // `return fun(...)` is an expression, not a declaration: only modifiers
    // may stand before the `fun` keyword.
    if !tokens[..fun_at].iter().all(|&token| is_modifier(token)) {
        return None;
    }
    let rest = tokens[fun_at + 1..].join(" ");
    let open = rest.find('(')?;
    let head = rest[..open].trim();
    // Handles `x(`, `<T> x(` and receiver forms such as `List<Int>.sum(`.
    let name = head
        .rsplit(|c: char| c == '.' || c == '>' || c.is_whitespace())
        .next()?;
    if is_identifier(name) {
        Some(name.to_string())
    } else {
        None
    }
}

/// Java declaration: optional modifiers, a return type, a name and `(`.
fn java_method_name(line: &str) -> Option<String> {
    let open = line.find('(')?;
    let head = line[..open].trim();
    let tokens: Vec<&str> = head.split_whitespace().collect();
    // A declaration needs at least a return type and a name.
    if tokens.len() < 2 {
        return None;
    }
    let name = tokens[tokens.len() - 1];
    if !is_identifier(name) {
        return None;
    }
    let before = &tokens[..tokens.len() - 1];
    // `int x = compute(` is an expression; operators disqualify the line.
    if before
        .iter()
        .any(|token| !is_modifier(token) && !is_type_token(token))
    {
        return None;
    }
    // Without a modifier the first token must look like a type (`void`,
    // `String`, `Foo`) so plain calls such as `return foo(` are rejected.
    let declared = before.iter().any(|token| is_modifier(token)) || is_type_name(tokens[0]);
    if declared {
        Some(name.to_string())
    } else {
        None
    }
}

/// Name of the method declared on this line, if any.
fn method_name(line: &str) -> Option<String> {
    kotlin_method_name(line).or_else(|| java_method_name(line))
}

/// Whether text just before a `{` opens a lambda body.
fn opens_lambda(segment: &str) -> bool {
    let trimmed = segment.trim();
    if trimmed.is_empty() || declares_type(trimmed) {
        return false;
    }
    if trimmed.ends_with('=') || trimmed.ends_with("->") {
        return true;
    }
    let last = trimmed.split_whitespace().last().unwrap_or("");
    if SCOPE_FUNCTIONS.contains(&last) {
        return true;
    }
    if last.ends_with(')') {
        // `foo(a) {` is a trailing lambda; `if (x) {` is a plain block.
        let first = trimmed.split_whitespace().next().unwrap_or("");
        return !CONTROL_KEYWORDS.contains(&first);
    }
    // `list.forEach {` and similar member calls.
    trimmed.contains('.')
        && !trimmed.contains("class")
        && !trimmed.contains("object")
        && !trimmed.contains("interface")
}

/// Line-level lambda heuristic.
pub fn is_lambda(line: &str) -> bool {
    let mut state = ScanState::Normal;
    let cleaned = clean_line(line, &mut state);
    let trimmed = cleaned.trim();
    if trimmed.is_empty() || declares_type(trimmed) || method_name(trimmed).is_some() {
        return false;
    }
    // `{ item -> item }`: an arrow inside the braces.
    if let Some(open) = trimmed.find('{') {
        if trimmed[open + 1..].contains("->") {
            return true;
        }
    }
    if trimmed.ends_with("= {") {
        return true;
    }
    match trimmed.strip_suffix('{') {
        Some(head) => opens_lambda(head.trim_end()),
        None => false,
    }
}

/// All class-level method declarations with their 1-based line numbers.
///
/// Methods nested inside other functions or lambdas are skipped, so the
/// result is the list of siblings the navigation action moves between.
pub fn methods(text: &str) -> Vec<(usize, String)> {
    let mut found = Vec::new();
    // true marks a function-like brace (method body, lambda, init block).
    let mut stack: Vec<bool> = Vec::new();
    let mut scan = ScanState::Normal;
    // Set when a signature spans lines, so the body brace opened later is
    // still recognised as a function context.
    let mut pending_body = false;

    for (index, raw) in text.lines().enumerate() {
        let line_no = index + 1;
        let cleaned = clean_line(raw, &mut scan);
        let inside_function = stack.iter().any(|&function| function);

        if !inside_function && !declares_type(cleaned.trim()) {
            if let Some(name) = method_name(cleaned.trim()) {
                found.push((line_no, name));
                pending_body = !cleaned.contains('{') && !cleaned.contains('=');
            }
        }

        for (offset, ch) in cleaned.char_indices() {
            match ch {
                '{' => {
                    // Only the text since the previous brace describes this one.
                    let segment = cleaned[..offset].rsplit('{').next().unwrap_or("");
                    let is_type = declares_type(segment);
                    if is_type {
                        // A type body always wins over a stale pending signature.
                        pending_body = false;
                    }
                    let function_body = if pending_body {
                        pending_body = false;
                        true
                    } else if is_type {
                        false
                    } else {
                        method_name(segment.trim()).is_some() || opens_lambda(segment)
                    };
                    stack.push(function_body);
                }
                '}' => {
                    stack.pop();
                }
                _ => {}
            }
        }
    }
    found
}

/// First method after `line`, wrapping to the first method.
pub fn next(text: &str, line: usize) -> Option<(usize, String)> {
    let all = methods(text);
    all.iter()
        .find(|entry| entry.0 > line)
        .cloned()
        .or_else(|| all.first().cloned())
}

/// Last method before `line`, wrapping to the last method.
pub fn previous(text: &str, line: usize) -> Option<(usize, String)> {
    let all = methods(text);
    all.iter()
        .rev()
        .find(|entry| entry.0 < line)
        .cloned()
        .or_else(|| all.last().cloned())
}

/// Brace depth at the start of the 1-based `line`.
///
/// Returns 0 for line 0 or a line past the end of the text. Depth at the
/// start (rather than after the line) is what nesting checks need.
pub fn declaration_depth(text: &str, line: usize) -> usize {
    if line == 0 {
        return 0;
    }
    let mut depth = 0usize;
    let mut scan = ScanState::Normal;
    for (index, raw) in text.lines().enumerate() {
        if index + 1 == line {
            return depth;
        }
        let cleaned = clean_line(raw, &mut scan);
        for ch in cleaned.chars() {
            match ch {
                '{' => depth += 1,
                '}' => depth = depth.saturating_sub(1),
                _ => {}
            }
        }
    }
    0
}

/// One-line description such as `4 method(s): onCreate, onResume, ...`.
pub fn summary(methods: &[(usize, String)]) -> String {
    if methods.is_empty() {
        return "0 method(s)".to_string();
    }
    let names: Vec<&str> = methods.iter().map(|(_, name)| name.as_str()).collect();
    format!("{} method(s): {}", methods.len(), names.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: &str = "\
class Screen {
    fun onCreate() {
        fun localHelper() {
        }
    }

    override fun onResume() {
        list.forEach {
            fun insideLambda() {
            }
        }
    }

    public void onPause() {
    }
}
";

    #[test]
    fn two_class_methods_are_found() {
        let text = "class A {\n    fun first() {\n    }\n\n    fun second() {\n    }\n}\n";
        assert_eq!(
            methods(text),
            vec![(2, "first".to_string()), (5, "second".to_string())]
        );
    }

    #[test]
    fn nested_local_function_is_skipped() {
        let text = "class A {\n    fun outer() {\n        fun inner() {\n        }\n    }\n}\n";
        assert_eq!(methods(text), vec![(2, "outer".to_string())]);
    }

    #[test]
    fn lambda_body_is_skipped() {
        let text = "\
class A {
    val callback = list.forEach {
        fun hidden() {
        }
    }

    fun visible() {
    }
}
";
        assert_eq!(methods(text), vec![(7, "visible".to_string())]);
    }

    #[test]
    fn override_fun_is_counted() {
        let text = "class A {\n    override fun onResume() {\n    }\n}\n";
        assert_eq!(methods(text), vec![(2, "onResume".to_string())]);
    }

    #[test]
    fn sample_lists_class_level_methods_in_order() {
        assert_eq!(
            methods(SCREEN),
            vec![
                (2, "onCreate".to_string()),
                (7, "onResume".to_string()),
                (14, "onPause".to_string()),
            ]
        );
    }

    #[test]
    fn next_from_a_line_returns_the_following_method() {
        assert_eq!(next(SCREEN, 1), Some((2, "onCreate".to_string())));
        assert_eq!(next(SCREEN, 3), Some((7, "onResume".to_string())));
    }

    #[test]
    fn next_wraps_to_the_first_method() {
        assert_eq!(next(SCREEN, 14), Some((2, "onCreate".to_string())));
        assert_eq!(next(SCREEN, 99), Some((2, "onCreate".to_string())));
    }

    #[test]
    fn previous_from_a_line_returns_the_earlier_method() {
        assert_eq!(previous(SCREEN, 8), Some((7, "onResume".to_string())));
    }

    #[test]
    fn previous_wraps_to_the_last_method() {
        assert_eq!(previous(SCREEN, 2), Some((14, "onPause".to_string())));
        assert_eq!(previous(SCREEN, 0), Some((14, "onPause".to_string())));
    }

    #[test]
    fn lambda_heuristics_recognise_common_forms() {
        assert!(is_lambda("list.forEach {"));
        assert!(is_lambda("val callback = {"));
        assert!(is_lambda("{ item -> item }"));
        assert!(is_lambda("items.map { item ->"));
    }

    #[test]
    fn lambda_heuristics_reject_declarations_and_plain_blocks() {
        assert!(!is_lambda("class Foo {"));
        assert!(!is_lambda("fun foo() {"));
        assert!(!is_lambda("if (x) {"));
        assert!(!is_lambda("val x = 1"));
    }

    #[test]
    fn declaration_depth_counts_enclosing_braces() {
        let text = "class A {\n    fun a() {\n        if (x) {\n        }\n    }\n}\n";
        assert_eq!(declaration_depth(text, 1), 0);
        assert_eq!(declaration_depth(text, 2), 1);
        assert_eq!(declaration_depth(text, 3), 2);
        assert_eq!(declaration_depth(text, 4), 3);
    }

    #[test]
    fn summary_lists_names() {
        assert_eq!(
            summary(&methods(SCREEN)),
            "3 method(s): onCreate, onResume, onPause"
        );
    }

    #[test]
    fn empty_text_has_no_methods() {
        assert!(methods("").is_empty());
        assert_eq!(next("", 1), None);
        assert_eq!(previous("", 1), None);
        assert_eq!(summary(&[]), "0 method(s)");
    }
}
