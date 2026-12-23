//! Implement interface members (catalog item RS-071).
//!
//! Given an interface (or abstract class) and a class that should implement
//! it, [`missing`] lists the abstract members the class has not overridden yet
//! and [`stubs`] turns that list into `override` declarations. Parsing is
//! line-oriented on purpose: the command only needs member heads, and a full
//! Kotlin/Java parser would be far more machinery than the editor command
//! needs.

use std::collections::HashSet;

/// One abstract member that a class still has to implement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    /// Identifier of the member, e.g. `onCreate`.
    pub name: String,
    /// Full declaration text, indentation trimmed and without a trailing `{`.
    pub signature: String,
    /// `"method"` or `"property"`.
    pub kind: String,
}

/// Kotlin modifiers that may precede `fun`, `val` or `var`.
const KOTLIN_MODIFIERS: &[&str] = &[
    "public",
    "private",
    "protected",
    "internal",
    "abstract",
    "open",
    "override",
    "final",
    "sealed",
    "suspend",
    "inline",
    "operator",
    "infix",
    "tailrec",
    "external",
    "expect",
    "actual",
    "lateinit",
    "const",
    "vararg",
    "noinline",
    "crossinline",
    "reified",
    "data",
    "enum",
    "annotation",
    "companion",
    "inner",
    "value",
];

/// Java modifiers that may precede a method declaration.
const JAVA_MODIFIERS: &[&str] = &[
    "public",
    "private",
    "protected",
    "static",
    "abstract",
    "default",
    "final",
    "synchronized",
    "native",
    "strictfp",
    "sealed",
    "non-sealed",
    "transient",
    "volatile",
];

/// Words that start a statement rather than a declaration; a line containing
/// one of them is not an abstract member.
const STATEMENT_WORDS: &[&str] = &[
    "return",
    "if",
    "for",
    "while",
    "switch",
    "catch",
    "throw",
    "new",
    "assert",
    "super",
    "this",
    "package",
    "import",
    "break",
    "continue",
    "do",
    "else",
    "try",
    "synchronized",
    "yield",
];

/// Abstract members declared in an interface or abstract class body.
///
/// Members with a body (`{` or a bare `=`) and `private` members are concrete
/// and skipped. Duplicates are collapsed by name, keeping the first
/// declaration.
pub fn abstract_members(text: &str) -> Vec<Member> {
    let mut members = Vec::new();
    let mut seen = HashSet::new();
    let mut depth = 0i32;
    let mut in_block_comment = false;

    for raw in text.lines() {
        let line = strip_comments(raw, &mut in_block_comment);
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        // Members sit directly in the interface/abstract class body; a
        // body-only snippet has no enclosing braces. Anything deeper is a
        // method body or a nested type.
        if depth <= 1 {
            if let Some(decl) = parse_declaration(trimmed) {
                if !decl.concrete && !decl.is_private && seen.insert(decl.name.clone()) {
                    members.push(Member {
                        name: decl.name,
                        signature: decl.signature,
                        kind: decl.kind.to_string(),
                    });
                }
            }
        }
        depth = (depth + brace_delta(&line)).max(0);
    }
    members
}

/// Names of members declared with a body or marked `override`.
///
/// Java's `@Override` annotation applies to the following declaration, so it
/// is carried over to the next member line.
pub fn implemented_names(text: &str) -> Vec<String> {
    let mut names = Vec::new();
    let mut seen = HashSet::new();
    let mut depth = 0i32;
    let mut in_block_comment = false;
    let mut override_annotation = false;

    for raw in text.lines() {
        let line = strip_comments(raw, &mut in_block_comment);
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if depth <= 1 && is_override_annotation(trimmed) {
            override_annotation = true;
        }
        // Members of the class itself sit at depth 1; a body-only snippet
        // starts at depth 0.
        if depth <= 1 {
            let annotation_only = trimmed.starts_with('@') && strip_annotations(trimmed).is_empty();
            if let Some(decl) = parse_declaration(trimmed) {
                let implemented = override_annotation || decl.is_override || decl.concrete;
                if implemented && seen.insert(decl.name.clone()) {
                    names.push(decl.name);
                }
                override_annotation = false;
            } else if !annotation_only {
                // The annotation did not end up marking a declaration.
                override_annotation = false;
            }
        }
        depth = (depth + brace_delta(&line)).max(0);
    }
    names
}

/// Abstract members of `interface_text` that `class_text` does not implement.
///
/// Interface order is preserved; matching is by member name.
pub fn missing(interface_text: &str, class_text: &str) -> Vec<Member> {
    let implemented: HashSet<String> = implemented_names(class_text).into_iter().collect();
    abstract_members(interface_text)
        .into_iter()
        .filter(|member| !implemented.contains(&member.name))
        .collect()
}

/// Generic parameter names declared by `signature`.
///
/// The leading `<...>` group is parsed, so `<T : Comparable<T>>` yields
/// `["T"]` and `fun <K, V> put(key: K)` yields `["K", "V"]`. Angle groups that
/// belong to a parameter or return type (`fun get(): List<T>`) are not generic
/// parameter lists and are ignored.
pub fn generic_params(signature: &str) -> Vec<String> {
    let Some((start, end)) = generic_group(signature) else {
        return Vec::new();
    };
    let inner = &signature[start + 1..end - 1];
    split_top_level(inner, ',')
        .into_iter()
        .filter_map(|item| {
            let mut words = item
                .split_whitespace()
                .filter(|word| !word.starts_with('@'))
                .filter(|word| {
                    !matches!(
                        *word,
                        "in" | "out"
                            | "reified"
                            | "public"
                            | "private"
                            | "protected"
                            | "internal"
                            | "final"
                            | "open"
                    )
                });
            let word = words.next()?;
            let name: String = word
                .chars()
                .take_while(|ch| is_ident_continue(*ch))
                .collect();
            if name.chars().next().is_some_and(is_ident_start) {
                Some(name)
            } else {
                None
            }
        })
        .collect()
}

/// Replace type parameter names in `signature` using `bindings`.
///
/// Only whole identifiers are replaced (`T` does not touch `Text`). When every
/// parameter of the leading generic parameter list is bound, that list is
/// dropped so the result is a valid non-generic declaration:
/// `fun <T : Comparable<T>> max(a: T)` with `T = Int` becomes
/// `fun max(a: Int)`.
pub fn substitute(signature: &str, bindings: &[(String, String)]) -> String {
    if bindings.is_empty() {
        return signature.to_string();
    }
    let pairs: Vec<(&str, &str)> = bindings
        .iter()
        .map(|(name, value)| (name.as_str(), value.as_str()))
        .collect();
    let (head, tail) = match generic_group(signature) {
        Some((start, end)) => {
            let params = generic_params(signature);
            let fully_bound = !params.is_empty()
                && params
                    .iter()
                    .all(|param| pairs.iter().any(|(name, _)| *name == param.as_str()));
            if fully_bound {
                let mut head = signature[..start].trim_end().to_string();
                let tail = signature[end..].trim_start();
                if !head.is_empty() && !tail.is_empty() {
                    head.push(' ');
                }
                (head, tail.to_string())
            } else {
                (signature[..end].to_string(), signature[end..].to_string())
            }
        }
        None => (String::new(), signature.to_string()),
    };
    format!("{head}{}", replace_tokens(tail.as_str(), &pairs))
}

/// Stubs for the members `class_text` still misses, with generic parameters
/// substituted from the interface instantiation.
///
/// For `interface Base<T>` implemented by `class Foo : Base<String>` a missing
/// `fun put(item: T)` becomes `override fun put(item: String) { TODO() }`.
pub fn inherited_generic(interface_text: &str, class_text: &str) -> Vec<String> {
    let bindings = inherited_bindings(interface_text, class_text);
    missing(interface_text, class_text)
        .iter()
        .map(|member| substitute(&stub(member, "TODO()"), &bindings))
        .collect()
}

/// Compiler-checked form of [`inherited_generic`].
///
/// The interface's type parameters must line up with the class's supertype
/// arguments (a missing or extra argument leaves stubs referring to
/// undeclared type variables), every remaining type parameter must be
/// declared by the class or by the stub itself, and each stub must pass
/// [`compile_check`].
///
/// Returns the stubs only when every check passes; otherwise every problem is
/// returned, each stub problem prefixed with the stub it belongs to.
pub fn inherited_generic_checked(
    interface_text: &str,
    class_text: &str,
) -> Result<Vec<String>, Vec<String>> {
    inherited_members_checked(interface_text, class_text).map(|members| {
        members
            .iter()
            .map(|member| stub(member, "TODO()"))
            .collect()
    })
}

/// Missing members with inherited generic parameters substituted, checked.
///
/// Member-level form of [`inherited_generic_checked`]: the signatures carry
/// the class's type arguments, so an editor dialog can show exactly what will
/// be inserted. Returns all problems instead of members when the type
/// arguments do not line up, a type parameter stays unresolved, or a stub
/// fails [`compile_check`].
pub fn inherited_members_checked(
    interface_text: &str,
    class_text: &str,
) -> Result<Vec<Member>, Vec<String>> {
    let mut problems = type_argument_problems(interface_text, class_text);
    let bindings = inherited_bindings(interface_text, class_text);
    let members: Vec<Member> = missing(interface_text, class_text)
        .into_iter()
        .map(|member| Member {
            signature: substitute(&member.signature, &bindings),
            ..member
        })
        .collect();
    for member in &members {
        let generated = stub(member, "TODO()");
        problems.extend(unresolved_type_parameters(
            interface_text,
            class_text,
            &generated,
        ));
        for problem in compile_check(&generated) {
            problems.push(format!("{generated}: {problem}"));
        }
    }
    if problems.is_empty() {
        Ok(members)
    } else {
        Err(problems)
    }
}

/// Compiler-shaped checks for one generated stub.
///
/// Returns an empty vector when the stub has balanced `<...>` generics,
/// balanced braces, parentheses and brackets, and an `override` modifier.
/// Otherwise every problem is one entry, e.g. `"missing 'override' modifier"`.
pub fn compile_check(stub: &str) -> Vec<String> {
    let mut problems = Vec::new();

    let mut angle = 0i32;
    let mut previous = '\0';
    let mut chars = stub.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '<' => angle += 1,
            '>' if previous != '-' && chars.peek() != Some(&'=') => angle -= 1,
            _ => {}
        }
        previous = ch;
    }
    if angle > 0 {
        problems.push(format!("unbalanced generics: {angle} unclosed '<'"));
    } else if angle < 0 {
        problems.push(format!("unbalanced generics: {} unexpected '>'", -angle));
    }

    let mut braces = 0i32;
    let mut unexpected_close = false;
    for ch in stub.chars() {
        match ch {
            '{' => braces += 1,
            '}' => {
                braces -= 1;
                unexpected_close |= braces < 0;
            }
            _ => {}
        }
    }
    if unexpected_close {
        problems.push("unbalanced braces: unexpected '}'".to_string());
    } else if braces > 0 {
        problems.push(format!("unbalanced braces: {braces} unclosed '{{'"));
    }

    let mut parens = 0i32;
    let mut brackets = 0i32;
    let mut unexpected_paren = false;
    let mut unexpected_bracket = false;
    for ch in stub.chars() {
        match ch {
            '(' => parens += 1,
            ')' => {
                parens -= 1;
                unexpected_paren |= parens < 0;
            }
            '[' => brackets += 1,
            ']' => {
                brackets -= 1;
                unexpected_bracket |= brackets < 0;
            }
            _ => {}
        }
    }
    if unexpected_paren {
        problems.push("unbalanced parentheses: unexpected ')'".to_string());
    } else if parens > 0 {
        problems.push(format!("unbalanced parentheses: {parens} unclosed '('"));
    }
    if unexpected_bracket {
        problems.push("unbalanced brackets: unexpected ']'".to_string());
    } else if brackets > 0 {
        problems.push(format!("unbalanced brackets: {brackets} unclosed '['"));
    }

    let has_override = stub
        .split(|ch: char| !ch.is_alphanumeric())
        .any(|word| word.eq_ignore_ascii_case("override"));
    if !has_override {
        problems.push("missing 'override' modifier".to_string());
    }

    problems
}

/// Byte range of the leading `<...>` generic parameter list in `signature`.
///
/// The list has to sit at the top level before any `:` or parameter list, so
/// `fun get(): List<T>` and `class Foo : Base<String>` do not match.
fn generic_group(signature: &str) -> Option<(usize, usize)> {
    let mut start = None;
    let mut depth = 0i32;
    let mut parens = 0i32;
    let mut previous = '\0';
    for (index, ch) in signature.char_indices() {
        match ch {
            '(' | '[' if start.is_none() => parens += 1,
            ')' | ']' if start.is_none() => parens = (parens - 1).max(0),
            ':' if start.is_none() && parens == 0 => return None,
            '<' if parens == 0 => {
                if start.is_none() {
                    start = Some(index);
                }
                depth += 1;
            }
            '>' if start.is_some() && previous != '-' => {
                depth -= 1;
                if depth == 0 {
                    return Some((start.unwrap(), index + ch.len_utf8()));
                }
            }
            _ => {}
        }
        previous = ch;
    }
    None
}

/// Byte index of the `>` matching the `<` at `start`.
fn matching_angle(text: &str, start: usize) -> Option<usize> {
    let mut depth = 0i32;
    let mut previous = '\0';
    for (offset, ch) in text[start..].char_indices() {
        match ch {
            '<' => depth += 1,
            '>' if previous != '-' => {
                depth -= 1;
                if depth == 0 {
                    return Some(start + offset);
                }
            }
            _ => {}
        }
        previous = ch;
    }
    None
}

/// Split `text` on `separator` outside `<...>`, `(...)`, `[...]` and `{...}`.
fn split_top_level(text: &str, separator: char) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0i32;
    let mut start = 0;
    let mut previous = '\0';
    for (index, ch) in text.char_indices() {
        match ch {
            '<' | '(' | '[' | '{' => depth += 1,
            '>' if previous != '-' => depth = (depth - 1).max(0),
            ')' | ']' | '}' => depth = (depth - 1).max(0),
            _ if ch == separator && depth == 0 => {
                parts.push(&text[start..index]);
                start = index + ch.len_utf8();
            }
            _ => {}
        }
        previous = ch;
    }
    parts.push(&text[start..]);
    parts
}

/// Replace whole identifier tokens using `bindings`.
fn replace_tokens(text: &str, bindings: &[(&str, &str)]) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.char_indices().peekable();
    while let Some((index, ch)) = chars.next() {
        if !is_ident_start(ch) {
            out.push(ch);
            continue;
        }
        let mut end = index + ch.len_utf8();
        while let Some(&(next_index, next)) = chars.peek() {
            if !is_ident_continue(next) {
                break;
            }
            end = next_index + next.len_utf8();
            chars.next();
        }
        let word = &text[index..end];
        match bindings.iter().find(|(name, _)| *name == word) {
            Some((_, value)) => out.push_str(value),
            None => out.push_str(word),
        }
    }
    out
}

/// Bindings between the interface's generic parameters and the class's
/// supertype arguments (`interface Base<T>` + `class Foo : Base<String>` gives
/// `T = String`).
fn inherited_bindings(interface_text: &str, class_text: &str) -> Vec<(String, String)> {
    let Some((name, params)) = declared_name_and_params(interface_text, "interface")
        .or_else(|| declared_name_and_params(interface_text, "class"))
    else {
        return Vec::new();
    };
    if params.is_empty() {
        return Vec::new();
    }
    let Some(arguments) = type_arguments(class_text, &name) else {
        return Vec::new();
    };
    params.into_iter().zip(arguments).collect()
}

/// Name and generic parameters of the first `keyword Name<...>` declaration.
fn declared_name_and_params(text: &str, keyword: &str) -> Option<(String, Vec<String>)> {
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with("//") {
            continue;
        }
        let Some((index, _)) = find_keyword(line, &[keyword]) else {
            continue;
        };
        let rest = line[index + keyword.len()..].trim_start();
        let name: String = rest
            .chars()
            .take_while(|ch| is_ident_continue(*ch))
            .collect();
        if name.is_empty() {
            continue;
        }
        return Some((name, generic_params(rest)));
    }
    None
}

/// Type arguments of the first `name<...>` instantiation in a class header.
fn type_arguments(text: &str, name: &str) -> Option<Vec<String>> {
    for line in text.lines() {
        let line = line.trim();
        if !line.contains("class ") {
            continue;
        }
        let mut offset = 0;
        while let Some(relative) = line[offset..].find(name) {
            let index = offset + relative;
            let before_ok = line[..index]
                .chars()
                .last()
                .is_none_or(|ch| !is_ident_continue(ch));
            let after = line[index + name.len()..].trim_start();
            if before_ok && after.starts_with('<') {
                let start = line.len() - after.len();
                let end = matching_angle(line, start)?;
                let inner = &line[start + 1..end];
                return Some(
                    split_top_level(inner, ',')
                        .into_iter()
                        .map(|argument| argument.trim().to_string())
                        .filter(|argument| !argument.is_empty())
                        .collect(),
                );
            }
            offset = index + name.len();
        }
    }
    None
}

/// Arity problems between the interface's generic parameters and the class's
/// supertype arguments.
///
/// An empty vector means either the interface is not generic or the class
/// supplies exactly one argument per parameter.
fn type_argument_problems(interface_text: &str, class_text: &str) -> Vec<String> {
    let Some((name, params)) = declared_name_and_params(interface_text, "interface")
        .or_else(|| declared_name_and_params(interface_text, "class"))
    else {
        return Vec::new();
    };
    if params.is_empty() {
        return Vec::new();
    }
    match type_arguments(class_text, &name) {
        Some(arguments) if arguments.len() == params.len() => Vec::new(),
        Some(arguments) => vec![format!(
            "{name}: expected {} type argument(s), found {}",
            params.len(),
            arguments.len()
        )],
        None => vec![format!(
            "{name}: expected {} type argument(s), found none",
            params.len()
        )],
    }
}

/// Interface type parameters that survive in `stub` without a declaration.
///
/// A parameter bound to a concrete type disappears from the stub; one that is
/// still mentioned has to be declared by the class header or by the stub's own
/// generic parameter list, otherwise the compiler cannot resolve it.
fn unresolved_type_parameters(interface_text: &str, class_text: &str, stub: &str) -> Vec<String> {
    let Some((_, params)) = declared_name_and_params(interface_text, "interface")
        .or_else(|| declared_name_and_params(interface_text, "class"))
    else {
        return Vec::new();
    };
    let class_params = declared_name_and_params(class_text, "class")
        .map(|(_, params)| params)
        .unwrap_or_default();
    let stub_params = generic_params(stub);
    params
        .into_iter()
        .filter(|param| {
            contains_word(stub, param)
                && !class_params.contains(param)
                && !stub_params.contains(param)
        })
        .map(|param| format!("{stub}: unresolved type parameter '{param}'"))
        .collect()
}

/// Whether `word` appears in `text` as a whole identifier token.
fn contains_word(text: &str, word: &str) -> bool {
    text.split(|ch: char| !is_ident_continue(ch))
        .any(|token| token == word)
}

/// One stub per member, each line prefixed with `indent`.
///
/// Methods get `{ body }`; properties only get braces when their signature
/// declares a `get`/`set` accessor. A signature that already starts with
/// `override` is not prefixed twice. Stubs are joined with `\n`.
pub fn stubs(members: &[Member], indent: &str, body: &str) -> String {
    members
        .iter()
        .map(|member| format!("{indent}{}", stub(member, body)))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Compiler-checked form of [`stubs`].
///
/// Every generated stub is validated with [`compile_check`]; on failure all
/// problems are returned, each prefixed with the stub it belongs to, and no
/// snippet is produced.
pub fn stubs_checked(members: &[Member], indent: &str, body: &str) -> Result<String, Vec<String>> {
    let mut problems = Vec::new();
    let mut lines = Vec::new();
    for member in members {
        let generated = stub(member, body);
        for problem in compile_check(&generated) {
            problems.push(format!("{generated}: {problem}"));
        }
        lines.push(format!("{indent}{generated}"));
    }
    if problems.is_empty() {
        Ok(lines.join("\n"))
    } else {
        Err(problems)
    }
}

/// One `override` declaration for `member`.
fn stub(member: &Member, body: &str) -> String {
    let signature = member.signature.trim();
    let declaration = if signature == "override" || signature.starts_with("override ") {
        signature.to_string()
    } else {
        format!("override {signature}")
    };
    // A property without accessors is fully declared by its head.
    if member.kind == "property" && !has_accessor(signature) {
        declaration
    } else {
        format!("{declaration} {{ {body} }}")
    }
}

/// Whether a property signature declares a `get` or `set` accessor.
fn has_accessor(signature: &str) -> bool {
    signature
        .split(|ch: char| !is_ident_continue(ch))
        .any(|word| word == "get" || word == "set")
}

/// A declaration recognized on one line.
struct Decl {
    name: String,
    signature: String,
    kind: &'static str,
    concrete: bool,
    is_override: bool,
    is_private: bool,
}

/// Recognize a Kotlin or Java member declaration.
fn parse_declaration(line: &str) -> Option<Decl> {
    kotlin_declaration(line).or_else(|| java_declaration(line))
}

/// Recognize `fun name(...)`, `val name: T` or `var name: T`.
fn kotlin_declaration(line: &str) -> Option<Decl> {
    let (index, keyword) = find_keyword(line, &["fun", "val", "var"])?;
    let modifiers = modifier_words(&line[..index])?;
    let rest = line[index + keyword.len()..].trim_start();
    let (name, kind) = if keyword == "fun" {
        (method_name(rest)?, "method")
    } else {
        (property_name(rest)?, "property")
    };
    Some(Decl {
        name,
        signature: signature_of(line),
        kind,
        concrete: has_body(line),
        is_override: modifiers.contains(&"override"),
        is_private: modifiers.contains(&"private"),
    })
}

/// Recognize Java's `Type name(...);` (and methods that open a body).
fn java_declaration(line: &str) -> Option<Decl> {
    let line = line.trim();
    // Abstract declarations end with `;`; interface/default methods open a
    // body. Either way a parameter list is required.
    if !(line.ends_with(';') || line.contains('{')) || !line.contains('(') {
        return None;
    }
    let open = line.find('(')?;
    let before = line[..open].trim();
    if before.is_empty() {
        return None;
    }
    // `int x = value();` is a field initializer, not a method head.
    if has_body(before) {
        return None;
    }
    let words: Vec<&str> = before.split_whitespace().collect();
    let mut index = 0;
    while index < words.len()
        && (words[index].starts_with('@') || JAVA_MODIFIERS.contains(&words[index]))
    {
        index += 1;
    }
    let rest = &words[index..];
    // A constructor has a name but no return type, and is not something an
    // interface asks the class to implement.
    if rest.len() < 2 {
        return None;
    }
    if rest.iter().any(|word| STATEMENT_WORDS.contains(word)) {
        return None;
    }
    let name = rest[rest.len() - 1];
    if !is_identifier(name) {
        return None;
    }
    let modifiers = &words[..index];
    Some(Decl {
        name: name.to_string(),
        signature: signature_of(line),
        kind: "method",
        concrete: has_body(line),
        is_override: modifiers.contains(&"@Override"),
        is_private: modifiers.contains(&"private"),
    })
}

/// Byte index and text of the first standalone word from `words` in `line`.
fn find_keyword<'a>(line: &'a str, words: &[&str]) -> Option<(usize, &'a str)> {
    let mut offset = 0;
    for token in line.split_whitespace() {
        let index = line[offset..].find(token)? + offset;
        if words.contains(&token) {
            return Some((index, token));
        }
        offset = index + token.len();
    }
    None
}

/// Kotlin modifiers before a declaration keyword.
///
/// `None` when the prefix holds anything else, so `class Foo(val x: Int)` is
/// not mistaken for a property.
fn modifier_words(prefix: &str) -> Option<Vec<&str>> {
    let prefix = strip_annotations(prefix);
    let mut words = Vec::new();
    for word in prefix.split_whitespace() {
        if !KOTLIN_MODIFIERS.contains(&word) {
            return None;
        }
        words.push(word);
    }
    Some(words)
}

/// Drop leading annotations (`@Foo`, `@Foo(...)`, `@get:Foo`) from `text`.
fn strip_annotations(mut text: &str) -> &str {
    loop {
        let trimmed = text.trim_start();
        if !trimmed.starts_with('@') {
            return trimmed;
        }
        let after_at = &trimmed[1..];
        let end = after_at
            .find(|ch: char| !(ch.is_alphanumeric() || ch == '_' || ch == '.' || ch == ':'))
            .unwrap_or(after_at.len());
        let mut rest = &after_at[end..];
        let tail = rest.trim_start();
        if tail.starts_with('(') {
            if let Some(close) = closing_paren(tail) {
                rest = &tail[close + 1..];
            }
        }
        text = rest;
    }
}

/// Byte index of the `)` matching the `(` that starts `text`.
fn closing_paren(text: &str) -> Option<usize> {
    let mut depth = 0usize;
    for (index, ch) in text.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(index);
                }
            }
            _ => {}
        }
    }
    None
}

/// Identifier immediately before the first `(` of a method head.
fn method_name(text: &str) -> Option<String> {
    let open = text.find('(')?;
    let before = text[..open].trim_end();
    let mut name: Vec<char> = before
        .chars()
        .rev()
        .take_while(|ch| is_ident_continue(*ch))
        .collect();
    name.reverse();
    let name: String = name.into_iter().collect();
    if name.chars().next().is_some_and(is_ident_start) {
        Some(name)
    } else {
        None
    }
}

/// Identifier that starts a `val`/`var` declaration.
fn property_name(text: &str) -> Option<String> {
    let name: String = text
        .trim_start()
        .chars()
        .take_while(|ch| is_ident_continue(*ch))
        .collect();
    if name.chars().next().is_some_and(is_ident_start) {
        Some(name)
    } else {
        None
    }
}

/// Declaration text as shown in the member list: trimmed and without a
/// trailing `{`.
fn signature_of(line: &str) -> String {
    let trimmed = line.trim();
    match trimmed.strip_suffix('{') {
        Some(head) => head.trim_end().to_string(),
        None => trimmed.to_string(),
    }
}

/// Whether a declaration line carries an implementation.
///
/// `{` and a bare `=` only count outside parameter lists:
/// `fun f(x: Int = 0)` is still abstract, while `fun f(x: Int) = 0` is
/// concrete.
fn has_body(line: &str) -> bool {
    let chars: Vec<char> = line.chars().collect();
    let mut depth = 0i32;
    for (index, &ch) in chars.iter().enumerate() {
        match ch {
            '(' | '[' | '<' => depth += 1,
            ')' | ']' | '>' => depth = (depth - 1).max(0),
            '{' if depth == 0 => return true,
            '=' if depth == 0 && is_bare_equals(&chars, index) => return true,
            _ => {}
        }
    }
    false
}

/// Whether `=` at `index` assigns or starts a body, rather than forming
/// `==`, `!=`, `<=`, `>=`, `=>`, `+=`, ...
fn is_bare_equals(chars: &[char], index: usize) -> bool {
    let previous = index.checked_sub(1).map(|i| chars[i]);
    let next = chars.get(index + 1).copied();
    !matches!(
        previous,
        Some('=' | '!' | '<' | '>' | '+' | '-' | '*' | '/' | '%' | '&' | '|' | '^')
    ) && !matches!(next, Some('=' | '>'))
}

/// Remove `//` and `/* ... */` comments, keeping string literals intact.
///
/// Block comments span lines, so the state is carried by the caller.
fn strip_comments(line: &str, in_block: &mut bool) -> String {
    let chars: Vec<char> = line.chars().collect();
    let mut out = String::with_capacity(line.len());
    let mut index = 0;
    while index < chars.len() {
        if *in_block {
            if chars[index] == '*' && chars.get(index + 1) == Some(&'/') {
                *in_block = false;
                index += 2;
            } else {
                index += 1;
            }
            continue;
        }
        match chars[index] {
            '/' if chars.get(index + 1) == Some(&'/') => break,
            '/' if chars.get(index + 1) == Some(&'*') => {
                *in_block = true;
                index += 2;
            }
            '"' => {
                // A `//` inside a default argument is not a comment.
                out.push('"');
                index += 1;
                while index < chars.len() {
                    out.push(chars[index]);
                    if chars[index] == '\\' && index + 1 < chars.len() {
                        index += 1;
                        out.push(chars[index]);
                    } else if chars[index] == '"' {
                        index += 1;
                        break;
                    }
                    index += 1;
                }
            }
            ch => {
                out.push(ch);
                index += 1;
            }
        }
    }
    out
}

/// Net `{`/`}` count on a line, used to stay out of method bodies.
fn brace_delta(line: &str) -> i32 {
    line.chars().fold(0, |depth, ch| match ch {
        '{' => depth + 1,
        '}' => depth - 1,
        _ => depth,
    })
}

/// Whether a line carries Java's `@Override` marker.
fn is_override_annotation(line: &str) -> bool {
    line.split(|ch: char| ch == '(' || ch.is_whitespace())
        .any(|token| token == "@Override")
}

fn is_ident_start(ch: char) -> bool {
    ch.is_alphabetic() || ch == '_' || ch == '$'
}

fn is_ident_continue(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_' || ch == '$'
}

fn is_identifier(text: &str) -> bool {
    let mut chars = text.chars();
    chars.next().is_some_and(is_ident_start) && chars.all(is_ident_continue)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn member(name: &str, signature: &str, kind: &str) -> Member {
        Member {
            name: name.to_string(),
            signature: signature.to_string(),
            kind: kind.to_string(),
        }
    }

    #[test]
    fn abstract_methods_are_read_from_an_interface() {
        let text = "\
interface Listener {
    fun onStart()
    fun onStop()
}";
        assert_eq!(
            abstract_members(text),
            vec![
                member("onStart", "fun onStart()", "method"),
                member("onStop", "fun onStop()", "method"),
            ]
        );
    }

    #[test]
    fn implemented_method_is_not_missing() {
        let interface_text = "\
interface Listener {
    fun onStart()
    fun onStop()
}";
        let class_text = "\
class Impl : Listener {
    override fun onStart() {
    }
}";
        let missing = missing(interface_text, class_text);
        assert_eq!(missing.len(), 1);
        assert_eq!(missing[0].name, "onStop");
    }

    #[test]
    fn abstract_property_is_read_without_initializer() {
        let text = "\
interface Named {
    val name: String
    var count: Int
    val cached: Int = 0
}";
        assert_eq!(
            abstract_members(text),
            vec![
                member("name", "val name: String", "property"),
                member("count", "var count: Int", "property"),
            ]
        );
    }

    #[test]
    fn default_methods_are_skipped() {
        let text = "\
interface Greeter {
    fun greet(): String
    fun shout(): String = greet().uppercase()
    fun whisper() {
    }
    private fun helper()
}";
        let names: Vec<String> = abstract_members(text)
            .into_iter()
            .map(|member| member.name)
            .collect();
        assert_eq!(names, vec!["greet"]);
    }

    #[test]
    fn stubs_are_indented_and_keep_properties_short() {
        let members = vec![
            member("size", "fun size(): Int", "method"),
            member("name", "val name: String", "property"),
        ];
        assert_eq!(
            stubs(&members, "    ", "TODO()"),
            "    override fun size(): Int { TODO() }\n    override val name: String"
        );
    }

    #[test]
    fn duplicate_members_are_collapsed_by_name() {
        let text = "\
interface Twice {
    fun run()
    fun run()
    val run: Int
}";
        let members = abstract_members(text);
        assert_eq!(members.len(), 1);
        assert_eq!(members[0].name, "run");
    }

    #[test]
    fn java_abstract_member_is_read() {
        let text = "\
public interface Runnable {
    void run();
    default void start() {
    }
}";
        assert_eq!(
            abstract_members(text),
            vec![member("run", "void run();", "method")]
        );
    }

    #[test]
    fn empty_interface_has_no_members() {
        assert!(abstract_members("interface Empty {\n}").is_empty());
        assert!(missing("interface Empty {\n}", "class Impl : Empty {\n}").is_empty());
        assert_eq!(stubs(&[], "    ", "TODO()"), "");
    }

    #[test]
    fn default_parameter_value_is_not_a_body() {
        let text = "\
interface Config {
    fun load(retries: Int = 3)
}";
        assert_eq!(abstract_members(text).len(), 1);
    }

    #[test]
    fn expression_body_is_concrete() {
        let text = "\
interface Config {
    fun retries(): Int = 3
    val name: String = \"x\"
}";
        assert!(abstract_members(text).is_empty());
    }

    #[test]
    fn lines_inside_a_default_body_are_ignored() {
        let text = "\
interface Mixed {
    fun required()
    fun provided() {
        val local = 1
        fun nested() {
        }
    }
}";
        let names: Vec<String> = abstract_members(text)
            .into_iter()
            .map(|member| member.name)
            .collect();
        assert_eq!(names, vec!["required"]);
    }

    #[test]
    fn block_comments_are_ignored() {
        let text = "\
interface Doc {
    /**
     * fun commented()
     */
    fun real()
}";
        let names: Vec<String> = abstract_members(text)
            .into_iter()
            .map(|member| member.name)
            .collect();
        assert_eq!(names, vec!["real"]);
    }

    #[test]
    fn abstract_modifier_is_kept_in_the_signature() {
        let text = "\
abstract class Base {
    abstract fun run()
}";
        assert_eq!(
            abstract_members(text),
            vec![member("run", "abstract fun run()", "method")]
        );
    }

    #[test]
    fn implemented_names_reads_bodies_and_overrides() {
        let text = "\
class Impl : Api {
    override fun a()
    fun b() {
    }
    val c: Int = 0
    fun d()
}";
        assert_eq!(implemented_names(text), vec!["a", "b", "c"]);
    }

    #[test]
    fn override_annotation_marks_the_next_java_member() {
        let text = "\
class Impl implements Api {
    @Override
    public void run() {
    }
}";
        assert_eq!(implemented_names(text), vec!["run"]);
    }

    #[test]
    fn java_default_method_counts_as_implemented() {
        let text = "\
class Impl implements Api {
    public void run() {
    }
}";
        assert_eq!(implemented_names(text), vec!["run"]);
    }

    #[test]
    fn property_with_accessor_gets_a_body() {
        let members = vec![member("size", "val size: Int get", "property")];
        assert_eq!(
            stubs(&members, "", "TODO()"),
            "override val size: Int get { TODO() }"
        );
    }

    #[test]
    fn existing_override_prefix_is_not_doubled() {
        let members = vec![member("run", "override fun run()", "method")];
        assert_eq!(
            stubs(&members, "", "TODO()"),
            "override fun run() { TODO() }"
        );
    }

    #[test]
    fn missing_preserves_interface_order() {
        let interface_text = "\
interface Api {
    fun first()
    fun second()
    fun third()
}";
        let class_text = "\
class Impl : Api {
    override fun second() {
    }
}";
        let names: Vec<String> = missing(interface_text, class_text)
            .into_iter()
            .map(|member| member.name)
            .collect();
        assert_eq!(names, vec!["first", "third"]);
    }

    #[test]
    fn generic_params_reads_parameter_names() {
        assert_eq!(generic_params("<T : Comparable<T>>"), vec!["T"]);
        assert_eq!(
            generic_params("fun <K, V> put(key: K, value: V)"),
            vec!["K", "V"]
        );
        assert_eq!(generic_params("fun <out T : Any> get(): T"), vec!["T"]);
        assert_eq!(generic_params("fun <reified T> parse()"), vec!["T"]);
    }

    #[test]
    fn return_type_arguments_are_not_generic_params() {
        assert!(generic_params("fun get(): List<T>").is_empty());
        assert!(generic_params("class Foo : Base<String>").is_empty());
    }

    #[test]
    fn substitute_replaces_whole_identifiers() {
        let bindings = vec![("T".to_string(), "String".to_string())];
        assert_eq!(substitute("fun get(): T", &bindings), "fun get(): String");
        assert_eq!(
            substitute("fun put(item: T)", &bindings),
            "fun put(item: String)"
        );
        assert_eq!(
            substitute("fun text(): Text", &bindings),
            "fun text(): Text"
        );
    }

    #[test]
    fn substitute_drops_a_fully_bound_parameter_list() {
        let bindings = vec![("T".to_string(), "Int".to_string())];
        assert_eq!(
            substitute("fun <T : Comparable<T>> max(a: T): T", &bindings),
            "fun max(a: Int): Int"
        );
    }

    #[test]
    fn substitute_keeps_a_partially_bound_parameter_list() {
        let bindings = vec![("T".to_string(), "Int".to_string())];
        assert_eq!(
            substitute("fun <T, R> pair(first: T): R", &bindings),
            "fun <T, R> pair(first: Int): R"
        );
    }

    #[test]
    fn inherited_generic_substitutes_the_interface_argument() {
        let interface_text = "\
interface Base<T> {
    fun get(): T
    fun put(item: T)
}";
        let class_text = "\
class Foo : Base<String> {
    override fun get(): String {
        return \"\"
    }
}";
        let generated = inherited_generic(interface_text, class_text);
        assert_eq!(generated, vec!["override fun put(item: String) { TODO() }"]);
        assert!(compile_check(&generated[0]).is_empty());
    }

    #[test]
    fn inherited_generic_reads_java_implements() {
        let interface_text = "\
public interface Repo<K, V> {
    V find(K key);
}";
        let class_text = "\
public class MapRepo implements Repo<String, Integer> {
}";
        let generated = inherited_generic(interface_text, class_text);
        assert_eq!(generated.len(), 1);
        assert!(generated[0].contains("Integer find(String key)"));
    }

    #[test]
    fn compile_check_accepts_valid_stubs() {
        assert!(compile_check("override fun get(): List<String> { TODO() }").is_empty());
        assert!(compile_check("override val name: String").is_empty());
    }

    #[test]
    fn compile_check_reports_missing_override() {
        let problems = compile_check("fun get(): String { TODO() }");
        assert_eq!(problems.len(), 1);
        assert!(problems[0].contains("override"));
    }

    #[test]
    fn compile_check_reports_unbalanced_generics_and_braces() {
        let problems = compile_check("override fun get(): List<String { TODO()");
        assert!(problems.iter().any(|problem| problem.contains("generics")));
        assert!(problems.iter().any(|problem| problem.contains("braces")));
    }

    #[test]
    fn compile_check_reports_unbalanced_parentheses() {
        let problems = compile_check("override fun put(item: String { TODO() }");
        assert!(problems
            .iter()
            .any(|problem| problem.contains("parentheses")));
        assert!(compile_check("override fun put(item: String) { TODO() }").is_empty());
    }

    #[test]
    fn checked_stubs_cover_missing_interface_members() {
        let interface_text = "\
interface Listener {
    fun onStart()
    fun onStop()
    val name: String
}";
        let class_text = "\
class Impl : Listener {
    override fun onStart() {
    }
}";
        let generated = inherited_generic_checked(interface_text, class_text).expect("stubs");
        assert_eq!(generated.len(), 2);
        assert!(generated[0].contains("onStop"));
        assert!(generated[1].contains("name"));
        for stub in &generated {
            assert!(compile_check(stub).is_empty(), "{stub}");
        }
    }

    #[test]
    fn checked_inherited_generic_substitutes_and_compiles() {
        let interface_text = "\
interface Base<T> {
    fun put(item: T)
    fun get(): List<T>
}";
        let class_text = "\
class Foo : Base<String> {
    override fun get(): List<String> {
        return emptyList()
    }
}";
        assert_eq!(
            inherited_generic_checked(interface_text, class_text),
            Ok(vec!["override fun put(item: String) { TODO() }".to_string()])
        );
    }

    #[test]
    fn checked_inherited_generic_keeps_method_type_parameters() {
        let interface_text = "\
interface Base<T> {
    fun <R> map(value: R, key: T): R
}";
        let class_text = "class Foo : Base<String> {\n}";
        assert_eq!(
            inherited_generic_checked(interface_text, class_text),
            Ok(vec![
                "override fun <R> map(value: R, key: String): R { TODO() }".to_string()
            ])
        );
    }

    #[test]
    fn checked_inherited_generic_rejects_a_type_argument_count_mismatch() {
        let interface_text = "\
interface Base<T> {
    fun put(item: T)
}";
        let missing_argument =
            inherited_generic_checked(interface_text, "class Foo : Base {\n}").unwrap_err();
        assert!(missing_argument[0].contains("expected 1 type argument"));
        assert!(missing_argument[0].contains("found none"));

        let extra_argument =
            inherited_generic_checked(interface_text, "class Foo : Base<String, Int> {\n}")
                .unwrap_err();
        assert!(extra_argument[0].contains("expected 1 type argument"));
        assert!(extra_argument[0].contains("found 2"));
    }

    #[test]
    fn checked_inherited_generic_rejects_an_undeclared_type_parameter() {
        let interface_text = "\
interface Base<T> {
    fun put(item: T)
}";
        // T is used as the supertype argument but the class declares nothing.
        let problems =
            inherited_generic_checked(interface_text, "class Foo : Base<T> {\n}").unwrap_err();
        assert!(problems
            .iter()
            .any(|problem| problem.contains("unresolved type parameter 'T'")));

        // A class that declares T itself keeps the stub valid.
        assert!(inherited_generic_checked(interface_text, "class Foo<T> : Base<T> {\n}").is_ok());
    }

    #[test]
    fn checked_inherited_generic_reports_an_unbalanced_stub() {
        let interface_text = "\
interface Broken {
    fun items(): List<T
}";
        let problems =
            inherited_generic_checked(interface_text, "class Impl : Broken {\n}").unwrap_err();
        assert!(problems.iter().any(|problem| problem.contains("generics")));
    }

    #[test]
    fn checked_members_carry_the_substituted_signature() {
        let interface_text = "\
interface Base<T> {
    fun put(item: T)
}";
        let members =
            inherited_members_checked(interface_text, "class Foo : Base<String> {\n}").unwrap();
        assert_eq!(members.len(), 1);
        assert_eq!(members[0].name, "put");
        assert_eq!(members[0].signature, "fun put(item: String)");
        assert_eq!(
            stubs(&members, "    ", "TODO()"),
            "    override fun put(item: String) { TODO() }"
        );
    }

    #[test]
    fn stubs_checked_accepts_valid_stubs_and_reports_invalid_ones() {
        let members = vec![member("size", "fun size(): Int", "method")];
        assert_eq!(
            stubs_checked(&members, "    ", "TODO()"),
            Ok("    override fun size(): Int { TODO() }".to_string())
        );

        let broken = vec![member("broken", "fun broken(x: Int", "method")];
        let problems = stubs_checked(&broken, "", "TODO()").unwrap_err();
        assert!(problems
            .iter()
            .any(|problem| problem.contains("parentheses")));
    }
}
