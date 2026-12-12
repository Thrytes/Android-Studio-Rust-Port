//! Structural search and replace over source text.
//!
//! Patterns are literal fragments separated by `$name$` placeholders, for
//! example `fn $name$($args$)`. Matching is deliberately simple and
//! non-greedy: each placeholder captures the shortest run up to the next
//! literal, a trailing placeholder runs to the end of the text, and every
//! start offset is tried so occurrences may overlap. Replacement rewrites the
//! matches from the end so earlier byte offsets stay valid.
//!
//! The module is std-only and self-contained: it can be exercised on its own
//! with `rustc --test`, and reused by Replace in Files without pulling in a
//! regex engine.

/// One piece of a parsed pattern.
enum Part {
    /// Exact text that must appear in the source.
    Literal(String),
    /// `$name$`: captures text between the surrounding literals.
    Placeholder(String),
}

/// One match: where it landed plus the placeholder bindings in order.
struct Match {
    /// Byte offset where the matched construct starts.
    start: usize,
    /// Byte offset just past the matched construct.
    end: usize,
    /// `(name, captured text)` pairs, in placeholder order.
    bindings: Vec<(String, String)>,
}

/// Splits a pattern into literals and placeholders.
///
/// A `$` always opens a placeholder, so an odd number of dollars is an error
/// rather than literal text: that is what `validate` reports to the user.
fn parse(pattern: &str) -> Result<Vec<Part>, String> {
    let mut parts = Vec::new();
    let mut rest = pattern;

    loop {
        let Some(open) = rest.find('$') else {
            if !rest.is_empty() {
                parts.push(Part::Literal(rest.to_string()));
            }
            return Ok(parts);
        };
        if open > 0 {
            parts.push(Part::Literal(rest[..open].to_string()));
        }
        let after = &rest[open + 1..];
        let Some(close) = after.find('$') else {
            return Err(format!(
                "unbalanced `$` at byte {}",
                pattern.len() - rest.len() + open
            ));
        };
        let name = &after[..close];
        if name.is_empty() {
            return Err("empty placeholder name `$$`".to_string());
        }
        parts.push(Part::Placeholder(name.to_string()));
        rest = &after[close + 1..];
    }
}

/// Lists placeholder names once each, in first-seen order.
///
/// The scan is lenient: a malformed tail is ignored so the UI can show the
/// names typed so far while the user is still editing the pattern.
pub fn placeholders(pattern: &str) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    let mut rest = pattern;
    while let Some(open) = rest.find('$') {
        let after = &rest[open + 1..];
        let Some(close) = after.find('$') else { break };
        let name = &after[..close];
        if !name.is_empty() && !names.iter().any(|existing| existing.as_str() == name) {
            names.push(name.to_string());
        }
        rest = &after[close + 1..];
    }
    names
}

/// Checks that `pattern` is well formed.
///
/// Rejects an unbalanced `$`, an empty `$$` name and a placeholder used twice;
/// a repeated name would make the binding set ambiguous.
pub fn validate(pattern: &str) -> Result<(), String> {
    let parts = parse(pattern)?;
    let mut seen: Vec<&str> = Vec::new();
    for part in &parts {
        if let Part::Placeholder(name) = part {
            if seen.contains(&name.as_str()) {
                return Err(format!("duplicate placeholder `${}$`", name));
            }
            seen.push(name);
        }
    }
    Ok(())
}

/// Finds every match of `pattern` in `text`, as binding sets in placeholder
/// order.
pub fn matches(pattern: &str, text: &str) -> Vec<Vec<(String, String)>> {
    find_matches(pattern, text)
        .into_iter()
        .map(|found| found.bindings)
        .collect()
}

/// Returns the first value bound to `name`.
fn lookup<'a>(bindings: &'a [(String, String)], name: &str) -> Option<&'a str> {
    bindings
        .iter()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.as_str())
}

/// Substitutes `$name$` in `template` with the matching binding.
///
/// Unknown placeholders stay literal so the user can see what was not bound;
/// `$$` and a lone trailing `$` are kept as typed.
pub fn replace(template: &str, bindings: &[(String, String)]) -> String {
    let mut replaced = String::with_capacity(template.len());
    let mut rest = template;

    while let Some(open) = rest.find('$') {
        replaced.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let Some(close) = after.find('$') else {
            // No closing dollar: the remainder is plain text.
            replaced.push('$');
            rest = after;
            continue;
        };
        let name = &after[..close];
        let token_end = open + 1 + close + 1;
        match lookup(bindings, name) {
            Some(value) if !name.is_empty() => replaced.push_str(value),
            _ => replaced.push_str(&rest[open..token_end]),
        }
        rest = &rest[token_end..];
    }

    replaced.push_str(rest);
    replaced
}

/// Shows each match as `old -> new` for a replacement preview.
pub fn preview(pattern: &str, template: &str, text: &str) -> Vec<String> {
    find_matches(pattern, text)
        .iter()
        .map(|found| {
            format!(
                "{} -> {}",
                &text[found.start..found.end],
                replace(template, &found.bindings)
            )
        })
        .collect()
}

/// Rewrites every match of `pattern` with `template`, returning the new text
/// and the number of replacements.
///
/// Matches are applied from the end so the offsets of earlier matches stay
/// valid. Overlapping matches keep the first one only: splicing a later match
/// would otherwise reach into text that was already rewritten.
pub fn apply(pattern: &str, template: &str, text: &str) -> (String, usize) {
    let mut kept: Vec<Match> = Vec::new();
    for found in find_matches(pattern, text) {
        if disjoint(kept.last(), &found) {
            kept.push(found);
        }
    }

    let count = kept.len();
    let mut result = text.to_string();
    for found in kept.iter().rev() {
        result.replace_range(found.start..found.end, &replace(template, &found.bindings));
    }
    (result, count)
}

/// Whether `found` can be spliced after `previous` without touching its text.
///
/// An empty match exactly at the previous end adds nothing and would duplicate
/// the replacement, so it is dropped; adjacent non-empty matches are fine.
fn disjoint(previous: Option<&Match>, found: &Match) -> bool {
    match previous {
        None => true,
        Some(previous) => {
            found.start > previous.end
                || (found.start == previous.end && found.end > found.start)
        }
    }
}

/// Finds all matches, spans included.
fn find_matches(pattern: &str, text: &str) -> Vec<Match> {
    let parts = match parse(pattern) {
        Ok(parts) => parts,
        // An invalid pattern has no meaningful match set; `validate` is the
        // entry point that reports the problem.
        Err(_) => return Vec::new(),
    };
    // Searching for nothing would match at every offset, which is noise.
    if parts.is_empty() {
        return Vec::new();
    }

    let mut found = Vec::new();
    for start in 0..=text.len() {
        if !text.is_char_boundary(start) {
            continue;
        }
        if let Some((end, bindings)) = match_at(&parts, text, start) {
            found.push(Match {
                start,
                end,
                bindings,
            });
        }
    }
    found
}

/// Tries to match `parts` starting exactly at `start`.
///
/// A leading literal anchors the match; a pattern that starts with a
/// placeholder can therefore begin anywhere. Taking the shortest capture for
/// each placeholder is complete: it leaves the most text for the remaining
/// parts, and later literals only search forward.
fn match_at(parts: &[Part], text: &str, start: usize) -> Option<(usize, Vec<(String, String)>)> {
    let mut pos = start;
    let mut index = 0;
    let mut bindings = Vec::new();

    if let Some(Part::Literal(literal)) = parts.first() {
        if !text[start..].starts_with(literal.as_str()) {
            return None;
        }
        pos = start + literal.len();
        index = 1;
    }

    while index < parts.len() {
        match &parts[index] {
            Part::Placeholder(name) => match parts.get(index + 1) {
                None => {
                    // Trailing placeholder: it owns the rest of the text.
                    bindings.push((name.clone(), text[pos..].to_string()));
                    pos = text.len();
                    index += 1;
                }
                Some(Part::Literal(literal)) => {
                    let offset = text[pos..].find(literal.as_str())?;
                    bindings.push((name.clone(), text[pos..pos + offset].to_string()));
                    pos += offset + literal.len();
                    index += 2;
                }
                Some(Part::Placeholder(_)) => {
                    // Adjacent placeholders have an empty literal between them,
                    // so the shortest run is no run at all.
                    bindings.push((name.clone(), String::new()));
                    index += 1;
                }
            },
            Part::Literal(literal) => {
                // Two literals in a row never come out of `parse`, but keep the
                // matcher total anyway.
                let offset = text[pos..].find(literal.as_str())?;
                pos += offset + literal.len();
                index += 1;
            }
        }
    }

    Some((pos, bindings))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pairs(bindings: &[(&str, &str)]) -> Vec<(String, String)> {
        bindings
            .iter()
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect()
    }

    #[test]
    fn placeholders_are_ordered_and_deduped() {
        assert_eq!(
            placeholders("$b$ $a$ $b$ $c$ $a$"),
            vec!["b".to_string(), "a".to_string(), "c".to_string()]
        );
    }

    #[test]
    fn validate_accepts_balanced_unique_pattern() {
        assert_eq!(validate("fn $name$($args$)"), Ok(()));
    }

    #[test]
    fn validate_rejects_unbalanced_dollar() {
        assert!(validate("fn $name$($args").is_err());
    }

    #[test]
    fn validate_rejects_empty_name() {
        assert!(validate("cost $$").is_err());
    }

    #[test]
    fn validate_rejects_duplicate_placeholder() {
        assert!(validate("$a$ + $a$").is_err());
    }

    #[test]
    fn matches_single_occurrence() {
        assert_eq!(
            matches("fn $name$()", "fn main()"),
            vec![pairs(&[("name", "main")])]
        );
    }

    #[test]
    fn matches_two_occurrences() {
        assert_eq!(
            matches("fn $name$()", "fn a() fn b()"),
            vec![pairs(&[("name", "a")]), pairs(&[("name", "b")])]
        );
    }

    #[test]
    fn placeholder_captures_until_next_literal() {
        assert_eq!(
            matches("let $x$ = $y$;", "let a = b;"),
            vec![pairs(&[("x", "a"), ("y", "b")])]
        );
    }

    #[test]
    fn trailing_placeholder_runs_to_end() {
        assert_eq!(
            matches("hello $name$", "hello world and more"),
            vec![pairs(&[("name", "world and more")])]
        );
    }

    #[test]
    fn replace_substitutes_known_and_keeps_unknown() {
        let bindings = pairs(&[("a", "1")]);
        assert_eq!(replace("$a$ + $b$", &bindings), "1 + $b$");
    }

    #[test]
    fn preview_shows_old_and_new() {
        assert_eq!(
            preview("fn $name$()", "def $name$()", "fn a() fn b()"),
            vec!["fn a() -> def a()", "fn b() -> def b()"]
        );
    }

    #[test]
    fn apply_replaces_every_match_and_counts() {
        let (text, count) = apply("fn $name$()", "def $name$()", "fn a() fn b()");
        assert_eq!(text, "def a() def b()");
        assert_eq!(count, 2);
    }

    #[test]
    fn no_match_leaves_text_alone() {
        assert!(matches("fn $name$()", "struct Keep;").is_empty());
        assert!(preview("fn $name$()", "def $name$()", "struct Keep;").is_empty());
        assert_eq!(
            apply("fn $name$()", "def $name$()", "struct Keep;"),
            ("struct Keep;".to_string(), 0)
        );
    }
}
