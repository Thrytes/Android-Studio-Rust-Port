//! Super declaration navigation (RS-447).
//!
//! "Navigate to Super Declaration" on a method should offer every original
//! declaration when more than one parent defines it. Kotlin lists supertypes
//! after a colon (`class A : B(), C`), Java after `extends` / `implements`.
//! Matching is by simple name, so generics, constructor calls and package
//! qualifiers are stripped before a supertype is recorded.

use std::collections::{HashSet, VecDeque};

/// One type declaration and its direct supertypes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeDecl {
    pub name: String,
    pub supers: Vec<String>,
}

/// Parse every `class` / `interface` declaration in `text`.
///
/// Supertypes are simple names: generics, constructor calls and package
/// qualifiers are stripped, and each list is deduplicated and sorted.
pub fn parse_types(text: &str) -> Vec<TypeDecl> {
    let tokens = tokenize(text);
    let mut out: Vec<TypeDecl> = Vec::new();
    let mut i = 0;

    while i < tokens.len() {
        // `Foo::class` and `Foo.class` are member accesses, not declarations.
        let prev = i.checked_sub(1).map(|p| tokens[p].text);
        if is_type_keyword(tokens[i].text) && prev != Some(".") && prev != Some(":") {
            if let Some((decl, next)) = parse_type(&tokens, i) {
                merge_type(&mut out, decl);
                i = next;
                continue;
            }
        }
        i += 1;
    }

    out
}

/// Fold a repeated declaration of the same simple name into one entry.
///
/// Nested or partial declarations can share a name; the navigation view wants
/// the union of their supertypes, sorted and deduplicated.
fn merge_type(out: &mut Vec<TypeDecl>, mut decl: TypeDecl) {
    decl.supers.sort();
    decl.supers.dedup();
    match out.iter_mut().find(|d| d.name == decl.name) {
        Some(existing) => {
            existing.supers.extend(decl.supers);
            existing.supers.sort();
            existing.supers.dedup();
        }
        None => out.push(decl),
    }
}

/// Parse one declaration starting at the `class` / `interface` token `start`.
///
/// Returns the declaration and the index of the token where its header ends,
/// so the caller can keep scanning the body for nested types.
fn parse_type(tokens: &[Token<'_>], start: usize) -> Option<(TypeDecl, usize)> {
    let mut i = start + 1;
    let name = tokens.get(i)?;
    if !is_identifier(name.text) {
        // Anonymous declarations (`object : Runnable`) have no name to index.
        return None;
    }
    let name = name.text.to_string();
    i += 1;

    // Skip type parameters, modifiers, annotations and the primary
    // constructor between the name and the supertype clause.
    loop {
        match tokens.get(i).map(|t| t.text) {
            Some("<") => i = skip_balanced(tokens, i, "<", ">"),
            Some("(") => i = skip_balanced(tokens, i, "(", ")"),
            Some("@") => i = skip_annotation(tokens, i),
            Some("constructor") | Some("public") | Some("private") | Some("protected")
            | Some("internal") | Some("open") | Some("abstract") | Some("final")
            | Some("sealed") | Some("data") | Some("inline") | Some("value") => i += 1,
            _ => break,
        }
    }

    let mut supers = Vec::new();
    loop {
        match tokens.get(i).map(|t| t.text) {
            Some(":") => {
                i += 1;
                // Kotlin list: comma separated, ends at the body or `where`.
                i = collect_supers(tokens, i, &mut supers, &[",", "{", "}", "where"]);
            }
            Some("extends") | Some("implements") => {
                i += 1;
                // Java list: `implements` starts its own clause.
                i = collect_supers(
                    tokens,
                    i,
                    &mut supers,
                    &[",", "{", "}", "extends", "implements", "permits"],
                );
            }
            _ => break,
        }
    }

    supers.sort();
    supers.dedup();

    Some((TypeDecl { name, supers }, i))
}

/// Read one comma separated supertype list, appending normalized names.
fn collect_supers(
    tokens: &[Token<'_>],
    mut i: usize,
    out: &mut Vec<String>,
    stop: &[&str],
) -> usize {
    loop {
        let end = entry_end(tokens, i, stop);
        if let Some(name) = normalize_supertype(&tokens[i..end]) {
            out.push(name);
        }
        i = end;
        if tokens.get(i).map(|t| t.text) == Some(",") {
            i += 1;
        } else {
            return i;
        }
    }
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
            // of the name the navigation view matches on.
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

/// One method declaration at a 1-based line in `path`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decl {
    pub class: String,
    pub method: String,
    pub path: String,
    pub line: usize,
}

/// Scan `text` for method declarations inside class bodies, sorted.
///
/// A method starts at `fun name(` (Kotlin) or `void name(` (Java). `path` is
/// stored verbatim and `line` is 1-based.
pub fn parse_declarations(path: &str, text: &str) -> Vec<Decl> {
    let mut out = Vec::new();
    let mut frames: Vec<ClassFrame> = Vec::new();
    let mut depth: i32 = 0;
    let mut scan = ScanState::default();

    for (index, raw) in text.lines().enumerate() {
        let code = code_only(raw, &mut scan);
        if code.trim().is_empty() {
            continue;
        }

        if let Some(name) = class_on(&code) {
            frames.push(ClassFrame {
                name,
                base: depth,
                opened: false,
            });
        }

        if let Some(class) = frames.last().map(|frame| frame.name.clone()) {
            for method in methods_on(&code) {
                out.push(Decl {
                    class: class.clone(),
                    method,
                    path: path.to_string(),
                    line: index + 1,
                });
            }
        }

        depth += brace_delta(&code);
        close_frames(&mut frames, depth, code.contains('{'));
    }

    sort_decls(&mut out);
    out
}

/// All transitive parents of `class`, first-seen order.
///
/// `class` itself is never returned, even when the hierarchy has a cycle.
pub fn parent_chain(supers: &[TypeDecl], class: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut queue: VecDeque<String> = VecDeque::new();
    seen.insert(class.to_string());

    // Seed with the direct parents of every declaration carrying this name
    // (nested types can share a simple name).
    for decl in supers.iter().filter(|d| d.name == class) {
        for parent in &decl.supers {
            if seen.insert(parent.clone()) {
                out.push(parent.clone());
                queue.push_back(parent.clone());
            }
        }
    }

    while let Some(current) = queue.pop_front() {
        for decl in supers.iter().filter(|d| d.name == current) {
            for parent in &decl.supers {
                if seen.insert(parent.clone()) {
                    out.push(parent.clone());
                    queue.push_back(parent.clone());
                }
            }
        }
    }

    out
}

/// The same method as `target`, declared in any direct or transitive parent.
///
/// Candidates are deduplicated and sorted, so a method inherited from two
/// interfaces offers both original declarations.
pub fn super_methods(decls: &[Decl], supers: &[TypeDecl], target: &Decl) -> Vec<Decl> {
    let chain = parent_chain(supers, &target.class);
    let mut out: Vec<Decl> = decls
        .iter()
        .filter(|decl| decl.method == target.method && chain.contains(&decl.class))
        .cloned()
        .collect();
    sort_decls(&mut out);
    out.dedup();
    out
}

/// Popup labels for super declarations, one `Class.method` per candidate.
pub fn offered(candidates: &[Decl]) -> Vec<String> {
    candidates
        .iter()
        .map(|candidate| format!("{}.{}", candidate.class, candidate.method))
        .collect()
}

/// Status text for the navigation popup.
pub fn summary(candidates: &[Decl]) -> String {
    format!("{} super declaration(s)", candidates.len())
}

/// Sort declarations by class, then method, path and line.
fn sort_decls(decls: &mut [Decl]) {
    decls.sort_by(|a, b| {
        (&a.class, &a.method, &a.path, a.line).cmp(&(&b.class, &b.method, &b.path, b.line))
    });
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

fn is_type_keyword(text: &str) -> bool {
    matches!(text, "class" | "interface")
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
    let mut i = start + 1;
    // Annotations may be qualified (`@a.b.Name`).
    while tokens
        .get(i)
        .map(|t| is_identifier(t.text) || t.text == ".")
        == Some(true)
    {
        i += 1;
    }
    if tokens.get(i).map(|t| t.text) == Some("(") {
        i = skip_balanced(tokens, i, "(", ")");
    }
    i
}

/// A class body whose brace block is still open.
struct ClassFrame {
    name: String,
    /// Brace depth just before the declaration line.
    base: i32,
    /// Whether the class's opening brace has been seen. A declaration and its
    /// `{` may sit on different lines.
    opened: bool,
}

/// Pop frames whose block has closed. An empty body such as `class A {}` has a
/// zero brace delta, so seeing `{` also counts as opening the frame.
fn close_frames(frames: &mut Vec<ClassFrame>, depth: i32, saw_open: bool) {
    loop {
        let done = match frames.last_mut() {
            Some(frame) => {
                if !frame.opened && (saw_open || depth > frame.base) {
                    frame.opened = true;
                }
                frame.opened && depth <= frame.base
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

/// An identifier with its byte span in the line.
struct Word<'a> {
    start: usize,
    end: usize,
    text: &'a str,
}

/// Identifier words, in source order.
fn words(code: &str) -> Vec<Word<'_>> {
    let chars: Vec<(usize, char)> = code.char_indices().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let (start, ch) = chars[i];
        if ch.is_alphabetic() || ch == '_' {
            let mut next = i + 1;
            while next < chars.len() && (chars[next].1.is_alphanumeric() || chars[next].1 == '_') {
                next += 1;
            }
            let end = chars
                .get(next)
                .map(|(offset, _)| *offset)
                .unwrap_or(code.len());
            out.push(Word {
                start,
                end,
                text: &code[start..end],
            });
            i = next;
        } else {
            i += 1;
        }
    }
    out
}

/// Name of the class or interface declared on this line, if any.
fn class_on(code: &str) -> Option<String> {
    let words = words(code);
    for (index, word) in words.iter().enumerate() {
        if !is_type_keyword(word.text) {
            continue;
        }
        // `Foo::class` / `Foo.class` are member accesses, not declarations.
        let before = code[..word.start].trim_end();
        if before.ends_with('.') || before.ends_with(':') {
            continue;
        }
        if let Some(name) = words.get(index + 1) {
            if is_identifier(name.text) {
                return Some(name.text.to_string());
            }
        }
    }
    None
}

/// Method names declared on this line: `fun name(` or `void name(`.
fn methods_on(code: &str) -> Vec<String> {
    let words = words(code);
    let mut out = Vec::new();

    for (index, word) in words.iter().enumerate() {
        if !matches!(word.text, "fun" | "void") {
            continue;
        }
        // `fun interface Listener {` is a modifier, not a function.
        if words.get(index + 1).map(|w| w.text) == Some("interface") {
            continue;
        }
        let Some(relative) = code[word.end..].find('(') else {
            continue;
        };
        let open = word.end + relative;
        // A `{` before the paren means a block, not a declaration header.
        if code[word.end..open].contains('{') {
            continue;
        }
        // The nearest identifier before the parameter list is the name. This
        // also handles `fun String.extension(` and generic type parameters.
        if let Some(name) = words
            .iter()
            .filter(|w| w.start >= word.end && w.end <= open && is_identifier(w.text))
            .last()
        {
            out.push(name.text.to_string());
        }
    }

    out
}

/// Count `{` minus `}`, ignoring comments and string bodies (already blanked
/// by `code_only`).
fn brace_delta(code: &str) -> i32 {
    code.chars().fold(0, |delta, ch| match ch {
        '{' => delta + 1,
        '}' => delta - 1,
        _ => delta,
    })
}

/// What survives across lines while blanking comments and strings.
#[derive(Default)]
struct ScanState {
    block_comment: bool,
}

/// Blank out comments and string/char literal bodies. Block comments can span
/// lines, so the state is carried from one line to the next.
fn code_only(line: &str, state: &mut ScanState) -> String {
    let chars: Vec<char> = line.chars().collect();
    let mut out = String::with_capacity(line.len());
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        if state.block_comment {
            if ch == '*' && chars.get(i + 1) == Some(&'/') {
                state.block_comment = false;
                i += 2;
            } else {
                i += 1;
            }
            out.push(' ');
            continue;
        }
        if ch == '/' && chars.get(i + 1) == Some(&'/') {
            break;
        }
        if ch == '/' && chars.get(i + 1) == Some(&'*') {
            state.block_comment = true;
            i += 2;
            out.push(' ');
            continue;
        }
        if ch == '"' || ch == '\'' {
            let quote = ch;
            i += 1;
            while i < chars.len() {
                if chars[i] == '\\' {
                    i += 2;
                    continue;
                }
                if chars[i] == quote {
                    i += 1;
                    break;
                }
                i += 1;
            }
            out.push(' ');
            continue;
        }
        out.push(ch);
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decl(class: &str, method: &str, line: usize) -> Decl {
        Decl {
            class: class.to_string(),
            method: method.to_string(),
            path: "Sample.kt".to_string(),
            line,
        }
    }

    #[test]
    fn parse_kotlin_type() {
        let types = parse_types("class Button : View(), Clickable {\n");

        assert_eq!(types.len(), 1);
        assert_eq!(types[0].name, "Button");
        assert_eq!(types[0].supers, vec!["Clickable", "View"]);
    }

    #[test]
    fn parse_java_type() {
        let types = parse_types("class MyView extends View implements Clickable, Focusable {}\n");

        assert_eq!(types.len(), 1);
        assert_eq!(types[0].name, "MyView");
        assert_eq!(types[0].supers, vec!["Clickable", "Focusable", "View"]);
    }

    #[test]
    fn parse_generic_supertype() {
        let types =
            parse_types("class Repo : Base<Item>(), java.util.ArrayList<String>() {}\n");

        assert_eq!(types[0].supers, vec!["ArrayList", "Base"]);
    }

    #[test]
    fn parent_chain_transitive() {
        let types = parse_types(
            "\
class C : B
class B : A
class A
",
        );

        assert_eq!(parent_chain(&types, "C"), vec!["B", "A"]);
    }

    #[test]
    fn parent_chain_cycle_safe() {
        let types = parse_types("class A : B\nclass B : A\n");

        assert_eq!(parent_chain(&types, "A"), vec!["B"]);
    }

    #[test]
    fn declarations_parsed() {
        let text = "\
class Screen {
    fun draw() {}
    override fun show() {}
}
";
        let decls = parse_declarations("Sample.kt", text);

        assert_eq!(decls.len(), 2);
        assert_eq!(decls[0], decl("Screen", "draw", 2));
        assert_eq!(decls[1], decl("Screen", "show", 3));
    }

    #[test]
    fn super_methods_two_parents() {
        let types = parse_types("class Child : Left, Right\ninterface Left\ninterface Right\n");
        let decls = vec![
            decl("Child", "render", 1),
            decl("Left", "render", 3),
            decl("Right", "render", 5),
        ];

        let candidates = super_methods(&decls, &types, &decl("Child", "render", 1));

        assert_eq!(offered(&candidates), vec!["Left.render", "Right.render"]);
    }

    #[test]
    fn super_methods_none() {
        let types = parse_types("class Child : Parent\nclass Parent\n");
        let decls = vec![decl("Child", "run", 1), decl("Parent", "walk", 2)];

        assert!(super_methods(&decls, &types, &decl("Child", "run", 1)).is_empty());
    }

    #[test]
    fn offered_labels() {
        let candidates = vec![decl("Base", "onCreate", 4), decl("Mixin", "onCreate", 9)];

        assert_eq!(offered(&candidates), vec!["Base.onCreate", "Mixin.onCreate"]);
    }

    #[test]
    fn summary_text() {
        let candidates = vec![decl("Base", "run", 1), decl("Other", "run", 2)];

        assert_eq!(summary(&candidates), "2 super declaration(s)");
    }
}
