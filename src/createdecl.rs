//! Create declaration from usage (parity item RS-497).
//!
//! The editor hands this module a cursor offset. `parse_call` finds the call
//! under the cursor, `infer_param_types` guesses parameter types from the
//! argument expressions, and `insert` puts a typed stub into the owning class.
//!
//! Offsets are character offsets, not byte offsets, because that is what the
//! editor's caret exposes. All scanning is done over `Vec<char>` so non-ASCII
//! source text cannot shift an offset.

/// A class body found in source text. `open` and `close` are character offsets
/// of the braces, so `open < offset < close` means the offset is inside.
struct ClassBody {
    name: String,
    open: usize,
    close: usize,
}

fn is_ident_start(ch: char) -> bool {
    ch.is_alphabetic() || ch == '_' || ch == '$'
}

fn is_ident_part(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_' || ch == '$'
}

/// Read an identifier beginning at `start`.
fn word_at(chars: &[char], start: usize) -> String {
    let mut end = start;
    while end < chars.len() && is_ident_part(chars[end]) {
        end += 1;
    }
    chars[start..end].iter().collect()
}

/// Mark every character that is code. Strings, char literals and comments are
/// masked out so braces, commas and parentheses inside them are ignored.
fn code_mask(chars: &[char]) -> Vec<bool> {
    let mut mask = vec![true; chars.len()];
    let mut index = 0;
    while index < chars.len() {
        match chars[index] {
            '"' if index + 2 < chars.len()
                && chars[index + 1] == '"'
                && chars[index + 2] == '"' =>
            {
                // Kotlin/Java text block: keep looking for the closing triple.
                mask[index] = false;
                mask[index + 1] = false;
                mask[index + 2] = false;
                index += 3;
                while index < chars.len() {
                    if index + 2 < chars.len()
                        && chars[index] == '"'
                        && chars[index + 1] == '"'
                        && chars[index + 2] == '"'
                    {
                        mask[index] = false;
                        mask[index + 1] = false;
                        mask[index + 2] = false;
                        index += 3;
                        break;
                    }
                    mask[index] = false;
                    index += 1;
                }
            }
            '"' | '\'' => index = mask_quoted(chars, &mut mask, index),
            '/' if index + 1 < chars.len() && chars[index + 1] == '/' => {
                while index < chars.len() && chars[index] != '\n' {
                    mask[index] = false;
                    index += 1;
                }
            }
            '/' if index + 1 < chars.len() && chars[index + 1] == '*' => {
                mask[index] = false;
                mask[index + 1] = false;
                index += 2;
                while index < chars.len() {
                    if index + 1 < chars.len() && chars[index] == '*' && chars[index + 1] == '/' {
                        mask[index] = false;
                        mask[index + 1] = false;
                        index += 2;
                        break;
                    }
                    mask[index] = false;
                    index += 1;
                }
            }
            _ => index += 1,
        }
    }
    mask
}

/// Mask one quoted literal and return the index after its closing quote.
fn mask_quoted(chars: &[char], mask: &mut [bool], start: usize) -> usize {
    let quote = chars[start];
    mask[start] = false;
    let mut index = start + 1;
    while index < chars.len() {
        if chars[index] == '\\' && index + 1 < chars.len() {
            mask[index] = false;
            mask[index + 1] = false;
            index += 2;
            continue;
        }
        mask[index] = false;
        if chars[index] == quote {
            return index + 1;
        }
        index += 1;
    }
    index
}

fn char_slice(chars: &[char], start: usize, end: usize) -> String {
    chars[start..end].iter().collect()
}

/// Words that introduce a declaration rather than a call. `if (x)` is not an
/// unresolved function, so it must not produce a stub.
fn is_call_keyword(word: &str) -> bool {
    matches!(
        word,
        "if" | "for"
            | "while"
            | "when"
            | "catch"
            | "switch"
            | "synchronized"
            | "return"
            | "throw"
            | "else"
            | "do"
            | "try"
    )
}

/// Name immediately before `open`, or `None` for grouping parentheses and
/// control-flow keywords. Only the final segment of `receiver.name` is kept:
/// that is the declaration that would actually be created.
fn callee_name(chars: &[char], open: usize) -> Option<(usize, String)> {
    let mut end = open;
    while end > 0 && chars[end - 1].is_whitespace() {
        end -= 1;
    }
    if end == 0 || !is_ident_part(chars[end - 1]) {
        return None;
    }

    let mut start = end;
    while start > 0 && is_ident_part(chars[start - 1]) {
        start -= 1;
    }
    if !is_ident_start(chars[start]) {
        return None;
    }

    let name = char_slice(chars, start, end);
    if is_call_keyword(&name) {
        return None;
    }

    // `fun foo(` and `class Foo(` are declarations, not usages.
    let mut before = start;
    while before > 0 && chars[before - 1].is_whitespace() {
        before -= 1;
    }
    if before > 0 && is_ident_part(chars[before - 1]) {
        let mut previous_start = before;
        while previous_start > 0 && is_ident_part(chars[previous_start - 1]) {
            previous_start -= 1;
        }
        let previous = char_slice(chars, previous_start, before);
        if matches!(
            previous.as_str(),
            "fun" | "class" | "interface" | "object" | "constructor" | "enum" | "annotation"
        ) {
            return None;
        }
    }

    Some((start, name))
}

/// Split the arguments between `open` and `close`, ignoring commas nested in
/// calls, lists, lambdas, strings or comments.
fn split_args(chars: &[char], mask: &[bool], open: usize, close: usize) -> Vec<String> {
    let mut args = Vec::new();
    let mut start = open + 1;
    let mut parens = 0i32;
    let mut brackets = 0i32;
    let mut braces = 0i32;

    for index in open + 1..close {
        if !mask[index] {
            continue;
        }
        match chars[index] {
            '(' => parens += 1,
            ')' => parens = (parens - 1).max(0),
            '[' => brackets += 1,
            ']' => brackets = (brackets - 1).max(0),
            '{' => braces += 1,
            '}' => braces = (braces - 1).max(0),
            ',' if parens == 0 && brackets == 0 && braces == 0 => {
                let arg = char_slice(chars, start, index).trim().to_string();
                if !arg.is_empty() {
                    args.push(arg);
                }
                start = index + 1;
            }
            _ => {}
        }
    }

    let tail = char_slice(chars, start, close).trim().to_string();
    if !tail.is_empty() {
        args.push(tail);
    }
    args
}

/// Parse the innermost call containing `offset`.
///
/// Returns the call name and its top-level argument expressions. A position
/// outside every call, including the position just after a closing `)`, gives
/// `None`.
pub fn parse_call(text: &str, offset: usize) -> Option<(String, Vec<String>)> {
    let chars: Vec<char> = text.chars().collect();
    if offset > chars.len() {
        return None;
    }
    let mask = code_mask(&chars);

    let mut stack = Vec::new();
    let mut best: Option<(usize, usize, usize, String)> = None;
    for index in 0..chars.len() {
        if !mask[index] {
            continue;
        }
        match chars[index] {
            '(' => stack.push(index),
            ')' => {
                if let Some(open) = stack.pop() {
                    if let Some((start, name)) = callee_name(&chars, open) {
                        let end = index + 1;
                        if start <= offset && offset < end {
                            let span = end - start;
                            let replace =
                                best.as_ref().is_none_or(|(best_start, best_end, _, _)| {
                                    span < best_end - best_start
                                });
                            if replace {
                                best = Some((start, end, open, name));
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }

    let (_, end, open, name) = best?;
    Some((name, split_args(&chars, &mask, open, end - 1)))
}

/// Whether `arg` is one complete quoted string or character literal. A
/// concatenation such as `"a" + "b"` starts and ends with a quote but is not a
/// literal, so it stays `Any`.
fn is_quoted(arg: &str) -> bool {
    let chars: Vec<char> = arg.chars().collect();
    if chars.len() < 2 {
        return false;
    }
    let quote = chars[0];
    if quote != '"' && quote != '\'' {
        return false;
    }
    if quote == '"' && chars.len() >= 6 && chars[1] == '"' && chars[2] == '"' {
        return chars.ends_with(&['"', '"', '"']);
    }
    let mut index = 1;
    while index < chars.len() {
        if chars[index] == '\\' {
            index += 2;
            continue;
        }
        if chars[index] == quote {
            return index == chars.len() - 1;
        }
        index += 1;
    }
    false
}

fn has_digits(text: &str, is_digit: impl Fn(char) -> bool) -> bool {
    let mut any = false;
    for ch in text.chars() {
        if ch == '_' {
            continue;
        }
        if !is_digit(ch) {
            return false;
        }
        any = true;
    }
    any
}

/// Integer literal in decimal, hex or binary form, with optional sign and
/// Kotlin/Java width suffixes.
fn is_integer(arg: &str) -> bool {
    let mut text = arg.trim();
    if text.starts_with('+') || text.starts_with('-') {
        text = &text[1..];
    }
    while let Some(last) = text.chars().last() {
        if matches!(last, 'l' | 'L' | 'u' | 'U') {
            text = &text[..text.len() - last.len_utf8()];
        } else {
            break;
        }
    }
    if text.is_empty() {
        return false;
    }
    if let Some(rest) = text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
        return has_digits(rest, |ch| ch.is_ascii_hexdigit());
    }
    if let Some(rest) = text.strip_prefix("0b").or_else(|| text.strip_prefix("0B")) {
        return has_digits(rest, |ch| ch == '0' || ch == '1');
    }
    has_digits(text, |ch| ch.is_ascii_digit())
}

/// Decimal literal with a fractional part or exponent.
fn is_double(arg: &str) -> bool {
    let mut text = arg.trim();
    if text.starts_with('+') || text.starts_with('-') {
        text = &text[1..];
    }
    let mut has_decimal_suffix = false;
    if let Some(last) = text.chars().last() {
        if matches!(last, 'f' | 'F' | 'd' | 'D') {
            has_decimal_suffix = true;
            text = &text[..text.len() - last.len_utf8()];
        }
    }
    if text.is_empty() || !text.chars().any(|ch| ch.is_ascii_digit()) {
        return false;
    }
    if !has_decimal_suffix && !text.contains('.') && !text.contains('e') && !text.contains('E') {
        return false;
    }
    let cleaned: String = text.chars().filter(|ch| *ch != '_').collect();
    cleaned.parse::<f64>().is_ok()
}

fn infer_type(arg: &str) -> String {
    let arg = arg.trim();
    if is_quoted(arg) {
        return "String".to_string();
    }
    if arg == "true" || arg == "false" {
        return "Boolean".to_string();
    }
    if is_integer(arg) {
        return "Int".to_string();
    }
    if is_double(arg) {
        return "Double".to_string();
    }
    "Any".to_string()
}

/// Infer a Kotlin type for every argument expression.
pub fn infer_param_types(args: &[String]) -> Vec<String> {
    args.iter().map(|arg| infer_type(arg)).collect()
}

fn parameter_name(index: usize) -> String {
    if index < 26 {
        ((b'a' + index as u8) as char).to_string()
    } else {
        format!("a{index}")
    }
}

/// Render a function stub, naming parameters `a`, `b`, ... in order.
pub fn stub(name: &str, params: &[String], return_type: &str) -> String {
    let rendered: Vec<String> = params
        .iter()
        .enumerate()
        .map(|(index, ty)| format!("{}: {}", parameter_name(index), ty))
        .collect();
    format!(
        "fun {}({}): {} {{}}",
        name,
        rendered.join(", "),
        return_type
    )
}

/// Whether this `class` token is really `Foo::class`.
fn is_class_reference(chars: &[char], start: usize) -> bool {
    let mut before = start;
    while before > 0 && chars[before - 1].is_whitespace() {
        before -= 1;
    }
    before >= 2 && chars[before - 1] == ':' && chars[before - 2] == ':'
}

fn next_identifier(chars: &[char], from: usize) -> Option<usize> {
    let mut index = from;
    while index < chars.len() && chars[index].is_whitespace() {
        index += 1;
    }
    if index < chars.len() && is_ident_start(chars[index]) {
        Some(index)
    } else {
        None
    }
}

/// Words that mean a bodyless class header has ended and a new declaration
/// has begun.
fn is_declaration_boundary(word: &str) -> bool {
    matches!(
        word,
        "fun"
            | "val"
            | "var"
            | "class"
            | "object"
            | "interface"
            | "enum"
            | "annotation"
            | "companion"
            | "init"
    )
}

/// Find the `{` that opens the class body, skipping constructor parameters,
/// generic arguments and annotations in the header.
fn find_body_open(chars: &[char], mask: &[bool], from: usize) -> Option<usize> {
    let mut parens = 0i32;
    let mut brackets = 0i32;
    let mut angles = 0i32;
    let mut index = from;
    while index < chars.len() {
        if !mask[index] {
            index += 1;
            continue;
        }
        match chars[index] {
            '(' => parens += 1,
            ')' => parens = (parens - 1).max(0),
            '[' => brackets += 1,
            ']' => brackets = (brackets - 1).max(0),
            '<' if parens == 0 && brackets == 0 => angles += 1,
            '>' if parens == 0 && brackets == 0 => angles = (angles - 1).max(0),
            '{' if parens == 0 && brackets == 0 && angles == 0 => return Some(index),
            ';' | '}' if parens == 0 && brackets == 0 && angles == 0 => return None,
            ch if parens == 0 && brackets == 0 && angles == 0 && is_ident_start(ch) => {
                let word = word_at(chars, index);
                if is_declaration_boundary(&word) {
                    return None;
                }
                index += word.chars().count();
                continue;
            }
            _ => {}
        }
        index += 1;
    }
    None
}

fn matching_brace(chars: &[char], mask: &[bool], open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for index in open..chars.len() {
        if !mask[index] {
            continue;
        }
        match chars[index] {
            '{' => depth += 1,
            '}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(index);
                }
            }
            _ => {}
        }
    }
    None
}

/// Every class with a body, including nested classes.
fn class_bodies(chars: &[char], mask: &[bool]) -> Vec<ClassBody> {
    let mut bodies = Vec::new();
    let mut index = 0;
    while index < chars.len() {
        if !mask[index] || !is_ident_start(chars[index]) {
            index += 1;
            continue;
        }
        let word = word_at(chars, index);
        let word_end = index + word.chars().count();
        if word == "class" && !is_class_reference(chars, index) {
            if let Some(name_start) = next_identifier(chars, word_end) {
                let name = word_at(chars, name_start);
                let after_name = name_start + name.chars().count();
                if let Some(open) = find_body_open(chars, mask, after_name) {
                    if let Some(close) = matching_brace(chars, mask, open) {
                        bodies.push(ClassBody { name, open, close });
                    }
                }
            }
        }
        index = word_end.max(index + 1);
    }
    bodies
}

/// Innermost class whose body contains `offset`.
pub fn owner_for(text: &str, offset: usize) -> Option<String> {
    let chars: Vec<char> = text.chars().collect();
    if offset > chars.len() {
        return None;
    }
    let mask = code_mask(&chars);
    class_bodies(&chars, &mask)
        .into_iter()
        .filter(|body| body.open < offset && offset < body.close)
        .min_by_key(|body| body.close - body.open)
        .map(|body| body.name)
}

fn line_start(chars: &[char], index: usize) -> usize {
    chars[..index]
        .iter()
        .rposition(|ch| *ch == '\n')
        .map_or(0, |newline| newline + 1)
}

fn line_indent(chars: &[char], index: usize) -> String {
    let start = line_start(chars, index);
    let mut end = start;
    while end < chars.len() && (chars[end] == ' ' || chars[end] == '\t') {
        end += 1;
    }
    chars[start..end].iter().collect()
}

/// Indentation of the first real member line inside the class. Lines sharing
/// the opening brace's line are skipped because their leading whitespace is
/// the class indentation, not a member indentation.
fn member_indent(chars: &[char], open: usize, close: usize) -> Option<String> {
    let mut start = open + 1;
    let mut first_line = true;
    while start < close {
        let end = chars[start..close]
            .iter()
            .position(|ch| *ch == '\n')
            .map_or(close, |offset| start + offset);

        let mut first = start;
        while first < end && matches!(chars[first], ' ' | '\t' | '\r') {
            first += 1;
        }
        let has_content = first < end;
        if has_content && !first_line {
            return Some(
                chars[start..first]
                    .iter()
                    .filter(|ch| **ch != '\r')
                    .collect(),
            );
        }

        if end == close {
            break;
        }
        start = end + 1;
        first_line = false;
    }
    None
}

fn indent_lines(block: &str, indent: &str, newline: &str) -> String {
    let normalized = block.replace("\r\n", "\n").replace('\r', "\n");
    let mut out = String::new();
    for (index, line) in normalized.split('\n').enumerate() {
        if index > 0 {
            out.push_str(newline);
        }
        out.push_str(indent);
        out.push_str(line);
    }
    out
}

/// Insert `stub` just before the closing brace of `class`.
///
/// The stub uses the same indentation as existing members. A class with no
/// members falls back to one indent unit past the class line.
pub fn insert(text: &str, stub: &str, class: &str) -> Option<String> {
    let chars: Vec<char> = text.chars().collect();
    let mask = code_mask(&chars);
    let body = class_bodies(&chars, &mask)
        .into_iter()
        .find(|body| body.name == class)?;

    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let class_indent = line_indent(&chars, body.open);
    let member_indent = member_indent(&chars, body.open, body.close).unwrap_or_else(|| {
        let unit = if class_indent.contains('\t') {
            "\t"
        } else {
            "    "
        };
        format!("{class_indent}{unit}")
    });
    let indented_stub = indent_lines(stub, &member_indent, newline);

    let start = line_start(&chars, body.close);
    let before_close = char_slice(&chars, start, body.close);
    let close_on_own_line = before_close
        .chars()
        .all(|ch| matches!(ch, ' ' | '\t' | '\r'));

    let (at, insertion) = if close_on_own_line {
        (start, format!("{indented_stub}{newline}"))
    } else {
        (
            body.close,
            format!("{newline}{indented_stub}{newline}{class_indent}"),
        )
    };

    let mut out = String::new();
    out.extend(chars[..at].iter());
    out.push_str(&insertion);
    out.extend(chars[at..].iter());
    Some(out)
}

/// One-line status text for the IDE notification.
pub fn summary(name: &str, params: usize) -> String {
    format!("created {name} with {params} parameter(s)")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn char_offset(text: &str, needle: &str) -> usize {
        text[..text.find(needle).expect("needle should exist")]
            .chars()
            .count()
    }

    #[test]
    fn parses_call_inside() {
        let text = "val x = foo(1, 2)";
        assert_eq!(
            parse_call(text, char_offset(text, "foo")),
            Some(("foo".to_string(), vec!["1".to_string(), "2".to_string()]))
        );
    }

    #[test]
    fn parses_nested_call_as_innermost() {
        let text = "foo(bar(1, 2), 3)";
        assert_eq!(
            parse_call(text, char_offset(text, "bar")),
            Some(("bar".to_string(), vec!["1".to_string(), "2".to_string()]))
        );
    }

    #[test]
    fn parse_not_inside_is_none() {
        assert_eq!(parse_call("val x = 1", 4), None);
        assert_eq!(
            parse_call("if (ready) go()", char_offset("if (ready) go()", "if")),
            None
        );
    }

    #[test]
    fn args_are_top_level_with_nested_call() {
        let text = "foo(bar(1, 2), \"a,b\", list[1, 2])";
        assert_eq!(
            parse_call(text, char_offset(text, "foo")),
            Some((
                "foo".to_string(),
                vec![
                    "bar(1, 2)".to_string(),
                    "\"a,b\"".to_string(),
                    "list[1, 2]".to_string(),
                ],
            ))
        );
    }

    #[test]
    fn infers_parameter_types() {
        let args = vec![
            "42".to_string(),
            "\"hi\"".to_string(),
            "true".to_string(),
            "3.14".to_string(),
            "value".to_string(),
            "'x'".to_string(),
            "false".to_string(),
            "-7".to_string(),
            "1e3".to_string(),
        ];
        assert_eq!(
            infer_param_types(&args),
            vec![
                "Int".to_string(),
                "String".to_string(),
                "Boolean".to_string(),
                "Double".to_string(),
                "Any".to_string(),
                "String".to_string(),
                "Boolean".to_string(),
                "Int".to_string(),
                "Double".to_string(),
            ]
        );
    }

    #[test]
    fn renders_stub_text() {
        let params = vec!["Int".to_string(), "String".to_string()];
        assert_eq!(
            stub("foo", &params, "Unit"),
            "fun foo(a: Int, b: String): Unit {}"
        );
    }

    #[test]
    fn owner_is_innermost_class() {
        let text = "class Outer {\n    class Inner {\n        fun f() { foo() }\n    }\n}\n";
        assert_eq!(
            owner_for(text, char_offset(text, "foo")),
            Some("Inner".to_string())
        );
    }

    #[test]
    fn inserts_stub_into_class() {
        let text = "class Main {\n    fun existing() {}\n}\n";
        let out = insert(text, "fun added(a: Int): Unit {}", "Main").unwrap();
        assert_eq!(
            out,
            "class Main {\n    fun existing() {}\n    fun added(a: Int): Unit {}\n}\n"
        );
    }

    #[test]
    fn insert_missing_class_is_none() {
        assert_eq!(insert("class Main {}", "fun added() {}", "Other"), None);
    }

    #[test]
    fn summaries_parameter_count() {
        assert_eq!(summary("foo", 2), "created foo with 2 parameter(s)");
    }

    #[test]
    fn empty_text_is_safe() {
        assert_eq!(parse_call("", 0), None);
        assert_eq!(owner_for("", 0), None);
        assert_eq!(insert("", "fun x() {}", "A"), None);
    }

    #[test]
    fn unicode_offsets_are_character_offsets() {
        let text = "class Café {\n    fun f() { appel(1) }\n}\n";
        assert_eq!(
            parse_call(text, char_offset(text, "appel")),
            Some(("appel".to_string(), vec!["1".to_string()]))
        );
        assert_eq!(
            owner_for(text, char_offset(text, "appel")),
            Some("Café".to_string())
        );
    }
}
