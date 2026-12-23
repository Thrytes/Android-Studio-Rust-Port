//! Replace-constructor-with-factory-method refactoring helpers (parity item
//! RS-475).
//!
//! Given a Kotlin or Java constructor signature, this module can emit an
//! equivalent factory method, list constructor call sites and rewrite them to
//! `Class.create(...)`. Everything is plain string handling on purpose: the
//! port has no compiler front end, and these helpers must stay usable from
//! other modules without pulling one in.

/// Parses a constructor signature into `(class, [(param, type)])`.
///
/// Accepts Kotlin primary constructors (`class Foo(val a: Int, val b: String)`)
/// and Java-style constructor declarations (`Foo(int a, String b) {`).
/// Returns `None` when the text holds no recognizable constructor.
pub fn parse_constructor(text: &str) -> Option<(String, Vec<(String, String)>)> {
    // A `class` keyword means the Kotlin primary-constructor form; without it
    // the only signature shape left is a Java constructor declaration.
    if find_word(text, "class").is_some() {
        parse_kotlin_constructor(text)
    } else {
        parse_java_constructor(text)
    }
}

/// Builds a factory method for `class` in `language`.
///
/// `"java"` (case-insensitive) selects the Java shape; anything else, including
/// `"kotlin"` and an empty string, selects the Kotlin companion-object shape.
pub fn factory(class: &str, params: &[(String, String)], language: &str) -> String {
    if language.eq_ignore_ascii_case("java") {
        java_factory(class, params)
    } else {
        kotlin_factory(class, params)
    }
}

/// Lists constructor calls `Class(` with their 1-based line numbers.
///
/// The class declaration itself and the body of a generated factory are
/// excluded: both contain `Class(` without being call sites to redirect. Each
/// occurrence is one entry; the string is the full line without its ending.
///
/// Line based on purpose: call sites in this port are line-oriented edits, and
/// a multi-line argument list is still reported on its first line.
pub fn call_sites(text: &str, class: &str) -> Vec<(usize, String)> {
    let needle = format!("{class}(");
    let mut sites = Vec::new();
    for (index, line) in text.split_inclusive('\n').enumerate() {
        let mut cursor = 0;
        while let Some(relative) = line[cursor..].find(&needle) {
            let position = cursor + relative;
            if !is_declaration(line, position, class) && !is_factory_body(line, class) {
                sites.push((index + 1, line_without_ending(line).to_string()));
            }
            cursor = position + needle.len();
        }
    }
    sites
}

/// Rewrites every constructor call site from `Class(` to `Class.create(`.
///
/// Declarations and factory bodies are left untouched, and line endings are
/// preserved exactly, so the result can be written back to the same file.
pub fn redirect(text: &str, class: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        out.push_str(&redirect_line(line, class));
    }
    out
}

/// Checks that parameter names are distinct.
///
/// Types may repeat (`a: Int, b: Int`); only the names have to differ, because
/// the factory forwards them positionally.
pub fn validate_params(params: &[(String, String)]) -> Result<(), String> {
    for (index, (name, _)) in params.iter().enumerate() {
        if params[..index].iter().any(|(earlier, _)| earlier == name) {
            return Err(format!("duplicate parameter name: {name}"));
        }
    }
    Ok(())
}

/// Human-readable result line, e.g. `Foo: 3 constructor call(s) redirected to create`.
pub fn summary(class: &str, redirected: usize) -> String {
    format!("{class}: {redirected} constructor call(s) redirected to create")
}

fn kotlin_factory(class: &str, params: &[(String, String)]) -> String {
    let signature = params
        .iter()
        .map(|(name, ty)| format!("{name}: {ty}"))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "companion object {{ fun create({signature}): {class} = {class}({}) }}",
        arg_list(params)
    )
}

fn java_factory(class: &str, params: &[(String, String)]) -> String {
    let signature = params
        .iter()
        .map(|(name, ty)| format!("{ty} {name}"))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "public static {class} create({signature}) {{ return new {class}({}); }}",
        arg_list(params)
    )
}

fn arg_list(params: &[(String, String)]) -> String {
    params
        .iter()
        .map(|(name, _)| name.as_str())
        .collect::<Vec<_>>()
        .join(", ")
}

fn parse_kotlin_constructor(text: &str) -> Option<(String, Vec<(String, String)>)> {
    let class_keyword = find_word(text, "class")?;
    let after_class = &text[class_keyword + "class".len()..];
    let name_start = after_class.find(is_ident)?;
    let name: String = after_class[name_start..]
        .chars()
        .take_while(|c| is_ident(*c))
        .collect();
    // Generic parameters may sit between the name and the constructor, so we
    // search for the parenthesis instead of assuming it comes right after.
    let name_end = class_keyword + "class".len() + name_start + name.len();
    let open = name_end + text[name_end..].find('(')?;
    let close = matching_paren(text, open)?;
    let params = parse_params(&text[open + 1..close], ParamStyle::Kotlin)?;
    Some((name, params))
}

fn parse_java_constructor(text: &str) -> Option<(String, Vec<(String, String)>)> {
    let (open, close) = java_constructor_parens(text)?;
    let name = constructor_name(&text[..open])?;
    let params = parse_params(&text[open + 1..close], ParamStyle::Java)?;
    Some((name, params))
}

/// Finds the parameter list of a constructor declaration: the first `(...)`
/// followed by a body, a `throws` clause or the end of the text.
///
/// Annotation arguments may appear before the constructor, so simply taking the
/// first parenthesis would parse `@SuppressWarnings("x") Foo(...)` wrong.
fn java_constructor_parens(text: &str) -> Option<(usize, usize)> {
    let mut from = 0;
    while let Some(relative) = text[from..].find('(') {
        let open = from + relative;
        let close = matching_paren(text, open)?;
        let tail = text[close + 1..].trim_start();
        if tail.is_empty() || tail.starts_with('{') || tail.starts_with("throws") {
            return Some((open, close));
        }
        from = close + 1;
    }
    None
}

/// Last identifier before `(`; skips modifiers such as `public` or `final`.
fn constructor_name(before: &str) -> Option<String> {
    let before = before.trim_end();
    let start = before
        .char_indices()
        .rev()
        .take_while(|(_, c)| is_ident(*c))
        .last()
        .map(|(index, _)| index)?;
    Some(before[start..].to_string())
}

#[derive(Clone, Copy)]
enum ParamStyle {
    Kotlin,
    Java,
}

fn parse_params(text: &str, style: ParamStyle) -> Option<Vec<(String, String)>> {
    if text.trim().is_empty() {
        return Some(Vec::new());
    }
    split_top_level(text, ',')
        .into_iter()
        .map(|param| match style {
            ParamStyle::Kotlin => parse_kotlin_param(param),
            ParamStyle::Java => parse_java_param(param),
        })
        .collect()
}

/// Kotlin is name-first (`val a: Int`); modifiers and defaults are dropped.
fn parse_kotlin_param(param: &str) -> Option<(String, String)> {
    // A default value is an expression, not part of the type: `val a: Int = 1`.
    let param = split_top_level(param, '=').into_iter().next()?.trim();
    let (left, ty) = split_at_top_level(param, ':')?;
    // `left` may be `private val a`; the name is always the last word.
    let name = left
        .split_whitespace()
        .last()?
        .trim_matches(|c: char| !is_ident(c));
    let ty = ty.trim();
    if name.is_empty() || ty.is_empty() {
        return None;
    }
    Some((name.to_string(), ty.to_string()))
}

/// Java is type-first (`int a`); annotations and `final` are dropped.
fn parse_java_param(param: &str) -> Option<(String, String)> {
    let mut rest = param.trim();
    loop {
        rest = rest.trim_start();
        if let Some(stripped) = rest.strip_prefix("final") {
            // `final` modifies the parameter, not its type; do not eat the
            // prefix of a type that merely starts with the same letters.
            if stripped.chars().next().is_none_or(|c| !is_ident(c)) {
                rest = stripped;
                continue;
            }
        }
        if rest.starts_with('@') {
            rest = strip_annotation(rest)?;
            continue;
        }
        break;
    }
    // Everything before the last word is the type, which keeps generics with
    // spaces (`Map<String, Integer> m`) in one piece.
    let (ty, name) = rest.rsplit_once(char::is_whitespace)?;
    let ty = ty.trim();
    let name = name.trim();
    if ty.is_empty() || !is_valid_identifier(name) {
        return None;
    }
    Some((name.to_string(), ty.to_string()))
}

/// Drops one leading `@Annotation` (with optional argument list).
fn strip_annotation(text: &str) -> Option<&str> {
    let rest = text.strip_prefix('@')?;
    let end = rest
        .find(|c: char| !(is_ident(c) || c == '.'))
        .unwrap_or(rest.len());
    let tail = rest[end..].trim_start();
    if tail.starts_with('(') {
        let close = matching_paren(tail, 0)?;
        return Some(&tail[close + 1..]);
    }
    Some(tail)
}

/// Whether a `Class(` occurrence on this line is a declaration, not a call.
fn is_declaration(line: &str, position: usize, class: &str) -> bool {
    let before = line[..position].trim_end();
    let last_word = before.split_whitespace().last().unwrap_or("");
    // `class Foo(` and `private constructor(` are Kotlin declarations.
    if last_word == "class" || last_word == "constructor" {
        return true;
    }

    let only_modifiers = !before.is_empty()
        && before
            .split_whitespace()
            .all(|word| is_modifier(word) || word.starts_with('@'));
    let at_line_start = before.is_empty();
    if !only_modifiers && !at_line_start {
        return false;
    }

    let after = &line[position + class.len()..];
    let close = match matching_paren(after, 0) {
        Some(close) => close,
        // A parameter list continuing on the next line: only a modifier prefix
        // is certainly a declaration; `val x = Foo(` is a call.
        None => return only_modifiers,
    };
    let tail = after[close + 1..].trim_start();
    let body_follows = tail.starts_with('{') || tail.starts_with("throws");
    if only_modifiers {
        return body_follows || tail.is_empty();
    }
    // At column 0 a call and a package-private declaration look identical, so
    // require the parameters to parse as Java declarations: `Foo(1) {` is a
    // call with a trailing lambda, `Foo(int a) {` is a constructor.
    body_follows && params_look_java(&after[1..close])
}

fn params_look_java(text: &str) -> bool {
    text.trim().is_empty()
        || split_top_level(text, ',')
            .into_iter()
            .all(|param| parse_java_param(param).is_some())
}

/// Whether this line is a factory body emitted by [`factory`].
///
/// The factory calls the constructor once; redirecting that call would make the
/// factory call itself.
fn is_factory_body(line: &str, class: &str) -> bool {
    (line.contains("fun create(") || line.contains(" create("))
        && (line.contains(&format!("= {class}(")) || line.contains(&format!("new {class}(")))
}

fn redirect_line(line: &str, class: &str) -> String {
    let needle = format!("{class}(");
    let mut out = String::with_capacity(line.len());
    let mut cursor = 0;
    while let Some(relative) = line[cursor..].find(&needle) {
        let position = cursor + relative;
        out.push_str(&line[cursor..position]);
        if is_declaration(line, position, class) || is_factory_body(line, class) {
            out.push_str(&needle);
        } else {
            out.push_str(&format!("{class}.create("));
        }
        cursor = position + needle.len();
    }
    out.push_str(&line[cursor..]);
    out
}

fn line_without_ending(line: &str) -> &str {
    line.trim_end_matches(['\r', '\n'])
}

/// Words that can precede a constructor name in a declaration.
fn is_modifier(word: &str) -> bool {
    matches!(
        word,
        "public"
            | "private"
            | "protected"
            | "internal"
            | "final"
            | "abstract"
            | "static"
            | "synchronized"
            | "native"
            | "strictfp"
            | "sealed"
            | "data"
            | "open"
            | "override"
            | "operator"
            | "inline"
            | "suspend"
            | "external"
            | "actual"
            | "expect"
            | "annotation"
            | "value"
    )
}

fn is_valid_identifier(text: &str) -> bool {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) if first.is_alphabetic() || first == '_' || first == '$' => {}
        _ => return false,
    }
    chars.all(|c| is_ident(c) || c == '$')
}

fn is_ident(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Finds `word` at an identifier boundary, so `class` does not match `classy`.
fn find_word(text: &str, word: &str) -> Option<usize> {
    let mut from = 0;
    while let Some(relative) = text[from..].find(word) {
        let start = from + relative;
        let end = start + word.len();
        let before_ok = text[..start]
            .chars()
            .next_back()
            .is_none_or(|c| !is_ident(c));
        let after_ok = text[end..].chars().next().is_none_or(|c| !is_ident(c));
        if before_ok && after_ok {
            return Some(start);
        }
        from = end;
    }
    None
}

/// Byte index of the `)` matching the `(` at `open`.
fn matching_paren(text: &str, open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (offset, c) in text[open..].char_indices() {
        match c {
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

/// Splits at the first `sep` that is not nested in brackets or a string.
fn split_at_top_level(text: &str, sep: char) -> Option<(&str, &str)> {
    let mut depth = 0i32;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for (index, c) in text.char_indices() {
        if let Some(q) = quote {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == q {
                quote = None;
            }
            continue;
        }
        match c {
            '"' | '\'' => quote = Some(c),
            '<' | '(' | '[' | '{' => depth += 1,
            // Saturating: `->` in a Kotlin function type must not make the
            // depth negative.
            '>' | ')' | ']' | '}' => depth = depth.saturating_sub(1),
            _ if c == sep && depth == 0 => {
                return Some((&text[..index], &text[index + c.len_utf8()..]));
            }
            _ => {}
        }
    }
    None
}

fn split_top_level(text: &str, sep: char) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut rest = text;
    while let Some((head, tail)) = split_at_top_level(rest, sep) {
        parts.push(head);
        rest = tail;
    }
    parts.push(rest);
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pairs(items: &[(&str, &str)]) -> Vec<(String, String)> {
        items
            .iter()
            .map(|(name, ty)| (name.to_string(), ty.to_string()))
            .collect()
    }

    #[test]
    fn parses_kotlin_constructor() {
        let (class, params) = parse_constructor("class Foo(val a: Int, val b: String)").unwrap();
        assert_eq!(class, "Foo");
        assert_eq!(params, pairs(&[("a", "Int"), ("b", "String")]));
    }

    #[test]
    fn parses_java_constructor() {
        let (class, params) = parse_constructor("Foo(int a, String b) {").unwrap();
        assert_eq!(class, "Foo");
        assert_eq!(params, pairs(&[("a", "int"), ("b", "String")]));
    }

    #[test]
    fn invalid_constructor_is_none() {
        assert_eq!(parse_constructor("not a constructor"), None);
        assert_eq!(parse_constructor("(a, b)"), None);
        assert_eq!(parse_constructor(""), None);
    }

    #[test]
    fn builds_kotlin_factory() {
        assert_eq!(
            factory("Foo", &pairs(&[("a", "Int"), ("b", "String")]), "kotlin"),
            "companion object { fun create(a: Int, b: String): Foo = Foo(a, b) }"
        );
    }

    #[test]
    fn builds_java_factory() {
        assert_eq!(
            factory("Foo", &pairs(&[("a", "int"), ("b", "String")]), "java"),
            "public static Foo create(int a, String b) { return new Foo(a, b); }"
        );
    }

    #[test]
    fn call_sites_excludes_declaration() {
        assert!(call_sites("class Foo(val a: Int)\n", "Foo").is_empty());
        assert!(call_sites("public Foo(int a) {\n", "Foo").is_empty());
    }

    #[test]
    fn call_sites_finds_two_calls() {
        let factory_line = factory("Foo", &pairs(&[("a", "Int")]), "kotlin");
        let src =
            format!("fun main() {{\n    val a = Foo(1)\n    val b = Foo(2)\n}}\n{factory_line}\n");
        let sites = call_sites(&src, "Foo");
        assert_eq!(sites.len(), 2);
        assert_eq!(sites[0].0, 2);
        assert_eq!(sites[1].0, 3);
    }

    #[test]
    fn redirects_call_sites() {
        let src = "val a = Foo(1)\nval b = Foo(2)\n";
        assert_eq!(
            redirect(src, "Foo"),
            "val a = Foo.create(1)\nval b = Foo.create(2)\n"
        );
    }

    #[test]
    fn redirect_leaves_declaration() {
        let src = "class Foo(val a: Int)\nval x = Foo(1)\n";
        assert_eq!(
            redirect(src, "Foo"),
            "class Foo(val a: Int)\nval x = Foo.create(1)\n"
        );
    }

    #[test]
    fn validate_rejects_duplicate_names() {
        assert!(validate_params(&pairs(&[("a", "Int"), ("a", "String")])).is_err());
        assert!(validate_params(&pairs(&[("a", "Int"), ("b", "String")])).is_ok());
    }

    #[test]
    fn summary_line() {
        assert_eq!(
            summary("Foo", 3),
            "Foo: 3 constructor call(s) redirected to create"
        );
    }
}
