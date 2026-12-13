//! Release shrinking diagnostics (parity catalog RS-705).
//!
//! R8 explains each class it refuses to shrink with a "why are you keeping"
//! line. This module parses those lines and follows a retained class back to
//! the keep rule that pinned it or to the entry point that reaches it.
//!
//! Accepted line shapes:
//!
//! ```text
//! com.app.Foo kept by rule 'keep class com.app.Foo'
//! com.app.Bar kept because it is an entry point
//! ```

use std::collections::BTreeMap;

/// One retained class and why the shrinker kept it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Keep {
    /// Binary name of the retained class, e.g. `com.app.Foo`.
    pub class: String,
    /// Why it survived, e.g. `kept because it is an entry point`.
    pub reason: String,
    /// Keep rule text when a rule pinned the class; `None` for entry points.
    pub rule: Option<String>,
}

/// Parse why-are-you-keeping lines into keeps sorted by class.
///
/// Lines without a `kept` marker are ignored: shrinker output is noisy and a
/// line without a retention decision cannot be attributed to a class.
pub fn parse(text: &str) -> Vec<Keep> {
    let mut keeps = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        let Some((class, reason)) = split_kept(line) else {
            continue;
        };
        keeps.push(Keep {
            class: class.to_string(),
            rule: rule_of(reason),
            reason: reason.to_string(),
        });
    }
    keeps.sort_by(|a, b| a.class.cmp(&b.class));
    keeps
}

/// Find the keep for an exact class name, else for a suffix of it.
///
/// Exact wins so `com.app.Foo` is never shadowed by another class that merely
/// ends with the same text. The suffix path only matches whole name segments,
/// so `Foo` finds `com.app.Foo` but `oo` does not.
pub fn explain<'a>(keeps: &'a [Keep], class: &str) -> Option<&'a Keep> {
    let class = class.trim();
    if let Some(exact) = keeps.iter().find(|keep| keep.class == class) {
        return Some(exact);
    }
    keeps.iter().find(|keep| suffix_match(&keep.class, class))
}

/// Group keeps by keep rule text (or `(no rule)`), classes sorted in each group.
///
/// Groups are sorted too, so two runs over the same input always print alike.
pub fn by_rule(keeps: &[Keep]) -> Vec<(String, Vec<&Keep>)> {
    let mut groups: BTreeMap<&str, Vec<&Keep>> = BTreeMap::new();
    for keep in keeps {
        let rule = keep.rule.as_deref().unwrap_or("(no rule)");
        groups.entry(rule).or_default().push(keep);
    }
    groups
        .into_iter()
        .map(|(rule, mut members)| {
            members.sort_by(|a, b| a.class.cmp(&b.class));
            (rule.to_string(), members)
        })
        .collect()
}

/// Keeps whose reason mentions an entry point, in class order.
pub fn entry_points(keeps: &[Keep]) -> Vec<&Keep> {
    keeps
        .iter()
        .filter(|keep| keep.reason.to_ascii_lowercase().contains("entry"))
        .collect()
}

/// One-line result, e.g. `4 class(es) kept: 2 by rule, 2 as entry points`.
pub fn summary(keeps: &[Keep]) -> String {
    let by_rule = keeps.iter().filter(|keep| keep.rule.is_some()).count();
    let entry = entry_points(keeps).len();
    format!(
        "{} class(es) kept: {} by rule, {} as entry points",
        keeps.len(),
        by_rule,
        entry
    )
}

/// Split `com.app.Foo kept ...` into the class name and the reason text.
fn split_kept(line: &str) -> Option<(&str, &str)> {
    let at = line.find(" kept ")?;
    let class = line[..at].trim();
    let reason = line[at + 1..].trim();
    if class.is_empty() || reason.is_empty() {
        return None;
    }
    Some((class, reason))
}

/// Quoted rule text from `kept by rule '...'`.
///
/// The rule is taken between the first and last quote because a rule such as
/// `keep class com.app.Foo { *; }` contains spaces and braces.
fn rule_of(reason: &str) -> Option<String> {
    if !reason.starts_with("kept by rule") {
        return None;
    }
    let start = reason.find('\'')?;
    let end = reason.rfind('\'')?;
    if end <= start {
        return None;
    }
    Some(reason[start + 1..end].to_string())
}

/// Whether `query` is a whole trailing segment of `class`.
fn suffix_match(class: &str, query: &str) -> bool {
    if query.is_empty() || !class.ends_with(query) {
        return false;
    }
    let prefix = &class[..class.len() - query.len()];
    matches!(prefix.chars().next_back(), Some('.') | Some('$'))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Vec<Keep> {
        parse(
            "com.app.Bar kept because it is an entry point\n\
             com.app.Foo kept by rule 'keep class com.app.Foo'\n\
             com.app.Baz kept by rule 'keep class com.app.Foo'\n\
             com.app.Qux kept because it is an entry point",
        )
    }

    fn classes<'a>(members: &[&'a Keep]) -> Vec<&'a str> {
        members.iter().map(|keep| keep.class.as_str()).collect()
    }

    #[test]
    fn parse_rule_line() {
        assert_eq!(
            parse("com.app.Foo kept by rule 'keep class com.app.Foo'"),
            vec![Keep {
                class: "com.app.Foo".to_string(),
                reason: "kept by rule 'keep class com.app.Foo'".to_string(),
                rule: Some("keep class com.app.Foo".to_string()),
            }]
        );
    }

    #[test]
    fn parse_entry_line() {
        assert_eq!(
            parse("com.app.Bar kept because it is an entry point"),
            vec![Keep {
                class: "com.app.Bar".to_string(),
                reason: "kept because it is an entry point".to_string(),
                rule: None,
            }]
        );
    }

    #[test]
    fn parse_sorted() {
        let keeps = sample();
        let names: Vec<&str> = keeps.iter().map(|keep| keep.class.as_str()).collect();
        assert_eq!(
            names,
            vec!["com.app.Bar", "com.app.Baz", "com.app.Foo", "com.app.Qux"]
        );
    }

    #[test]
    fn explain_exact() {
        let keeps = sample();
        let found = explain(&keeps, "com.app.Foo").unwrap();
        assert_eq!(found.rule.as_deref(), Some("keep class com.app.Foo"));
    }

    #[test]
    fn explain_suffix() {
        let keeps = sample();
        assert_eq!(explain(&keeps, "Foo").unwrap().class, "com.app.Foo");
        assert_eq!(explain(&keeps, "Bar").unwrap().class, "com.app.Bar");
    }

    #[test]
    fn explain_missing() {
        let keeps = sample();
        assert!(explain(&keeps, "oo").is_none());
        assert!(explain(&keeps, "com.app.Nope").is_none());
    }

    #[test]
    fn by_rule_grouping() {
        let keeps = sample();
        let grouped = by_rule(&keeps);
        assert_eq!(grouped.len(), 2);
        assert_eq!(grouped[0].0, "(no rule)");
        assert_eq!(classes(&grouped[0].1), vec!["com.app.Bar", "com.app.Qux"]);
        assert_eq!(grouped[1].0, "keep class com.app.Foo");
        assert_eq!(classes(&grouped[1].1), vec!["com.app.Baz", "com.app.Foo"]);
    }

    #[test]
    fn entry_points_filter() {
        let keeps = sample();
        let entries = entry_points(&keeps);
        assert_eq!(classes(&entries), vec!["com.app.Bar", "com.app.Qux"]);
    }

    #[test]
    fn summary_counts() {
        assert_eq!(
            summary(&sample()),
            "4 class(es) kept: 2 by rule, 2 as entry points"
        );
    }

    #[test]
    fn empty_input() {
        assert_eq!(parse(""), Vec::new());
        assert!(explain(&[], "com.app.Foo").is_none());
        assert!(by_rule(&[]).is_empty());
        assert!(entry_points(&[]).is_empty());
        assert_eq!(summary(&[]), "0 class(es) kept: 0 by rule, 0 as entry points");
    }
}
