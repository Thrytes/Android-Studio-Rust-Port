//! Extract delegate (parity catalog RS-463).
//!
//! Lifts a coherent group of methods out of a class into a delegate class and
//! leaves forwarding methods behind, so every original public call keeps
//! working. Input and output are plain Kotlin source text: the module does not
//! depend on the parser front end, which keeps it usable from a quick fix and
//! verifiable on its own.
//!
//! All structural scans run over a masked copy of the text where comments and
//! string/char literals are blanked out. A brace inside `"{"` therefore cannot
//! unbalance a class body, and `fun` inside a comment is never a method.

/// A method lifted out of a class.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Method {
    /// Declaration without modifiers, e.g. `fun greet(name: String): String`.
    pub signature: String,
    /// Body text: a brace-balanced block, an `= expression`, or empty.
    pub body: String,
}

/// Parse the class-level methods of the first class in `text`.
///
/// Nested declarations (local functions, lambdas, inner classes, companion
/// objects) are skipped by tracking brace depth, so only members of the outer
/// class are returned.
pub fn parse(text: &str) -> Vec<Method> {
    parse_spans(text).into_iter().map(|p| p.method).collect()
}

/// Build a forwarding method that keeps `method`'s signature and calls `field`.
///
/// A method with a return type becomes an expression body. A `Unit` method
/// (return type absent or `Unit`) needs a block instead: there is no useful
/// expression value to return from the forwarding call.
pub fn forwarder(method: &Method, field: &str) -> String {
    let signature = method.signature.trim();
    let name = method_name(signature);
    let args = param_names(signature).join(", ");
    let call = format!("{field}.{name}({args})");
    match return_type(signature).as_deref() {
        None | Some("Unit") => format!("{signature} {{\n    {call}\n}}"),
        Some(_) => format!("{signature} = {call}"),
    }
}

/// Move `selected` methods (indices into [`parse`]'s result) into a delegate.
///
/// Returns `(delegate class source, updated original class, forwarders source)`.
/// `None` when nothing is selected, the text has no class, or every index is
/// stale - an extraction that moves nothing is not a useful edit.
pub fn extract(
    text: &str,
    selected: &[usize],
    delegate_name: &str,
) -> Option<(String, String, String)> {
    if selected.is_empty() {
        return None;
    }
    let (body_start, _) = class_body_range(text)?;

    let parsed = parse_spans(text);
    let mut chosen: Vec<usize> = selected
        .iter()
        .copied()
        .filter(|&index| index < parsed.len())
        .collect();
    chosen.sort_unstable();
    chosen.dedup();
    if chosen.is_empty() {
        return None;
    }
    let moved: Vec<&ParsedMethod> = chosen.iter().map(|&index| &parsed[index]).collect();

    // The moved methods keep their bodies verbatim; only the surrounding
    // indentation changes because the method now sits in its own class.
    let mut delegate = format!("class {delegate_name} {{\n");
    for parsed_method in &moved {
        let base = parsed_method.start - line_start(text, parsed_method.start);
        delegate.push_str(&reindent(&method_text(&parsed_method.method), base, 4));
        delegate.push('\n');
    }
    delegate.push_str("}\n");

    // Forwarders preserve the public surface of the original class.
    let forwarders: Vec<String> = moved
        .iter()
        .map(|parsed_method| forwarder(&parsed_method.method, "delegate"))
        .collect();
    let forwarders_source = format!("{}\n", forwarders.join("\n"));

    // Cut whole lines so removing a method does not leave blank indentation.
    // Removals run from the end so earlier offsets stay valid.
    let mut cuts: Vec<(usize, usize)> = moved
        .iter()
        .map(|parsed_method| line_bounds(text, parsed_method.start, parsed_method.end))
        .collect();
    cuts.sort_unstable();
    let mut updated = text.to_string();
    for &(start, end) in cuts.iter().rev() {
        updated.replace_range(start..end, "");
    }

    let rest = &text[body_start..];
    let mut insertion = String::new();
    if !rest.starts_with('\n') && !rest.starts_with("\r\n") {
        insertion.push('\n');
    }
    insertion.push_str(&format!(
        "    private val delegate = {delegate_name}()\n"
    ));
    if !forwarders.is_empty() {
        insertion.push('\n');
        for forwarder in &forwarders {
            insertion.push_str(&indent_lines(forwarder, 4));
            insertion.push('\n');
        }
    }
    // Do not stack the inserted trailing newline on top of the original blank
    // line that followed the removed methods.
    if insertion.ends_with('\n') && (rest.starts_with('\n') || rest.starts_with("\r\n")) {
        insertion.pop();
    }
    updated.insert_str(body_start, &insertion);

    Some((delegate, updated, forwarders_source))
}

/// One-line description of an extraction result.
pub fn summary(result: &(String, String, String)) -> String {
    let methods = parse(&result.0).len();
    let forwarders = result
        .2
        .lines()
        .filter(|line| line.trim_start().starts_with("fun "))
        .count();
    format!("Delegate: {methods} method(s), {forwarders} forwarder(s)")
}

/// Find calls to any of `method_names`, as `(1-based line, trimmed line)`.
///
/// Declarations (`fun helper(`) are not call sites, and text inside comments or
/// string literals is ignored, so the list is safe to feed to a rename UI.
pub fn call_sites(text: &str, method_names: &[String]) -> Vec<(usize, String)> {
    if method_names.is_empty() {
        return Vec::new();
    }
    let mask = mask_non_code(text);
    let mut sites = Vec::new();
    let mut start = 0;
    for (index, line) in text.lines().enumerate() {
        let end = start + line.len();
        let line_mask = &mask[start..end];
        if method_names
            .iter()
            .any(|name| has_call(line_mask, name.as_str()))
        {
            sites.push((index + 1, line.trim().to_string()));
        }
        start = end;
        // `lines()` drops the terminator; skip it in the original text too,
        // including the `\r` of a Windows line ending.
        while start < text.len()
            && (text.as_bytes()[start] == b'\r' || text.as_bytes()[start] == b'\n')
        {
            start += 1;
        }
    }
    sites
}

/// A parsed method plus the byte span it occupies in the source.
struct ParsedMethod {
    method: Method,
    start: usize,
    end: usize,
}

/// Parse methods together with their spans; `parse` only needs the methods.
fn parse_spans(text: &str) -> Vec<ParsedMethod> {
    let Some((body_start, body_end)) = class_body_range(text) else {
        return Vec::new();
    };
    let mask = mask_non_code(text);
    let mut methods = Vec::new();
    let mut depth = 0usize;
    let mut i = body_start;
    while i < body_end {
        match mask[i] {
            b'{' => {
                depth += 1;
                i += 1;
            }
            b'}' => {
                depth = depth.saturating_sub(1);
                i += 1;
            }
            b'f' if depth == 0 && starts_word(&mask, i, b"fun") => {
                if let Some(parsed) = parse_method_at(text, &mask, i, body_end) {
                    i = parsed.end.max(i + 1);
                    methods.push(parsed);
                } else {
                    i += 1;
                }
            }
            _ => i += 1,
        }
    }
    methods
}

/// Read one method starting at the `fun` keyword.
///
/// The parameter list must start on the same line: that rejects `fun interface`
/// and anonymous `fun(...)` expressions without swallowing a later member.
fn parse_method_at(
    text: &str,
    mask: &[u8],
    start: usize,
    limit: usize,
) -> Option<ParsedMethod> {
    let mut name_start = start + b"fun".len();
    while name_start < limit && (mask[name_start] as char).is_whitespace() {
        name_start += 1;
    }
    if name_start >= limit || mask[name_start] == b'(' {
        return None;
    }
    let search_limit = line_end(text, start).min(limit);
    let open = find_byte(mask, name_start, search_limit, b'(')?;
    let close = matching_delim(mask, open, b'(', b')')?;
    if close > limit {
        return None;
    }

    // Walk past the return type (if any) to the body delimiter. Default
    // parameter values were already skipped with the parameter list.
    let mut i = close;
    while i < limit && mask[i] != b'\n' && mask[i] != b'{' && mask[i] != b'=' {
        i += 1;
    }

    let (signature, body, end) = match mask.get(i).copied() {
        Some(b'{') => {
            let after_body = matching_delim(mask, i, b'{', b'}')?;
            (
                text[start..i].trim_end(),
                text[i..after_body].to_string(),
                after_body,
            )
        }
        Some(b'=') => {
            // An expression body may contain a multi-line lambda, so stop at
            // the first line break that is not inside braces.
            let mut j = i + 1;
            let mut depth = 0i32;
            while j < limit {
                match mask[j] {
                    b'{' => {
                        depth += 1;
                        j += 1;
                    }
                    b'}' if depth > 0 => {
                        depth -= 1;
                        j += 1;
                    }
                    b'}' | b'\n' if depth == 0 => break,
                    _ => j += 1,
                }
            }
            (
                text[start..i].trim_end(),
                text[i..j].trim_end().to_string(),
                j,
            )
        }
        _ => {
            // No body: an abstract/interface declaration ends with the line.
            let end = line_end(text, i).min(limit);
            (text[start..end].trim_end(), String::new(), end)
        }
    };

    Some(ParsedMethod {
        method: Method {
            signature: signature.to_string(),
            body,
        },
        start,
        end,
    })
}

/// Byte range of the first class body in `text`, `(after '{', before '}')`.
///
/// Constructor and supertype argument lists are skipped so the first `{` after
/// `class Foo(...)` is the body and not a lambda default value.
fn class_body_range(text: &str) -> Option<(usize, usize)> {
    let mask = mask_non_code(text);
    let mut i = 0;
    while i < mask.len() {
        if mask[i] == b'c' && starts_word(&mask, i, b"class") {
            let mut from = i + b"class".len();
            loop {
                let brace = find_byte(&mask, from, mask.len(), b'{')?;
                let paren = find_byte(&mask, from, mask.len(), b'(');
                match paren {
                    Some(open) if open < brace => {
                        from = matching_delim(&mask, open, b'(', b')')?;
                    }
                    _ => {
                        let end = matching_delim(&mask, brace, b'{', b'}')?;
                        return Some((brace + 1, end - 1));
                    }
                }
            }
        }
        i += 1;
    }
    None
}

/// Blank out comments and string/char literals, keeping byte offsets intact.
///
/// Structural scans then treat a brace in `"{"` or `// }` as whitespace.
fn mask_non_code(text: &str) -> Vec<u8> {
    let bytes = text.as_bytes();
    let mut mask = bytes.to_vec();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'"' | b'\'' => match quoted_end(bytes, i) {
                Some(end) => {
                    mask[i..end].fill(b' ');
                    i = end;
                }
                None => break,
            },
            b'/' if bytes.get(i + 1) == Some(&b'/') => {
                let end = bytes[i..]
                    .iter()
                    .position(|&byte| byte == b'\n')
                    .map(|offset| i + offset)
                    .unwrap_or(bytes.len());
                mask[i..end].fill(b' ');
                i = end;
            }
            b'/' if bytes.get(i + 1) == Some(&b'*') => {
                let end = block_comment_end(bytes, i).unwrap_or(bytes.len());
                mask[i..end].fill(b' ');
                i = end;
            }
            _ => i += 1,
        }
    }
    mask
}

/// Byte index just past the literal starting at `start`, or `None` if unclosed.
fn quoted_end(bytes: &[u8], start: usize) -> Option<usize> {
    let quote = bytes[start];
    // Kotlin raw strings are triple quoted and do not process escapes.
    if quote == b'"'
        && bytes.get(start + 1) == Some(&b'"')
        && bytes.get(start + 2) == Some(&b'"')
    {
        let mut i = start + 3;
        while i + 2 < bytes.len() {
            if bytes[i] == b'"' && bytes[i + 1] == b'"' && bytes[i + 2] == b'"' {
                return Some(i + 3);
            }
            i += 1;
        }
        return None;
    }
    let mut i = start + 1;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 2,
            byte if byte == quote => return Some(i + 1),
            _ => i += 1,
        }
    }
    None
}

/// Byte index just past a (possibly nested) block comment.
fn block_comment_end(bytes: &[u8], start: usize) -> Option<usize> {
    let mut depth = 0usize;
    let mut i = start;
    while i + 1 < bytes.len() {
        if bytes[i] == b'/' && bytes[i + 1] == b'*' {
            depth += 1;
            i += 2;
        } else if bytes[i] == b'*' && bytes[i + 1] == b'/' {
            depth -= 1;
            i += 2;
            if depth == 0 {
                return Some(i);
            }
        } else {
            i += 1;
        }
    }
    None
}

/// First occurrence of `needle` in `haystack[from..limit]`.
fn find_byte(haystack: &[u8], from: usize, limit: usize, needle: u8) -> Option<usize> {
    (from..limit).find(|&i| haystack[i] == needle)
}

/// First occurrence of `needle` in `haystack`.
fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() {
        return Some(0);
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

/// Whether `word` starts at `at` as a whole identifier.
fn starts_word(haystack: &[u8], at: usize, word: &[u8]) -> bool {
    if at + word.len() > haystack.len() || &haystack[at..at + word.len()] != word {
        return false;
    }
    let before = at == 0 || !is_ident(haystack[at - 1]);
    let after = at + word.len();
    let after = after == haystack.len() || !is_ident(haystack[after]);
    before && after
}

/// Characters that may appear in a Kotlin identifier.
fn is_ident(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'$'
}

/// Index just past the delimiter matching the one at `open`.
fn matching_delim(mask: &[u8], open: usize, open_byte: u8, close_byte: u8) -> Option<usize> {
    let mut depth = 0usize;
    let mut i = open;
    while i < mask.len() {
        if mask[i] == open_byte {
            depth += 1;
        } else if mask[i] == close_byte {
            depth -= 1;
            if depth == 0 {
                return Some(i + 1);
            }
        }
        i += 1;
    }
    None
}

/// Index of the `)` matching the `(` at `open` inside a signature string.
fn matching_paren(text: &str, open: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut depth = 0usize;
    let mut i = open;
    while i < bytes.len() {
        match bytes[i] {
            b'(' => {
                depth += 1;
                i += 1;
            }
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
                i += 1;
            }
            b'"' | b'\'' => i = quoted_end(bytes, i)?,
            _ => i += 1,
        }
    }
    None
}

/// Method name from a signature, ignoring generics and a receiver type.
fn method_name(signature: &str) -> String {
    let Some(open) = signature.find('(') else {
        return String::new();
    };
    let head = strip_generics(&signature[..open]);
    head.rsplit('.')
        .next()
        .unwrap_or("")
        .split_whitespace()
        .last()
        .unwrap_or("")
        .to_string()
}

/// Drop `<...>` groups, keeping the text around them.
fn strip_generics(text: &str) -> String {
    let mut out = String::new();
    let mut depth = 0usize;
    for ch in text.chars() {
        match ch {
            '<' => depth += 1,
            '>' if depth > 0 => depth -= 1,
            _ if depth == 0 => out.push(ch),
            _ => {}
        }
    }
    out
}

/// Parameter declaration text between the outer parentheses.
fn params_text(signature: &str) -> &str {
    let Some(open) = signature.find('(') else {
        return "";
    };
    let close = matching_paren(signature, open).unwrap_or(signature.len());
    signature[open + 1..close].trim()
}

/// Parameter names in declaration order, for building the forwarding call.
fn param_names(signature: &str) -> Vec<String> {
    split_top_level(params_text(signature), ',')
        .into_iter()
        .filter_map(|param| param_name(&param))
        .collect()
}

/// Name of one parameter, dropping annotations, modifiers and defaults.
fn param_name(param: &str) -> Option<String> {
    // The name is the last identifier before the type colon; `vararg` and
    // annotations may sit in front of it, a default value behind it.
    let head = param.split(|ch| ch == ':' || ch == '=').next()?.trim();
    let name = head.split_whitespace().last()?;
    if name.is_empty() {
        None
    } else {
        Some(name.to_string())
    }
}

/// Explicit return type, or `None` for a `Unit` method.
fn return_type(signature: &str) -> Option<String> {
    let open = signature.find('(')?;
    let close = matching_paren(signature, open)?;
    let rest = signature[close + 1..].trim();
    let rest = rest.strip_prefix(':')?.trim();
    // A `where` clause is not part of the type.
    let ty = rest.split(" where ").next().unwrap_or(rest).trim();
    if ty.is_empty() {
        None
    } else {
        Some(ty.to_string())
    }
}

/// Split on `separator` only outside brackets, generics and literals.
fn split_top_level(text: &str, separator: char) -> Vec<String> {
    let bytes = text.as_bytes();
    let mut parts = Vec::new();
    let mut start = 0;
    let mut depth = 0i32;
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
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
            b'"' | b'\'' => {
                i = match quoted_end(bytes, i) {
                    Some(end) => end,
                    None => bytes.len(),
                }
            }
            byte if depth <= 0 && byte == separator as u8 => {
                parts.push(text[start..i].to_string());
                start = i + 1;
                i += 1;
            }
            _ => i += 1,
        }
    }
    parts.push(text[start..].to_string());
    parts
}

/// Signature plus body, ready to be placed in a class.
fn method_text(method: &Method) -> String {
    if method.body.is_empty() {
        method.signature.clone()
    } else {
        format!("{} {}", method.signature, method.body)
    }
}

/// Start of the line containing `index`.
fn line_start(text: &str, index: usize) -> usize {
    text[..index].rfind('\n').map(|pos| pos + 1).unwrap_or(0)
}

/// End of the line containing `from`, excluding `\r`/`\n`.
fn line_end(text: &str, from: usize) -> usize {
    match text[from..].find('\n') {
        Some(offset) => {
            let mut end = from + offset;
            if end > from && text.as_bytes()[end - 1] == b'\r' {
                end -= 1;
            }
            end
        }
        None => text.len(),
    }
}

/// Expand a method span to whole lines when it owns them.
///
/// A method sharing a line with `class Foo {` must not take the class line with
/// it, hence the whitespace checks.
fn line_bounds(text: &str, start: usize, end: usize) -> (usize, usize) {
    let start_of_line = line_start(text, start);
    let start = if text[start_of_line..start].trim().is_empty() {
        start_of_line
    } else {
        start
    };
    let bytes = text.as_bytes();
    let mut after = end;
    while after < text.len() && matches!(bytes[after], b' ' | b'\t' | b'\r') {
        after += 1;
    }
    let end = if after < text.len() && bytes[after] == b'\n' {
        after + 1
    } else {
        end
    };
    (start, end)
}

/// Move every line from `from`-space indentation to `to`-space indentation.
fn reindent(text: &str, from: usize, to: usize) -> String {
    let pad = " ".repeat(to);
    text.lines()
        .map(|line| {
            let stripped = strip_indent(line, from);
            if stripped.is_empty() {
                String::new()
            } else {
                format!("{pad}{stripped}")
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Remove at most `width` leading spaces.
fn strip_indent(line: &str, width: usize) -> &str {
    let mut remaining = width;
    for (index, ch) in line.char_indices() {
        if remaining == 0 {
            return &line[index..];
        }
        if ch != ' ' {
            return &line[index..];
        }
        remaining -= 1;
    }
    ""
}

/// Prefix every non-empty line with `width` spaces.
fn indent_lines(text: &str, width: usize) -> String {
    let pad = " ".repeat(width);
    text.lines()
        .map(|line| {
            if line.is_empty() {
                String::new()
            } else {
                format!("{pad}{line}")
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Whether a line contains a call to `name` (and not just its declaration).
fn has_call(line_mask: &[u8], name: &str) -> bool {
    let needle = format!("{name}(");
    let needle = needle.as_bytes();
    let mut from = 0;
    while let Some(offset) = find_subslice(&line_mask[from..], needle) {
        let at = from + offset;
        if !is_declaration(line_mask, at) {
            return true;
        }
        from = at + needle.len();
    }
    false
}

/// Whether `name(` at `at` is the declaration `fun name(`.
fn is_declaration(line: &[u8], at: usize) -> bool {
    let mut end = at;
    while end > 0 && (line[end - 1] as char).is_whitespace() {
        end -= 1;
    }
    // A generic parameter list can sit between `fun` and the name.
    if end > 0 && line[end - 1] == b'>' {
        let mut depth = 1usize;
        let mut i = end - 1;
        while i > 0 {
            i -= 1;
            match line[i] {
                b'>' => depth += 1,
                b'<' => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                _ => {}
            }
        }
        end = i;
        while end > 0 && (line[end - 1] as char).is_whitespace() {
            end -= 1;
        }
    }
    let prefix = &line[..end];
    if !prefix.ends_with(b"fun") {
        return false;
    }
    let before = prefix.len() - b"fun".len();
    before == 0 || !is_ident(prefix[before - 1])
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "class Greeter {\n    fun greet(name: String): String {\n        return \"Hello, \" + name\n    }\n\n    fun shout(name: String) {\n        println(name.uppercase())\n    }\n}\n";

    fn method(signature: &str) -> Method {
        Method {
            signature: signature.to_string(),
            body: "{}".to_string(),
        }
    }

    #[test]
    fn parse_reads_two_class_level_methods() {
        let methods = parse(SAMPLE);
        assert_eq!(methods.len(), 2);
        assert_eq!(methods[0].signature, "fun greet(name: String): String");
        assert_eq!(methods[1].signature, "fun shout(name: String)");
        assert!(methods[0].body.starts_with('{'));
        assert!(methods[0].body.ends_with('}'));
        assert!(methods[1].body.contains("println"));
    }

    #[test]
    fn params_are_extracted_for_the_forwarding_call() {
        let forward = forwarder(
            &method("fun greet(name: String, times: Int = 1): String"),
            "delegate",
        );
        assert_eq!(
            forward,
            "fun greet(name: String, times: Int = 1): String = delegate.greet(name, times)"
        );
    }

    #[test]
    fn forwarder_keeps_the_return_type() {
        let forward = forwarder(&method("fun size(): Int"), "delegate");
        assert_eq!(forward, "fun size(): Int = delegate.size()");
    }

    #[test]
    fn forwarder_for_unit_uses_a_block() {
        let forward = forwarder(&method("fun log(message: String)"), "delegate");
        assert_eq!(
            forward,
            "fun log(message: String) {\n    delegate.log(message)\n}"
        );
    }

    #[test]
    fn extract_moves_methods_and_forwards_them() {
        let (delegate, original, forwarders) =
            extract(SAMPLE, &[0], "GreeterDelegate").expect("extraction should succeed");
        assert!(delegate.starts_with("class GreeterDelegate {"));
        assert!(delegate.contains("    fun greet(name: String): String {"));
        assert!(!delegate.contains("shout"));
        assert!(original.contains("private val delegate = GreeterDelegate()"));
        assert!(original.contains("fun greet(name: String): String = delegate.greet(name)"));
        assert!(original.contains("fun shout(name: String) {"));
        assert!(!original.contains("return \"Hello, \""));
        assert!(forwarders.contains("delegate.greet(name)"));
    }

    #[test]
    fn extract_returns_none_for_an_empty_selection() {
        assert!(extract(SAMPLE, &[], "GreeterDelegate").is_none());
        assert!(extract("no class here", &[0], "GreeterDelegate").is_none());
    }

    #[test]
    fn summary_counts_delegate_methods_and_forwarders() {
        let result = extract(SAMPLE, &[0, 1], "GreeterDelegate").expect("extraction should succeed");
        assert_eq!(summary(&result), "Delegate: 2 method(s), 2 forwarder(s)");
    }

    #[test]
    fn call_sites_lists_calls_with_one_based_lines() {
        let text = "class A {\n    fun run() {\n        helper(1)\n        val x = helper(2)\n    }\n\n    fun helper(n: Int) {}\n}\n";
        let sites = call_sites(text, &["helper".to_string()]);
        assert_eq!(
            sites,
            vec![
                (3, "helper(1)".to_string()),
                (4, "val x = helper(2)".to_string()),
            ]
        );
    }
}
