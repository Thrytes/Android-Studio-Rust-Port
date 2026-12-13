//! Semantic Find Usages: keep references that belong to one declaration (RS-044).
//!
//! A plain text search finds every `taste`, including an unrelated `taste` in
//! another class. This module records the dotted scope around each declaration
//! and each occurrence, then keeps only occurrences whose scope is the
//! declaration's container or lives inside it.
//!
//! Scopes are built from the package plus the class, object and function names
//! that enclose a line. A class or object records itself in its declaration's
//! scope because its body is the container for its members; a function or
//! property records only its container, since usages of a member can also come
//! from a sibling function in the same class.
//!
//! Parsing is line oriented and string only: no compiler front end, no
//! dependencies outside `std`. Lines are 1-based.

/// One declaration and the dotted scope that contains it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decl {
    pub path: String,
    pub scope: String,
    pub line: usize,
}

/// One whole-word occurrence of a symbol and the innermost scope around it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Usage {
    pub path: String,
    pub line: usize,
    pub scope: String,
    /// Source line, trimmed. Kept for display and for matching a declaration
    /// line back to the declaration that produced it.
    pub text: String,
}

/// Parse class, object, function and property declarations from `files`.
///
/// Each file is `(path, source)`. Results are sorted by path, then line, so
/// callers see source order inside one file.
pub fn parse_declarations(files: &[(String, &str)]) -> Vec<Decl> {
    let mut decls = Vec::new();
    for (path, text) in files {
        scan_file(path, text, None, &mut decls, &mut Vec::new());
    }
    decls.sort_by(|a, b| {
        a.path
            .cmp(&b.path)
            .then_with(|| a.line.cmp(&b.line))
            .then_with(|| a.scope.cmp(&b.scope))
    });
    decls
}

/// Parse whole-word occurrences of `symbol` from `files`.
///
/// Each file is `(path, source)`. Only source text is searched: comments and
/// string literals are ignored, so `// taste` does not count. One usage is
/// recorded per matching line, with the scope in effect at the start of that
/// line. Results are sorted by path, then line.
pub fn parse_usages(files: &[(String, &str)], symbol: &str) -> Vec<Usage> {
    let mut usages = Vec::new();
    if symbol.is_empty() {
        return usages;
    }
    for (path, text) in files {
        scan_file(path, text, Some(symbol), &mut Vec::new(), &mut usages);
    }
    usages.sort_by(|a, b| {
        a.path
            .cmp(&b.path)
            .then_with(|| a.line.cmp(&b.line))
            .then_with(|| a.scope.cmp(&b.scope))
    });
    usages
}

/// Whether a usage happens in the declaration's scope or a nested scope.
pub fn same_scope(a: &Decl, usage: &Usage) -> bool {
    in_scope(&usage.scope, &a.scope)
}

/// Usages that belong to the declaration of `symbol`.
///
/// Same-named declarations in unrelated scopes are dropped: the returned list
/// never leaves the container of the selected declaration.
pub fn scoped_usages(decls: &[Decl], usages: &[Usage], symbol: &str) -> Vec<Usage> {
    let Some(decl) = declaration_for(decls, usages, symbol) else {
        return Vec::new();
    };
    usages
        .iter()
        .filter(|usage| same_scope(decl, usage))
        .cloned()
        .collect()
}

/// One-line report, e.g.
/// `3 usage(s) for com.app.Main.taste, 1 excluded from com.app.Banana.taste`.
///
/// Excluded scopes are deduplicated and listed in first-seen order. When
/// nothing is excluded the second clause is omitted rather than printing an
/// empty scope.
pub fn summary(decls: &[Decl], usages: &[Usage], symbol: &str) -> String {
    let decl = declaration_for(decls, usages, symbol);
    let mut kept = 0;
    let mut excluded_labels: Vec<String> = Vec::new();
    for usage in usages {
        let belongs = decl.map_or(false, |d| same_scope(d, usage));
        if belongs {
            kept += 1;
            continue;
        }
        let label = label(&usage.scope, symbol);
        if !excluded_labels.contains(&label) {
            excluded_labels.push(label);
        }
    }
    let excluded = usages.len() - kept;
    let target = decl.map_or_else(|| symbol.to_string(), |d| label(&d.scope, symbol));
    if excluded == 0 {
        format!("{kept} usage(s) for {target}")
    } else {
        format!(
            "{kept} usage(s) for {target}, {excluded} excluded from {}",
            excluded_labels.join(", ")
        )
    }
}

/// Pick the declaration that names `symbol`.
///
/// The most reliable link is a usage on the declaration's own line whose text
/// mentions the symbol; parsed input always has one. Manually built input may
/// not, so the fallbacks accept a scope that already ends with the symbol and
/// then the scope whose prefix covers the most usages.
fn declaration_for<'a>(decls: &'a [Decl], usages: &[Usage], symbol: &str) -> Option<&'a Decl> {
    if symbol.is_empty() {
        return None;
    }
    if let Some(decl) = decls.iter().find(|decl| {
        usages.iter().any(|usage| {
            usage.path == decl.path && usage.line == decl.line && mentions(&usage.text, symbol)
        })
    }) {
        return Some(decl);
    }
    if let Some(decl) = decls
        .iter()
        .find(|decl| last_segment(&decl.scope) == symbol)
    {
        return Some(decl);
    }
    let mut best: Option<(usize, &Decl)> = None;
    for decl in decls {
        let candidate = joined(&decl.scope, symbol);
        let hits = usages
            .iter()
            .filter(|usage| in_scope(&usage.scope, &candidate))
            .count();
        // Keep the first declaration on a tie so source order decides, not
        // the last item visited.
        if hits > 0 && best.map_or(true, |(best_hits, _)| hits > best_hits) {
            best = Some((hits, decl));
        }
    }
    best.map(|(_, decl)| decl)
}

/// `scope.symbol`, or just `symbol` when the scope is empty.
fn joined(scope: &str, symbol: &str) -> String {
    if scope.is_empty() {
        symbol.to_string()
    } else {
        format!("{scope}.{symbol}")
    }
}

/// Display label for a scope: append the symbol only when the scope does not
/// already end with it.
fn label(scope: &str, symbol: &str) -> String {
    if scope.is_empty() {
        symbol.to_string()
    } else if last_segment(scope) == symbol {
        scope.to_string()
    } else {
        joined(scope, symbol)
    }
}

/// Last dotted segment of `scope`.
fn last_segment(scope: &str) -> &str {
    scope.rsplit('.').next().unwrap_or(scope)
}

/// Whether `scope` is `outer` or a dotted child of it.
fn in_scope(scope: &str, outer: &str) -> bool {
    if scope == outer {
        return true;
    }
    if outer.is_empty() {
        return false;
    }
    match scope.strip_prefix(outer) {
        Some(rest) => rest.starts_with('.'),
        None => false,
    }
}

/// A block whose `{` has not necessarily been seen yet.
struct Frame {
    name: String,
    /// Brace depth just before the declaration line.
    base: i32,
    /// Whether the opening brace has been seen. A declaration and its `{` may
    /// sit on different lines, and a body-less declaration never opens one.
    opened: bool,
}

/// Scan one file, collecting declarations and optionally usages.
fn scan_file(
    path: &str,
    text: &str,
    symbol: Option<&str>,
    decls: &mut Vec<Decl>,
    usages: &mut Vec<Usage>,
) {
    let mut package: Vec<String> = Vec::new();
    let mut frames: Vec<Frame> = Vec::new();
    let mut depth: i32 = 0;
    let mut state = ScanState::default();

    for (index, raw) in text.lines().enumerate() {
        let line = index + 1;
        let code = code_only(raw, &mut state);

        if let Some(parsed) = package_of(&code) {
            package = parsed;
            continue;
        }

        // The scope of a line is the scope before its own declarations and
        // braces are applied: a declaration line is not yet inside its body.
        if let Some(symbol) = symbol {
            if mentions(&code, symbol) {
                usages.push(Usage {
                    path: path.to_string(),
                    line,
                    scope: scope_of(&package, &frames),
                    text: raw.trim().to_string(),
                });
            }
        }

        scan_declarations(path, line, &code, &package, &mut frames, &mut depth, decls);
    }
}

/// Walk one line of code, tracking braces and recording declarations.
fn scan_declarations(
    path: &str,
    line: usize,
    code: &str,
    package: &[String],
    frames: &mut Vec<Frame>,
    depth: &mut i32,
    decls: &mut Vec<Decl>,
) {
    let tokens = tokens(code);
    let mut paren = 0i32;
    let mut index = 0;

    while index < tokens.len() {
        let token = tokens[index];
        if !token.word {
            match token.text {
                "(" => paren += 1,
                ")" => paren = (paren - 1).max(0),
                "{" => {
                    *depth += 1;
                    if let Some(frame) = frames.last_mut() {
                        if !frame.opened {
                            frame.opened = true;
                            frame.base = *depth - 1;
                        }
                    }
                }
                "}" => {
                    *depth -= 1;
                    close_frames(frames, *depth);
                }
                _ => {}
            }
            index += 1;
            continue;
        }

        let keyword = matches!(token.text, "class" | "object" | "fun" | "val");
        let previous = index.checked_sub(1).and_then(|i| tokens.get(i));
        let member_access = previous.map_or(false, |t| t.text == "." || t.text == ":");

        if keyword && paren == 0 && !member_access {
            // A previous header without a body ended here: `class A` followed
            // by another declaration is not a container.
            while let Some(frame) = frames.last() {
                if !frame.opened && frame.base >= *depth {
                    frames.pop();
                } else {
                    break;
                }
            }

            if let Some(name) = declared_name(&tokens, index) {
                let name = name.to_string();
                let scope = if token.text == "class" || token.text == "object" {
                    // The class/object is the container for its own members.
                    joined(&scope_of(package, frames), &name)
                } else {
                    scope_of(package, frames)
                };
                decls.push(Decl {
                    path: path.to_string(),
                    scope,
                    line,
                });
                if token.text != "val" {
                    frames.push(Frame {
                        name,
                        base: *depth,
                        opened: false,
                    });
                }
            }
        }
        index += 1;
    }
}

/// Name introduced by the declaration keyword at `index`.
fn declared_name<'a>(tokens: &[Token<'a>], index: usize) -> Option<&'a str> {
    match tokens[index].text {
        "class" | "object" => tokens
            .get(index + 1)
            .filter(|token| token.word)
            .map(|token| token.text),
        "val" => tokens
            .get(index + 1)
            .filter(|token| token.word)
            .map(|token| token.text),
        "fun" => fun_name(tokens, index),
        _ => None,
    }
}

/// Name of a function: the identifier before its parameter list.
///
/// Handles receivers (`fun Foo.bar()`) and type parameters on either side of
/// the name (`fun <T> bar()` and `fun bar<T>()`).
fn fun_name<'a>(tokens: &[Token<'a>], index: usize) -> Option<&'a str> {
    let mut angle = 0i32;
    let mut i = index + 1;
    while i < tokens.len() {
        match tokens[i].text {
            "<" => angle += 1,
            ">" => angle = (angle - 1).max(0),
            "(" if angle == 0 => return word_before_paren(tokens, i),
            "{" | "}" | "=" if angle == 0 => return None,
            _ => {}
        }
        i += 1;
    }
    None
}

/// Last word before the `(` at `open`, skipping a generic group such as `<T>`.
fn word_before_paren<'a>(tokens: &[Token<'a>], open: usize) -> Option<&'a str> {
    let mut end = open;
    loop {
        if end > 0 && tokens[end - 1].text == ">" {
            let mut level = 0i32;
            let mut i = end;
            while i > 0 {
                i -= 1;
                match tokens[i].text {
                    ">" => level += 1,
                    "<" => {
                        level -= 1;
                        if level == 0 {
                            break;
                        }
                    }
                    _ => {}
                }
            }
            end = i;
        } else {
            break;
        }
    }
    tokens[..end]
        .iter()
        .rev()
        .find(|token| token.word)
        .map(|token| token.text)
}

/// Pop frames whose block has closed.
///
/// An opened frame is done once the depth falls back to its base. An unopened
/// frame (a body-less declaration) is done only after the depth passes below
/// its base, so a following `{` on the next line can still open it.
fn close_frames(frames: &mut Vec<Frame>, depth: i32) {
    loop {
        let done = match frames.last() {
            Some(frame) => {
                (frame.opened && depth <= frame.base) || (!frame.opened && depth < frame.base)
            }
            None => break,
        };
        if done {
            frames.pop();
        } else {
            break;
        }
    }
}

/// Dotted scope of the opened frames, prefixed by the package.
fn scope_of(package: &[String], frames: &[Frame]) -> String {
    let mut parts: Vec<&str> = package.iter().map(|part| part.as_str()).collect();
    parts.extend(
        frames
            .iter()
            .filter(|frame| frame.opened)
            .map(|frame| frame.name.as_str()),
    );
    parts.join(".")
}

/// Package declared on `code`, if this is a package line.
fn package_of(code: &str) -> Option<Vec<String>> {
    let trimmed = code.trim();
    let rest = trimmed.strip_prefix("package")?;
    if !rest.starts_with(|c: char| c.is_whitespace()) {
        return None;
    }
    let name = rest.trim_start().split(';').next().unwrap_or("").trim();
    if name.is_empty() {
        return None;
    }
    Some(
        name.split('.')
            .filter(|part| !part.is_empty())
            .map(|part| part.to_string())
            .collect(),
    )
}

/// Whether `text` contains `symbol` bounded by non-identifier characters.
fn mentions(text: &str, symbol: &str) -> bool {
    if symbol.is_empty() {
        return false;
    }
    let mut start = 0;
    while let Some(offset) = text[start..].find(symbol) {
        let begin = start + offset;
        let end = begin + symbol.len();
        let before_ok = text[..begin]
            .chars()
            .next_back()
            .map_or(true, |c| !is_word(c));
        let after_ok = text[end..].chars().next().map_or(true, |c| !is_word(c));
        if before_ok && after_ok {
            return true;
        }
        // Overlapping matches cannot be whole words; continue after this one.
        start = end;
    }
    false
}

/// Whether `c` can be part of an identifier.
fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// One identifier or punctuation token of a code line.
#[derive(Clone, Copy)]
struct Token<'a> {
    text: &'a str,
    word: bool,
}

/// Split `code` into identifier and punctuation tokens.
fn tokens(code: &str) -> Vec<Token<'_>> {
    let mut out = Vec::new();
    let mut index = 0;
    while index < code.len() {
        let c = code[index..].chars().next().unwrap();
        if c.is_whitespace() {
            index += c.len_utf8();
            continue;
        }
        if is_word(c) {
            let start = index;
            index += c.len_utf8();
            while index < code.len() {
                let next = code[index..].chars().next().unwrap();
                if !is_word(next) {
                    break;
                }
                index += next.len_utf8();
            }
            out.push(Token {
                text: &code[start..index],
                word: true,
            });
        } else {
            let end = index + c.len_utf8();
            out.push(Token {
                text: &code[index..end],
                word: false,
            });
            index = end;
        }
    }
    out
}

/// Cross-line lexical state for [`code_only`].
#[derive(Default)]
struct ScanState {
    block_comment: bool,
    raw_string: bool,
}

/// `line` with comments and string/character literals removed.
///
/// Braces inside strings and comments must not change the scope stack. Block
/// comments and Kotlin raw strings can continue on the next line, so their
/// state is carried in `state`.
fn code_only(line: &str, state: &mut ScanState) -> String {
    let chars: Vec<char> = line.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if state.raw_string {
            if c == '"' && chars.get(i + 1) == Some(&'"') && chars.get(i + 2) == Some(&'"') {
                state.raw_string = false;
                i += 3;
            } else {
                i += 1;
            }
            continue;
        }
        if state.block_comment {
            if c == '*' && chars.get(i + 1) == Some(&'/') {
                state.block_comment = false;
                i += 2;
            } else {
                i += 1;
            }
            continue;
        }
        match c {
            '/' if chars.get(i + 1) == Some(&'/') => break,
            '/' if chars.get(i + 1) == Some(&'*') => {
                state.block_comment = true;
                i += 2;
            }
            '"' => {
                if chars.get(i + 1) == Some(&'"') && chars.get(i + 2) == Some(&'"') {
                    state.raw_string = true;
                    i += 3;
                } else {
                    i += 1;
                    while i < chars.len() {
                        if chars[i] == '\\' {
                            i += 2;
                        } else if chars[i] == '"' {
                            i += 1;
                            break;
                        } else {
                            i += 1;
                        }
                    }
                }
            }
            '\'' => {
                i += 1;
                while i < chars.len() {
                    if chars[i] == '\\' {
                        i += 2;
                    } else if chars[i] == '\'' {
                        i += 1;
                        break;
                    } else {
                        i += 1;
                    }
                }
            }
            _ => {
                out.push(c);
                i += 1;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decl(path: &str, scope: &str, line: usize) -> Decl {
        Decl {
            path: path.to_string(),
            scope: scope.to_string(),
            line,
        }
    }

    fn usage(path: &str, line: usize, scope: &str) -> Usage {
        Usage {
            path: path.to_string(),
            line,
            scope: scope.to_string(),
            text: String::new(),
        }
    }

    const TWO_CLASSES: &str = "\
package com.app

class Main {
    fun taste() {
        taste()
    }
}

class Banana {
    fun taste() {
        taste()
    }
}
";

    #[test]
    fn parse_two_declarations() {
        let files = vec![(
            "Main.kt".to_string(),
            "package com.app\nclass Main\nobject Other\n",
        )];
        let decls = parse_declarations(&files);
        assert_eq!(decls.len(), 2);
        assert_eq!(decls[0].scope, "com.app.Main");
        assert_eq!(decls[0].line, 2);
        assert_eq!(decls[1].scope, "com.app.Other");
        assert_eq!(decls[1].line, 3);
    }

    #[test]
    fn scope_chain_nested() {
        let files = vec![(
            "Main.kt".to_string(),
            "package com.app\nclass Main {\n    object Inner {\n        fun taste() {}\n    }\n}\n",
        )];
        let decls = parse_declarations(&files);
        let scopes: Vec<&str> = decls.iter().map(|d| d.scope.as_str()).collect();
        assert_eq!(
            scopes,
            vec!["com.app.Main", "com.app.Main.Inner", "com.app.Main.Inner"]
        );
    }

    #[test]
    fn parse_usages_finds_whole_words() {
        let files = vec![("Main.kt".to_string(), TWO_CLASSES)];
        let usages = parse_usages(&files, "taste");
        let scopes: Vec<&str> = usages.iter().map(|u| u.scope.as_str()).collect();
        assert_eq!(
            scopes,
            vec![
                "com.app.Main",
                "com.app.Main.taste",
                "com.app.Banana",
                "com.app.Banana.taste"
            ]
        );
        assert_eq!(usages[1].text, "taste()");
        // `tasteless` is not a whole-word match.
        let other = vec![("A.kt".to_string(), "class A { fun tasteless() {} }\n")];
        assert!(parse_usages(&other, "taste").is_empty());
    }

    #[test]
    fn same_scope_exact() {
        let declaration = decl("A.kt", "com.app.Main.taste", 3);
        let hit = usage("A.kt", 4, "com.app.Main.taste");
        assert!(same_scope(&declaration, &hit));
    }

    #[test]
    fn same_scope_nested() {
        let declaration = decl("A.kt", "com.app.Main", 3);
        let nested = usage("A.kt", 4, "com.app.Main.Inner.taste");
        let sibling = usage("A.kt", 5, "com.app.Mainish");
        assert!(same_scope(&declaration, &nested));
        assert!(!same_scope(&declaration, &sibling));
    }

    #[test]
    fn scoped_filters_the_other_class() {
        let decls = vec![decl("Main.kt", "com.app.Main", 3)];
        let usages = vec![
            usage("Main.kt", 4, "com.app.Main.taste"),
            usage("Main.kt", 10, "com.app.Banana.taste"),
        ];
        let kept = scoped_usages(&decls, &usages, "taste");
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].scope, "com.app.Main.taste");
    }

    #[test]
    fn all_kept_in_own_class() {
        let decls = vec![decl("Main.kt", "com.app.Main", 3)];
        let usages = vec![
            usage("Main.kt", 4, "com.app.Main.taste"),
            usage("Main.kt", 5, "com.app.Main.eat"),
            usage("Main.kt", 6, "com.app.Main.Inner.deep"),
        ];
        assert_eq!(scoped_usages(&decls, &usages, "taste").len(), 3);
    }

    #[test]
    fn summary_reports_kept_and_excluded() {
        let decls = vec![decl("Main.kt", "com.app.Main", 3)];
        let usages = vec![
            usage("Main.kt", 4, "com.app.Main.taste"),
            usage("Main.kt", 5, "com.app.Main.eat"),
            usage("Main.kt", 6, "com.app.Main.Inner"),
            usage("Banana.kt", 2, "com.app.Banana.taste"),
        ];
        assert_eq!(
            summary(&decls, &usages, "taste"),
            "3 usage(s) for com.app.Main.taste, 1 excluded from com.app.Banana.taste"
        );
    }

    #[test]
    fn empty_files() {
        assert!(parse_declarations(&[]).is_empty());
        assert!(parse_usages(&[], "taste").is_empty());
        assert!(scoped_usages(&[], &[], "taste").is_empty());
        assert_eq!(summary(&[], &[], "taste"), "0 usage(s) for taste");
        let blank = vec![("Blank.kt".to_string(), "")];
        assert!(parse_declarations(&blank).is_empty());
        assert!(parse_usages(&blank, "taste").is_empty());
    }
}
