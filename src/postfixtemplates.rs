//! Postfix expression templates, e.g. `value.if` -> `if (value) { }`.
//!
//! A template is addressed with a trailing dot: `apply("user != null.if")`
//! expands the expression before the final dot. Text without a known template
//! suffix is left alone. Expansion wraps the expression but never rewrites it,
//! so parentheses the user already wrote are preserved.

/// Templates Android Studio offers after a dot.
const TEMPLATES: &[&str] = &["if", "not", "null", "let", "for"];

/// Expression part of `text`: everything before the last dot, trimmed.
///
/// Without a dot the whole text is the expression, so no split is invented
/// that is not there.
pub fn base_expression(text: &str) -> &str {
    match text.rfind('.') {
        Some(dot) => text[..dot].trim(),
        None => text,
    }
}

/// Whether `template` is one of the built-in postfix templates.
pub fn validate_template(template: &str) -> bool {
    TEMPLATES.contains(&template)
}

/// Expands `expression` with `template`, e.g. `if` wraps it in a condition.
///
/// The expression is trimmed and must not be empty; an unknown template is
/// also rejected so callers can validate suffixes from untrusted text.
pub fn expand(expression: &str, template: &str) -> Result<String, String> {
    let expression = expression.trim();
    if expression.is_empty() {
        return Err("expression must not be empty".to_string());
    }
    match template {
        "if" => Ok(format!("if ({expression}) {{ }}")),
        "not" => Ok(format!("!({expression})")),
        "null" => Ok(format!("({expression}) == null")),
        "let" => Ok(format!("val x = {expression}")),
        "for" => Ok(format!("for (item in {expression}) {{ }}")),
        _ => Err(format!("unknown template: {template}")),
    }
}

/// Expands `text` when it ends with `.<template>`.
///
/// Returns `None` for plain text, an unknown suffix, or a template with no
/// expression before it, so callers can fall back to normal editing.
pub fn apply(text: &str) -> Option<String> {
    let text = text.trim_end();
    let dot = text.rfind('.')?;
    let template = &text[dot + 1..];
    if !validate_template(template) {
        return None;
    }
    expand(&text[..dot], template).ok()
}

/// Start of the expression that ends at `end` (a character offset).
///
/// Best effort, not a Kotlin parser: walks left over balanced brackets and
/// stops at a statement boundary (line start, `;`, `{`, `}`, `,`), an
/// assignment `=` (but not `==`, `!=`, `<=`, `>=`, `+=`, `->`, `=>`) or an
/// unmatched opening bracket. Leading whitespace is not part of the result.
pub fn expression_start(text: &str, end: usize) -> usize {
    let chars: Vec<char> = text.chars().collect();
    let end = end.min(chars.len());
    let mut start = end;
    let mut depth = 0usize;
    while start > 0 {
        let c = chars[start - 1];
        match c {
            ')' | ']' => {
                depth += 1;
                start -= 1;
            }
            '(' | '[' if depth > 0 => {
                depth -= 1;
                start -= 1;
            }
            '(' | '[' => break,
            ';' | '{' | '}' | ',' | '\n' if depth == 0 => break,
            '=' if depth == 0 && is_assignment(&chars, start - 1) => break,
            _ => start -= 1,
        }
    }
    while start < end && chars[start].is_whitespace() {
        start += 1;
    }
    start
}

/// Whether the `=` at `index` is an assignment rather than part of a
/// comparison (`==`, `!=`, `<=`, `>=`) or an arrow (`->`, `=>`).
///
/// Compound assignments (`+=`, `-=`, ...) still count as assignments.
fn is_assignment(chars: &[char], index: usize) -> bool {
    let before = index.checked_sub(1).and_then(|i| chars.get(i)).copied();
    let after = chars.get(index + 1).copied();
    if matches!(before, Some('=' | '!' | '<' | '>')) || after == Some('=') || after == Some('>') {
        return false;
    }
    true
}

/// Expand the postfix template ending at `caret` in `text`.
///
/// Returns the character range to replace and the expanded text, so the
/// editor can apply it as one undoable edit. The template suffix must end
/// exactly at the caret (`expr.if`), and the expression before the dot is
/// bounded by [`expression_start`]; its existing parentheses are preserved by
/// [`expand`]. `None` when there is no known template or no expression.
pub fn expand_at(text: &str, caret: usize) -> Option<(usize, usize, String)> {
    let chars: Vec<char> = text.chars().collect();
    let caret = caret.min(chars.len());
    let mut end = caret;
    while end > 0 && chars[end - 1].is_alphanumeric() {
        end -= 1;
    }
    let template: String = chars[end..caret].iter().collect();
    if end == 0 || chars[end - 1] != '.' || !validate_template(&template) {
        return None;
    }
    let dot = end - 1;
    let start = expression_start(text, dot);
    let expression: String = chars[start..dot].iter().collect();
    let expanded = expand(&expression, &template).ok()?;
    Some((start, caret, expanded))
}

/// Whether `expression` is already wrapped in one matching pair of parens.
///
/// Only parentheses count: this answers "would wrapping double up?", not
/// whether the expression is grammatically valid.
pub fn preserve_parens(expression: &str) -> bool {
    let expression = expression.trim();
    if !expression.starts_with('(') || !expression.ends_with(')') {
        return false;
    }

    let mut depth = 0usize;
    for (offset, ch) in expression.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => {
                if depth == 0 {
                    return false;
                }
                depth -= 1;
                // The opening paren must close only at the very end; otherwise
                // the outer pair does not cover the whole expression.
                if depth == 0 && offset + ch.len_utf8() < expression.len() {
                    return false;
                }
            }
            _ => {}
        }
    }
    depth == 0
}

/// Short human-readable description of an expanded result.
///
/// The kind is recognised from the leading syntax; the size keeps the summary
/// useful in logs where the full expansion would be noise.
pub fn summary(result: &str) -> String {
    let kind = if result.starts_with("if (") {
        "if-statement"
    } else if result.starts_with("!(") {
        "not-expression"
    } else if result.starts_with("val ") {
        "let-binding"
    } else if result.starts_with("for (") {
        "for-loop"
    } else if result.trim_end().ends_with("== null") {
        "null-check"
    } else {
        "expression"
    };
    let chars = result.chars().count();
    // `lines` drops a trailing newline; a summary still describes that as a
    // line, so never report zero.
    let lines = result.lines().count().max(1);
    format!("{kind}, {chars} char(s), {lines} line(s)")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base_expression_stops_before_the_last_dot() {
        assert_eq!(base_expression("user.name.if"), "user.name");
        assert_eq!(base_expression("  value != null  .if"), "value != null");
        assert_eq!(base_expression("a.b"), "a");
    }

    #[test]
    fn base_expression_without_dot_is_the_whole_text() {
        assert_eq!(base_expression("value != null"), "value != null");
        assert_eq!(base_expression(""), "");
    }

    #[test]
    fn validate_template_accepts_only_builtins() {
        for template in ["if", "not", "null", "let", "for"] {
            assert!(validate_template(template), "{template} should be valid");
        }
        assert!(!validate_template("while"));
        assert!(!validate_template("IF"));
        assert!(!validate_template(""));
    }

    #[test]
    fn expand_if_wraps_a_condition() {
        assert_eq!(expand("x != null", "if").unwrap(), "if (x != null) { }");
    }

    #[test]
    fn expand_not_negates() {
        assert_eq!(expand("ready", "not").unwrap(), "!(ready)");
    }

    #[test]
    fn expand_null_compares_with_null() {
        assert_eq!(expand("user", "null").unwrap(), "(user) == null");
    }

    #[test]
    fn expand_let_binds_a_value() {
        assert_eq!(expand("count + 1", "let").unwrap(), "val x = count + 1");
    }

    #[test]
    fn expand_for_iterates() {
        assert_eq!(expand("items", "for").unwrap(), "for (item in items) { }");
    }

    #[test]
    fn expand_unknown_template_is_an_error() {
        assert!(expand("x", "while").is_err());
    }

    #[test]
    fn expand_empty_expression_is_an_error() {
        assert!(expand("", "if").is_err());
        assert!(expand("   ", "if").is_err());
    }

    #[test]
    fn apply_expands_a_trailing_if() {
        assert_eq!(
            apply("x != null.if"),
            Some("if (x != null) { }".to_string())
        );
    }

    #[test]
    fn apply_without_a_known_template_is_none() {
        assert_eq!(apply("x != null"), None);
        assert_eq!(apply("x.unknown"), None);
        assert_eq!(apply("x."), None);
        assert_eq!(apply(".if"), None);
    }

    #[test]
    fn apply_uses_the_last_dot() {
        assert_eq!(
            apply("user.name.null"),
            Some("(user.name) == null".to_string())
        );
    }

    #[test]
    fn preserve_parens_detects_a_full_wrap() {
        assert!(preserve_parens("(a && b)"));
        assert!(preserve_parens("((a && b))"));
        assert!(preserve_parens("  (a)  "));
    }

    #[test]
    fn preserve_parens_rejects_partial_wraps() {
        assert!(!preserve_parens("a && b"));
        assert!(!preserve_parens("(a) && (b)"));
        assert!(!preserve_parens("(a) || b"));
        assert!(!preserve_parens(""));
        assert!(!preserve_parens("())"));
    }

    #[test]
    fn summary_names_the_expansion_kind() {
        assert_eq!(
            summary("if (x != null) { }"),
            "if-statement, 18 char(s), 1 line(s)"
        );
        assert_eq!(summary("plain"), "expression, 5 char(s), 1 line(s)");
        assert_eq!(summary("a\nb"), "expression, 3 char(s), 2 line(s)");
    }

    #[test]
    fn expression_start_stops_at_statement_boundaries() {
        // The whole boolean expression, brackets balanced.
        assert_eq!(expression_start("(a || b) && c", 13), 0);
        // After an assignment: only the value is the expression.
        assert_eq!(expression_start("val x = foo + bar", 17), 8);
        // After a statement separator and after a newline.
        assert_eq!(expression_start("a(); b + c", 10), 5);
        assert_eq!(expression_start("first\nsecond", 12), 6);
        // `==` is an operator, not an assignment; `+=` is an assignment.
        assert_eq!(expression_start("a == b", 6), 0);
        assert_eq!(expression_start("x += 1", 6), 5);
        // A comma inside a call bounds the argument.
        assert_eq!(expression_start("foo(a, b + c", 12), 7);
    }

    #[test]
    fn expand_at_replaces_the_expression_and_template() {
        let text = "val ok = (a || b) && c.if";
        let caret = text.chars().count();
        assert_eq!(
            expand_at(text, caret),
            Some((9, caret, "if ((a || b) && c) { }".to_string()))
        );
    }

    #[test]
    fn expand_at_requires_the_template_at_the_caret() {
        let text = "x.if y";
        assert_eq!(expand_at(text, 4), Some((0, 4, "if (x) { }".to_string())));
        // The suffix must end exactly at the caret.
        assert_eq!(expand_at(text, 6), None);
        assert_eq!(expand_at("x.unknown", 9), None);
        assert_eq!(expand_at("x.", 2), None);
        assert_eq!(expand_at(".if", 3), None);
    }

    #[test]
    fn boolean_expression_keeps_its_parentheses() {
        // Expansion adds a wrapper but must not strip the user's own parens:
        // precedence has to survive the rewrite.
        assert_eq!(
            apply("(a || b) && c.if"),
            Some("if ((a || b) && c) { }".to_string())
        );
        assert!(preserve_parens("(a || b)"));
    }
}
