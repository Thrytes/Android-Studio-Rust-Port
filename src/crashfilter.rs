//! Crash-issue filtering by app release.
//!
//! Crash reports are keyed to the version and build that produced them, while
//! the IDE knows which release the current source corresponds to. This module
//! parses an issue dump, matches issues against that release and groups the
//! results for the crash view:
//!
//! ```text
//! ISSUE-1 1.4.2 (42) 12 NullPointerException at Foo.kt:12
//! ```
//!
//! Everything here is std-only and never panics: a line that does not carry
//! all five fields is skipped.

use std::collections::BTreeMap;

/// One crash issue from the dump.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CrashIssue {
    /// Stable issue id, e.g. `ISSUE-1`.
    pub id: String,
    /// App version, e.g. `1.4.2`.
    pub version: String,
    /// Build number from the parentheses, e.g. `42`.
    pub build: u32,
    /// Number of crashes observed for this issue.
    pub count: u32,
    /// Exception text, usually ending in an `at File.kt:line` frame.
    pub message: String,
}

/// Parse every well-formed issue line in `text`, in order.
pub fn parse(text: &str) -> Vec<CrashIssue> {
    text.lines().filter_map(issue_from_line).collect()
}

/// True when `issue` belongs to `release`.
///
/// `release` is either `1.4.2 (42)` - version and build must both match - or
/// `1.4.2`, which matches any build of that version.
pub fn matches(issue: &CrashIssue, release: &str) -> bool {
    match split_release(release) {
        Some((version, Some(build))) => issue.version == version && issue.build == build,
        Some((version, None)) => issue.version == version,
        // An unparsable release narrows nothing, so it must not widen either.
        None => false,
    }
}

/// Issues matching `release`, most crashes first and then by id.
pub fn filter<'a>(issues: &'a [CrashIssue], release: &str) -> Vec<&'a CrashIssue> {
    let mut kept: Vec<&CrashIssue> = issues
        .iter()
        .filter(|issue| matches(issue, release))
        .collect();
    kept.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.id.cmp(&b.id)));
    kept
}

/// Total crash count per version, versions in descending order.
///
/// The order is plain string comparison, not a version-aware compare: it is
/// right for the usual single-digit components but puts `1.9` above `1.10`.
pub fn by_version(issues: &[CrashIssue]) -> Vec<(String, u32)> {
    let mut totals: BTreeMap<&str, u32> = BTreeMap::new();
    for issue in issues {
        *totals.entry(issue.version.as_str()).or_insert(0) += issue.count;
    }
    let mut grouped: Vec<(String, u32)> = totals
        .into_iter()
        .map(|(version, count)| (version.to_string(), count))
        .collect();
    grouped.sort_by(|a, b| b.0.cmp(&a.0));
    grouped
}

/// One-line overview, e.g. `3 issue(s), 17 crash(es) across 2 version(s)`.
pub fn summary(issues: &[CrashIssue]) -> String {
    let crashes: u32 = issues.iter().map(|issue| issue.count).sum();
    let versions = by_version(issues).len();
    format!(
        "{} issue(s), {} crash(es) across {} version(s)",
        issues.len(),
        crashes,
        versions
    )
}

/// The `at File.kt:12` frame of an issue, as file and line.
///
/// The last `at ...` occurrence wins: a message may mention "at" in prose,
/// while the deepest frame is the one worth opening in the editor.
pub fn map_to_source(issue: &CrashIssue) -> Option<(String, usize)> {
    let frame = issue
        .message
        .rsplit_once(" at ")
        .map(|(_, frame)| frame)
        .or_else(|| issue.message.strip_prefix("at "))?;
    let (file, line) = frame.trim().rsplit_once(':')?;
    let file = file.trim();
    if file.is_empty() {
        return None;
    }
    // A frame without a numeric line has nowhere to jump to.
    let line = line.trim().parse().ok()?;
    Some((file.to_string(), line))
}

/// One issue from one line, or `None` when a field is missing or malformed.
fn issue_from_line(raw: &str) -> Option<CrashIssue> {
    let mut rest = raw;
    let id = take_field(&mut rest)?;
    let version = take_field(&mut rest)?;
    let build = take_field(&mut rest)?;
    let count = take_field(&mut rest)?;
    let message = rest.trim();
    // A crash without a message cannot be shown or grouped in the view.
    if message.is_empty() {
        return None;
    }

    let build = build.strip_prefix('(')?.strip_suffix(')')?;
    // `u32::from_str` also accepts a leading '+', which is not a build or count.
    if !is_digits(build) || !is_digits(count) {
        return None;
    }
    Some(CrashIssue {
        id: id.to_string(),
        version: version.to_string(),
        build: build.parse().ok()?,
        count: count.parse().ok()?,
        message: message.to_string(),
    })
}

/// Split a release filter into its version and optional build.
fn split_release(release: &str) -> Option<(&str, Option<u32>)> {
    let release = release.trim();
    if release.is_empty() {
        return None;
    }
    match release.split_once('(') {
        Some((version, tail)) => {
            let build = tail.strip_suffix(')')?;
            let version = version.trim();
            if version.is_empty() || !is_digits(build) {
                return None;
            }
            Some((version, Some(build.parse().ok()?)))
        }
        None => Some((release, None)),
    }
}

/// Take the next whitespace-delimited field, leaving `rest` after it.
fn take_field<'a>(rest: &mut &'a str) -> Option<&'a str> {
    let trimmed = rest.trim_start();
    if trimmed.is_empty() {
        *rest = trimmed;
        return None;
    }
    let end = trimmed.find(char::is_whitespace).unwrap_or(trimmed.len());
    let field = &trimmed[..end];
    *rest = &trimmed[end..];
    Some(field)
}

/// Non-empty ASCII digits only.
fn is_digits(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Vec<CrashIssue> {
        parse(
            "ISSUE-1 1.4.2 (42) 12 NullPointerException at Foo.kt:12\n\
             ISSUE-2 1.4.2 (42) 5 IllegalStateException at Bar.kt:7\n\
             ISSUE-3 1.4.1 (41) 3 IllegalArgumentException at Baz.kt:3\n\
             ISSUE-4 1.4.2 (43) 2 IOException at Qux.kt:9",
        )
    }

    #[test]
    fn parse_reads_two_issue_lines() {
        let issues = parse(
            "ISSUE-1 1.4.2 (42) 12 NullPointerException at Foo.kt:12\n\
             ISSUE-2 1.4.1 (41) 3 IllegalStateException at Bar.kt:7",
        );
        assert_eq!(issues.len(), 2);
        assert_eq!(issues[0].id, "ISSUE-1");
        assert_eq!(issues[0].version, "1.4.2");
        assert_eq!(issues[0].build, 42);
        assert_eq!(issues[0].count, 12);
        assert_eq!(issues[0].message, "NullPointerException at Foo.kt:12");
        assert_eq!(issues[1].id, "ISSUE-2");
        assert_eq!(issues[1].build, 41);
    }

    #[test]
    fn malformed_lines_are_skipped() {
        let text = "\
\n\
   \n\
not an issue\n\
ISSUE-1 1.4.2 (42)\n\
ISSUE-1 1.4.2 42 12 missing parens\n\
ISSUE-1 1.4.2 (x) 12 non-numeric build\n\
ISSUE-1 1.4.2 (42) x non-numeric count\n\
ISSUE-1 1.4.2 (42) 12\n\
ISSUE-1 1.4.2 (42) 12 kept at Kept.kt:1";
        let issues = parse(text);
        assert_eq!(issues.len(), 1, "{issues:?}");
        assert_eq!(issues[0].id, "ISSUE-1");
        assert_eq!(issues[0].message, "kept at Kept.kt:1");
    }

    #[test]
    fn matches_requires_the_build_when_given() {
        let issue = &sample()[0]; // 1.4.2 (42)
        assert!(matches(issue, "1.4.2 (42)"));
        assert!(!matches(issue, "1.4.2 (43)"));
        assert!(!matches(issue, "1.4.3 (42)"));
    }

    #[test]
    fn matches_any_build_for_a_version_only_release() {
        let issues = sample();
        assert!(matches(&issues[0], "1.4.2"));
        // Same version, different build: still the same release line.
        assert!(matches(&issues[3], "1.4.2"));
        assert_eq!(filter(&issues, "1.4.2").len(), 3);
    }

    #[test]
    fn no_match_for_other_release_or_malformed_filter() {
        let issue = &sample()[0];
        assert!(!matches(issue, "1.4.0"));
        assert!(!matches(issue, "1.4.2 ()"));
        assert!(!matches(issue, ""));
        assert!(filter(&sample(), "9.9.9").is_empty());
    }

    #[test]
    fn filter_sorts_by_count_then_id() {
        let issues = sample();
        let kept = filter(&issues, "1.4.2 (42)");
        let ids: Vec<&str> = kept.iter().map(|issue| issue.id.as_str()).collect();
        assert_eq!(ids, ["ISSUE-1", "ISSUE-2"]);
        assert_eq!(kept[0].count, 12);
        assert_eq!(kept[1].count, 5);
    }

    #[test]
    fn by_version_totals_counts() {
        let grouped = by_version(&sample());
        assert_eq!(
            grouped,
            vec![("1.4.2".to_string(), 19), ("1.4.1".to_string(), 3)]
        );
        assert!(by_version(&[]).is_empty());
    }

    #[test]
    fn summary_reports_issues_crashes_and_versions() {
        // 12 + 5 + 3 + 2 crashes over two distinct versions.
        assert_eq!(
            summary(&sample()),
            "4 issue(s), 22 crash(es) across 2 version(s)"
        );
        assert_eq!(summary(&[]), "0 issue(s), 0 crash(es) across 0 version(s)");
    }

    #[test]
    fn map_to_source_finds_the_frame() {
        let issues = sample();
        assert_eq!(
            map_to_source(&issues[0]),
            Some(("Foo.kt".to_string(), 12))
        );
        // The last frame wins when the message mentions more than one.
        let issue = CrashIssue {
            message: "wrapped at Wrapper.kt:1 caused at Inner.kt:99".to_string(),
            ..issues[0].clone()
        };
        assert_eq!(
            map_to_source(&issue),
            Some(("Inner.kt".to_string(), 99))
        );
    }

    #[test]
    fn map_to_source_without_frame_is_none() {
        let issue = CrashIssue {
            message: "NullPointerException".to_string(),
            ..sample()[0].clone()
        };
        assert_eq!(map_to_source(&issue), None);
        let broken = CrashIssue {
            message: "crash at Foo.kt".to_string(),
            ..issue
        };
        assert_eq!(map_to_source(&broken), None);
    }
}
