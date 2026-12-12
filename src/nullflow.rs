//! Data-flow nullability analysis for Kotlin sources.
//!
//! The analysis is deliberately local: a variable is nullable when its
//! declared type ends with `?` or it is initialized with `null`, and a
//! dereference is safe only when a guard is visible in the three lines above
//! it. That matches the quick fixes the IDE offers without pretending to be a
//! whole-program data-flow engine.
//!
//! Everything here is `std`-only.

/// One local declaration with its nullability and 1-based line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Variable {
    pub name: String,
    pub nullable: bool,
    pub line: usize,
}

/// Parse `val`/`var` declarations out of Kotlin source text.
///
/// A declaration is nullable when the declared type ends with `?` or the
/// initializer is the literal `null`. The rules are independent because both
/// `var x: Int? = y` and `val x = null` are possible.
pub fn parse(text: &str) -> Vec<Variable> {
    let mut out = Vec::new();
    for (index, line) in text.lines().enumerate() {
        if let Some(variable) = declaration(line, index + 1) {
            out.push(variable);
        }
    }
    out
}

/// Parse one declaration line, if it is one.
fn declaration(line: &str, number: usize) -> Option<Variable> {
    let trimmed = line.trim_start();
    let rest = trimmed
        .strip_prefix("val ")
        .or_else(|| trimmed.strip_prefix("var "))?
        .trim_start();
    let name_end = rest.find(|c: char| !is_ident(c)).unwrap_or(rest.len());
    if name_end == 0 {
        return None;
    }
    let name = &rest[..name_end];
    let after = &rest[name_end..];
    let (type_part, init) = match after.find('=') {
        Some(eq) => (&after[..eq], Some(after[eq + 1..].trim())),
        None => (after, None),
    };
    let type_text = type_part.trim().trim_start_matches(':').trim();
    // Why: only the literal `null` marks an initializer nullable; every other
    // expression is assumed non-null because there is no flow analysis here.
    let null_init = init.and_then(|value| value.split_whitespace().next()) == Some("null");
    Some(Variable {
        name: name.to_string(),
        nullable: type_text.ends_with('?') || null_init,
        line: number,
    })
}

/// Every `name.member` access in `text`, with its 1-based line.
///
/// Safe calls (`name?.member`) are skipped because the `?` already handles
/// null. The declaration line of `name` itself is skipped too, so
/// `val name: String = name.trim()` does not report a dereference of the value
/// being declared.
pub fn dereferences(text: &str) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    for (index, line) in text.lines().enumerate() {
        let number = index + 1;
        let declared = declared_name(line);
        let chars: Vec<char> = line.chars().collect();
        let mut i = 0;
        while i < chars.len() {
            // Why: a token right after `.` is a member, not a root variable,
            // so `obj.name.length` reports `obj.name` only once.
            let starts_token = is_ident(chars[i])
                && (i == 0 || (!is_ident(chars[i - 1]) && chars[i - 1] != '.'));
            if !starts_token {
                i += 1;
                continue;
            }
            let start = i;
            while i < chars.len() && is_ident(chars[i]) {
                i += 1;
            }
            let name: String = chars[start..i].iter().collect();
            // A `.` directly after the name is a dereference; `?.` is not.
            if i + 1 >= chars.len() || chars[i] != '.' || !is_ident(chars[i + 1]) {
                continue;
            }
            if declared == Some(name.as_str()) {
                continue;
            }
            let member_start = i + 1;
            let mut end = member_start;
            while end < chars.len() && is_ident(chars[end]) {
                end += 1;
            }
            let member: String = chars[member_start..end].iter().collect();
            let mut expr = format!("{name}.{member}");
            if end + 1 < chars.len() && chars[end] == '(' && chars[end + 1] == ')' {
                expr.push_str("()");
            }
            out.push((number, expr));
            i = end;
        }
    }
    out
}

/// Name declared by `val name...` or `var name...`, if any.
fn declared_name(line: &str) -> Option<&str> {
    let trimmed = line.trim_start();
    let rest = trimmed
        .strip_prefix("val ")
        .or_else(|| trimmed.strip_prefix("var "))?
        .trim_start();
    let end = rest.find(|c: char| !is_ident(c)).unwrap_or(rest.len());
    if end == 0 {
        None
    } else {
        Some(&rest[..end])
    }
}

/// Identifier characters accepted by the scanners.
fn is_ident(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Whether `name` is proven non-null at `line`.
///
/// `line` is 1-based. The window is the three lines above it plus the line
/// itself: `if (name != null)`, a safe call `name?.`, an elvis fallback
/// `name ?:`, `requireNotNull(name)`, or an early `return` after a
/// `name == null` check all count as guards.
pub fn is_guarded(lines: &[&str], line: usize, name: &str) -> bool {
    if line == 0 || lines.is_empty() {
        return false;
    }
    let end = line.min(lines.len());
    let start = end.saturating_sub(4);
    let mut null_checked = false;
    for text in &lines[start..end] {
        // Why: whitespace is not significant for any guard form, so comparing
        // without it accepts both `if (x != null)` and `if(x!=null)`.
        let compact: String = text.chars().filter(|c| !c.is_whitespace()).collect();
        if compact.contains(&format!("if({name}!=null)")) {
            return true;
        }
        if compact.contains(&format!("{name}?."))
            || compact.contains(&format!("{name}?:"))
            || compact.contains(&format!("requireNotNull({name})"))
        {
            return true;
        }
        if compact.contains(&format!("{name}==null")) {
            null_checked = true;
        }
        // Why: `if (x == null) return` proves x is non-null for everything
        // after it, which is the early-return guard the IDE recognises.
        if null_checked && compact.contains("return") {
            return true;
        }
    }
    false
}

/// Nullability warnings for every unguarded dereference of a nullable value.
///
/// The message names the line, the variable and the exact access so the user
/// can jump straight to it: `line 12: name may be null at name.length`.
pub fn warnings(text: &str) -> Vec<String> {
    let lines: Vec<&str> = text.lines().collect();
    let variables = parse(text);
    let mut out = Vec::new();
    for (line, expr) in dereferences(text) {
        let base = expr.split('.').next().unwrap_or(expr.as_str());
        let nullable = variables
            .iter()
            .any(|variable| variable.name == base && variable.nullable);
        if nullable && !is_guarded(&lines, line, base) {
            out.push(format!("line {line}: {base} may be null at {expr}"));
        }
    }
    out
}

/// One-line count for the inspection result: `3 nullability warning(s)`.
pub fn summary(warnings: &[String]) -> String {
    format!("{} nullability warning(s)", warnings.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn variable(name: &str, nullable: bool, line: usize) -> Variable {
        Variable {
            name: name.to_string(),
            nullable,
            line,
        }
    }

    #[test]
    fn parse_nullable_by_type() {
        let vars = parse("val name: String? = \"a\"");
        assert_eq!(vars, vec![variable("name", true, 1)]);
    }

    #[test]
    fn parse_nullable_by_null_init() {
        let vars = parse("var x: Int = null");
        assert_eq!(vars, vec![variable("x", true, 1)]);
    }

    #[test]
    fn parse_non_null() {
        let vars = parse("val ok: String = \"a\"");
        assert_eq!(vars, vec![variable("ok", false, 1)]);
    }

    #[test]
    fn dereferences_line_numbers() {
        let text = "val a = 1\nname.length\nname.foo";
        assert_eq!(
            dereferences(text),
            vec![
                (2, "name.length".to_string()),
                (3, "name.foo".to_string()),
            ]
        );
    }

    #[test]
    fn dereferences_skip_safe_call() {
        assert!(dereferences("name?.length").is_empty());
    }

    #[test]
    fn guarded_by_if() {
        let lines = ["if (name != null)", "name.length"];
        assert!(is_guarded(&lines, 2, "name"));
    }

    #[test]
    fn guarded_by_elvis() {
        let lines = ["val n = name ?: \"\"", "name.length"];
        assert!(is_guarded(&lines, 2, "name"));
    }

    #[test]
    fn guarded_by_require_not_null() {
        let lines = ["requireNotNull(name)", "name.length"];
        assert!(is_guarded(&lines, 2, "name"));
    }

    #[test]
    fn guarded_by_early_return() {
        let lines = ["if (name == null) return", "name.length"];
        assert!(is_guarded(&lines, 2, "name"));
    }

    #[test]
    fn unguarded_warning() {
        let text = "val name: String? = null\nname.length";
        assert_eq!(
            warnings(text),
            vec!["line 2: name may be null at name.length".to_string()]
        );
    }

    #[test]
    fn summary_counts() {
        let all = ["a".to_string(), "b".to_string(), "c".to_string()];
        assert_eq!(summary(&all), "3 nullability warning(s)");
    }

    #[test]
    fn no_warnings() {
        let text = "val ok: String = \"a\"\nok.length";
        assert!(warnings(text).is_empty());
    }
}
