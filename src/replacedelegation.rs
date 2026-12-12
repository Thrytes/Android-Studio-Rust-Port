//! Replace inheritance with delegation (parity catalog RS-476).
//!
//! A child class that inherits from a parent is rewritten to hold a
//! `private val parent = Parent()` field instead. Overridden methods whose
//! body is byte-for-byte (modulo whitespace) the same as the parent's become
//! forwarding methods; overrides that really change behavior keep their body,
//! because delegation must not silently change what callers observe.
//!
//! Input is plain Kotlin or Java source text. Structural scans run over a
//! masked copy where comments and string/char literals are blanked, so a brace
//! inside `"{"` cannot unbalance a class body and `fun` inside a comment is
//! never a method.

/// One method found in a class body.
#[derive(Clone, Debug, PartialEq, Eq)]
struct MethodSpan {
    /// Declared name, e.g. `greet`.
    name: String,
    /// Declaration without the body, e.g. `fun greet(): String`.
    signature: String,
    /// Body text: a brace block, `= expression`, or empty for abstract members.
    body: String,
    /// Start of the declaration, including preceding annotation lines.
    start: usize,
    /// End of the declaration (after the body or `;`).
    end: usize,
    /// Leading whitespace of the declaration line.
    indent: String,
}

/// Parsed class header: names, superclass clause span and body braces.
struct ClassHeader {
    child: String,
    parent: Option<String>,
    /// Start of the superclass clause (`:` in Kotlin, `extends` in Java).
    super_start: Option<usize>,
    /// End of the superclass clause (before `{` or the end of the line).
    super_end: Option<usize>,
    /// Kotlin-style `: Parent()` header (as opposed to Java `extends`).
    kotlin: bool,
    body_open: Option<usize>,
    body_close: Option<usize>,
    /// End of the class declaration when it has no body.
    decl_end: usize,
}

/// Parse the child class, its parent class and the child's method names.
///
/// The method list is every method declared in the child body, in source
/// order: without the parent text a method cannot yet be proven to override
/// anything, so these are the override candidates that
/// [`unchanged_overrides`] later narrows by body matching. `None` when the
/// text has no class or the class has no superclass.
pub fn parse(text: &str) -> Option<(String, String, Vec<String>)> {
    let masked = mask(text);
    let header = class_header(text, &masked)?;
    let parent = header.parent.clone()?;
    let names = match (header.body_open, header.body_close) {
        (Some(open), Some(close)) => parse_methods(text, &masked, open, close, &header.child)
            .into_iter()
            .map(|method| method.name)
            .collect(),
        _ => Vec::new(),
    };
    Some((header.child, parent, names))
}

/// Replace the superclass with a `private val parent = Parent()` field.
///
/// Without parent text nothing can be proven unchanged, so no forwarders are
/// added; use [`convert_with`] to also delegate matching overrides.
pub fn convert(text: &str) -> Option<String> {
    convert_with(text, "")
}

/// Replace inheritance with delegation, forwarding unchanged overrides.
///
/// Returns `None` when `text` has no class or no superclass. Overrides whose
/// body matches the parent's are replaced by
/// `override fun x(): T = parent.x()`; overrides with a different body stay
/// untouched.
pub fn convert_with(text: &str, parent_text: &str) -> Option<String> {
    let masked = mask(text);
    let header = class_header(text, &masked)?;
    let parent = header.parent.clone()?;
    let unchanged = unchanged_overrides(text, parent_text);
    let methods = match (header.body_open, header.body_close) {
        (Some(open), Some(close)) => parse_methods(text, &masked, open, close, &header.child),
        _ => Vec::new(),
    };

    let mut edits: Vec<(usize, usize, String)> = Vec::new();
    if let Some(edit) = superclass_edit(text, &masked, &header, &parent) {
        edits.push(edit);
    }

    match header.body_open {
        Some(open) => {
            let indent = body_indent(text, open, header.body_close.unwrap_or(open));
            // Keep the existing newline after `{`; only add one when the body
            // starts on the same line as the brace.
            let insertion = if text[open + 1..].starts_with('\n')
                || text[open + 1..].starts_with("\r\n")
            {
                format!("\n{indent}private val parent = {parent}()")
            } else {
                format!("\n{indent}private val parent = {parent}()\n")
            };
            edits.push((open + 1, open + 1, insertion));
        }
        None => {
            let at = header.decl_end;
            edits.push((
                at,
                at,
                format!(" {{\n    private val parent = {parent}()\n}}"),
            ));
        }
    }

    for method in &methods {
        // An empty body is abstract: there is nothing to delegate, and the
        // parent may be abstract too.
        if method.body.is_empty() || !unchanged.contains(&method.name) {
            continue;
        }
        let line = forwarders(std::slice::from_ref(&method.signature), "parent");
        edits.push((
            method.start,
            method.end,
            format!("{}{}", method.indent, line),
        ));
    }

    Some(apply_edits(text, edits))
}

/// Method names whose body text matches the parent's method of the same name.
///
/// Names keep the child's declaration order and are deduplicated. An abstract
/// child method (empty body) never matches: forwarding it would turn an
/// abstract override into a call to an abstract parent method.
pub fn unchanged_overrides(child_text: &str, parent_text: &str) -> Vec<String> {
    let child = method_spans(child_text);
    let parent = method_spans(parent_text);
    let mut out: Vec<String> = Vec::new();
    for method in &child {
        if method.body.is_empty() || out.contains(&method.name) {
            continue;
        }
        let body = squeeze(&method.body);
        let matches = parent
            .iter()
            .filter(|other| other.name == method.name && !other.body.is_empty())
            .any(|other| squeeze(&other.body) == body);
        if matches {
            out.push(method.name.clone());
        }
    }
    out
}

/// Build `override fun x(): T = field.x()` lines, one per method.
///
/// Entries may be bare names (`greet`), signatures (`greet(): String`) or full
/// declarations (`fun greet(): String`); the return type is kept from the
/// signature so the forwarder matches the child's public surface.
pub fn forwarders(methods: &[String], field: &str) -> String {
    methods
        .iter()
        .filter_map(|method| forwarder_line(method, field))
        .collect::<Vec<_>>()
        .join("\n")
}

/// True when every method name is still present in `text` as a whole word.
///
/// Callers of the original class keep working only if the delegated methods
/// still exist under their old names.
pub fn callers_ok(text: &str, method_names: &[String]) -> bool {
    method_names.iter().all(|name| contains_word(text, name))
}

/// Human-readable conversion summary, e.g. `3 method(s) delegated`.
pub fn summary(forwarded: usize) -> String {
    format!("{forwarded} method(s) delegated")
}

// ---------------------------------------------------------------------------
// Masking
// ---------------------------------------------------------------------------

/// Blank comments and string/char literals, keeping byte offsets intact.
fn mask(text: &str) -> String {
    let bytes = text.as_bytes();
    let len = bytes.len();
    let mut out = bytes.to_vec();
    let mut i = 0;
    while i < len {
        match bytes[i] {
            b'/' if i + 1 < len && bytes[i + 1] == b'/' => {
                while i < len && bytes[i] != b'\n' {
                    out[i] = b' ';
                    i += 1;
                }
            }
            b'/' if i + 1 < len && bytes[i + 1] == b'*' => {
                out[i] = b' ';
                out[i + 1] = b' ';
                i += 2;
                while i < len {
                    if bytes[i] == b'*' && i + 1 < len && bytes[i + 1] == b'/' {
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
            b'"' => i = mask_string(bytes, &mut out, i),
            b'\'' => i = mask_char(bytes, &mut out, i),
            _ => i += 1,
        }
    }
    String::from_utf8(out).expect("masking only replaces bytes with spaces")
}

/// Mask a `"..."` or Kotlin `"""..."""` literal starting at `i`; returns the
/// index after the closing delimiter.
fn mask_string(bytes: &[u8], out: &mut [u8], mut i: usize) -> usize {
    let len = bytes.len();
    if i + 2 < len && bytes[i + 1] == b'"' && bytes[i + 2] == b'"' {
        out[i] = b' ';
        out[i + 1] = b' ';
        out[i + 2] = b' ';
        i += 3;
        while i < len {
            if i + 2 < len && bytes[i] == b'"' && bytes[i + 1] == b'"' && bytes[i + 2] == b'"' {
                out[i] = b' ';
                out[i + 1] = b' ';
                out[i + 2] = b' ';
                return i + 3;
            }
            if bytes[i] != b'\n' {
                out[i] = b' ';
            }
            i += 1;
        }
        return len;
    }
    out[i] = b' ';
    i += 1;
    while i < len {
        if bytes[i] == b'\\' {
            out[i] = b' ';
            i += 1;
            if i < len {
                if bytes[i] != b'\n' {
                    out[i] = b' ';
                }
                i += 1;
            }
        } else if bytes[i] == b'"' {
            out[i] = b' ';
            return i + 1;
        } else {
            if bytes[i] != b'\n' {
                out[i] = b' ';
            }
            i += 1;
        }
    }
    len
}

/// Mask a `'...'` char literal starting at `i`.
fn mask_char(bytes: &[u8], out: &mut [u8], mut i: usize) -> usize {
    let len = bytes.len();
    out[i] = b' ';
    i += 1;
    while i < len {
        if bytes[i] == b'\\' {
            out[i] = b' ';
            i += 1;
            if i < len {
                out[i] = b' ';
                i += 1;
            }
        } else if bytes[i] == b'\'' {
            out[i] = b' ';
            return i + 1;
        } else {
            if bytes[i] != b'\n' {
                out[i] = b' ';
            }
            i += 1;
        }
    }
    len
}

// ---------------------------------------------------------------------------
// Byte-level helpers
// ---------------------------------------------------------------------------

fn is_ident_start(byte: u8) -> bool {
    byte.is_ascii_alphabetic() || byte == b'_' || byte == b'$'
}

fn is_ident_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'$'
}

fn skip_ws(bytes: &[u8], i: usize) -> usize {
    skip_ws_until(bytes, i, bytes.len())
}

fn skip_ws_until(bytes: &[u8], mut i: usize, end: usize) -> usize {
    while i < end && (bytes[i] as char).is_whitespace() {
        i += 1;
    }
    i
}

fn word_at(bytes: &[u8], i: usize, word: &str) -> bool {
    let wanted = word.as_bytes();
    i + wanted.len() <= bytes.len()
        && &bytes[i..i + wanted.len()] == wanted
        && (i + wanted.len() == bytes.len() || !is_ident_byte(bytes[i + wanted.len()]))
}

fn ident_at(bytes: &[u8], i: usize) -> Option<(usize, usize)> {
    if i >= bytes.len() || !is_ident_start(bytes[i]) {
        return None;
    }
    let mut end = i;
    while end < bytes.len() && is_ident_byte(bytes[end]) {
        end += 1;
    }
    Some((i, end))
}

/// Skip an `o...c` pair and return the index after the closing byte.
fn skip_balanced(bytes: &[u8], open: usize, o: u8, c: u8) -> Option<usize> {
    skip_balanced_until(bytes, open, o, c, bytes.len())
}

fn skip_balanced_until(
    bytes: &[u8],
    open: usize,
    o: u8,
    c: u8,
    limit: usize,
) -> Option<usize> {
    let mut depth = 0i32;
    let mut i = open;
    while i < limit {
        if bytes[i] == o {
            depth += 1;
        } else if bytes[i] == c {
            depth -= 1;
            if depth == 0 {
                return Some(i + 1);
            }
        }
        i += 1;
    }
    None
}

/// Skip `<...>`, ignoring the `>` of a `->` function type.
fn skip_angle(bytes: &[u8], open: usize) -> Option<usize> {
    skip_angle_until(bytes, open, bytes.len())
}

fn skip_angle_until(bytes: &[u8], open: usize, limit: usize) -> Option<usize> {
    let mut depth = 0i32;
    let mut i = open;
    while i < limit {
        match bytes[i] {
            b'<' => depth += 1,
            b'>' if i == 0 || bytes[i - 1] != b'-' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i + 1);
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

/// Index of the `}` matching the `{` at `open`.
fn matching_brace(masked: &str, open: usize) -> Option<usize> {
    let bytes = masked.as_bytes();
    let mut depth = 0i32;
    let mut i = open;
    while i < bytes.len() {
        match bytes[i] {
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

fn line_start(text: &str, pos: usize) -> usize {
    text[..pos.min(text.len())]
        .rfind('\n')
        .map(|newline| newline + 1)
        .unwrap_or(0)
}

fn line_end(text: &str, pos: usize) -> usize {
    let pos = pos.min(text.len());
    let mut end = text[pos..]
        .find('\n')
        .map(|offset| pos + offset)
        .unwrap_or(text.len());
    if end > pos && text.as_bytes()[end - 1] == b'\r' {
        end -= 1;
    }
    end
}

fn leading_ws(line: &str) -> String {
    line.chars()
        .take_while(|c| *c == ' ' || *c == '\t')
        .collect()
}

/// Collapse whitespace so formatting differences do not hide equal bodies.
fn squeeze(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn trim_range(bytes: &[u8], mut start: usize, mut end: usize) -> (usize, usize) {
    while start < end && (bytes[start] as char).is_whitespace() {
        start += 1;
    }
    while end > start && (bytes[end - 1] as char).is_whitespace() {
        end -= 1;
    }
    (start, end)
}

fn trim_end_ws(bytes: &[u8], start: usize, mut end: usize) -> usize {
    while end > start && (bytes[end - 1] as char).is_whitespace() {
        end -= 1;
    }
    end
}

fn extend_ws(bytes: &[u8], from: usize, limit: usize) -> usize {
    let mut i = from;
    while i < limit && (bytes[i] == b' ' || bytes[i] == b'\t') {
        i += 1;
    }
    i
}

fn apply_edits(text: &str, mut edits: Vec<(usize, usize, String)>) -> String {
    // Back to front so earlier offsets stay valid.
    edits.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)));
    let mut out = text.to_string();
    for (start, end, replacement) in edits {
        out.replace_range(start..end, &replacement);
    }
    out
}

// ---------------------------------------------------------------------------
// Class header
// ---------------------------------------------------------------------------

fn class_header(text: &str, masked: &str) -> Option<ClassHeader> {
    let bytes = masked.as_bytes();
    let len = bytes.len();
    let mut i = 0;
    let mut after_class = None;
    while i < len {
        if is_ident_start(bytes[i]) {
            let start = i;
            while i < len && is_ident_byte(bytes[i]) {
                i += 1;
            }
            // `Foo.class` and `::class` mention the keyword without declaring
            // a class.
            if &masked[start..i] == "class"
                && !(start > 0 && matches!(bytes[start - 1], b'.' | b':'))
            {
                after_class = Some(i);
                break;
            }
        } else {
            i += 1;
        }
    }

    let mut j = skip_ws(bytes, after_class?);
    let (name_start, name_end) = ident_at(bytes, j)?;
    let child = text[name_start..name_end].to_string();
    j = name_end;
    // Type parameters and a Kotlin primary constructor sit between the name
    // and the superclass clause.
    loop {
        let k = skip_ws(bytes, j);
        if k < len && bytes[k] == b'<' {
            j = skip_angle(bytes, k)?;
        } else if k < len && bytes[k] == b'(' {
            j = skip_balanced(bytes, k, b'(', b')')?;
        } else {
            j = k;
            break;
        }
    }

    let mut header = ClassHeader {
        child,
        parent: None,
        super_start: None,
        super_end: None,
        kotlin: true,
        body_open: None,
        body_close: None,
        decl_end: line_end(text, name_end),
    };

    if j < len && bytes[j] == b':' {
        let list_start = j + 1;
        let mut k = list_start;
        while k < len && bytes[k] != b'{' && bytes[k] != b'\n' && bytes[k] != b'\r' {
            k += 1;
        }
        let list_end = k;
        header.parent = supertype_name(masked, list_start, list_end);
        header.super_start = Some(j);
        header.super_end = Some(list_end);
        header.decl_end = line_end(text, list_end);
        if let Some(open) = next_body_brace(bytes, list_end) {
            header.body_open = Some(open);
            header.body_close = matching_brace(masked, open);
        }
    } else if word_at(bytes, j, "extends") {
        header.kotlin = false;
        let clause_start = j + "extends".len();
        let mut k = clause_start;
        while k < len
            && bytes[k] != b'{'
            && bytes[k] != b'\n'
            && bytes[k] != b'\r'
            && !word_at(bytes, k, "implements")
        {
            k += 1;
        }
        header.parent = supertype_name(masked, clause_start, k);
        header.super_start = Some(j);
        header.super_end = Some(k);
        header.decl_end = line_end(text, k);
        if let Some(open) = bytes[k..].iter().position(|&b| b == b'{').map(|p| k + p) {
            header.body_open = Some(open);
            header.body_close = matching_brace(masked, open);
        }
    } else if word_at(bytes, j, "implements") {
        header.kotlin = false;
        if let Some(open) = bytes[j..].iter().position(|&b| b == b'{').map(|p| j + p) {
            header.body_open = Some(open);
            header.body_close = matching_brace(masked, open);
        }
    } else if j < len && bytes[j] == b'{' {
        header.body_open = Some(j);
        header.body_close = matching_brace(masked, j);
    }
    Some(header)
}

/// The next non-whitespace byte is a `{`: the class body starts there.
fn next_body_brace(bytes: &[u8], pos: usize) -> Option<usize> {
    let mut i = pos;
    while i < bytes.len() && (bytes[i] as char).is_whitespace() {
        i += 1;
    }
    if i < bytes.len() && bytes[i] == b'{' {
        Some(i)
    } else {
        None
    }
}

/// First type name of a supertype entry, skipping annotations and generics.
fn supertype_name(masked: &str, start: usize, end: usize) -> Option<String> {
    let bytes = masked.as_bytes();
    let mut i = start;
    loop {
        i = skip_ws_until(bytes, i, end);
        if i < end && bytes[i] == b'@' {
            i += 1;
            while i < end && (is_ident_byte(bytes[i]) || bytes[i] == b'.') {
                i += 1;
            }
            if i < end && bytes[i] == b'(' {
                i = skip_balanced_until(bytes, i, b'(', b')', end).unwrap_or(end);
            }
            continue;
        }
        break;
    }
    let (first, mut tail) = ident_at(bytes, i)?;
    if tail > end {
        return None;
    }
    let mut name = masked[first..tail].to_string();
    loop {
        let k = skip_ws_until(bytes, tail, end);
        if k < end && bytes[k] == b'<' {
            tail = skip_angle_until(bytes, k, end).unwrap_or(end);
        } else if k < end && bytes[k] == b'.' {
            let (segment, segment_end) = ident_at(bytes, skip_ws_until(bytes, k + 1, end))?;
            name = masked[segment..segment_end].to_string();
            tail = segment_end;
        } else {
            break;
        }
    }
    Some(name)
}

// ---------------------------------------------------------------------------
// Methods
// ---------------------------------------------------------------------------

fn method_spans(text: &str) -> Vec<MethodSpan> {
    let masked = mask(text);
    let Some(header) = class_header(text, &masked) else {
        return Vec::new();
    };
    match (header.body_open, header.body_close) {
        (Some(open), Some(close)) => parse_methods(text, &masked, open, close, &header.child),
        _ => Vec::new(),
    }
}

/// Collect class-level methods; nested bodies are skipped by brace depth.
fn parse_methods(
    text: &str,
    masked: &str,
    open: usize,
    close: usize,
    child: &str,
) -> Vec<MethodSpan> {
    let bytes = masked.as_bytes();
    // A `fun` at class level means Kotlin; otherwise treat the body as Java.
    // Mixing the two grammars would make `foo()` in a property initializer
    // look like a Java method.
    let kotlin = has_fun_at_top(bytes, open, close);
    let mut methods = Vec::new();
    let mut i = open + 1;
    let mut depth = 0i32;
    while i < close {
        match bytes[i] {
            b'{' => {
                depth += 1;
                i += 1;
            }
            b'}' => {
                depth -= 1;
                i += 1;
            }
            _ if depth == 0 => {
                if kotlin && word_at(bytes, i, "fun") {
                    if let Some(method) = kotlin_method(text, masked, i, close) {
                        i = method.end.max(i + 1);
                        methods.push(method);
                        continue;
                    }
                }
                if !kotlin && bytes[i] == b'(' {
                    if let Some(method) = java_method(text, masked, i, close, child) {
                        i = method.end.max(i + 1);
                        methods.push(method);
                        continue;
                    }
                }
                i += 1;
            }
            _ => i += 1,
        }
    }
    methods
}

fn has_fun_at_top(bytes: &[u8], open: usize, close: usize) -> bool {
    let mut depth = 0i32;
    let mut i = open + 1;
    while i < close {
        match bytes[i] {
            b'{' => depth += 1,
            b'}' => depth -= 1,
            _ if depth == 0 && word_at(bytes, i, "fun") => return true,
            _ => {}
        }
        i += 1;
    }
    false
}

fn kotlin_method(
    text: &str,
    masked: &str,
    fun_pos: usize,
    limit: usize,
) -> Option<MethodSpan> {
    let bytes = masked.as_bytes();
    let mut j = skip_ws_until(bytes, fun_pos + 3, limit);
    if j < limit && bytes[j] == b'<' {
        j = skip_angle(bytes, j)?;
    }
    j = skip_ws_until(bytes, j, limit);
    let (name_start, name_end) = ident_at(bytes, j)?;
    if name_end > limit {
        return None;
    }
    let name = masked[name_start..name_end].to_string();
    j = skip_ws_until(bytes, name_end, limit);
    if j >= limit || bytes[j] != b'(' {
        return None;
    }
    let params_end = skip_balanced(bytes, j, b'(', b')')?;

    let mut sig_end = params_end;
    let k = skip_ws_until(bytes, params_end, limit);
    if k < limit && bytes[k] == b':' {
        let mut r = k + 1;
        let mut depth = 0i32;
        while r < limit {
            match bytes[r] {
                b'(' | b'[' | b'<' => depth += 1,
                b')' | b']' | b'>' => {
                    if depth > 0 {
                        depth -= 1;
                    }
                }
                b'{' | b'=' | b'\n' | b'\r' if depth == 0 => break,
                _ => {}
            }
            r += 1;
        }
        sig_end = r;
    }

    // A block body may sit on the next line, but only `{` is allowed there:
    // anything else starts the next declaration.
    let mut body_at = sig_end;
    while body_at < limit && (bytes[body_at] == b' ' || bytes[body_at] == b'\t') {
        body_at += 1;
    }
    if body_at < limit && (bytes[body_at] == b'\n' || bytes[body_at] == b'\r') {
        let peek = skip_ws_until(bytes, body_at, limit);
        if peek < limit && bytes[peek] == b'{' {
            body_at = peek;
        }
    }

    let (body_start, end) = if body_at < limit && bytes[body_at] == b'{' {
        let close = matching_brace(masked, body_at)?;
        (body_at, close + 1)
    } else if body_at < limit && bytes[body_at] == b'=' {
        let mut r = body_at + 1;
        let mut depth = 0i32;
        while r < limit {
            match bytes[r] {
                b'(' | b'[' | b'{' => depth += 1,
                b')' | b']' | b'}' => {
                    if depth == 0 {
                        break;
                    }
                    depth -= 1;
                }
                b'\n' | b'\r' | b';' if depth == 0 => break,
                _ => {}
            }
            r += 1;
        }
        (body_at, r)
    } else {
        (sig_end, sig_end)
    };

    let line = line_start(text, fun_pos);
    Some(MethodSpan {
        name,
        signature: squeeze(&text[fun_pos..sig_end]),
        body: text[body_start..end].to_string(),
        start: with_annotations(text, line),
        end,
        indent: leading_ws(&text[line..]),
    })
}

fn java_method(
    text: &str,
    masked: &str,
    paren: usize,
    limit: usize,
    child: &str,
) -> Option<MethodSpan> {
    let bytes = masked.as_bytes();
    let mut name_start = paren;
    while name_start > 0 && is_ident_byte(bytes[name_start - 1]) {
        name_start -= 1;
    }
    if name_start == paren || !is_ident_start(bytes[name_start]) {
        return None;
    }
    let name = masked[name_start..paren].to_string();
    if name == child || is_control_keyword(&name) {
        return None;
    }

    // A call or constructor is not a declaration: there must be a type before
    // the name, not `=`, `.`, `new`, `return`, ...
    let mut before = name_start;
    while before > 0 && (bytes[before - 1] as char).is_whitespace() {
        before -= 1;
    }
    if before == 0 {
        return None;
    }
    let previous = bytes[before - 1];
    if !(is_ident_byte(previous) || previous == b'>' || previous == b']') {
        return None;
    }
    if is_ident_byte(previous) {
        let mut word_start = before;
        while word_start > 0 && is_ident_byte(bytes[word_start - 1]) {
            word_start -= 1;
        }
        let word = &masked[word_start..before];
        if is_control_keyword(word) || matches!(word, "new" | "return" | "throw") {
            return None;
        }
    }

    let after_params = skip_balanced(bytes, paren, b'(', b')')?;
    if after_params > limit {
        return None;
    }
    let mut k = after_params;
    while k < limit && bytes[k] != b'{' && bytes[k] != b';' {
        k += 1;
    }
    let (_body_start, end, body) = if k < limit && bytes[k] == b'{' {
        let close = matching_brace(masked, k)?;
        (k, close + 1, text[k..close + 1].to_string())
    } else if k < limit && bytes[k] == b';' {
        // Abstract member: the semicolon is part of the declaration but not
        // of the body, so it never looks "unchanged" by accident.
        (k, k + 1, String::new())
    } else {
        (after_params, after_params, String::new())
    };

    let line = line_start(text, name_start);
    let params = &text[paren..after_params];
    // Kotlin-flavoured signature so `forwarders` can reuse it for Java input.
    let signature = match java_return_type(text, line, name_start).as_deref() {
        Some("void") | None => format!("{name}{params}"),
        Some(ret) => format!("{name}{params}: {ret}"),
    };
    Some(MethodSpan {
        name,
        signature,
        body,
        start: with_annotations(text, line),
        end,
        indent: leading_ws(&text[line..]),
    })
}

fn java_return_type(text: &str, line: usize, name_start: usize) -> Option<String> {
    let before = text[line..name_start].trim();
    let mut words: Vec<&str> = Vec::new();
    for token in before.split_whitespace() {
        if token.starts_with('@') || is_java_modifier(token) {
            continue;
        }
        words.push(token);
    }
    if words.is_empty() {
        None
    } else {
        Some(words.join(" "))
    }
}

fn is_java_modifier(word: &str) -> bool {
    matches!(
        word,
        "public"
            | "private"
            | "protected"
            | "static"
            | "final"
            | "abstract"
            | "native"
            | "synchronized"
            | "transient"
            | "volatile"
            | "strictfp"
            | "default"
            | "sealed"
            | "non-sealed"
    )
}

fn is_control_keyword(word: &str) -> bool {
    matches!(
        word,
        "if" | "for"
            | "while"
            | "switch"
            | "catch"
            | "synchronized"
            | "return"
            | "new"
            | "throw"
            | "assert"
            | "try"
            | "do"
            | "else"
            | "super"
            | "this"
    )
}

/// Extend a declaration start upwards over annotation lines.
fn with_annotations(text: &str, line: usize) -> usize {
    let mut start = line;
    while start > 0 {
        let previous_start = line_start(text, start - 1);
        let previous = text[previous_start..start].trim();
        if previous.starts_with('@') {
            start = previous_start;
        } else {
            break;
        }
    }
    start
}

// ---------------------------------------------------------------------------
// Conversion helpers
// ---------------------------------------------------------------------------

/// Edit that removes the superclass from the header, keeping interfaces.
fn superclass_edit(
    text: &str,
    masked: &str,
    header: &ClassHeader,
    parent: &str,
) -> Option<(usize, usize, String)> {
    let start = header.super_start?;
    let end = header.super_end?;
    let bytes = masked.as_bytes();
    if !header.kotlin {
        // Java: drop `extends Parent` and one run of spaces so `implements`
        // or `{` does not end up double-spaced.
        let edit_end = extend_ws(bytes, trim_end_ws(bytes, start, end), end);
        return Some((start, edit_end, String::new()));
    }

    let mut parts: Vec<(usize, usize)> = Vec::new();
    let mut depth = 0i32;
    let mut entry_start = start + 1;
    let mut k = start + 1;
    while k <= end {
        let byte = if k == end { b',' } else { bytes[k] };
        match byte {
            b'(' | b'<' | b'[' => depth += 1,
            b')' | b'>' | b']' => depth -= 1,
            b',' if depth == 0 => {
                let (part_start, part_end) = trim_range(bytes, entry_start, k);
                if part_start < part_end {
                    parts.push((part_start, part_end));
                }
                entry_start = k + 1;
            }
            _ => {}
        }
        k += 1;
    }

    let kept: Vec<String> = parts
        .iter()
        .filter(|(part_start, part_end)| {
            supertype_name(masked, *part_start, *part_end).as_deref() != Some(parent)
        })
        .map(|(part_start, part_end)| text[*part_start..*part_end].trim().to_string())
        .collect();

    let edit_end = trim_end_ws(bytes, start, end);
    if kept.is_empty() {
        // Swallow the trailing spaces too so `class Child  {` collapses.
        Some((start, extend_ws(bytes, edit_end, end), String::new()))
    } else {
        Some((start, edit_end, format!(": {}", kept.join(", "))))
    }
}

/// Indentation of the first member in a class body.
fn body_indent(text: &str, open: usize, close: usize) -> String {
    let end = close.max(open + 1).min(text.len());
    for line in text[open + 1..end].lines() {
        if !line.trim().is_empty() {
            return leading_ws(line);
        }
    }
    "    ".to_string()
}

fn forwarder_line(method: &str, field: &str) -> Option<String> {
    let mut rest = squeeze(method);
    if rest.is_empty() {
        return None;
    }
    loop {
        let mut stripped = false;
        for prefix in [
            "override ",
            "open ",
            "public ",
            "private ",
            "protected ",
            "internal ",
            "final ",
            "abstract ",
            "suspend ",
            "inline ",
            "operator ",
            "external ",
            "tailrec ",
            "infix ",
        ] {
            if let Some(tail) = rest.strip_prefix(prefix) {
                rest = tail.trim_start().to_string();
                stripped = true;
                break;
            }
        }
        if !stripped {
            break;
        }
    }
    let rest = rest.strip_prefix("fun ").unwrap_or(&rest).trim();
    // Generic method: `fun <T> pick()` delegates by name only.
    let rest = if rest.starts_with('<') {
        match rest.find('>') {
            Some(end) => rest[end + 1..].trim_start(),
            None => rest,
        }
    } else {
        rest
    };
    let name = rest.split('(').next().unwrap_or(rest).trim();
    if name.is_empty() {
        return None;
    }
    let declaration = if rest.contains('(') {
        rest.to_string()
    } else {
        format!("{rest}()")
    };
    Some(format!("override fun {declaration} = {field}.{name}()"))
}

fn contains_word(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return true;
    }
    let bytes = haystack.as_bytes();
    let wanted = needle.as_bytes();
    let mut i = 0;
    while i + wanted.len() <= bytes.len() {
        if &bytes[i..i + wanted.len()] == wanted {
            let before_ok = i == 0 || !is_ident_byte(bytes[i - 1]);
            let after = i + wanted.len();
            let after_ok = after == bytes.len() || !is_ident_byte(bytes[after]);
            if before_ok && after_ok {
                return true;
            }
        }
        i += 1;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    const KOTLIN_CHILD: &str = "class Child : Parent() {\n    override fun greet(): String {\n        return \"hi\"\n    }\n\n    fun helper() {}\n}\n";
    const KOTLIN_PARENT: &str = "open class Parent {\n    open fun greet(): String {\n        return \"hi\"\n    }\n}\n";

    #[test]
    fn parse_kotlin_class() {
        let parsed = parse(KOTLIN_CHILD).expect("child has a superclass");
        assert_eq!(parsed.0, "Child");
        assert_eq!(parsed.1, "Parent");
        assert_eq!(parsed.2, vec!["greet".to_string(), "helper".to_string()]);
    }

    #[test]
    fn parse_java_class() {
        let text = "public class Child extends Parent {\n    @Override\n    public String greet() {\n        return \"hi\";\n    }\n}\n";
        let parsed = parse(text).expect("child has a superclass");
        assert_eq!(parsed.0, "Child");
        assert_eq!(parsed.1, "Parent");
        assert_eq!(parsed.2, vec!["greet".to_string()]);
    }

    #[test]
    fn parse_without_superclass_is_none() {
        assert!(parse("class Standalone {\n    fun run() {}\n}\n").is_none());
        assert!(parse("no class at all").is_none());
    }

    #[test]
    fn unchanged_overrides_match_only_equal_bodies() {
        let parent = "open class Parent {\n    open fun greet(): String {\n        return \"hi\"\n    }\n\n    open fun size(): Int {\n        return 3\n    }\n}\n";
        let child = "class Child : Parent() {\n    override fun greet(): String {\n        return \"hi\"\n    }\n\n    override fun size(): Int {\n        return 7\n    }\n}\n";
        assert_eq!(
            unchanged_overrides(child, parent),
            vec!["greet".to_string()]
        );
    }

    #[test]
    fn forwarders_keep_the_return_type() {
        let text = forwarders(
            &[
                "fun greet(): String".to_string(),
                "size(): Int".to_string(),
                "log".to_string(),
            ],
            "parent",
        );
        assert_eq!(
            text,
            "override fun greet(): String = parent.greet()\noverride fun size(): Int = parent.size()\noverride fun log() = parent.log()"
        );
    }

    #[test]
    fn convert_replaces_inheritance_and_keeps_the_method() {
        let converted =
            convert_with(KOTLIN_CHILD, KOTLIN_PARENT).expect("conversion should succeed");
        assert!(!converted.contains(": Parent()"));
        assert!(converted.contains("private val parent = Parent()"));
        assert!(converted.contains("override fun greet(): String = parent.greet()"));
        assert!(converted.contains("fun helper()"));
        assert!(callers_ok(
            &converted,
            &["greet".to_string(), "helper".to_string()]
        ));
    }

    #[test]
    fn convert_keeps_a_changed_body() {
        let child = "class Child : Parent() {\n    override fun greet(): String {\n        return \"changed\"\n    }\n}\n";
        let converted = convert_with(child, KOTLIN_PARENT).expect("conversion should succeed");
        assert!(converted.contains("return \"changed\""));
        assert!(!converted.contains("parent.greet()"));
    }

    #[test]
    fn convert_without_parent_text_only_adds_the_field() {
        let converted = convert(KOTLIN_CHILD).expect("conversion should succeed");
        assert!(converted.contains("private val parent = Parent()"));
        assert!(!converted.contains("parent.greet()"));
    }

    #[test]
    fn callers_ok_checks_every_name() {
        let text = "class Child {\n    override fun greet(): String = parent.greet()\n}\n";
        assert!(callers_ok(text, &["greet".to_string()]));
        assert!(!callers_ok(
            text,
            &["greet".to_string(), "missing".to_string()]
        ));
    }

    #[test]
    fn summary_reports_the_forwarded_count() {
        assert_eq!(summary(3), "3 method(s) delegated");
    }
}
