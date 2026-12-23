//! Parameter-name inlay hints for call arguments.
//!
//! The editor stores positions as character offsets, so every index here
//! counts `char`s rather than bytes: a multi-byte character before an
//! argument must not shift its hint. `split_args` and `apply` share that
//! convention, so a hint computed for a call can be applied back to the same
//! call without translating offsets.
//!
//! Hints are only useful when the argument does not already say what it is.
//! Literals get the parameter name; identifiers are left alone. Booleans are
//! kept even when adjacent, because `enabled: true, visible: false` is much
//! easier to read than two bare `true`s.

/// A label to insert at a character offset of the original call text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hint {
    pub position: usize,
    pub label: String,
}

/// Split a call's argument list at top-level commas.
///
/// Accepts either a full call such as `draw(true, false)` or a bare argument
/// list such as `true, false`. Each entry is `(start, trimmed_text)` where
/// `start` is the character offset of the first non-space character inside
/// `call`. Empty arguments (a trailing comma, an empty list) are dropped.
pub fn split_args(call: &str) -> Vec<(usize, String)> {
    let chars: Vec<char> = call.chars().collect();
    let (start, end) = argument_span(&chars);
    let mut args = Vec::new();
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut segment = start;
    for index in start..end {
        let ch = chars[index];
        if let Some(open) = quote {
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
            '"' | '\'' => quote = Some(ch),
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                push_arg(&chars, segment, index, &mut args);
                segment = index + 1;
            }
            _ => {}
        }
    }
    push_arg(&chars, segment, end, &mut args);
    args
}

/// Character span of the argument list inside `call`.
///
/// A call that is exactly `name(...)` contributes only what is inside the
/// parentheses; anything else is treated as a bare argument list so a nested
/// call followed by more arguments is not mistaken for the outer wrapper.
fn argument_span(chars: &[char]) -> (usize, usize) {
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut open = None;
    for (index, &ch) in chars.iter().enumerate() {
        if let Some(q) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == q {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' => quote = Some(ch),
            '(' => {
                if depth == 0 && open.is_none() {
                    open = Some(index);
                }
                depth += 1;
            }
            ')' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    if let Some(start) = open {
                        let trailing = chars[index + 1..]
                            .iter()
                            .all(|c| c.is_whitespace() || *c == ';');
                        if trailing {
                            return (start + 1, index);
                        }
                        // Not a wrapper around the whole call: fall back to
                        // treating the input as a bare argument list.
                        return (0, chars.len());
                    }
                }
            }
            _ => {}
        }
    }
    (0, chars.len())
}

/// Record one trimmed argument, keeping its start offset in character units.
fn push_arg(chars: &[char], start: usize, end: usize, out: &mut Vec<(usize, String)>) {
    let mut first = start;
    while first < end && chars[first].is_whitespace() {
        first += 1;
    }
    let mut last = end;
    while last > first && chars[last - 1].is_whitespace() {
        last -= 1;
    }
    if first < last {
        out.push((first, chars[first..last].iter().collect()));
    }
}

/// Build a hint for every literal argument that is not already named.
///
/// `signature` supplies `(parameter name, type)` in argument order. An
/// argument that is not a literal -- an identifier, a nested call, an
/// operator expression -- gets no hint, because the parameter name is
/// usually implied by the expression itself.
pub fn hints(call: &str, signature: &[(String, String)]) -> Vec<Hint> {
    let mut out = Vec::new();
    for (index, (position, text)) in split_args(call).into_iter().enumerate() {
        let Some((name, _ty)) = signature.get(index) else {
            break;
        };
        if !is_literal(&text) || already_named(&text, name) {
            continue;
        }
        out.push(Hint {
            position,
            label: format!("{name}:"),
        });
    }
    out
}

/// Insert each hint's label at its character offset.
///
/// Hints are applied from the end so earlier offsets stay valid while later
/// text is inserted. The label is placed directly before the argument with
/// one space after it, which keeps `name:value` from looking like a call.
pub fn apply(call: &str, hints: &[Hint]) -> String {
    let mut out = call.to_string();
    let mut ordered: Vec<&Hint> = hints.iter().collect();
    ordered.sort_by_key(|a| std::cmp::Reverse(a.position));
    for hint in ordered {
        let at = byte_offset(&out, hint.position);
        out.insert_str(at, &format!("{} ", hint.label));
    }
    out
}

/// Explain the boolean at `index` using its parameter name.
///
/// Returns `None` when the signature has no parameter at that index; type
/// checking is the caller's job because the argument text already decided
/// that this position is a boolean.
pub fn boolean_meaning(index: usize, signature: &[(String, String)]) -> Option<String> {
    signature
        .get(index)
        .map(|(name, _ty)| format!("{name} = true"))
}

/// One-line count for status bars and test assertions.
pub fn summary(hints: &[Hint]) -> String {
    format!("{} inlay hint(s)", hints.len())
}

/// Whether the argument text is a literal the hint can safely annotate.
fn is_literal(text: &str) -> bool {
    matches!(text, "true" | "false") || is_quoted(text) || is_number(text)
}

/// A single quoted string, fully closed at the end of the text.
fn is_quoted(text: &str) -> bool {
    let mut chars = text.chars();
    let quote = match chars.next() {
        Some(q @ ('"' | '\'')) => q,
        _ => return false,
    };
    let mut escaped = false;
    let mut rest = chars.peekable();
    while let Some(ch) = rest.next() {
        if escaped {
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
        } else if ch == quote {
            // Only a literal if the closing quote ends the argument; this
            // rejects expressions such as `"a" + "b"`.
            return rest.next().is_none();
        }
    }
    false
}

/// Decimal, exponent, hex, octal, binary or underscore-separated number.
fn is_number(text: &str) -> bool {
    if text.parse::<f64>().is_ok() {
        return true;
    }
    // `f64` rejects the Rust-only forms, so fall back to a shape check.
    let body = text.strip_prefix('-').unwrap_or(text);
    let mut chars = body.chars();
    let first = match chars.next() {
        Some(first) => first,
        None => return false,
    };
    if !first.is_ascii_digit() {
        return false;
    }
    let rest: String = chars.collect();
    match rest.chars().next() {
        Some('x' | 'X') => rest[1..].chars().all(|c| c.is_ascii_hexdigit() || c == '_'),
        Some('o' | 'O') => rest[1..].chars().all(|c| matches!(c, '0'..='7' | '_')),
        Some('b' | 'B') => rest[1..].chars().all(|c| matches!(c, '0' | '1' | '_')),
        _ => rest
            .chars()
            .all(|c| c.is_ascii_digit() || c == '_' || c == '.'),
    }
}

/// Whether the argument already reads as `name` or `name: value`.
fn already_named(text: &str, name: &str) -> bool {
    text == name || text.starts_with(&format!("{name}:")) || text.starts_with(&format!("{name} ="))
}

/// Byte index of a character offset, clamped to the end of `text`.
fn byte_offset(text: &str, char_offset: usize) -> usize {
    text.char_indices()
        .nth(char_offset)
        .map(|(byte, _)| byte)
        .unwrap_or(text.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Keep tests about behaviour instead of `String` allocation noise.
    fn signature(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(name, ty)| (name.to_string(), ty.to_string()))
            .collect()
    }

    #[test]
    fn splits_two_arguments() {
        assert_eq!(
            split_args("alpha, beta"),
            vec![(0, "alpha".to_string()), (7, "beta".to_string())]
        );
    }

    #[test]
    fn splits_nested_call_without_breaking_inner_commas() {
        assert_eq!(
            split_args("outer(inner(a, b), c)"),
            vec![(6, "inner(a, b)".to_string()), (19, "c".to_string())]
        );
        // A bare argument list may itself contain a nested call.
        assert_eq!(
            split_args("inner(a, b), c"),
            vec![(0, "inner(a, b)".to_string()), (13, "c".to_string())]
        );
    }

    #[test]
    fn hints_name_boolean_literals() {
        let sig = signature(&[("enabled", "bool"), ("visible", "bool")]);
        assert_eq!(
            hints("true, false", &sig),
            vec![
                Hint {
                    position: 0,
                    label: "enabled:".to_string(),
                },
                Hint {
                    position: 6,
                    label: "visible:".to_string(),
                },
            ]
        );
    }

    #[test]
    fn hints_skip_identifier_argument() {
        let sig = signature(&[("count", "u32")]);
        assert!(hints("count", &sig).is_empty());
    }

    #[test]
    fn hints_skip_when_parameter_is_already_named() {
        let sig = signature(&[("enabled", "bool")]);
        assert!(hints("enabled", &sig).is_empty());
        assert!(hints("enabled: true", &sig).is_empty());
    }

    #[test]
    fn apply_inserts_both_hints() {
        let hs = vec![
            Hint {
                position: 0,
                label: "enabled:".to_string(),
            },
            Hint {
                position: 6,
                label: "visible:".to_string(),
            },
        ];
        assert_eq!(apply("true, false", &hs), "enabled: true, visible: false");
    }

    #[test]
    fn apply_without_hints_is_unchanged() {
        assert_eq!(apply("true, false", &[]), "true, false");
    }

    #[test]
    fn boolean_meaning_names_the_parameter() {
        let sig = signature(&[("enabled", "bool")]);
        assert_eq!(boolean_meaning(0, &sig), Some("enabled = true".to_string()));
        assert_eq!(boolean_meaning(1, &sig), None);
    }

    #[test]
    fn summary_reports_the_count() {
        let hs = vec![
            Hint {
                position: 0,
                label: "a:".to_string(),
            },
            Hint {
                position: 3,
                label: "b:".to_string(),
            },
        ];
        assert_eq!(summary(&hs), "2 inlay hint(s)");
        assert_eq!(summary(&[]), "0 inlay hint(s)");
    }

    #[test]
    fn empty_call_has_no_arguments_or_hints() {
        assert!(split_args("").is_empty());
        assert!(split_args("f()").is_empty());
        assert!(hints("", &[]).is_empty());
        assert_eq!(apply("", &[]), "");
    }

    #[test]
    fn offsets_count_characters_not_bytes() {
        // Byte offsets would put `b` at 4 here; character offsets put it at 3.
        assert_eq!(
            split_args("é, b"),
            vec![(0, "é".to_string()), (3, "b".to_string())]
        );
    }
}
