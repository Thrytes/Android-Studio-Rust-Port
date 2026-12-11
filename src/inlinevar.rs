//! Inline variable: replace a local `val` with its initializer and drop the
//! declaration line.
//!
//! The rewrite is only offered when it cannot change meaning: the declaration
//! must be a plain `val`, the name must not be assigned again, every use must
//! follow the declaration, and at least one real use must exist. Occurrences
//! inside string literals and comments are text, not uses: they are neither
//! counted nor rewritten.

/// Result of a successful [`inline`].
pub struct InlineResult {
    /// The whole input with the declaration removed and every use substituted.
    pub text: String,
    /// How many use sites were substituted.
    pub replaced: usize,
    /// The expression as substituted, already parenthesized when needed.
    pub inlined: String,
}

/// Inline `name` into its uses, or `None` when the rewrite is not safe.
///
/// The declaration must be a single line of the form `val name = expr` or
/// `val name: Type = expr`. Uses are whole-word occurrences after that line;
/// a use inside a string literal or a comment is ignored.
pub fn inline(text: &str, name: &str) -> Option<InlineResult> {
    let plan = plan_inline(text, name)?;
    let lines = split_lines(text);
    let mut output = String::with_capacity(text.len());
    let mut state = ScanState::default();
    for (index, (content, ending)) in lines.iter().enumerate() {
        let mask = code_mask(content, &mut state);
        if index == plan.decl_line {
            // Drop the declaration together with its line ending; the mask
            // call above still had to run so block-comment state stays in sync.
            continue;
        }
        let (rewritten, _) = replace_code_uses(content, &mask, name, &plan.inlined);
        output.push_str(&rewritten);
        output.push_str(ending);
    }
    Some(InlineResult {
        text: output,
        replaced: plan.replaced,
        inlined: plan.inlined,
    })
}

/// 1-based line of the first single-line `val`/`var` declaration of `name`.
///
/// This only locates the declaration; [`is_safe`] tells whether inlining it
/// would be allowed.
pub fn declaration_line(text: &str, name: &str) -> Option<usize> {
    let lines = split_lines(text);
    find_declaration(&lines, name).map(|found| found.line + 1)
}

/// Whether [`inline`] would succeed, without building the rewritten text.
pub fn is_safe(text: &str, name: &str) -> bool {
    plan_inline(text, name).is_some()
}

/// Everything [`inline`] needs once the safety checks have passed.
struct Plan {
    decl_line: usize,
    inlined: String,
    replaced: usize,
}

/// A parsed declaration line.
struct Declaration<'a> {
    is_var: bool,
    expr: &'a str,
    /// Byte offset of the first expression character within the line.
    expr_start: usize,
}

/// A declaration located in the text.
struct FoundDeclaration {
    line: usize,
    is_var: bool,
    expr: String,
    expr_start: usize,
}

/// Run every safety check and collect what the rewrite will do.
fn plan_inline(text: &str, name: &str) -> Option<Plan> {
    if name.is_empty() {
        return None;
    }
    let lines = split_lines(text);
    let declaration = find_declaration(&lines, name)?;
    if declaration.is_var {
        return None;
    }
    let inlined = parenthesize(&declaration.expr);
    let mut state = ScanState::default();
    let mut replaced = 0;
    for (index, (content, _ending)) in lines.iter().enumerate() {
        let mask = code_mask(content, &mut state);
        let uses = code_uses(content, &mask, name);
        if index < declaration.line {
            // A use before the declaration would lose its value.
            if !uses.is_empty() {
                return None;
            }
            continue;
        }
        if index == declaration.line {
            // A use inside its own initializer would outlive the declaration.
            // Member selections (`user.id`) are not references to the local.
            let chars: Vec<char> = content.chars().collect();
            let expr_char = content[..declaration.expr_start].chars().count();
            if uses
                .iter()
                .any(|&start| start >= expr_char && !is_member_access(&chars, start))
            {
                return None;
            }
            continue;
        }
        if has_assignment(content, &mask, name) {
            return None;
        }
        // A later declaration shadows the name, so uses would bind to the
        // wrong value even though nothing is textually assigned.
        if is_code_start(content, &mask) && parse_declaration(content, name).is_some() {
            return None;
        }
        replaced += uses.len();
    }
    if replaced == 0 {
        return None;
    }
    Some(Plan {
        decl_line: declaration.line,
        inlined,
        replaced,
    })
}

/// First `val`/`var` declaration of `name` that starts in code.
fn find_declaration(lines: &[(&str, &str)], name: &str) -> Option<FoundDeclaration> {
    if name.is_empty() {
        return None;
    }
    let mut state = ScanState::default();
    for (line, (content, _ending)) in lines.iter().enumerate() {
        let mask = code_mask(content, &mut state);
        if !is_code_start(content, &mask) {
            continue;
        }
        let Some(declaration) = parse_declaration(content, name) else {
            continue;
        };
        return Some(FoundDeclaration {
            line,
            is_var: declaration.is_var,
            expr: declaration.expr.to_string(),
            expr_start: declaration.expr_start,
        });
    }
    None
}

/// Parse `val name = ...` or `val name: Type = ...` from one line.
fn parse_declaration<'a>(line: &'a str, name: &str) -> Option<Declaration<'a>> {
    if name.is_empty() {
        return None;
    }
    let trimmed = line.trim_start();
    let (is_var, rest) = if let Some(rest) = trimmed.strip_prefix("var") {
        (true, rest)
    } else if let Some(rest) = trimmed.strip_prefix("val") {
        (false, rest)
    } else {
        return None;
    };
    // The keyword must be a whole word: `value` is not a declaration.
    if !rest.starts_with(|c: char| c.is_whitespace()) {
        return None;
    }
    let rest = rest.trim_start();
    let after_name = rest.strip_prefix(name)?;
    if after_name.starts_with(|c: char| is_word_char(c)) {
        return None;
    }
    let after_name = after_name.trim_start();
    let initializer = if let Some(rest) = after_name.strip_prefix(':') {
        // Typed declaration: the type runs up to the initializer `=`.
        let equals = find_plain_equals(rest)?;
        &rest[equals + 1..]
    } else if let Some(rest) = after_name.strip_prefix('=') {
        // `==` is a comparison, never an initializer.
        if rest.starts_with('=') {
            return None;
        }
        rest
    } else {
        return None;
    };
    let expr = initializer.trim();
    if expr.is_empty() {
        return None;
    }
    // `trim_start` keeps the suffix relation, so this offset is exact.
    let expr_start = line.len() - initializer.trim_start().len();
    Some(Declaration {
        is_var,
        expr,
        expr_start,
    })
}

/// First `=` that is a plain assignment, not part of `==`, `!=`, `<=` or `>=`.
fn find_plain_equals(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    for (index, &byte) in bytes.iter().enumerate() {
        if byte != b'=' {
            continue;
        }
        if bytes.get(index + 1) == Some(&b'=') {
            continue;
        }
        if index > 0 && matches!(bytes[index - 1], b'!' | b'<' | b'>' | b'=') {
            continue;
        }
        return Some(index);
    }
    None
}

/// Split into `(content, line ending)` pairs, preserving `\n` and `\r\n`.
fn split_lines(text: &str) -> Vec<(&str, &str)> {
    let mut lines = Vec::new();
    let mut rest = text;
    while !rest.is_empty() {
        match rest.find('\n') {
            Some(newline) => {
                let mut content_end = newline;
                if content_end > 0 && rest.as_bytes()[content_end - 1] == b'\r' {
                    content_end -= 1;
                }
                lines.push((&rest[..content_end], &rest[content_end..newline + 1]));
                rest = &rest[newline + 1..];
            }
            None => {
                lines.push((rest, ""));
                rest = "";
            }
        }
    }
    lines
}

/// Lexer state that survives a line break.
#[derive(Default)]
struct ScanState {
    in_block_comment: bool,
    in_raw_string: bool,
}

/// Mark which characters of the line are code rather than string or comment.
fn code_mask(line: &str, state: &mut ScanState) -> Vec<bool> {
    let chars: Vec<char> = line.chars().collect();
    let mut mask = vec![false; chars.len()];
    let mut index = 0;
    while index < chars.len() {
        let current = chars[index];
        if state.in_block_comment {
            if current == '*' && chars.get(index + 1) == Some(&'/') {
                state.in_block_comment = false;
                index += 2;
            } else {
                index += 1;
            }
            continue;
        }
        if state.in_raw_string {
            if current == '"'
                && chars.get(index + 1) == Some(&'"')
                && chars.get(index + 2) == Some(&'"')
            {
                state.in_raw_string = false;
                index += 3;
            } else {
                index += 1;
            }
            continue;
        }
        if current == '/' && chars.get(index + 1) == Some(&'/') {
            // Everything left on the line is a comment.
            break;
        }
        if current == '/' && chars.get(index + 1) == Some(&'*') {
            state.in_block_comment = true;
            index += 2;
            continue;
        }
        if current == '"'
            && chars.get(index + 1) == Some(&'"')
            && chars.get(index + 2) == Some(&'"')
        {
            state.in_raw_string = true;
            index += 3;
            continue;
        }
        if current == '"' || current == '\'' {
            index = skip_quoted(&chars, index, current);
            continue;
        }
        mask[index] = true;
        index += 1;
    }
    mask
}

/// Offset just past the quoted literal that starts at `start`.
fn skip_quoted(chars: &[char], start: usize, quote: char) -> usize {
    let mut index = start + 1;
    while index < chars.len() {
        if chars[index] == '\\' {
            // The escaped character cannot close the literal.
            index += 2;
        } else if chars[index] == quote {
            return index + 1;
        } else {
            index += 1;
        }
    }
    index
}

/// Whether the first non-space character of the line is code.
fn is_code_start(content: &str, mask: &[bool]) -> bool {
    let offset = content.len() - content.trim_start().len();
    let index = content[..offset].chars().count();
    mask.get(index).copied().unwrap_or(false)
}

/// Character offsets of whole-word `name` occurrences that sit in code.
fn code_uses(line: &str, mask: &[bool], name: &str) -> Vec<usize> {
    let chars: Vec<char> = line.chars().collect();
    let needle: Vec<char> = name.chars().collect();
    if needle.is_empty() || needle.len() > chars.len() {
        return Vec::new();
    }
    let mut uses = Vec::new();
    let mut start = 0;
    while start + needle.len() <= chars.len() {
        let end = start + needle.len();
        if chars[start..end] == needle[..]
            && boundaries_clear(&chars, start, end)
            && mask[start..end].iter().all(|&code| code)
        {
            uses.push(start);
            start = end;
        } else {
            start += 1;
        }
    }
    uses
}

/// True when neither neighbour of `[start, end)` is a word character.
fn boundaries_clear(chars: &[char], start: usize, end: usize) -> bool {
    let before = start.checked_sub(1).map(|index| chars[index]);
    let after = chars.get(end).copied();
    !before.map_or(false, is_word_char) && !after.map_or(false, is_word_char)
}

/// Whether the occurrence at `start` is selected from another value
/// (`a.b` or `a::b`), which does not reference the local itself.
fn is_member_access(chars: &[char], start: usize) -> bool {
    if start == 0 {
        return false;
    }
    if chars[start - 1] == '.' {
        return true;
    }
    start >= 2 && chars[start - 1] == ':' && chars[start - 2] == ':'
}

/// Characters that can extend an identifier.
fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Whether the line assigns to `name` (plain, compound or increment).
fn has_assignment(line: &str, mask: &[bool], name: &str) -> bool {
    let chars: Vec<char> = line.chars().collect();
    let name_len = name.chars().count();
    for start in code_uses(line, mask, name) {
        let mut index = start + name_len;
        while index < chars.len() && mask[index] && chars[index].is_whitespace() {
            index += 1;
        }
        let Some(&next) = chars.get(index) else {
            continue;
        };
        if !mask[index] {
            continue;
        }
        let after = chars.get(index + 1).copied();
        let assigns = if next == '=' {
            // `==` compares; a single `=` assigns.
            after != Some('=')
        } else if matches!(next, '+' | '-' | '*' | '/' | '%') {
            // Compound assignment and the `++`/`--` mutations.
            after == Some('=') || (after == Some(next) && (next == '+' || next == '-'))
        } else {
            false
        };
        if assigns {
            return true;
        }
    }
    false
}

/// Rewrite whole-word code uses of `name` on one line; returns the line and count.
fn replace_code_uses(line: &str, mask: &[bool], name: &str, replacement: &str) -> (String, usize) {
    let uses = code_uses(line, mask, name);
    if uses.is_empty() {
        return (line.to_string(), 0);
    }
    let chars: Vec<char> = line.chars().collect();
    let name_len = name.chars().count();
    let mut output = String::with_capacity(line.len());
    let mut copied = 0;
    for start in &uses {
        output.extend(chars[copied..*start].iter());
        output.push_str(replacement);
        copied = start + name_len;
    }
    output.extend(chars[copied..].iter());
    (output, uses.len())
}

/// Wrap the expression when pasting it bare could re-associate operators.
fn parenthesize(expr: &str) -> String {
    if needs_parentheses(expr) {
        format!("({expr})")
    } else {
        expr.to_string()
    }
}

/// Spaces and the listed operators are the cases the catalog asks to guard.
fn needs_parentheses(expr: &str) -> bool {
    expr.chars()
        .any(|c| c == ' ' || matches!(c, '+' | '-' | '*' | '/' | '%' | '?' | ':'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inlines_simple_expression() {
        let text = "fun main() {\n    val answer = 42\n    println(answer)\n}\n";
        let result = inline(text, "answer").expect("safe inline");
        assert_eq!(result.text, "fun main() {\n    println(42)\n}\n");
        assert_eq!(result.replaced, 1);
        assert_eq!(result.inlined, "42");
    }

    #[test]
    fn replaces_every_use() {
        let text = "val x = 1\nprintln(x)\nprintln(x + x)\n";
        let result = inline(text, "x").expect("safe inline");
        assert_eq!(result.replaced, 3);
        assert_eq!(result.text, "println(1)\nprintln(1 + 1)\n");
    }

    #[test]
    fn parenthesizes_expression_with_operators() {
        let text = "val total = a + b\nprintln(total)\n";
        let result = inline(text, "total").expect("safe inline");
        assert_eq!(result.inlined, "(a + b)");
        assert_eq!(result.text, "println((a + b))\n");
    }

    #[test]
    fn parenthesizes_operator_without_spaces() {
        let text = "val doubled = n*2\nprintln(doubled)\n";
        let result = inline(text, "doubled").expect("safe inline");
        assert_eq!(result.inlined, "(n*2)");
    }

    #[test]
    fn keeps_atomic_expression_bare() {
        let text = "val id = user.id\nprintln(id)\n";
        let result = inline(text, "id").expect("safe inline");
        assert_eq!(result.inlined, "user.id");
        assert_eq!(result.text, "println(user.id)\n");
    }

    #[test]
    fn zero_uses_is_refused() {
        assert!(inline("val x = 1\n", "x").is_none());
        assert!(inline("val x = 1\nprintln(xx)\n", "x").is_none());
    }

    #[test]
    fn var_declaration_is_refused() {
        assert!(inline("var x = 1\nprintln(x)\n", "x").is_none());
    }

    #[test]
    fn reassignment_is_refused() {
        assert!(inline("val x = 1\nx = 2\nprintln(x)\n", "x").is_none());
        assert!(inline("val x = 1\nx += 2\nprintln(x)\n", "x").is_none());
    }

    #[test]
    fn equality_is_not_reassignment() {
        let text = "val x = 1\nif (x == 2) println(x)\n";
        let result = inline(text, "x").expect("safe inline");
        assert_eq!(result.text, "if (1 == 2) println(1)\n");
    }

    #[test]
    fn use_before_declaration_is_refused() {
        assert!(inline("println(x)\nval x = 1\nprintln(x)\n", "x").is_none());
    }

    #[test]
    fn typed_declaration_inlines() {
        let text = "val count: Int = items.size\nprintln(count)\n";
        let result = inline(text, "count").expect("safe inline");
        assert_eq!(result.text, "println(items.size)\n");
        assert_eq!(result.inlined, "items.size");
    }

    #[test]
    fn declaration_line_is_one_based() {
        let text = "fun f() {\n    val x = 1\n}\n";
        assert_eq!(declaration_line(text, "x"), Some(2));
        assert_eq!(declaration_line(text, "missing"), None);
        // Commented-out declarations are not declarations.
        assert_eq!(declaration_line("// val x = 1\n", "x"), None);
    }

    #[test]
    fn is_safe_matches_inline() {
        assert!(is_safe("val x = 1\nprintln(x)\n", "x"));
        assert!(!is_safe("var x = 1\nprintln(x)\n", "x"));
        assert!(!is_safe("val x = 1\n", "x"));
        assert!(!is_safe("val x = 1\nx = 2\nprintln(x)\n", "x"));
    }

    #[test]
    fn strings_and_comments_are_ignored() {
        let text = "val x = 1\nprintln(\"x\")\n// x\nprintln(x)\n";
        let result = inline(text, "x").expect("safe inline");
        assert_eq!(result.replaced, 1);
        assert_eq!(result.text, "println(\"x\")\n// x\nprintln(1)\n");
    }

    #[test]
    fn only_string_uses_is_refused() {
        assert!(inline("val x = 1\nprintln(\"x\")\n", "x").is_none());
    }

    #[test]
    fn keeps_line_endings() {
        let text = "val x = 1\r\nprintln(x)\r\n";
        let result = inline(text, "x").expect("safe inline");
        assert_eq!(result.text, "println(1)\r\n");
    }

    #[test]
    fn self_reference_is_refused() {
        assert!(inline("val x = x + 1\nprintln(x)\n", "x").is_none());
    }

    #[test]
    fn declaration_inside_block_comment_is_ignored() {
        let text = "/*\nval x = 1\n*/\nval x = 2\nprintln(x)\n";
        let result = inline(text, "x").expect("safe inline");
        assert_eq!(result.text, "/*\nval x = 1\n*/\nprintln(2)\n");
    }

    #[test]
    fn commented_use_before_declaration_is_fine() {
        let text = "// x\nval x = 1\nprintln(x)\n";
        let result = inline(text, "x").expect("safe inline");
        assert_eq!(result.text, "// x\nprintln(1)\n");
    }
}
