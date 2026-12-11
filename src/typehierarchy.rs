//! Type hierarchy for the editor's Type Hierarchy view (RS-045).
//!
//! Kotlin declares supertypes after a colon (`class A : B(), C`), Java after
//! `extends` / `implements`; `interface`, `object` and `enum` follow the same
//! shapes. The view matches types by simple name, so parsing strips generics,
//! constructor calls and package qualifiers (`List<X>`, `B()`, `a.b.B` become
//! `List`, `B`, `B`).

use std::collections::{HashSet, VecDeque};

/// One type declaration found in a source file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeDecl {
    pub name: String,
    pub supertypes: Vec<String>,
    pub path: String,
    pub line: usize,
}

/// Parse every `class` / `interface` / `object` / `enum` declaration in `text`.
///
/// `path` is stored verbatim on each declaration; `line` is 1-based.
pub fn parse_declarations(path: &str, text: &str) -> Vec<TypeDecl> {
    let tokens = tokenize(text);
    let mut decls = Vec::new();
    let mut i = 0;

    while i < tokens.len() {
        // `Foo::class` and `Foo.class` are member accesses, not declarations.
        let prev = i.checked_sub(1).map(|p| tokens[p].text);
        if is_decl_keyword(tokens[i].text) && prev != Some(".") && prev != Some(":") {
            if let Some((decl, next)) = parse_declaration(&tokens, i, path) {
                decls.push(decl);
                // Resume at the clause terminator so nested types in the body
                // are still discovered by the same scan.
                i = next;
                continue;
            }
        }
        i += 1;
    }

    decls
}

/// All transitive supertypes of `name`, breadth-first in declaration order.
///
/// `name` itself is never returned, even when the hierarchy has a cycle.
pub fn supertypes<'a>(decls: &'a [TypeDecl], name: &str) -> Vec<&'a str> {
    let mut out: Vec<&'a str> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut queue: VecDeque<&'a str> = VecDeque::new();
    seen.insert(name.to_string());

    // Seed with the direct parents of every declaration carrying this name
    // (nested types can share a simple name).
    for decl in decls.iter().filter(|d| d.name == name) {
        for sup in &decl.supertypes {
            if seen.insert(sup.clone()) {
                out.push(sup.as_str());
                queue.push_back(sup.as_str());
            }
        }
    }

    while let Some(current) = queue.pop_front() {
        for decl in decls.iter().filter(|d| d.name == current) {
            for sup in &decl.supertypes {
                if seen.insert(sup.clone()) {
                    out.push(sup.as_str());
                    queue.push_back(sup.as_str());
                }
            }
        }
    }

    out
}

/// All transitive subtypes of `name`, breadth-first in declaration order.
///
/// `name` itself is never returned, even when the hierarchy has a cycle.
pub fn subtypes<'a>(decls: &'a [TypeDecl], name: &str) -> Vec<&'a str> {
    let mut out: Vec<&'a str> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut queue: VecDeque<String> = VecDeque::new();
    seen.insert(name.to_string());
    queue.push_back(name.to_string());

    while let Some(current) = queue.pop_front() {
        for decl in decls {
            let is_child = decl.supertypes.iter().any(|sup| sup == &current);
            if is_child && seen.insert(decl.name.clone()) {
                out.push(decl.name.as_str());
                queue.push_back(decl.name.clone());
            }
        }
    }

    out
}

/// First declaration named `name`, or `None` when the name is not declared.
pub fn declaration<'a>(decls: &'a [TypeDecl], name: &str) -> Option<&'a TypeDecl> {
    decls.iter().find(|d| d.name == name)
}

/// A word or single punctuation character, with its 1-based source line.
#[derive(Debug, Clone, Copy)]
struct Token<'a> {
    text: &'a str,
    line: usize,
}

fn is_ident_start(c: char) -> bool {
    c.is_alphabetic() || c == '_' || c == '$'
}

fn is_ident_continue(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}

fn is_identifier(text: &str) -> bool {
    let mut chars = text.chars();
    match chars.next() {
        Some(c) if is_ident_start(c) => chars.all(is_ident_continue),
        _ => false,
    }
}

fn is_decl_keyword(text: &str) -> bool {
    matches!(text, "class" | "interface" | "object" | "enum")
}

/// Split source into tokens, dropping comments, strings and char literals.
///
/// Declarations are recognized from keywords, so text inside a comment or a
/// string must never produce one.
fn tokenize(text: &str) -> Vec<Token<'_>> {
    let mut tokens = Vec::new();
    let mut chars = text.char_indices().peekable();
    let mut line = 1;

    while let Some((i, c)) = chars.next() {
        match c {
            '\n' => line += 1,
            c if c.is_whitespace() => {}
            '/' if chars.peek().map(|&(_, n)| n) == Some('/') => {
                while let Some((_, n)) = chars.next() {
                    if n == '\n' {
                        line += 1;
                        break;
                    }
                }
            }
            '/' if chars.peek().map(|&(_, n)| n) == Some('*') => {
                chars.next();
                // Block comments do not nest in Java or Kotlin.
                let mut prev = '\0';
                for (_, n) in chars.by_ref() {
                    if n == '\n' {
                        line += 1;
                    }
                    if prev == '*' && n == '/' {
                        break;
                    }
                    prev = n;
                }
            }
            '"' => {
                // Kotlin raw strings open with three quotes.
                let mut raw = false;
                if matches!(chars.peek(), Some(&(_, '"'))) {
                    chars.next();
                    if matches!(chars.peek(), Some(&(_, '"'))) {
                        chars.next();
                        raw = true;
                    }
                }
                if raw {
                    let mut quotes = 0;
                    for (_, n) in chars.by_ref() {
                        if n == '\n' {
                            line += 1;
                        }
                        if n == '"' {
                            quotes += 1;
                            if quotes == 3 {
                                break;
                            }
                        } else {
                            quotes = 0;
                        }
                    }
                } else {
                    let mut escaped = false;
                    for (_, n) in chars.by_ref() {
                        if n == '\n' {
                            line += 1;
                        }
                        if escaped {
                            escaped = false;
                            continue;
                        }
                        match n {
                            '\\' => escaped = true,
                            '"' => break,
                            _ => {}
                        }
                    }
                }
            }
            '\'' => {
                let mut escaped = false;
                for (_, n) in chars.by_ref() {
                    if escaped {
                        escaped = false;
                        continue;
                    }
                    match n {
                        '\\' => escaped = true,
                        '\'' => break,
                        _ => {}
                    }
                }
            }
            c if is_ident_start(c) => {
                let start = i;
                let mut end = i + c.len_utf8();
                while let Some(&(j, n)) = chars.peek() {
                    if is_ident_continue(n) {
                        end = j + n.len_utf8();
                        chars.next();
                    } else {
                        break;
                    }
                }
                tokens.push(Token {
                    text: &text[start..end],
                    line,
                });
            }
            _ => {
                let end = i + c.len_utf8();
                tokens.push(Token {
                    text: &text[i..end],
                    line,
                });
            }
        }
    }

    tokens
}

/// Index just past the bracket that closes the one opened at `start`.
///
/// Tracks nesting; a `->` arrow is not treated as a closing angle bracket.
fn skip_balanced(tokens: &[Token<'_>], start: usize, open: &str, close: &str) -> usize {
    let mut depth = 0usize;
    let mut i = start;

    while let Some(token) = tokens.get(i) {
        if token.text == open {
            depth += 1;
        } else if token.text == close {
            let arrow = close == ">" && i > 0 && tokens[i - 1].text == "-";
            if !arrow {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return i + 1;
                }
            }
        }
        i += 1;
    }

    i
}

/// Index just past an annotation (`@Name` plus optional argument list).
fn skip_annotation(tokens: &[Token<'_>], start: usize) -> usize {
    let mut i = start + 2;
    if tokens.get(i).map(|t| t.text) == Some("(") {
        i = skip_balanced(tokens, i, "(", ")");
    }
    i
}

/// Parse one declaration starting at the keyword token `start`.
///
/// Returns the declaration and the index of the token where its header ends
/// (typically `{`), so the caller can keep scanning the body.
fn parse_declaration(
    tokens: &[Token<'_>],
    start: usize,
    path: &str,
) -> Option<(TypeDecl, usize)> {
    let mut i = start;

    // Kotlin spells enums `enum class E`; the class token is the declaration.
    if tokens[i].text == "enum" && tokens.get(i + 1).map(|t| t.text) == Some("class") {
        i += 1;
    }

    let name = tokens.get(i + 1)?;
    if !is_identifier(name.text) {
        // Anonymous object (`object : Runnable`) has no name to index.
        return None;
    }
    let name = name.text.to_string();
    let line = tokens[start].line;
    i += 2;

    // Skip type parameters, the primary constructor and any annotations
    // between the name and the supertype clause.
    loop {
        match tokens.get(i).map(|t| t.text) {
            Some("<") => i = skip_balanced(tokens, i, "<", ">"),
            Some("(") => i = skip_balanced(tokens, i, "(", ")"),
            Some("@") => i = skip_annotation(tokens, i),
            Some("constructor") => i += 1,
            _ => break,
        }
    }

    let mut supertypes = Vec::new();
    loop {
        match tokens.get(i).map(|t| t.text) {
            Some(":") => {
                i += 1;
                // Kotlin list: comma separated, ends at the body or `where`.
                loop {
                    let end = entry_end(tokens, i, &[",", "{", "}", "where"]);
                    if let Some(name) = normalize_supertype(&tokens[i..end]) {
                        supertypes.push(name);
                    }
                    i = end;
                    if tokens.get(i).map(|t| t.text) == Some(",") {
                        i += 1;
                    } else {
                        break;
                    }
                }
            }
            Some("extends") | Some("implements") => {
                i += 1;
                // Java list: `implements` starts its own clause.
                loop {
                    let end =
                        entry_end(tokens, i, &[",", "{", "}", "extends", "implements", "permits"]);
                    if let Some(name) = normalize_supertype(&tokens[i..end]) {
                        supertypes.push(name);
                    }
                    i = end;
                    if tokens.get(i).map(|t| t.text) == Some(",") {
                        i += 1;
                    } else {
                        break;
                    }
                }
            }
            _ => break,
        }
    }

    Some((
        TypeDecl {
            name,
            supertypes,
            path: path.to_string(),
            line,
        },
        i,
    ))
}

/// End of one supertype entry, ignoring separators nested in `<...>` / `(...)`.
fn entry_end(tokens: &[Token<'_>], start: usize, stop: &[&str]) -> usize {
    let mut i = start;
    let mut depth = 0usize;

    while let Some(token) = tokens.get(i) {
        // A supertype list only continues on the next line after `:` or `,`;
        // otherwise the clause ended and the following line is new code.
        if i > start && depth == 0 {
            let prev = tokens[i - 1];
            if token.line != prev.line && prev.text != "," && prev.text != ":" {
                break;
            }
        }
        match token.text {
            "<" | "(" | "[" => depth += 1,
            ">" | ")" | "]" => depth = depth.saturating_sub(1),
            _ if depth == 0 && stop.contains(&token.text) => break,
            _ => {}
        }
        i += 1;
    }

    i
}

/// Reduce one supertype entry to the simple name used for matching.
///
/// Drops annotations, generics, constructor arguments, nullability and Kotlin
/// delegation, then keeps the last dotted segment.
fn normalize_supertype(tokens: &[Token<'_>]) -> Option<String> {
    let mut i = 0;
    while tokens.get(i).map(|t| t.text) == Some("@") {
        i = skip_annotation(tokens, i);
    }

    // `B by delegate` names B, not the delegate.
    let end = tokens[i..]
        .iter()
        .position(|t| t.text == "by")
        .map(|p| i + p)
        .unwrap_or(tokens.len());

    let mut name = String::new();
    let mut depth = 0usize;
    for token in &tokens[i..end] {
        match token.text {
            "<" | "(" | "[" => depth += 1,
            ">" | ")" | "]" => depth = depth.saturating_sub(1),
            _ if depth > 0 => {}
            // Nullability, star projections and platform types are not part
            // of the name the hierarchy view matches on.
            "?" | "*" | "!" => {}
            _ => name.push_str(token.text),
        }
    }

    let simple = name.rsplit('.').next().unwrap_or("").trim();
    if simple.is_empty() || !is_identifier(simple) {
        return None;
    }
    Some(simple.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> Vec<TypeDecl> {
        parse_declarations("Sample.kt", text)
    }

    #[test]
    fn simple_class_extends() {
        let decls = parse("public class Dog extends Animal {}\n");

        assert_eq!(decls.len(), 1);
        assert_eq!(decls[0].name, "Dog");
        assert_eq!(decls[0].supertypes, vec!["Animal"]);
        assert_eq!(decls[0].path, "Sample.kt");
        assert_eq!(decls[0].line, 1);
    }

    #[test]
    fn kotlin_interface_list() {
        let decls = parse("class Button : View(), Clickable, Focusable {\n");

        assert_eq!(
            decls[0].supertypes,
            vec!["View", "Clickable", "Focusable"]
        );
    }

    #[test]
    fn generic_supertype_is_reduced_to_raw_name() {
        let decls = parse("class Repo : Base<Item>(), java.util.ArrayList<String>() {}\n");

        assert_eq!(decls[0].supertypes, vec!["Base", "ArrayList"]);
    }

    #[test]
    fn transitive_chain_in_first_seen_order() {
        let decls = parse(
            "\
class C : B
class B : A
class A
",
        );

        assert_eq!(supertypes(&decls, "C"), vec!["B", "A"]);
        assert_eq!(subtypes(&decls, "A"), vec!["B", "C"]);
    }

    #[test]
    fn cycle_between_two_types_terminates() {
        let decls = parse("class A : B\nclass B : A\n");

        assert_eq!(supertypes(&decls, "A"), vec!["B"]);
        assert_eq!(subtypes(&decls, "A"), vec!["B"]);
    }

    #[test]
    fn unknown_name_has_empty_hierarchy() {
        let decls = parse("class A : B\n");

        assert!(supertypes(&decls, "Missing").is_empty());
        assert!(subtypes(&decls, "Missing").is_empty());
        assert!(declaration(&decls, "Missing").is_none());
    }

    #[test]
    fn subtype_of_interface() {
        let decls = parse(
            "\
interface Shape
class Circle : Shape
class Square : Shape
class RoundCircle : Circle
",
        );

        assert_eq!(
            subtypes(&decls, "Shape"),
            vec!["Circle", "Square", "RoundCircle"]
        );
    }

    #[test]
    fn declaration_lookup_returns_first_match() {
        let decls = parse("class A : B\ninterface B\n");

        let a = declaration(&decls, "A").unwrap();
        assert_eq!(a.name, "A");
        assert_eq!(a.supertypes, vec!["B"]);
        assert_eq!(
            declaration(&decls, "B").unwrap().supertypes,
            Vec::<String>::new()
        );
    }

    #[test]
    fn java_extends_and_implements() {
        let decls = parse("class MyView extends View implements Clickable, Focusable {}\n");

        assert_eq!(
            decls[0].supertypes,
            vec!["View", "Clickable", "Focusable"]
        );
    }

    #[test]
    fn multiline_kotlin_supertype_list() {
        let decls = parse(
            "\
class Screen :
    BaseScreen(),
    Observer,
    java.io.Closeable {
",
        );

        assert_eq!(
            decls[0].supertypes,
            vec!["BaseScreen", "Observer", "Closeable"]
        );
    }

    #[test]
    fn comments_and_strings_do_not_declare_types() {
        let decls = parse(
            "\
// class Fake : Nothing
/* interface AlsoFake */
val label = \"class InsideString\"
class Real
",
        );

        assert_eq!(decls.len(), 1);
        assert_eq!(decls[0].name, "Real");
    }

    #[test]
    fn object_and_enum_declarations() {
        let decls = parse(
            "\
object Singleton : Base()
enum class Color : Named, Comparable<Color> { RED }
companion object Helper
",
        );

        let names: Vec<&str> = decls.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(names, vec!["Singleton", "Color", "Helper"]);
        assert_eq!(decls[1].supertypes, vec!["Named", "Comparable"]);
    }

    #[test]
    fn class_member_access_is_not_a_declaration() {
        let decls = parse("val k = Foo::class\nval c = Bar.class\n");

        assert!(decls.is_empty());
    }

    #[test]
    fn anonymous_object_has_no_name() {
        let decls = parse("val r = object : Runnable {\n    override fun run() {}\n}\n");

        assert!(decls.is_empty());
    }
}
