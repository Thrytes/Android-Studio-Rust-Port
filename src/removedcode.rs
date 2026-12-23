//! R8 usage report inspection (parity catalog RS-717).
//!
//! A release build's `usage.txt` lists what R8 removed and why:
//!
//! ```text
//! com.app.Foo.bar() -> removed (unused)
//! - com.app.Foo field
//! ```
//!
//! [`parse`] keeps those removals, [`find`] locates one member by full name or
//! trailing segment, and [`by_reason`] / [`summary`] group them for a report.
//! Lines marked kept belong to [`parse_keep`] instead.
//!
//! This module is std-only and self-contained so it can be compiled and
//! tested on its own (`rustc --test src/removedcode.rs`).

use std::collections::BTreeMap;

/// One member R8 dropped from the release build.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Removed {
    /// Qualified member name, e.g. `com.app.Foo.bar()` or `com.app.Foo field`.
    pub member: String,
    /// Why it was removed, e.g. `unused` or `unreachable`.
    pub reason: String,
}

/// Parse R8 usage lines into removals sorted by member.
///
/// Accepted forms are `member -> removed (reason)`, `member -> removed`, and
/// the shorthand `- member`. A missing reason defaults to `unused`. Lines
/// marked kept are not removals and are left to [`parse_keep`]; blank lines
/// and `#` comments are skipped.
pub fn parse(text: &str) -> Vec<Removed> {
    let mut removed = Vec::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let line = strip_removed_marker(line);
        let (member, status) = match line.split_once("->") {
            Some((member, status)) => (member.trim(), Some(status.trim())),
            None => (line, None),
        };
        if member.is_empty() {
            continue;
        }
        // A kept line is not a removal even though it names a member.
        if status.is_some_and(|status| status.to_ascii_lowercase().contains("kept")) {
            continue;
        }
        let reason = status
            .and_then(reason_of)
            .unwrap_or_else(|| "unused".to_string());
        removed.push(Removed {
            member: member.to_string(),
            reason,
        });
    }
    removed.sort_by(|a, b| a.member.cmp(&b.member));
    removed
}

/// Find a removal by exact member name, else by whole trailing segment.
///
/// Exact wins so `com.app.Foo.bar()` is never shadowed by another class that
/// merely ends with the same text. The suffix path only matches at a segment
/// boundary, so `Foo.bar()` finds `com.app.Foo.bar()` but `oo.bar()` does not.
pub fn find<'a>(removed: &'a [Removed], member: &str) -> Option<&'a Removed> {
    let member = member.trim();
    if let Some(exact) = removed.iter().find(|entry| entry.member == member) {
        return Some(exact);
    }
    removed
        .iter()
        .find(|entry| suffix_match(&entry.member, member))
}

/// Group removals by reason, groups and members sorted.
///
/// Groups are sorted too, so two runs over the same input always print alike.
pub fn by_reason(removed: &[Removed]) -> Vec<(String, Vec<&Removed>)> {
    let mut groups: BTreeMap<&str, Vec<&Removed>> = BTreeMap::new();
    for entry in removed {
        groups.entry(entry.reason.as_str()).or_default().push(entry);
    }
    groups
        .into_iter()
        .map(|(reason, mut members)| {
            members.sort_by(|a, b| a.member.cmp(&b.member));
            (reason.to_string(), members)
        })
        .collect()
}

/// One-line digest such as `3 removed member(s): 2 unused, 1 unreachable`.
///
/// Reasons are ordered by count, most common first, with the reason name as a
/// tie-breaker so the line is stable across runs.
pub fn summary(removed: &[Removed]) -> String {
    if removed.is_empty() {
        return "0 removed member(s)".to_string();
    }
    let mut counts: Vec<(String, usize)> = by_reason(removed)
        .into_iter()
        .map(|(reason, members)| (reason, members.len()))
        .collect();
    counts.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let parts: Vec<String> = counts
        .iter()
        .map(|(reason, count)| format!("{count} {reason}"))
        .collect();
    format!("{} removed member(s): {}", removed.len(), parts.join(", "))
}

/// Members named by lines marked kept, in file order.
///
/// A line is kept when its status after `->` says so (`-> kept`) or when it
/// carries a `(kept)` marker directly.
pub fn parse_keep(text: &str) -> Vec<String> {
    let mut kept = Vec::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let line = strip_removed_marker(line);
        let (member, status) = match line.split_once("->") {
            Some((member, status)) => (member.trim(), Some(status.trim())),
            // Without an arrow the marker trails the member: `Foo field (kept)`.
            None => (without_keep_marker(line), None),
        };
        if member.is_empty() || !is_kept(status, line) {
            continue;
        }
        kept.push(member.to_string());
    }
    kept
}

/// Drop the leading `-` removal marker R8 writes in shorthand lines.
fn strip_removed_marker(line: &str) -> &str {
    match line.strip_prefix('-') {
        Some(rest) if rest.starts_with(' ') || rest.starts_with('\t') => rest.trim_start(),
        _ => line,
    }
}

/// Parenthesized reason from a status such as `removed (unused)`.
fn reason_of(status: &str) -> Option<String> {
    let open = status.find('(')?;
    let close = status[open + 1..].find(')')?;
    let reason = status[open + 1..open + 1 + close].trim();
    if reason.is_empty() {
        None
    } else {
        Some(reason.to_string())
    }
}

/// Does the query end a member at a whole segment boundary?
fn suffix_match(member: &str, query: &str) -> bool {
    if query.is_empty() {
        return false;
    }
    let Some(prefix) = member.strip_suffix(query) else {
        return false;
    };
    // `.` separates class from member, ` ` separates a field from its class,
    // and `$` is the nested-class separator.
    matches!(
        prefix.chars().next_back(),
        Some('.') | Some(' ') | Some('$')
    )
}

/// Member text without a trailing `(kept)` or ` kept` marker.
fn without_keep_marker(line: &str) -> &str {
    let lower = line.to_ascii_lowercase();
    if let Some(index) = lower.rfind("(kept)") {
        return line[..index].trim_end();
    }
    if let Some(index) = lower.rfind(" kept") {
        return line[..index].trim_end();
    }
    line
}

/// Is this line marked kept?
fn is_kept(status: Option<&str>, line: &str) -> bool {
    if let Some(status) = status {
        return status.to_ascii_lowercase().contains("kept");
    }
    let line = line.to_ascii_lowercase();
    line.contains("(kept)") || line.contains(" kept")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn members(removed: &[Removed]) -> Vec<&str> {
        removed.iter().map(|entry| entry.member.as_str()).collect()
    }

    fn group_members<'a>(members: &[&'a Removed]) -> Vec<&'a str> {
        members.iter().map(|entry| entry.member.as_str()).collect()
    }

    #[test]
    fn parse_two_members_sorted() {
        let removed = parse(
            "com.app.Zed.run() -> removed (unused)\n\
             - com.app.Foo field\n",
        );
        assert_eq!(
            members(&removed),
            vec!["com.app.Foo field", "com.app.Zed.run()"]
        );
    }

    #[test]
    fn reason_defaults_to_unused() {
        let removed = parse("- com.app.Foo field\n");
        assert_eq!(removed.len(), 1);
        assert_eq!(removed[0].reason, "unused");
    }

    #[test]
    fn keeps_explicit_reason() {
        let removed = parse("com.app.Foo.bar() -> removed (unreachable)");
        assert_eq!(removed.len(), 1);
        assert_eq!(removed[0].reason, "unreachable");
    }

    #[test]
    fn find_exact_suffix_and_missing() {
        let removed = parse(
            "com.app.Foo.bar() -> removed (unused)\n\
             com.app.Other.bar() -> removed (unused)\n\
             com.app.Foo field\n",
        );
        assert_eq!(
            find(&removed, "com.app.Foo.bar()").map(|entry| entry.member.as_str()),
            Some("com.app.Foo.bar()")
        );
        assert_eq!(
            find(&removed, "Foo.bar()").map(|entry| entry.member.as_str()),
            Some("com.app.Foo.bar()")
        );
        // A partial segment is not a whole suffix.
        assert!(find(&removed, "oo.bar()").is_none());
        assert!(find(&removed, "missing()").is_none());
    }

    #[test]
    fn groups_by_reason_sorted() {
        let removed = parse(
            "com.app.C -> removed (unused)\n\
             com.app.B -> removed (unreachable)\n\
             com.app.A -> removed (unused)\n",
        );
        let groups = by_reason(&removed);
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].0, "unreachable");
        assert_eq!(group_members(&groups[0].1), vec!["com.app.B"]);
        assert_eq!(groups[1].0, "unused");
        assert_eq!(group_members(&groups[1].1), vec!["com.app.A", "com.app.C"]);
    }

    #[test]
    fn summary_counts_reasons() {
        let removed = parse(
            "com.app.A -> removed (unused)\n\
             com.app.B -> removed (unused)\n\
             com.app.C -> removed (unreachable)\n",
        );
        assert_eq!(
            summary(&removed),
            "3 removed member(s): 2 unused, 1 unreachable"
        );
    }

    #[test]
    fn parse_keep_reads_kept_lines() {
        let kept = parse_keep(
            "com.app.Foo.keep() -> kept\n\
             com.app.Bar.gone() -> removed (unused)\n\
             - com.app.Baz field (kept)\n",
        );
        assert_eq!(kept, vec!["com.app.Foo.keep()", "com.app.Baz field"]);
    }

    #[test]
    fn parse_skips_kept_and_comments() {
        let removed = parse(
            "# usage report\n\
             com.app.Foo.kept() -> kept\n\
             \n\
             com.app.Foo.gone() -> removed (unused)\n",
        );
        assert_eq!(members(&removed), vec!["com.app.Foo.gone()"]);
    }

    #[test]
    fn empty_report() {
        let removed = parse("");
        assert!(removed.is_empty());
        assert!(find(&removed, "anything").is_none());
        assert!(by_reason(&removed).is_empty());
        assert_eq!(summary(&removed), "0 removed member(s)");
        assert!(parse_keep("").is_empty());
    }
}
