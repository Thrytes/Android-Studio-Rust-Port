//! Placeholder expansion for run configurations, file templates and build tasks.
//!
//! Two forms are understood: `$name` and `${name}`, where `name` starts with a
//! letter or underscore and continues with letters, digits or underscores.
//! `$$` produces a literal dollar sign. Unknown placeholders are left untouched
//! so a later pass, or the user, can still recognise them.

/// One placeholder occurrence, or the `$$` escape, found in a template.
struct Found<'a> {
    /// Byte offset of the leading `$`.
    start: usize,
    /// Byte offset just past the token.
    end: usize,
    /// Placeholder name, or `None` for the `$$` escape.
    name: Option<&'a str>,
}

/// Expands every placeholder that has a value, leaving the rest literal.
///
/// `values` is searched in order and the first matching key wins, which lets a
/// specific configuration entry shadow a broader one. `$$` always becomes a
/// single `$`, even when no values are supplied.
pub fn expand(template: &str, values: &[(String, String)]) -> String {
    let mut expanded = String::with_capacity(template.len());
    let mut copied = 0;

    for found in Occurrences::new(template) {
        expanded.push_str(&template[copied..found.start]);
        match found.name {
            Some(name) => match lookup(values, name) {
                Some(value) => expanded.push_str(value),
                // Keep the original spelling (`$name` or `${name}`) intact.
                None => expanded.push_str(&template[found.start..found.end]),
            },
            None => expanded.push('$'),
        }
        copied = found.end;
    }

    expanded.push_str(&template[copied..]);
    expanded
}

/// Lists placeholder names once each, in the order they first appear.
///
/// The `$$` escape is not a placeholder, but undefined names are included:
/// this reports what the template refers to, not what happens to be defined.
pub fn placeholders(template: &str) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for found in Occurrences::new(template) {
        if let Some(name) = found.name {
            if !names.iter().any(|existing| existing.as_str() == name) {
                names.push(name.to_string());
            }
        }
    }
    names
}

/// Lists placeholder names that have no entry in `values`.
///
/// An empty value still counts as defined; only an absent key is missing.
pub fn missing(template: &str, values: &[(String, String)]) -> Vec<String> {
    placeholders(template)
        .into_iter()
        .filter(|name| lookup(values, name).is_none())
        .collect()
}

/// Returns the first value registered for `name`.
fn lookup<'a>(values: &'a [(String, String)], name: &str) -> Option<&'a str> {
    values
        .iter()
        .find(|(key, _)| key.as_str() == name)
        .map(|(_, value)| value.as_str())
}

/// Iterator over the placeholder occurrences of a template.
struct Occurrences<'a> {
    template: &'a str,
    cursor: usize,
}

impl<'a> Occurrences<'a> {
    fn new(template: &'a str) -> Self {
        Self { template, cursor: 0 }
    }
}

impl<'a> Iterator for Occurrences<'a> {
    type Item = Found<'a>;

    fn next(&mut self) -> Option<Self::Item> {
        let found = find_next(self.template, self.cursor)?;
        // Resume after the whole token: the second `$` of `$$` must never be
        // reconsidered as the start of a placeholder.
        self.cursor = found.end;
        Some(found)
    }
}

/// Finds the next placeholder or `$$` escape at or after `from`.
fn find_next(template: &str, from: usize) -> Option<Found<'_>> {
    let bytes = template.as_bytes();
    let mut index = from;

    while index < bytes.len() {
        if bytes[index] != b'$' {
            index += 1;
            continue;
        }

        // `$$` is an escape, and consuming both dollars keeps `$$name` from
        // turning into a placeholder after the first dollar is dropped.
        if bytes.get(index + 1) == Some(&b'$') {
            return Some(Found {
                start: index,
                end: index + 2,
                name: None,
            });
        }

        if bytes.get(index + 1) == Some(&b'{') {
            // The closing brace cannot be part of an identifier, so the first
            // one after `${` is the only candidate terminator.
            if let Some(offset) = template[index + 2..].find('}') {
                let name_end = index + 2 + offset;
                let name = &template[index + 2..name_end];
                if is_identifier(name) {
                    return Some(Found {
                        start: index,
                        end: name_end + 1,
                        name: Some(name),
                    });
                }
            }
            // Not a placeholder after all: keep the `$` as text and keep
            // scanning so a nested `$...` inside the braces can still expand.
            index += 1;
            continue;
        }

        if bytes
            .get(index + 1)
            .is_some_and(|byte| is_identifier_start(*byte))
        {
            let mut end = index + 2;
            while bytes
                .get(end)
                .is_some_and(|byte| is_identifier_continue(*byte))
            {
                end += 1;
            }
            return Some(Found {
                start: index,
                end,
                name: Some(&template[index + 1..end]),
            });
        }

        // A lone `$` (end of input, space, punctuation, digit, ...) is text.
        index += 1;
    }

    None
}

/// Whether `name` is a complete identifier: `${...}` uses the same rule as `$...`.
fn is_identifier(name: &str) -> bool {
    let mut bytes = name.bytes();
    match bytes.next() {
        Some(first) => is_identifier_start(first) && bytes.all(is_identifier_continue),
        None => false,
    }
}

fn is_identifier_start(byte: u8) -> bool {
    byte == b'_' || byte.is_ascii_alphabetic()
}

fn is_identifier_continue(byte: u8) -> bool {
    is_identifier_start(byte) || byte.is_ascii_digit()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn values(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(key, value)| (key.to_string(), value.to_string()))
            .collect()
    }

    #[test]
    fn expands_both_forms() {
        let values = values(&[("name", "Ada"), ("role", "engineer")]);
        assert_eq!(
            expand("Hello ${name}, you are $role.", &values),
            "Hello Ada, you are engineer."
        );
    }

    #[test]
    fn unknown_placeholders_stay_literal() {
        let values = values(&[("known", "yes")]);
        assert_eq!(
            expand("${known} $unknown ${also_unknown}", &values),
            "yes $unknown ${also_unknown}"
        );
    }

    #[test]
    fn double_dollar_is_an_escape() {
        let values = values(&[("name", "Ada")]);
        assert_eq!(expand("$${name} costs $$5", &values), "${name} costs $5");
        // The second `$` of `$$` must not start a placeholder.
        assert_eq!(expand("$$name", &values), "$name");
    }

    #[test]
    fn repeated_placeholder_is_expanded_everywhere() {
        let values = values(&[("x", "1")]);
        assert_eq!(expand("$x ${x} $x", &values), "1 1 1");
    }

    #[test]
    fn first_matching_value_wins() {
        let values = values(&[("x", "first"), ("x", "second")]);
        assert_eq!(expand("$x", &values), "first");
    }

    #[test]
    fn placeholders_are_unique_in_first_seen_order() {
        assert_eq!(
            placeholders("$b ${a} $b ${c} $a"),
            vec!["b".to_string(), "a".to_string(), "c".to_string()]
        );
    }

    #[test]
    fn missing_reports_only_undefined_names() {
        let values = values(&[("a", "1"), ("c", "")]);
        assert_eq!(missing("$a $b ${c} $b", &values), vec!["b".to_string()]);
    }

    #[test]
    fn empty_values_still_count_as_defined() {
        let values = values(&[("empty", "")]);
        assert_eq!(expand("[$empty]", &values), "[]");
        assert!(missing("$empty", &values).is_empty());
    }

    #[test]
    fn empty_template_and_empty_values() {
        assert_eq!(expand("", &[]), "");
        assert!(placeholders("").is_empty());
        assert!(missing("", &[]).is_empty());
    }

    #[test]
    fn lone_dollar_and_incomplete_braces_stay_literal() {
        assert_eq!(expand("cost $ 5", &[]), "cost $ 5");
        assert_eq!(expand("${unfinished", &[]), "${unfinished");
        assert_eq!(expand("${not-an-ident}", &[]), "${not-an-ident}");
    }
}

// ---------------------------------------------------------------------------
// String concatenation to template (parity item RS-494).
//
// The catalog task names `src/stringtemplate.rs`, which already hosts the
// placeholder module above. The features are independent, so the conversion
// helpers are appended here instead of replacing existing code.
// ---------------------------------------------------------------------------

/// Splits a Kotlin string concatenation into its top-level `+` operands.
///
/// Each part is trimmed and empty parts are dropped. A `+` inside a string
/// literal, char literal or bracket pair is not a separator, so `"a+b" + c`
/// yields two parts rather than three.
pub fn parse_concat(text: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut depth = 0i32;
    let mut quote: Option<char> = None;
    let mut escaped = false;

    for ch in text.chars() {
        if let Some(open) = quote {
            current.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == open {
                quote = None;
            }
            continue;
        }

        match ch {
            '"' | '\'' => {
                quote = Some(ch);
                current.push(ch);
            }
            '(' | '[' | '{' => {
                depth += 1;
                current.push(ch);
            }
            ')' | ']' | '}' => {
                depth = (depth - 1).max(0);
                current.push(ch);
            }
            '+' if depth == 0 => {
                push_part(&mut parts, &current);
                current.clear();
            }
            _ => current.push(ch),
        }
    }
    push_part(&mut parts, &current);
    parts
}

/// Pushes `part` onto `parts` unless it is blank after trimming.
fn push_part(parts: &mut Vec<String>, part: &str) {
    let part = part.trim();
    if !part.is_empty() {
        parts.push(part.to_string());
    }
}

/// Escapes a literal chunk for a Kotlin template.
///
/// A bare `$` would start a placeholder, so it becomes `\$`; surrounding
/// quotes are kept as written.
pub fn escape_literal(literal: &str) -> String {
    literal.replace('$', "\\$")
}

/// One operand of a concatenation after classification.
enum Segment {
    /// Text of a string literal, without its quotes.
    Literal(String),
    /// A plain identifier such as `name`.
    Simple(String),
    /// A dotted chain such as `user.name`.
    Member(String),
    /// Anything else, emitted inside `${...}`.
    Other(String),
}

/// Rewrites concatenation parts as one Kotlin template string.
///
/// Adjacent literals are merged, a plain identifier becomes `$name`, member
/// accesses and other expressions become `${...}`. A simple placeholder is
/// braced when the next literal would otherwise extend its name, so
/// `x + "y"` becomes `"${x}y"` rather than `"$xy"`.
pub fn to_template(parts: &[String]) -> String {
    let mut segments: Vec<Segment> = Vec::new();
    for part in parts {
        let text = part.trim();
        if text.is_empty() {
            continue;
        }
        if let Some(content) = string_literal_content(text) {
            match segments.last_mut() {
                Some(Segment::Literal(previous)) => previous.push_str(content),
                _ => segments.push(Segment::Literal(content.to_string())),
            }
        } else if is_simple_identifier(text) {
            segments.push(Segment::Simple(text.to_string()));
        } else if let Some(member) = member_access(text) {
            segments.push(Segment::Member(member));
        } else {
            segments.push(Segment::Other(text.to_string()));
        }
    }

    let mut body = String::new();
    for (index, segment) in segments.iter().enumerate() {
        match segment {
            Segment::Literal(text) => body.push_str(&escape_literal(text)),
            Segment::Simple(name) => {
                let followed_by_name = matches!(
                    segments.get(index + 1),
                    Some(Segment::Literal(next))
                        if next.chars().next().is_some_and(is_ident_continue)
                );
                if followed_by_name {
                    body.push_str("${");
                    body.push_str(name);
                    body.push('}');
                } else {
                    body.push('$');
                    body.push_str(name);
                }
            }
            Segment::Member(expression) | Segment::Other(expression) => {
                body.push_str("${");
                body.push_str(expression);
                body.push('}');
            }
        }
    }
    format!("\"{}\"", body)
}

/// Content of a single double-quoted literal, without the outer quotes.
///
/// A part that merely starts and ends with a quote but closes earlier (for
/// example `"a" + "b"`) is not one literal and is rejected.
fn string_literal_content(text: &str) -> Option<&str> {
    let bytes = text.as_bytes();
    if bytes.len() < 2 || bytes[0] != b'"' || bytes[bytes.len() - 1] != b'"' {
        return None;
    }
    let mut escaped = false;
    let mut closed = false;
    for (index, byte) in bytes.iter().enumerate().skip(1) {
        if escaped {
            escaped = false;
            continue;
        }
        match byte {
            b'\\' => escaped = true,
            b'"' if index == bytes.len() - 1 => closed = true,
            b'"' => return None,
            _ => {}
        }
    }
    if closed {
        Some(&text[1..text.len() - 1])
    } else {
        None
    }
}

/// Whether `text` is one ASCII identifier: letter or `_`, then letters,
/// digits or `_`.
fn is_simple_identifier(text: &str) -> bool {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) if is_ident_start(first) => {}
        _ => return false,
    }
    chars.all(is_ident_continue)
}

fn is_ident_start(ch: char) -> bool {
    ch == '_' || ch.is_ascii_alphabetic()
}

fn is_ident_continue(ch: char) -> bool {
    is_ident_start(ch) || ch.is_ascii_digit()
}

/// Normalises a dotted identifier chain to `a.b.c`, or `None` when the text
/// is not one (a call, an index expression, a nullable access, ...).
fn member_access(text: &str) -> Option<String> {
    let pieces: Vec<&str> = text.split('.').map(str::trim).collect();
    if pieces.len() < 2 || !pieces.iter().all(|piece| is_simple_identifier(piece)) {
        return None;
    }
    Some(pieces.join("."))
}

/// Converts a concatenation expression to a template string.
///
/// The expression part of an assignment is converted and its prefix kept;
/// `None` means there is no top-level `+` to convert, or the rewrite would
/// change the evaluated string (see [`preserves_evaluation`]).
pub fn convert(line: &str) -> Option<String> {
    let (prefix, expression) = split_assignment(line);
    let parts = parse_concat(expression);
    if parts.len() < 2 {
        return None;
    }
    let template = to_template(&parts);
    // Why: escaping a `$` that was already a template placeholder turns an
    // evaluated value into literal text. Refuse the conversion instead of
    // silently changing what the expression evaluates to.
    if !preserves_evaluation(expression, &template) {
        return None;
    }
    Some(format!("{prefix}{template}"))
}

/// Splits `line` at its first top-level assignment `=`.
///
/// Comparisons (`==`, `!=`, `<=`, `>=`), compound assignments (`+=`, ...)
/// and lambdas (`=>`) do not separate an assignment, so their `=` is skipped.
fn split_assignment(line: &str) -> (&str, &str) {
    let bytes = line.as_bytes();
    let mut depth = 0i32;
    let mut quote: Option<u8> = None;
    let mut escaped = false;
    let mut index = 0;

    while index < bytes.len() {
        let byte = bytes[index];
        if let Some(open) = quote {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == open {
                quote = None;
            }
            index += 1;
            continue;
        }

        match byte {
            b'"' | b'\'' => quote = Some(byte),
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth = (depth - 1).max(0),
            b'=' if depth == 0 => {
                let previous = index.checked_sub(1).map(|before| bytes[before]);
                let next = bytes.get(index + 1).copied();
                let compound = matches!(
                    previous,
                    Some(b'=' | b'!' | b'<' | b'>' | b'+' | b'-' | b'*' | b'/' | b'%')
                );
                if !compound && next != Some(b'=') && next != Some(b'>') {
                    let mut end = index + 1;
                    while end < bytes.len() && bytes[end].is_ascii_whitespace() {
                        end += 1;
                    }
                    return (&line[..end], &line[end..]);
                }
            }
            _ => {}
        }
        index += 1;
    }
    ("", line)
}

/// Whether both sides mention the same identifiers in the same order.
///
/// A dropped operand, a renamed variable or a reordered expression fails the
/// check. It is a conservative comparison, not an evaluation of Kotlin.
pub fn preserves_evaluation(before: &str, after: &str) -> bool {
    identifiers(before) == identifiers(after)
}

/// Scanner state for [`identifiers`].
#[derive(Clone, Copy)]
enum Mode {
    /// Ordinary code, including the body of `${...}`.
    Code,
    /// Inside a string or char literal opened by this quote.
    String(char),
    /// Inside `${...}`, with the depth of nested braces.
    Template(usize),
}

/// Identifier tokens in source order, without duplicates.
///
/// Plain string contents are skipped, but placeholders inside a template are
/// not: `"$name ${user.id}"` yields `name`, `user`, `id`.
pub fn identifiers(text: &str) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    let mut modes: Vec<Mode> = vec![Mode::Code];
    let mut chars = text.chars().peekable();
    let mut escaped = false;

    while let Some(ch) = chars.next() {
        match *modes.last().expect("mode stack is never empty") {
            Mode::String(quote) => {
                if escaped {
                    escaped = false;
                } else if ch == '\\' {
                    escaped = true;
                } else if ch == quote {
                    modes.pop();
                } else if ch == '$' {
                    match chars.peek().copied() {
                        Some('{') => {
                            chars.next();
                            modes.push(Mode::Template(0));
                        }
                        Some(next) if is_ident_start(next) => {
                            let name = read_identifier(&mut chars);
                            push_unique(&mut found, name);
                        }
                        _ => {}
                    }
                }
            }
            Mode::Code | Mode::Template(_) => {
                if ch == '"' || ch == '\'' {
                    escaped = false;
                    modes.push(Mode::String(ch));
                } else if ch == '$' && chars.peek() == Some(&'{') {
                    chars.next();
                    modes.push(Mode::Template(0));
                } else if is_ident_start(ch) {
                    let mut name = String::from(ch);
                    name.push_str(&read_identifier(&mut chars));
                    push_unique(&mut found, name);
                } else if ch == '{' {
                    if let Mode::Template(depth) = modes.last_mut().expect("mode stack is never empty")
                    {
                        *depth += 1;
                    }
                } else if ch == '}' {
                    if let Mode::Template(depth) = modes.last_mut().expect("mode stack is never empty")
                    {
                        if *depth == 0 {
                            modes.pop();
                        } else {
                            *depth -= 1;
                        }
                    }
                }
            }
        }
    }
    found
}

/// Consumes identifier-continuation characters from `chars`.
fn read_identifier(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) -> String {
    let mut name = String::new();
    while let Some(ch) = chars.peek().copied() {
        if !is_ident_continue(ch) {
            break;
        }
        name.push(ch);
        chars.next();
    }
    name
}

/// Adds `name` unless it is already present, keeping first-seen order.
fn push_unique(found: &mut Vec<String>, name: String) {
    if !found.iter().any(|existing| existing == &name) {
        found.push(name);
    }
}

#[cfg(test)]
mod concat_tests {
    use super::*;

    #[test]
    fn parse_two_parts() {
        assert_eq!(
            parse_concat(r#""Hello " + name"#),
            vec![r#""Hello ""#.to_string(), "name".to_string()]
        );
    }

    #[test]
    fn parse_three_parts() {
        assert_eq!(
            parse_concat(r#""Hello " + name + "!""#),
            vec![
                r#""Hello ""#.to_string(),
                "name".to_string(),
                r#""!""#.to_string(),
            ]
        );
        // A plus inside a literal or bracket pair is not a separator.
        assert_eq!(parse_concat(r#""a+b" + (c + d)"#).len(), 2);
    }

    #[test]
    fn escape_dollar() {
        assert_eq!(escape_literal("$name costs $5"), r"\$name costs \$5");
        // Quotes belong to the literal and are kept.
        assert_eq!(escape_literal(r#""quoted""#), r#""quoted""#);
    }

    #[test]
    fn to_template_simple_identifier() {
        assert_eq!(
            to_template(&[r#""Hi ""#.to_string(), "name".to_string()]),
            r#""Hi $name""#
        );
        // The next literal starts with a name character, so braces are needed.
        assert_eq!(
            to_template(&["x".to_string(), r#""y""#.to_string()]),
            r#""${x}y""#
        );
    }

    #[test]
    fn member_access_braces() {
        assert_eq!(
            to_template(&[r#""User: ""#.to_string(), "user.name".to_string()]),
            r#""User: ${user.name}""#
        );
    }

    #[test]
    fn to_template_literal_merge() {
        assert_eq!(
            to_template(&[r#""a""#.to_string(), r#""b""#.to_string()]),
            r#""ab""#
        );
        // Only adjacent literals merge.
        assert_eq!(
            to_template(&[
                r#""a""#.to_string(),
                "x".to_string(),
                r#""b""#.to_string(),
            ]),
            r#""a${x}b""#
        );
    }

    #[test]
    fn convert() {
        assert_eq!(
            super::convert(r#""Hello " + name + "!""#),
            Some(r#""Hello $name!""#.to_string())
        );
        assert_eq!(
            super::convert(r#"val greeting = "Hello " + name"#),
            Some(r#"val greeting = "Hello $name""#.to_string())
        );
    }

    #[test]
    fn no_plus_none() {
        assert_eq!(super::convert("name"), None);
        assert_eq!(super::convert(r#""Hello name""#), None);
    }

    #[test]
    fn convert_preserves_a_dollar_literal() {
        let before = r#""Total: $" + amount"#;
        let after = super::convert(before).expect("a dollar literal is escapable");
        assert_eq!(after, r#""Total: \$$amount""#);
        assert!(preserves_evaluation(before, &after));
    }

    #[test]
    fn convert_refuses_to_rewrite_an_existing_placeholder() {
        // `$name` is evaluated in the concatenation; escaping it would make it
        // literal text, so the conversion must be rejected.
        assert_eq!(super::convert(r#""Hello $name" + suffix"#), None);
    }

    #[test]
    fn preserves_true() {
        assert!(preserves_evaluation(
            r#""Hello " + name + "!""#,
            r#""Hello $name!""#
        ));
        assert!(preserves_evaluation(
            "user.name + suffix",
            r#""${user.name}$suffix""#
        ));
    }

    #[test]
    fn preserves_false() {
        assert!(!preserves_evaluation(
            r#""Hello " + name"#,
            r#""Hello $user""#
        ));
        assert!(!preserves_evaluation("a + b", r#""$a""#));
    }

    #[test]
    fn identifiers_skips_strings() {
        assert_eq!(identifiers(r#""name" + user"#), vec!["user".to_string()]);
        // Placeholders inside a template are code, not literal text.
        assert_eq!(
            identifiers(r#""$name ${user.id}""#),
            vec![
                "name".to_string(),
                "user".to_string(),
                "id".to_string(),
            ]
        );
    }

    #[test]
    fn empty() {
        assert!(parse_concat("").is_empty());
        assert_eq!(to_template(&[]), "\"\"");
        assert!(identifiers("").is_empty());
        assert_eq!(super::convert(""), None);
    }
}
