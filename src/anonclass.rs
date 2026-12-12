//! Convert an anonymous listener to a named class (parity catalog RS-478).
//!
//! The scan is deliberately syntax-light: it finds the first Kotlin
//! `object : Interface { ... }` or Java `new Interface(...) { ... }`, lifts the
//! first overridden method out of it, and records which locals that method
//! captures. Braces and parentheses are matched on a masked copy of the text so
//! punctuation inside strings and comments cannot unbalance the scan.

/// One anonymous class found in the source text.
struct Anonymous {
    /// Byte index of the `object` or `new` keyword.
    start: usize,
    /// Byte index just past the anonymous class's closing brace.
    end: usize,
    /// Text between the anonymous class's braces.
    body_start: usize,
    body_end: usize,
    interface: String,
}

/// One overridden method lifted from an anonymous class.
struct ListenerMethod {
    signature: String,
    body: String,
}

/// Parse the first anonymous listener in `text`.
///
/// Returns `(interface name, overridden method signature, method body)`, e.g.
/// `("OnClickListener", "override fun onClick(v: View)", "count++")`.
/// `None` when there is no anonymous class or it has no method block.
pub fn parse_anonymous(text: &str) -> Option<(String, String, String)> {
    let mask = code_mask(text);
    let anonymous = find_anonymous(text, &mask)?;
    let method = listener_method(text, &mask, anonymous.body_start, anonymous.body_end)?;
    Some((anonymous.interface, method.signature, method.body))
}

/// Locals referenced as whole words in `body`, sorted and without duplicates.
///
/// References in strings and comments do not count: they are not captures the
/// lifted class would need.
pub fn captured(body: &str, locals: &[String]) -> Vec<String> {
    let mask = code_mask(body);
    let bytes = body.as_bytes();
    let mut found = Vec::new();
    for local in locals {
        if local.is_empty() || found.contains(local) {
            continue;
        }
        let needle = local.as_bytes();
        let mut from = 0;
        while let Some(relative) = body[from..].find(local) {
            let at = from + relative;
            let before_ok = at == 0 || !is_ident_byte(bytes[at - 1]);
            let end = at + needle.len();
            let after_ok = end == bytes.len() || !is_ident_byte(bytes[end]);
            let in_code = (at..end).all(|index| mask[index]);
            if before_ok && after_ok && in_code {
                found.push(local.clone());
                break;
            }
            from = at + needle.len();
        }
    }
    found.sort();
    found
}

/// Emit a named class that keeps the listener method and its captures.
///
/// Captures become constructor properties. The source text does not carry
/// their types, so they default to `Int`, the common counter/listener capture.
pub fn named_class(
    class_name: &str,
    interface: &str,
    method: &str,
    body: &str,
    captures: &[String],
) -> String {
    let mut out = String::new();
    out.push_str("class ");
    out.push_str(class_name.trim());
    if !captures.is_empty() {
        out.push('(');
        for (index, capture) in captures.iter().enumerate() {
            if index > 0 {
                out.push_str(", ");
            }
            out.push_str("private val ");
            out.push_str(capture.trim());
            out.push_str(": Int");
        }
        out.push(')');
    }
    let interface = interface.trim();
    if !interface.is_empty() {
        out.push_str(" : ");
        out.push_str(interface);
    }
    out.push_str(" {\n");
    out.push_str("    ");
    out.push_str(method.trim());
    out.push_str(" {\n");
    let body = body.trim();
    if !body.is_empty() {
        out.push_str(&indent(body, 8));
        out.push('\n');
    }
    out.push_str("    }\n}");
    out
}

/// Replace the first anonymous class with a call to the named class.
///
/// Captures are passed positionally: `FooListener(count, label)`. Returns
/// `None` when `text` has no anonymous class to replace.
pub fn replace(text: &str, class_name: &str, captures: &[String]) -> Option<String> {
    let mask = code_mask(text);
    let anonymous = find_anonymous(text, &mask)?;
    let args = captures
        .iter()
        .map(|capture| capture.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    let mut out = String::with_capacity(text.len() + class_name.len() + args.len());
    out.push_str(&text[..anonymous.start]);
    out.push_str(class_name.trim());
    out.push('(');
    out.push_str(&args);
    out.push(')');
    out.push_str(&text[anonymous.end..]);
    Some(out)
}

/// One-line result for a conversion, e.g. `FooListener: 2 captured value(s)`.
pub fn summary(class_name: &str, captures: usize) -> String {
    format!("{class_name}: {captures} captured value(s)")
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
            let mut j = skip_trivia(text, mask, i + word.len());
            if j < bytes.len() && mask[j] && bytes[j] == b':' {
                j = skip_trivia(text, mask, j + 1);
                let (interface, after_type) = kotlin_type(text, mask, j);
                if !interface.is_empty() {
                    if let Some(open) = find_code_byte(text, mask, after_type, b'{', bytes.len()) {
                        if let Some(close) = matching(text, mask, open, b'{', b'}') {
                            return Some(Anonymous {
                                start: i,
                                end: close + 1,
                                body_start: open + 1,
                                body_end: close,
                                interface,
                            });
                        }
                    }
                }
            }
        } else if word == "new" {
            let type_start = skip_trivia(text, mask, i + word.len());
            let (interface, after_type) = java_type(text, mask, type_start);
            if !interface.is_empty() {
                let open_paren = skip_trivia(text, mask, after_type);
                if open_paren < bytes.len()
                    && mask[open_paren]
                    && bytes[open_paren] == b'('
                {
                    if let Some(close_paren) =
                        matching(text, mask, open_paren, b'(', b')')
                    {
                        let mut j = close_paren + 1;
                        while j < bytes.len() {
                            if !mask[j] {
                                j += 1;
                                continue;
                            }
                            match bytes[j] {
                                b'{' => {
                                    if let Some(close) =
                                        matching(text, mask, j, b'{', b'}')
                                    {
                                        return Some(Anonymous {
                                            start: i,
                                            end: close + 1,
                                            body_start: j + 1,
                                            body_end: close,
                                            interface,
                                        });
                                    }
                                    break;
                                }
                                // A plain constructor call has no class body.
                                b';' | b')' | b',' | b'=' => break,
                                _ => j += 1,
                            }
                        }
                    }
                }
            }
        }
        i += word.len();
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

/// Kotlin method starting at `fun`, including modifiers such as `override`.
fn kotlin_method(
    text: &str,
    mask: &[bool],
    fun_at: usize,
    limit: usize,
) -> Option<ListenerMethod> {
    let open = find_code_byte(text, mask, fun_at + 3, b'(', limit)?;
    let close = matching(text, mask, open, b'(', b')')?;
    if close >= limit {
        return None;
    }
    let start = kotlin_decl_start(text, fun_at);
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
                    signature: text[start..i].trim().to_string(),
                    body: text[i + 1..end].trim().to_string(),
                });
            }
            // Expression-bodied overrides keep their expression as the body.
            b'=' => {
                let body_start = i + 1;
                let body_end = text[body_start..limit]
                    .find('\n')
                    .map_or(limit, |line| body_start + line);
                return Some(ListenerMethod {
                    signature: text[start..i].trim().to_string(),
                    body: text[body_start..body_end].trim().to_string(),
                });
            }
            b';' => return None,
            _ => i += 1,
        }
    }
    None
}

/// Walk back over Kotlin modifiers so `override fun` keeps `override`.
fn kotlin_decl_start(text: &str, fun_at: usize) -> usize {
    let bytes = text.as_bytes();
    let mut start = fun_at;
    loop {
        let mut end = start;
        while end > 0 && bytes[end - 1].is_ascii_whitespace() {
            end -= 1;
        }
        if end == 0 {
            return start;
        }
        let mut word_start = end;
        while word_start > 0 && is_ident_byte(bytes[word_start - 1]) {
            word_start -= 1;
        }
        if word_start == end {
            return start;
        }
        let word = &text[word_start..end];
        if is_kotlin_modifier(word) {
            start = word_start;
        } else {
            return start;
        }
    }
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
            b'.' | b'=' | b'(' | b',' | b'!' | b'+' | b'-' | b'*' | b'/' | b'?' | b':' | b'&' | b'|'
        ) {
            return None;
        }
    }
    let close = matching(text, mask, open, b'(', b')')?;
    if close >= body_end {
        return None;
    }
    let mut i = close + 1;
    while i < body_end {
        if !mask[i] {
            i += 1;
            continue;
        }
        match bytes[i] {
            b'{' => {
                let start = java_decl_start(text, body_start, name_start);
                let end = matching(text, mask, i, b'{', b'}')?;
                return Some(ListenerMethod {
                    signature: text[start..i].trim().to_string(),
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

/// Start of a Java declaration: back to the previous member boundary.
fn java_decl_start(text: &str, body_start: usize, name_start: usize) -> usize {
    let bytes = text.as_bytes();
    let mut start = name_start;
    while start > body_start {
        match bytes[start - 1] {
            b'{' | b'}' | b';' => break,
            _ => start -= 1,
        }
    }
    start
}

/// Whether `word` is a Java control keyword rather than a method name.
fn is_control_word(word: &str) -> bool {
    matches!(
        word,
        "if" | "for" | "while" | "switch" | "catch" | "synchronized" | "return" | "new"
    )
}

/// Whether `word` is a Kotlin modifier that belongs to a method signature.
fn is_kotlin_modifier(word: &str) -> bool {
    matches!(
        word,
        "public"
            | "private"
            | "protected"
            | "internal"
            | "override"
            | "open"
            | "final"
            | "abstract"
            | "suspend"
            | "inline"
            | "operator"
            | "infix"
            | "tailrec"
            | "external"
            | "expect"
            | "actual"
    )
}

/// Re-indent `text` by removing its common indentation and adding `spaces`.
fn indent(text: &str, spaces: usize) -> String {
    let lines: Vec<&str> = text.trim().lines().collect();
    let common = lines
        .iter()
        .filter(|line| !line.trim().is_empty())
        .map(|line| line.len() - line.trim_start_matches([' ', '\t']).len())
        .min()
        .unwrap_or(0);
    let pad = " ".repeat(spaces);
    let mut out = String::new();
    for (index, line) in lines.iter().enumerate() {
        if index > 0 {
            out.push('\n');
        }
        if line.trim().is_empty() {
            continue;
        }
        out.push_str(&pad);
        out.push_str(&line[common..]);
    }
    out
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

fn is_ident_start(byte: u8) -> bool {
    byte.is_ascii_alphabetic() || byte == b'_' || byte == b'$'
}

fn is_ident_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'$' || byte >= 0x80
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

    #[test]
    fn parse_kotlin() {
        assert_eq!(
            parse_anonymous(KOTLIN),
            Some((
                "OnClickListener".to_string(),
                "override fun onClick(v: View)".to_string(),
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
                "public void onClick(View v)".to_string(),
                "count++;".to_string()
            ))
        );
    }

    #[test]
    fn no_anonymous_none() {
        assert_eq!(parse_anonymous("val counter = 0"), None);
    }

    #[test]
    fn captured_two() {
        assert_eq!(
            captured("count += step", &strings(&["count", "step", "unused"])),
            strings(&["count", "step"])
        );
    }

    #[test]
    fn captured_none() {
        // `counter` is not the whole word `count`, and the string is not code.
        assert_eq!(
            captured("counter += 1\nprintln(\"count\")", &strings(&["count"])),
            Vec::<String>::new()
        );
    }

    #[test]
    fn named_class_text() {
        assert_eq!(
            named_class(
                "CountListener",
                "OnClickListener",
                "override fun onClick(v: View)",
                "count++",
                &strings(&["count"])
            ),
            "class CountListener(private val count: Int) : OnClickListener {\n    override fun onClick(v: View) {\n        count++\n    }\n}"
        );
    }

    #[test]
    fn replace_expression() {
        assert_eq!(
            replace(KOTLIN, "CountListener", &strings(&["count"])),
            Some("button.setOnClickListener(CountListener(count))".to_string())
        );
    }

    #[test]
    fn replace_missing_none() {
        assert_eq!(replace("val counter = 0", "CountListener", &[]), None);
    }

    #[test]
    fn summary() {
        assert_eq!(
            super::summary("FooListener", 2),
            "FooListener: 2 captured value(s)"
        );
    }

    #[test]
    fn captures_sorted() {
        assert_eq!(
            captured("z + a", &strings(&["z", "a"])),
            strings(&["a", "z"])
        );
    }
}
