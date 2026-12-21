//! Extract interface refactoring (parity catalog RS-461).
//!
//! Finds the public methods of a class body, renders them as an interface, and
//! rewrites the class so it implements that interface. Both Kotlin and Java
//! declarations are recognised. This is a heuristic scanner, not a parser: it
//! walks characters, respects braces, parentheses, strings and comments, and
//! treats a member as a method when its header has a parameter list.

/// One method found in a class body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Method {
    /// Declaration header with the body removed, trimmed.
    pub signature: String,
    /// Whether the method is visible outside the class.
    pub public: bool,
}

/// Class-body methods that are not `private` or `protected`.
///
/// Kotlin methods are public by default; Java methods keep their modifiers in
/// the signature so the original declaration can be found again later.
pub fn public_methods(text: &str) -> Vec<Method> {
    let chars: Vec<char> = text.chars().collect();
    let mask = code_mask(&chars);
    let mut methods = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if mask[i] && is_ident_start(chars[i]) {
            let word = word_at(&chars, i);
            if matches!(word.as_str(), "class" | "interface" | "object") {
                let after = i + word.chars().count();
                if let Some(open) = class_body_open(&chars, &mask, after) {
                    if let Some(close) = matching_brace(&chars, &mask, open) {
                        let name = class_name_after(&chars, after).unwrap_or_default();
                        collect_members(&chars, &mask, open, close, &name, &mut methods);
                        // Nested classes belong to their own declaration; do
                        // not count their members twice.
                        i = close;
                    }
                }
            }
            i += word.chars().count();
            continue;
        }
        i += 1;
    }
    methods
}

/// Render `methods` as `interface I<Class> { ... }`.
///
/// Bodies are already gone from the signatures; Kotlin lines stay bare while
/// Java lines get the terminating semicolon an interface member needs.
pub fn interface_for(class_name: &str, methods: &[Method]) -> String {
    let name = format!("I{class_name}");
    // A Kotlin signature always carries the `fun` keyword.
    let java = !methods
        .iter()
        .any(|method| method.signature.contains("fun "));
    let mut out = format!("interface {name} {{");
    for method in methods.iter().filter(|method| method.public) {
        out.push('\n');
        out.push_str("    ");
        out.push_str(&interface_line(&method.signature, java));
    }
    out.push('\n');
    out.push('}');
    out
}

/// Make `class_text` implement `interface_name`, or `None` without a class.
///
/// Kotlin gets `: IBar` appended to the supertype list (or added after the
/// primary constructor). Java gets `implements IBar`, appended when an
/// `implements` clause already exists.
pub fn apply_implements(class_text: &str, interface_name: &str) -> Option<String> {
    let chars: Vec<char> = class_text.chars().collect();
    let mask = code_mask(&chars);
    let class_at = find_keyword(&chars, &mask, 0, "class")?;
    let mut name_at = class_at + "class".chars().count();
    while name_at < chars.len() && chars[name_at].is_whitespace() {
        name_at += 1;
    }
    if name_at >= chars.len() || !is_ident_start(chars[name_at]) {
        return None;
    }
    let name_end = name_at + word_at(&chars, name_at).chars().count();
    let header_end = class_header_end(&chars, &mask, name_end)?;
    let header: String = chars[class_at..header_end].iter().collect();
    let java = looks_like_java_class(&header, class_text);

    let (insert_at, insertion) = if java {
        let end = trim_end_index(&chars, header_end);
        if has_word(&header, "implements") {
            (end, format!(", {interface_name}"))
        } else {
            (end, format!(" implements {interface_name}"))
        }
    } else if let Some(colon) = top_level_colon(&chars, name_end, header_end) {
        let list_start = colon + 1;
        let list_end = find_top_level_word(&chars, &mask, list_start, header_end, "where")
            .unwrap_or(header_end);
        let end = trim_end_index(&chars, list_end);
        let has_list = chars[list_start..end].iter().any(|ch| !ch.is_whitespace());
        let insertion = if has_list {
            format!(", {interface_name}")
        } else {
            format!(" {interface_name}")
        };
        (end, insertion)
    } else {
        // No supertype list yet: put the colon after the name, type parameters
        // and primary constructor, but before a `where` clause.
        let after = after_class_header(&chars, name_end, header_end);
        let end = trim_end_index(&chars, after);
        (end, format!(" : {interface_name}"))
    };

    let mut out: String = chars[..insert_at].iter().collect();
    out.push_str(&insertion);
    out.extend(chars[insert_at..].iter());
    Some(out)
}

/// Prefix every matching public method in `class_text` with `override`.
///
/// Matching is textual: the stored signature must appear as a whole
/// declaration header, so `fun a()` does not match `fun a(): Int`.
pub fn mark_override(class_text: &str, methods: &[Method]) -> String {
    let mut text = class_text.to_string();
    for method in methods.iter().filter(|method| method.public) {
        let signature = method.signature.trim();
        if signature.is_empty() {
            continue;
        }
        if let Some(position) = override_site(&text, signature) {
            text.insert_str(position, "override ");
        }
    }
    text
}

/// `IBar: 2 method(s)` for an interface rendered by [`interface_for`].
pub fn summary(interface: &str) -> String {
    let mut name = String::new();
    let mut count = 0;
    for (index, line) in interface.lines().enumerate() {
        let trimmed = line.trim();
        if index == 0 {
            name = trimmed
                .strip_prefix("interface")
                .unwrap_or(trimmed)
                .trim()
                .trim_end_matches('{')
                .trim()
                .to_string();
        } else if !trimmed.is_empty() && trimmed != "}" {
            count += 1;
        }
    }
    format!("{name}: {count} method(s)")
}

/// One interface member line: access modifiers and `override` dropped.
fn interface_line(signature: &str, java: bool) -> String {
    let line = strip_modifiers(signature);
    if java {
        format!("{line};")
    } else {
        line
    }
}

/// Remove leading modifiers that make no sense in an interface declaration.
fn strip_modifiers(signature: &str) -> String {
    let mut rest = signature.trim();
    loop {
        let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
        let word = &rest[..end];
        if matches!(
            word,
            "public"
                | "private"
                | "protected"
                | "internal"
                | "override"
                | "open"
                | "final"
                | "abstract"
        ) {
            rest = rest[end..].trim_start();
        } else {
            break;
        }
    }
    rest.to_string()
}

/// Offset of the first `signature` occurrence that is a declaration header.
fn override_site(text: &str, signature: &str) -> Option<usize> {
    let mut from = 0;
    while let Some(offset) = text[from..].find(signature) {
        let at = from + offset;
        let before = text[..at].trim_end();
        let after = &text[at + signature.len()..];
        // The header must end where the body or return type would start; a
        // prefix such as `fun a()` inside `fun a(): Int` is not a match.
        let boundary = match after.chars().next() {
            None => true,
            Some(ch) => ch.is_whitespace() || matches!(ch, '{' | '=' | ';' | '}'),
        };
        let starts_word = text[..at]
            .chars()
            .next_back()
            .is_none_or(|ch| !is_ident_part(ch));
        if boundary && starts_word && !before.ends_with("override") {
            return Some(at);
        }
        from = at + signature.len();
    }
    None
}

/// Header terminator found while scanning one class member.
#[derive(Clone, Copy)]
enum Terminator {
    /// Opening brace of a body.
    Brace(usize),
    /// Statement semicolon.
    Semicolon(usize),
    /// `=` starting an expression body.
    Expression(usize),
    /// Newline ending a body-less declaration.
    Newline(usize),
    /// End of the class body.
    End(usize),
}

impl Terminator {
    fn at(self) -> usize {
        match self {
            Terminator::Brace(at)
            | Terminator::Semicolon(at)
            | Terminator::Expression(at)
            | Terminator::Newline(at)
            | Terminator::End(at) => at,
        }
    }
}

/// Collect direct members of one class body, skipping nested blocks.
fn collect_members(
    chars: &[char],
    mask: &[bool],
    open: usize,
    close: usize,
    class_name: &str,
    out: &mut Vec<Method>,
) {
    let mut i = open + 1;
    while i < close {
        while i < close && (chars[i].is_whitespace() || (mask[i] && chars[i] == ';')) {
            i += 1;
        }
        if i >= close {
            break;
        }
        let start = skip_annotations(chars, mask, i, close);
        if start >= close {
            break;
        }

        // Scan the declaration header, tracking parentheses so braces and
        // equals signs inside default arguments do not end it early.
        let mut j = start;
        let mut parens = 0i32;
        let mut seen_close = false;
        let mut terminator = Terminator::End(close);
        while j < close {
            let ch = chars[j];
            if !mask[j] {
                j += 1;
                continue;
            }
            match ch {
                '(' => parens += 1,
                ')' => {
                    parens -= 1;
                    seen_close = true;
                }
                '{' if parens == 0 => {
                    terminator = Terminator::Brace(j);
                    break;
                }
                ';' if parens == 0 => {
                    terminator = Terminator::Semicolon(j);
                    break;
                }
                '=' if parens == 0 => {
                    let prev = prev_non_space_char(chars, j);
                    let next = next_non_space_char(chars, j);
                    let comparison = matches!(prev, Some('<') | Some('>') | Some('!') | Some('='))
                        || matches!(next, Some('=') | Some('>'));
                    if !comparison {
                        terminator = Terminator::Expression(j);
                        break;
                    }
                }
                '\n' if parens == 0 && seen_close => {
                    // A body-less Kotlin method ends at the newline, unless the
                    // line clearly continues (return type, `where`, ...).
                    let last = prev_non_space_char(chars, j);
                    if !matches!(
                        last,
                        Some(':') | Some(',') | Some('(') | Some('=') | Some('<')
                    ) {
                        terminator = Terminator::Newline(j);
                        break;
                    }
                }
                '}' if parens == 0 => {
                    terminator = Terminator::End(j);
                    break;
                }
                _ => {}
            }
            j += 1;
        }
        let header_end = terminator.at();
        let header: String = chars[start..header_end].iter().collect();
        let header = header.trim().to_string();

        if !header.is_empty() && is_method_header(&header, class_name) {
            let public = !has_word(&header, "private") && !has_word(&header, "protected");
            if public {
                out.push(Method {
                    signature: header,
                    public,
                });
            }
        }

        i = match terminator {
            Terminator::Brace(at) => matching_brace(chars, mask, at)
                .map(|end| end + 1)
                .unwrap_or(at + 1),
            Terminator::Semicolon(at) => at + 1,
            Terminator::Expression(at) => skip_expression(chars, mask, at + 1),
            Terminator::Newline(at) => at + 1,
            Terminator::End(at) => at,
        };
    }
}

/// Whether a class member header declares a method.
fn is_method_header(header: &str, class_name: &str) -> bool {
    let first = first_identifier(header);
    // Properties, initializers, nested types and companion blocks are not
    // methods even when their initializer contains a parameter list.
    if matches!(
        first.as_str(),
        "val"
            | "var"
            | "init"
            | "companion"
            | "class"
            | "interface"
            | "enum"
            | "object"
            | "record"
            | "constructor"
    ) {
        return false;
    }
    if has_word(header, "fun") {
        return true;
    }
    looks_like_java_method(header, class_name)
}

/// Java has no `fun` keyword: require a return type and a method name.
fn looks_like_java_method(header: &str, class_name: &str) -> bool {
    let Some(paren) = header.find('(') else {
        return false;
    };
    let before = header[..paren].trim();
    if before.is_empty() {
        return false;
    }
    let name = last_identifier(before);
    if name.is_empty() || name == class_name {
        return false;
    }
    if matches!(
        name.as_str(),
        "if" | "for"
            | "while"
            | "switch"
            | "catch"
            | "return"
            | "new"
            | "super"
            | "this"
            | "assert"
            | "throw"
            | "synchronized"
    ) {
        return false;
    }
    // A constructor or enum constant has a single token before `(`; a method
    // declaration always has at least a return type and a name.
    before.split_whitespace().count() >= 2
}

/// Skip leading annotations, including arguments and use-site targets.
fn skip_annotations(chars: &[char], mask: &[bool], from: usize, to: usize) -> usize {
    let mut i = from;
    loop {
        while i < to && chars[i].is_whitespace() {
            i += 1;
        }
        if i >= to || !mask[i] || chars[i] != '@' {
            return i;
        }
        i += 1;
        while i < to && is_ident_part(chars[i]) {
            i += 1;
        }
        // `@get:JvmName(...)` has a use-site target before the name.
        if i < to && chars[i] == ':' {
            i += 1;
            while i < to && is_ident_part(chars[i]) {
                i += 1;
            }
        }
        let mut j = i;
        while j < to && chars[j].is_whitespace() {
            j += 1;
        }
        if j < to && mask[j] && chars[j] == '(' {
            match matching_paren(chars, mask, j) {
                Some(close) => i = close + 1,
                None => return i,
            }
        }
    }
}

/// First `{` that opens the body of the class-like declaration at `from`.
fn class_body_open(chars: &[char], mask: &[bool], from: usize) -> Option<usize> {
    let mut i = from;
    let mut depth = 0i32;
    while i < chars.len() {
        if !mask[i] {
            i += 1;
            continue;
        }
        match chars[i] {
            '(' | '[' | '<' => depth += 1,
            ')' | ']' | '>' => depth = (depth - 1).max(0),
            '{' if depth == 0 => return Some(i),
            ';' if depth == 0 => return None,
            '\n' if depth == 0 => {
                // A class without a body ends at the newline; do not steal the
                // body of the next declaration.
                let mut j = i + 1;
                while j < chars.len() && chars[j].is_whitespace() {
                    j += 1;
                }
                if j < chars.len() && is_ident_start(chars[j]) {
                    let next = word_at(chars, j);
                    if matches!(
                        next.as_str(),
                        "fun"
                            | "val"
                            | "var"
                            | "class"
                            | "interface"
                            | "object"
                            | "private"
                            | "public"
                            | "internal"
                            | "protected"
                            | "override"
                    ) {
                        return None;
                    }
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

/// Identifier following a `class`/`interface`/`object` keyword.
fn class_name_after(chars: &[char], from: usize) -> Option<String> {
    let mut i = from;
    while i < chars.len() && chars[i].is_whitespace() {
        i += 1;
    }
    if i < chars.len() && is_ident_start(chars[i]) {
        Some(word_at(chars, i))
    } else {
        None
    }
}

/// End of the class header: the body brace, a semicolon, a newline starting a
/// new declaration, or the end of the text.
fn class_header_end(chars: &[char], mask: &[bool], from: usize) -> Option<usize> {
    let mut i = from;
    let mut depth = 0i32;
    while i < chars.len() {
        if !mask[i] {
            i += 1;
            continue;
        }
        match chars[i] {
            '(' | '[' | '<' => depth += 1,
            ')' | ']' | '>' => depth = (depth - 1).max(0),
            '{' if depth == 0 => return Some(i),
            ';' if depth == 0 => return Some(i),
            '\n' if depth == 0 => {
                let mut j = i + 1;
                while j < chars.len() && chars[j].is_whitespace() {
                    j += 1;
                }
                if j >= chars.len() {
                    return Some(i);
                }
                if is_ident_start(chars[j]) {
                    let next = word_at(chars, j);
                    if matches!(
                        next.as_str(),
                        "fun"
                            | "val"
                            | "var"
                            | "class"
                            | "interface"
                            | "object"
                            | "private"
                            | "public"
                            | "internal"
                            | "protected"
                            | "override"
                            | "companion"
                    ) {
                        return Some(i);
                    }
                }
            }
            _ => {}
        }
        i += 1;
    }
    Some(chars.len())
}

/// Whether a class header (or the surrounding text) looks like Java.
fn looks_like_java_class(header: &str, class_text: &str) -> bool {
    has_word(header, "extends")
        || has_word(header, "implements")
        || class_text.contains("public class")
        || class_text.contains("private class")
        || class_text.contains("protected class")
        || class_text.contains("@Override")
        || class_text.contains("void ")
}

/// First top-level `:` after the class name, ignoring constructor parameters
/// and type-parameter bounds.
fn top_level_colon(chars: &[char], from: usize, to: usize) -> Option<usize> {
    let mut parens = 0i32;
    let mut angles = 0i32;
    for (offset, &ch) in chars[from..to].iter().enumerate() {
        match ch {
            '(' | '[' => parens += 1,
            ')' | ']' => parens = (parens - 1).max(0),
            '<' => angles += 1,
            '>' => angles = (angles - 1).max(0),
            ':' if parens == 0 && angles == 0 => return Some(from + offset),
            _ => {}
        }
    }
    None
}

/// Offset just past the class name, type parameters and primary constructor.
fn after_class_header(chars: &[char], from: usize, to: usize) -> usize {
    let mut depth = 0i32;
    let mut i = from;
    while i < to {
        match chars[i] {
            '<' | '(' | '[' => depth += 1,
            '>' | ')' | ']' => depth = (depth - 1).max(0),
            ch if depth == 0 && !ch.is_whitespace() => break,
            _ => {}
        }
        i += 1;
    }
    i
}

/// First top-level occurrence of `target` between `from` and `to`.
fn find_top_level_word(
    chars: &[char],
    mask: &[bool],
    from: usize,
    to: usize,
    target: &str,
) -> Option<usize> {
    let mut i = from;
    let mut parens = 0i32;
    let mut angles = 0i32;
    while i < to {
        if !mask[i] {
            i += 1;
            continue;
        }
        match chars[i] {
            '(' | '[' => parens += 1,
            ')' | ']' => parens = (parens - 1).max(0),
            '<' => angles += 1,
            '>' => angles = (angles - 1).max(0),
            ch if is_ident_start(ch) && parens == 0 && angles == 0 => {
                let word = word_at(chars, i);
                if word == target {
                    return Some(i);
                }
                i += word.chars().count();
                continue;
            }
            _ => {}
        }
        i += 1;
    }
    None
}

/// First whole-word occurrence of `keyword` in code.
fn find_keyword(chars: &[char], mask: &[bool], from: usize, keyword: &str) -> Option<usize> {
    let mut i = from;
    while i < chars.len() {
        if mask[i] && is_ident_start(chars[i]) {
            let word = word_at(chars, i);
            if word == keyword {
                return Some(i);
            }
            i += word.chars().count();
            continue;
        }
        i += 1;
    }
    None
}

/// Skip an expression body up to its terminating newline or semicolon.
fn skip_expression(chars: &[char], mask: &[bool], from: usize) -> usize {
    let mut i = from;
    let mut depth = 0i32;
    while i < chars.len() {
        if !mask[i] {
            i += 1;
            continue;
        }
        match chars[i] {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = (depth - 1).max(0),
            ';' if depth == 0 => return i + 1,
            '\n' if depth == 0 => return i + 1,
            _ => {}
        }
        i += 1;
    }
    i
}

/// Index after removing trailing whitespace before `end`.
fn trim_end_index(chars: &[char], end: usize) -> usize {
    let mut end = end;
    while end > 0 && chars[end - 1].is_whitespace() {
        end -= 1;
    }
    end
}

/// Which characters are code, not string or comment content.
fn code_mask(chars: &[char]) -> Vec<bool> {
    let mut mask = vec![true; chars.len()];
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '/' if chars.get(i + 1) == Some(&'/') => {
                while i < chars.len() && chars[i] != '\n' {
                    mask[i] = false;
                    i += 1;
                }
            }
            '/' if chars.get(i + 1) == Some(&'*') => {
                // Kotlin block comments nest.
                let mut depth = 0usize;
                while i < chars.len() {
                    if chars[i] == '/' && chars.get(i + 1) == Some(&'*') {
                        depth += 1;
                        mask[i] = false;
                        mask[i + 1] = false;
                        i += 2;
                    } else if chars[i] == '*' && chars.get(i + 1) == Some(&'/') {
                        depth -= 1;
                        mask[i] = false;
                        mask[i + 1] = false;
                        i += 2;
                        if depth == 0 {
                            break;
                        }
                    } else {
                        mask[i] = false;
                        i += 1;
                    }
                }
            }
            '"' if chars.get(i + 1) == Some(&'"') && chars.get(i + 2) == Some(&'"') => {
                mask[i] = false;
                mask[i + 1] = false;
                mask[i + 2] = false;
                i += 3;
                while i < chars.len() {
                    if chars[i] == '"'
                        && chars.get(i + 1) == Some(&'"')
                        && chars.get(i + 2) == Some(&'"')
                    {
                        mask[i] = false;
                        mask[i + 1] = false;
                        mask[i + 2] = false;
                        i += 3;
                        break;
                    }
                    mask[i] = false;
                    i += 1;
                }
            }
            '"' => {
                mask[i] = false;
                i += 1;
                while i < chars.len() {
                    let ch = chars[i];
                    mask[i] = false;
                    i += 1;
                    if ch == '\\' && i < chars.len() {
                        mask[i] = false;
                        i += 1;
                    } else if ch == '"' {
                        break;
                    }
                }
            }
            '\'' => {
                mask[i] = false;
                i += 1;
                while i < chars.len() {
                    let ch = chars[i];
                    mask[i] = false;
                    i += 1;
                    if ch == '\\' && i < chars.len() {
                        mask[i] = false;
                        i += 1;
                    } else if ch == '\'' {
                        break;
                    }
                }
            }
            _ => i += 1,
        }
    }
    mask
}

/// Matching delimiter for `open`, ignoring strings and comments.
fn matching_delimiter(
    chars: &[char],
    mask: &[bool],
    open: usize,
    opener: char,
    closer: char,
) -> Option<usize> {
    let mut depth = 0usize;
    for i in open..chars.len() {
        if !mask[i] {
            continue;
        }
        if chars[i] == opener {
            depth += 1;
        } else if chars[i] == closer {
            depth -= 1;
            if depth == 0 {
                return Some(i);
            }
        }
    }
    None
}

fn matching_brace(chars: &[char], mask: &[bool], open: usize) -> Option<usize> {
    matching_delimiter(chars, mask, open, '{', '}')
}

fn matching_paren(chars: &[char], mask: &[bool], open: usize) -> Option<usize> {
    matching_delimiter(chars, mask, open, '(', ')')
}

fn prev_non_space_char(chars: &[char], offset: usize) -> Option<char> {
    let mut i = offset.min(chars.len());
    while i > 0 {
        i -= 1;
        if !chars[i].is_whitespace() {
            return Some(chars[i]);
        }
    }
    None
}

fn next_non_space_char(chars: &[char], offset: usize) -> Option<char> {
    let mut i = offset + 1;
    while i < chars.len() {
        if !chars[i].is_whitespace() {
            return Some(chars[i]);
        }
        i += 1;
    }
    None
}

fn is_ident_start(ch: char) -> bool {
    ch.is_alphabetic() || ch == '_'
}

fn is_ident_part(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

fn word_at(chars: &[char], start: usize) -> String {
    let mut end = start;
    while end < chars.len() && is_ident_part(chars[end]) {
        end += 1;
    }
    chars[start..end].iter().collect()
}

fn has_word(text: &str, word: &str) -> bool {
    text.split(|ch: char| !is_ident_part(ch))
        .any(|part| part == word)
}

fn first_identifier(text: &str) -> String {
    text.split(|ch: char| !is_ident_part(ch))
        .find(|part| !part.is_empty())
        .unwrap_or("")
        .to_string()
}

fn last_identifier(text: &str) -> String {
    text.split(|ch: char| !is_ident_part(ch))
        .rfind(|part| !part.is_empty())
        .unwrap_or("")
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn signatures(methods: &[Method]) -> Vec<&str> {
        methods
            .iter()
            .map(|method| method.signature.as_str())
            .collect()
    }

    #[test]
    fn public_methods_excludes_private() {
        let text = "class Foo {\n    fun visible(): Int { return 1 }\n    private fun hidden() {}\n    protected fun guarded() {}\n}";
        let methods = public_methods(text);
        assert_eq!(signatures(&methods), ["fun visible(): Int"]);
    }

    #[test]
    fn kotlin_default_visibility_is_public() {
        let text = "class Foo {\n    fun a(x: Int): String = \"x\"\n    public fun b() {}\n}";
        let methods = public_methods(text);
        assert_eq!(methods.len(), 2);
        assert!(methods.iter().all(|method| method.public));
        assert_eq!(methods[0].signature, "fun a(x: Int): String");
        assert_eq!(methods[1].signature, "public fun b()");
    }

    #[test]
    fn java_methods_keep_their_header_without_the_body() {
        let text = "public class Foo {\n    public String foo(int x) {\n        return \"x\";\n    }\n    private void hidden() {}\n}";
        let methods = public_methods(text);
        assert_eq!(signatures(&methods), ["public String foo(int x)"]);
    }

    #[test]
    fn interface_text() {
        let methods =
            public_methods("class Bar {\n    fun a(): Int\n    fun b(x: String): Unit\n}");
        assert_eq!(
            interface_for("Bar", &methods),
            "interface IBar {\n    fun a(): Int\n    fun b(x: String): Unit\n}"
        );
    }

    #[test]
    fn interface_keeps_only_public_methods() {
        let methods = vec![
            Method {
                signature: "fun a(): Int".to_string(),
                public: true,
            },
            Method {
                signature: "fun hidden()".to_string(),
                public: false,
            },
        ];
        assert_eq!(
            interface_for("Bar", &methods),
            "interface IBar {\n    fun a(): Int\n}"
        );
    }

    #[test]
    fn apply_implements_appends_to_existing_list() {
        assert_eq!(
            apply_implements("class Foo : Bar()", "IBar").as_deref(),
            Some("class Foo : Bar(), IBar")
        );
        assert_eq!(
            apply_implements("class Foo : Bar(), Baz {", "IBar").as_deref(),
            Some("class Foo : Bar(), Baz, IBar {")
        );
    }

    #[test]
    fn apply_implements_without_a_list() {
        assert_eq!(
            apply_implements("class Foo {", "IBar").as_deref(),
            Some("class Foo : IBar {")
        );
        assert_eq!(
            apply_implements("class Foo(val x: Int)", "IBar").as_deref(),
            Some("class Foo(val x: Int) : IBar")
        );
    }

    #[test]
    fn java_implements() {
        assert_eq!(
            apply_implements("public class Foo implements Bar {", "IBaz").as_deref(),
            Some("public class Foo implements Bar, IBaz {")
        );
        assert_eq!(
            apply_implements("class Foo extends Bar {", "IBaz").as_deref(),
            Some("class Foo extends Bar implements IBaz {")
        );
    }

    #[test]
    fn mark_override_adds_the_modifier() {
        let text = "class Foo : IBar {\n    fun a(): Int { return 1 }\n    fun b() {}\n}";
        let methods = public_methods(text);
        let marked = mark_override(text, &methods);
        assert!(marked.contains("override fun a(): Int"));
        assert!(marked.contains("override fun b()"));
        assert_eq!(marked.matches("override").count(), 2);
    }

    #[test]
    fn mark_override_does_not_match_a_longer_signature() {
        let text = "class Foo {\n    fun a(): Int { return 1 }\n}";
        let methods = vec![Method {
            signature: "fun a()".to_string(),
            public: true,
        }];
        assert_eq!(mark_override(text, &methods), text);
    }

    #[test]
    fn summary_counts_methods() {
        let interface = "interface IBar {\n    fun a(): Int\n    fun b()\n}";
        assert_eq!(summary(interface), "IBar: 2 method(s)");
    }

    #[test]
    fn no_class_declaration_is_none() {
        assert!(apply_implements("val x = 1", "IBar").is_none());
    }
}
