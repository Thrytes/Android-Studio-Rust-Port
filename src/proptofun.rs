//! RS-491: convert a Kotlin property into getter/setter functions.
//!
//! Parsing is text based on purpose: the IDE runs this on source that may not
//! compile yet. Reads and writes are rewritten only in code, never in strings,
//! comments or the property declaration itself, and a receiver such as
//! `person.name` keeps its qualification as `person.getName()`.
//!
//! Standalone by design (std only, no `crate::` references) so the file can be
//! compiled as its own crate root by the parity harness.

/// Split a property declaration into `(name, type, initializer)`.
///
/// Accepts `val name: String = "x"` and `var count = 0`. An omitted type is
/// inferred from the initializer. Returns `None` for anything that is not a
/// `val`/`var` declaration with an initializer, since the getter needs a body.
pub fn parse_property(text: &str) -> Option<(String, String, String)> {
    let text = text.trim();
    let rest = text
        .strip_prefix("val ")
        .or_else(|| text.strip_prefix("var "))?
        .trim_start();

    let name_end = rest
        .find(|c: char| !(c.is_alphanumeric() || c == '_'))
        .unwrap_or(rest.len());
    if name_end == 0 {
        return None;
    }
    let name = &rest[..name_end];

    let (head, initializer) = rest[name_end..].split_once('=')?;
    let initializer = initializer.trim();
    if initializer.is_empty() {
        return None;
    }

    let explicit_type = head
        .trim()
        .strip_prefix(':')
        .map(str::trim)
        .filter(|ty| !ty.is_empty());
    let ty = match explicit_type {
        Some(ty) => ty.to_string(),
        None => infer_type(initializer),
    };
    Some((name.to_string(), ty, initializer.to_string()))
}

/// Infer the type only where the parity item defines it: quoted text is a
/// `String`, an integer literal is an `Int`. Everything else falls back to
/// `Any` instead of guessing a more specific Kotlin type.
fn infer_type(initializer: &str) -> String {
    let initializer = initializer.trim();
    if initializer.starts_with('"') {
        "String".to_string()
    } else if initializer.starts_with('\'') {
        "Char".to_string()
    } else if is_integer_literal(initializer) {
        "Int".to_string()
    } else {
        "Any".to_string()
    }
}

/// True for decimal/hex/binary integer literals, with optional sign, `_`
/// separators and the usual `L`/`U` suffix.
fn is_integer_literal(text: &str) -> bool {
    let text = text.trim();
    let text = text
        .strip_prefix('-')
        .or_else(|| text.strip_prefix('+'))
        .unwrap_or(text);
    let text = text
        .strip_suffix('L')
        .or_else(|| text.strip_suffix('l'))
        .or_else(|| text.strip_suffix('U'))
        .or_else(|| text.strip_suffix('u'))
        .unwrap_or(text);
    if let Some(digits) = text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
        !digits.is_empty() && digits.chars().all(|c| c.is_ascii_hexdigit() || c == '_')
    } else if let Some(digits) = text.strip_prefix("0b").or_else(|| text.strip_prefix("0B")) {
        !digits.is_empty() && digits.chars().all(|c| c == '0' || c == '1' || c == '_')
    } else {
        !text.is_empty() && text.chars().all(|c| c.is_ascii_digit() || c == '_')
    }
}

/// Accessor name for a property: `name` becomes `getName`.
pub fn getter_name(name: &str) -> String {
    accessor_name("get", name)
}

/// Mutator name for a property: `name` becomes `setName`.
pub fn setter_name(name: &str) -> String {
    accessor_name("set", name)
}

/// JavaBean-style accessor: prefix plus the name with its first letter raised.
fn accessor_name(prefix: &str, name: &str) -> String {
    let mut chars = name.chars();
    match chars.next() {
        Some(first) => format!("{prefix}{}{}", first.to_uppercase(), chars.as_str()),
        None => prefix.to_string(),
    }
}

/// Render the getter for a parsed property.
pub fn to_getter(property: &(String, String, String)) -> String {
    let (name, ty, initializer) = property;
    format!("fun {}(): {ty} = {initializer}", getter_name(name))
}

/// Render the setter for a parsed property.
pub fn to_setter(property: &(String, String, String)) -> String {
    let (name, ty, _) = property;
    format!(
        "fun {}(value: {ty}) {{ this.{name} = value }}",
        setter_name(name)
    )
}

/// Rewrite reads of `name` as `getter()` calls.
///
/// `person.name` keeps its receiver and becomes `person.getName()`. The
/// declaration line, string/char literals, comments and longer identifiers
/// such as `username` are left untouched.
pub fn rewrite_reads(text: &str, name: &str, getter: &str) -> String {
    rewrite(text, name, Mode::Read { getter })
}

/// Rewrite assignments to `name` as `setter(value)` calls.
///
/// `person.name = "x"` becomes `person.setName("x")`, preserving receiver
/// qualification. Declarations, comparisons (`==`) and string/comment
/// contents are left untouched.
pub fn rewrite_writes(text: &str, name: &str, setter: &str) -> String {
    rewrite(text, name, Mode::Write { setter })
}

/// One-line report for the refactoring result.
pub fn summary(reads: usize, writes: usize) -> String {
    format!("{reads} read(s), {writes} write(s) rewritten")
}

/// What a matched identifier turns into.
#[derive(Clone, Copy)]
enum Mode<'a> {
    Read { getter: &'a str },
    Write { setter: &'a str },
}

/// Lexer state used while scanning Kotlin source.
#[derive(Clone, Copy)]
enum ScanState {
    Code,
    LineComment,
    BlockComment(usize),
    Str,
    RawStr,
    CharLit,
}

/// Shared scanner: copies the text, replacing `name` tokens in code only.
fn rewrite(text: &str, name: &str, mode: Mode<'_>) -> String {
    if name.is_empty() {
        return text.to_string();
    }
    let chars: Vec<char> = text.chars().collect();
    let name_chars: Vec<char> = name.chars().collect();
    let declarations = declaration_ranges(&chars, name);
    let mut out = String::with_capacity(text.len());
    let mut state = ScanState::Code;
    let mut i = 0;

    while i < chars.len() {
        let c = chars[i];
        match state {
            ScanState::Code => {
                if c == '/' && chars.get(i + 1) == Some(&'/') {
                    out.push_str("//");
                    i += 2;
                    state = ScanState::LineComment;
                    continue;
                }
                if c == '/' && chars.get(i + 1) == Some(&'*') {
                    out.push_str("/*");
                    i += 2;
                    state = ScanState::BlockComment(1);
                    continue;
                }
                if c == '"' {
                    if chars.get(i + 1) == Some(&'"') && chars.get(i + 2) == Some(&'"') {
                        out.push_str("\"\"\"");
                        i += 3;
                        state = ScanState::RawStr;
                    } else {
                        out.push('"');
                        i += 1;
                        state = ScanState::Str;
                    }
                    continue;
                }
                if c == '\'' {
                    out.push('\'');
                    i += 1;
                    state = ScanState::CharLit;
                    continue;
                }
                if is_ident_start(c) {
                    let end = ident_end(&chars, i);
                    let is_target = chars[i..end] == name_chars[..]
                        && (i == 0 || !is_ident_continue(chars[i - 1]))
                        && !in_ranges(&declarations, i);
                    if !is_target {
                        out.extend(chars[i..end].iter().copied());
                    } else {
                        match mode {
                            Mode::Read { getter } => {
                                // An assignment target is a write, not a read.
                                if assignment_ahead(&chars, end).is_none() {
                                    out.push_str(getter);
                                    out.push_str("()");
                                } else {
                                    out.extend(chars[i..end].iter().copied());
                                }
                            }
                            Mode::Write { setter } => {
                                if let Some(eq) = assignment_ahead(&chars, end) {
                                    let rhs_start = skip_horizontal(&chars, eq + 1);
                                    let rhs_end = expression_end(&chars, rhs_start);
                                    let expr_end = trim_end_ws(&chars, rhs_start, rhs_end);
                                    out.push_str(setter);
                                    out.push('(');
                                    out.extend(chars[rhs_start..expr_end].iter().copied());
                                    out.push(')');
                                    // The expression is now inside the call; keep
                                    // scanning after it so a `;` or comment stays.
                                    i = expr_end;
                                    continue;
                                }
                                out.extend(chars[i..end].iter().copied());
                            }
                        }
                    }
                    i = end;
                    continue;
                }
                out.push(c);
                i += 1;
            }
            ScanState::LineComment => {
                out.push(c);
                i += 1;
                if c == '\n' {
                    state = ScanState::Code;
                }
            }
            ScanState::BlockComment(depth) => {
                if c == '/' && chars.get(i + 1) == Some(&'*') {
                    out.push_str("/*");
                    i += 2;
                    state = ScanState::BlockComment(depth + 1);
                } else if c == '*' && chars.get(i + 1) == Some(&'/') {
                    out.push_str("*/");
                    i += 2;
                    state = if depth == 1 {
                        ScanState::Code
                    } else {
                        ScanState::BlockComment(depth - 1)
                    };
                } else {
                    out.push(c);
                    i += 1;
                }
            }
            ScanState::Str => {
                if c == '\\' {
                    out.push(c);
                    if let Some(&next) = chars.get(i + 1) {
                        out.push(next);
                        i += 2;
                    } else {
                        i += 1;
                    }
                } else {
                    out.push(c);
                    i += 1;
                    if c == '"' {
                        state = ScanState::Code;
                    }
                }
            }
            ScanState::RawStr => {
                if c == '"' && chars.get(i + 1) == Some(&'"') && chars.get(i + 2) == Some(&'"') {
                    out.push_str("\"\"\"");
                    i += 3;
                    state = ScanState::Code;
                } else {
                    out.push(c);
                    i += 1;
                }
            }
            ScanState::CharLit => {
                if c == '\\' {
                    out.push(c);
                    if let Some(&next) = chars.get(i + 1) {
                        out.push(next);
                        i += 2;
                    } else {
                        i += 1;
                    }
                } else {
                    out.push(c);
                    i += 1;
                    if c == '\'' {
                        state = ScanState::Code;
                    }
                }
            }
        }
    }
    out
}

/// Character ranges of lines that declare `name`, so they are never rewritten.
fn declaration_ranges(chars: &[char], name: &str) -> Vec<(usize, usize)> {
    let name_chars: Vec<char> = name.chars().collect();
    let mut ranges = Vec::new();
    let mut start = 0;
    while start < chars.len() {
        let end = chars[start..]
            .iter()
            .position(|&c| c == '\n')
            .map(|offset| start + offset + 1)
            .unwrap_or(chars.len());
        if line_declares(&chars[start..end], &name_chars) {
            ranges.push((start, end));
        }
        start = end;
    }
    ranges
}

/// True when the line contains `val name` or `var name` in code (a modifier
/// such as `private` may precede it). `val other = name` does not count.
fn line_declares(line: &[char], name: &[char]) -> bool {
    let mut words: Vec<Vec<char>> = Vec::new();
    let mut state = ScanState::Code;
    let mut i = 0;
    while i < line.len() {
        let c = line[i];
        match state {
            ScanState::Code => {
                if c == '/' && line.get(i + 1) == Some(&'/') {
                    break;
                }
                if c == '/' && line.get(i + 1) == Some(&'*') {
                    i += 2;
                    state = ScanState::BlockComment(1);
                    continue;
                }
                if c == '"' {
                    if line.get(i + 1) == Some(&'"') && line.get(i + 2) == Some(&'"') {
                        i += 3;
                        state = ScanState::RawStr;
                    } else {
                        i += 1;
                        state = ScanState::Str;
                    }
                    continue;
                }
                if c == '\'' {
                    i += 1;
                    state = ScanState::CharLit;
                    continue;
                }
                if is_ident_start(c) {
                    let end = ident_end(line, i);
                    words.push(line[i..end].to_vec());
                    i = end;
                    continue;
                }
                i += 1;
            }
            ScanState::BlockComment(depth) => {
                if c == '/' && line.get(i + 1) == Some(&'*') {
                    i += 2;
                    state = ScanState::BlockComment(depth + 1);
                } else if c == '*' && line.get(i + 1) == Some(&'/') {
                    i += 2;
                    state = if depth == 1 {
                        ScanState::Code
                    } else {
                        ScanState::BlockComment(depth - 1)
                    };
                } else {
                    i += 1;
                }
            }
            ScanState::Str => {
                if c == '\\' {
                    i += 2;
                } else {
                    if c == '"' {
                        state = ScanState::Code;
                    }
                    i += 1;
                }
            }
            ScanState::RawStr => {
                if c == '"' && line.get(i + 1) == Some(&'"') && line.get(i + 2) == Some(&'"') {
                    i += 3;
                    state = ScanState::Code;
                } else {
                    i += 1;
                }
            }
            ScanState::CharLit => {
                if c == '\\' {
                    i += 2;
                } else {
                    if c == '\'' {
                        state = ScanState::Code;
                    }
                    i += 1;
                }
            }
            ScanState::LineComment => break,
        }
    }
    words.windows(2).any(|pair| {
        let keyword: String = pair[0].iter().collect();
        (keyword == "val" || keyword == "var") && pair[1].as_slice() == name
    })
}

/// Index just past the identifier starting at `start`.
fn ident_end(chars: &[char], start: usize) -> usize {
    let mut end = start + 1;
    while end < chars.len() && is_ident_continue(chars[end]) {
        end += 1;
    }
    end
}

/// Kotlin identifiers may be Unicode letters, digits and `_`.
fn is_ident_start(c: char) -> bool {
    c.is_alphabetic() || c == '_'
}

fn is_ident_continue(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Position of a plain `=` after `from`, ignoring `==` and `=>`.
fn assignment_ahead(chars: &[char], from: usize) -> Option<usize> {
    let eq = skip_horizontal(chars, from);
    if chars.get(eq) != Some(&'=') {
        return None;
    }
    let next = chars.get(eq + 1).copied();
    if next == Some('=') || next == Some('>') {
        None
    } else {
        Some(eq)
    }
}

/// Skip spaces and tabs, but never a newline.
fn skip_horizontal(chars: &[char], mut i: usize) -> usize {
    while i < chars.len() && (chars[i] == ' ' || chars[i] == '\t') {
        i += 1;
    }
    i
}

/// End of the assigned expression: newline or `;` in code, or a line comment.
/// Strings and block comments are scanned through so their contents do not
/// terminate the expression.
fn expression_end(chars: &[char], start: usize) -> usize {
    let mut state = ScanState::Code;
    let mut i = start;
    while i < chars.len() {
        let c = chars[i];
        match state {
            ScanState::Code => {
                if c == '\n' || c == ';' {
                    break;
                }
                if c == '/' && chars.get(i + 1) == Some(&'/') {
                    break;
                }
                if c == '/' && chars.get(i + 1) == Some(&'*') {
                    state = ScanState::BlockComment(1);
                    i += 2;
                } else if c == '"' {
                    if chars.get(i + 1) == Some(&'"') && chars.get(i + 2) == Some(&'"') {
                        state = ScanState::RawStr;
                        i += 3;
                    } else {
                        state = ScanState::Str;
                        i += 1;
                    }
                } else if c == '\'' {
                    state = ScanState::CharLit;
                    i += 1;
                } else {
                    i += 1;
                }
            }
            ScanState::BlockComment(depth) => {
                if c == '/' && chars.get(i + 1) == Some(&'*') {
                    state = ScanState::BlockComment(depth + 1);
                    i += 2;
                } else if c == '*' && chars.get(i + 1) == Some(&'/') {
                    state = if depth == 1 {
                        ScanState::Code
                    } else {
                        ScanState::BlockComment(depth - 1)
                    };
                    i += 2;
                } else {
                    i += 1;
                }
            }
            ScanState::Str => {
                if c == '\\' {
                    i = (i + 2).min(chars.len());
                } else {
                    if c == '"' {
                        state = ScanState::Code;
                    }
                    i += 1;
                }
            }
            ScanState::RawStr => {
                if c == '"' && chars.get(i + 1) == Some(&'"') && chars.get(i + 2) == Some(&'"') {
                    state = ScanState::Code;
                    i += 3;
                } else {
                    i += 1;
                }
            }
            ScanState::CharLit => {
                if c == '\\' {
                    i = (i + 2).min(chars.len());
                } else {
                    if c == '\'' {
                        state = ScanState::Code;
                    }
                    i += 1;
                }
            }
            ScanState::LineComment => break,
        }
    }
    i
}

/// Trim trailing horizontal whitespace (including a CR from CRLF) from an
/// expression range.
fn trim_end_ws(chars: &[char], start: usize, mut end: usize) -> usize {
    while end > start && matches!(chars[end - 1], ' ' | '\t' | '\r') {
        end -= 1;
    }
    end
}

/// True when `index` falls inside one of the declaration line ranges.
fn in_ranges(ranges: &[(usize, usize)], index: usize) -> bool {
    ranges
        .iter()
        .any(|&(start, end)| index >= start && index < end)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name_property() -> (String, String, String) {
        (
            "name".to_string(),
            "String".to_string(),
            "\"x\"".to_string(),
        )
    }

    #[test]
    fn parses_val_with_type() {
        assert_eq!(
            parse_property("val name: String = \"x\""),
            Some((
                "name".to_string(),
                "String".to_string(),
                "\"x\"".to_string()
            ))
        );
    }

    #[test]
    fn parses_var_with_inferred_type() {
        assert_eq!(
            parse_property("var count = 0"),
            Some(("count".to_string(), "Int".to_string(), "0".to_string()))
        );
    }

    #[test]
    fn parse_missing_is_none() {
        assert_eq!(parse_property("fun foo()"), None);
        assert_eq!(parse_property("val name"), None);
    }

    #[test]
    fn getter_and_setter_names() {
        assert_eq!(getter_name("name"), "getName");
        assert_eq!(setter_name("name"), "setName");
        assert_eq!(getter_name("count"), "getCount");
        assert_eq!(setter_name("count"), "setCount");
    }

    #[test]
    fn builds_getter() {
        assert_eq!(
            to_getter(&name_property()),
            "fun getName(): String = \"x\""
        );
    }

    #[test]
    fn builds_setter() {
        assert_eq!(
            to_setter(&name_property()),
            "fun setName(value: String) { this.name = value }"
        );
    }

    #[test]
    fn rewrites_simple_read() {
        assert_eq!(
            rewrite_reads("println(name)", "name", "getName"),
            "println(getName())"
        );
    }

    #[test]
    fn rewrites_receiver_read() {
        assert_eq!(
            rewrite_reads("println(person.name)", "name", "getName"),
            "println(person.getName())"
        );
    }

    #[test]
    fn skips_declaration_line() {
        assert_eq!(
            rewrite_reads("val name = \"x\"\nprintln(name)", "name", "getName"),
            "val name = \"x\"\nprintln(getName())"
        );
    }

    #[test]
    fn skips_strings_comments_and_longer_identifiers() {
        let text = "// name\nval s = \"name\"\nprintln(username)\nprintln(name)";
        assert_eq!(
            rewrite_reads(text, "name", "getName"),
            "// name\nval s = \"name\"\nprintln(username)\nprintln(getName())"
        );
    }

    #[test]
    fn rewrites_simple_write() {
        assert_eq!(
            rewrite_writes("count = 5", "count", "setCount"),
            "setCount(5)"
        );
    }

    #[test]
    fn rewrites_receiver_write() {
        assert_eq!(
            rewrite_writes("person.name = \"x\"", "name", "setName"),
            "person.setName(\"x\")"
        );
    }

    #[test]
    fn does_not_rewrite_equality() {
        assert_eq!(
            rewrite_writes("if (count == 5) println(count)", "count", "setCount"),
            "if (count == 5) println(count)"
        );
    }

    #[test]
    fn summarises_counts() {
        assert_eq!(summary(4, 1), "4 read(s), 1 write(s) rewritten");
        assert_eq!(summary(0, 0), "0 read(s), 0 write(s) rewritten");
    }
}
