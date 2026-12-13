//! Preprocessor macro parsing and expansion for the expansion viewer.
//!
//! This module is deliberately self-contained (it has no `crate::` references),
//! so `rustc --test src/preprocessor.rs` can compile it as its own crate root.
//! It handles the common `#define` forms found in C-family sources and expands
//! calls with a bounded, cycle-safe recursive walk.

/// Maximum expansion nesting before the walk stops.
const MAX_DEPTH: usize = 16;

/// One `#define`, either object-like (`BAR`) or function-like (`FOO(x)`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Macro {
    /// Name written immediately after `#define`.
    pub name: String,
    /// Parameter names for a function-like macro; empty for object-like.
    pub params: Vec<String>,
    /// Replacement text after the name or parameter list.
    pub body: String,
}

/// Parse every `#define` in `text`, sorted by macro name.
///
/// A parameter list is recognized only when `(` immediately follows the name,
/// matching the C preprocessor: `#define BAR (1)` is object-like, while
/// `#define BAR(x) 1` is function-like.
pub fn parse_macros(text: &str) -> Vec<Macro> {
    let mut macros = Vec::new();

    for line in text.lines() {
        let line = line.trim_start();
        let Some(rest) = line.strip_prefix("#define") else {
            continue;
        };
        // `#defineFOO` is not a directive; the separator keeps names unambiguous.
        if !matches!(rest.chars().next(), Some(ch) if ch.is_whitespace()) {
            continue;
        }
        let rest = rest.trim_start();
        let name_end = identifier_end(rest, 0);
        if name_end == 0 {
            continue;
        }

        let name = rest[..name_end].to_string();
        let after = &rest[name_end..];
        let (params, body) = if after.starts_with('(') {
            let Some(close) = matching_paren(after, 0) else {
                // A broken parameter list is not a definition we can expand.
                continue;
            };
            let params = after[1..close]
                .split(',')
                .map(str::trim)
                .filter(|param| !param.is_empty())
                .map(str::to_string)
                .collect();
            (params, after[close + 1..].trim().to_string())
        } else {
            // No space-free `(` means object-like, even if the body starts
            // with a parenthesized expression.
            (Vec::new(), after.trim().to_string())
        };

        macros.push(Macro { name, params, body });
    }

    macros.sort_by(|left, right| left.name.cmp(&right.name));
    macros
}

/// Expand one macro call at its call site.
///
/// Arguments are substituted by parameter name and the replacement is
/// rescanned, so nested calls expand too. Recursion stops after 16 levels and
/// a macro already being expanded is left in place, so cyclic definitions
/// terminate instead of growing forever.
pub fn expand(macros: &[Macro], call: &str) -> String {
    let mut active = Vec::new();
    expand_text(macros, call, 0, &mut active)
}

/// Expand every macro call in `text`, leaving unknown identifiers alone.
pub fn expand_all(macros: &[Macro], text: &str) -> String {
    let mut active = Vec::new();
    expand_text(macros, text, 0, &mut active)
}

/// Split expanded text on whitespace and punctuation.
///
/// Punctuation acts as a separator, matching the coarse token splits used
/// elsewhere in the editor; `_` stays part of a word because it is a valid
/// identifier character.
pub fn tokens(text: &str) -> Vec<String> {
    text.split(|ch: char| ch.is_whitespace() || (ch.is_ascii_punctuation() && ch != '_'))
        .filter(|token| !token.is_empty())
        .map(str::to_string)
        .collect()
}

/// One-line token count for the expansion viewer, e.g. `12 token(s)`.
pub fn summary(expanded: &str) -> String {
    format!("{} token(s)", tokens(expanded).len())
}

/// Byte index just past the identifier starting at `start`.
fn identifier_end(text: &str, start: usize) -> usize {
    let bytes = text.as_bytes();
    if start >= bytes.len() || !is_identifier_start(bytes[start]) {
        return start;
    }

    let mut end = start + 1;
    while end < bytes.len() && is_identifier_continue(bytes[end]) {
        end += 1;
    }
    end
}

/// Is `byte` allowed as the first character of a macro name?
fn is_identifier_start(byte: u8) -> bool {
    byte.is_ascii_alphabetic() || byte == b'_'
}

/// Is `byte` allowed after the first character of a macro name?
fn is_identifier_continue(byte: u8) -> bool {
    is_identifier_start(byte) || byte.is_ascii_digit()
}

/// Index of the `)` matching the `(` at `open`, if it is balanced.
fn matching_paren(text: &str, open: usize) -> Option<usize> {
    if text.as_bytes().get(open) != Some(&b'(') {
        return None;
    }

    let mut depth = 0usize;
    for (offset, ch) in text[open..].char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(open + offset);
                }
            }
            _ => {}
        }
    }
    None
}

/// Split the argument list starting at `open` into trimmed arguments.
///
/// Returns the arguments and the index of the closing `)`. Commas inside
/// nested calls do not split arguments, and `()` means zero arguments rather
/// than one empty argument.
fn parse_args(text: &str, open: usize) -> Option<(Vec<String>, usize)> {
    if text.as_bytes().get(open) != Some(&b'(') {
        return None;
    }

    let mut depth = 0usize;
    let mut start = open + 1;
    let mut args = Vec::new();
    for (offset, ch) in text[open..].char_indices() {
        let index = open + offset;
        match ch {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    let last = text[start..index].trim();
                    if !args.is_empty() || !last.is_empty() {
                        args.push(last.to_string());
                    }
                    return Some((args, index));
                }
            }
            ',' if depth == 1 => {
                args.push(text[start..index].trim().to_string());
                start = index + 1;
            }
            _ => {}
        }
    }
    None
}

/// Skip whitespace starting at `index`.
fn skip_whitespace(text: &str, mut index: usize) -> usize {
    while index < text.len() {
        let ch = text[index..]
            .chars()
            .next()
            .expect("index is a character boundary");
        if !ch.is_whitespace() {
            break;
        }
        index += ch.len_utf8();
    }
    index
}

/// Is `name` currently being expanded further up the recursion?
fn is_active(active: &[String], name: &str) -> bool {
    active.iter().any(|entry| entry == name)
}

/// Replace parameter identifiers in `body` with the matching arguments.
///
/// The scan is identifier-aware so a parameter `x` does not rewrite `max`.
fn substitute(body: &str, params: &[String], args: &[String]) -> String {
    let mut out = String::with_capacity(body.len());
    let mut index = 0;
    while index < body.len() {
        let byte = body.as_bytes()[index];
        if !is_identifier_start(byte) {
            let ch = body[index..]
                .chars()
                .next()
                .expect("index is a character boundary");
            out.push(ch);
            index += ch.len_utf8();
            continue;
        }

        let end = identifier_end(body, index);
        let word = &body[index..end];
        match params.iter().position(|param| param == word) {
            Some(position) => {
                if let Some(arg) = args.get(position) {
                    out.push_str(arg);
                } else {
                    // Keep an unmatched parameter visible instead of dropping it.
                    out.push_str(word);
                }
            }
            None => out.push_str(word),
        }
        index = end;
    }
    out
}

/// Expand macros in `text`, tracking recursion depth and active names.
fn expand_text(
    macros: &[Macro],
    text: &str,
    depth: usize,
    active: &mut Vec<String>,
) -> String {
    if depth >= MAX_DEPTH {
        return text.to_string();
    }

    let mut out = String::with_capacity(text.len());
    let mut index = 0;
    while index < text.len() {
        let byte = text.as_bytes()[index];
        if !is_identifier_start(byte) {
            let ch = text[index..]
                .chars()
                .next()
                .expect("index is a character boundary");
            out.push(ch);
            index += ch.len_utf8();
            continue;
        }

        let end = identifier_end(text, index);
        let name = &text[index..end];
        let definition = macros.iter().find(|candidate| candidate.name == name);
        let Some(definition) = definition else {
            out.push_str(name);
            index = end;
            continue;
        };

        // A zero-parameter definition is indistinguishable from an object-like
        // one in `Macro`, so treat `NAME()` as a call only when it has no args.
        let open = skip_whitespace(text, end);
        let call = if text.as_bytes().get(open) == Some(&b'(') {
            parse_args(text, open)
        } else {
            None
        };

        if let Some((args, close)) = call {
            let expandable = if definition.params.is_empty() {
                args.is_empty()
            } else {
                args.len() == definition.params.len()
            };
            if expandable && !is_active(active, name) {
                let body = if definition.params.is_empty() {
                    definition.body.clone()
                } else {
                    // Prescan arguments: `F(F(1))` must expand the inner call
                    // even though the outer `F` is about to be replaced.
                    let expanded_args: Vec<String> = args
                        .iter()
                        .map(|arg| expand_text(macros, arg, depth + 1, active))
                        .collect();
                    substitute(&definition.body, &definition.params, &expanded_args)
                };

                active.push(name.to_string());
                let expanded = expand_text(macros, &body, depth + 1, active);
                active.pop();
                out.push_str(&expanded);
                index = close + 1;
                continue;
            }
        }

        if definition.params.is_empty() && !is_active(active, name) {
            active.push(name.to_string());
            let expanded = expand_text(macros, &definition.body, depth + 1, active);
            active.pop();
            out.push_str(&expanded);
            index = end;
            continue;
        }

        // Unknown call shape, wrong argument count, or a cycle: keep the name
        // and let the normal scan continue through the surrounding text.
        out.push_str(name);
        index = end;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_function_macro() {
        let macros = parse_macros("#define FOO(x, y) ((x) + (y))");

        assert_eq!(macros.len(), 1);
        assert_eq!(macros[0].name, "FOO");
        assert_eq!(macros[0].params, vec!["x", "y"]);
        assert_eq!(macros[0].body, "((x) + (y))");
    }

    #[test]
    fn parses_object_macro() {
        let macros = parse_macros("#define BAR 1");

        assert_eq!(macros.len(), 1);
        assert_eq!(macros[0].name, "BAR");
        assert!(macros[0].params.is_empty());
        assert_eq!(macros[0].body, "1");
    }

    #[test]
    fn macros_are_sorted_by_name() {
        let macros = parse_macros("#define Z 26\n#define A 1\n#define M 13");
        let names: Vec<&str> = macros.iter().map(|item| item.name.as_str()).collect();

        assert_eq!(names, vec!["A", "M", "Z"]);
    }

    #[test]
    fn expands_function_macro() {
        let macros = parse_macros("#define FOO(x, y) ((x) + (y))");

        assert_eq!(expand(&macros, "FOO(1, 2)"), "((1) + (2))");
    }

    #[test]
    fn expands_object_macro() {
        let macros = parse_macros("#define BAR 1");

        assert_eq!(expand(&macros, "BAR"), "1");
    }

    #[test]
    fn expands_nested_macros() {
        let macros = parse_macros(
            "#define ONE 1\n\
             #define ADD(x, y) ((x) + (y))\n\
             #define DOUBLE(x) ADD(x, x)\n\
             #define ID(x) x",
        );

        assert_eq!(expand(&macros, "DOUBLE(2)"), "((2) + (2))");
        assert_eq!(expand(&macros, "ADD(ONE, 2)"), "((1) + (2))");
        // The argument is prescanned, so the inner call expands first.
        assert_eq!(expand(&macros, "ID(ID(1))"), "1");
    }

    #[test]
    fn cyclic_macros_terminate() {
        let macros = parse_macros("#define A B\n#define B A\n#define F(x) F(x)");

        assert_eq!(expand(&macros, "A"), "A");
        assert_eq!(expand(&macros, "F(1)"), "F(1)");
    }

    #[test]
    fn expands_all_calls() {
        let macros = parse_macros("#define ONE 1\n#define ADD(x, y) ((x) + (y))");

        assert_eq!(
            expand_all(&macros, "int x = ADD(ONE, 2); int y = UNKNOWN;"),
            "int x = ((1) + (2)); int y = UNKNOWN;"
        );
    }

    #[test]
    fn tokenizes_expanded_text() {
        assert_eq!(tokens("((1) + (2))"), vec!["1", "2"]);
        assert_eq!(tokens("FOO_BAR 42"), vec!["FOO_BAR", "42"]);
        assert!(tokens(" \t\r\n ").is_empty());
    }

    #[test]
    fn summarizes_token_count() {
        assert_eq!(summary("one two three"), "3 token(s)");
    }

    #[test]
    fn handles_empty_text() {
        assert!(parse_macros("").is_empty());
        assert_eq!(expand(&[], ""), "");
        assert_eq!(expand_all(&[], ""), "");
        assert!(tokens("").is_empty());
        assert_eq!(summary(""), "0 token(s)");
    }
}
