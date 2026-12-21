//! Declaration ordering for class bodies.
//!
//! Android Studio's "Rearrange Code" action regroups class members by rule
//! while keeping the relative order inside each group. This module implements
//! that for the first class body in a file: [`parse`] finds member blocks,
//! [`rearrange`] rewrites the text, and [`group_members`]/[`summary`] expose
//! the grouping for previews. Line numbers are 1-based, matching the editor's
//! diagnostics.

/// Member groups in the order [`rearrange`] emits them.
const ORDER: [&str; 6] = [
    "field",
    "init",
    "constructor",
    "property",
    "companion",
    "method",
];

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
    "annotation",
];

/// One declaration block inside a class body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    /// Group name, one of [`order`].
    pub kind: String,
    /// Declared identifier (`init` and `constructor` use keywords).
    pub name: String,
    /// First line of the block, including an attached comment.
    pub start_line: usize,
    /// Last line of the block, inclusive.
    pub end_line: usize,
}

/// The configured group order.
pub fn order() -> Vec<&'static str> {
    ORDER.to_vec()
}

/// Group of a single declaration line, or `None` when it is not a declaration.
///
/// This is deliberately line-local: `parse` is what restricts "field" to the
/// class body outside function bodies.
pub fn classify(line: &str) -> Option<&'static str> {
    let trimmed = line.trim();
    if trimmed.is_empty() || is_comment_line(trimmed) || trimmed.starts_with('@') {
        return None;
    }
    let code = strip_modifiers(trimmed);
    // `companion object` first: a plain `object` is not a member.
    if let Some(rest) = word_rest(code, "companion") {
        if word_rest(rest.trim_start(), "object").is_some() {
            return Some("companion");
        }
    }
    if let Some(rest) = word_rest(code, "init") {
        if rest.trim_start().starts_with('{') {
            return Some("init");
        }
    }
    if let Some(rest) = word_rest(code, "constructor") {
        if rest.trim_start().starts_with('(') {
            return Some("constructor");
        }
    }
    if word_rest(code, "fun").is_some() {
        return Some("method");
    }
    if let Some(rest) = word_rest(code, "val").or_else(|| word_rest(code, "var")) {
        if has_inline_accessor(rest) {
            return Some("property");
        }
        return Some("field");
    }
    // Java-style field: `private int x;` (a parameter list means a method).
    if trimmed.ends_with(';') && trimmed.split_whitespace().count() >= 2 {
        match trimmed.find('(') {
            None => return Some("field"),
            // `int x = compute();` is still a field; `void foo();` is not.
            Some(paren) if trimmed[..paren].contains('=') => return Some("field"),
            Some(_) => {}
        }
    }
    // Secondary constructor written with the class name: `MainActivity(...)`.
    if is_class_name_call(code) {
        return Some("constructor");
    }
    None
}

/// Members of the first class body in `text`.
///
/// A member is a declaration line plus every line of its brace-balanced block,
/// so a multi-line method stays one member. Comment lines and single-line
/// annotations directly above a member fold into it (`start_line` points at the
/// first of them), which keeps a doc comment or `@Deprecated` travelling with
/// its declaration during a reorder.
pub fn parse(text: &str) -> Vec<Member> {
    let lines: Vec<&str> = text.lines().collect();
    let mut in_block_comment = false;
    let deltas: Vec<i32> = lines
        .iter()
        .map(|line| brace_delta(line, &mut in_block_comment))
        .collect();

    let mut members = Vec::new();
    let mut depth = 0i32;
    let mut class_seen = false;
    let mut class_body_depth: Option<i32> = None;
    let mut pending_prefix: Option<usize> = None;
    let mut index = 0;
    while index < lines.len() {
        let trimmed = lines[index].trim();
        match class_body_depth {
            None => {
                if !class_seen && depth == 0 && declares_class(trimmed) {
                    class_seen = true;
                }
                depth += deltas[index];
                if class_seen && deltas[index] > 0 {
                    // First opening brace after the class keyword starts the body.
                    class_body_depth = Some(depth);
                }
                index += 1;
            }
            Some(body_depth) => {
                if depth < body_depth {
                    break;
                }
                if depth > body_depth {
                    // Inside a member block or a nested class: not a member here.
                    depth += deltas[index];
                    index += 1;
                    continue;
                }
                if trimmed.is_empty() {
                    // A blank line ends prefix attachment.
                    pending_prefix = None;
                    depth += deltas[index];
                    index += 1;
                    continue;
                }
                if is_comment_line(trimmed) || trimmed.starts_with('@') {
                    if pending_prefix.is_none() {
                        pending_prefix = Some(index);
                    }
                    depth += deltas[index];
                    index += 1;
                    continue;
                }
                let Some(kind) = classify(trimmed) else {
                    // Nested class, call or closing brace: prefixes stop attaching.
                    pending_prefix = None;
                    depth += deltas[index];
                    index += 1;
                    continue;
                };
                let start = pending_prefix.take().unwrap_or(index);
                let mut end = index;
                let mut block_depth = 0i32;
                let mut saw_accessor = false;
                loop {
                    block_depth += deltas[end];
                    let next_is_accessor = end + 1 < lines.len()
                        && matches!(kind, "field" | "property")
                        && starts_accessor(lines[end + 1].trim());
                    if block_depth <= 0 && !next_is_accessor {
                        break;
                    }
                    if next_is_accessor {
                        saw_accessor = true;
                    }
                    end += 1;
                    if end >= lines.len() {
                        end = lines.len() - 1;
                        break;
                    }
                }
                // `val x: Int` followed by `get()` is one property, not a field plus noise.
                let final_kind = if saw_accessor { "property" } else { kind };
                for delta in &deltas[index..=end] {
                    depth += *delta;
                }
                members.push(Member {
                    kind: final_kind.to_string(),
                    name: member_name(final_kind, trimmed),
                    start_line: start + 1,
                    end_line: end + 1,
                });
                index = end + 1;
            }
        }
    }
    members
}

/// Stable reorder of the members by group order.
///
/// Each member's full block moves as one piece; lines that are not part of a
/// member (class header, blank lines, closing brace) stay where they were.
pub fn rearrange(text: &str) -> String {
    let members = parse(text);
    if members.len() < 2 {
        return text.to_string();
    }
    let lines: Vec<&str> = text.lines().collect();
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut ranked: Vec<usize> = (0..members.len()).collect();
    // `sort_by_key` is stable, so equal groups keep their source order.
    ranked.sort_by_key(|&index| group_rank(&members[index].kind));

    let mut out: Vec<&str> = Vec::with_capacity(lines.len());
    let mut slot = 0;
    let mut index = 0;
    while index < lines.len() {
        if slot < members.len() && index + 1 == members[slot].start_line {
            let source = &members[ranked[slot]];
            out.extend_from_slice(&lines[source.start_line - 1..source.end_line]);
            index = members[slot].end_line;
            slot += 1;
        } else {
            out.push(lines[index]);
            index += 1;
        }
    }
    let mut result = out.join(newline);
    if text.ends_with('\n') {
        result.push_str(newline);
    }
    result
}

/// Members grouped by kind in [`order`], skipping empty groups.
pub fn group_members(members: &[Member]) -> Vec<(String, Vec<&Member>)> {
    ORDER
        .iter()
        .filter_map(|kind| {
            let group: Vec<&Member> = members
                .iter()
                .filter(|member| member.kind == *kind)
                .collect();
            if group.is_empty() {
                None
            } else {
                Some(((*kind).to_string(), group))
            }
        })
        .collect()
}

/// One-line overview: `12 member(s): 4 field, 2 method, ...`.
pub fn summary(members: &[Member]) -> String {
    let groups = group_members(members);
    if groups.is_empty() {
        return format!("{} member(s)", members.len());
    }
    let counts: Vec<String> = groups
        .iter()
        .map(|(kind, group)| format!("{} {}", group.len(), kind))
        .collect();
    format!("{} member(s): {}", members.len(), counts.join(", "))
}

/// Position of `kind` in [`ORDER`]; unknown kinds sort last.
fn group_rank(kind: &str) -> usize {
    ORDER
        .iter()
        .position(|group| *group == kind)
        .unwrap_or(ORDER.len())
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

/// Whether a line opens the first class body (class/object header).
fn declares_class(trimmed: &str) -> bool {
    if trimmed.is_empty() || is_comment_line(trimmed) || trimmed.starts_with('@') {
        return false;
    }
    let code = strip_modifiers(trimmed);
    word_rest(code, "class").is_some() || word_rest(code, "object").is_some()
}

/// `true` for a constructor written as `ClassName(...)`.
fn is_class_name_call(code: &str) -> bool {
    match code.chars().next() {
        Some(first) if first.is_ascii_uppercase() => {}
        _ => return false,
    }
    let end = code
        .find(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
        .unwrap_or(code.len());
    code[end..].trim_start().starts_with('(')
}

/// `true` when the `get`/`set` accessor appears before any initializer `=`.
fn has_inline_accessor(rest: &str) -> bool {
    let before_assign = rest.split('=').next().unwrap_or(rest);
    before_assign.contains("get(")
        || before_assign.contains("get (")
        || before_assign.contains("set(")
        || before_assign.contains("set (")
}

/// Whether a line is a property accessor (`get(...)` / `set(...)`).
fn starts_accessor(line: &str) -> bool {
    let code = strip_modifiers(line);
    ["get", "set"].iter().any(|word| {
        word_rest(code, word)
            .map(|rest| rest.trim_start().starts_with('('))
            .unwrap_or(false)
    })
}

/// Leading identifier of `text`, empty when there is none.
fn identifier(text: &str) -> &str {
    let text = text.trim_start();
    let end = text
        .find(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
        .unwrap_or(text.len());
    &text[..end]
}

/// Declared name for a classified member line.
fn member_name(kind: &str, line: &str) -> String {
    let code = strip_modifiers(line.trim());
    match kind {
        "init" => "init".to_string(),
        "companion" => {
            let rest = word_rest(code, "companion").unwrap_or(code).trim_start();
            let rest = word_rest(rest, "object").unwrap_or(rest).trim_start();
            let name = identifier(rest);
            if name.is_empty() {
                "companion".to_string()
            } else {
                name.to_string()
            }
        }
        "constructor" => {
            if word_rest(code, "constructor").is_some() {
                "constructor".to_string()
            } else {
                identifier(code).to_string()
            }
        }
        "method" => callable_name(word_rest(code, "fun").unwrap_or(code)),
        "field" | "property" => {
            if let Some(rest) = word_rest(code, "val").or_else(|| word_rest(code, "var")) {
                identifier(rest).to_string()
            } else {
                java_field_name(code)
            }
        }
        _ => String::new(),
    }
}

/// Name after `fun`, keeping the last receiver segment (`List<T>.foo` -> `foo`).
fn callable_name(rest: &str) -> String {
    let head = rest.split('(').next().unwrap_or(rest).trim();
    let tail = head
        .split(|ch: char| ch == '.' || ch.is_whitespace() || ch == '>')
        .rfind(|part| !part.is_empty())
        .unwrap_or(head);
    tail.trim_start_matches('<').to_string()
}

/// Last identifier of a Java field declaration.
fn java_field_name(code: &str) -> String {
    let before_semicolon = code.trim_end_matches(';');
    let before_assign = before_semicolon
        .split('=')
        .next()
        .unwrap_or(before_semicolon);
    let last = before_assign.split_whitespace().last().unwrap_or("");
    identifier(last).to_string()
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
    fn order_is_the_configured_group_sequence() {
        assert_eq!(
            order(),
            vec![
                "field",
                "init",
                "constructor",
                "property",
                "companion",
                "method"
            ]
        );
    }

    #[test]
    fn classify_recognizes_each_member_kind() {
        assert_eq!(classify("val x = 1"), Some("field"));
        assert_eq!(classify("var y: Int"), Some("field"));
        assert_eq!(classify("private int x;"), Some("field"));
        assert_eq!(classify("init {"), Some("init"));
        assert_eq!(classify("constructor(x: Int)"), Some("constructor"));
        assert_eq!(classify("MainActivity()"), Some("constructor"));
        assert_eq!(classify("val x get() = 1"), Some("property"));
        assert_eq!(classify("companion object"), Some("companion"));
        assert_eq!(classify("fun foo() {"), Some("method"));
        assert_eq!(classify("override fun toString() = \"x\""), Some("method"));
    }

    #[test]
    fn classify_ignores_non_declarations() {
        assert_eq!(classify(""), None);
        assert_eq!(classify("// val x = 1"), None);
        assert_eq!(classify("class Foo {"), None);
        assert_eq!(classify("}"), None);
        assert_eq!(classify("println(x)"), None);
    }

    #[test]
    fn classify_treats_initializer_lookup_as_field() {
        // `get(` after `=` is a call on the initializer, not an accessor.
        assert_eq!(classify("val x = list.get(0)"), Some("field"));
    }

    #[test]
    fn parse_finds_two_members() {
        let text = "class Foo {\n    val a = 1\n    fun b() {}\n}\n";
        let members = parse(text);
        assert_eq!(members.len(), 2);
        assert_eq!(members[0].kind, "field");
        assert_eq!(members[0].name, "a");
        assert_eq!((members[0].start_line, members[0].end_line), (2, 2));
        assert_eq!(members[1].kind, "method");
        assert_eq!(members[1].name, "b");
        assert_eq!((members[1].start_line, members[1].end_line), (3, 3));
    }

    #[test]
    fn parse_keeps_a_multiline_method_as_one_member() {
        let text = "class Foo {\n    fun big() {\n        val inner = 1\n        if (inner > 0) {\n            println(inner)\n        }\n    }\n    val after = 2\n}\n";
        let members = parse(text);
        assert_eq!(members.len(), 2);
        assert_eq!(members[0].kind, "method");
        assert_eq!((members[0].start_line, members[0].end_line), (2, 7));
        assert_eq!(members[1].kind, "field");
        assert_eq!(members[1].start_line, 8);
    }

    #[test]
    fn parse_attaches_a_leading_comment() {
        let text = "class Foo {\n    // keep me\n    val a = 1\n}\n";
        let members = parse(text);
        assert_eq!(members.len(), 1);
        assert_eq!(members[0].start_line, 2);
        assert_eq!(members[0].end_line, 3);
    }

    #[test]
    fn parse_folds_accessor_lines_into_the_property() {
        let text = "class Foo {\n    val x: Int\n        get() = 1\n    fun y() {}\n}\n";
        let members = parse(text);
        assert_eq!(members.len(), 2);
        assert_eq!(members[0].kind, "property");
        assert_eq!((members[0].start_line, members[0].end_line), (2, 3));
    }

    #[test]
    fn rearrange_moves_fields_before_methods() {
        let text = "class Foo {\n    fun b() {}\n    val a = 1\n}\n";
        let expected = "class Foo {\n    val a = 1\n    fun b() {}\n}\n";
        assert_eq!(rearrange(text), expected);
    }

    #[test]
    fn rearrange_groups_fields_before_constructors() {
        let text = "class Foo {\n    constructor(x: Int)\n    val b = 2\n    init {\n        println(b)\n    }\n    val a = 1\n}\n";
        let expected = "class Foo {\n    val b = 2\n    val a = 1\n    init {\n        println(b)\n    }\n    constructor(x: Int)\n}\n";
        assert_eq!(rearrange(text), expected);
    }

    #[test]
    fn rearrange_puts_every_group_in_configured_order() {
        let text = "class Foo {\n    fun m() {}\n    companion object {\n    }\n    val p get() = 1\n    constructor()\n    init {\n    }\n    val f = 1\n}\n";
        let expected = "class Foo {\n    val f = 1\n    init {\n    }\n    constructor()\n    val p get() = 1\n    companion object {\n    }\n    fun m() {}\n}\n";
        assert_eq!(rearrange(text), expected);
    }

    #[test]
    fn rearrange_twice_is_the_same() {
        let text = "class Foo {\n    fun b() {}\n    val a = 1\n}\n";
        let once = rearrange(text);
        assert_eq!(rearrange(&once), once);
    }

    #[test]
    fn parse_attaches_annotations_and_rearrange_moves_them() {
        let text = "class Foo {\n    fun b() {}\n    @Deprecated(\"old\")\n    // use a instead\n    val a = 1\n}\n";
        let members = parse(text);
        assert_eq!(members.len(), 2);
        assert_eq!((members[1].start_line, members[1].end_line), (3, 5));
        assert_eq!(
            rearrange(text),
            "class Foo {\n    @Deprecated(\"old\")\n    // use a instead\n    val a = 1\n    fun b() {}\n}\n"
        );
    }

    #[test]
    fn rearrange_is_stable_within_a_group() {
        let text = "class Foo {\n    fun first() {}\n    val a = 1\n    fun second() {}\n    val b = 2\n}\n";
        let expected = "class Foo {\n    val a = 1\n    val b = 2\n    fun first() {}\n    fun second() {}\n}\n";
        assert_eq!(rearrange(text), expected);
    }

    #[test]
    fn group_members_lists_only_non_empty_groups_in_order() {
        let text = "class Foo {\n    fun b() {}\n    val a = 1\n    fun c() {}\n}\n";
        let members = parse(text);
        let groups = group_members(&members);
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].0, "field");
        assert_eq!(groups[0].1.len(), 1);
        assert_eq!(groups[1].0, "method");
        assert_eq!(groups[1].1.len(), 2);
    }

    #[test]
    fn summary_counts_members_by_group() {
        let text = "class Foo {\n    fun b() {}\n    val a = 1\n    fun c() {}\n}\n";
        let text_summary = summary(&parse(text));
        assert_eq!(text_summary, "3 member(s): 1 field, 2 method");
    }

    #[test]
    fn parse_without_a_class_is_empty() {
        assert!(parse("fun top() {}\nval x = 1\n").is_empty());
        assert_eq!(rearrange("fun top() {}\n"), "fun top() {}\n");
        assert_eq!(summary(&[]), "0 member(s)");
    }
}
