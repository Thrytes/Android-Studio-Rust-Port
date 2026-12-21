//! Convert a single-method anonymous listener into a Kotlin SAM lambda
//! (parity catalog RS-495).
//!
//! A Java/Kotlin anonymous class that implements a functional interface can
//! collapse to a lambda. The scan is deliberately syntax-light: it finds the
//! first anonymous object, lifts its method, and keeps only the parameter
//! bindings the body actually uses. Braces and parentheses are matched on a
//! masked copy of the text so punctuation inside strings and comments cannot
//! unbalance the scan.

/// One anonymous class found in the source text.
struct Anonymous {
    /// Interface or superclass named after `:` / `new`.
    interface: String,
    /// Byte index just past the opening brace of the class body.
    body_start: usize,
    /// Byte index of the closing brace of the class body.
    body_end: usize,
}

/// One method lifted from an anonymous class.
struct ListenerMethod {
    /// Parameter names in declaration order.
    params: Vec<String>,
    /// Text between the method's braces.
    body: String,
}

/// Parse the first anonymous listener in `text`.
///
/// Returns `(interface name, parameter names, method body)`, e.g.
/// `("OnClickListener", ["v"], "count++")`. `None` when there is no anonymous
/// class or it has no method block.
pub fn parse_anonymous(text: &str) -> Option<(String, Vec<String>, String)> {
    let mask = code_mask(text);
    let anonymous = find_anonymous(text, &mask)?;
    let method = listener_method(text, &mask, anonymous.body_start, anonymous.body_end)?;
    Some((anonymous.interface, method.params, method.body))
}

/// Whether `interface_text` declares exactly one abstract method.
///
/// Abstract means a method declaration without a body: Java `void onClick(v);`
/// or Kotlin `fun run()` with neither `{` nor `=` following. Fields and default
/// methods do not count.
pub fn single_method(interface_text: &str) -> bool {
    abstract_method_count(interface_text) == 1
}

/// Parameters referenced as whole words in `body`, sorted.
///
/// References inside strings and comments do not count: they are not bindings
/// the lambda would use.
pub fn parameter_binding(params: &[String], body: &str) -> Vec<String> {
    let mask = code_mask(body);
    let mut used: Vec<String> = params
        .iter()
        .filter(|param| !param.is_empty() && used_as_word(body, &mask, param))
        .cloned()
        .collect();
    used.sort();
    used.dedup();
    used
}

/// Emit the Kotlin SAM lambda for a parsed anonymous listener.
///
/// `Runnable { ... }` for zero parameters, `OnClickListener { v -> ... }` when
/// `v` is used, and `OnClickListener { ... }` when it is not. Unused parameters
/// before a used one become `_` so the positions stay valid Kotlin.
pub fn to_lambda(anonymous: &(String, Vec<String>, String)) -> String {
    let (interface, params, body) = anonymous;
    let bound = parameter_binding(params, body);
    let arrow = lambda_parameters(params, &bound);
    let body = body.trim();
    let mut out = String::new();
    out.push_str(interface.trim());
    out.push_str(" {");
    if !arrow.is_empty() {
        out.push(' ');
        out.push_str(&arrow.join(", "));
        out.push_str(" ->");
    }
    if !body.is_empty() {
        out.push(' ');
        out.push_str(body);
    }
    out.push_str(" }");
    out
}

/// One-line result for a conversion, e.g. `lambda with 1 bound parameter(s)`.
pub fn summary(result: &str) -> String {
    format!("lambda with {} bound parameter(s)", bound_count(result))
}

/// Arrow names in declaration order, unused ones as `_`, trailing ones dropped.
fn lambda_parameters(params: &[String], bound: &[String]) -> Vec<String> {
    let mut names: Vec<String> = params
        .iter()
        .map(|param| {
            if bound.contains(param) {
                param.clone()
            } else {
                "_".to_string()
            }
        })
        .collect();
    while names.last().is_some_and(|name| name == "_") {
        names.pop();
    }
    names
}

/// Count the named parameters in a lambda's arrow clause.
fn bound_count(result: &str) -> usize {
    let Some(arrow) = result.find("->") else {
        return 0;
    };
    let head = &result[..arrow];
    let Some(open) = head.rfind('{') else {
        return 0;
    };
    head[open + 1..]
        .split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty() && *name != "_")
        .count()
}

/// Whether `name` occurs in `text` as a whole word outside strings/comments.
fn used_as_word(text: &str, mask: &[bool], name: &str) -> bool {
    let bytes = text.as_bytes();
    let mut from = 0;
    while let Some(relative) = text[from..].find(name) {
        let at = from + relative;
        let end = at + name.len();
        let before_ok = at == 0 || !is_ident_byte(bytes[at - 1]);
        let after_ok = end == bytes.len() || !is_ident_byte(bytes[end]);
        if before_ok && after_ok && (at..end).all(|index| mask[index]) {
            return true;
        }
        from = end;
    }
    false
}

/// Count method declarations without bodies at the interface's member level.
fn abstract_method_count(text: &str) -> usize {
    let mask = code_mask(text);
    let bytes = text.as_bytes();
    // Members sit directly inside the interface body (depth 1); a bare body
    // fragment without braces puts them at depth 0.
    let body_depth = if bytes.contains(&b'{') { 1 } else { 0 };
    let mut count = 0;
    let mut depth = 0usize;
    let mut i = 0;
    while i < bytes.len() {
        if !mask[i] {
            i += 1;
            continue;
        }
        match bytes[i] {
            b'{' => {
                depth += 1;
                i += 1;
            }
            b'}' => {
                depth = depth.saturating_sub(1);
                i += 1;
            }
            b'(' if depth == body_depth => match matching(text, &mask, i, b'(', b')') {
                Some(close) => {
                    if abstract_at(text, &mask, i, close) == Some(true) {
                        count += 1;
                    }
                    // Skip the parameter list: nested parentheses are not
                    // separate declarations.
                    i = close + 1;
                }
                None => break,
            },
            _ => i += 1,
        }
    }
    count
}

/// Whether the `(` at `open` starts a method declaration, and whether that
/// method is abstract (has no body). `None` for calls, fields and annotations.
fn abstract_at(text: &str, mask: &[bool], open: usize, close: usize) -> Option<bool> {
    let bytes = text.as_bytes();
    let mut name_start = open;
    while name_start > 0 && is_ident_byte(bytes[name_start - 1]) {
        name_start -= 1;
    }
    if name_start == open {
        return None;
    }
    let name = &text[name_start..open];
    if is_control_word(name) {
        return None;
    }
    // `.foo(` is a call and `@Anno(` an annotation, not a declaration.
    if name_start > 0 && matches!(bytes[name_start - 1], b'.' | b'@' | b'=' | b'(') {
        return None;
    }
    let before = text[..name_start].trim_end();
    if before.ends_with('=')
        || ends_with_word(before, "new")
        || ends_with_word(before, "return")
        || ends_with_word(before, "throw")
    {
        return None;
    }
    // A declaration carries a type or modifier before the name; a bare
    // `foo()` is a call.
    if before.is_empty() {
        return None;
    }
    let mut decl_start = name_start;
    while decl_start > 0 && !matches!(bytes[decl_start - 1], b'{' | b'}' | b';') {
        decl_start -= 1;
    }
    let prefix = &text[decl_start..name_start];
    let kotlin = prefix
        .split(|c: char| !is_ident_char(c))
        .any(|word| word == "fun");
    if kotlin {
        Some(!kotlin_method_has_body(text, mask, close))
    } else {
        java_method_has_body(text, mask, close).map(|has_body| !has_body)
    }
}

/// Whether a Kotlin `fun` declaration has a body (`{ ... }` or `= ...`).
///
/// The body may open on the declaration line or on the next non-blank line.
fn kotlin_method_has_body(text: &str, mask: &[bool], close: usize) -> bool {
    let bytes = text.as_bytes();
    let mut i = close + 1;
    while i < bytes.len() && bytes[i] != b'\n' {
        if mask[i] && matches!(bytes[i], b'{' | b'=') {
            return true;
        }
        i += 1;
    }
    // Allman-style bodies open on the next non-blank line.
    let mut i = i + 1;
    while i < bytes.len() {
        if bytes[i].is_ascii_whitespace() || !mask[i] {
            i += 1;
            continue;
        }
        return matches!(bytes[i], b'{' | b'=');
    }
    false
}

/// Whether the Java method whose parameter list closes at `close` has a body.
///
/// `None` when the tokens after the parameters belong to a call or a field
/// initializer instead of a declaration.
fn java_method_has_body(text: &str, mask: &[bool], close: usize) -> Option<bool> {
    let bytes = text.as_bytes();
    let mut i = close + 1;
    while i < bytes.len() {
        if !mask[i] {
            i += 1;
            continue;
        }
        match bytes[i] {
            b';' => return Some(false),
            b'{' => return Some(true),
            // A call or initializer ends with these, not a declaration.
            b'=' | b')' | b',' => return None,
            b if b.is_ascii_whitespace() => i += 1,
            // `throws`, a return type or an annotation may follow.
            b if is_ident_byte(b)
                || matches!(b, b'.' | b'<' | b'>' | b'[' | b']' | b'?' | b'@') =>
            {
                i += 1;
            }
            _ => return None,
        }
    }
    None
}

/// Find the first Kotlin or Java anonymous class and its brace-delimited body.
fn find_anonymous(text: &str, mask: &[bool]) -> Option<Anonymous> {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if !mask[i] || !is_ident_start(bytes[i]) {
            i += 1;
            continue;
        }
        let word = word_at(text, i);
        if word == "object" {
            if let Some(found) = kotlin_anonymous(text, mask, i) {
                return Some(found);
            }
        } else if word == "new" {
            if let Some(found) = java_anonymous(text, mask, i) {
                return Some(found);
            }
        }
        i += word.len();
    }
    None
}

/// Kotlin `object : Type { ... }` starting at `object_at`.
fn kotlin_anonymous(text: &str, mask: &[bool], object_at: usize) -> Option<Anonymous> {
    let bytes = text.as_bytes();
    let mut i = skip_trivia(text, mask, object_at + "object".len());
    if i >= bytes.len() || !mask[i] || bytes[i] != b':' {
        return None;
    }
    i = skip_trivia(text, mask, i + 1);
    let (interface, after_type) = kotlin_type(text, mask, i);
    if interface.is_empty() {
        return None;
    }
    let open = find_code_byte(text, mask, after_type, b'{', bytes.len())?;
    let close = matching(text, mask, open, b'{', b'}')?;
    Some(Anonymous {
        interface,
        body_start: open + 1,
        body_end: close,
    })
}

/// Java `new Type(args) { ... }` starting at `new_at`.
fn java_anonymous(text: &str, mask: &[bool], new_at: usize) -> Option<Anonymous> {
    let bytes = text.as_bytes();
    let type_start = skip_trivia(text, mask, new_at + "new".len());
    let (interface, after_type) = java_type(text, mask, type_start);
    if interface.is_empty() {
        return None;
    }
    let open_paren = skip_trivia(text, mask, after_type);
    if open_paren >= bytes.len() || !mask[open_paren] || bytes[open_paren] != b'(' {
        return None;
    }
    let close_paren = matching(text, mask, open_paren, b'(', b')')?;
    // The class body follows the constructor arguments; a plain
    // `new Foo();` has none.
    let mut i = close_paren + 1;
    while i < bytes.len() {
        if !mask[i] {
            i += 1;
            continue;
        }
        match bytes[i] {
            b'{' => {
                let close = matching(text, mask, i, b'{', b'}')?;
                return Some(Anonymous {
                    interface,
                    body_start: i + 1,
                    body_end: close,
                });
            }
            b';' | b')' | b',' | b'=' => return None,
            _ => i += 1,
        }
    }
    None
}

/// Kotlin type after `object :`, stopping at the class body or delegation.
fn kotlin_type(text: &str, mask: &[bool], start: usize) -> (String, usize) {
    let bytes = text.as_bytes();
    let mut i = start;
    let mut angles = 0i32;
    while i < bytes.len() {
        if !mask[i] {
            i += 1;
            continue;
        }
        match bytes[i] {
            b'<' => angles += 1,
            b'>' => angles = (angles - 1).max(0),
            b'{' | b'(' | b',' if angles == 0 => break,
            b if b.is_ascii_whitespace() && angles == 0 => break,
            _ => {}
        }
        i += 1;
    }
    (text[start..i].trim().to_string(), i)
}

/// Java type after `new`, stopping before the constructor argument list.
fn java_type(text: &str, mask: &[bool], start: usize) -> (String, usize) {
    let bytes = text.as_bytes();
    let mut i = start;
    let mut angles = 0i32;
    while i < bytes.len() {
        if !mask[i] {
            i += 1;
            continue;
        }
        match bytes[i] {
            b'<' => angles += 1,
            b'>' => angles = (angles - 1).max(0),
            b'(' if angles == 0 => break,
            b'{' | b';' | b'=' | b',' if angles == 0 => break,
            b if b.is_ascii_whitespace() && angles == 0 => break,
            _ => {}
        }
        i += 1;
    }
    (text[start..i].trim().to_string(), i)
}

/// First method block at the top level of an anonymous class body.
fn listener_method(
    text: &str,
    mask: &[bool],
    body_start: usize,
    body_end: usize,
) -> Option<ListenerMethod> {
    let bytes = text.as_bytes();
    let mut i = body_start;
    let mut depth = 0usize;
    while i < body_end {
        if !mask[i] {
            i += 1;
            continue;
        }
        match bytes[i] {
            b'{' => {
                depth += 1;
                i += 1;
            }
            b'}' => {
                depth = depth.saturating_sub(1);
                i += 1;
            }
            b'(' if depth == 0 => {
                if let Some(method) = java_method(text, mask, i, body_start, body_end) {
                    return Some(method);
                }
                // Skip the whole group so parameter parentheses are not
                // mistaken for a second method declaration.
                i = matching(text, mask, i, b'(', b')').map_or(i + 1, |close| close + 1);
            }
            _ if depth == 0 && is_ident_start(bytes[i]) => {
                let word = word_at(text, i);
                if word == "fun" {
                    if let Some(method) = kotlin_method(text, mask, i, body_end) {
                        return Some(method);
                    }
                }
                i += word.len();
            }
            _ => i += 1,
        }
    }
    None
}

/// Kotlin method starting at `fun`.
fn kotlin_method(text: &str, mask: &[bool], fun_at: usize, limit: usize) -> Option<ListenerMethod> {
    let open = find_code_byte(text, mask, fun_at + "fun".len(), b'(', limit)?;
    let close = matching(text, mask, open, b'(', b')')?;
    if close >= limit {
        return None;
    }
    let params = kotlin_params(text, open + 1, close);
    let bytes = text.as_bytes();
    let mut i = close + 1;
    while i < limit {
        if !mask[i] {
            i += 1;
            continue;
        }
        match bytes[i] {
            b'{' => {
                let end = matching(text, mask, i, b'{', b'}')?;
                return Some(ListenerMethod {
                    params,
                    body: text[i + 1..end].trim().to_string(),
                });
            }
            // Expression-bodied override: `override fun run() = count++`.
            b'=' => {
                let body_start = i + 1;
                let body_end = text[body_start..limit]
                    .find('\n')
                    .map_or(limit, |line| body_start + line);
                return Some(ListenerMethod {
                    params,
                    body: text[body_start..body_end].trim().to_string(),
                });
            }
            b';' => return None,
            _ => i += 1,
        }
    }
    None
}

/// Parameter names from a Kotlin parameter list: `v: View` -> `v`.
fn kotlin_params(text: &str, start: usize, end: usize) -> Vec<String> {
    split_params(&text[start..end])
        .iter()
        .filter_map(|param| {
            // `vararg items: String = ...` - the binding is the last word
            // before the colon.
            let name = param.split(':').next().unwrap_or("").trim();
            let name = name.split_whitespace().last().unwrap_or("");
            if is_identifier(name) {
                Some(name.to_string())
            } else {
                None
            }
        })
        .collect()
}

/// Java method whose parameter list opens at `open`.
fn java_method(
    text: &str,
    mask: &[bool],
    open: usize,
    body_start: usize,
    body_end: usize,
) -> Option<ListenerMethod> {
    let bytes = text.as_bytes();
    let mut name_start = open;
    while name_start > body_start && is_ident_byte(bytes[name_start - 1]) {
        name_start -= 1;
    }
    if name_start == open {
        return None;
    }
    let name = &text[name_start..open];
    if is_control_word(name) {
        return None;
    }
    if name_start > body_start {
        let before = bytes[name_start - 1];
        if matches!(
            before,
            b'.' | b'='
                | b'('
                | b','
                | b'!'
                | b'+'
                | b'-'
                | b'*'
                | b'/'
                | b'?'
                | b':'
                | b'&'
                | b'|'
        ) {
            return None;
        }
    }
    let prefix = text[body_start..name_start].trim_end();
    if prefix.ends_with('=') || ends_with_word(prefix, "new") || ends_with_word(prefix, "return") {
        return None;
    }
    let close = matching(text, mask, open, b'(', b')')?;
    if close >= body_end {
        return None;
    }
    let params = java_params(text, open + 1, close);
    let mut i = close + 1;
    while i < body_end {
        if !mask[i] {
            i += 1;
            continue;
        }
        match bytes[i] {
            b'{' => {
                let end = matching(text, mask, i, b'{', b'}')?;
                return Some(ListenerMethod {
                    params,
                    body: text[i + 1..end].trim().to_string(),
                });
            }
            // A call or field initializer, not a method declaration.
            b';' | b'=' | b')' | b',' => return None,
            _ => i += 1,
        }
    }
    None
}

/// Parameter names from a Java parameter list: `final View v` -> `v`.
fn java_params(text: &str, start: usize, end: usize) -> Vec<String> {
    split_params(&text[start..end])
        .iter()
        .filter_map(|param| {
            // The binding is the last identifier: types, generics, annotations
            // and `final` all come before it.
            let name = param
                .split(|c: char| !is_ident_char(c))
                .rfind(|word| !word.is_empty())
                .unwrap_or("");
            if is_identifier(name) {
                Some(name.to_string())
            } else {
                None
            }
        })
        .collect()
}

/// Split a parameter list on top-level commas.
fn split_params(text: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut depth = 0i32;
    for c in text.chars() {
        match c {
            '<' | '(' | '[' | '{' => {
                depth += 1;
                current.push(c);
            }
            '>' | ')' | ']' | '}' => {
                depth = (depth - 1).max(0);
                current.push(c);
            }
            ',' if depth == 0 => {
                if !current.trim().is_empty() {
                    parts.push(current.trim().to_string());
                }
                current.clear();
            }
            _ => current.push(c),
        }
    }
    if !current.trim().is_empty() {
        parts.push(current.trim().to_string());
    }
    parts
}

/// Whether `text` ends with `word` as a whole word.
fn ends_with_word(text: &str, word: &str) -> bool {
    let trimmed = text.trim_end();
    if !trimmed.ends_with(word) {
        return false;
    }
    let at = trimmed.len() - word.len();
    at == 0 || !is_ident_byte(trimmed.as_bytes()[at - 1])
}

/// Whether `word` is a Java control keyword rather than a method name.
fn is_control_word(word: &str) -> bool {
    matches!(
        word,
        "if" | "for" | "while" | "switch" | "catch" | "synchronized" | "return" | "new"
    )
}

/// Find `target` at a code position in `[from, limit)`.
fn find_code_byte(
    text: &str,
    mask: &[bool],
    from: usize,
    target: u8,
    limit: usize,
) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut i = from;
    while i < limit {
        if mask[i] && bytes[i] == target {
            return Some(i);
        }
        i += 1;
    }
    None
}

/// Match an opening delimiter, ignoring text inside strings and comments.
fn matching(
    text: &str,
    mask: &[bool],
    open: usize,
    open_byte: u8,
    close_byte: u8,
) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut depth = 0usize;
    let mut i = open;
    while i < bytes.len() {
        if mask[i] {
            if bytes[i] == open_byte {
                depth += 1;
            } else if bytes[i] == close_byte {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(i);
                }
            }
        }
        i += 1;
    }
    None
}

/// Skip whitespace and non-code trivia (comments and literals).
fn skip_trivia(text: &str, mask: &[bool], mut i: usize) -> usize {
    let bytes = text.as_bytes();
    while i < bytes.len() && (bytes[i].is_ascii_whitespace() || !mask[i]) {
        i += 1;
    }
    i
}

/// Identifier at `start`, as a byte slice.
fn word_at(text: &str, start: usize) -> &str {
    let bytes = text.as_bytes();
    let mut end = start;
    while end < bytes.len() && is_ident_byte(bytes[end]) {
        end += 1;
    }
    &text[start..end]
}

/// Whether `word` is a non-empty identifier.
fn is_identifier(word: &str) -> bool {
    let mut chars = word.chars();
    match chars.next() {
        Some(first) if first.is_alphabetic() || first == '_' || first == '$' => {}
        _ => return false,
    }
    chars.all(is_ident_char)
}

fn is_ident_start(byte: u8) -> bool {
    byte.is_ascii_alphabetic() || byte == b'_' || byte == b'$'
}

fn is_ident_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'$' || byte >= 0x80
}

fn is_ident_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}

/// Mark bytes that are real code; strings, chars and comments become `false`.
///
/// Kotlin raw strings, nested block comments and escaped quotes are handled so
/// a brace or keyword inside a literal never reaches the structural scans.
fn code_mask(text: &str) -> Vec<bool> {
    let bytes = text.as_bytes();
    let mut mask = vec![true; bytes.len()];
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
            let start = i;
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            set_non_code(&mut mask, start, i);
        } else if bytes[i] == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
            let start = i;
            let mut depth = 1usize;
            i += 2;
            while i < bytes.len() && depth > 0 {
                if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
                    depth += 1;
                    i += 2;
                } else if i + 1 < bytes.len() && bytes[i] == b'*' && bytes[i + 1] == b'/' {
                    depth -= 1;
                    i += 2;
                } else {
                    i += 1;
                }
            }
            set_non_code(&mut mask, start, i);
        } else if bytes[i] == b'"' {
            let start = i;
            if i + 2 < bytes.len() && bytes[i + 1] == b'"' && bytes[i + 2] == b'"' {
                i += 3;
                while i + 2 < bytes.len()
                    && !(bytes[i] == b'"' && bytes[i + 1] == b'"' && bytes[i + 2] == b'"')
                {
                    i += 1;
                }
                i = (i + 3).min(bytes.len());
            } else {
                i += 1;
                while i < bytes.len() {
                    if bytes[i] == b'\\' {
                        i = (i + 2).min(bytes.len());
                    } else if bytes[i] == b'"' {
                        i += 1;
                        break;
                    } else {
                        i += 1;
                    }
                }
            }
            set_non_code(&mut mask, start, i);
        } else if bytes[i] == b'\'' {
            let start = i;
            i += 1;
            while i < bytes.len() {
                if bytes[i] == b'\\' {
                    i = (i + 2).min(bytes.len());
                } else if bytes[i] == b'\'' {
                    i += 1;
                    break;
                } else {
                    i += 1;
                }
            }
            set_non_code(&mut mask, start, i);
        } else {
            i += 1;
        }
    }
    mask
}

fn set_non_code(mask: &mut [bool], start: usize, end: usize) {
    for slot in &mut mask[start..end] {
        *slot = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KOTLIN: &str = "button.setOnClickListener(object : OnClickListener {
    override fun onClick(v: View) {
        count++
    }
})";

    const JAVA: &str = "button.setOnClickListener(new OnClickListener() {
    public void onClick(View v) {
        count++;
    }
});";

    fn strings(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| item.to_string()).collect()
    }

    fn listener(params: &[&str], body: &str) -> (String, Vec<String>, String) {
        (
            "OnClickListener".to_string(),
            strings(params),
            body.to_string(),
        )
    }

    #[test]
    fn parse_kotlin() {
        assert_eq!(
            parse_anonymous(KOTLIN),
            Some((
                "OnClickListener".to_string(),
                strings(&["v"]),
                "count++".to_string()
            ))
        );
    }

    #[test]
    fn parse_java() {
        assert_eq!(
            parse_anonymous(JAVA),
            Some((
                "OnClickListener".to_string(),
                strings(&["v"]),
                "count++;".to_string()
            ))
        );
    }

    #[test]
    fn no_anonymous_none() {
        assert_eq!(parse_anonymous("val counter = 0"), None);
    }

    #[test]
    fn single_method_true() {
        assert!(single_method(
            "interface OnClickListener {\n    void onClick(View v);\n}"
        ));
        assert!(single_method("interface Runnable {\n    fun run()\n}"));
    }

    #[test]
    fn single_method_false_two() {
        assert!(!single_method(
            "interface Pair {\n    void first();\n    void second();\n}"
        ));
    }

    #[test]
    fn single_method_ignores_default() {
        assert!(single_method(
            "interface Foo {\n    fun a()\n    fun b() = 1\n}"
        ));
        assert!(!single_method("interface Foo {\n    fun a() = 1\n}"));
    }

    #[test]
    fn parameter_binding_used() {
        assert_eq!(
            parameter_binding(&strings(&["v", "count", "step"]), "count += step\nv.hide()"),
            strings(&["count", "step", "v"])
        );
    }

    #[test]
    fn parameter_binding_whole_words() {
        // `counter` is not the whole word `count`, and strings are not code.
        assert_eq!(
            parameter_binding(&strings(&["count"]), "counter += 1\nprintln(\"count\")"),
            Vec::<String>::new()
        );
    }

    #[test]
    fn to_lambda_zero_params() {
        assert_eq!(
            to_lambda(&(
                "Runnable".to_string(),
                Vec::new(),
                "println(\"hi\")".to_string()
            )),
            "Runnable { println(\"hi\") }"
        );
    }

    #[test]
    fn to_lambda_used_param() {
        assert_eq!(
            to_lambda(&listener(&["v"], "v.setEnabled(false)")),
            "OnClickListener { v -> v.setEnabled(false) }"
        );
    }

    #[test]
    fn to_lambda_unused_param() {
        assert_eq!(
            to_lambda(&listener(&["v"], "count++")),
            "OnClickListener { count++ }"
        );
    }

    #[test]
    fn to_lambda_skipped_param() {
        assert_eq!(
            to_lambda(&listener(&["a", "b"], "b.hide()")),
            "OnClickListener { _, b -> b.hide() }"
        );
    }

    #[test]
    fn summary_both() {
        assert_eq!(
            summary("OnClickListener { v -> count++ }"),
            "lambda with 1 bound parameter(s)"
        );
        assert_eq!(
            summary("Runnable { count++ }"),
            "lambda with 0 bound parameter(s)"
        );
    }

    #[test]
    fn empty() {
        assert_eq!(parse_anonymous(""), None);
        assert!(!single_method(""));
        assert_eq!(parameter_binding(&[], ""), Vec::<String>::new());
        assert_eq!(
            to_lambda(&("Runnable".to_string(), Vec::new(), String::new())),
            "Runnable { }"
        );
        assert_eq!(summary(""), "lambda with 0 bound parameter(s)");
    }
}
