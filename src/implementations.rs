//! Go-to-implementation for interface methods (RS-048).
//!
//! `find` answers "which overrides of this interface method exist?" and
//! `implementations_of` answers "which types implement this interface?".
//! Kotlin and Java declarations are read from the same token stream; types are
//! matched by simple name because the editor index does not resolve packages.
//! Only direct supertypes are stored, and every query walks the transitive
//! chain with a visited set so cyclic hierarchies terminate.

use std::collections::{HashMap, HashSet, VecDeque};

/// One method declaration that overrides an interface method.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImplSite {
    pub type_name: String,
    pub method: String,
    pub path: String,
    pub line: usize,
}

/// Find declarations of `method` in every type implementing `target_type`.
///
/// `line` is 1-based. Results are ordered by `(path, line)` and deduped.
pub fn find(files: &[(String, &str)], target_type: &str, method: &str) -> Vec<ImplSite> {
    let decls = parse_files(files);
    let hierarchy = hierarchy(&decls);
    let mut sites = Vec::new();

    for decl in &decls {
        if !implements(&hierarchy, &decl.name, target_type) {
            continue;
        }
        for (name, line) in &decl.methods {
            if name == method {
                sites.push(ImplSite {
                    type_name: decl.name.clone(),
                    method: name.clone(),
                    path: decl.path.clone(),
                    line: *line,
                });
            }
        }
    }

    sites.sort_by(|a, b| (&a.path, a.line).cmp(&(&b.path, b.line)));
    sites.dedup_by(|a, b| a.path == b.path && a.line == b.line);
    sites
}

/// Declarations of every type implementing `target_type`, as
/// `(type_name, path, line)` ordered by `(path, line)` and deduped.
pub fn implementations_of(
    files: &[(String, &str)],
    target_type: &str,
) -> Vec<(String, String, usize)> {
    let decls = parse_files(files);
    let hierarchy = hierarchy(&decls);
    let mut out: Vec<(String, String, usize)> = decls
        .iter()
        .filter(|decl| implements(&hierarchy, &decl.name, target_type))
        .map(|decl| (decl.name.clone(), decl.path.clone(), decl.line))
        .collect();

    out.sort_by(|a, b| (&a.1, a.2).cmp(&(&b.1, b.2)));
    out.dedup_by(|a, b| a.1 == b.1 && a.2 == b.2);
    out
}

/// Every method declaration in `text`, as `(type, method, parameter types)`.
///
/// Kotlin (`fun name(...)`) and Java (`[modifiers] Type name(...)`) forms are
/// both recognized, and nested types are reported under their own name.
/// Constructors and anonymous objects contribute nothing.
pub fn parse_methods(text: &str) -> Vec<(String, String, Vec<String>)> {
    let tokens = tokenize(text);
    let mut out = Vec::new();
    scan_methods(&tokens, 0, tokens.len(), "", 0, &mut out);
    out
}

/// Parameter types of one method signature, Kotlin or Java.
///
/// `fun foo(a: Int, b: String)` yields `["Int", "String"]`; the Java form
/// `void foo(int a, String b)` yields `["int", "String"]`. Annotations,
/// modifiers, nullability markers and default values are dropped.
pub fn signature_params(signature: &str) -> Vec<String> {
    let tokens = tokenize(signature);
    let mut i = 0;
    while i < tokens.len() {
        match tokens[i].text {
            "@" => i = skip_annotation(&tokens, i),
            "(" => return params_in_parens(&tokens, i),
            _ => i += 1,
        }
    }
    Vec::new()
}

/// Candidate `sites` for `method`, best first.
///
/// A site carrying an exact parameter match is preferred over a same-name
/// match; within one tier, sites declared on `target_type` come first. A site
/// whose method is a bare name has no parameter information, so it only counts
/// as an exact match when `params` is empty.
pub fn best_match<'a>(
    sites: &'a [ImplSite],
    target_type: &str,
    method: &str,
    params: &[String],
) -> Vec<&'a ImplSite> {
    let name = method_name(method);
    let candidates: Vec<&ImplSite> = sites
        .iter()
        .filter(|site| method_name(&site.method) == name)
        .collect();
    let exact: Vec<&ImplSite> = candidates
        .iter()
        .copied()
        .filter(|site| match site_params(site) {
            Some(found) => found == params,
            None => params.is_empty(),
        })
        .collect();

    let mut chosen = if exact.is_empty() { candidates } else { exact };
    chosen.sort_by_key(|site| if site.type_name == target_type { 0 } else { 1 });
    chosen
}

/// Supertypes of `target` that declare `method`, nearest first.
///
/// The hierarchy is walked breadth first, so direct supertypes come before
/// their own parents. Each name appears once and cycles terminate.
pub fn inherited_match(decls: &[TypeDecl], target: &str, method: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut queue = VecDeque::new();
    let mut out: Vec<String> = Vec::new();
    seen.insert(target.to_string());

    for decl in decls.iter().filter(|decl| decl.name == target) {
        for sup in &decl.supertypes {
            if seen.insert(sup.clone()) {
                queue.push_back(sup.clone());
            }
        }
    }

    while let Some(current) = queue.pop_front() {
        let declares = decls.iter().any(|decl| {
            decl.name == current && decl.methods.iter().any(|(name, _)| name == method)
        });
        if declares && !out.contains(&current) {
            out.push(current.clone());
        }
        for decl in decls.iter().filter(|decl| decl.name == current) {
            for sup in &decl.supertypes {
                if seen.insert(sup.clone()) {
                    queue.push_back(sup.clone());
                }
            }
        }
    }

    out
}

/// `Type.method` entries where the same type declares `method` with more than
/// one signature, sorted by type then method.
///
/// A signature is the parameter list when the recorded method carries one, and
/// the declaration location otherwise (the site type has no parameter field).
pub fn ambiguous(sites: &[ImplSite]) -> Vec<String> {
    let mut groups: HashMap<(String, String), HashSet<String>> = HashMap::new();
    for site in sites {
        let name = method_name(&site.method);
        let key = (site.type_name.clone(), name.to_string());
        let signature = match site_params(site) {
            Some(params) => format!("{}({})", name, params.join(",")),
            None => format!("{}:{}", site.path, site.line),
        };
        groups.entry(key).or_default().insert(signature);
    }

    let mut out: Vec<String> = groups
        .into_iter()
        .filter(|(_, signatures)| signatures.len() > 1)
        .map(|((type_name, method), _)| format!("{}.{}", type_name, method))
        .collect();
    out.sort();
    out
}

fn method_name(method: &str) -> &str {
    method.split('(').next().unwrap_or(method).trim()
}

fn site_params(site: &ImplSite) -> Option<Vec<String>> {
    if site.method.contains('(') {
        Some(signature_params(&site.method))
    } else {
        None
    }
}

/// One type declaration and the method declarations in its body.
pub struct TypeDecl {
    name: String,
    supertypes: Vec<String>,
    path: String,
    line: usize,
    methods: Vec<(String, usize)>,
}

fn parse_files(files: &[(String, &str)]) -> Vec<TypeDecl> {
    let mut decls = Vec::new();
    for (path, text) in files {
        decls.extend(parse_file(path, text));
    }
    decls
}

fn parse_file(path: &str, text: &str) -> Vec<TypeDecl> {
    let tokens = tokenize(text);
    let mut decls = Vec::new();
    let mut i = 0;

    while i < tokens.len() {
        // `Foo::class` and `Foo.class` are member accesses, not declarations.
        let prev = i.checked_sub(1).map(|p| tokens[p].text);
        if is_decl_keyword(tokens[i].text) && prev != Some(".") && prev != Some(":") {
            if let Some((decl, next)) = parse_declaration(&tokens, i, path) {
                decls.push(decl);
                // Resume inside the body so nested types are still discovered.
                i = next;
                continue;
            }
        }
        i += 1;
    }

    decls
}

/// Type name -> direct supertypes, merged across every declaration.
fn hierarchy(decls: &[TypeDecl]) -> HashMap<String, Vec<String>> {
    let mut map: HashMap<String, Vec<String>> = HashMap::new();
    for decl in decls {
        let direct = map.entry(decl.name.clone()).or_default();
        for sup in &decl.supertypes {
            if !direct.contains(sup) {
                direct.push(sup.clone());
            }
        }
    }
    map
}

/// Whether `target` appears in the transitive supertype chain of `type_name`.
///
/// The visited set makes `A : B, B : A` terminate. A type is never its own
/// implementation, even when a cycle leads back to it.
fn implements(hierarchy: &HashMap<String, Vec<String>>, type_name: &str, target: &str) -> bool {
    if type_name == target {
        return false;
    }

    let mut seen = HashSet::new();
    let mut queue = VecDeque::new();
    seen.insert(type_name.to_string());

    if let Some(direct) = hierarchy.get(type_name) {
        for sup in direct {
            queue.push_back(sup.clone());
        }
    }

    while let Some(current) = queue.pop_front() {
        if current == target {
            return true;
        }
        if !seen.insert(current.clone()) {
            continue;
        }
        if let Some(direct) = hierarchy.get(&current) {
            for sup in direct {
                queue.push_back(sup.clone());
            }
        }
    }

    false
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
    matches!(text, "class" | "interface" | "object" | "enum" | "record")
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
                for (_, n) in chars.by_ref() {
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

/// Parameter types inside the balanced `(...)` opened at `open`.
fn params_in_parens(tokens: &[Token<'_>], open: usize) -> Vec<String> {
    let close = skip_balanced(tokens, open, "(", ")");
    let end = if close > open && tokens.get(close - 1).map(|t| t.text) == Some(")") {
        close - 1
    } else {
        close
    };

    let mut out = Vec::new();
    let mut seg = open + 1;
    let mut depth = 0usize;
    let mut i = open + 1;
    while i < end {
        match tokens[i].text {
            "<" | "(" | "[" | "{" => depth += 1,
            ">" | ")" | "]" | "}" => depth = depth.saturating_sub(1),
            "," if depth == 0 => {
                if let Some(param) = param_type(&tokens[seg..i]) {
                    out.push(param);
                }
                seg = i + 1;
            }
            _ => {}
        }
        i += 1;
    }
    if seg < end {
        if let Some(param) = param_type(&tokens[seg..end]) {
            out.push(param);
        }
    }
    out
}

/// Type of one parameter, Kotlin (`name: Type`) or Java (`Type name`).
fn param_type(tokens: &[Token<'_>]) -> Option<String> {
    let mut start = 0;
    loop {
        match tokens.get(start).map(|t| t.text) {
            Some("@") => start = skip_annotation(tokens, start),
            Some(text) if is_param_modifier(text) => start += 1,
            _ => break,
        }
    }
    let tokens = &tokens[start..];
    if tokens.is_empty() {
        return None;
    }

    // A default value is not part of the type.
    let mut depth = 0usize;
    let mut end = tokens.len();
    for (i, token) in tokens.iter().enumerate() {
        match token.text {
            "<" | "(" | "[" | "{" => depth += 1,
            ">" | ")" | "]" | "}" => depth = depth.saturating_sub(1),
            "=" if depth == 0 => {
                end = i;
                break;
            }
            _ => {}
        }
    }
    let tokens = &tokens[..end];

    // Kotlin: the type follows the first top-level colon.
    depth = 0;
    for (i, token) in tokens.iter().enumerate() {
        match token.text {
            "<" | "(" | "[" => depth += 1,
            ">" | ")" | "]" => depth = depth.saturating_sub(1),
            ":" if depth == 0 => return join_type(&tokens[i + 1..]),
            _ => {}
        }
    }

    // Java: the last identifier is the parameter name.
    let name = tokens.iter().rposition(|t| is_identifier(t.text))?;
    if name == 0 {
        return join_type(tokens);
    }
    join_type(&tokens[..name])
}

/// Concatenate type tokens, dropping annotations and nullability markers.
fn join_type(tokens: &[Token<'_>]) -> Option<String> {
    let mut out = String::new();
    let mut i = 0;
    while i < tokens.len() {
        match tokens[i].text {
            "@" => i = skip_annotation(tokens, i),
            "?" | "!" => i += 1,
            "..." => {
                out.push_str("[]");
                i += 1;
            }
            text => {
                out.push_str(text);
                i += 1;
            }
        }
    }
    let out = out.trim();
    if out.is_empty() {
        None
    } else {
        Some(out.to_string())
    }
}

fn is_param_modifier(text: &str) -> bool {
    matches!(
        text,
        "val"
            | "var"
            | "vararg"
            | "final"
            | "in"
            | "out"
            | "crossinline"
            | "noinline"
            | "reified"
            | "lateinit"
    )
}

/// Parse one declaration starting at the keyword token `start`.
///
/// Returns the declaration and the index of the token where its header ends
/// (typically `{`), so the caller can keep scanning the body.
fn parse_declaration(tokens: &[Token<'_>], start: usize, path: &str) -> Option<(TypeDecl, usize)> {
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
                    let end = entry_end(
                        tokens,
                        i,
                        &[",", "{", "}", "extends", "implements", "permits"],
                    );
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

    // The body is the `{` that follows the header; declarations without a
    // body (`interface Shape`) simply contribute no methods.
    let mut body_start = i;
    if matches!(
        tokens.get(body_start).map(|t| t.text),
        Some("where") | Some("permits")
    ) {
        while let Some(token) = tokens.get(body_start) {
            if token.text == "{" || token.text == ";" {
                break;
            }
            body_start += 1;
        }
    }

    let mut methods = Vec::new();
    if tokens.get(body_start).map(|t| t.text) == Some("{") {
        let body_end = skip_balanced(tokens, body_start, "{", "}");
        methods = collect_methods(tokens, body_start, body_end, &name);
    }

    Some((
        TypeDecl {
            name,
            supertypes,
            path: path.to_string(),
            line,
            methods,
        },
        i,
    ))
}

/// Collect method declarations in one token region, descending into nested
/// types and skipping their bodies so each method is reported once.
fn scan_methods(
    tokens: &[Token<'_>],
    start: usize,
    end: usize,
    type_name: &str,
    body_brace: usize,
    out: &mut Vec<(String, String, Vec<String>)>,
) {
    let mut i = start;
    while i < end {
        let prev = i.checked_sub(1).map(|p| tokens[p].text);
        if is_decl_keyword(tokens[i].text) && prev != Some(".") && prev != Some(":") {
            if let Some((name, brace, body_end)) = type_body(tokens, i) {
                let content_end = if body_end > brace && tokens[body_end - 1].text == "}" {
                    body_end - 1
                } else {
                    body_end
                };
                scan_methods(tokens, brace + 1, content_end, &name, brace, out);
                i = body_end;
                continue;
            }
        }
        if !type_name.is_empty()
            && i + 1 < end
            && tokens[i + 1].text == "("
            && is_method_declaration(tokens, i, body_brace, type_name)
        {
            out.push((
                type_name.to_string(),
                tokens[i].text.to_string(),
                params_in_parens(tokens, i + 1),
            ));
        }
        i += 1;
    }
}

/// Type name and body token range for the declaration keyword at `start`.
fn type_body(tokens: &[Token<'_>], start: usize) -> Option<(String, usize, usize)> {
    let (decl, next) = parse_declaration(tokens, start, "")?;
    let mut i = next;
    if matches!(
        tokens.get(i).map(|t| t.text),
        Some("where") | Some("permits")
    ) {
        while let Some(token) = tokens.get(i) {
            if token.text == "{" || token.text == ";" {
                break;
            }
            i += 1;
        }
    }
    if tokens.get(i).map(|t| t.text) != Some("{") {
        return None;
    }
    Some((decl.name, i, skip_balanced(tokens, i, "{", "}")))
}

/// Method declarations inside one type body, as `(name, line)`.
fn collect_methods(
    tokens: &[Token<'_>],
    body_start: usize,
    body_end: usize,
    type_name: &str,
) -> Vec<(String, usize)> {
    let mut out = Vec::new();
    let mut i = body_start + 1;

    while i + 1 < body_end {
        if tokens[i + 1].text == "(" && is_method_declaration(tokens, i, body_start, type_name) {
            out.push((tokens[i].text.to_string(), tokens[i].line));
        }
        i += 1;
    }

    out
}

/// Whether the identifier at `index` starts a method declaration.
///
/// Kotlin uses `fun name(`; Java uses `[modifiers] [type] name(`. Control
/// statements and calls are rejected: their line has no return type before the
/// name, or starts with a control keyword.
fn is_method_declaration(
    tokens: &[Token<'_>],
    index: usize,
    body_start: usize,
    type_name: &str,
) -> bool {
    let token = tokens[index];
    if !is_identifier(token.text) || is_control_keyword(token.text) {
        return false;
    }
    // Constructors share the type name but are not overrides.
    if token.text == type_name {
        return false;
    }

    let line = token.line;
    let mut start = index;
    while start > body_start && tokens[start - 1].line == line {
        start -= 1;
    }

    // Kotlin: `[modifiers] fun name(`.
    if let Some(fun) = (start..index).find(|&j| tokens[j].text == "fun") {
        // An extension receiver (`fun Foo.bar(`) is not the member `bar`.
        return !tokens[fun + 1..index].iter().any(|t| t.text == ".");
    }

    // Java: strip annotations and modifiers, then require a return type before
    // the name. A bare `name(` call leaves the prefix empty.
    let mut prefix: Vec<&str> = Vec::new();
    let mut j = start;
    while j < index {
        if tokens[j].text == "@" {
            j = skip_annotation(tokens, j);
        } else if is_modifier(tokens[j].text) {
            j += 1;
        } else {
            prefix.push(tokens[j].text);
            j += 1;
        }
    }

    if prefix.is_empty() {
        return false;
    }
    if prefix.contains(&"=") {
        return false;
    }
    if is_control_keyword(prefix[0]) {
        return false;
    }
    // `return foo(`, `new Foo(` and `throw foo(` are statements, not methods.
    if matches!(
        prefix.last().copied(),
        Some("return") | Some("new") | Some("throw") | Some("else") | Some("case")
    ) {
        return false;
    }
    // A call chained after `.` (`builder.foo(`) is not a declaration.
    if index > start && tokens[index - 1].text == "." {
        return false;
    }

    true
}

fn is_control_keyword(text: &str) -> bool {
    matches!(
        text,
        "if" | "else"
            | "for"
            | "while"
            | "do"
            | "switch"
            | "case"
            | "try"
            | "catch"
            | "finally"
            | "return"
            | "throw"
            | "new"
            | "break"
            | "continue"
            | "assert"
            | "synchronized"
            | "super"
            | "this"
    )
}

fn is_modifier(text: &str) -> bool {
    matches!(
        text,
        "public"
            | "private"
            | "protected"
            | "internal"
            | "abstract"
            | "final"
            | "static"
            | "open"
            | "override"
            | "synchronized"
            | "native"
            | "strictfp"
            | "default"
            | "sealed"
            | "suspend"
            | "inline"
            | "operator"
            | "infix"
            | "external"
            | "tailrec"
            | "vararg"
            | "lateinit"
            | "const"
            | "data"
            | "inner"
            | "value"
            | "annotation"
            | "companion"
    )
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

    #[test]
    fn direct_interface_implementation() {
        let files = vec![(
            "Shape.kt".to_string(),
            "interface Shape\nclass Circle : Shape\n",
        )];

        assert_eq!(
            implementations_of(&files, "Shape"),
            vec![("Circle".to_string(), "Shape.kt".to_string(), 2)]
        );
    }

    #[test]
    fn transitive_through_abstract_class() {
        let files = vec![(
            "Types.kt".to_string(),
            "interface Target\nabstract class Base : Target\nclass Impl : Base\n",
        )];

        assert_eq!(
            implementations_of(&files, "Target"),
            vec![
                ("Base".to_string(), "Types.kt".to_string(), 2),
                ("Impl".to_string(), "Types.kt".to_string(), 3),
            ]
        );
    }

    #[test]
    fn method_override_found_with_correct_line() {
        let files = vec![(
            "Runner.kt".to_string(),
            "\
interface Runner {
    fun run()
}
class FastRunner : Runner {
    override fun run() {
    }
}
",
        )];

        assert_eq!(
            find(&files, "Runner", "run"),
            vec![ImplSite {
                type_name: "FastRunner".to_string(),
                method: "run".to_string(),
                path: "Runner.kt".to_string(),
                line: 5,
            }]
        );
    }

    #[test]
    fn unrelated_class_excluded() {
        let files = vec![(
            "Other.kt".to_string(),
            "interface Target\nclass Other {\n    fun go() {}\n}\n",
        )];

        assert!(find(&files, "Target", "go").is_empty());
        assert!(implementations_of(&files, "Target").is_empty());
    }

    #[test]
    fn cycle_terminates() {
        let files = vec![("Cycle.kt".to_string(), "class A : B\nclass B : A\n")];

        assert_eq!(
            implementations_of(&files, "A"),
            vec![("B".to_string(), "Cycle.kt".to_string(), 2)]
        );
    }

    #[test]
    fn generic_supertype_normalized() {
        let files = vec![(
            "Boxes.kt".to_string(),
            "interface Target\nclass Box<T> : Target\nclass Impl : Box<String>\n",
        )];

        assert_eq!(
            implementations_of(&files, "Target"),
            vec![
                ("Box".to_string(), "Boxes.kt".to_string(), 2),
                ("Impl".to_string(), "Boxes.kt".to_string(), 3),
            ]
        );
    }

    #[test]
    fn dotted_supertype_keeps_last_segment() {
        let files = vec![(
            "Dotted.java".to_string(),
            "interface Target {}\nclass Impl extends com.example.Target {}\n",
        )];

        assert_eq!(
            implementations_of(&files, "Target"),
            vec![("Impl".to_string(), "Dotted.java".to_string(), 2)]
        );
    }

    #[test]
    fn multiple_files_are_merged() {
        let files = vec![
            ("Api.kt".to_string(), "interface Target\n"),
            ("Impl.java".to_string(), "class Impl implements Target {}\n"),
        ];

        assert_eq!(
            implementations_of(&files, "Target"),
            vec![("Impl".to_string(), "Impl.java".to_string(), 1)]
        );
    }

    #[test]
    fn duplicate_declarations_are_deduped() {
        let source = "interface Target\nclass Impl : Target {\n    fun go() {}\n}\n";
        let files = vec![
            ("Impl.kt".to_string(), source),
            ("Impl.kt".to_string(), source),
        ];

        let sites = find(&files, "Target", "go");
        assert_eq!(sites.len(), 1);
        assert_eq!(sites[0].type_name, "Impl");
        assert_eq!(sites[0].line, 3);

        assert_eq!(
            implementations_of(&files, "Target"),
            vec![("Impl".to_string(), "Impl.kt".to_string(), 2)]
        );
    }

    fn site(type_name: &str, method: &str) -> ImplSite {
        ImplSite {
            type_name: type_name.to_string(),
            method: method.to_string(),
            path: format!("{}.kt", type_name),
            line: 1,
        }
    }

    fn decl(name: &str, supertypes: &[&str], methods: &[&str]) -> TypeDecl {
        TypeDecl {
            name: name.to_string(),
            supertypes: supertypes.iter().map(|s| s.to_string()).collect(),
            path: "Types.kt".to_string(),
            line: 1,
            methods: methods.iter().map(|m| (m.to_string(), 1)).collect(),
        }
    }

    fn names(sites: Vec<&ImplSite>) -> Vec<String> {
        sites.into_iter().map(|s| s.type_name.clone()).collect()
    }

    #[test]
    fn signature_params_reads_kotlin_and_java_forms() {
        assert_eq!(
            signature_params("fun foo(a: Int, b: String)"),
            vec!["Int".to_string(), "String".to_string()]
        );
        assert_eq!(
            signature_params("public void put(Map<String, Integer> values, int[] keys)"),
            vec!["Map<String,Integer>".to_string(), "int[]".to_string()]
        );
        assert_eq!(
            signature_params("fun scale(factor: Int = 2, label: String?)"),
            vec!["Int".to_string(), "String".to_string()]
        );
        assert!(signature_params("run").is_empty());
        assert!(signature_params("fun run()").is_empty());
    }

    #[test]
    fn parse_methods_reports_type_name_and_params() {
        let source = "\
interface Shape {
    fun area(): Double
    fun scale(factor: Int)
}
class Circle : Shape {
    override fun area(): Double = 0.0
    override fun scale(factor: Int) {}
    fun move(dx: Int, dy: Int) {}
}
";
        assert_eq!(
            parse_methods(source),
            vec![
                ("Shape".to_string(), "area".to_string(), Vec::new()),
                (
                    "Shape".to_string(),
                    "scale".to_string(),
                    vec!["Int".to_string()]
                ),
                ("Circle".to_string(), "area".to_string(), Vec::new()),
                (
                    "Circle".to_string(),
                    "scale".to_string(),
                    vec!["Int".to_string()]
                ),
                (
                    "Circle".to_string(),
                    "move".to_string(),
                    vec!["Int".to_string(), "Int".to_string()]
                ),
            ]
        );
    }

    #[test]
    fn parse_methods_handles_nested_types_and_java() {
        let source = "\
class Outer {
    fun outer(x: Int) {}
    class Inner {
        fun inner(y: String) {}
    }
}
class JavaImpl implements Shape {
    public void run(int count, String name) {}
}
";
        assert_eq!(
            parse_methods(source),
            vec![
                (
                    "Outer".to_string(),
                    "outer".to_string(),
                    vec!["Int".to_string()]
                ),
                (
                    "Inner".to_string(),
                    "inner".to_string(),
                    vec!["String".to_string()]
                ),
                (
                    "JavaImpl".to_string(),
                    "run".to_string(),
                    vec!["int".to_string(), "String".to_string()]
                ),
            ]
        );
    }

    #[test]
    fn best_match_prefers_exact_parameters() {
        let sites = vec![
            site("Alpha", "run"),
            site("Beta", "run(Int)"),
            site("Gamma", "run(String)"),
        ];

        assert_eq!(
            names(best_match(&sites, "Target", "run", &["Int".to_string()])),
            vec!["Beta"]
        );
        assert_eq!(
            names(best_match(&sites, "Target", "run", &[])),
            vec!["Alpha"]
        );
        assert_eq!(
            names(best_match(
                &sites,
                "Target",
                "run",
                &["Boolean".to_string()]
            )),
            vec!["Alpha", "Beta", "Gamma"]
        );
    }

    #[test]
    fn best_match_prefers_the_target_type() {
        let sites = vec![site("Other", "run"), site("Target", "run")];

        assert_eq!(
            names(best_match(&sites, "Target", "run", &[])),
            vec!["Target", "Other"]
        );
    }

    #[test]
    fn inherited_match_walks_supertypes_nearest_first() {
        let decls = vec![
            decl("Impl", &["Mid"], &["run"]),
            decl("Mid", &["Base"], &[]),
            decl("Base", &["Root"], &["run"]),
            decl("Root", &[], &["run"]),
        ];

        assert_eq!(
            inherited_match(&decls, "Impl", "run"),
            vec!["Base".to_string(), "Root".to_string()]
        );
        assert!(inherited_match(&decls, "Impl", "missing").is_empty());
    }

    #[test]
    fn inherited_match_terminates_on_cycles() {
        let decls = vec![decl("A", &["B"], &[]), decl("B", &["A"], &["go"])];

        assert_eq!(inherited_match(&decls, "A", "go"), vec!["B".to_string()]);
    }

    #[test]
    fn ambiguous_reports_overloads_of_the_same_method() {
        let sites = vec![
            site("Box", "put(Int)"),
            site("Box", "put(String)"),
            site("Box", "get"),
            site("Other", "put(Int)"),
        ];

        assert_eq!(ambiguous(&sites), vec!["Box.put".to_string()]);
    }

    #[test]
    fn ambiguous_treats_redeclarations_at_different_lines_as_distinct() {
        let mut first = site("Box", "get");
        first.line = 3;
        let mut second = site("Box", "get");
        second.line = 9;

        assert_eq!(ambiguous(&[first, second]), vec!["Box.get".to_string()]);
    }
}
