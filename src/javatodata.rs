//! Convert a Java class to a record (parity catalog RS-490).
//!
//! A class is a candidate when it is an immutable data carrier: not abstract,
//! no `extends`, every field `final`, no setters, and no field writes outside
//! the constructor. The record keeps the class name and the final field types;
//! getters and the constructor are dropped because a record generates them.
//!
//! This is a heuristic scanner, not a Java parser. Comments and string
//! literals are masked first, then the source is tokenised and the class body
//! is walked brace by brace. The module is standalone: it never references
//! another module of the crate, so `rustc --test` can compile it on its own.

/// A field declared in the class body.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Field {
    ty: String,
    name: String,
    is_final: bool,
    is_static: bool,
}

/// Everything the record conversion needs from one class declaration.
#[derive(Debug, Default)]
struct ClassInfo {
    name: String,
    is_abstract: bool,
    extends: bool,
    fields: Vec<Field>,
    setters: Vec<String>,
    assignments: Vec<(String, usize)>,
    constructor_params: Option<Vec<(String, String)>>,
}

/// A Java token: an identifier/number or one punctuation character.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Tok {
    Word(String),
    Punct(char),
}

/// Token plus the 1-based source line it starts on.
#[derive(Debug, Clone)]
struct Token {
    tok: Tok,
    line: usize,
}

/// Whether `text` is an immutable data carrier that can become a record.
pub fn eligible(text: &str) -> bool {
    match analyze(text) {
        Ok(info) => ineligibility(&info).is_none(),
        Err(_) => false,
    }
}

/// Render the class in `text` as a Java record, or explain why it is not one.
pub fn to_record(text: &str) -> Result<String, String> {
    let info = analyze(text)?;
    if let Some(reason) = ineligibility(&info) {
        return Err(reason);
    }
    let components = record_components(&info);
    Ok(format!(
        "public record {}({}) {{ }}",
        info.name,
        components.join(", ")
    ))
}

/// Suggest a record accessor for every getter found in `files`.
///
/// Each entry is `path:line: getX() -> x()`. A field whose getter never
/// appears produces no entry, and a getter shared by two fields is reported
/// once, at its first occurrence.
pub fn accessor_changes(files: &[(String, &str)], class: &str, fields: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    for field in fields {
        let getter = getter_name(field);
        if seen.contains(&getter) {
            continue;
        }
        seen.push(getter.clone());
        if let Some((path, line)) = accessor_location(files, class, &getter) {
            out.push(format!("{path}:{line}: {getter}() -> {field}()"));
        }
    }
    out
}

/// Call sites of `accessor` as `(path, 1-based line)`.
///
/// Method declarations are not callers; a line with several calls is reported
/// once. `accessor` may be written with or without parentheses.
pub fn callers(files: &[(String, &str)], accessor: &str) -> Vec<(String, usize)> {
    let name = accessor_name(accessor);
    if name.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    for (path, text) in files {
        let cleaned = clean(text);
        for (index, line) in cleaned.lines().enumerate() {
            if line_has_caller(line, &name) {
                out.push((path.clone(), index + 1));
            }
        }
    }
    out
}

/// One-line result summary: `record Point, 3 accessor change(s)`.
pub fn summary(record: &str, changes: usize) -> String {
    format!(
        "record {}, {changes} accessor change(s)",
        record_name(record)
    )
}

/// First reason the class cannot become a record, if any.
fn ineligibility(info: &ClassInfo) -> Option<String> {
    if info.is_abstract {
        return Some("class is abstract".to_string());
    }
    if info.extends {
        return Some("class extends another type".to_string());
    }
    if let Some(field) = info.fields.iter().find(|field| !field.is_final) {
        return Some(format!("field `{}` is not final", field.name));
    }
    if let Some(setter) = info.setters.first() {
        return Some(format!("setter `{setter}` mutates state"));
    }
    if let Some((field, line)) = info.assignments.first() {
        return Some(format!(
            "field `{field}` is assigned outside the constructor (line {line})"
        ));
    }
    None
}

/// Record components, preferring constructor order when it covers the fields.
fn record_components(info: &ClassInfo) -> Vec<String> {
    let fields: Vec<&Field> = info
        .fields
        .iter()
        .filter(|field| !field.is_static)
        .collect();
    if let Some(params) = &info.constructor_params {
        // The canonical constructor defines component order, but only trust
        // it when it carries exactly the instance fields and nothing else.
        if params.len() == fields.len()
            && fields
                .iter()
                .all(|field| params.iter().any(|(_, name)| name == &field.name))
        {
            return params
                .iter()
                .map(|(ty, name)| format!("{ty} {name}"))
                .collect();
        }
    }
    fields
        .iter()
        .map(|field| format!("{} {}", field.ty, field.name))
        .collect()
}

/// Parse a class declaration into the pieces the conversion cares about.
fn analyze(text: &str) -> Result<ClassInfo, String> {
    let tokens = tokenize(&clean(text));
    let (class_at, name, body_open) =
        find_class(&tokens).ok_or_else(|| "no class declaration found".to_string())?;
    let body_close = matching(&tokens, body_open).unwrap_or(tokens.len());
    let mut info = ClassInfo {
        name,
        is_abstract: has_abstract_modifier(&tokens, class_at),
        extends: tokens[class_at..body_open]
            .iter()
            .any(|token| is_word(token, "extends")),
        ..ClassInfo::default()
    };
    let mut assignments = Vec::new();
    parse_members(
        &tokens,
        body_open + 1,
        body_close,
        &mut info,
        &mut assignments,
    );
    // A method can precede its field, so candidates are resolved only after
    // the whole class body has been seen.
    let field_names: Vec<&str> = info
        .fields
        .iter()
        .map(|field| field.name.as_str())
        .collect();
    info.assignments = assignments
        .into_iter()
        .filter(|(name, _)| field_names.contains(&name.as_str()))
        .collect();
    Ok(info)
}

/// Locate `class Name` and its body opening brace.
fn find_class(tokens: &[Token]) -> Option<(usize, String, usize)> {
    for i in 0..tokens.len() {
        if !is_word(&tokens[i], "class") {
            continue;
        }
        // `Foo.class` is a class literal, not a declaration.
        if i > 0 && is_punct(&tokens[i - 1], '.') {
            continue;
        }
        let Some(name) = tokens.get(i + 1).and_then(word) else {
            continue;
        };
        let mut j = i + 2;
        while j < tokens.len() && !is_punct(&tokens[j], '{') && !is_punct(&tokens[j], ';') {
            j += 1;
        }
        if j < tokens.len() && is_punct(&tokens[j], '{') {
            return Some((i, name.to_string(), j));
        }
    }
    None
}

/// Whether `abstract` is among the modifiers in front of the class keyword.
fn has_abstract_modifier(tokens: &[Token], class_at: usize) -> bool {
    let mut start = class_at;
    while start > 0
        && !matches!(
            tokens[start - 1].tok,
            Tok::Punct(';') | Tok::Punct('}') | Tok::Punct('{')
        )
    {
        start -= 1;
    }
    tokens[start..class_at]
        .iter()
        .any(|token| is_word(token, "abstract"))
}

/// Walk one class body and classify every member.
fn parse_members(
    tokens: &[Token],
    start: usize,
    end: usize,
    info: &mut ClassInfo,
    assignments: &mut Vec<(String, usize)>,
) {
    let mut i = start;
    while i < end {
        let mut j = i;
        let mut paren = 0i32;
        let mut bracket = 0i32;
        let mut terminator = None;
        while j < end {
            match tokens[j].tok {
                Tok::Punct('(') => paren += 1,
                Tok::Punct(')') => paren -= 1,
                Tok::Punct('[') => bracket += 1,
                Tok::Punct(']') => bracket -= 1,
                Tok::Punct('{') if paren == 0 && bracket == 0 => {
                    if has_top_level(tokens, i, j, '=') {
                        // Array or lambda initializer: its block is part of
                        // the field, not a member body.
                        j = matching(tokens, j).map(|close| close + 1).unwrap_or(end);
                        continue;
                    }
                    terminator = Some(j);
                    break;
                }
                Tok::Punct(';') if paren == 0 && bracket == 0 => {
                    terminator = Some(j);
                    break;
                }
                _ => {}
            }
            j += 1;
        }
        let Some(t) = terminator else { break };
        if is_punct(&tokens[t], '{') {
            let close = matching(tokens, t).unwrap_or(end);
            let nested = tokens[i..t].iter().any(|token| {
                is_word(token, "class")
                    || is_word(token, "interface")
                    || is_word(token, "enum")
                    || is_word(token, "record")
            });
            if nested {
                // A nested type has its own fields and constructors.
                i = close + 1;
                continue;
            }
            let head = skip_annotations(tokens, i, t);
            match method_paren(tokens, head, t) {
                Some(open_paren) => {
                    let close_paren = matching(tokens, open_paren).unwrap_or(open_paren);
                    let name = tokens[head..open_paren]
                        .iter()
                        .rev()
                        .find_map(word)
                        .unwrap_or("")
                        .to_string();
                    let params = parse_params(tokens, open_paren + 1, close_paren);
                    if name == info.name {
                        info.constructor_params = Some(params);
                    } else if is_setter(&name, &params) {
                        info.setters.push(name);
                    } else {
                        scan_assignments(&tokens[t + 1..close], assignments);
                    }
                }
                None => {
                    // Static or instance initializer block.
                    scan_assignments(&tokens[t + 1..close], assignments);
                }
            }
            i = close + 1;
        } else {
            let head = skip_annotations(tokens, i, t);
            match method_paren(tokens, head, t) {
                Some(open_paren) => {
                    let close_paren = matching(tokens, open_paren).unwrap_or(open_paren);
                    let name = tokens[head..open_paren]
                        .iter()
                        .rev()
                        .find_map(word)
                        .unwrap_or("");
                    let params = parse_params(tokens, open_paren + 1, close_paren);
                    if is_setter(name, &params) {
                        info.setters.push(name.to_string());
                    }
                }
                None => parse_field(tokens, i, t, &mut info.fields),
            }
            i = t + 1;
        }
    }
}

/// The `(` that starts a method parameter list, or `None` for a field.
///
/// A top-level `=` before the parenthesis means the parenthesis belongs to a
/// field initializer such as `int x = compute();`.
fn method_paren(tokens: &[Token], start: usize, end: usize) -> Option<usize> {
    let open = find_top_level(tokens, start, end, '(')?;
    match find_top_level(tokens, start, end, '=') {
        Some(eq) if eq < open => None,
        _ => Some(open),
    }
}

/// Collect one field declaration (possibly `int x, y;`).
fn parse_field(tokens: &[Token], start: usize, end: usize, fields: &mut Vec<Field>) {
    let mut i = start;
    let mut is_final = false;
    let mut is_static = false;
    loop {
        if i < end && is_punct(&tokens[i], '@') {
            i = skip_annotations(tokens, i, end);
        } else if let Some(word) = tokens.get(i).and_then(word) {
            if is_modifier(word) {
                is_final |= word == "final";
                is_static |= word == "static";
                i += 1;
            } else {
                break;
            }
        } else {
            break;
        }
    }

    // The initializer starts at the first top-level `=`; declarators are left.
    let mut angle = 0i32;
    let mut left_end = end;
    for (k, token) in tokens.iter().enumerate().take(end).skip(i) {
        match &token.tok {
            Tok::Punct('<') => angle += 1,
            Tok::Punct('>') => angle -= 1,
            Tok::Punct('=') if angle == 0 => {
                left_end = k;
                break;
            }
            _ => {}
        }
    }

    let mut names = Vec::new();
    let mut angle = 0i32;
    for k in i..left_end {
        match tokens[k].tok {
            Tok::Punct('<') => angle += 1,
            Tok::Punct('>') => angle -= 1,
            Tok::Punct(',') if angle == 0 => {
                if let Some(position) = last_word_index(tokens, i, k) {
                    names.push(position);
                }
            }
            _ => {}
        }
    }
    if let Some(position) = last_word_index(tokens, i, left_end) {
        names.push(position);
    }
    let Some(&first) = names.first() else { return };
    let ty = render_type(&tokens[i..first]);
    if ty.is_empty() {
        return;
    }
    for position in names {
        if let Some(name) = word(&tokens[position]) {
            fields.push(Field {
                ty: ty.clone(),
                name: name.to_string(),
                is_final,
                is_static,
            });
        }
    }
}

/// Parse `(int x, String name)` into `[(int, x), (String, name)]`.
fn parse_params(tokens: &[Token], start: usize, end: usize) -> Vec<(String, String)> {
    let mut params = Vec::new();
    let mut angle = 0i32;
    let mut paren = 0i32;
    let mut bracket = 0i32;
    let mut segment = start;
    let mut k = start;
    while k <= end {
        let boundary =
            k == end || (is_punct(&tokens[k], ',') && angle == 0 && paren == 0 && bracket == 0);
        if boundary {
            if segment < k {
                if let Some(param) = parse_param(&tokens[segment..k]) {
                    params.push(param);
                }
            }
            segment = k + 1;
        } else {
            match tokens[k].tok {
                Tok::Punct('<') => angle += 1,
                Tok::Punct('>') => angle -= 1,
                Tok::Punct('(') => paren += 1,
                Tok::Punct(')') => paren -= 1,
                Tok::Punct('[') => bracket += 1,
                Tok::Punct(']') => bracket -= 1,
                _ => {}
            }
        }
        k += 1;
    }
    params
}

/// Parse a single parameter: annotations and `final` are dropped, the last
/// word is the name and everything before it is the type.
fn parse_param(tokens: &[Token]) -> Option<(String, String)> {
    let mut i = 0;
    while i < tokens.len() {
        if is_punct(&tokens[i], '@') {
            i = skip_annotations(tokens, i, tokens.len());
        } else if is_word(&tokens[i], "final") {
            i += 1;
        } else {
            break;
        }
    }
    let name_at = last_word_index(tokens, i, tokens.len())?;
    let name = word(&tokens[name_at])?.to_string();
    let ty = render_type(&tokens[i..name_at]);
    if ty.is_empty() {
        None
    } else {
        Some((ty, name))
    }
}

/// Record assignments to any identifier inside a method or initializer body.
///
/// Field names are resolved later, so local variables are harmless: they are
/// not fields. `other.field = ...` is skipped because it mutates `other`, not
/// this class.
fn scan_assignments(tokens: &[Token], out: &mut Vec<(String, usize)>) {
    for k in 0..tokens.len() {
        let Some(name) = word(&tokens[k]) else {
            continue;
        };
        let prev = k.checked_sub(1).and_then(|p| tokens.get(p)).map(|t| &t.tok);
        if matches!(prev, Some(Tok::Punct('.'))) {
            let is_this = k >= 2 && is_word(&tokens[k - 2], "this");
            if !is_this {
                continue;
            }
        }
        if !is_assignment_at(tokens, k) {
            continue;
        }
        // `int x = 0;` declares a local, it does not write the field.
        if let Some(Tok::Word(before)) = prev {
            if is_type_like(before) {
                continue;
            }
        }
        out.push((name.to_string(), tokens[k].line));
    }
}

/// Whether the word at `k` is followed by an assignment or in-place mutation.
fn is_assignment_at(tokens: &[Token], k: usize) -> bool {
    let mut j = k + 1;
    if tokens.get(j).is_some_and(|t| is_punct(t, '[')) {
        j = matching(tokens, j).map(|close| close + 1).unwrap_or(j);
    }
    let Some(Tok::Punct(ch)) = tokens.get(j).map(|t| &t.tok) else {
        return false;
    };
    match *ch {
        // A single `=`; `==` is a comparison.
        '=' => !matches!(tokens.get(j + 1).map(|t| &t.tok), Some(Tok::Punct('='))),
        '+' | '-' => match tokens.get(j + 1).map(|t| &t.tok) {
            Some(Tok::Punct('=')) => true,
            // ++ and -- mutate in place.
            Some(Tok::Punct(next)) => *next == *ch,
            _ => false,
        },
        '*' | '/' | '%' | '&' | '|' | '^' => {
            matches!(tokens.get(j + 1).map(|t| &t.tok), Some(Tok::Punct('=')))
        }
        // `<=` and `>=` are comparisons; shifts need a doubled operator.
        '<' => {
            matches!(tokens.get(j + 1).map(|t| &t.tok), Some(Tok::Punct('<')))
                && matches!(tokens.get(j + 2).map(|t| &t.tok), Some(Tok::Punct('=')))
        }
        '>' => {
            let mut n = j + 1;
            if !matches!(tokens.get(n).map(|t| &t.tok), Some(Tok::Punct('>'))) {
                return false;
            }
            n += 1;
            if matches!(tokens.get(n).map(|t| &t.tok), Some(Tok::Punct('>'))) {
                n += 1;
            }
            matches!(tokens.get(n).map(|t| &t.tok), Some(Tok::Punct('=')))
        }
        _ => false,
    }
}

/// Java bean setter: `set` + capital + at least one parameter.
fn is_setter(name: &str, params: &[(String, String)]) -> bool {
    if params.is_empty() {
        return false;
    }
    let Some(rest) = name.strip_prefix("set") else {
        return false;
    };
    rest.chars().next().is_some_and(|c| c.is_uppercase())
}

/// `name` -> `getName`.
fn getter_name(field: &str) -> String {
    let mut chars = field.chars();
    match chars.next() {
        Some(first) => format!(
            "get{}{}",
            first.to_uppercase().collect::<String>(),
            chars.as_str()
        ),
        None => "get".to_string(),
    }
}

/// `getName()` or `.getName` -> `getName`.
fn accessor_name(accessor: &str) -> String {
    let trimmed = accessor.trim().trim_start_matches('.');
    trimmed
        .split('(')
        .next()
        .unwrap_or(trimmed)
        .trim()
        .to_string()
}

/// First occurrence of `getter(` across `files`, preferring the class file.
fn accessor_location(
    files: &[(String, &str)],
    class: &str,
    getter: &str,
) -> Option<(String, usize)> {
    for (path, text) in files {
        if declares_class(text, class) {
            if let Some(line) = find_accessor_line(text, getter) {
                return Some((path.clone(), line));
            }
        }
    }
    for (path, text) in files {
        if !declares_class(text, class) {
            if let Some(line) = find_accessor_line(text, getter) {
                return Some((path.clone(), line));
            }
        }
    }
    None
}

/// Whether `text` declares a type named `class`.
fn declares_class(text: &str, class: &str) -> bool {
    let tokens = tokenize(&clean(text));
    tokens.windows(2).any(|pair| {
        matches!(&pair[0].tok, Tok::Word(keyword) if matches!(keyword.as_str(), "class" | "record" | "interface" | "enum"))
            && matches!(&pair[1].tok, Tok::Word(name) if name == class)
    })
}

/// 1-based line of the first `getter(` occurrence in `text`.
fn find_accessor_line(text: &str, getter: &str) -> Option<usize> {
    let cleaned = clean(text);
    for (index, line) in cleaned.lines().enumerate() {
        if line_has_occurrence(line, getter) {
            return Some(index + 1);
        }
    }
    None
}

/// Whether the line has a `name(` that is not part of a longer identifier.
fn line_has_occurrence(line: &str, name: &str) -> bool {
    let mut start = 0;
    while let Some(position) = line[start..].find(name) {
        let at = start + position;
        let end = at + name.len();
        if identifier_boundary(line, at, end) && line[end..].trim_start().starts_with('(') {
            return true;
        }
        start = end;
    }
    false
}

/// Whether the line calls `name(` rather than declaring it.
fn line_has_caller(line: &str, name: &str) -> bool {
    let mut start = 0;
    while let Some(position) = line[start..].find(name) {
        let at = start + position;
        let end = at + name.len();
        if identifier_boundary(line, at, end)
            && line[end..].trim_start().starts_with('(')
            && !looks_like_declaration(line, at)
        {
            return true;
        }
        start = end;
    }
    false
}

/// Whether `name` at `at` is preceded by a return type or modifier.
fn looks_like_declaration(line: &str, at: usize) -> bool {
    let before = line[..at].trim_end();
    let Some(prev) = before.chars().last() else {
        return false;
    };
    // `List<String> getName()` and `int[] getName()`.
    if prev == '>' || prev == ']' {
        return true;
    }
    if !(prev.is_alphanumeric() || prev == '_' || prev == '$') {
        return false;
    }
    let word = before
        .split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$'))
        .next_back()
        .unwrap_or("");
    // `return getName()` is a call even though a word precedes the name.
    !matches!(
        word,
        "return" | "new" | "throw" | "else" | "case" | "yield" | "assert" | "this"
    )
}

/// Identifier boundary in bytes; used only for ASCII punctuation checks.
fn identifier_boundary(line: &str, at: usize, end: usize) -> bool {
    let bytes = line.as_bytes();
    (at == 0 || !is_ident_byte(bytes[at - 1])) && (end >= bytes.len() || !is_ident_byte(bytes[end]))
}

fn is_ident_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'$'
}

/// Extract the record name from `record Point(...)`.
fn record_name(record: &str) -> String {
    let tokens = tokenize(record);
    for i in 0..tokens.len().saturating_sub(1) {
        if is_word(&tokens[i], "record") {
            if let Some(name) = word(&tokens[i + 1]) {
                return name.to_string();
            }
        }
    }
    tokens.iter().find_map(word).unwrap_or("").to_string()
}

/// Render a type token run: `Map < String , Integer >` -> `Map<String, Integer>`.
fn render_type(tokens: &[Token]) -> String {
    let mut out = String::new();
    for token in tokens {
        match &token.tok {
            Tok::Word(word) => {
                if !out.is_empty()
                    && !out.ends_with('<')
                    && !out.ends_with('[')
                    && !out.ends_with('.')
                    && !out.ends_with(' ')
                {
                    out.push(' ');
                }
                out.push_str(word);
            }
            Tok::Punct('<')
            | Tok::Punct('>')
            | Tok::Punct('[')
            | Tok::Punct(']')
            | Tok::Punct('.') => out.push(match token.tok {
                Tok::Punct(c) => c,
                _ => unreachable!(),
            }),
            Tok::Punct(',') => {
                out.push(',');
                out.push(' ');
            }
            Tok::Punct('?') => {
                if !out.is_empty() && !out.ends_with(' ') {
                    out.push(' ');
                }
                out.push('?');
            }
            Tok::Punct('&') => {
                out.push(' ');
                out.push('&');
            }
            Tok::Punct(c) => out.push(*c),
        }
    }
    out.trim().to_string()
}

/// Skip one or more `@Annotation` or `@Annotation(...)` prefixes.
fn skip_annotations(tokens: &[Token], mut i: usize, end: usize) -> usize {
    while i < end && is_punct(&tokens[i], '@') {
        i += 1;
        if i < end && word(&tokens[i]).is_some() {
            i += 1;
        }
        if i < end && is_punct(&tokens[i], '(') {
            i = matching(tokens, i).map(|close| close + 1).unwrap_or(i + 1);
        }
    }
    i
}

/// Index of the last word in `start..end`.
fn last_word_index(tokens: &[Token], start: usize, end: usize) -> Option<usize> {
    (start..end)
        .rev()
        .find(|&k| matches!(tokens[k].tok, Tok::Word(_)))
}

/// Index of the matching closing brace/parenthesis/bracket.
fn matching(tokens: &[Token], open: usize) -> Option<usize> {
    let (opening, closing) = match tokens.get(open).map(|token| &token.tok) {
        Some(Tok::Punct('{')) => ('{', '}'),
        Some(Tok::Punct('(')) => ('(', ')'),
        Some(Tok::Punct('[')) => ('[', ']'),
        _ => return None,
    };
    let mut depth = 0i32;
    for (i, token) in tokens.iter().enumerate().skip(open) {
        if is_punct(token, opening) {
            depth += 1;
        } else if is_punct(token, closing) {
            depth -= 1;
            if depth == 0 {
                return Some(i);
            }
        }
    }
    None
}

/// First `target` punctuation token outside nested (), [] and {}.
fn find_top_level(tokens: &[Token], start: usize, end: usize, target: char) -> Option<usize> {
    let mut paren = 0i32;
    let mut bracket = 0i32;
    let mut brace = 0i32;
    for (offset, token) in tokens[start..end].iter().enumerate() {
        let Tok::Punct(found) = token.tok else {
            continue;
        };
        if found == target && paren == 0 && bracket == 0 && brace == 0 {
            return Some(start + offset);
        }
        match found {
            '(' => paren += 1,
            ')' => paren -= 1,
            '[' => bracket += 1,
            ']' => bracket -= 1,
            '{' => brace += 1,
            '}' => brace -= 1,
            _ => {}
        }
    }
    None
}

fn has_top_level(tokens: &[Token], start: usize, end: usize, target: char) -> bool {
    find_top_level(tokens, start, end, target).is_some()
}

fn is_modifier(word: &str) -> bool {
    matches!(
        word,
        "public"
            | "private"
            | "protected"
            | "static"
            | "final"
            | "abstract"
            | "synchronized"
            | "native"
            | "transient"
            | "volatile"
            | "strictfp"
            | "default"
            | "sealed"
    )
}

/// Whether a preceding word looks like a type in `Type name = ...`.
fn is_type_like(word: &str) -> bool {
    match word {
        "byte" | "short" | "int" | "long" | "float" | "double" | "boolean" | "char" | "var"
        | "void" => true,
        _ => word.chars().next().is_some_and(|c| c.is_uppercase()),
    }
}

fn word(token: &Token) -> Option<&str> {
    match &token.tok {
        Tok::Word(word) => Some(word),
        _ => None,
    }
}

fn is_word(token: &Token, expected: &str) -> bool {
    matches!(&token.tok, Tok::Word(word) if word == expected)
}

fn is_punct(token: &Token, expected: char) -> bool {
    matches!(token.tok, Tok::Punct(found) if found == expected)
}

/// Replacement state while masking comments and literals.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Scan {
    Code,
    LineComment,
    BlockComment,
    Text,
    Char,
}

/// Blank comments and string/char literals, keeping newlines so line numbers
/// stay 1-based and identical to the source.
fn clean(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    let mut state = Scan::Code;
    while let Some(c) = chars.next() {
        match state {
            Scan::Code => {
                if c == '/' && chars.peek() == Some(&'/') {
                    chars.next();
                    out.push_str("  ");
                    state = Scan::LineComment;
                } else if c == '/' && chars.peek() == Some(&'*') {
                    chars.next();
                    out.push_str("  ");
                    state = Scan::BlockComment;
                } else if c == '"' {
                    out.push(' ');
                    state = Scan::Text;
                } else if c == '\'' {
                    out.push(' ');
                    state = Scan::Char;
                } else {
                    out.push(c);
                }
            }
            Scan::LineComment => {
                if c == '\n' {
                    out.push('\n');
                    state = Scan::Code;
                } else {
                    out.push(' ');
                }
            }
            Scan::BlockComment => {
                if c == '*' && chars.peek() == Some(&'/') {
                    chars.next();
                    out.push_str("  ");
                    state = Scan::Code;
                } else if c == '\n' {
                    out.push('\n');
                } else {
                    out.push(' ');
                }
            }
            Scan::Text | Scan::Char => {
                let quote = if state == Scan::Text { '"' } else { '\'' };
                if c == '\\' {
                    match chars.next() {
                        Some('\n') => out.push('\n'),
                        Some(_) => out.push(' '),
                        None => {}
                    }
                } else if c == quote {
                    out.push(' ');
                    state = Scan::Code;
                } else if c == '\n' {
                    // Unterminated literal: recover at the line break.
                    out.push('\n');
                    state = Scan::Code;
                } else {
                    out.push(' ');
                }
            }
        }
    }
    out
}

/// Split cleaned source into words and single punctuation characters.
fn tokenize(text: &str) -> Vec<Token> {
    let chars: Vec<char> = text.chars().collect();
    let mut tokens = Vec::new();
    let mut line = 1;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '\n' {
            line += 1;
            i += 1;
        } else if c.is_whitespace() {
            i += 1;
        } else if c.is_alphanumeric() || c == '_' || c == '$' {
            let start = i;
            while i < chars.len()
                && (chars[i].is_alphanumeric() || chars[i] == '_' || chars[i] == '$')
            {
                i += 1;
            }
            tokens.push(Token {
                tok: Tok::Word(chars[start..i].iter().collect()),
                line,
            });
        } else {
            tokens.push(Token {
                tok: Tok::Punct(c),
                line,
            });
            i += 1;
        }
    }
    tokens
}

#[cfg(test)]
mod tests {
    use super::*;

    const POINT: &str = "\
public final class Point {
    private final int x;
    private final int y;

    public Point(int x, int y) {
        this.x = x;
        this.y = y;
    }

    public int getX() { return x; }
    public int getY() { return y; }
}";

    #[test]
    fn eligible_immutable_class() {
        assert!(eligible(POINT));
    }

    #[test]
    fn eligible_with_setter_is_false() {
        let source = "\
public final class Point {
    private final int x;
    public Point(int x) { this.x = x; }
    public void setX(int x) { this.x = x; }
}";
        assert!(!eligible(source));
        assert!(to_record(source).unwrap_err().contains("setter"));
    }

    #[test]
    fn eligible_non_final_field_is_false() {
        let source = "public class Point { private int x; }";
        assert!(!eligible(source));
        assert!(to_record(source).unwrap_err().contains("not final"));
    }

    #[test]
    fn eligible_rejects_abstract_and_extends() {
        assert!(!eligible(
            "public abstract class A { private final int x; }"
        ));
        assert!(!eligible(
            "public class A extends B { private final int x; }"
        ));
    }

    #[test]
    fn eligible_rejects_writes_outside_constructor() {
        let source = "\
public final class Counter {
    private final int value;
    public Counter(int value) { this.value = value; }
    public void reset() { value = 0; }
}";
        assert!(!eligible(source));
        assert!(to_record(source)
            .unwrap_err()
            .contains("outside the constructor"));
    }

    #[test]
    fn converts_to_record() {
        assert_eq!(
            to_record(POINT).unwrap(),
            "public record Point(int x, int y) { }"
        );
    }

    #[test]
    fn refuses_to_convert_ineligible_class() {
        let error = to_record("public class Point { private int x; }").unwrap_err();
        assert!(error.contains("not final"));
    }

    #[test]
    fn accessor_changes_for_two_fields() {
        let files = vec![(
            "Point.java".to_string(),
            "\
class Point {
    private final int x;
    private final int y;
    int getX() { return x; }
    int getY() { return y; }
}",
        )];
        let fields = vec!["x".to_string(), "y".to_string()];
        assert_eq!(
            accessor_changes(&files, "Point", &fields),
            vec![
                "Point.java:4: getX() -> x()".to_string(),
                "Point.java:5: getY() -> y()".to_string(),
            ]
        );
    }

    #[test]
    fn accessor_changes_are_deduped() {
        let files = vec![(
            "Point.java".to_string(),
            "class Point { int getX() { return 0; } }",
        )];
        let fields = vec!["x".to_string(), "x".to_string()];
        assert_eq!(
            accessor_changes(&files, "Point", &fields),
            vec!["Point.java:1: getX() -> x()".to_string()]
        );
    }

    #[test]
    fn finds_callers_by_line() {
        let files = vec![(
            "A.java".to_string(),
            "\
class A {
    void f() {
        p.getName();
        String n = getName();
    }
    String getName() { return name; }
}",
        )];
        assert_eq!(
            callers(&files, "getName()"),
            vec![("A.java".to_string(), 3), ("A.java".to_string(), 4)]
        );
    }

    #[test]
    fn summaries_record_name_and_change_count() {
        assert_eq!(
            summary("public record Point(int x, int y) { }", 3),
            "record Point, 3 accessor change(s)"
        );
    }

    #[test]
    fn empty_files_find_nothing() {
        assert!(callers(&[], "getName()").is_empty());
        assert!(accessor_changes(&[], "Point", &["x".to_string()]).is_empty());
    }
}
