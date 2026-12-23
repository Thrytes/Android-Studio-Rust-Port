//! Kotlin sealed-branch completion (parity catalog RS-489).
//!
//! A `when` over a sealed hierarchy is only exhaustive when every direct
//! subtype has a branch. The scanners are deliberately syntax-light: they read
//! the supertype clause of `class`/`object` declarations and the labels before
//! each `->`, ignoring comments and string literals. Branch bodies are never
//! parsed, so `add_branches` can splice new branches in while leaving every
//! existing line byte-for-byte intact.

/// Byte mask marking code (`true`) versus comments and string/char literals.
///
/// Scanners check the mask before trusting punctuation, so a `:` or `->` inside
/// a comment or string cannot change what a declaration or branch looks like.
fn code_mask(text: &str) -> Vec<bool> {
    let bytes = text.as_bytes();
    let mut mask = vec![true; bytes.len()];
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'/' if i + 1 < bytes.len() && bytes[i + 1] == b'/' => {
                let start = i;
                i += 2;
                while i < bytes.len() && bytes[i] != b'\n' {
                    i += 1;
                }
                fill(&mut mask, start, i, false);
            }
            b'/' if i + 1 < bytes.len() && bytes[i + 1] == b'*' => {
                let start = i;
                i += 2;
                // Kotlin block comments nest, so track depth rather than
                // stopping at the first `*/`.
                let mut depth = 1usize;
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
                fill(&mut mask, start, i, false);
            }
            b'"' => {
                let start = i;
                if i + 2 < bytes.len() && bytes[i + 1] == b'"' && bytes[i + 2] == b'"' {
                    // Raw string: no escapes, ends at the next triple quote.
                    i += 3;
                    while i + 2 < bytes.len()
                        && !(bytes[i] == b'"' && bytes[i + 1] == b'"' && bytes[i + 2] == b'"')
                    {
                        i += 1;
                    }
                    i = if i + 2 < bytes.len() {
                        i + 3
                    } else {
                        bytes.len()
                    };
                } else {
                    i += 1;
                    while i < bytes.len() {
                        match bytes[i] {
                            b'\\' => i = (i + 2).min(bytes.len()),
                            b'"' => {
                                i += 1;
                                break;
                            }
                            // Unterminated literal: stop at the line end so the
                            // rest of the file is not masked away.
                            b'\n' => break,
                            _ => i += 1,
                        }
                    }
                }
                fill(&mut mask, start, i, false);
            }
            b'\'' => {
                let start = i;
                i += 1;
                while i < bytes.len() {
                    match bytes[i] {
                        b'\\' => i = (i + 2).min(bytes.len()),
                        b'\'' => {
                            i += 1;
                            break;
                        }
                        b'\n' => break,
                        _ => i += 1,
                    }
                }
                fill(&mut mask, start, i, false);
            }
            _ => i += 1,
        }
    }
    mask
}

/// Set `mask[start..end]` to `value`, clamping to the mask length.
fn fill(mask: &mut [bool], start: usize, end: usize, value: bool) {
    let end = end.min(mask.len());
    let start = start.min(end);
    for slot in &mut mask[start..end] {
        *slot = value;
    }
}

fn is_ident_start(byte: u8) -> bool {
    byte.is_ascii_alphabetic() || byte == b'_' || byte == b'$'
}

fn is_ident_continue(byte: u8) -> bool {
    is_ident_start(byte) || byte.is_ascii_digit()
}

/// Whether `word` starts at `at` as a whole, unmasked identifier.
fn word_at(bytes: &[u8], mask: &[bool], at: usize, word: &str) -> bool {
    let needle = word.as_bytes();
    let end = at + needle.len();
    end <= bytes.len()
        && &bytes[at..end] == needle
        && (at == 0 || !is_ident_continue(bytes[at - 1]))
        && (end == bytes.len() || !is_ident_continue(bytes[end]))
        && mask[at..end].iter().all(|&code| code)
}

/// Index just past the balanced `open`/`close` pair starting at `at`.
///
/// Returns `at` when it does not point at `open`, and the text length when the
/// pair is unbalanced.
fn skip_balanced(bytes: &[u8], mask: &[bool], at: usize, open: u8, close: u8) -> usize {
    if at >= bytes.len() || bytes[at] != open {
        return at;
    }
    let mut depth = 0usize;
    let mut i = at;
    while i < bytes.len() {
        if mask[i] {
            if bytes[i] == open {
                depth += 1;
            } else if bytes[i] == close {
                depth -= 1;
                if depth == 0 {
                    return i + 1;
                }
            }
        }
        i += 1;
    }
    bytes.len()
}

/// Direct subtypes of `sealed` declared in `text`, sorted.
///
/// Recognizes Kotlin `class Foo : Sealed()` / `object Foo : Sealed` and Java
/// `class Foo extends Sealed`. Nested subtypes of a subtype are not direct and
/// are therefore not returned.
pub fn sealed_subtypes(text: &str, sealed: &str) -> Vec<String> {
    let mask = code_mask(text);
    let bytes = text.as_bytes();
    let mut found = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if !mask[i] {
            i += 1;
            continue;
        }
        let keyword = if word_at(bytes, &mask, i, "class") {
            "class"
        } else if word_at(bytes, &mask, i, "object") {
            "object"
        } else {
            i += 1;
            continue;
        };
        let mut j = i + keyword.len();
        while j < bytes.len() && bytes[j].is_ascii_whitespace() {
            j += 1;
        }
        if j >= bytes.len() || !is_ident_start(bytes[j]) {
            i += 1;
            continue;
        }
        let name_start = j;
        while j < bytes.len() && is_ident_continue(bytes[j]) {
            j += 1;
        }
        let name = &text[name_start..j];

        // Skip type parameters and primary-constructor parameters: both may
        // contain `:` or brackets that are not the supertype clause.
        loop {
            while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            if j < bytes.len() && bytes[j] == b'<' {
                j = skip_balanced(bytes, &mask, j, b'<', b'>');
            } else if j < bytes.len() && bytes[j] == b'(' {
                j = skip_balanced(bytes, &mask, j, b'(', b')');
            } else {
                break;
            }
        }

        // Find the supertype marker without walking into the class body or the
        // next top-level declaration.
        let mut k = j;
        let mut marker = None;
        while k < bytes.len() && mask[k] {
            if word_at(bytes, &mask, k, "where")
                || word_at(bytes, &mask, k, "class")
                || word_at(bytes, &mask, k, "object")
                || word_at(bytes, &mask, k, "interface")
                || word_at(bytes, &mask, k, "fun")
                || word_at(bytes, &mask, k, "val")
                || word_at(bytes, &mask, k, "var")
            {
                break;
            }
            match bytes[k] {
                b'{' | b';' | b'=' => break,
                b'(' => k = skip_balanced(bytes, &mask, k, b'(', b')'),
                b'<' => k = skip_balanced(bytes, &mask, k, b'<', b'>'),
                b':' => {
                    marker = Some((k, 1));
                    break;
                }
                b'e' if word_at(bytes, &mask, k, "extends") => {
                    marker = Some((k, "extends".len()));
                    break;
                }
                _ => k += 1,
            }
        }
        if let Some((at, len)) = marker {
            if supertype_list_contains(text, &mask, at + len, sealed) {
                found.push(name.to_string());
            }
        }
        i += 1;
    }
    found.sort();
    found.dedup();
    found
}

/// Whether the supertype list starting at `k` contains `sealed` as an entry.
///
/// Only entries at the start of a comma-separated item count, so a type
/// mentioned inside another parent's generics or constructor arguments does not
/// make the declaration a direct subtype.
fn supertype_list_contains(text: &str, mask: &[bool], mut k: usize, sealed: &str) -> bool {
    let bytes = text.as_bytes();
    loop {
        while k < bytes.len() && bytes[k].is_ascii_whitespace() {
            k += 1;
        }
        if k >= bytes.len() || !mask[k] || bytes[k] == b'{' || bytes[k] == b';' {
            return false;
        }
        if word_at(bytes, mask, k, "where")
            || word_at(bytes, mask, k, "class")
            || word_at(bytes, mask, k, "object")
            || word_at(bytes, mask, k, "interface")
            || word_at(bytes, mask, k, "fun")
            || word_at(bytes, mask, k, "val")
            || word_at(bytes, mask, k, "var")
        {
            return false;
        }
        if bytes[k] == b'@' {
            k += 1;
            while k < bytes.len() && (is_ident_continue(bytes[k]) || bytes[k] == b'.') {
                k += 1;
            }
            while k < bytes.len() && bytes[k].is_ascii_whitespace() {
                k += 1;
            }
            if k < bytes.len() && bytes[k] == b'(' {
                k = skip_balanced(bytes, mask, k, b'(', b')');
            }
            continue;
        }
        let start = k;
        while k < bytes.len() && (is_ident_continue(bytes[k]) || bytes[k] == b'.') {
            k += 1;
        }
        if k == start {
            return false;
        }
        let name = &text[start..k];
        if name.rsplit('.').next() == Some(sealed) {
            return true;
        }
        // Skip this parent's generics and constructor arguments before the next
        // comma; a `by` delegate or `implements` clause ends the list.
        loop {
            while k < bytes.len() && bytes[k].is_ascii_whitespace() {
                k += 1;
            }
            if k < bytes.len() && bytes[k] == b'<' {
                k = skip_balanced(bytes, mask, k, b'<', b'>');
            } else if k < bytes.len() && bytes[k] == b'(' {
                k = skip_balanced(bytes, mask, k, b'(', b')');
            } else {
                break;
            }
        }
        while k < bytes.len() && bytes[k].is_ascii_whitespace() {
            k += 1;
        }
        if k < bytes.len() && bytes[k] == b',' {
            k += 1;
            continue;
        }
        return false;
    }
}

/// Branch labels already present in `when_text`, sorted.
///
/// Handles `is Foo ->`, multi-label `is Foo, is Bar ->`, enum-style `Foo ->`
/// and `else ->`. Smart-cast generics and call syntax are reduced to the type
/// name so labels compare directly with subtype names.
pub fn existing_branches(when_text: &str) -> Vec<String> {
    let mask = code_mask(when_text);
    let bytes = when_text.as_bytes();
    let mut labels = Vec::new();
    let mut line_start = 0;
    while line_start <= bytes.len() {
        let line_end = when_text[line_start..]
            .find('\n')
            .map(|offset| line_start + offset)
            .unwrap_or(bytes.len());
        let mut arrow = None;
        let mut i = line_start;
        while i + 1 < line_end {
            if mask[i] && bytes[i] == b'-' && bytes[i + 1] == b'>' {
                arrow = Some(i);
                break;
            }
            i += 1;
        }
        if let Some(arrow) = arrow {
            for segment in when_text[line_start..arrow].split(',') {
                if let Some(label) = branch_label(segment) {
                    labels.push(label);
                }
            }
        }
        if line_end >= bytes.len() {
            break;
        }
        line_start = line_end + 1;
    }
    labels.sort();
    labels.dedup();
    labels
}

/// One branch label from the text before a `->`, if it names a branch.
fn branch_label(segment: &str) -> Option<String> {
    let segment = segment.trim();
    if segment.is_empty() {
        return None;
    }
    let candidate = match segment.strip_prefix("is ") {
        Some(rest) => rest.trim(),
        None => {
            // Ranges and negated checks are conditions, not labels.
            if segment.starts_with('!') || segment.starts_with("in ") || segment.starts_with("!in ")
            {
                return None;
            }
            segment
        }
    };
    let cut = candidate
        .find(|c: char| c == '<' || c == '(' || c.is_whitespace())
        .unwrap_or(candidate.len());
    let label = &candidate[..cut];
    if label.is_empty() || matches!(label, "null" | "true" | "false" | "in") {
        return None;
    }
    // A label is a (possibly qualified) identifier; reject expressions.
    if !label
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.' || c == '$')
    {
        return None;
    }
    Some(label.to_string())
}

/// Subtypes that have no branch yet, sorted.
pub fn missing_branches(subtypes: &[String], existing: &[String]) -> Vec<String> {
    let mut missing: Vec<String> = subtypes
        .iter()
        .filter(|subtype| !existing.contains(subtype))
        .cloned()
        .collect();
    missing.sort();
    missing.dedup();
    missing
}

/// Insert `is X -> TODO()` lines for `missing` before the final closing brace.
///
/// Existing lines are never rewritten. A `when` that already has an `else`
/// branch is returned unchanged: branches after `else` would be unreachable.
pub fn add_branches(when_text: &str, missing: &[String]) -> String {
    if missing.is_empty()
        || existing_branches(when_text)
            .iter()
            .any(|label| label == "else")
    {
        return when_text.to_string();
    }
    // Deduplicate while preserving the caller's order.
    let mut names: Vec<&str> = Vec::new();
    for name in missing {
        if !names.contains(&name.as_str()) {
            names.push(name.as_str());
        }
    }
    let newline = if when_text.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let Some(close) = when_text.rfind('}') else {
        // No `when` body to extend: append the branches at the end.
        let mut out = when_text.to_string();
        if !out.is_empty() && !out.ends_with('\n') {
            out.push_str(newline);
        }
        for name in names {
            out.push_str("    is ");
            out.push_str(name);
            out.push_str(" -> TODO()");
            out.push_str(newline);
        }
        return out;
    };

    let line_start = when_text[..close].rfind('\n').map(|at| at + 1).unwrap_or(0);
    let before_brace = &when_text[line_start..close];
    let brace_on_own_line = before_brace.chars().all(|c| c == ' ' || c == '\t');
    let brace_indent: String = before_brace
        .chars()
        .take_while(|c| *c == ' ' || *c == '\t')
        .collect();
    let branch_indent =
        first_branch_indent(when_text).unwrap_or_else(|| format!("{}    ", brace_indent));

    let mut inserted = String::new();
    if !brace_on_own_line {
        // The brace shares a line with the last branch: start the new branches
        // on their own line and leave the brace after them.
        inserted.push_str(newline);
    }
    for name in names {
        inserted.push_str(&branch_indent);
        inserted.push_str("is ");
        inserted.push_str(name);
        inserted.push_str(" -> TODO()");
        inserted.push_str(newline);
    }

    let insert_at = if brace_on_own_line { line_start } else { close };
    let mut out = String::with_capacity(when_text.len() + inserted.len());
    out.push_str(&when_text[..insert_at]);
    out.push_str(&inserted);
    out.push_str(&when_text[insert_at..]);
    out
}

/// Indentation of the first real branch line, used for inserted branches.
fn first_branch_indent(text: &str) -> Option<String> {
    let mask = code_mask(text);
    let bytes = text.as_bytes();
    let mut line_start = 0;
    while line_start < bytes.len() {
        let line_end = text[line_start..]
            .find('\n')
            .map(|offset| line_start + offset)
            .unwrap_or(bytes.len());
        let mut arrow = None;
        let mut i = line_start;
        while i + 1 < line_end {
            if mask[i] && bytes[i] == b'-' && bytes[i + 1] == b'>' {
                arrow = Some(i);
                break;
            }
            i += 1;
        }
        if let Some(arrow) = arrow {
            let prefix = text[line_start..arrow].trim_end();
            let trimmed = prefix.trim_start();
            // Ignore lambda arrows: a branch label has no call or block before
            // its first `->`.
            let looks_like_branch = trimmed.starts_with("is ")
                || trimmed.starts_with("else")
                || (!trimmed.contains('{')
                    && !trimmed.contains('(')
                    && branch_label(trimmed).is_some());
            if looks_like_branch {
                return Some(
                    text[line_start..line_end]
                        .chars()
                        .take_while(|c| *c == ' ' || *c == '\t')
                        .collect(),
                );
            }
        }
        if line_end >= bytes.len() {
            break;
        }
        line_start = line_end + 1;
    }
    None
}

/// Whether every subtype has a branch, or an `else` branch covers the rest.
pub fn is_exhaustive(subtypes: &[String], existing: &[String]) -> bool {
    if existing.iter().any(|label| label == "else") {
        return true;
    }
    subtypes.iter().all(|subtype| existing.contains(subtype))
}

/// Human-readable result of a completion, e.g. `2 branch(es) added`.
pub fn summary(missing: &[String]) -> String {
    format!("{} branch(es) added", missing.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| item.to_string()).collect()
    }

    #[test]
    fn subtypes_direct_only() {
        let source = "\
sealed class Shape
class Circle : Shape()
class Square : Shape()
class Rounded : Circle()
class Holder(val shape: Shape) : Base()
class Weird : Base(Shape())
// class Fake : Shape()
";
        assert_eq!(
            sealed_subtypes(source, "Shape"),
            names(&["Circle", "Square"])
        );
    }

    #[test]
    fn subtype_via_extends() {
        let source = "\
class Triangle extends Shape
class Diamond extends Base
class Mixed : Base(), Shape
";
        assert_eq!(
            sealed_subtypes(source, "Shape"),
            names(&["Mixed", "Triangle"])
        );
    }

    #[test]
    fn subtype_objects() {
        let source = "\
sealed interface Event
object Ping : Event
data class Pong(val n: Int) : Event
";
        assert_eq!(sealed_subtypes(source, "Event"), names(&["Ping", "Pong"]));
    }

    #[test]
    fn existing_branches_multi_label_and_enum() {
        let when_text = "\
when (shape) {
    is Circle, is Square -> draw()
    Triangle -> drawTriangle()
    else -> fallback()
}";
        assert_eq!(
            existing_branches(when_text),
            names(&["Circle", "Square", "Triangle", "else"])
        );
    }

    #[test]
    fn missing() {
        let subtypes = names(&["Circle", "Square", "Triangle"]);
        let existing = names(&["Circle"]);
        assert_eq!(
            missing_branches(&subtypes, &existing),
            names(&["Square", "Triangle"])
        );
    }

    #[test]
    fn add_branches_keeps_bodies() {
        let when_text = "\
when (shape) {
    is Circle -> drawCircle()
    is Square -> {
        log()
        drawSquare()
    }
}";
        let out = add_branches(when_text, &names(&["Triangle"]));
        assert_eq!(
            out,
            "\
when (shape) {
    is Circle -> drawCircle()
    is Square -> {
        log()
        drawSquare()
    }
    is Triangle -> TODO()
}"
        );
        for line in when_text.lines() {
            assert!(out.contains(line), "lost line: {line}");
        }
    }

    #[test]
    fn add_branches_with_else_is_unchanged() {
        let when_text = "\
when (shape) {
    is Circle -> draw()
    else -> fallback()
}";
        assert_eq!(add_branches(when_text, &names(&["Square"])), when_text);
    }

    #[test]
    fn exhaustive_with_else() {
        assert!(is_exhaustive(
            &names(&["Circle", "Square"]),
            &names(&["else"])
        ));
        assert!(is_exhaustive(
            &names(&["Circle"]),
            &names(&["Circle", "else"])
        ));
    }

    #[test]
    fn not_exhaustive() {
        assert!(!is_exhaustive(
            &names(&["Circle", "Square"]),
            &names(&["Circle"])
        ));
        assert!(!is_exhaustive(&names(&["Circle"]), &[]));
        assert!(is_exhaustive(&names(&["Circle"]), &names(&["Circle"])));
    }

    #[test]
    fn summary_counts_missing() {
        assert_eq!(summary(&names(&["A", "B"])), "2 branch(es) added");
        assert_eq!(summary(&names(&["A"])), "1 branch(es) added");
    }

    #[test]
    fn empty_inputs() {
        assert!(sealed_subtypes("", "Shape").is_empty());
        assert!(existing_branches("").is_empty());
        assert!(missing_branches(&[], &[]).is_empty());
        assert_eq!(add_branches("", &[]), "");
        assert!(is_exhaustive(&[], &[]));
        assert_eq!(summary(&[]), "0 branch(es) added");
    }
}
