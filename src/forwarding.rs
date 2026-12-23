//! Generate forwarding methods (parity catalog RS-487).
//!
//! Given an interface's abstract operations and a field that already implements
//! them, this module emits Kotlin `override` methods that delegate to the field.
//! Parsing is text based on purpose: the IDE applies the refactoring to source
//! that may not compile yet, and this module is verified standalone without the
//! rest of the crate.

/// One parameter of a method, in Kotlin declaration form.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Param {
    /// Name used in the forwarding call.
    name: String,
    /// Declaration kept in the generated signature, e.g. `a: Int`.
    decl: String,
}

/// A method signature reduced to the pieces a forwarder needs.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Method {
    /// Generic parameters, including angle brackets, e.g. `<T>`.
    type_params: String,
    /// Declared method name.
    name: String,
    /// Parameters in declaration order.
    params: Vec<Param>,
    /// Return type, or `None` for a method without one.
    returns: Option<String>,
}

impl Method {
    /// True when the method returns `Unit` (or has no declared return type).
    fn is_unit(&self) -> bool {
        self.returns
            .as_deref()
            .is_none_or(|return_type| return_type == "Unit")
    }

    /// Kotlin declaration without `override`, e.g. `fun foo(a: Int): String`.
    fn signature(&self) -> String {
        let mut out = String::from("fun ");
        if !self.type_params.is_empty() {
            out.push_str(&self.type_params);
            out.push(' ');
        }
        out.push_str(&self.name);
        out.push('(');
        let params: Vec<&str> = self
            .params
            .iter()
            .map(|param| param.decl.as_str())
            .collect();
        out.push_str(&params.join(", "));
        out.push(')');
        if let Some(return_type) = &self.returns {
            out.push_str(": ");
            out.push_str(return_type);
        }
        out
    }
}

/// Method signatures declared by an interface, sorted.
///
/// Kotlin (`fun foo(a: Int): String`) and Java (`String foo(int a);`) heads are
/// both accepted. Members with a body - a block or an expression body - are
/// default implementations, not operations a class still has to forward, so
/// they are skipped. Java signatures keep their source shape, minus the
/// trailing semicolon; [`forwarders`] normalizes either shape to Kotlin.
pub fn parse_interface(text: &str) -> Vec<String> {
    let masked = mask(text);
    let (start, end) = interface_scope(&masked);
    let mut methods = Vec::new();
    let mut i = start;

    while i < end {
        while i < end {
            let byte = masked.as_bytes()[i];
            if byte.is_ascii_whitespace() || byte == b';' {
                i += 1;
            } else {
                break;
            }
        }
        if i >= end || masked.as_bytes()[i] == b'}' {
            break;
        }

        let statement_start = i;
        let mut parens = 0i32;
        let mut brackets = 0i32;
        let mut body_open = None;
        let mut semicolon = None;
        let mut expression_body = false;

        while i < end {
            let byte = masked.as_bytes()[i];
            match byte {
                b'(' => parens += 1,
                b')' => parens -= 1,
                b'[' => brackets += 1,
                b']' => brackets -= 1,
                b'{' if parens <= 0 && brackets <= 0 => {
                    body_open = Some(i);
                    break;
                }
                b';' if parens <= 0 && brackets <= 0 => {
                    semicolon = Some(i);
                    break;
                }
                b'=' if parens <= 0 && brackets <= 0 && is_bare_equals(&masked, i) => {
                    expression_body = true;
                    break;
                }
                b'\n' if parens <= 0 && brackets <= 0 => break,
                _ => {}
            }
            i += 1;
        }

        if let Some(open) = body_open {
            // A default method body may itself contain braces; skip it whole.
            i = matching(&masked, open, b'{', b'}')
                .map(|close| close + 1)
                .unwrap_or(end);
        } else if expression_body {
            // Skip the expression body, including a block that starts on the
            // same line (`= when { ... }`), so its members are not mistaken for
            // interface operations.
            while i < end {
                let byte = masked.as_bytes()[i];
                if byte == b'\n' {
                    break;
                }
                if byte == b'{' {
                    i = matching(&masked, i, b'{', b'}')
                        .map(|close| close + 1)
                        .unwrap_or(end);
                } else {
                    i += 1;
                }
            }
        } else {
            let stop = semicolon.unwrap_or(i);
            if let Some(signature) = normalize_member(&text[statement_start..stop]) {
                methods.push(signature);
            }
            i = if semicolon.is_some() { stop + 1 } else { stop };
            if i < end && masked.as_bytes()[i] == b'\n' {
                i += 1;
            }
        }
    }

    methods.sort();
    methods
}

/// One Kotlin `override` method per input signature, delegating to `field`.
///
/// Methods with a return type use an expression body. `Unit` methods use a
/// block: there is no useful value to return from the forwarding call.
pub fn forwarders(methods: &[String], field: &str) -> String {
    methods
        .iter()
        .filter_map(|method| parse_method(method))
        .map(|method| forwarder(&method, field))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Methods selected by index, kept in input order.
///
/// Out-of-range indices are ignored and a repeated index is only emitted once,
/// because the result follows the method list rather than the selection list.
pub fn chosen(methods: &[String], selected: &[usize]) -> Vec<String> {
    methods
        .iter()
        .enumerate()
        .filter(|(index, _)| selected.contains(index))
        .map(|(_, method)| method.clone())
        .collect()
}

/// Structural problems in generated forwarders.
///
/// Returns an empty vector when the text is balanced and every method carries
/// `override`. Comments and string literals are ignored while counting, so a
/// brace inside a call argument cannot produce a false problem.
pub fn compile_check(forwarders: &str) -> Vec<String> {
    let masked = mask(forwarders);
    let mut problems = Vec::new();
    let mut parens = 0i32;
    let mut braces = 0i32;
    let mut paren_underflow = false;
    let mut brace_underflow = false;

    for byte in masked.bytes() {
        match byte {
            b'(' => parens += 1,
            b')' if parens == 0 => paren_underflow = true,
            b')' => parens -= 1,
            b'{' => braces += 1,
            b'}' if braces == 0 => brace_underflow = true,
            b'}' => braces -= 1,
            _ => {}
        }
    }

    if parens != 0 || paren_underflow {
        problems.push("unbalanced parentheses".to_string());
    }
    if braces != 0 || brace_underflow {
        problems.push("unbalanced braces".to_string());
    }

    for line in masked.lines() {
        if let Some(fun) = find_word(line, "fun") {
            if find_word(&line[..fun], "override").is_none() {
                problems.push("forwarder without override".to_string());
            }
        }
    }
    problems
}

/// One-line count of the forwarders in `forwarders`.
pub fn summary(forwarders: &str) -> String {
    let count = forwarders
        .lines()
        .filter(|line| {
            let masked = mask(line);
            find_word(&masked, "override").is_some() && find_word(&masked, "fun").is_some()
        })
        .count();
    format!("{count} forwarder(s)")
}

// ---------------------------------------------------------------------------
// Method parsing
// ---------------------------------------------------------------------------

/// Parse one Kotlin or Java method signature into its forwarder parts.
fn parse_method(method: &str) -> Option<Method> {
    let text = strip_comments(method);
    let text = squeeze_ws(text.trim());
    let text = text.trim_end_matches(';').trim();
    if text.is_empty() {
        return None;
    }
    if find_word(text, "fun").is_some() {
        parse_kotlin_method(text)
    } else {
        parse_java_method(text)
    }
}

/// Parse a Kotlin declaration such as `fun <T> foo(a: T): String`.
fn parse_kotlin_method(text: &str) -> Option<Method> {
    let fun = find_word(text, "fun")?;
    let rest = text[fun + "fun".len()..].trim_start();
    let (type_params, rest) = take_angle_group(rest);
    let open = rest.find('(')?;
    let masked = mask(rest);
    let close = matching(&masked, open, b'(', b')')?;
    let name = last_identifier(rest[..open].trim())?.to_string();
    let params = split_top_level(&rest[open + 1..close], ',')
        .into_iter()
        .filter_map(parse_kotlin_param)
        .collect();
    let returns = parse_kotlin_return(rest[close + 1..].trim());
    Some(Method {
        type_params,
        name,
        params,
        returns,
    })
}

/// Parse a Java declaration such as `String foo(int a)`.
fn parse_java_method(text: &str) -> Option<Method> {
    let open = text.find('(')?;
    let masked = mask(text);
    let close = matching(&masked, open, b'(', b')')?;
    let head = strip_java_modifiers(text[..open].trim());
    let (type_params, head) = take_angle_group(head);
    let (name_start, name_end) = last_identifier_span(head)?;
    let name = head[name_start..name_end].to_string();
    let return_text = head[..name_start].trim();
    if return_text.is_empty() {
        return None;
    }
    let returns = if return_text == "void" {
        None
    } else {
        Some(java_type_to_kotlin(return_text))
    };
    let params = split_top_level(&text[open + 1..close], ',')
        .into_iter()
        .filter_map(parse_java_param)
        .collect();
    Some(Method {
        type_params,
        name,
        params,
        returns,
    })
}

/// Return type after a Kotlin parameter list, if present.
fn parse_kotlin_return(after: &str) -> Option<String> {
    let rest = after.trim().strip_prefix(':')?.trim();
    if rest.is_empty() {
        return None;
    }
    // A `where` clause or a body is not part of the type.
    let stop = [" where ", "=", "{"]
        .iter()
        .filter_map(|marker| rest.find(marker))
        .min()
        .unwrap_or(rest.len());
    let return_type = rest[..stop].trim();
    if return_type.is_empty() {
        None
    } else {
        Some(return_type.to_string())
    }
}

/// Parse a Kotlin parameter (`name: Type`), dropping annotations and defaults.
fn parse_kotlin_param(param: &str) -> Option<Param> {
    let param = strip_annotations(param.trim());
    if param.is_empty() {
        return None;
    }
    let without_default = match top_level_index(param, '=') {
        Some(index) => &param[..index],
        None => param,
    };
    let Some(colon) = top_level_index(without_default, ':') else {
        return parse_java_param(without_default);
    };
    let head = without_default[..colon].trim();
    let ty = without_default[colon + 1..].trim();
    if ty.is_empty() {
        return None;
    }
    let name = last_identifier(head)?.to_string();
    let vararg = head.split_whitespace().any(|word| word == "vararg");
    let decl = if vararg {
        format!("vararg {name}: {ty}")
    } else {
        format!("{name}: {ty}")
    };
    Some(Param { name, decl })
}

/// Parse a Java parameter (`Type name`), translating the type to Kotlin.
fn parse_java_param(param: &str) -> Option<Param> {
    let mut text = strip_java_modifiers(param.trim());
    if text.is_empty() {
        return None;
    }

    // `String args[]` puts the array marker after the name; `String[] args`
    // leaves it on the type and is handled by the type conversion below.
    let mut extra_array = false;
    while text.trim_end().ends_with("[]") {
        let end = text.trim_end().len();
        text = text[..end - 2].trim_end();
        extra_array = true;
    }

    let (name_start, name_end) = last_identifier_span(text)?;
    let name = text[name_start..name_end].to_string();
    let mut ty = text[..name_start].trim();
    if ty.is_empty() {
        return None;
    }
    let vararg = ty.ends_with("...");
    if vararg {
        ty = ty[..ty.len() - 3].trim_end();
    }

    let mut kotlin_ty = java_type_to_kotlin(ty);
    if extra_array {
        kotlin_ty = format!("Array<{kotlin_ty}>");
    }
    let decl = if vararg {
        format!("vararg {name}: {kotlin_ty}")
    } else {
        format!("{name}: {kotlin_ty}")
    };
    Some(Param { name, decl })
}

/// Build one forwarding method from a parsed signature.
fn forwarder(method: &Method, field: &str) -> String {
    let call = format!(
        "{}.{}({})",
        field,
        method.name,
        method
            .params
            .iter()
            .map(|param| param.name.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    );
    if method.is_unit() {
        format!("override {} {{\n    {}\n}}", method.signature(), call)
    } else {
        format!("override {} = {}", method.signature(), call)
    }
}

// ---------------------------------------------------------------------------
// Interface scanning
// ---------------------------------------------------------------------------

/// Byte range inside the first interface body, or the whole text when there is
/// no interface declaration (a body-only snippet is valid input too).
fn interface_scope(masked: &str) -> (usize, usize) {
    let Some(position) = find_word(masked, "interface") else {
        return (0, masked.len());
    };
    let Some(open) = masked[position..].find('{').map(|offset| position + offset) else {
        return (0, masked.len());
    };
    match matching(masked, open, b'{', b'}') {
        Some(close) => (open + 1, close),
        None => (open + 1, masked.len()),
    }
}

/// Normalize one interface member head, rejecting anything that is not a
/// body-less method declaration.
fn normalize_member(candidate: &str) -> Option<String> {
    let comments_removed = strip_comments(candidate);
    let cleaned = squeeze_ws(comments_removed.trim());
    let text = cleaned.trim_end_matches(';').trim();
    if text.is_empty() {
        return None;
    }

    if let Some(fun) = find_word(text, "fun") {
        let signature = text[fun..].trim();
        if !signature.contains('(') {
            return None;
        }
        return Some(signature.to_string());
    }

    let text = strip_java_modifiers(text);
    if text.is_empty() || !text.contains('(') || !text.contains(')') {
        return None;
    }
    let head = text.split('(').next().unwrap_or("").trim();
    // A Java method needs both a return type and a name before `(`.
    if head.split_whitespace().count() < 2 {
        return None;
    }
    Some(text.to_string())
}

// ---------------------------------------------------------------------------
// Small scanners
// ---------------------------------------------------------------------------

/// Blank comments and string/char literals, keeping byte offsets and newlines.
fn mask(text: &str) -> String {
    let text = strip_comments(text);
    let bytes = text.as_bytes();
    let mut out = bytes.to_vec();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'"' || bytes[i] == b'\'' {
            let end = quoted_end(bytes, i);
            for byte in &mut out[i..end] {
                if *byte != b'\n' {
                    *byte = b' ';
                }
            }
            i = end;
        } else {
            i += 1;
        }
    }
    String::from_utf8(out).expect("masking keeps valid UTF-8")
}

/// Blank comments while leaving string and char literals intact.
fn strip_comments(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = bytes.to_vec();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'/' if bytes.get(i + 1) == Some(&b'/') => {
                while i < bytes.len() && bytes[i] != b'\n' {
                    out[i] = b' ';
                    i += 1;
                }
            }
            b'/' if bytes.get(i + 1) == Some(&b'*') => {
                out[i] = b' ';
                out[i + 1] = b' ';
                i += 2;
                while i < bytes.len() {
                    if bytes[i] == b'*' && bytes.get(i + 1) == Some(&b'/') {
                        out[i] = b' ';
                        out[i + 1] = b' ';
                        i += 2;
                        break;
                    }
                    if bytes[i] != b'\n' {
                        out[i] = b' ';
                    }
                    i += 1;
                }
            }
            b'"' | b'\'' => i = quoted_end(bytes, i),
            _ => i += 1,
        }
    }
    String::from_utf8(out).expect("comment masking keeps valid UTF-8")
}

/// End offset of the quoted literal starting at `start`.
fn quoted_end(bytes: &[u8], start: usize) -> usize {
    let quote = bytes[start];
    // Kotlin raw strings may contain quotes and newlines until the triple end.
    if quote == b'"' && bytes.get(start + 1) == Some(&b'"') && bytes.get(start + 2) == Some(&b'"') {
        let mut i = start + 3;
        while i + 2 < bytes.len() {
            if bytes[i] == b'"' && bytes[i + 1] == b'"' && bytes[i + 2] == b'"' {
                return i + 3;
            }
            i += 1;
        }
        return bytes.len();
    }

    let mut i = start + 1;
    while i < bytes.len() {
        if bytes[i] == b'\\' {
            i = (i + 2).min(bytes.len());
        } else if bytes[i] == quote {
            return i + 1;
        } else {
            i += 1;
        }
    }
    bytes.len()
}

/// Index of the delimiter matching the one at `open`.
fn matching(text: &str, open: usize, open_byte: u8, close_byte: u8) -> Option<usize> {
    let bytes = text.as_bytes();
    if bytes.get(open) != Some(&open_byte) {
        return None;
    }
    let mut depth = 0i32;
    for (index, byte) in bytes.iter().enumerate().skip(open) {
        if *byte == open_byte {
            depth += 1;
        } else if *byte == close_byte {
            depth -= 1;
            if depth == 0 {
                return Some(index);
            }
        }
    }
    None
}

/// Split on `separator` only outside brackets, generics and literals.
fn split_top_level(text: &str, separator: char) -> Vec<&str> {
    let bytes = text.as_bytes();
    let mut parts = Vec::new();
    let mut start = 0;
    let mut depth = 0i32;
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'"' | b'\'' => i = quoted_end(bytes, i),
            b'(' | b'[' | b'{' | b'<' => {
                depth += 1;
                i += 1;
            }
            b')' | b']' | b'}' => {
                depth -= 1;
                i += 1;
            }
            b'>' if depth > 0 => {
                depth -= 1;
                i += 1;
            }
            byte if depth <= 0 && byte == separator as u8 => {
                parts.push(&text[start..i]);
                start = i + 1;
                i += 1;
            }
            _ => i += 1,
        }
    }
    parts.push(&text[start..]);
    parts
}

/// First occurrence of `target` outside brackets, generics and literals.
fn top_level_index(text: &str, target: char) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut depth = 0i32;
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'"' | b'\'' => i = quoted_end(bytes, i),
            b'(' | b'[' | b'{' | b'<' => {
                depth += 1;
                i += 1;
            }
            b')' | b']' | b'}' => {
                depth -= 1;
                i += 1;
            }
            b'>' if depth > 0 => {
                depth -= 1;
                i += 1;
            }
            byte if depth <= 0 && byte == target as u8 => return Some(i),
            _ => i += 1,
        }
    }
    None
}

/// Strip leading annotations (`@Foo`, `@Foo(...)`, `@get:Foo`) from `text`.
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
            let masked = mask(tail);
            if let Some(close) = matching(&masked, 0, b'(', b')') {
                rest = &tail[close + 1..];
            }
        }
        text = rest;
    }
}

/// Java modifiers that are not part of a method's signature.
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

/// Strip Java annotations and modifiers from the front of `text`.
fn strip_java_modifiers(mut text: &str) -> &str {
    loop {
        let trimmed = text.trim_start();
        if trimmed.starts_with('@') {
            text = strip_annotations(trimmed);
            continue;
        }
        let end = trimmed.find(char::is_whitespace).unwrap_or(trimmed.len());
        let word = &trimmed[..end];
        if JAVA_MODIFIERS.contains(&word) {
            text = &trimmed[end..];
        } else {
            return trimmed;
        }
    }
}

/// Take a leading `<...>` group, returning it and the remaining text.
fn take_angle_group(text: &str) -> (String, &str) {
    let text = text.trim_start();
    if !text.starts_with('<') {
        return (String::new(), text);
    }
    let mut depth = 0i32;
    for (index, ch) in text.char_indices() {
        match ch {
            '<' => depth += 1,
            '>' => {
                depth -= 1;
                if depth == 0 {
                    return (text[..=index].to_string(), text[index + 1..].trim_start());
                }
            }
            _ => {}
        }
    }
    (String::new(), text)
}

/// Collapse all whitespace runs to one space.
fn squeeze_ws(text: &str) -> String {
    let mut out = String::new();
    for word in text.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(word);
    }
    out
}

/// Last identifier in `text`.
fn last_identifier(text: &str) -> Option<&str> {
    let (start, end) = last_identifier_span(text)?;
    Some(&text[start..end])
}

/// Byte span of the last identifier in `text`.
fn last_identifier_span(text: &str) -> Option<(usize, usize)> {
    let mut end = None;
    for (index, ch) in text.char_indices().rev() {
        if is_ident(ch) {
            if end.is_none() {
                end = Some(index + ch.len_utf8());
            }
        } else if let Some(end) = end {
            return Some((index + ch.len_utf8(), end));
        }
    }
    end.map(|end| (0, end))
}

/// Translate common Java types to their Kotlin spelling.
fn java_type_to_kotlin(ty: &str) -> String {
    let ty = ty.trim();
    if let Some(inner) = ty.strip_suffix("[]") {
        return format!("Array<{}>", java_type_to_kotlin(inner));
    }
    match ty {
        "void" => "Unit".to_string(),
        "boolean" => "Boolean".to_string(),
        "byte" => "Byte".to_string(),
        "short" => "Short".to_string(),
        "int" => "Int".to_string(),
        "long" => "Long".to_string(),
        "char" => "Char".to_string(),
        "float" => "Float".to_string(),
        "double" => "Double".to_string(),
        _ => ty.to_string(),
    }
}

/// Index of `word` as a whole identifier.
fn find_word(text: &str, word: &str) -> Option<usize> {
    text.match_indices(word).find_map(|(index, _)| {
        let before = text[..index].chars().next_back();
        let after = text[index + word.len()..].chars().next();
        let boundary = |ch: Option<char>| ch.is_none_or(|ch| !is_ident(ch));
        if boundary(before) && boundary(after) {
            Some(index)
        } else {
            None
        }
    })
}

/// Whether `=` at `index` starts a body rather than forming `==`, `=>`, `+=`...
fn is_bare_equals(text: &str, index: usize) -> bool {
    let bytes = text.as_bytes();
    let previous = index.checked_sub(1).and_then(|i| bytes.get(i)).copied();
    let next = bytes.get(index + 1).copied();
    !matches!(
        previous,
        Some(b'=' | b'!' | b'<' | b'>' | b'+' | b'-' | b'*' | b'/' | b'%' | b'&' | b'|' | b'^')
    ) && !matches!(next, Some(b'=' | b'>'))
}

/// Characters that may appear inside a source identifier.
fn is_ident(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_' || ch == '$'
}

#[cfg(test)]
mod tests {
    use super::*;

    fn methods(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| item.to_string()).collect()
    }

    #[test]
    fn parse_interface_is_sorted() {
        let text =
            "interface Demo {\n    fun size(): Int\n    fun greet(name: String): String\n}\n";
        assert_eq!(
            parse_interface(text),
            methods(&["fun greet(name: String): String", "fun size(): Int"])
        );
    }

    #[test]
    fn parse_interface_skips_default_methods() {
        let text = "interface Demo {\n    fun abstractOne(): Int\n    fun block() { println(\"x\") }\n    fun expression() = 1\n}\n";
        assert_eq!(parse_interface(text), methods(&["fun abstractOne(): Int"]));
    }

    #[test]
    fn parse_interface_reads_java_members() {
        let text = "interface Demo { String foo(int a); default int bar() { return 1; } }";
        assert_eq!(parse_interface(text), methods(&["String foo(int a)"]));
    }

    #[test]
    fn forwarders_keep_the_return_type() {
        let text = forwarders(&methods(&["fun foo(a: Int): String"]), "field");
        assert_eq!(text, "override fun foo(a: Int): String = field.foo(a)");
    }

    #[test]
    fn unit_forwarder_uses_a_block() {
        let text = forwarders(&methods(&["fun log(message: String)"]), "field");
        assert_eq!(
            text,
            "override fun log(message: String) {\n    field.log(message)\n}"
        );
    }

    #[test]
    fn forwards_java_signatures_as_kotlin() {
        assert_eq!(
            forwarders(&methods(&["String foo(int a);"]), "field"),
            "override fun foo(a: Int): String = field.foo(a)"
        );
        assert_eq!(
            forwarders(&methods(&["void log(String message);"]), "field"),
            "override fun log(message: String) {\n    field.log(message)\n}"
        );
    }

    #[test]
    fn chosen_keeps_input_order() {
        let all = methods(&["a", "b", "c"]);
        assert_eq!(chosen(&all, &[2, 0]), methods(&["a", "c"]));
        assert!(chosen(&all, &[9]).is_empty());
    }

    #[test]
    fn compile_check_accepts_generated_forwarders() {
        let text = forwarders(
            &methods(&["fun foo(a: Int): String", "fun log(message: String)"]),
            "field",
        );
        assert!(compile_check(&text).is_empty());
    }

    #[test]
    fn compile_check_reports_unbalanced_braces() {
        let problems = compile_check("override fun foo() {\n    field.foo()\n");
        assert_eq!(problems, methods(&["unbalanced braces"]));
    }

    #[test]
    fn compile_check_reports_a_missing_override() {
        let problems = compile_check("fun foo() = field.foo()");
        assert_eq!(problems, methods(&["forwarder without override"]));
    }

    #[test]
    fn summary_counts_forwarders() {
        let text = forwarders(
            &methods(&["fun a()", "fun b(): Int", "fun c(value: String)"]),
            "field",
        );
        assert_eq!(summary(&text), "3 forwarder(s)");
    }

    #[test]
    fn empty_inputs_have_empty_results() {
        assert!(parse_interface("").is_empty());
        assert_eq!(forwarders(&[], "field"), "");
        assert!(chosen(&[], &[0]).is_empty());
        assert!(compile_check("").is_empty());
        assert_eq!(summary(""), "0 forwarder(s)");
    }
}
