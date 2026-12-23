//! Inline-method refactoring for small Kotlin-style functions.
//!
//! Replacing `add(next())` with `a + 1` would evaluate `next()` twice, so an
//! argument with side effects is first bound to a temporary:
//!
//! ```text
//! val a$arg = next()
//! val y = a$arg + 1
//! ```
//!
//! Pure arguments are substituted directly. Everything here is plain string
//! work on `std`; there is no parser dependency.

/// Parse the first `fun name(params) = expr` or `fun name(params) { ... }`.
///
/// Returns `(name, parameter names, body)`. A block method keeps its braces in
/// the body so callers can inspect it before deciding whether an inline is
/// legal.
pub fn parse_method(text: &str) -> Option<(String, Vec<String>, String)> {
    let fun_at = text.find("fun ")?;
    let after_fun = &text[fun_at + 4..];
    let open = after_fun.find('(')?;
    let name = after_fun[..open].trim();
    if name.is_empty() || !name.chars().all(is_ident_continue) {
        return None;
    }
    let close = matching_delim(after_fun, open, '(', ')')?;
    let params = split_top_level(&after_fun[open + 1..close], true)
        .into_iter()
        .map(|param| param.split(':').next().unwrap_or("").trim())
        .filter(|param| !param.is_empty())
        .map(str::to_string)
        .collect();
    let rest = after_fun[close + 1..].trim_start();
    if let Some(after_eq) = rest.strip_prefix('=') {
        // Only the first non-empty line is the expression body; the rest of
        // the text is call sites.
        let body = after_eq
            .trim()
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty())?;
        Some((name.to_string(), params, body.to_string()))
    } else if rest.starts_with('{') {
        let end = matching_delim(rest, 0, '{', '}')?;
        Some((name.to_string(), params, rest[..=end].trim().to_string()))
    } else {
        None
    }
}

/// Conservative check for an expression that must not be duplicated.
///
/// A call, `++`/`--`, or an assignment can change state, so inlining has to
/// evaluate it once and reuse the result.
pub fn has_side_effects(expression: &str) -> bool {
    let chars: Vec<char> = expression.chars().collect();
    let mut i = 0;
    let mut in_string: Option<char> = None;
    let mut escaped = false;
    while i < chars.len() {
        let c = chars[i];
        if let Some(quote) = in_string {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == quote {
                in_string = None;
            }
            i += 1;
            continue;
        }
        match c {
            '"' | '\'' => {
                in_string = Some(c);
                i += 1;
            }
            '+' | '-' if chars.get(i + 1) == Some(&c) => return true,
            '=' => {
                let previous = if i == 0 { None } else { Some(chars[i - 1]) };
                let next = chars.get(i + 1).copied();
                // `==`, `!=`, `<=`, `>=` compare; `=>` is a lambda arrow.
                let comparison = matches!(previous, Some('=') | Some('!') | Some('<') | Some('>'));
                if !comparison && next != Some('=') && next != Some('>') {
                    return true;
                }
                i += 1;
            }
            c if is_ident_start(c) => {
                let start = i;
                i += 1;
                while i < chars.len() && is_ident_continue(chars[i]) {
                    i += 1;
                }
                let word: String = chars[start..i].iter().collect();
                let mut after = i;
                while after < chars.len() && chars[after].is_whitespace() {
                    after += 1;
                }
                // `if (` is a keyword, not a call; `foo (` is still a call.
                if after < chars.len() && chars[after] == '(' && !is_keyword(&word) {
                    return true;
                }
            }
            _ => i += 1,
        }
    }
    false
}

/// Replace whole-word occurrences of each binding name.
///
/// Substitution is single-pass, so `a -> b, b -> c` turns `a + b` into
/// `b + c` instead of cascading to `c + c`.
pub fn substitute(body: &str, bindings: &[(String, String)]) -> String {
    let chars: Vec<char> = body.chars().collect();
    let mut out = String::with_capacity(body.len());
    let mut i = 0;
    while i < chars.len() {
        if is_ident_start(chars[i]) {
            let start = i;
            i += 1;
            while i < chars.len() && is_ident_continue(chars[i]) {
                i += 1;
            }
            let word: String = chars[start..i].iter().collect();
            match bindings.iter().find(|(name, _)| *name == word) {
                Some((_, value)) => out.push_str(value),
                None => out.push_str(&word),
            }
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }
    out
}

/// Inline the first call to `method` in `text`.
///
/// `method` may be a declaration (`fun add(a: Int) = a + 1`) or the name of a
/// declaration already present in `text`. Side-effecting arguments are bound
/// to `param$arg` temporaries on the line before the statement; pure arguments
/// are substituted straight into the body.
pub fn inline_call(text: &str, method: &str) -> Option<String> {
    let (name, params, body) = match parse_method(method) {
        Some(parsed) => parsed,
        None => {
            let parsed = parse_method(text)?;
            if parsed.0 != method.trim() {
                return None;
            }
            parsed
        }
    };
    let body = body_expression(&body)?;
    let (call_start, open, close) = find_call(text, &name)?;
    let args = split_top_level(&text[open + 1..close], false);
    if args.len() != params.len() {
        return None;
    }

    let mut bindings: Vec<(String, String)> = Vec::new();
    let mut temporaries: Vec<(String, String)> = Vec::new();
    for (param, arg) in params.iter().zip(args.iter()) {
        let arg = arg.trim();
        if arg.is_empty() {
            return None;
        }
        if has_side_effects(arg) {
            // Evaluate once, then let the body reuse the temporary.
            let temp = format!("{}$arg", param);
            bindings.push((param.clone(), temp.clone()));
            temporaries.push((temp, arg.to_string()));
        } else {
            bindings.push((param.clone(), arg.to_string()));
        }
    }

    let inlined = substitute(&body, &bindings);
    // Temporaries belong before the whole statement, not in the middle of it.
    let line_start = text[..call_start].rfind('\n').map(|at| at + 1).unwrap_or(0);
    let indent: String = text[line_start..]
        .chars()
        .take_while(|c| *c == ' ' || *c == '\t')
        .collect();

    let mut out = String::with_capacity(text.len() + inlined.len());
    out.push_str(&text[..line_start]);
    for (temp, arg) in &temporaries {
        out.push_str(&indent);
        out.push_str("val ");
        out.push_str(temp);
        out.push_str(" = ");
        out.push_str(arg);
        out.push('\n');
    }
    out.push_str(&text[line_start..call_start]);
    out.push_str(&inlined);
    out.push_str(&text[close + 1..]);
    Some(out)
}

/// One-line report of an inlining, e.g. `inlined foo, 1 temporary`.
///
/// The method name comes from a declaration in `before` when there is one;
/// temporaries are the `val name$arg = ...` lines in `after`.
pub fn summary(before: &str, after: &str) -> String {
    let name = parse_method(before)
        .map(|(name, _, _)| name)
        .unwrap_or_else(|| "method".to_string());
    let temporaries = after
        .lines()
        .filter(|line| temporary_name(line).is_some())
        .count();
    let noun = if temporaries == 1 {
        "temporary"
    } else {
        "temporaries"
    };
    format!("inlined {}, {} {}", name, temporaries, noun)
}

/// True when the body produces no value.
///
/// Simple rule: an empty body is unit, a body containing `return` is not, and
/// otherwise the last line must be a plain call statement such as `println(x)`.
pub fn returns_unit(body: &str) -> bool {
    let trimmed = body.trim();
    if trimmed.is_empty() {
        return true;
    }
    if trimmed.contains("return") {
        return false;
    }
    let inner = trimmed
        .strip_prefix('{')
        .and_then(|rest| rest.strip_suffix('}'))
        .unwrap_or(trimmed)
        .trim();
    if inner.is_empty() {
        return true;
    }
    let last = inner
        .lines()
        .last()
        .unwrap_or("")
        .trim()
        .trim_end_matches(';')
        .trim();
    is_trailing_call(last)
}

/// Turn a parsed body into an expression usable at the call site.
///
/// Block bodies are only inlined when they are a single `return expr` or a
/// single expression; multi-statement blocks would need statement rewriting.
fn body_expression(body: &str) -> Option<String> {
    let trimmed = body.trim();
    if trimmed.starts_with('{') {
        let end = matching_delim(trimmed, 0, '{', '}')?;
        let inner = trimmed[1..end].trim();
        if inner.is_empty() {
            return None;
        }
        if let Some(rest) = strip_return(inner) {
            let expression = rest.trim_end_matches(';').trim();
            if !expression.is_empty() && !expression.contains('\n') {
                return Some(expression.to_string());
            }
        }
        if !inner.contains('\n') && !inner.contains(';') && !inner.contains("val ") {
            return Some(inner.to_string());
        }
        return None;
    }
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

/// Strip a leading `return` keyword, keeping the expression after it.
fn strip_return(text: &str) -> Option<&str> {
    let rest = text.strip_prefix("return")?;
    let boundary = rest
        .chars()
        .next()
        .map(|c| c.is_whitespace() || c == '(')
        .unwrap_or(true);
    if boundary {
        Some(rest.trim())
    } else {
        None
    }
}

/// Locate the first call to `name`, skipping the declaration itself.
///
/// Returns `(call start, open paren, close paren)` as byte indices.
fn find_call(text: &str, name: &str) -> Option<(usize, usize, usize)> {
    let mut from = 0;
    while let Some(offset) = text[from..].find(name) {
        let start = from + offset;
        let after_name = &text[start + name.len()..];
        let before_ok = text[..start]
            .chars()
            .last()
            .map(|c| !is_ident_continue(c))
            .unwrap_or(true);
        let trimmed = after_name.trim_start();
        if before_ok && trimmed.starts_with('(') {
            let open = start + name.len() + (after_name.len() - trimmed.len());
            let is_declaration = text[..start].trim_end().ends_with("fun");
            if !is_declaration {
                if let Some(close) = matching_delim(text, open, '(', ')') {
                    return Some((start, open, close));
                }
            }
        }
        from = start + name.len();
    }
    None
}

/// Index of the delimiter matching the one at `open`.
fn matching_delim(text: &str, open: usize, open_c: char, close_c: char) -> Option<usize> {
    let slice = &text[open..];
    let mut depth = 0i32;
    let mut in_string: Option<char> = None;
    let mut escaped = false;
    for (offset, c) in slice.char_indices() {
        if let Some(quote) = in_string {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == quote {
                in_string = None;
            }
            continue;
        }
        match c {
            '"' | '\'' => in_string = Some(c),
            c if c == open_c => depth += 1,
            c if c == close_c => {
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

/// Split on commas that are not nested in brackets or strings.
///
/// `track_angles` is for parameter lists such as `Map<String, Int>`; argument
/// lists leave it off so `a < b, c` still splits on the comma.
fn split_top_level(text: &str, track_angles: bool) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0i32;
    let mut start = 0;
    let mut in_string: Option<char> = None;
    let mut escaped = false;
    for (i, c) in text.char_indices() {
        if let Some(quote) = in_string {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == quote {
                in_string = None;
            }
            continue;
        }
        match c {
            '"' | '\'' => in_string = Some(c),
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            '<' if track_angles => depth += 1,
            '>' if track_angles => depth -= 1,
            ',' if depth == 0 => {
                parts.push(text[start..i].trim());
                start = i + 1;
            }
            _ => {}
        }
    }
    let tail = text[start..].trim();
    if !tail.is_empty() || !parts.is_empty() {
        parts.push(tail);
    }
    parts
}

/// Name of a `val name$arg = ...` line, if it is a temporary declaration.
fn temporary_name(line: &str) -> Option<&str> {
    let rest = line.trim_start().strip_prefix("val ")?;
    let end = rest.find(|c: char| c.is_whitespace() || c == '=')?;
    let name = &rest[..end];
    if name.ends_with("$arg") {
        Some(name)
    } else {
        None
    }
}

/// True when the line is exactly one call statement, e.g. `println(x)`.
fn is_trailing_call(line: &str) -> bool {
    let open = match line.find('(') {
        Some(open) => open,
        None => return false,
    };
    let callee = line[..open].trim_end();
    if !callee
        .chars()
        .last()
        .map(is_ident_continue)
        .unwrap_or(false)
    {
        return false;
    }
    matching_delim(line, open, '(', ')') == Some(line.len() - 1)
}

fn is_ident_start(c: char) -> bool {
    c == '_' || c.is_ascii_alphabetic()
}

fn is_ident_continue(c: char) -> bool {
    c == '_' || c.is_ascii_alphanumeric()
}

fn is_keyword(word: &str) -> bool {
    matches!(
        word,
        "if" | "while" | "for" | "when" | "return" | "match" | "fun"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_expression_method() {
        let (name, params, body) = parse_method("fun add(a: Int, b: String) = a + b").unwrap();
        assert_eq!(name, "add");
        assert_eq!(params, vec!["a", "b"]);
        assert_eq!(body, "a + b");
    }

    #[test]
    fn parse_block_method() {
        let (name, params, body) = parse_method("fun show(x: Int) { return x + 1 }").unwrap();
        assert_eq!(name, "show");
        assert_eq!(params, vec!["x"]);
        assert_eq!(body, "{ return x + 1 }");
    }

    #[test]
    fn parse_invalid_returns_none() {
        assert_eq!(parse_method("val x = 1"), None);
        assert_eq!(parse_method("fun broken(a: Int"), None);
    }

    #[test]
    fn side_effects_detects_call() {
        assert!(has_side_effects("next()"));
        assert!(has_side_effects("items.remove(0)"));
    }

    #[test]
    fn side_effects_detects_increment() {
        assert!(has_side_effects("count++"));
        assert!(has_side_effects("--count"));
    }

    #[test]
    fn side_effects_detects_assignment() {
        assert!(has_side_effects("x = 1"));
        assert!(has_side_effects("x += 1"));
    }

    #[test]
    fn side_effects_none() {
        assert!(!has_side_effects("a + b"));
        assert!(!has_side_effects("x == y"));
        assert!(!has_side_effects("\"a=b\""));
    }

    #[test]
    fn substitute_replaces_whole_words() {
        let bindings = vec![
            ("a".to_string(), "x".to_string()),
            ("b".to_string(), "y".to_string()),
        ];
        assert_eq!(substitute("a + b + ab", &bindings), "x + y + ab");
    }

    #[test]
    fn substitute_does_not_cascade() {
        let bindings = vec![
            ("a".to_string(), "b".to_string()),
            ("b".to_string(), "c".to_string()),
        ];
        assert_eq!(substitute("a + b", &bindings), "b + c");
    }

    #[test]
    fn inline_pure_call() {
        let source = "fun double(x: Int) = x * 2\nval y = double(3)";
        let out = inline_call(source, "double").unwrap();
        assert!(out.contains("val y = 3 * 2"));
        assert!(out.contains("fun double(x: Int) = x * 2"));
    }

    #[test]
    fn inline_side_effect_call_adds_temp() {
        let source = "fun add(a: Int) = a + 1\nval y = add(next())";
        let out = inline_call(source, "add").unwrap();
        assert!(out.contains("val a$arg = next()"));
        assert!(out.contains("val y = a$arg + 1"));
    }

    #[test]
    fn inline_block_method_uses_returned_expression() {
        let source = "fun inc(x: Int) {\n    return x + 1\n}\nval y = inc(2)";
        let out = inline_call(source, "inc").unwrap();
        assert!(out.contains("val y = 2 + 1"));
    }

    #[test]
    fn inline_missing_returns_none() {
        assert_eq!(inline_call("val y = 1", "double"), None);
        let source = "fun double(x: Int) = x * 2\nval y = double()";
        assert_eq!(inline_call(source, "double"), None);
    }

    #[test]
    fn summary_reports_temporaries() {
        let before = "fun add(a: Int) = a + 1\nval y = add(next())";
        let after = inline_call(before, "add").unwrap();
        assert_eq!(summary(before, &after), "inlined add, 1 temporary");

        let pure = "fun double(x: Int) = x * 2\nval y = double(3)";
        let pure_after = inline_call(pure, "double").unwrap();
        assert_eq!(summary(pure, &pure_after), "inlined double, 0 temporaries");
    }

    #[test]
    fn returns_unit_for_block() {
        assert!(returns_unit("{ println(x) }"));
        assert!(returns_unit(""));
        assert!(!returns_unit("{ return x }"));
    }

    #[test]
    fn returns_unit_for_expression() {
        assert!(returns_unit("println(x)"));
        assert!(!returns_unit("x + 1"));
    }
}
