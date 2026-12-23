//! `.env` file parsing and `${VAR}` / `$VAR` expansion.
//!
//! The format is the loose one everyone ships in practice, not a strict spec:
//! `KEY=value` lines, optional `export ` prefix, `#` comments, and values that
//! may be quoted or bare. Parsing never fails - a malformed line is either
//! skipped or kept as best-effort text, because a broken `.env` should not
//! take down the process that reads it.
//!
//! Everything here is std-only and self-contained so the module can be
//! compiled and tested on its own.

/// One `KEY=value` assignment from a `.env` file.
///
/// `line` is 1-based so diagnostics can point straight at the source file.
/// Duplicate keys are kept in order; [`get`] decides which one wins.
pub struct Entry {
    pub key: String,
    pub value: String,
    pub line: usize,
}

/// Parses the contents of a `.env` file into entries, in file order.
///
/// Blank lines, full-line comments and lines without `=` are skipped. Keys
/// are trimmed; values follow [`parse_value`]'s quoting rules.
pub fn parse(text: &str) -> Vec<Entry> {
    let mut entries = Vec::new();
    for (index, raw_line) in text.lines().enumerate() {
        let line = index + 1;
        let trimmed = raw_line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        // `export KEY=value` is shell syntax; the prefix carries no meaning
        // once the file is parsed, so it is dropped before splitting.
        let body = trimmed
            .strip_prefix("export ")
            .map(str::trim_start)
            .unwrap_or(trimmed);
        let Some(eq) = body.find('=') else {
            continue;
        };
        let key = body[..eq].trim();
        if key.is_empty() {
            continue;
        }
        entries.push(Entry {
            key: key.to_string(),
            value: parse_value(&body[eq + 1..]),
            line,
        });
    }
    entries
}

/// Returns the value of `key`, or `None` when absent.
///
/// Later entries win, matching the usual dotenv convention that the last
/// assignment in a file overrides earlier ones.
pub fn get<'a>(entries: &'a [Entry], key: &str) -> Option<&'a str> {
    entries
        .iter()
        .rev()
        .find(|entry| entry.key == key)
        .map(|entry| entry.value.as_str())
}

/// Expands `${KEY}` and `$KEY` references in `value` against `entries`.
///
/// Substitution is a single pass: replaced text is never rescanned, which is
/// what makes cycles (`A=${B}`, `B=${A}`) terminate instead of looping.
/// Unknown variables stay literal, as in a shell.
pub fn expand(value: &str, entries: &[Entry]) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '$' {
            out.push(ch);
            continue;
        }
        match chars.peek().copied() {
            Some('{') => {
                chars.next();
                let mut name = String::new();
                let mut closed = false;
                for inner in chars.by_ref() {
                    if inner == '}' {
                        closed = true;
                        break;
                    }
                    name.push(inner);
                }
                // A malformed or empty reference is not a variable name.
                let known = if closed && !name.is_empty() {
                    get(entries, &name)
                } else {
                    None
                };
                match known {
                    Some(replacement) => out.push_str(replacement),
                    None => {
                        out.push_str("${");
                        out.push_str(&name);
                        if closed {
                            out.push('}');
                        }
                    }
                }
            }
            Some(first) if is_key_start(first) => {
                let mut name = String::new();
                while let Some(&next) = chars.peek() {
                    if is_key_char(next) {
                        name.push(next);
                        chars.next();
                    } else {
                        break;
                    }
                }
                match get(entries, &name) {
                    Some(replacement) => out.push_str(replacement),
                    None => {
                        out.push('$');
                        out.push_str(&name);
                    }
                }
            }
            // A lone `$` (or one before punctuation) is just a dollar sign.
            _ => out.push('$'),
        }
    }
    out
}

/// Parses a raw value slice: quoted forms are unescaped, bare ones trimmed.
fn parse_value(raw: &str) -> String {
    let raw = raw.trim_start();
    if let Some(rest) = raw.strip_prefix('"') {
        return parse_double_quoted(rest);
    }
    if let Some(rest) = raw.strip_prefix('\'') {
        return parse_single_quoted(rest);
    }
    // Unquoted values end at an inline comment, then lose trailing blanks.
    let end = inline_comment_start(raw);
    raw[..end].trim_end().to_string()
}

/// Reads a double-quoted value, honouring `\n`, `\t`, `\"` and `\\`.
///
/// Unknown escapes keep their backslash so nothing is silently lost. An
/// unterminated quote yields whatever was read: never an error.
fn parse_double_quoted(rest: &str) -> String {
    let mut out = String::new();
    let mut chars = rest.chars();
    while let Some(ch) = chars.next() {
        match ch {
            // Anything after the closing quote is a comment or junk; ignore.
            '"' => return out,
            '\\' => match chars.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('"') => out.push('"'),
                Some('\\') => out.push('\\'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            },
            _ => out.push(ch),
        }
    }
    out
}

/// Reads a single-quoted value: everything is literal until the next `'`.
fn parse_single_quoted(rest: &str) -> String {
    match rest.find('\'') {
        Some(end) => rest[..end].to_string(),
        None => rest.to_string(),
    }
}

/// Byte offset where an inline `#` comment starts in a bare value.
///
/// `http://x/#frag` is not a comment: only a `#` at the start or after
/// whitespace begins one.
fn inline_comment_start(raw: &str) -> usize {
    let mut preceded_by_space = true; // a leading '#' starts a comment
    for (index, ch) in raw.char_indices() {
        if ch == '#' && preceded_by_space {
            return index;
        }
        preceded_by_space = ch.is_whitespace();
    }
    raw.len()
}

/// True for characters that may begin a bare `$NAME` reference.
fn is_key_start(ch: char) -> bool {
    ch.is_ascii_alphabetic() || ch == '_'
}

/// True for characters that may continue a bare `$NAME` reference.
fn is_key_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_'
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_basic_pairs_with_line_numbers() {
        let entries = parse("A=1\nB=two\n");
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].key, "A");
        assert_eq!(entries[0].value, "1");
        assert_eq!(entries[0].line, 1);
        assert_eq!(entries[1].key, "B");
        assert_eq!(entries[1].value, "two");
        assert_eq!(entries[1].line, 2);
    }

    #[test]
    fn skips_comments_blank_lines_and_junk() {
        let entries = parse("# comment\n\nnot an assignment\nA=1");
        // The only surviving entry comes from line 4 - numbering counts
        // skipped lines too, so diagnostics match the file.
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].line, 4);
    }

    #[test]
    fn strips_export_prefix() {
        let entries = parse("export A=1\nexport B = 2");
        assert_eq!(entries[0].key, "A");
        assert_eq!(entries[0].value, "1");
        assert_eq!(entries[1].key, "B");
        assert_eq!(entries[1].value, "2");
    }

    #[test]
    fn handles_quoted_and_unquoted_values() {
        let entries = parse("A=plain\nB=\"double quoted\"\nC='single quoted'\nD =  spaced  ");
        assert_eq!(entries[0].value, "plain");
        assert_eq!(entries[1].value, "double quoted");
        assert_eq!(entries[2].value, "single quoted");
        assert_eq!(entries[3].key, "D");
        assert_eq!(entries[3].value, "spaced");
    }

    #[test]
    fn unescapes_double_quoted_sequences() {
        let entries = parse(r#"A="line1\nline2\t\"q\"\\""#);
        assert_eq!(entries[0].value, "line1\nline2\t\"q\"\\");
    }

    #[test]
    fn single_quotes_keep_escapes_literal() {
        // Inside single quotes a backslash has no special meaning.
        let entries = parse(r"A='a\nb'");
        assert_eq!(entries[0].value, r"a\nb");
    }

    #[test]
    fn strips_inline_comments_only_after_space() {
        let entries = parse("A=value # note\nB=value#kept\nC=\"x # y\" # z");
        assert_eq!(entries[0].value, "value");
        assert_eq!(entries[1].value, "value#kept");
        assert_eq!(entries[2].value, "x # y");
    }

    #[test]
    fn unterminated_quotes_do_not_panic() {
        let entries = parse("A=\"open\nB='open");
        assert_eq!(entries[0].value, "open");
        assert_eq!(entries[1].value, "open");
    }

    #[test]
    fn get_returns_last_assignment() {
        let entries = parse("A=first\nA=second\nB=other");
        assert_eq!(get(&entries, "A"), Some("second"));
        assert_eq!(get(&entries, "B"), Some("other"));
        assert_eq!(get(&entries, "MISSING"), None);
    }

    #[test]
    fn expand_replaces_known_variables() {
        let entries = parse("HOST=example.com\nPORT=8080");
        assert_eq!(expand("$HOST:${PORT}", &entries), "example.com:8080");
        // Braces also protect a name from following characters.
        assert_eq!(expand("${PORT}0", &entries), "80800");
    }

    #[test]
    fn expand_keeps_unknown_variables_literal() {
        let entries = parse("A=1");
        assert_eq!(
            expand("$A-$MISSING-${NOPE}-${}", &entries),
            "1-$MISSING-${NOPE}-${}"
        );
    }

    #[test]
    fn expand_is_cycle_safe() {
        let entries = parse("A=${B}\nB=${A}\nSELF=${SELF}");
        // One pass only: the substituted text is not rescanned, so a cycle
        // resolves to the literal reference instead of looping forever.
        assert_eq!(expand("${A}", &entries), "${B}");
        assert_eq!(expand("${SELF}", &entries), "${SELF}");
    }
}
