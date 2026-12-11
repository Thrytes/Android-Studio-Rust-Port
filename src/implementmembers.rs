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
    if name.chars().next().map_or(false, is_ident_start) {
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
    if name.chars().next().map_or(false, is_ident_start) {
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
    chars.next().map_or(false, is_ident_start) && chars.all(is_ident_continue)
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
}
