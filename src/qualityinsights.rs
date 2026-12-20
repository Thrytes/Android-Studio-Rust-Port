//! App Quality Insights: issue parsing, release filtering and source mapping.
//!
//! Crashlytics and Android Vitals export issues as flat lines. The IDE only
//! shows the issues that belong to the release it has checked out, needs an
//! authorized client before it may fetch anything, and turns an issue's frame
//! into a file and line the editor can open. This module is the transport-free
//! part of that: parse, filter, map and summarize.
//!
//! ```text
//! CRASH-1 crash 1.4.2 Main.kt:12
//! ```

use std::collections::BTreeSet;

/// One quality issue.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Issue {
    /// Stable issue id, e.g. `CRASH-1`.
    pub id: String,
    /// Issue kind, e.g. `crash`, `anr` or `vitals`.
    pub kind: String,
    /// App version the issue was reported from, when the export carries one.
    pub version: Option<String>,
    /// Deepest source frame as (file, line), when the export carries one.
    pub source: Option<(String, usize)>,
}

/// Parse every well-formed issue line in `text`, in order.
///
/// A line is `id kind [version] [file:line]`; the two optional fields may
/// appear in either order because exports are not consistent about it. A
/// token counts as a source only when the part after the last `:` is a line
/// number, so a version such as `1.4.2` is never mistaken for one.
pub fn parse(text: &str) -> Vec<Issue> {
    let mut issues = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut fields = line.split_whitespace();
        let (Some(id), Some(kind)) = (fields.next(), fields.next()) else {
            continue;
        };
        let mut version = None;
        let mut source = None;
        for token in fields {
            if let Some(frame) = parse_source(token) {
                // The first frame is the deepest one in these exports, so it
                // is the one worth opening in the editor.
                if source.is_none() {
                    source = Some(frame);
                }
            } else if version.is_none() && looks_like_version(token) {
                version = Some(token.trim_start_matches('v').to_string());
            }
        }
        issues.push(Issue {
            id: id.to_string(),
            kind: kind.to_string(),
            version,
            source,
        });
    }
    issues
}

/// `Main.kt:12` as (file, line), or `None` when the token is not a frame.
fn parse_source(token: &str) -> Option<(String, usize)> {
    let (file, line) = token.rsplit_once(':')?;
    if file.is_empty() {
        return None;
    }
    // A non-numeric suffix is a version tag or a URL scheme, not a line.
    let line = line.parse().ok()?;
    Some((file.to_string(), line))
}

/// True for `1.4.2`, `v1.4.2` or a bare build number like `42`.
fn looks_like_version(token: &str) -> bool {
    let token = token.trim_start_matches('v');
    token
        .chars()
        .next()
        .is_some_and(|first| first.is_ascii_digit())
}

/// Issues that can belong to `version`, in input order.
///
/// An issue tagged with another version is dropped. An untagged issue is
/// kept: without a version there is no evidence it belongs to a different
/// release, and hiding it would lose real crashes.
pub fn current_release<'a>(issues: &'a [Issue], version: &str) -> Vec<&'a Issue> {
    issues
        .iter()
        .filter(|issue| issue.version.as_deref().map_or(true, |tag| tag == version))
        .collect()
}

/// `Main.kt:12` for the editor, or `None` when the issue has no frame.
pub fn to_source(issue: &Issue) -> Option<String> {
    issue
        .source
        .as_ref()
        .map(|(file, line)| format!("{file}:{line}"))
}

/// Project file that contains the issue's frame, with its line number.
///
/// The export only carries a file name (`Main.kt`), so each project path is
/// compared by suffix after normalising separators and case. The first match
/// wins; `None` when the issue has no frame or nothing matches.
pub fn resolve_source(issue: &Issue, files: &[String]) -> Option<String> {
    let (file, line) = issue.source.as_ref()?;
    let needle = normalize(file);
    let matched = files.iter().find(|candidate| {
        let candidate = normalize(candidate);
        candidate == needle || candidate.ends_with(&format!("/{needle}"))
    })?;
    Some(format!("{matched}:{line}"))
}

/// Separators unified and lowercased, as on Windows.
fn normalize(path: &str) -> String {
    path.replace('\\', "/")
        .trim_start_matches("./")
        .to_ascii_lowercase()
}

/// One issue per id, keeping the first occurrence.
///
/// An export can repeat an issue (one line per frame or per device); keeping
/// the first keeps the list stable and the summary honest.
pub fn dedupe(issues: &[Issue]) -> Vec<Issue> {
    let mut unique: Vec<Issue> = Vec::new();
    for issue in issues {
        if !unique.iter().any(|known| known.id == issue.id) {
            unique.push(issue.clone());
        }
    }
    unique
}

/// Counts per issue kind, sorted by kind name.
pub fn by_kind(issues: &[Issue]) -> Vec<(String, usize)> {
    let mut counts: Vec<(String, usize)> = Vec::new();
    for issue in issues {
        match counts.iter_mut().find(|(kind, _)| kind == &issue.kind) {
            Some((_, count)) => *count += 1,
            None => counts.push((issue.kind.clone(), 1)),
        }
    }
    counts.sort_by(|a, b| a.0.cmp(&b.0));
    counts
}

/// Whether an API credential is present.
///
/// An empty or whitespace-only token is what a signed-out settings field
/// contains; treating it as authorized would send an anonymous request that
/// can only fail.
pub fn authorized(credentials: Option<&str>) -> bool {
    credentials.is_some_and(|token| !token.trim().is_empty())
}

/// One-line overview, e.g. `3 issue(s) of 2 kind(s) across 2 version(s)`.
pub fn summary(issues: &[Issue]) -> String {
    let kinds: BTreeSet<&str> = issues.iter().map(|issue| issue.kind.as_str()).collect();
    let versions: BTreeSet<&str> = issues
        .iter()
        .filter_map(|issue| issue.version.as_deref())
        .collect();
    format!(
        "{} issue(s) of {} kind(s) across {} version(s)",
        issues.len(),
        kinds.len(),
        versions.len()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Vec<Issue> {
        parse(
            "CRASH-1 crash 1.4.2 Main.kt:12\n\
             ANR-2 anr 1.4.2\n\
             VITALS-3 vitals 2.0.0 SlowFragment.kt:88\n\
             CRASH-4 crash\n\
             # a comment\n\
             bad\n",
        )
    }

    #[test]
    fn parse_full_line() {
        let issues = sample();
        assert_eq!(issues.len(), 4);
        assert_eq!(issues[0].id, "CRASH-1");
        assert_eq!(issues[0].kind, "crash");
        assert_eq!(issues[0].version.as_deref(), Some("1.4.2"));
        assert_eq!(
            issues[0].source,
            Some(("Main.kt".to_string(), 12))
        );
        assert_eq!(issues[1].version.as_deref(), Some("1.4.2"));
        assert_eq!(issues[1].source, None);
        assert_eq!(issues[2].version.as_deref(), Some("2.0.0"));
        assert_eq!(issues[3].version, None);
        assert_eq!(issues[3].source, None);
    }

    #[test]
    fn parse_optional_fields_in_either_order() {
        let issues = parse("CRASH-5 crash Main.kt:7 1.4.2\n");
        assert_eq!(issues[0].version.as_deref(), Some("1.4.2"));
        assert_eq!(issues[0].source, Some(("Main.kt".to_string(), 7)));
    }

    #[test]
    fn parse_bare_build_number_is_a_version() {
        let issues = parse("CRASH-6 crash 42\n");
        assert_eq!(issues[0].version.as_deref(), Some("42"));
    }

    #[test]
    fn current_release_filters_versions() {
        let issues = sample();
        let current = current_release(&issues, "1.4.2");
        // The two 1.4.2 issues plus the untagged one; 2.0.0 is excluded.
        let ids: Vec<&str> = current.iter().map(|issue| issue.id.as_str()).collect();
        assert_eq!(ids, vec!["CRASH-1", "ANR-2", "CRASH-4"]);
    }

    #[test]
    fn to_source_maps_frame() {
        let issues = sample();
        assert_eq!(to_source(&issues[0]).as_deref(), Some("Main.kt:12"));
        assert_eq!(to_source(&issues[1]), None);
    }

    #[test]
    fn authorized_requires_a_token() {
        assert!(!authorized(None));
        assert!(!authorized(Some("")));
        assert!(!authorized(Some("   ")));
        assert!(authorized(Some("api-key")));
    }

    #[test]
    fn summary_counts_kinds_and_versions() {
        assert_eq!(
            summary(&sample()),
            "4 issue(s) of 3 kind(s) across 2 version(s)"
        );
        assert_eq!(
            summary(&[]),
            "0 issue(s) of 0 kind(s) across 0 version(s)"
        );
    }

    #[test]
    fn empty() {
        assert!(parse("").is_empty());
        assert!(current_release(&[], "1.0").is_empty());
    }

    #[test]
    fn resolve_source_matches_the_project_path() {
        let issues = sample();
        let files = vec![
            r"C:\proj\app\src\main\java\com\example\Main.kt".to_string(),
            r"C:\proj\app\src\main\java\com\example\SlowFragment.kt".to_string(),
        ];
        assert_eq!(
            resolve_source(&issues[0], &files).as_deref(),
            Some(r"C:\proj\app\src\main\java\com\example\Main.kt:12")
        );
        assert_eq!(
            resolve_source(&issues[2], &files).as_deref(),
            Some(r"C:\proj\app\src\main\java\com\example\SlowFragment.kt:88")
        );
        // No frame, or a file that is not in the project.
        assert_eq!(resolve_source(&issues[1], &files), None);
        assert_eq!(resolve_source(&issues[0], &[]), None);
    }

    #[test]
    fn dedupe_keeps_the_first_issue_per_id() {
        let issues = parse(
            "CRASH-1 crash 1.4.2 Main.kt:12\n\
             CRASH-1 crash 1.5.0 Other.kt:3\n\
             CRASH-2 anr\n",
        );
        let unique = dedupe(&issues);
        assert_eq!(unique.len(), 2);
        assert_eq!(unique[0].version.as_deref(), Some("1.4.2"));
        assert_eq!(unique[0].source, Some(("Main.kt".to_string(), 12)));
    }

    #[test]
    fn by_kind_counts_and_sorts() {
        assert_eq!(
            by_kind(&sample()),
            vec![
                ("anr".to_string(), 1),
                ("crash".to_string(), 2),
                ("vitals".to_string(), 1),
            ]
        );
        assert!(by_kind(&[]).is_empty());
    }
}
