//! Preview refactoring conflicts before moving a member (parity item RS-480).
//!
//! Moving a member into a class that already inherits a member with the same
//! name would silently hide the inherited declaration. This module parses the
//! declarations and the class hierarchy out of Java/Kotlin source text, then
//! reports every conflicting declaration with its owning class and 1-based
//! line so the move can be inspected before anything is edited.
//!
//! The parser is heuristic, not a compiler: comments and string contents are
//! blanked first, braces decide which class body a member belongs to, and only
//! the common Kotlin/Java declaration shapes are recognized. Packages and
//! overloads are not resolved; types are matched by simple name.

use std::collections::{BTreeMap, BTreeSet, HashSet, VecDeque};

/// One declaration: a class itself, or a member (method/field) it owns.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Decl {
    /// Owning class; a class declaration owns itself.
    pub class: String,
    /// Declared identifier.
    pub name: String,
    /// 1-based source line.
    pub line: usize,
}

/// One open class body while scanning braces.
struct Frame {
    name: String,
    /// Brace depth inside the body; members sit exactly at this depth.
    body_depth: i32,
}

/// A class header seen without its opening brace yet.
struct Pending {
    name: String,
    /// Unclosed `(` on the header, so a constructor parameter list continues.
    paren: i32,
    /// Unclosed `<` on the header, so a generic list continues.
    angle: i32,
}

/// Class declarations and their member names, sorted by class, name, line.
///
/// A class declaration is reported as `Decl { class: name, name, line }`.
/// Members are attributed to the innermost class body that contains them;
/// local variables inside method bodies are not members.
pub fn parse(text: &str) -> Vec<Decl> {
    let mut decls = Vec::new();
    let mut depth = 0i32;
    let mut paren = 0i32;
    let mut frames: Vec<Frame> = Vec::new();
    let mut pending: Option<Pending> = None;

    for (index, line) in masked_lines(text).iter().enumerate() {
        let line_no = index + 1;

        // A body-less declaration must not capture the next function body, so
        // a pending header only survives lines that still look like its tail.
        if let Some(header) = &pending {
            if header.paren == 0 && header.angle == 0 && !continues_header(line) {
                pending = None;
            }
        }

        let class = find_class_decl(line);
        if let Some((name, _)) = &class {
            decls.push(Decl {
                class: name.clone(),
                name: name.clone(),
                line: line_no,
            });
            pending = Some(Pending {
                name: name.clone(),
                paren: 0,
                angle: 0,
            });
        }

        // Members sit one brace level inside the class body; lines inside a
        // parameter list or a method body are not member declarations.
        let in_body = frames
            .last()
            .map_or(false, |frame| frame.body_depth == depth);
        if in_body && class.is_none() && paren == 0 {
            let owner = frames
                .last()
                .map(|frame| frame.name.clone())
                .unwrap_or_default();
            for name in members_on(line, &owner) {
                decls.push(Decl {
                    class: owner.clone(),
                    name,
                    line: line_no,
                });
            }
        }

        for ch in line.chars() {
            match ch {
                '(' => paren += 1,
                ')' => paren = (paren - 1).max(0),
                '{' => {
                    depth += 1;
                    if let Some(header) = pending.take() {
                        frames.push(Frame {
                            name: header.name,
                            body_depth: depth,
                        });
                    }
                }
                '}' => {
                    depth = (depth - 1).max(0);
                    while frames.last().map_or(false, |frame| frame.body_depth > depth) {
                        frames.pop();
                    }
                }
                _ => {}
            }
        }

        // The header's own nesting decides whether the next line can still be
        // part of it (a constructor parameter or a generic argument list).
        if let Some(header) = &mut pending {
            for ch in line.chars() {
                match ch {
                    '(' => header.paren += 1,
                    ')' => header.paren -= 1,
                    '<' => header.angle += 1,
                    '>' => header.angle -= 1,
                    _ => {}
                }
            }
            header.paren = header.paren.max(0);
            header.angle = header.angle.max(0);
        }
    }

    decls.sort_by(|a, b| (&a.class, &a.name, a.line).cmp(&(&b.class, &b.name, b.line)));
    decls.dedup();
    decls
}

/// Superclass list of every class in `text`, sorted by class name.
///
/// Kotlin `class A : B, C` and Java `class A extends B implements C` both
/// produce `(A, [B, C])`. Only simple names are kept, in source order.
pub fn hierarchy(text: &str) -> Vec<(String, Vec<String>)> {
    let mut map: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for line in masked_lines(text) {
        let Some((name, end)) = find_class_decl(&line) else {
            continue;
        };
        let parents = supertypes(&line[end..]);
        let entry = map.entry(name).or_default();
        for parent in parents {
            if !entry.contains(&parent) {
                entry.push(parent);
            }
        }
    }
    map.into_iter().collect()
}

/// Direct plus transitive parents of `class`, first-seen order.
///
/// Breadth-first so direct parents come before their own parents. The class
/// itself is never returned, even when the hierarchy has a cycle.
pub fn ancestors(hierarchy: &[(String, Vec<String>)], class: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut queue: VecDeque<String> = VecDeque::new();
    seen.insert(class.to_string());

    // Every entry carrying the name contributes its parents: nested types can
    // share a simple name and the index does not resolve packages.
    for (name, parents) in hierarchy {
        if name == class {
            for parent in parents {
                if seen.insert(parent.clone()) {
                    out.push(parent.clone());
                    queue.push_back(parent.clone());
                }
            }
        }
    }

    while let Some(current) = queue.pop_front() {
        for (name, parents) in hierarchy {
            if name == &current {
                for parent in parents {
                    if seen.insert(parent.clone()) {
                        out.push(parent.clone());
                        queue.push_back(parent.clone());
                    }
                }
            }
        }
    }
    out
}

/// Conflicts for moving member `name` from `from` into `to`.
///
/// Labels look like `to.name (declared in Ancestor at line N)` and cover every
/// declaration in `to` or one of its ancestors. The moved declaration itself
/// is excluded, otherwise moving a member into a subclass that inherits it
/// would always report a conflict with its own source.
pub fn conflicts(
    decls: &[Decl],
    hierarchy: &[(String, Vec<String>)],
    from: &str,
    to: &str,
    name: &str,
) -> Vec<String> {
    let mut owners = vec![to.to_string()];
    owners.extend(ancestors(hierarchy, to));

    let mut out: BTreeSet<String> = BTreeSet::new();
    for decl in decls {
        if decl.name != name {
            continue;
        }
        if decl.class == from {
            continue;
        }
        if !owners.contains(&decl.class) {
            continue;
        }
        out.insert(format!(
            "{}.{} (declared in {} at line {})",
            to, name, decl.class, decl.line
        ));
    }
    out.into_iter().collect()
}

/// Human-readable preview of a member move: `2 conflict(s): ...` or
/// `no conflicts`.
pub fn preview(
    decls: &[Decl],
    hierarchy: &[(String, Vec<String>)],
    from: &str,
    to: &str,
    name: &str,
) -> String {
    summary(&conflicts(decls, hierarchy, from, to, name))
}

/// One-line rendering of a conflict list, shared by [`preview`] and callers
/// that already computed the list.
pub fn summary(conflicts: &[String]) -> String {
    if conflicts.is_empty() {
        "no conflicts".to_string()
    } else {
        format!("{} conflict(s): {}", conflicts.len(), conflicts.join(", "))
    }
}

/// Whether a line can still be part of a class header whose body is not open.
fn continues_header(line: &str) -> bool {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return true;
    }
    let first = trimmed.chars().next().unwrap();
    if matches!(first, '{' | ':' | ',' | '<' | '(' | ')' | '@') {
        return true;
    }
    let word: String = trimmed
        .chars()
        .take_while(|ch| is_ident_part(*ch))
        .collect();
    matches!(word.as_str(), "extends" | "implements" | "where" | "by")
}

/// Member names declared on one line at class-body level.
fn members_on(line: &str, class_name: &str) -> Vec<String> {
    let code = strip_annotations(line.trim());
    if code.is_empty() {
        return Vec::new();
    }

    // Kotlin function: the name is the last identifier before `(`.
    if let Some(at) = find_word(code, "fun") {
        if let Some(name) = fun_name(&code[at + "fun".len()..]) {
            return vec![name];
        }
    }

    // Kotlin property: `val`/`var` introduces one name.
    if let Some(at) = find_word(code, "val").or_else(|| find_word(code, "var")) {
        let keyword = if code[at..].starts_with("val") { "val" } else { "var" };
        if let Some((_, name)) = next_ident(code, at + keyword.len()) {
            return vec![name.to_string()];
        }
    }

    // Initializer blocks and secondary constructors declare no movable name.
    if find_word(code, "init").is_some() || find_word(code, "constructor").is_some() {
        return Vec::new();
    }

    // A property accessor belongs to the property above it, not to itself.
    let first_word: String = code.chars().take_while(|ch| is_ident_part(*ch)).collect();
    if matches!(first_word.as_str(), "get" | "set") && code.contains('(') {
        return Vec::new();
    }

    let paren = first_index(code, '(');
    let equals = first_index(code, '=');
    let semicolon = first_index(code, ';');

    if let Some(open) = paren {
        // `int x = call();` is a field initializer, not a method head.
        if equals.map_or(true, |at| open < at) && semicolon.map_or(true, |at| open < at) {
            let before = code[..open].trim_end();
            if is_constructor(before, class_name) {
                return Vec::new();
            }
            if let Some((_, name)) = last_ident(before) {
                return vec![name.to_string()];
            }
        }
    }

    // Java fields: every declarator before the first `=`/`;`.
    if equals.is_none() && semicolon.is_none() {
        return Vec::new();
    }
    let end = equals.or(semicolon).unwrap_or(code.len());
    let mut names = Vec::new();
    for part in split_top_level(&code[..end], ',') {
        if let Some((_, name)) = last_ident(part.trim()) {
            if !NON_NAMES.contains(&name) {
                names.push(name.to_string());
            }
        }
    }
    names
}

/// Words that can end a declaration head without naming a field.
const NON_NAMES: &[&str] = &[
    "public",
    "private",
    "protected",
    "static",
    "final",
    "abstract",
    "transient",
    "volatile",
    "synchronized",
    "native",
    "strictfp",
    "default",
    "void",
    "int",
    "long",
    "short",
    "byte",
    "char",
    "boolean",
    "float",
    "double",
];

/// Java modifiers, ignored when deciding whether a head is a constructor.
const MODIFIERS: &[&str] = &[
    "public",
    "private",
    "protected",
    "static",
    "final",
    "abstract",
    "synchronized",
    "native",
    "strictfp",
    "transient",
    "volatile",
    "default",
];

/// Whether `before` names the enclosing class with no return type.
fn is_constructor(before: &str, class_name: &str) -> bool {
    let words: Vec<&str> = before
        .split_whitespace()
        .filter(|word| !word.starts_with('@') && !MODIFIERS.contains(word))
        .collect();
    matches!(words.as_slice(), [name] if *name == class_name)
}

/// Kotlin function name: skip generics, then keep the last identifier before
/// `(` so a receiver (`String.foo`) does not win.
fn fun_name(rest: &str) -> Option<String> {
    let chars: Vec<char> = rest.chars().collect();
    let mut i = 0;
    while i < chars.len() && chars[i].is_whitespace() {
        i += 1;
    }
    if i < chars.len() && chars[i] == '<' {
        let mut depth = 0i32;
        while i < chars.len() {
            match chars[i] {
                '<' => depth += 1,
                '>' => {
                    depth -= 1;
                    if depth == 0 {
                        i += 1;
                        break;
                    }
                }
                _ => {}
            }
            i += 1;
        }
    }
    let mut last = None;
    while i < chars.len() {
        if chars[i] == '(' {
            break;
        }
        if is_ident_start(chars[i]) {
            let begin = i;
            while i < chars.len() && is_ident_part(chars[i]) {
                i += 1;
            }
            last = Some(chars[begin..i].iter().collect());
        } else {
            i += 1;
        }
    }
    last
}

/// Drop leading `@Annotation` (and its argument list) tokens.
fn strip_annotations(text: &str) -> &str {
    let mut rest = text;
    loop {
        let trimmed = rest.trim_start();
        if !trimmed.starts_with('@') {
            return trimmed;
        }
        let after_at = &trimmed[1..];
        let name_len: usize = after_at
            .chars()
            .take_while(|ch| is_ident_part(*ch))
            .map(char::len_utf8)
            .sum();
        let mut tail = &after_at[name_len..];
        let tail_trimmed = tail.trim_start();
        if tail_trimmed.starts_with('(') {
            let open = tail.len() - tail_trimmed.len();
            let mut depth = 0i32;
            let mut end = tail.len();
            for (index, ch) in tail[open..].char_indices() {
                match ch {
                    '(' => depth += 1,
                    ')' => {
                        depth -= 1;
                        if depth == 0 {
                            end = open + index + 1;
                            break;
                        }
                    }
                    _ => {}
                }
            }
            tail = &tail[end..];
        }
        rest = tail;
    }
}

/// First occurrence of `needle` that is not part of a compound operator.
fn first_index(text: &str, needle: char) -> Option<usize> {
    for (index, ch) in text.char_indices() {
        if ch != needle {
            continue;
        }
        if needle == '=' {
            let prev = text[..index].chars().next_back();
            let next = text[index + 1..].chars().next();
            if matches!(
                prev,
                Some('=' | '!' | '<' | '>' | '+' | '-' | '*' | '/' | '%' | '&' | '|' | '^')
            ) || matches!(next, Some('=' | '>'))
            {
                continue;
            }
        }
        return Some(index);
    }
    None
}

/// Split on `separator` outside parentheses, angle brackets and brackets.
fn split_top_level(text: &str, separator: char) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut start = 0;
    let mut paren = 0i32;
    let mut angle = 0i32;
    let mut bracket = 0i32;
    for (index, ch) in text.char_indices() {
        match ch {
            '(' => paren += 1,
            ')' => paren -= 1,
            '<' => angle += 1,
            '>' => angle -= 1,
            '[' => bracket += 1,
            ']' => bracket -= 1,
            _ if ch == separator && paren == 0 && angle == 0 && bracket == 0 => {
                parts.push(&text[start..index]);
                start = index + ch.len_utf8();
            }
            _ => {}
        }
    }
    parts.push(&text[start..]);
    return parts;
}

/// Supertypes of one class header (the text after the class name).
fn supertypes(rest: &str) -> Vec<String> {
    let header = &rest[..rest.find('{').unwrap_or(rest.len())];
    // Kotlin starts the list at `:`; Java at `extends`/`implements`, which the
    // clause cleaner below turns into the same comma separators.
    let start = kotlin_supertype_start(header).unwrap_or(0);
    let cleaned = clean_clauses(&header[start..]);
    split_top_level(&cleaned, ',')
        .into_iter()
        .filter_map(simple_type)
        .collect()
}

/// Offset just past the Kotlin inheritance `:`, when it is at top level.
///
/// Colons inside constructor parameters or generic bounds are not inheritance.
fn kotlin_supertype_start(header: &str) -> Option<usize> {
    let mut paren = 0i32;
    let mut angle = 0i32;
    let mut bracket = 0i32;
    for (index, ch) in header.char_indices() {
        match ch {
            '(' => paren += 1,
            ')' => paren -= 1,
            '<' => angle += 1,
            '>' => angle -= 1,
            '[' => bracket += 1,
            ']' => bracket -= 1,
            ':' if paren == 0 && angle == 0 && bracket == 0 => {
                // `::` is a class literal, not inheritance.
                if header[index + 1..].starts_with(':') {
                    continue;
                }
                return Some(index + 1);
            }
            _ => {}
        }
    }
    None
}

/// Rewrite Java clause keywords to separators and drop delegation tails.
fn clean_clauses(region: &str) -> String {
    let chars: Vec<char> = region.chars().collect();
    let mut out = String::new();
    let mut paren = 0i32;
    let mut angle = 0i32;
    let mut bracket = 0i32;
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        if is_ident_start(ch) {
            let begin = i;
            while i < chars.len() && is_ident_part(chars[i]) {
                i += 1;
            }
            let word: String = chars[begin..i].iter().collect();
            if paren == 0 && angle == 0 && bracket == 0 {
                match word.as_str() {
                    "extends" | "implements" => {
                        out.push(',');
                        continue;
                    }
                    "where" => break,
                    "by" => {
                        // The delegate expression after `by` is not a parent.
                        while i < chars.len() {
                            match chars[i] {
                                '(' => paren += 1,
                                ')' => paren -= 1,
                                '<' => angle += 1,
                                '>' => angle -= 1,
                                '[' => bracket += 1,
                                ']' => bracket -= 1,
                                ',' if paren == 0 && angle == 0 && bracket == 0 => break,
                                _ => {}
                            }
                            i += 1;
                        }
                        continue;
                    }
                    _ => {}
                }
            }
            out.push_str(&word);
            continue;
        }
        match ch {
            '(' => paren += 1,
            ')' => paren -= 1,
            '<' => angle += 1,
            '>' => angle -= 1,
            '[' => bracket += 1,
            ']' => bracket -= 1,
            _ => {}
        }
        out.push(ch);
        i += 1;
    }
    out
}

/// Simple name of one supertype item: `com.x.B<T>()` -> `B`.
fn simple_type(item: &str) -> Option<String> {
    let text = item.trim();
    let mut end = 0;
    for (index, ch) in text.char_indices() {
        if is_ident_part(ch) || ch == '.' {
            end = index + ch.len_utf8();
        } else {
            break;
        }
    }
    if end == 0 {
        return None;
    }
    let full = &text[..end];
    let simple = full.rsplit('.').next().unwrap_or(full);
    if simple.is_empty() {
        None
    } else {
        Some(simple.to_string())
    }
}

/// Class/interface name declared on this line, with the offset past it.
///
/// `Foo::class` and `Foo.class` are class literals, not declarations.
fn find_class_decl(line: &str) -> Option<(String, usize)> {
    let mut from = 0;
    while let Some((start, word)) = next_ident(line, from) {
        from = start + word.len();
        if word != "class" && word != "interface" {
            continue;
        }
        let before = line[..start].trim_end();
        if before.ends_with("::") || before.ends_with('.') {
            continue;
        }
        if let Some((name_start, name)) = next_ident(line, from) {
            return Some((name.to_string(), name_start + name.len()));
        }
    }
    None
}

/// First identifier at or after `from`, with its byte offset.
fn next_ident(text: &str, from: usize) -> Option<(usize, &str)> {
    let mut start = None;
    for (index, ch) in text.char_indices() {
        if index < from {
            continue;
        }
        match start {
            None if is_ident_start(ch) => start = Some(index),
            Some(begin) if !is_ident_part(ch) => return Some((begin, &text[begin..index])),
            _ => {}
        }
    }
    start.map(|begin| (begin, &text[begin..]))
}

/// Last identifier of `text`, if any.
fn last_ident(text: &str) -> Option<(usize, &str)> {
    let mut last = None;
    let mut from = 0;
    while let Some(found) = next_ident(text, from) {
        from = found.0 + found.1.len();
        last = Some(found);
    }
    last
}

/// Byte offset of the standalone identifier `word`, if present.
fn find_word(text: &str, word: &str) -> Option<usize> {
    let mut from = 0;
    while let Some((start, found)) = next_ident(text, from) {
        if found == word {
            return Some(start);
        }
        from = start + found.len();
    }
    None
}

fn is_ident_start(ch: char) -> bool {
    ch.is_alphabetic() || ch == '_' || ch == '$'
}

fn is_ident_part(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_' || ch == '$'
}

/// The text with comments and string/char contents blanked, split into lines.
///
/// Blanking keeps byte offsets and newlines intact, so line numbers and
/// identifier positions still match the original text.
fn masked_lines(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let masked = code_mask(&chars);
    let mut lines = Vec::new();
    let mut current = String::new();
    for ch in masked {
        if ch == '\n' {
            if current.ends_with('\r') {
                current.pop();
            }
            lines.push(std::mem::take(&mut current));
        } else {
            current.push(ch);
        }
    }
    if !current.is_empty() {
        lines.push(current);
    }
    lines
}

/// Which characters are code, keeping newlines; comments, strings and char
/// literals become spaces.
fn code_mask(chars: &[char]) -> Vec<char> {
    let mut out: Vec<char> = chars.to_vec();
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '/' if chars.get(i + 1) == Some(&'/') => {
                while i < chars.len() && chars[i] != '\n' {
                    out[i] = ' ';
                    i += 1;
                }
            }
            '/' if chars.get(i + 1) == Some(&'*') => {
                // Kotlin block comments nest; depth keeps an inner pair from
                // ending the outer comment early.
                let mut depth = 0usize;
                while i < chars.len() {
                    if chars[i] == '/' && chars.get(i + 1) == Some(&'*') {
                        depth += 1;
                        out[i] = ' ';
                        out[i + 1] = ' ';
                        i += 2;
                    } else if chars[i] == '*' && chars.get(i + 1) == Some(&'/') {
                        depth = depth.saturating_sub(1);
                        out[i] = ' ';
                        out[i + 1] = ' ';
                        i += 2;
                        if depth == 0 {
                            break;
                        }
                    } else {
                        if chars[i] != '\n' {
                            out[i] = ' ';
                        }
                        i += 1;
                    }
                }
            }
            '"' => {
                let triple =
                    chars.get(i + 1) == Some(&'"') && chars.get(i + 2) == Some(&'"');
                if triple {
                    out[i] = ' ';
                    out[i + 1] = ' ';
                    out[i + 2] = ' ';
                    i += 3;
                    while i < chars.len() {
                        if chars[i] == '"'
                            && chars.get(i + 1) == Some(&'"')
                            && chars.get(i + 2) == Some(&'"')
                        {
                            out[i] = ' ';
                            out[i + 1] = ' ';
                            out[i + 2] = ' ';
                            i += 3;
                            break;
                        }
                        if chars[i] != '\n' {
                            out[i] = ' ';
                        }
                        i += 1;
                    }
                } else {
                    out[i] = ' ';
                    i += 1;
                    while i < chars.len() {
                        let ch = chars[i];
                        out[i] = ' ';
                        i += 1;
                        if ch == '\\' && i < chars.len() {
                            out[i] = ' ';
                            i += 1;
                        } else if ch == '"' || ch == '\n' {
                            break;
                        }
                    }
                }
            }
            '\'' => {
                out[i] = ' ';
                i += 1;
                while i < chars.len() {
                    let ch = chars[i];
                    out[i] = ' ';
                    i += 1;
                    if ch == '\\' && i < chars.len() {
                        out[i] = ' ';
                        i += 1;
                    } else if ch == '\'' || ch == '\n' {
                        break;
                    }
                }
            }
            _ => i += 1,
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| item.to_string()).collect()
    }

    #[test]
    fn parse_classes_and_members() {
        let text = "class Base {\n    fun greet() {}\n    val count = 1\n}\n\nclass Child : Base {\n    var name = \"\"\n}\n";
        assert_eq!(
            parse(text),
            vec![
                Decl {
                    class: "Base".into(),
                    name: "Base".into(),
                    line: 1,
                },
                Decl {
                    class: "Base".into(),
                    name: "count".into(),
                    line: 3,
                },
                Decl {
                    class: "Base".into(),
                    name: "greet".into(),
                    line: 2,
                },
                Decl {
                    class: "Child".into(),
                    name: "Child".into(),
                    line: 6,
                },
                Decl {
                    class: "Child".into(),
                    name: "name".into(),
                    line: 7,
                },
            ]
        );
    }

    #[test]
    fn parse_ignores_strings_comments_and_method_bodies() {
        let text = "class A {\n    // fun hidden() {}\n    val text = \"fun fake() {}\"\n    fun real() {\n        val local = 1\n    }\n}\n";
        assert_eq!(
            parse(text),
            vec![
                Decl {
                    class: "A".into(),
                    name: "A".into(),
                    line: 1,
                },
                Decl {
                    class: "A".into(),
                    name: "real".into(),
                    line: 4,
                },
                Decl {
                    class: "A".into(),
                    name: "text".into(),
                    line: 3,
                },
            ]
        );
    }

    #[test]
    fn hierarchy_kotlin_and_java() {
        let text = "class Kotlin : Base, Other\nclass Java extends Base\n";
        assert_eq!(
            hierarchy(text),
            vec![
                ("Java".to_string(), names(&["Base"])),
                (
                    "Kotlin".to_string(),
                    names(&["Base", "Other"]),
                ),
            ]
        );
    }

    #[test]
    fn ancestors_are_transitive_and_first_seen() {
        let tree = vec![
            ("A".to_string(), names(&["B"])),
            ("B".to_string(), names(&["C"])),
            ("C".to_string(), names(&["D"])),
            ("D".to_string(), Vec::new()),
        ];
        assert_eq!(ancestors(&tree, "A"), names(&["B", "C", "D"]));
        assert_eq!(ancestors(&tree, "D"), Vec::<String>::new());
    }

    #[test]
    fn ancestors_are_cycle_safe() {
        let tree = vec![
            ("A".to_string(), names(&["B"])),
            ("B".to_string(), names(&["A"])),
        ];
        assert_eq!(ancestors(&tree, "A"), names(&["B"]));
    }

    #[test]
    fn conflicts_report_inherited_member() {
        let decls = parse("class Base {\n    fun greet() {}\n}\nclass Child : Base {\n}\n");
        let tree = hierarchy("class Child : Base\n");
        assert_eq!(
            conflicts(&decls, &tree, "Other", "Child", "greet"),
            names(&["Child.greet (declared in Base at line 2)"])
        );
    }

    #[test]
    fn conflicts_none_for_unrelated_name() {
        let decls = parse("class Base {\n    fun greet() {}\n}\nclass Child : Base {\n}\n");
        let tree = hierarchy("class Child : Base\n");
        assert!(conflicts(&decls, &tree, "Other", "Child", "missing").is_empty());
    }

    #[test]
    fn conflicts_include_direct_declaration() {
        let decls = parse(
            "class Base {\n    fun greet() {}\n}\nclass Child : Base {\n    fun greet() {}\n}\n",
        );
        let tree = hierarchy("class Child : Base\n");
        assert_eq!(
            conflicts(&decls, &tree, "Other", "Child", "greet"),
            names(&[
                "Child.greet (declared in Base at line 2)",
                "Child.greet (declared in Child at line 5)",
            ])
        );
    }

    #[test]
    fn conflicts_exclude_the_moved_declaration() {
        let decls =
            parse("class Base {\n    fun greet() {}\n}\nclass Child : Base {\n}\n");
        let tree = hierarchy("class Child : Base\n");
        // Moving Base.greet down into Child would otherwise conflict with the
        // very declaration being moved.
        assert!(conflicts(&decls, &tree, "Base", "Child", "greet").is_empty());
    }

    #[test]
    fn preview_with_and_without_conflicts() {
        let decls = parse(
            "class Base {\n    fun greet() {}\n}\nclass Child : Base {\n    fun greet() {}\n}\n",
        );
        let tree = hierarchy("class Child : Base\n");
        assert_eq!(
            preview(&decls, &tree, "Other", "Child", "greet"),
            "2 conflict(s): Child.greet (declared in Base at line 2), Child.greet (declared in Child at line 5)"
        );
        assert_eq!(
            preview(&decls, &tree, "Other", "Child", "missing"),
            "no conflicts"
        );
    }

    #[test]
    fn summary_counts_conflicts() {
        assert_eq!(summary(&[]), "no conflicts");
        assert_eq!(summary(&names(&["a", "b"])), "2 conflict(s): a, b");
    }
}
