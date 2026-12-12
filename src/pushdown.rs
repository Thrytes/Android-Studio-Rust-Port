//! Push members down refactor support.
//!
//! Moves one member from a parent class into every subclass that does not
//! already declare it, and reports call sites that stop resolving once the
//! member leaves the parent. The parser only balances braces and skips
//! strings/comments: it is deliberately lighter than a Java front end so an
//! editor can run it on every keystroke.

/// One member of a class body: its declared name and its source block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    pub name: String,
    pub block: String,
}

/// True for the first byte of an ASCII identifier.
fn is_ident_start(byte: u8) -> bool {
    byte == b'_' || byte.is_ascii_alphabetic()
}

/// True for the remaining bytes of an ASCII identifier.
fn is_ident_continue(byte: u8) -> bool {
    byte == b'_' || byte.is_ascii_alphanumeric()
}

/// Byte index just past the identifier that starts at `start`.
fn ident_end(text: &str, start: usize) -> usize {
    let bytes = text.as_bytes();
    let mut index = start;
    while index < bytes.len() && is_ident_continue(bytes[index]) {
        index += 1;
    }
    index
}

/// Identifier that starts at `index`, if any.
fn word_at(text: &str, index: usize) -> Option<&str> {
    let bytes = text.as_bytes();
    if index >= bytes.len() || !is_ident_start(bytes[index]) {
        return None;
    }
    Some(&text[index..ident_end(text, index)])
}

/// Index just past a `//` comment that starts at `start`.
fn skip_line_comment(text: &str, start: usize) -> usize {
    match text[start..].find('\n') {
        Some(offset) => start + offset + 1,
        None => text.len(),
    }
}

/// Index just past a `/* ... */` comment that starts at `start`.
fn skip_block_comment(text: &str, start: usize) -> usize {
    match text[start + 2..].find("*/") {
        Some(offset) => start + 2 + offset + 2,
        None => text.len(),
    }
}

/// Index just past the string or char literal that starts at `start`.
fn skip_quoted(text: &str, start: usize) -> usize {
    let bytes = text.as_bytes();
    let quote = bytes[start];
    let mut index = start + 1;
    while index < bytes.len() {
        match bytes[index] {
            // An escaped quote belongs to the literal, not to its end.
            b'\\' => index += 2,
            byte if byte == quote => return index + 1,
            _ => index += 1,
        }
    }
    bytes.len()
}

/// Skip whitespace and comments.
fn skip_noise(text: &str, mut index: usize) -> usize {
    let bytes = text.as_bytes();
    while index < bytes.len() {
        match bytes[index] {
            b' ' | b'\t' | b'\r' | b'\n' => index += 1,
            b'/' if bytes.get(index + 1) == Some(&b'/') => index = skip_line_comment(text, index),
            b'/' if bytes.get(index + 1) == Some(&b'*') => index = skip_block_comment(text, index),
            _ => break,
        }
    }
    index
}

/// Index of the delimiter that closes the one at `open`, or `None`.
fn matching_delimiter(text: &str, open: usize, opener: u8, closer: u8) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut depth = 0usize;
    let mut index = open;
    while index < bytes.len() {
        match bytes[index] {
            b'/' if bytes.get(index + 1) == Some(&b'/') => index = skip_line_comment(text, index),
            b'/' if bytes.get(index + 1) == Some(&b'*') => index = skip_block_comment(text, index),
            b'"' | b'\'' => index = skip_quoted(text, index),
            byte if byte == opener => {
                depth += 1;
                index += 1;
            }
            byte if byte == closer => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(index);
                }
                index += 1;
            }
            _ => index += 1,
        }
    }
    None
}

/// Index of the `}` that closes the `{` at `open`.
fn matching_brace(text: &str, open: usize) -> Option<usize> {
    matching_delimiter(text, open, b'{', b'}')
}

/// Byte span of the first `class` body: `(open brace, closing brace)`.
fn class_body_span(text: &str) -> Option<(usize, usize)> {
    let bytes = text.as_bytes();
    let mut index = 0;
    let mut in_class = false;
    while index < bytes.len() {
        match bytes[index] {
            b'/' if bytes.get(index + 1) == Some(&b'/') => index = skip_line_comment(text, index),
            b'/' if bytes.get(index + 1) == Some(&b'*') => index = skip_block_comment(text, index),
            b'"' | b'\'' => index = skip_quoted(text, index),
            byte if is_ident_start(byte) => {
                let end = ident_end(text, index);
                if !in_class && &text[index..end] == "class" {
                    in_class = true;
                }
                index = end;
            }
            b'{' if in_class => return Some((index, matching_brace(text, index)?)),
            _ => index += 1,
        }
    }
    None
}

/// Members of the first class body together with their trimmed byte spans.
fn member_spans(text: &str) -> Vec<(Member, usize, usize)> {
    let Some((body_open, body_close)) = class_body_span(text) else {
        return Vec::new();
    };
    let bytes = text.as_bytes();
    let mut members = Vec::new();
    let mut index = body_open + 1;
    while index < body_close {
        index = skip_noise(text, index);
        if index >= body_close {
            break;
        }
        let start = index;
        let mut brace_depth = 0usize;
        let mut paren_depth = 0usize;
        let mut end = None;
        while index < body_close {
            match bytes[index] {
                b'/' if bytes.get(index + 1) == Some(&b'/') => {
                    index = skip_line_comment(text, index)
                }
                b'/' if bytes.get(index + 1) == Some(&b'*') => {
                    index = skip_block_comment(text, index)
                }
                b'"' | b'\'' => index = skip_quoted(text, index),
                b'{' => {
                    brace_depth += 1;
                    index += 1;
                }
                b'}' => {
                    brace_depth = brace_depth.saturating_sub(1);
                    index += 1;
                    if brace_depth == 0 {
                        // A block just closed. It ends the member unless the
                        // next token continues the same statement.
                        let next = skip_noise(text, index);
                        if bytes.get(next) == Some(&b';') {
                            index = next + 1;
                            end = Some(index);
                            break;
                        }
                        if matches!(
                            word_at(text, next),
                            Some("else" | "catch" | "finally" | "while")
                        ) {
                            index = next;
                            continue;
                        }
                        end = Some(index);
                        break;
                    }
                }
                b'(' => {
                    paren_depth += 1;
                    index += 1;
                }
                b')' => {
                    paren_depth = paren_depth.saturating_sub(1);
                    index += 1;
                }
                b';' if brace_depth == 0 && paren_depth == 0 => {
                    index += 1;
                    end = Some(index);
                    break;
                }
                _ => index += 1,
            }
        }
        let end = end.unwrap_or(index.min(body_close));
        let raw = &text[start..end];
        let block = raw.trim();
        if !block.is_empty() {
            if let Some(name) = member_name(block) {
                // Keep spans tight so removal does not leave blank lines.
                let trimmed_end = start + raw.trim_end().len();
                members.push((
                    Member {
                        name,
                        block: block.to_string(),
                    },
                    start,
                    trimmed_end,
                ));
            }
        }
        if index <= start {
            index = start + 1;
        }
    }
    members
}

/// Drop leading annotations such as `@Override` or `@SuppressWarnings("x")`.
fn strip_annotations(mut text: &str) -> &str {
    loop {
        let start = text.trim_start();
        if !start.starts_with('@') {
            return start;
        }
        let after_at = &start[1..];
        let name_end = after_at
            .find(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '_' || ch == '.'))
            .unwrap_or(after_at.len());
        let mut rest = &after_at[name_end..];
        let trimmed = rest.trim_start();
        if trimmed.starts_with('(') {
            if let Some(close) = matching_delimiter(trimmed, 0, b'(', b')') {
                rest = &trimmed[close + 1..];
            }
        }
        text = rest;
    }
}

/// Identifier that ends just before `position`, skipping whitespace.
fn ident_before(text: &str, position: usize) -> Option<&str> {
    let bytes = text.as_bytes();
    let mut end = position;
    while end > 0 && bytes[end - 1].is_ascii_whitespace() {
        end -= 1;
    }
    let mut start = end;
    while start > 0 && is_ident_continue(bytes[start - 1]) {
        start -= 1;
    }
    if start < end && is_ident_start(bytes[start]) {
        Some(&text[start..end])
    } else {
        None
    }
}

/// Last identifier that starts before `position`.
fn last_ident_before(text: &str, position: usize) -> Option<&str> {
    let bytes = text.as_bytes();
    let mut last = None;
    let mut index = 0;
    while index < position {
        if is_ident_start(bytes[index]) {
            let end = ident_end(text, index).min(position);
            last = Some(&text[index..end]);
            index = end;
        } else {
            index += 1;
        }
    }
    last
}

/// Declared name of a member block.
fn member_name(block: &str) -> Option<String> {
    let text = strip_annotations(block);
    let bytes = text.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'/' if bytes.get(index + 1) == Some(&b'/') => index = skip_line_comment(text, index),
            b'/' if bytes.get(index + 1) == Some(&b'*') => index = skip_block_comment(text, index),
            b'"' | b'\'' => index = skip_quoted(text, index),
            // A parameter list means a method or constructor: its name sits
            // right before the opening parenthesis.
            b'(' => return ident_before(text, index).map(str::to_string),
            // A field: the declarator is the last identifier before `=`/`;`.
            b'=' | b';' | b'{' => return last_ident_before(text, index).map(str::to_string),
            _ => index += 1,
        }
    }
    last_ident_before(text, text.len()).map(str::to_string)
}

/// Remove `start..end`, taking the whole line when the member owns it.
fn remove_span(text: &str, start: usize, end: usize) -> String {
    let line_start = text[..start].rfind('\n').map_or(0, |offset| offset + 1);
    let start = if text[line_start..start].trim().is_empty() {
        line_start
    } else {
        start
    };
    let line_end = text[end..]
        .find('\n')
        .map_or(text.len(), |offset| end + offset + 1);
    let end = if text[end..line_end].trim().is_empty() {
        line_end
    } else {
        end
    };
    let mut out = String::with_capacity(text.len() - (end - start));
    out.push_str(&text[..start]);
    out.push_str(&text[end..]);
    out
}

/// Indentation used by the first member of a class body.
fn member_indent(class_text: &str) -> String {
    let Some((open, close)) = class_body_span(class_text) else {
        return "    ".to_string();
    };
    for line in class_text[open + 1..close].lines() {
        if line.trim().is_empty() {
            continue;
        }
        return line
            .chars()
            .take_while(|ch| *ch == ' ' || *ch == '\t')
            .collect();
    }
    "    ".to_string()
}

/// Re-indent a member block so it sits at `indent` inside its new class.
fn reindent(block: &str, indent: &str) -> String {
    let mut lines = block.lines();
    let Some(first) = lines.next() else {
        return String::new();
    };
    let rest: Vec<&str> = lines.collect();
    // Continuation lines keep their relative nesting once the parent's base
    // indentation is stripped.
    let common = rest
        .iter()
        .filter(|line| !line.trim().is_empty())
        .map(|line| line.len() - line.trim_start().len())
        .min()
        .unwrap_or(0);
    let mut out = String::new();
    out.push_str(indent);
    out.push_str(first.trim_end());
    for line in rest {
        out.push('\n');
        if line.trim().is_empty() {
            continue;
        }
        out.push_str(indent);
        out.push_str(&line[common..]);
    }
    out
}

/// Insert `block` just before the closing brace of the first class body.
fn insert_member(class_text: &str, block: &str) -> String {
    let Some((_, close)) = class_body_span(class_text) else {
        // Not a class body: append so the member is still present.
        let mut out = class_text.to_string();
        if !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
        out.push_str(block);
        out.push('\n');
        return out;
    };
    let indent = member_indent(class_text);
    let mut out = class_text[..close].to_string();
    while out.ends_with(' ') || out.ends_with('\t') {
        out.pop();
    }
    if !out.ends_with('\n') {
        out.push('\n');
    }
    out.push_str(&reindent(block, &indent));
    out.push('\n');
    out.push_str(&class_text[close..]);
    out
}

/// Members of the first class body, sorted by name.
pub fn parse(text: &str) -> Vec<Member> {
    let mut members: Vec<Member> = member_spans(text)
        .into_iter()
        .map(|(member, _, _)| member)
        .collect();
    members.sort_by(|a, b| a.name.cmp(&b.name));
    members
}

/// Child class names that already declare `name` (a conflict).
pub fn child_has(children: &[(String, String)], name: &str) -> Vec<String> {
    children
        .iter()
        .filter(|(_, text)| parse(text).iter().any(|member| member.name == name))
        .map(|(class, _)| class.clone())
        .collect()
}

/// Remove `name` from the parent and add it to every child without it.
///
/// Returns `None` when the parent has no such member. Children keep their
/// input order; a child that already declares the member is left untouched.
pub fn push_down(
    parent_text: &str,
    children: &[(String, String)],
    name: &str,
) -> Option<(String, Vec<(String, String)>)> {
    let (member, start, end) = member_spans(parent_text)
        .into_iter()
        .find(|(member, _, _)| member.name == name)?;
    let parent = remove_span(parent_text, start, end);
    let children = children
        .iter()
        .map(|(class, text)| {
            if parse(text).iter().any(|existing| existing.name == name) {
                (class.clone(), text.clone())
            } else {
                (class.clone(), insert_member(text, &member.block))
            }
        })
        .collect();
    Some((parent, children))
}

/// True when a call receiver names one of the child classes.
fn is_child_receiver(receiver: &str, child_names: &[String]) -> bool {
    let receiver = receiver.trim();
    child_names.iter().any(|child| {
        receiver
            .strip_prefix(child.as_str())
            .map_or(false, |rest| {
                // Reject `ChildAB` for child `ChildA`, accept `ChildA.foo()`.
                rest.is_empty() || !is_ident_continue(rest.as_bytes()[0])
            })
    })
}

/// Call sites that break once the member leaves the parent.
///
/// The third tuple field is the receiver as written at the call site
/// (`Parent` or `Parent.foo()`). A caller is invalid unless its receiver
/// names a child class, because the member no longer exists on the parent.
/// Results are `path:line` strings, sorted.
pub fn invalid_callers(
    callers: &[(String, usize, String)],
    child_names: &[String],
) -> Vec<String> {
    let mut invalid: Vec<String> = callers
        .iter()
        .filter(|(_, _, receiver)| !is_child_receiver(receiver, child_names))
        .map(|(path, line, _)| format!("{path}:{line}"))
        .collect();
    invalid.sort();
    invalid
}

/// One-line result shown after a push-down operation.
pub fn summary(pushed: usize, invalid: usize) -> String {
    format!("pushed into {pushed} class(es), {invalid} caller(s) become invalid")
}

#[cfg(test)]
mod tests {
    use super::*;

    const PARENT: &str =
        "class Parent {\n    void greet() {\n        say(\"hi\");\n    }\n    int count = 1;\n}\n";

    fn member_names(text: &str) -> Vec<String> {
        parse(text)
            .into_iter()
            .map(|member| member.name)
            .collect()
    }

    #[test]
    fn parse_reads_members_of_the_first_class_body() {
        let members = parse(PARENT);
        assert_eq!(
            members
                .iter()
                .map(|member| member.name.as_str())
                .collect::<Vec<_>>(),
            ["count", "greet"]
        );
        assert_eq!(members[0].block, "int count = 1;");
        assert!(members[1].block.starts_with("void greet()"));
        assert!(members[1].block.ends_with('}'));
    }

    #[test]
    fn child_has_reports_conflicts() {
        let children = vec![
            (
                "ChildA".to_string(),
                "class ChildA {\n    void greet() {\n    }\n}\n".to_string(),
            ),
            ("ChildB".to_string(), "class ChildB {\n}\n".to_string()),
        ];
        assert_eq!(child_has(&children, "greet"), vec!["ChildA".to_string()]);
        assert!(child_has(&children, "missing").is_empty());
    }

    #[test]
    fn push_down_moves_member_into_every_child() {
        let parent = "class Parent {\n    void greet() {\n    }\n}\n";
        let children = vec![
            ("ChildA".to_string(), "class ChildA {\n}\n".to_string()),
            ("ChildB".to_string(), "class ChildB {\n}\n".to_string()),
        ];
        let (new_parent, new_children) =
            push_down(parent, &children, "greet").expect("member exists");
        assert!(!new_parent.contains("greet"));
        assert_eq!(new_children.len(), 2);
        for (name, text) in &new_children {
            assert_eq!(member_names(text), vec!["greet".to_string()], "{name}");
        }
    }

    #[test]
    fn push_down_skips_children_that_define_member() {
        let parent = "class Parent {\n    void greet() {\n    }\n}\n";
        let existing = "class ChildA {\n    void greet() {\n    }\n}\n";
        let children = vec![
            ("ChildA".to_string(), existing.to_string()),
            ("ChildB".to_string(), "class ChildB {\n}\n".to_string()),
        ];
        let (_, new_children) = push_down(parent, &children, "greet").expect("member exists");
        assert_eq!(new_children[0].1, existing);
        assert_eq!(member_names(&new_children[1].1), vec!["greet".to_string()]);
    }

    #[test]
    fn push_down_missing_member_returns_none() {
        assert!(push_down("class Parent {\n}\n", &[], "absent").is_none());
        assert!(push_down("", &[], "absent").is_none());
    }

    #[test]
    fn invalid_callers_flags_parent_typed_calls_only() {
        let callers = vec![
            ("Main.java".to_string(), 12, "Parent".to_string()),
            ("Main.java".to_string(), 20, "ChildA".to_string()),
            ("Other.java".to_string(), 3, "Parent.foo()".to_string()),
            ("Other.java".to_string(), 9, "ChildB.foo()".to_string()),
        ];
        let invalid = invalid_callers(&callers, &["ChildA".to_string(), "ChildB".to_string()]);
        assert_eq!(invalid, vec!["Main.java:12", "Other.java:3"]);
    }

    #[test]
    fn summary_counts_pushes_and_breakages() {
        assert_eq!(
            summary(2, 3),
            "pushed into 2 class(es), 3 caller(s) become invalid"
        );
    }

    #[test]
    fn empty_inputs_are_handled() {
        assert!(parse("").is_empty());
        assert!(parse("class Empty {\n}\n").is_empty());
        assert!(child_has(&[], "greet").is_empty());
        assert!(invalid_callers(&[], &[]).is_empty());
        assert_eq!(
            summary(0, 0),
            "pushed into 0 class(es), 0 caller(s) become invalid"
        );
    }
}
