//! Method separators for class bodies.
//!
//! Android Studio can draw a horizontal ruler above method declarations.
//! [`separator_lines`] finds those boundaries in Kotlin and Java source,
//! [`render`] splices the rulers into editor lines, and the remaining helpers
//! expose the setting and geometry the caller needs. Line numbers are 1-based,
//! matching the editor.

/// Modifiers that may sit in front of a declaration keyword.
const MODIFIERS: &[&str] = &[
    "public",
    "private",
    "protected",
    "internal",
    "override",
    "open",
    "final",
    "abstract",
    "sealed",
    "data",
    "enum",
    "value",
    "inner",
    "inline",
    "suspend",
    "operator",
    "infix",
    "tailrec",
    "external",
    "expect",
    "actual",
    "lateinit",
    "const",
    "static",
    "transient",
    "volatile",
    "synchronized",
    "native",
    "strictfp",
    "default",
    "annotation",
];

/// Line numbers of class-level methods that get a separator above them.
///
/// The first method of a class has no boundary above it, so it is skipped.
/// Every later method is a boundary: for a run of adjacent methods one ruler
/// marks each shared boundary, so `n` methods produce `n - 1` separators.
/// Local functions nested inside a method body and methods of nested classes
/// are ignored because only the first class body's depth is scanned.
pub fn separator_lines(text: &str) -> Vec<usize> {
    let lines: Vec<&str> = text.lines().collect();
    let mut in_block_comment = false;
    let deltas: Vec<i32> = lines
        .iter()
        .map(|line| brace_delta(line, &mut in_block_comment))
        .collect();

    let mut separators = Vec::new();
    let mut depth = 0i32;
    let mut class_seen = false;
    let mut body_depth: Option<i32> = None;
    let mut method_seen = false;

    for (index, line) in lines.iter().enumerate() {
        let trimmed = line.trim();
        match body_depth {
            None => {
                // The class header may span lines, so remember the keyword and
                // wait for the first opening brace at top level. A top-level
                // function after a body-less class must not be mistaken for
                // that class body.
                let before = depth;
                if !class_seen && depth == 0 && declares_class(trimmed) {
                    class_seen = true;
                }
                depth += deltas[index];
                if class_seen && trimmed.contains('{') && !is_method_declaration(trimmed) {
                    body_depth = Some(before + 1);
                }
            }
            Some(body) => {
                if depth < body {
                    break;
                }
                // Only lines at the class body's own depth are members; a
                // deeper line belongs to a method body or nested class.
                if depth == body && !trimmed.is_empty() && is_method_declaration(trimmed) {
                    if method_seen {
                        separators.push(index + 1);
                    }
                    method_seen = true;
                }
                depth += deltas[index];
            }
        }
    }
    separators
}

/// Insert a `---` ruler line before every separator line.
///
/// `width` is clamped to `1..=120` so a very long line cannot make the ruler
/// wider than the editor's readable limit. Separator numbers outside `lines`
/// are ignored, and duplicates produce only one ruler.
pub fn render(lines: &[String], separators: &[usize], width: usize) -> Vec<String> {
    let width = width.clamp(1, 120);
    let ruler = "-".repeat(width);
    let mut ordered = separators.to_vec();
    ordered.sort_unstable();
    ordered.dedup();

    let mut out = Vec::with_capacity(lines.len() + ordered.len());
    for (index, line) in lines.iter().enumerate() {
        let number = index + 1;
        if ordered.contains(&number) {
            out.push(ruler.clone());
        }
        out.push(line.clone());
    }
    out
}

/// Whether separators should be drawn for this editor preference.
///
/// The setting passes straight through. Separators are visual only: they are
/// never written into the document, so toggling them cannot change source.
pub fn enabled(preference: bool) -> bool {
    preference
}

/// Length of `line` in characters, capped at the 120-column ruler limit.
///
/// Characters rather than bytes keep the ruler aligned for non-ASCII source.
pub fn width_for(line: &str) -> usize {
    line.chars().count().min(120)
}

/// One-line overview: `3 separator(s)`.
pub fn summary(text: &str) -> String {
    format!("{} separator(s)", separator_lines(text).len())
}

/// `rest` when `text` starts with `word` followed by a word boundary.
fn word_rest<'a>(text: &'a str, word: &str) -> Option<&'a str> {
    let rest = text.strip_prefix(word)?;
    match rest.chars().next() {
        None => Some(rest),
        Some(ch) if ch.is_whitespace() || matches!(ch, '(' | '{' | '<' | ':' | '[') => Some(rest),
        _ => None,
    }
}

/// Remove leading declaration modifiers so the keyword check sees the core.
fn strip_modifiers(mut line: &str) -> &str {
    loop {
        let trimmed = line.trim_start();
        let mut stripped = false;
        for modifier in MODIFIERS {
            if let Some(rest) = word_rest(trimmed, modifier) {
                line = rest;
                stripped = true;
                break;
            }
        }
        if !stripped {
            return trimmed;
        }
    }
}

/// Whether a trimmed line is a comment line (line, block opener, body or closer).
fn is_comment_line(trimmed: &str) -> bool {
    trimmed.starts_with("//")
        || trimmed.starts_with("/*")
        || trimmed.starts_with('*')
        || trimmed.starts_with("*/")
}

/// Whether a line opens the first class body (class/interface/object header).
fn declares_class(trimmed: &str) -> bool {
    if trimmed.is_empty() || is_comment_line(trimmed) || trimmed.starts_with('@') {
        return false;
    }
    let code = strip_modifiers(trimmed);
    ["class", "interface", "object"]
        .iter()
        .any(|word| word_rest(code, word).is_some())
}

/// Whether a class-body line starts a method declaration.
fn is_method_declaration(trimmed: &str) -> bool {
    if trimmed.is_empty()
        || is_comment_line(trimmed)
        || trimmed.starts_with('@')
        || trimmed.starts_with('}')
    {
        return false;
    }
    let code = strip_modifiers(trimmed);
    if code.is_empty() || code.starts_with('{') {
        return false;
    }
    // Kotlin methods are the easy case: their keyword is unambiguous.
    if let Some(rest) = word_rest(code, "fun") {
        // `fun interface Foo` declares a type, not a method.
        return !rest.trim_start().starts_with("interface");
    }
    // Properties, constructors and initializer blocks are members but never
    // methods, even when their initializer contains a call with parentheses.
    if word_rest(code, "val").is_some()
        || word_rest(code, "var").is_some()
        || word_rest(code, "constructor").is_some()
        || word_rest(code, "init").is_some()
    {
        return false;
    }
    // Nested type headers are not methods either.
    if ["class", "interface", "object", "record"]
        .iter()
        .any(|word| word_rest(code, word).is_some())
    {
        return false;
    }
    java_method(code)
}

/// Java-style method: `Type name(...)`, optionally ending in `;` or `{`.
///
/// At least a return type and a name must precede the parameter list. That
/// rejects constructor calls, enum constants and field initializers, while
/// still accepting abstract methods and generic return types.
fn java_method(code: &str) -> bool {
    let Some(paren) = code.find('(') else {
        return false;
    };
    let before = code[..paren].trim();
    if before.contains('=') {
        return false;
    }
    let words: Vec<&str> = before.split_whitespace().collect();
    if words.len() < 2 {
        return false;
    }
    let name = words[words.len() - 1];
    if !is_identifier(name) {
        return false;
    }
    if matches!(
        name,
        "if" | "for" | "while" | "switch" | "catch" | "synchronized" | "try" | "return" | "new"
    ) {
        return false;
    }
    !matches!(words[0], "new" | "return" | "throw" | "assert")
}

/// Whether `text` is a plain identifier.
fn is_identifier(text: &str) -> bool {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) if first.is_alphabetic() || first == '_' || first == '$' => {}
        _ => return false,
    }
    chars.all(|ch| ch.is_alphanumeric() || ch == '_' || ch == '$')
}

/// Net `{` minus `}` on a line, ignoring strings and comments.
fn brace_delta(line: &str, in_block_comment: &mut bool) -> i32 {
    let mut delta = 0;
    let mut chars = line.chars().peekable();
    let mut in_string: Option<char> = None;
    while let Some(ch) = chars.next() {
        if *in_block_comment {
            if ch == '*' && chars.peek() == Some(&'/') {
                chars.next();
                *in_block_comment = false;
            }
            continue;
        }
        if let Some(quote) = in_string {
            if ch == '\\' {
                chars.next();
            } else if ch == quote {
                in_string = None;
            }
            continue;
        }
        match ch {
            '/' if chars.peek() == Some(&'/') => break,
            '/' if chars.peek() == Some(&'*') => {
                chars.next();
                *in_block_comment = true;
            }
            '"' | '\'' => in_string = Some(ch),
            '{' => delta += 1,
            '}' => delta -= 1,
            _ => {}
        }
    }
    delta
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_methods_one_separator() {
        let text = "class Foo {\n    fun first() {}\n    fun second() {}\n}\n";
        assert_eq!(separator_lines(text), vec![3]);
    }

    #[test]
    fn three_methods_two_separators() {
        let text = "class Foo {\n    fun first() {}\n    fun second() {}\n    fun third() {}\n}\n";
        assert_eq!(separator_lines(text), vec![3, 4]);
    }

    #[test]
    fn first_method_no_separator() {
        let text = "class Foo {\n    fun only() {}\n}\n";
        assert!(separator_lines(text).is_empty());
    }

    #[test]
    fn nested_local_function_ignored() {
        let text =
            "class Foo {\n    fun outer() {\n        fun inner() {}\n    }\n    fun next() {}\n}\n";
        assert_eq!(separator_lines(text), vec![5]);
    }

    #[test]
    fn render_inserts_ruler() {
        let lines = vec![
            "class Foo {".to_string(),
            "    fun a() {}".to_string(),
            "}".to_string(),
        ];
        assert_eq!(
            render(&lines, &[2], 3),
            vec!["class Foo {", "---", "    fun a() {}", "}"]
        );
    }

    #[test]
    fn render_width_clamp() {
        let lines = vec!["x".to_string()];
        let wide = render(&lines, &[1], 500);
        assert_eq!(wide[0].chars().count(), 120);
        let narrow = render(&lines, &[1], 0);
        assert_eq!(narrow[0], "-");
    }

    #[test]
    fn enabled_both() {
        assert!(enabled(true));
        assert!(!enabled(false));
    }

    #[test]
    fn width_for_long_line() {
        let long = "x".repeat(200);
        assert_eq!(width_for(&long), 120);
        assert_eq!(width_for("abc"), 3);
    }

    #[test]
    fn summary_reports_the_count() {
        let text =
            "class Foo {\n    fun a() {}\n    fun b() {}\n    fun c() {}\n    fun d() {}\n}\n";
        assert_eq!(summary(text), "3 separator(s)");
    }

    #[test]
    fn empty_input_has_no_separators() {
        assert!(separator_lines("").is_empty());
        assert!(render(&[], &[], 10).is_empty());
        assert_eq!(summary(""), "0 separator(s)");
    }
}
