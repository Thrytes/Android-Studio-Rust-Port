//! Make an inner class static.
//!
//! The "Make inner class static" quick-fix is only safe when all three parts
//! happen together: the implicit outer reference is removed from the
//! declaration, the class receives an explicit `outer` field, and every
//! constructor call is updated to supply it. Doing just the first edit would
//! break the build, so this module computes them as one set of edits.
//!
//! Scanning works on byte offsets with a code mask: braces and keywords inside
//! comments or string literals must not confuse class/body matching. The file
//! is std-only and has no `crate::` references so it can be compiled on its own.

use std::collections::HashSet;

/// A `class Name ... { ... }` declaration found in the source text.
struct ClassDecl {
    name: String,
    /// Byte offset of the `class` keyword.
    keyword: usize,
    /// Byte offset of the first character of the class name.
    name_start: usize,
    /// Byte offset just after the body's opening `{`.
    body_start: usize,
    /// Byte offset of the body's closing `}`.
    body_end: usize,
    /// Text between the start of the declaration line and `class`, used to
    /// spot `inner` (Kotlin) and `static` (Java) modifiers.
    modifiers: String,
}

/// One replacement. Edits are applied back-to-front so earlier offsets stay
/// valid after a later edit changes the length of the text.
struct Edit {
    start: usize,
    end: usize,
    replacement: String,
}

/// `(outer class, inner class)` of the first nested inner class.
///
/// Kotlin only counts a nested class when it is declared `inner`; Java only
/// counts it when it is not `static`. Other nested classes are skipped, so
/// `class Outer { class Nested; inner class Inner }` still finds `Inner`.
pub fn parse(text: &str) -> Option<(String, String)> {
    if text.trim().is_empty() {
        return None;
    }
    let mask = code_mask(text);
    let classes = find_classes(text, &mask, 0, text.len());
    let kotlin = looks_kotlin(text);
    for outer in &classes {
        // Only a top-level class can be the outer class of the pair.
        if relative_depth(&mask, text, 0, outer.keyword) != 0 {
            continue;
        }
        for inner in &classes {
            if inner.keyword <= outer.body_start || inner.keyword >= outer.body_end {
                continue;
            }
            // A class inside a method is not a direct member of `outer`.
            if relative_depth(&mask, text, outer.body_start, inner.keyword) != 0 {
                continue;
            }
            if qualifies_inner(inner, kotlin) {
                return Some((outer.name.clone(), inner.name.clone()));
            }
        }
    }
    None
}

/// Members of `outer` referenced from the inner class body, sorted.
///
/// `body` is the full source text and `outer` names the outer class. Names
/// declared by the inner class itself (including its constructor parameters)
/// are excluded: those references resolve to the inner class, not the outer.
pub fn outer_uses(body: &str, outer: &str) -> Vec<String> {
    if body.is_empty() || outer.is_empty() {
        return Vec::new();
    }
    let mask = code_mask(body);
    let Some(outer_decl) = find_class_named(body, &mask, outer) else {
        return Vec::new();
    };
    let Some(inner_decl) = first_direct_inner(body, &mask, &outer_decl) else {
        return Vec::new();
    };

    let mut outer_members = member_names(body, &mask, outer_decl.body_start, outer_decl.body_end);
    // Constructors and the nested class itself are not outer members.
    outer_members.retain(|member| member != outer && member != &inner_decl.name);
    outer_members.sort();
    outer_members.dedup();

    let mut own: HashSet<String> =
        member_names(body, &mask, inner_decl.body_start, inner_decl.body_end)
            .into_iter()
            .collect();
    own.extend(constructor_params(body, &mask, &inner_decl));
    own.insert(inner_decl.name.clone());

    let mut uses: Vec<String> = outer_members
        .into_iter()
        .filter(|member| {
            !own.contains(member)
                && find_word(
                    body,
                    &mask,
                    member,
                    inner_decl.body_start,
                    inner_decl.body_end,
                )
                .is_some()
        })
        .collect();
    uses.sort();
    uses.dedup();
    uses
}

/// Convert the first inner class into a static class with an explicit outer.
///
/// Kotlin drops `inner` and gains `private val outer: Outer` as the first
/// constructor property. Java gains `static`, a `private Outer outer;` field,
/// and an `Outer outer` parameter on each constructor. Outer member reads in
/// the inner body become `outer.member`.
pub fn convert(text: &str) -> Option<String> {
    let (outer_name, inner_name) = parse(text)?;
    let mask = code_mask(text);
    let outer_decl = find_class_named(text, &mask, &outer_name)?;
    let inner_decl = first_direct_inner(text, &mask, &outer_decl)?;
    let kotlin = contains_word(&inner_decl.modifiers, "inner");
    let uses = outer_uses(text, &outer_name);
    let mut edits: Vec<Edit> = Vec::new();

    if kotlin {
        // Drop the `inner` modifier; it is what creates the implicit outer.
        let line = line_start(text, inner_decl.keyword);
        if let Some(pos) = find_word(text, &mask, "inner", line, inner_decl.keyword) {
            let end = skip_trivia(text, &mask, pos + "inner".len());
            edits.push(Edit {
                start: pos,
                end,
                replacement: String::new(),
            });
        }

        // The outer reference must be the first constructor property so the
        // implicit `this` receivers stay valid for the rest of the class.
        let name_end = inner_decl.name_start + inner_name.len();
        let mut after = skip_trivia(text, &mask, name_end);
        if word_at(text, after, "constructor") {
            after = skip_trivia(text, &mask, after + "constructor".len());
        }
        if after < text.len() && text.as_bytes()[after] == b'(' {
            let close = matching_paren(text, &mask, after)?;
            let inside = text[after + 1..close].trim();
            let insert = if inside.is_empty() {
                format!("private val outer: {outer_name}")
            } else {
                format!("private val outer: {outer_name}, ")
            };
            edits.push(Edit {
                start: after + 1,
                end: after + 1,
                replacement: insert,
            });
        } else {
            edits.push(Edit {
                start: name_end,
                end: name_end,
                replacement: format!("(private val outer: {outer_name})"),
            });
        }
    } else {
        // Java: a static nested class has no outer instance of its own.
        edits.push(Edit {
            start: inner_decl.keyword,
            end: inner_decl.keyword,
            replacement: "static ".to_string(),
        });
        convert_java_members(
            text,
            &mask,
            &inner_decl,
            &inner_name,
            &outer_name,
            &mut edits,
        );
    }

    // Rewrite outer member reads last so the positions refer to the original
    // text; edits are applied back-to-front.
    for member in &uses {
        let mut pos = inner_decl.body_start;
        while let Some(found) = find_word(text, &mask, member, pos, inner_decl.body_end) {
            pos = found + member.len();
            let prev = prev_code_nonspace(text, &mask, found, inner_decl.body_start);
            // Already qualified (`outer.member` or `this.member`) - leave it.
            if prev.map(|p| text.as_bytes()[p] == b'.').unwrap_or(false) {
                continue;
            }
            edits.push(Edit {
                start: found,
                end: found + member.len(),
                replacement: format!("outer.{member}"),
            });
        }
    }

    Some(apply_edits(text, edits))
}

/// `Inner(` becomes `Inner(outer, ` at call sites, never at declarations.
///
/// `outer` is used as the argument expression; an uppercase class name is
/// lower-cased because the constructor takes the instance, not the type.
pub fn rewrite_constructors(text: &str, inner: &str, outer: &str) -> String {
    if text.is_empty() || inner.is_empty() {
        return text.to_string();
    }
    let mask = code_mask(text);
    let decl = find_class_named(text, &mask, inner);
    let arg = outer_argument(outer);
    let mut edits: Vec<Edit> = Vec::new();
    let mut pos = 0;

    while let Some(found) = find_word(text, &mask, inner, pos, text.len()) {
        pos = found + inner.len();

        // `class Inner(...)` is the declaration header, not a call.
        if prev_word(text, &mask, found, 0).as_deref() == Some("class") {
            continue;
        }
        let after = skip_trivia(text, &mask, found + inner.len());
        if after >= text.len() || text.as_bytes()[after] != b'(' {
            continue;
        }
        let Some(close) = matching_paren(text, &mask, after) else {
            continue;
        };

        // A constructor declaration sits directly in the inner body and is
        // followed by its `{` body (Java may have `throws` in between).
        if let Some(decl) = &decl {
            if found > decl.body_start
                && found < decl.body_end
                && relative_depth(&mask, text, decl.body_start, found) == 0
                && find_code_byte(text, &mask, close + 1, decl.body_end, b'{', b';').is_some()
            {
                continue;
            }
        }

        let inside = text[after + 1..close].trim();
        // Keep the rewrite idempotent when the call already passes `outer`.
        if starts_with_argument(inside, &arg) {
            continue;
        }
        let insert = if inside.is_empty() {
            arg.clone()
        } else {
            format!("{arg}, ")
        };
        edits.push(Edit {
            start: after + 1,
            end: after + 1,
            replacement: insert,
        });
    }

    apply_edits(text, edits)
}

/// One-line result summary for the quick-fix preview.
pub fn summary(converted: bool, rewritten: usize) -> String {
    let state = if converted {
        "Inner made static"
    } else {
        "Inner not converted"
    };
    format!("{state}, {rewritten} constructor call(s) updated")
}

// ---------------------------------------------------------------------------
// Class/body scanning
// ---------------------------------------------------------------------------

/// Byte-level mask of positions that are real code (not comment or string).
fn code_mask(text: &str) -> Vec<bool> {
    let bytes = text.as_bytes();
    let mut mask = vec![true; bytes.len()];
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'/' if i + 1 < bytes.len() && bytes[i + 1] == b'/' => {
                while i < bytes.len() && bytes[i] != b'\n' {
                    mask[i] = false;
                    i += 1;
                }
            }
            b'/' if i + 1 < bytes.len() && bytes[i + 1] == b'*' => {
                mask[i] = false;
                mask[i + 1] = false;
                i += 2;
                while i < bytes.len() {
                    if bytes[i] == b'*' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
                        mask[i] = false;
                        mask[i + 1] = false;
                        i += 2;
                        break;
                    }
                    mask[i] = false;
                    i += 1;
                }
            }
            b'"' => {
                if i + 2 < bytes.len() && bytes[i + 1] == b'"' && bytes[i + 2] == b'"' {
                    // Kotlin raw string: no escapes, ends at the next triple quote.
                    mask[i] = false;
                    mask[i + 1] = false;
                    mask[i + 2] = false;
                    i += 3;
                    while i < bytes.len() {
                        if bytes[i] == b'"'
                            && i + 2 < bytes.len()
                            && bytes[i + 1] == b'"'
                            && bytes[i + 2] == b'"'
                        {
                            mask[i] = false;
                            mask[i + 1] = false;
                            mask[i + 2] = false;
                            i += 3;
                            break;
                        }
                        mask[i] = false;
                        i += 1;
                    }
                } else {
                    mask[i] = false;
                    i += 1;
                    while i < bytes.len() {
                        if bytes[i] == b'\\' {
                            mask[i] = false;
                            i += 1;
                            if i < bytes.len() {
                                mask[i] = false;
                                i += 1;
                            }
                            continue;
                        }
                        let byte = bytes[i];
                        mask[i] = false;
                        i += 1;
                        if byte == b'"' || byte == b'\n' {
                            break;
                        }
                    }
                }
            }
            b'\'' => {
                mask[i] = false;
                i += 1;
                while i < bytes.len() {
                    if bytes[i] == b'\\' {
                        mask[i] = false;
                        i += 1;
                        if i < bytes.len() {
                            mask[i] = false;
                            i += 1;
                        }
                        continue;
                    }
                    let byte = bytes[i];
                    mask[i] = false;
                    i += 1;
                    if byte == b'\'' || byte == b'\n' {
                        break;
                    }
                }
            }
            _ => i += 1,
        }
    }
    mask
}

fn find_classes(text: &str, mask: &[bool], from: usize, to: usize) -> Vec<ClassDecl> {
    let mut classes = Vec::new();
    let mut pos = from;
    while let Some(keyword) = find_word(text, mask, "class", pos, to) {
        pos = keyword + "class".len();
        // `Foo.class` and `::class` are class literals, not declarations.
        if let Some(prev) = prev_code_nonspace(text, mask, keyword, from) {
            if matches!(text.as_bytes()[prev], b'.' | b':') {
                continue;
            }
        }
        let name_pos = skip_trivia(text, mask, keyword + "class".len());
        let Some(name) = read_ident(text, name_pos, to) else {
            continue;
        };
        // Skip generics/constructor parameters/supertypes until the body.
        let Some(open) = find_code_byte(text, mask, name_pos + name.len(), to, b'{', b';') else {
            continue;
        };
        let Some(close) = matching_brace(mask, text, open) else {
            continue;
        };
        classes.push(ClassDecl {
            name,
            keyword,
            name_start: name_pos,
            body_start: open + 1,
            body_end: close,
            modifiers: text[line_start(text, keyword)..keyword].to_string(),
        });
    }
    classes
}

fn find_class_named(text: &str, mask: &[bool], name: &str) -> Option<ClassDecl> {
    let mut best: Option<ClassDecl> = None;
    let mut best_depth = i32::MAX;
    for class in find_classes(text, mask, 0, text.len()) {
        if class.name != name {
            continue;
        }
        let depth = relative_depth(mask, text, 0, class.keyword);
        if depth < best_depth {
            best_depth = depth;
            best = Some(class);
        }
    }
    best
}

fn first_direct_inner(text: &str, mask: &[bool], outer: &ClassDecl) -> Option<ClassDecl> {
    let kotlin = looks_kotlin(text);
    find_classes(text, mask, outer.body_start, outer.body_end)
        .into_iter()
        .find(|class| {
            relative_depth(mask, text, outer.body_start, class.keyword) == 0
                && qualifies_inner(class, kotlin)
        })
}

fn qualifies_inner(class: &ClassDecl, kotlin: bool) -> bool {
    if kotlin {
        contains_word(&class.modifiers, "inner")
    } else {
        !contains_word(&class.modifiers, "static")
    }
}

fn looks_kotlin(text: &str) -> bool {
    ["fun", "val", "var", "inner"]
        .iter()
        .any(|word| contains_word(text, word))
}

/// Brace depth at `pos`, measured from `base`.
fn relative_depth(mask: &[bool], text: &str, base: usize, pos: usize) -> i32 {
    let bytes = text.as_bytes();
    let mut depth = 0;
    for i in base..pos.min(bytes.len()) {
        if !mask[i] {
            continue;
        }
        match bytes[i] {
            b'{' => depth += 1,
            b'}' => depth -= 1,
            _ => {}
        }
    }
    depth
}

fn matching_brace(mask: &[bool], text: &str, open: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut depth = 0;
    for i in open..bytes.len() {
        if !mask[i] {
            continue;
        }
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
    }
    None
}

fn matching_paren(text: &str, mask: &[bool], open: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut depth = 0;
    for i in open..bytes.len() {
        if !mask[i] {
            continue;
        }
        match bytes[i] {
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
    }
    None
}

fn matching_angle(text: &str, mask: &[bool], open: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut depth = 0;
    for i in open..bytes.len() {
        if !mask[i] {
            continue;
        }
        match bytes[i] {
            b'<' => depth += 1,
            b'>' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
    }
    None
}

/// First `target` byte at or after `from`, stopping before `stop`.
fn find_code_byte(
    text: &str,
    mask: &[bool],
    from: usize,
    to: usize,
    target: u8,
    stop: u8,
) -> Option<usize> {
    let bytes = text.as_bytes();
    for i in from..to.min(bytes.len()) {
        if !mask[i] {
            continue;
        }
        if bytes[i] == target {
            return Some(i);
        }
        if bytes[i] == stop {
            return None;
        }
    }
    None
}

// ---------------------------------------------------------------------------
// Member discovery
// ---------------------------------------------------------------------------

/// Names declared directly in a class body (properties, functions, fields,
/// methods). Bodies of nested classes and methods are skipped by depth.
fn member_names(text: &str, mask: &[bool], from: usize, to: usize) -> Vec<String> {
    let bytes = text.as_bytes();
    let mut names = Vec::new();
    let mut i = from;
    while i < to {
        if !mask[i] || !is_ident_start(bytes[i]) {
            i += 1;
            continue;
        }
        if relative_depth(mask, text, from, i) != 0 {
            i += 1;
            continue;
        }
        let start = i;
        let mut end = i;
        while end < to && is_ident_char(bytes[end]) {
            end += 1;
        }
        let word = &text[start..end];
        let prev = prev_code_nonspace(text, mask, start, from);
        let next = next_code_nonspace(text, mask, end, to);

        // A nested type header is not a member of this body: its constructor
        // properties belong to the nested type.
        if matches!(word, "class" | "interface" | "enum" | "object")
            && prev.map(|p| bytes[p] != b'.').unwrap_or(true)
        {
            if let Some(open) = find_code_byte(text, mask, end, to, b'{', b';') {
                i = matching_brace(mask, text, open)
                    .map(|close| close + 1)
                    .unwrap_or(to);
                continue;
            }
            break;
        }

        if matches!(word, "val" | "var" | "fun") {
            if let Some(name_pos) = next {
                if let Some(name) = read_ident(text, name_pos, to) {
                    names.push(name);
                }
            }
        }

        if let Some(next_pos) = next {
            let next_byte = bytes[next_pos];
            let prev_is_dot = prev.map(|p| bytes[p] == b'.').unwrap_or(false);
            if !prev_is_dot
                && !is_java_keyword(word)
                && (next_byte == b'(' || next_byte == b';' || next_byte == b'=')
            {
                names.push(word.to_string());
            }
        }
        i = end;
    }
    names
}

/// Parameter names of the first constructor/parenthesis in a class header.
fn constructor_params(text: &str, mask: &[bool], decl: &ClassDecl) -> Vec<String> {
    let mut pos = decl.name_start + decl.name.len();
    let limit = decl.body_start;
    while pos < limit {
        let Some(p) = next_code_nonspace(text, mask, pos, limit) else {
            break;
        };
        match text.as_bytes()[p] {
            b'(' => {
                if let Some(close) = matching_paren(text, mask, p) {
                    let mut names = Vec::new();
                    collect_params(text, mask, p + 1, close, &mut names);
                    return names;
                }
                return Vec::new();
            }
            // A supertype starts here, so there is no primary constructor.
            b':' => return Vec::new(),
            b'<' => {
                if let Some(close) = matching_angle(text, mask, p) {
                    pos = close + 1;
                } else {
                    return Vec::new();
                }
            }
            _ => {
                if let Some(word) = read_ident(text, p, limit) {
                    pos = p + word.len();
                } else {
                    pos = p + 1;
                }
            }
        }
    }
    Vec::new()
}

fn collect_params(text: &str, mask: &[bool], from: usize, to: usize, names: &mut Vec<String>) {
    let bytes = text.as_bytes();
    let mut depth = 0i32;
    let mut segment = from;
    let mut i = from;
    while i <= to {
        let split = i == to || (mask[i] && depth == 0 && bytes[i] == b',');
        if split {
            if let Some(name) = param_name(text, mask, segment, i) {
                names.push(name);
            }
            segment = i + 1;
        } else if mask[i] {
            match bytes[i] {
                b'(' | b'<' | b'[' | b'{' => depth += 1,
                b')' | b'>' | b']' | b'}' => depth -= 1,
                _ => {}
            }
        }
        i += 1;
    }
}

/// Param name of one parameter segment: Kotlin's name sits before `:`, Java's
/// is the last identifier (`Type name`).
fn param_name(text: &str, mask: &[bool], from: usize, to: usize) -> Option<String> {
    let bytes = text.as_bytes();
    if let Some(colon) = (from..to).find(|&i| mask[i] && bytes[i] == b':') {
        let mut i = colon;
        while i > from {
            i -= 1;
            if mask[i] && is_ident_char(bytes[i]) {
                let end = i + 1;
                let mut start = i;
                while start > from && is_ident_char(bytes[start - 1]) {
                    start -= 1;
                }
                return Some(text[start..end].to_string());
            }
        }
    }
    let mut i = to;
    while i > from {
        i -= 1;
        if mask[i] && is_ident_char(bytes[i]) {
            let end = i + 1;
            let mut start = i;
            while start > from && is_ident_char(bytes[start - 1]) {
                start -= 1;
            }
            return Some(text[start..end].to_string());
        }
    }
    None
}

// ---------------------------------------------------------------------------
// Java conversion
// ---------------------------------------------------------------------------

fn convert_java_members(
    text: &str,
    mask: &[bool],
    inner: &ClassDecl,
    inner_name: &str,
    outer_name: &str,
    edits: &mut Vec<Edit>,
) {
    let indent = format!("{}    ", line_indent(text, inner.keyword));
    let content = next_code_nonspace(text, mask, inner.body_start, inner.body_end);
    let mut found_constructor = false;

    // Every constructor needs the outer instance before its other parameters.
    let mut pos = inner.body_start;
    while let Some(found) = find_word(text, mask, inner_name, pos, inner.body_end) {
        pos = found + inner_name.len();
        if relative_depth(mask, text, inner.body_start, found) != 0 {
            continue;
        }
        let after = skip_trivia(text, mask, found + inner_name.len());
        if after >= text.len() || text.as_bytes()[after] != b'(' {
            continue;
        }
        let Some(close) = matching_paren(text, mask, after) else {
            continue;
        };
        let Some(body_open) = find_code_byte(text, mask, close + 1, inner.body_end, b'{', b';')
        else {
            continue;
        };
        found_constructor = true;

        let inside = text[after + 1..close].trim();
        let param = if inside.is_empty() {
            format!("{outer_name} outer")
        } else {
            format!("{outer_name} outer, ")
        };
        edits.push(Edit {
            start: after + 1,
            end: after + 1,
            replacement: param,
        });

        // `this.outer = outer;` must run before the constructor body reads it.
        let ctor_indent = line_indent(text, found);
        let assign_indent = format!("{ctor_indent}    ");
        let body_close = matching_brace(mask, text, body_open).unwrap_or(inner.body_end);
        match text[body_open + 1..body_close].find('\n') {
            Some(offset) => {
                let at = body_open + 1 + offset + 1;
                edits.push(Edit {
                    start: at,
                    end: at,
                    replacement: format!("{assign_indent}this.outer = outer;\n"),
                });
            }
            None => edits.push(Edit {
                start: body_open + 1,
                end: body_open + 1,
                replacement: " this.outer = outer;".to_string(),
            }),
        }
    }

    // Field plus, when the class relied on the implicit constructor, an
    // explicit one so the field is always initialised.
    let (field_pos, prefix) = match content {
        Some(at) if line_start(text, at) >= inner.body_start => {
            (line_start(text, at), String::new())
        }
        _ => (inner.body_start, format!("\n{indent}")),
    };
    let mut block = prefix;
    block.push_str(&format!("{indent}private {outer_name} outer;\n"));
    if !found_constructor {
        block.push_str(&format!(
            "{indent}{inner_name}({outer_name} outer) {{\n{indent}    this.outer = outer;\n{indent}}}\n"
        ));
    }
    edits.push(Edit {
        start: field_pos,
        end: field_pos,
        replacement: block,
    });
}

// ---------------------------------------------------------------------------
// Small text helpers
// ---------------------------------------------------------------------------

fn is_ident_start(byte: u8) -> bool {
    byte.is_ascii_alphabetic() || byte == b'_'
}

fn is_ident_char(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

fn read_ident(text: &str, start: usize, end: usize) -> Option<String> {
    let bytes = text.as_bytes();
    if start >= end || !is_ident_start(bytes[start]) {
        return None;
    }
    let mut i = start;
    while i < end && is_ident_char(bytes[i]) {
        i += 1;
    }
    Some(text[start..i].to_string())
}

fn word_at(text: &str, pos: usize, word: &str) -> bool {
    if pos >= text.len() || !text[pos..].starts_with(word) {
        return false;
    }
    let bytes = text.as_bytes();
    let before_ok = pos == 0 || !is_ident_char(bytes[pos - 1]);
    let after = pos + word.len();
    let after_ok = after >= bytes.len() || !is_ident_char(bytes[after]);
    before_ok && after_ok
}

fn contains_word(text: &str, word: &str) -> bool {
    let mut start = 0;
    while let Some(offset) = text[start..].find(word) {
        let pos = start + offset;
        if word_at(text, pos, word) {
            return true;
        }
        start = pos + word.len();
    }
    false
}

fn find_word(text: &str, mask: &[bool], word: &str, from: usize, to: usize) -> Option<usize> {
    if word.is_empty() || from >= to {
        return None;
    }
    let mut start = from;
    while start + word.len() <= to {
        let offset = text[start..to].find(word)?;
        let pos = start + offset;
        let in_code = (pos..pos + word.len()).all(|i| mask.get(i).copied().unwrap_or(false));
        if in_code && word_at(text, pos, word) {
            return Some(pos);
        }
        start = pos + word.len();
    }
    None
}

fn prev_word(text: &str, mask: &[bool], pos: usize, floor: usize) -> Option<String> {
    let bytes = text.as_bytes();
    let mut i = pos;
    while i > floor {
        i -= 1;
        if mask[i] && is_ident_char(bytes[i]) {
            let end = i + 1;
            let mut start = i;
            while start > floor && mask[start - 1] && is_ident_char(bytes[start - 1]) {
                start -= 1;
            }
            return Some(text[start..end].to_string());
        }
        if mask[i] && !bytes[i].is_ascii_whitespace() {
            return None;
        }
    }
    None
}

fn prev_code_nonspace(text: &str, mask: &[bool], pos: usize, floor: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut i = pos;
    while i > floor {
        i -= 1;
        if mask[i] && !bytes[i].is_ascii_whitespace() {
            return Some(i);
        }
    }
    None
}

fn next_code_nonspace(text: &str, mask: &[bool], pos: usize, limit: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut i = pos;
    while i < limit.min(bytes.len()) {
        if mask[i] && !bytes[i].is_ascii_whitespace() {
            return Some(i);
        }
        i += 1;
    }
    None
}

/// Skip whitespace and comments (masked-out bytes).
fn skip_trivia(text: &str, mask: &[bool], mut pos: usize) -> usize {
    let bytes = text.as_bytes();
    while pos < bytes.len() && (!mask[pos] || bytes[pos].is_ascii_whitespace()) {
        pos += 1;
    }
    pos
}

fn line_start(text: &str, pos: usize) -> usize {
    text[..pos].rfind('\n').map(|i| i + 1).unwrap_or(0)
}

fn line_indent(text: &str, pos: usize) -> String {
    text[line_start(text, pos)..pos]
        .chars()
        .take_while(|c| *c == ' ' || *c == '\t')
        .collect()
}

fn is_java_keyword(word: &str) -> bool {
    matches!(
        word,
        "if" | "for"
            | "while"
            | "switch"
            | "catch"
            | "return"
            | "new"
            | "class"
            | "interface"
            | "enum"
            | "this"
            | "super"
            | "throw"
            | "else"
            | "do"
            | "try"
            | "synchronized"
            | "assert"
            | "case"
            | "default"
            | "package"
            | "import"
    )
}

fn outer_argument(outer: &str) -> String {
    if outer.is_empty() {
        return "outer".to_string();
    }
    let mut chars = outer.chars();
    match chars.next() {
        Some(first) if first.is_uppercase() => {
            let mut argument: String = first.to_lowercase().collect();
            argument.push_str(chars.as_str());
            argument
        }
        _ => outer.to_string(),
    }
}

fn starts_with_argument(inside: &str, argument: &str) -> bool {
    match inside.strip_prefix(argument) {
        Some(rest) => rest.is_empty() || rest.starts_with(',') || rest.starts_with(' '),
        None => false,
    }
}

fn apply_edits(text: &str, mut edits: Vec<Edit>) -> String {
    // Back-to-front keeps every offset valid. At an equal start, a longer
    // replacement is applied before a pure insertion at the same position.
    edits.sort_by(|a, b| b.start.cmp(&a.start).then(b.end.cmp(&a.end)));
    let mut out = text.to_string();
    for edit in edits {
        out.replace_range(edit.start..edit.end, &edit.replacement);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_kotlin_inner_class() {
        let source = r#"
class Outer {
    val count = 0
    inner class Inner {
        fun value() = count
    }
}
"#;
        assert_eq!(
            parse(source),
            Some(("Outer".to_string(), "Inner".to_string()))
        );
    }

    #[test]
    fn parses_java_inner_class() {
        let source = r#"
class Outer {
    int count;
    class Inner {
        void run() { count++; }
    }
}
"#;
        assert_eq!(
            parse(source),
            Some(("Outer".to_string(), "Inner".to_string()))
        );
    }

    #[test]
    fn no_inner_class_is_none() {
        assert_eq!(parse("class Outer { fun value() = 1 }"), None);
        // A Java static nested class has no outer instance.
        assert_eq!(parse("class Outer { static class Nested {} }"), None);
        assert_eq!(parse(""), None);
    }

    #[test]
    fn outer_uses_lists_referenced_outer_members() {
        let source = r#"
class Outer {
    val count = 0
    fun bump() { count++ }
    inner class Inner {
        val local = 1
        fun show() = count + local
    }
}
"#;
        assert_eq!(outer_uses(source, "Outer"), vec!["count".to_string()]);
    }

    #[test]
    fn convert_rewrites_members() {
        let source = r#"
class Outer {
    val count = 0
    inner class Inner(val name: String) {
        fun show() = count
    }
}
"#;
        let converted = convert(source).expect("inner class should convert");
        assert!(converted.contains("class Inner(private val outer: Outer, val name: String)"));
        assert!(converted.contains("outer.count"));
        assert!(!converted.contains("inner class"));
    }

    #[test]
    fn convert_java_adds_static_field_and_constructor_param() {
        let source = r#"
class Outer {
    int count;
    class Inner {
        Inner(int x) {
            this.x = x;
        }
        int read() { return count; }
    }
}
"#;
        let converted = convert(source).expect("inner class should convert");
        assert!(converted.contains("static class Inner"));
        assert!(converted.contains("private Outer outer;"));
        assert!(converted.contains("Inner(Outer outer, int x)"));
        assert!(converted.contains("this.outer = outer;"));
        assert!(converted.contains("return outer.count;"));
    }

    #[test]
    fn rewrite_constructors_updates_call_sites_only() {
        let source = r#"
class Outer {
    val first = Inner(1)
    inner class Inner(val x: Int) {
        fun copy() = Inner(x)
        fun empty() = Inner()
    }
}
"#;
        let rewritten = rewrite_constructors(source, "Inner", "outer");
        assert!(rewritten.contains("Inner(outer, 1)"));
        assert!(rewritten.contains("Inner(outer, x)"));
        assert!(rewritten.contains("Inner(outer)"));
        assert!(rewritten.contains("class Inner(val x: Int)"));
    }

    #[test]
    fn summary_reports_both_steps() {
        assert_eq!(
            summary(true, 2),
            "Inner made static, 2 constructor call(s) updated"
        );
        assert_eq!(
            summary(false, 0),
            "Inner not converted, 0 constructor call(s) updated"
        );
    }

    #[test]
    fn empty_input_is_handled() {
        assert_eq!(parse(""), None);
        assert!(outer_uses("", "Outer").is_empty());
        assert_eq!(convert(""), None);
        assert_eq!(rewrite_constructors("", "Inner", "outer"), "");
        assert_eq!(
            summary(false, 0),
            "Inner not converted, 0 constructor call(s) updated"
        );
    }
}
