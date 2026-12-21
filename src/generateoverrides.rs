//! Generate Overrides for inherited members (RS-072).
//!
//! The editor offers the members a subtype can override and inserts stubs for
//! the selected ones. Members are read from source text with a small tokenizer,
//! so comments, strings and nested bodies never produce false declarations.
//! Kotlin and Java share the scanner; signatures are normalized token text,
//! which keeps generics and annotations intact without resolving types.

use std::collections::HashSet;

/// One base-type member offered in the Generate Overrides dialog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InheritedMember {
    pub name: String,
    pub signature: String,
    /// `"method"` or `"property"`.
    pub kind: String,
    /// The type that declared the member.
    pub origin: String,
}

/// Members of `origin` that `class_text` does not override or redeclare.
///
/// Private base members are not inherited, and overloads collapse to one entry
/// per name so the dialog shows a single checkbox per member.
pub fn inherited_members(base_text: &str, origin: &str, class_text: &str) -> Vec<InheritedMember> {
    let base = parse_members(base_text, Some(origin));
    let declared = declared_names(class_text);

    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for member in base {
        if member.private || declared.contains(&member.name) {
            continue;
        }
        // Dedupe by name, keeping the first (base order) signature.
        if !seen.insert(member.name.clone()) {
            continue;
        }
        out.push(InheritedMember {
            name: member.name,
            signature: member.signature,
            kind: member.kind.as_str().to_string(),
            origin: origin.to_string(),
        });
    }
    out
}

/// Override stubs for the selected members, separated by a blank line.
///
/// `indent` is the indentation of the generated member; the body sits one level
/// further in. Unknown languages fall back to Kotlin.
pub fn generate(selected: &[InheritedMember], indent: &str, language: &str) -> String {
    let mut blocks = Vec::new();
    for member in selected {
        let args = args_of(&member.signature).join(", ");
        let block = if language == "java" {
            // Java has no properties; a property entry uses the accessor shape
            // so the caller can pass a getter signature.
            format!(
                "@Override\n{} {{\n{}    super.{}({});\n}}",
                member.signature, indent, member.name, args
            )
        } else if member.kind == "property" {
            format!("override {} = super.{}", member.signature, member.name)
        } else {
            format!(
                "override {} {{\n{}    super.{}({})\n{}}}",
                member.signature, indent, member.name, args, indent
            )
        };
        blocks.push(block);
    }
    blocks.join("\n\n")
}

/// Editor language id for a file path.
///
/// Only the languages Generate Overrides can emit are named; everything else
/// is `"unknown"`.
pub fn language_of(path: &str) -> &'static str {
    let Some((_, extension)) = path.rsplit_once('.') else {
        return "unknown";
    };
    match extension.to_ascii_lowercase().as_str() {
        "kt" | "kts" => "kotlin",
        "java" => "java",
        _ => "unknown",
    }
}

/// Override stubs for `language`, or an error when the language is unknown.
///
/// This is the checked form of [`generate`]: it never falls back to Kotlin
/// for a language it does not understand.
pub fn generate_for(
    language: &str,
    selected: &[InheritedMember],
    indent: &str,
) -> Result<String, String> {
    match language {
        "kotlin" | "java" => Ok(generate(selected, indent, language)),
        other => Err(format!("Cannot generate overrides for language '{other}'.")),
    }
}

/// Override stubs for the language of `path`, verified before insertion.
///
/// The language comes from the active file path instead of a hardcoded
/// request, so a Kotlin buffer gets Kotlin and a Java buffer gets Java. The
/// generated text is then checked against that language with
/// [`active_language_matches`]; a mismatch (for example a Java-shaped
/// signature in a Kotlin file) is an error rather than broken source.
pub fn generate_for_path(
    path: &str,
    selected: &[InheritedMember],
    indent: &str,
) -> Result<String, String> {
    let language = language_of(path);
    if language == "unknown" {
        return Err(format!(
            "Cannot generate overrides for '{path}': unsupported file type."
        ));
    }
    let snippet = generate_for(language, selected, indent)?;
    if !active_language_matches(path, &snippet) {
        return Err(format!(
            "Generated overrides do not match the active language of '{path}'."
        ));
    }
    Ok(snippet)
}

/// Signature carrying the language's override marker.
///
/// Java gets `@Override public`; an existing `@Override` annotation or
/// visibility modifier is not repeated. Kotlin gets `override`. Unknown
/// languages keep the signature unchanged.
pub fn typed_signature(member: &InheritedMember, language: &str) -> String {
    let signature = member.signature.trim();
    match language {
        "java" => {
            let signature = strip_override_annotation(signature);
            let signature = strip_java_visibility(signature);
            format!("@Override public {signature}")
        }
        "kotlin" => {
            let signature = strip_word(signature, "override");
            format!("override {signature}")
        }
        _ => signature.to_string(),
    }
}

/// Whether `generated` is written in the language of `path`.
///
/// A Kotlin file must not receive Java's `@Override` annotation or a `void`
/// return type, and a Java file must not receive Kotlin's `override` modifier
/// or a Kotlin-only declaration. Non-empty overrides must also carry their own
/// language's marker. Unknown paths cannot be verified, so they never match.
pub fn active_language_matches(path: &str, generated: &str) -> bool {
    let empty = generated.trim().is_empty();
    match language_of(path) {
        "kotlin" => {
            empty
                || (!has_java_override(generated)
                    && !contains_word(generated, "void")
                    && has_kotlin_override(generated))
        }
        "java" => {
            empty
                || (!has_kotlin_override(generated)
                    && !contains_word(generated, "fun")
                    && has_java_override(generated))
        }
        _ => false,
    }
}

/// Parameter names in declaration order.
///
/// Handles Kotlin (`name: Type`) and Java (`Type name`) parameters, ignoring
/// generics, annotations, varargs and default values.
pub fn args_of(signature: &str) -> Vec<String> {
    let tokens = tokenize(signature);
    let Some((open, close)) = parameter_list(&tokens) else {
        return Vec::new();
    };
    split_parameters(&tokens[open + 1..close])
        .into_iter()
        .filter_map(parameter_name)
        .collect()
}

/// Whether a member is a method or a property.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MemberKind {
    Method,
    Property,
}

impl MemberKind {
    fn as_str(self) -> &'static str {
        match self {
            MemberKind::Method => "method",
            MemberKind::Property => "property",
        }
    }
}

/// A member as read from source, before it is exposed to the dialog.
struct RawMember {
    name: String,
    signature: String,
    kind: MemberKind,
    private: bool,
}

fn parse_members(text: &str, origin: Option<&str>) -> Vec<RawMember> {
    let tokens = tokenize(text);
    parse_members_tokens(&tokens, origin)
}

fn parse_members_tokens(tokens: &[Token<'_>], origin: Option<&str>) -> Vec<RawMember> {
    let (start, end) = member_scope(tokens, origin);
    collect_members(tokens, start, end)
}

/// Names declared by a class, including properties in its primary constructor.
fn declared_names(text: &str) -> HashSet<String> {
    let tokens = tokenize(text);
    let mut names: HashSet<String> = parse_members_tokens(&tokens, None)
        .into_iter()
        .map(|member| member.name)
        .collect();
    names.extend(constructor_property_names(&tokens));
    names
}

/// `val` / `var` names in the first type's primary constructor parameters.
fn constructor_property_names(tokens: &[Token<'_>]) -> Vec<String> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < tokens.len() {
        if is_decl_keyword(tokens[i].text) {
            let mut j = i + 1;
            while j < tokens.len() && !matches!(tokens[j].text, "(" | "{" | ";") {
                j += 1;
            }
            if tokens.get(j).map(|t| t.text) != Some("(") {
                return out;
            }
            let end = skip_balanced(tokens, j, "(", ")") - 1;
            let mut depth = 0usize;
            let mut k = j + 1;
            while k < end {
                match tokens[k].text {
                    "(" | "[" | "{" | "<" => depth += 1,
                    ")" | "]" | "}" | ">" => {
                        let arrow = tokens[k].text == ">" && tokens[k - 1].text == "-";
                        if !arrow {
                            depth = depth.saturating_sub(1);
                        }
                    }
                    "val" | "var" if depth == 0 => {
                        if let Some(next) = tokens.get(k + 1) {
                            if is_identifier(next.text) {
                                out.push(next.text.to_string());
                            }
                        }
                    }
                    _ => {}
                }
                k += 1;
            }
            return out;
        }
        i += 1;
    }
    out
}

/// Token range of the first type body, preferring the declaration named
/// `origin`. Falls back to the whole text when no declaration is present.
fn member_scope(tokens: &[Token<'_>], origin: Option<&str>) -> (usize, usize) {
    let wanted = origin.map(|name| name.rsplit('.').next().unwrap_or(name));
    let mut fallback: Option<(usize, usize)> = None;
    let mut i = 0;

    while i < tokens.len() {
        if is_decl_keyword(tokens[i].text) {
            let mut keyword = i;
            // Kotlin spells enums `enum class E`; the class token owns the name.
            if tokens[keyword].text == "enum"
                && tokens.get(keyword + 1).map(|t| t.text) == Some("class")
            {
                keyword += 1;
            }
            let name = tokens
                .get(keyword + 1)
                .filter(|t| is_identifier(t.text))
                .map(|t| t.text);
            if let Some((open, close)) = declaration_body(tokens, keyword + 2) {
                if wanted == name {
                    return (open + 1, close);
                }
                if fallback.is_none() {
                    fallback = Some((open + 1, close));
                }
                i = skip_balanced(tokens, open, "{", "}");
                continue;
            }
        }
        i += 1;
    }

    fallback.unwrap_or((0, tokens.len()))
}

/// Braces of a type body, skipping annotations, constructor parameters and
/// generic clauses in the header.
fn declaration_body(tokens: &[Token<'_>], start: usize) -> Option<(usize, usize)> {
    let mut i = start;
    while i < tokens.len() {
        match tokens[i].text {
            "@" => i = skip_annotation(tokens, i),
            "(" => i = skip_balanced(tokens, i, "(", ")"),
            "<" => i = skip_balanced(tokens, i, "<", ">"),
            "[" => i = skip_balanced(tokens, i, "[", "]"),
            "{" => {
                let end = skip_balanced(tokens, i, "{", "}");
                return Some((i, end - 1));
            }
            ";" => return None,
            _ => i += 1,
        }
    }
    None
}

/// Members at the top level of one type body.
fn collect_members(tokens: &[Token<'_>], start: usize, end: usize) -> Vec<RawMember> {
    let mut out = Vec::new();
    let mut i = start;
    let mut private = false;

    while i < end {
        let text = tokens[i].text;
        match text {
            "{" => {
                i = skip_balanced(tokens, i, "{", "}");
                private = false;
                continue;
            }
            ";" => {
                private = false;
                i += 1;
                continue;
            }
            "@" => {
                i = skip_annotation(tokens, i);
                continue;
            }
            "private" => {
                // Applies to the next declaration in the body.
                private = true;
                i += 1;
                continue;
            }
            "class" | "interface" | "object" | "enum" | "record" => {
                i = skip_type_decl(tokens, i, end);
                private = false;
                continue;
            }
            "fun" if tokens.get(i + 1).map(|t| t.text) == Some("interface") => {
                i = skip_type_decl(tokens, i + 1, end);
                private = false;
                continue;
            }
            "fun" if tokens.get(i + 1).map(|t| t.text) != Some("(") => {
                if let Some((member, next)) = parse_fun(tokens, i, end, private) {
                    if !member.private {
                        out.push(member);
                    }
                    i = next;
                } else {
                    i += 1;
                }
                private = false;
                continue;
            }
            "val" | "var" if tokens.get(i + 1).map(|t| is_identifier(t.text)) == Some(true) => {
                if let Some((member, next)) = parse_property(tokens, i, end, private) {
                    if !member.private {
                        out.push(member);
                    }
                    i = next;
                } else {
                    i += 1;
                }
                private = false;
                continue;
            }
            _ => {}
        }

        // Java method: `[modifiers] returnType name(params) [throws ...]`.
        if is_identifier(text) && tokens.get(i + 1).map(|t| t.text) == Some("(") {
            if let Some((member, next)) = parse_java_method(tokens, i, start, end, private) {
                if !member.private {
                    out.push(member);
                }
                private = false;
                i = next;
                continue;
            }
        }

        i += 1;
    }

    out
}

/// Skip a whole nested type declaration, header included.
fn skip_type_decl(tokens: &[Token<'_>], start: usize, limit: usize) -> usize {
    let mut i = start;
    while i < limit {
        match tokens[i].text {
            "@" => i = skip_annotation(tokens, i),
            "(" => i = skip_balanced(tokens, i, "(", ")"),
            "<" => i = skip_balanced(tokens, i, "<", ">"),
            "[" => i = skip_balanced(tokens, i, "[", "]"),
            "{" => return skip_balanced(tokens, i, "{", "}"),
            ";" => return i + 1,
            _ => i += 1,
        }
    }
    i
}

/// Kotlin `fun name(...) [: Return]` starting at the `fun` token.
fn parse_fun(
    tokens: &[Token<'_>],
    start: usize,
    limit: usize,
    private: bool,
) -> Option<(RawMember, usize)> {
    let mut i = start + 1;
    if tokens.get(i).map(|t| t.text) == Some("<") {
        i = skip_balanced(tokens, i, "<", ">");
    }
    while i < limit && tokens[i].text != "(" {
        if matches!(tokens[i].text, "{" | "}" | ";") {
            return None;
        }
        i += 1;
    }
    if i >= limit {
        return None;
    }

    let params_end = skip_balanced(tokens, i, "(", ")") - 1;
    // Extension receivers (`fun Foo.bar`) still name the member `bar`.
    let name = tokens[..i]
        .iter()
        .rev()
        .find(|t| is_identifier(t.text))?
        .text
        .to_string();

    let mut end = params_end + 1;
    if tokens.get(end).map(|t| t.text) == Some(":") {
        end += 1;
        // The return type ends at the body, an expression body or `where`.
        while end < limit && !matches!(tokens[end].text, "{" | "=" | "}" | ";" | "where") {
            end += 1;
        }
    }

    Some((
        RawMember {
            name,
            signature: join_tokens(&tokens[start..end]),
            kind: MemberKind::Method,
            private,
        },
        end,
    ))
}

/// Kotlin `val name: Type` / `var name: Type` starting at the keyword.
fn parse_property(
    tokens: &[Token<'_>],
    start: usize,
    limit: usize,
    private: bool,
) -> Option<(RawMember, usize)> {
    let name = tokens.get(start + 1)?.text.to_string();
    let mut end = start + 2;
    while end < limit {
        let text = tokens[end].text;
        // Initializer, accessor, delegation or end of body.
        if matches!(text, "=" | "{" | "}" | ";" | "by" | "get" | "set") {
            break;
        }
        // An uninitialized property ends at the next declaration keyword.
        if tokens[end].line > tokens[end - 1].line && starts_declaration(tokens, end) {
            break;
        }
        end += 1;
    }

    Some((
        RawMember {
            name,
            signature: join_tokens(&tokens[start..end]),
            kind: MemberKind::Property,
            private,
        },
        end,
    ))
}

fn starts_declaration(tokens: &[Token<'_>], i: usize) -> bool {
    matches!(
        tokens[i].text,
        "val"
            | "var"
            | "fun"
            | "class"
            | "interface"
            | "object"
            | "enum"
            | "record"
            | "private"
            | "public"
            | "protected"
            | "internal"
            | "override"
            | "open"
            | "abstract"
            | "final"
            | "companion"
            | "init"
            | "constructor"
            | "@"
    )
}

/// Java method declaration whose name token is at `name`.
fn parse_java_method(
    tokens: &[Token<'_>],
    name: usize,
    scope_start: usize,
    limit: usize,
    private: bool,
) -> Option<(RawMember, usize)> {
    let name_token = tokens[name];
    if is_control_keyword(name_token.text) {
        return None;
    }
    if name > 0 && tokens[name - 1].text == "." {
        return None;
    }

    // The declaration prefix starts on the name's line, after the previous
    // member boundary.
    let mut start = name;
    while start > scope_start
        && tokens[start - 1].line == name_token.line
        && !matches!(tokens[start - 1].text, "{" | "}" | ";")
    {
        start -= 1;
    }

    let mut prefix = Vec::new();
    let mut kept = Vec::new();
    let mut is_private = private;
    let mut is_static = false;
    let mut is_final = false;
    let mut j = start;
    while j < name {
        let text = tokens[j].text;
        if text == "@" {
            j = skip_annotation(tokens, j);
        } else if is_modifier(text) {
            match text {
                "private" => is_private = true,
                "static" => is_static = true,
                "final" => is_final = true,
                _ => {}
            }
            // Modifiers that describe the declaration, not the override.
            if !matches!(
                text,
                "abstract"
                    | "final"
                    | "static"
                    | "native"
                    | "default"
                    | "synchronized"
                    | "strictfp"
            ) {
                kept.push(tokens[j]);
            }
            j += 1;
        } else {
            prefix.push(tokens[j]);
            kept.push(tokens[j]);
            j += 1;
        }
    }

    if prefix.is_empty() {
        return None;
    }
    // A field initializer or an enum constant argument list, not a method.
    if prefix
        .iter()
        .any(|t| matches!(t.text, "=" | "," | ")" | "("))
    {
        return None;
    }
    if is_control_keyword(prefix[0].text) {
        return None;
    }
    if matches!(
        prefix.last().map(|t| t.text),
        Some("return") | Some("new") | Some("throw") | Some("else") | Some("case")
    ) {
        return None;
    }
    // Static and final methods cannot be overridden; constructors have no
    // return type and were already rejected by the empty prefix.
    if is_static || is_final {
        return None;
    }

    let params_end = skip_balanced(tokens, name + 1, "(", ")") - 1;
    let mut end = params_end + 1;
    // `throws` is part of the signature an override repeats.
    if tokens.get(end).map(|t| t.text) == Some("throws") {
        end += 1;
        while end < limit && !matches!(tokens[end].text, "{" | ";" | "}") {
            end += 1;
        }
    }

    kept.extend_from_slice(&tokens[name..end]);

    Some((
        RawMember {
            name: name_token.text.to_string(),
            signature: join_tokens(&kept),
            kind: MemberKind::Method,
            private: is_private,
        },
        end,
    ))
}

/// First `(...)` pair of a signature, skipping annotation arguments.
fn parameter_list(tokens: &[Token<'_>]) -> Option<(usize, usize)> {
    let mut i = 0;
    while i < tokens.len() {
        match tokens[i].text {
            "@" => {
                i = skip_annotation(tokens, i);
                continue;
            }
            "(" => {
                let end = skip_balanced(tokens, i, "(", ")");
                return Some((i, end - 1));
            }
            // A property or field signature has no parameter list.
            "{" | "}" | ";" => return None,
            _ => {}
        }
        i += 1;
    }
    None
}

/// Split a parameter list on top-level commas.
fn split_parameters<'a, 't>(tokens: &'a [Token<'t>]) -> Vec<&'a [Token<'t>]> {
    let mut parts = Vec::new();
    let mut start = 0;
    let mut depth = 0i32;

    for (i, token) in tokens.iter().enumerate() {
        match token.text {
            "(" | "[" | "{" | "<" => depth += 1,
            ")" | "]" | "}" | ">" => {
                // `->` is an arrow, not a closing angle bracket.
                let arrow = token.text == ">" && i > 0 && tokens[i - 1].text == "-";
                if !arrow {
                    depth -= 1;
                }
            }
            "," if depth == 0 => {
                parts.push(&tokens[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    if start < tokens.len() {
        parts.push(&tokens[start..]);
    }
    parts.retain(|part| !part.is_empty());
    parts
}

/// Name of one parameter, in either language style.
fn parameter_name(tokens: &[Token<'_>]) -> Option<String> {
    // Default values are not part of the name.
    let end = top_level(tokens, "=").unwrap_or(tokens.len());
    let tokens = &tokens[..end];

    // Kotlin: `[modifiers] name: Type`.
    if let Some(colon) = top_level(tokens, ":") {
        return tokens[..colon]
            .iter()
            .rev()
            .find(|t| is_identifier(t.text))
            .map(|t| t.text.to_string());
    }

    // Java: `[annotations] [modifiers] Type name[]`.
    let mut last = None;
    let mut i = 0;
    while i < tokens.len() {
        if tokens[i].text == "@" {
            i = skip_annotation(tokens, i);
            continue;
        }
        if is_identifier(tokens[i].text) {
            last = Some(tokens[i].text.to_string());
        }
        i += 1;
    }
    last
}

/// First index of `needle` outside any bracket pair.
fn top_level(tokens: &[Token<'_>], needle: &str) -> Option<usize> {
    let mut depth = 0i32;
    for (i, token) in tokens.iter().enumerate() {
        if depth == 0 && token.text == needle {
            return Some(i);
        }
        match token.text {
            "(" | "[" | "{" | "<" => depth += 1,
            ")" | "]" | "}" | ">" => {
                let arrow = token.text == ">" && i > 0 && tokens[i - 1].text == "-";
                if !arrow {
                    depth = depth.saturating_sub(1);
                }
            }
            _ => {}
        }
    }
    None
}

/// Join tokens with just enough whitespace to read like source.
fn join_tokens(tokens: &[Token<'_>]) -> String {
    let mut out = String::new();
    for (i, token) in tokens.iter().enumerate() {
        if i > 0 && needs_space(tokens[i - 1].text, token.text) {
            out.push(' ');
        }
        out.push_str(token.text);
    }
    out
}

fn needs_space(prev: &str, current: &str) -> bool {
    // `fun <T>` and `public <T>` read as keyword plus type parameters.
    if current == "<" && (prev == "fun" || is_modifier(prev)) {
        return true;
    }
    if matches!(
        current,
        ")" | "]" | ">" | "," | ";" | "." | "(" | "[" | "<" | "..." | ":" | "?"
    ) {
        return false;
    }
    if matches!(prev, "(" | "[" | "<" | "." | "@" | "...") {
        return false;
    }
    true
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

/// Remove `word` when it is a leading whole word, with its trailing space.
fn strip_word<'a>(text: &'a str, word: &str) -> &'a str {
    if let Some(rest) = text.strip_prefix(word) {
        if rest.starts_with(char::is_whitespace) {
            return rest.trim_start();
        }
    }
    text
}

/// Drop a leading `@Override` (also the fully qualified spelling).
fn strip_override_annotation(signature: &str) -> &str {
    let signature = signature.trim_start();
    for annotation in ["@java.lang.Override", "@Override"] {
        if let Some(rest) = signature.strip_prefix(annotation) {
            return rest.trim_start();
        }
    }
    signature
}

/// Drop one leading Java visibility modifier.
fn strip_java_visibility(signature: &str) -> &str {
    for modifier in ["public", "protected", "private"] {
        let stripped = strip_word(signature, modifier);
        if stripped.len() != signature.len() {
            return stripped;
        }
    }
    signature
}

/// Whether the text contains an `@Override` annotation (also qualified).
fn has_java_override(text: &str) -> bool {
    let tokens = tokenize(text);
    let mut i = 0;
    while i < tokens.len() {
        if tokens[i].text == "@" {
            let mut j = i + 1;
            let mut last = "";
            if j < tokens.len() && is_identifier(tokens[j].text) {
                last = tokens[j].text;
                j += 1;
                // A qualified annotation is identifier (`.` identifier)*.
                while j + 1 < tokens.len()
                    && tokens[j].text == "."
                    && is_identifier(tokens[j + 1].text)
                {
                    last = tokens[j + 1].text;
                    j += 2;
                }
            }
            if last == "Override" {
                return true;
            }
            i = j;
        } else {
            i += 1;
        }
    }
    false
}

/// Whether the text contains Kotlin's `override` modifier.
///
/// Modifiers between `override` and the declaration keyword are skipped, so
/// `override suspend fun` counts while a Java-shaped `override String greet()`
/// does not.
fn has_kotlin_override(text: &str) -> bool {
    let tokens = tokenize(text);
    tokens
        .iter()
        .enumerate()
        .any(|(i, token)| token.text == "override" && kotlin_declaration_after(&tokens, i + 1))
}

fn kotlin_declaration_after(tokens: &[Token<'_>], mut i: usize) -> bool {
    while let Some(token) = tokens.get(i) {
        if is_kotlin_modifier(token.text) {
            i += 1;
            continue;
        }
        return matches!(token.text, "fun" | "val" | "var");
    }
    false
}

/// Modifier that can sit between Kotlin's `override` and `fun` / `val` / `var`.
fn is_kotlin_modifier(text: &str) -> bool {
    matches!(
        text,
        "suspend"
            | "inline"
            | "operator"
            | "infix"
            | "tailrec"
            | "external"
            | "public"
            | "protected"
            | "internal"
            | "private"
            | "open"
            | "abstract"
            | "final"
    )
}

/// Whether `word` occurs as a whole token in `text`.
fn contains_word(text: &str, word: &str) -> bool {
    tokenize(text).iter().any(|token| token.text == word)
}

/// Split source into tokens, dropping comments.
///
/// Declarations are recognized from keywords and punctuation, so text inside a
/// comment must never produce one; strings stay single tokens so commas and
/// braces inside them cannot split a parameter list.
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
                let start = i;
                if matches!(chars.peek(), Some(&(_, '"'))) {
                    chars.next();
                    if matches!(chars.peek(), Some(&(_, '"'))) {
                        chars.next();
                        // Kotlin raw string / Java text block: ends at `"""`.
                        let mut end = i + 3;
                        let mut run = 0;
                        for (j, n) in chars.by_ref() {
                            if n == '\n' {
                                line += 1;
                            }
                            end = j + n.len_utf8();
                            if n == '"' {
                                run += 1;
                                if run == 3 {
                                    break;
                                }
                            } else {
                                run = 0;
                            }
                        }
                        tokens.push(Token {
                            text: &text[start..end],
                            line,
                        });
                    } else {
                        // Empty string `""`.
                        tokens.push(Token {
                            text: &text[start..i + 2],
                            line,
                        });
                    }
                } else {
                    let mut end = i + 1;
                    let mut escaped = false;
                    for (j, n) in chars.by_ref() {
                        if n == '\n' {
                            line += 1;
                        }
                        end = j + n.len_utf8();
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
                    tokens.push(Token {
                        text: &text[start..end],
                        line,
                    });
                }
            }
            '\'' => {
                let start = i;
                let mut end = i + 1;
                let mut escaped = false;
                for (j, n) in chars.by_ref() {
                    end = j + n.len_utf8();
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
                tokens.push(Token {
                    text: &text[start..end],
                    line,
                });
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
            c if c.is_ascii_digit() => {
                let start = i;
                let mut end = i + c.len_utf8();
                while let Some(&(j, n)) = chars.peek() {
                    if n.is_ascii_alphanumeric() || n == '_' {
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
            '.' if chars.peek().map(|&(_, n)| n) == Some('.') => {
                // Keep `...` (varargs) and `..` (range) together.
                let start = i;
                let mut end = i + 1;
                let mut dots = 1;
                while dots < 3 {
                    match chars.peek() {
                        Some(&(j, '.')) => {
                            end = j + 1;
                            chars.next();
                            dots += 1;
                        }
                        _ => break,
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
fn skip_balanced(tokens: &[Token<'_>], start: usize, open: &str, close: &str) -> usize {
    let mut depth = 0usize;
    let mut i = start;

    while let Some(token) = tokens.get(i) {
        if token.text == open {
            depth += 1;
        } else if token.text == close {
            // `->` is not a closing angle bracket.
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
    while let Some(token) = tokens.get(i) {
        if is_identifier(token.text) || token.text == "." {
            i += 1;
        } else {
            break;
        }
    }
    if tokens.get(i).map(|t| t.text) == Some("(") {
        i = skip_balanced(tokens, i, "(", ")");
    }
    i
}

#[cfg(test)]
mod tests {
    use super::*;

    fn member(name: &str, signature: &str, kind: &str) -> InheritedMember {
        InheritedMember {
            name: name.to_string(),
            signature: signature.to_string(),
            kind: kind.to_string(),
            origin: "Base".to_string(),
        }
    }

    #[test]
    fn inherited_excludes_overridden() {
        let base = "\
open class Base {
    open fun greet(name: String) {}
    open fun leave() {}
}
";
        let child = "\
class Child : Base() {
    override fun greet(name: String) {}
}
";
        let members = inherited_members(base, "Base", child);
        assert_eq!(members.len(), 1);
        assert_eq!(members[0].name, "leave");
    }

    #[test]
    fn private_members_excluded() {
        let base = "\
class Base {
    private fun secret() {}
    private val hidden: Int = 0
    fun visible() {}
}
";
        let members = inherited_members(base, "Base", "");
        assert_eq!(members.len(), 1);
        assert_eq!(members[0].name, "visible");
    }

    #[test]
    fn kotlin_method_override() {
        let selected = vec![member("greet", "fun greet(name: String): String", "method")];
        assert_eq!(
            generate(&selected, "    ", "kotlin"),
            "override fun greet(name: String): String {\n        super.greet(name)\n    }"
        );
    }

    #[test]
    fn kotlin_property_override() {
        let selected = vec![member("count", "val count: Int", "property")];
        assert_eq!(
            generate(&selected, "    ", "kotlin"),
            "override val count: Int = super.count"
        );
    }

    #[test]
    fn java_override_with_annotation() {
        let selected = vec![member(
            "greet",
            "public String greet(String name)",
            "method",
        )];
        assert_eq!(
            generate(&selected, "    ", "java"),
            "@Override\npublic String greet(String name) {\n        super.greet(name);\n}"
        );
    }

    #[test]
    fn args_of_both_styles() {
        assert_eq!(args_of("fun greet(a: Int, b: String)"), vec!["a", "b"]);
        assert_eq!(
            args_of("public void greet(int a, String b)"),
            vec!["a", "b"]
        );
    }

    #[test]
    fn empty_selection_generates_nothing() {
        assert_eq!(generate(&[], "    ", "kotlin"), "");
        assert_eq!(generate(&[], "    ", "java"), "");
    }

    #[test]
    fn generics_in_signature_preserved() {
        let base = "\
interface Repo {
    fun map(items: List<String>): Map<String, Int>
}
";
        let members = inherited_members(base, "Repo", "");
        assert_eq!(members.len(), 1);
        assert_eq!(members[0].kind, "method");
        assert_eq!(
            members[0].signature,
            "fun map(items: List<String>): Map<String, Int>"
        );
        assert_eq!(args_of(&members[0].signature), vec!["items"]);
    }

    #[test]
    fn base_order_and_dedupe_by_name() {
        let base = "\
interface Base {
    fun second()
    fun first()
    fun second(x: Int)
    val value: Int
}
";
        let members = inherited_members(base, "Base", "");
        let names: Vec<&str> = members.iter().map(|m| m.name.as_str()).collect();
        assert_eq!(names, vec!["second", "first", "value"]);
    }

    #[test]
    fn java_base_members() {
        let base = "\
public class Base {
    public void run() {}
    protected abstract int count(String label);
    private void hide() {}
    public static void util() {}
    public final void done() {}
}
";
        let members = inherited_members(base, "Base", "");
        let names: Vec<&str> = members.iter().map(|m| m.name.as_str()).collect();
        assert_eq!(names, vec!["run", "count"]);
    }

    #[test]
    fn members_separated_by_blank_line() {
        let selected = vec![
            member("a", "fun a()", "method"),
            member("b", "val b: Int", "property"),
        ];
        assert_eq!(
            generate(&selected, "    ", "kotlin"),
            "override fun a() {\n        super.a()\n    }\n\noverride val b: Int = super.b"
        );
    }

    #[test]
    fn args_of_ignores_generic_commas() {
        assert_eq!(
            args_of("fun put(entries: Map<String, List<Int>>, flag: Boolean)"),
            vec!["entries", "flag"]
        );
        assert_eq!(
            args_of("public <T> void put(Map<String, T> entries, T value)"),
            vec!["entries", "value"]
        );
    }

    #[test]
    fn args_of_handles_varargs_and_defaults() {
        assert_eq!(
            args_of("fun greet(name: String = \"hi\", times: Int = 1)"),
            vec!["name", "times"]
        );
        assert_eq!(args_of("fun printAll(vararg items: String)"), vec!["items"]);
        assert_eq!(
            args_of("public void printAll(String... items)"),
            vec!["items"]
        );
    }

    #[test]
    fn constructor_property_counts_as_declared() {
        let base = "\
interface Base {
    val count: Int
}
";
        let child = "class Child(override val count: Int) : Base\n";
        assert!(inherited_members(base, "Base", child).is_empty());
    }

    #[test]
    fn language_of_detects_supported_extensions() {
        assert_eq!(language_of("Main.kt"), "kotlin");
        assert_eq!(language_of("build.gradle.kts"), "kotlin");
        assert_eq!(language_of("C:\\src\\Main.KT"), "kotlin");
        assert_eq!(language_of("Main.java"), "java");
        assert_eq!(language_of("res/layout/main.xml"), "unknown");
        assert_eq!(language_of("README.md"), "unknown");
        assert_eq!(language_of("noext"), "unknown");
    }

    #[test]
    fn generate_for_rejects_unknown_language() {
        let selected = vec![member("greet", "fun greet()", "method")];
        assert!(generate_for("unknown", &selected, "    ").is_err());
        assert!(generate_for("xml", &selected, "    ").is_err());
        assert_eq!(
            generate_for("kotlin", &selected, "    ").unwrap(),
            generate(&selected, "    ", "kotlin")
        );
        assert_eq!(
            generate_for("java", &selected, "    ").unwrap(),
            generate(&selected, "    ", "java")
        );
    }

    #[test]
    fn typed_signature_adds_language_marker() {
        let java = member("greet", "public String greet(String name)", "method");
        assert_eq!(
            typed_signature(&java, "java"),
            "@Override public String greet(String name)"
        );
        let bare_java = member("greet", "String greet(String name)", "method");
        assert_eq!(
            typed_signature(&bare_java, "java"),
            "@Override public String greet(String name)"
        );
        let kotlin = member("greet", "fun greet(name: String)", "method");
        assert_eq!(
            typed_signature(&kotlin, "kotlin"),
            "override fun greet(name: String)"
        );
        assert_eq!(
            typed_signature(&kotlin, "unknown"),
            "fun greet(name: String)"
        );
    }

    #[test]
    fn typed_signature_does_not_duplicate_marker() {
        let java = member("greet", "@Override public String greet()", "method");
        assert_eq!(
            typed_signature(&java, "java"),
            "@Override public String greet()"
        );
        let kotlin = member("greet", "override fun greet()", "method");
        assert_eq!(typed_signature(&kotlin, "kotlin"), "override fun greet()");
    }

    #[test]
    fn active_language_guard_rejects_mismatches() {
        assert!(active_language_matches("Main.kt", "override fun a() {}"));
        assert!(!active_language_matches(
            "Main.kt",
            "@Override\npublic void a() {}"
        ));
        assert!(active_language_matches(
            "Main.java",
            "@Override public void a() {}"
        ));
        assert!(!active_language_matches("Main.java", "override fun a() {}"));
        assert!(active_language_matches(
            "build.gradle.kts",
            "override val x: Int = 0"
        ));
        assert!(!active_language_matches("README.md", ""));
    }

    #[test]
    fn generated_override_matches_its_language() {
        let kotlin_members = vec![member("greet", "fun greet(name: String)", "method")];
        let kotlin = generate_for("kotlin", &kotlin_members, "    ").unwrap();
        assert!(active_language_matches("Main.kt", &kotlin));

        let java_members = vec![member(
            "greet",
            "public String greet(String name)",
            "method",
        )];
        let java = generate_for("java", &java_members, "    ").unwrap();
        assert!(active_language_matches("Main.java", &java));
    }

    #[test]
    fn generate_for_path_uses_the_file_language() {
        let kotlin_members = vec![member("greet", "fun greet(name: String)", "method")];
        let kotlin = generate_for_path("Main.kt", &kotlin_members, "    ").unwrap();
        assert!(kotlin.starts_with("override fun greet(name: String)"));

        let java_members = vec![member(
            "greet",
            "public String greet(String name)",
            "method",
        )];
        let java = generate_for_path("Main.java", &java_members, "    ").unwrap();
        assert!(java.starts_with("@Override\npublic String greet(String name)"));
        assert!(!java.contains("override fun"));
    }

    #[test]
    fn generate_for_path_rejects_unknown_file_type() {
        let selected = vec![member("greet", "fun greet()", "method")];
        assert!(generate_for_path("res/layout/main.xml", &selected, "    ").is_err());
        assert!(generate_for_path("README.md", &selected, "    ").is_err());
        assert!(generate_for_path("noext", &selected, "    ").is_err());
    }

    #[test]
    fn generate_for_path_verifies_language_before_insertion() {
        // Java shape in a Kotlin file: refuse instead of inserting broken code.
        let java_shape = vec![member("run", "public void run()", "method")];
        let error = generate_for_path("Main.kt", &java_shape, "    ").unwrap_err();
        assert!(error.contains("Main.kt"));
        assert!(error.contains("language"));

        // Kotlin shape in a Java file.
        let kotlin_shape = vec![member("run", "fun run()", "method")];
        assert!(generate_for_path("Main.java", &kotlin_shape, "    ").is_err());
    }

    #[test]
    fn generate_for_path_accepts_an_empty_selection() {
        assert_eq!(generate_for_path("Main.kt", &[], "    ").unwrap(), "");
        assert_eq!(generate_for_path("Main.java", &[], "    ").unwrap(), "");
    }

    #[test]
    fn active_language_guard_requires_marker_and_shape() {
        // A bare declaration has no override marker yet.
        assert!(!active_language_matches("Main.kt", "fun a() {}"));
        assert!(!active_language_matches("Main.java", "public void a() {}"));
        // The other language's return type or declaration keyword.
        assert!(!active_language_matches(
            "Main.kt",
            "override fun a(): void"
        ));
        assert!(!active_language_matches(
            "Main.java",
            "@Override public fun a()"
        ));
        // Modifiers between the marker and the declaration are allowed.
        assert!(active_language_matches(
            "Main.kt",
            "override suspend fun a() {}"
        ));
        assert!(active_language_matches(
            "Main.java",
            "@Override protected void a() {}"
        ));
        // Nothing to insert is fine for a known language.
        assert!(active_language_matches("Main.kt", ""));
        assert!(active_language_matches("Main.java", " \n"));
    }

    #[test]
    fn acceptance_choose_members_and_insert_typed_kotlin_overrides() {
        let base = "\
open class Base {
    open fun greet(name: String): String = name
    open val count: Int = 0
    open fun leave() {}
}
";
        let child = "class Child : Base() {\n}\n";
        let members = inherited_members(base, "Base", child);
        let names: Vec<&str> = members.iter().map(|m| m.name.as_str()).collect();
        assert_eq!(names, vec!["greet", "count", "leave"]);

        // The dialog checks greet and leave, then inserts into Child.kt.
        let chosen = vec![members[0].clone(), members[2].clone()];
        let snippet = generate_for_path("Child.kt", &chosen, "    ").unwrap();
        assert_eq!(
            snippet,
            "override fun greet(name: String): String {\n        super.greet(name)\n    }\n\noverride fun leave() {\n        super.leave()\n    }"
        );
        assert!(active_language_matches("Child.kt", &snippet));
    }

    #[test]
    fn acceptance_java_members_generate_java_overrides() {
        let base = "\
public abstract class Base {
    public abstract String greet(String name);
    protected void leave() {}
}
";
        let members = inherited_members(base, "Base", "");
        let names: Vec<&str> = members.iter().map(|m| m.name.as_str()).collect();
        assert_eq!(names, vec!["greet", "leave"]);

        let snippet = generate_for_path("Child.java", &members, "    ").unwrap();
        assert!(snippet.contains("@Override\npublic String greet(String name) {"));
        assert!(snippet.contains("@Override\nprotected void leave() {"));
        assert!(!snippet.contains("override fun"));
    }
}
