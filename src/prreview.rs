//! Pull request review: comments anchored to a file line at a revision.
//!
//! Review threads arrive as a flat text stream, one comment per line:
//!
//! ```text
//! app/Main.kt:12 @abc123 | looks good
//! app/Main.kt:12 @def456 | agreed
//! ```
//!
//! The module parses that stream, groups comments into threads, computes the
//! line diff a reviewer sees, and flags comments whose revision is no longer
//! current. All line numbers are 1-based.

use std::collections::BTreeMap;

/// One review comment anchored to `path` at `line` for `revision`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewComment {
    pub path: String,
    pub line: usize,
    pub revision: String,
    pub body: String,
}

/// Parse `path:line @revision | body` lines, sorted by path then line.
///
/// Malformed lines are skipped rather than failing the whole review.
pub fn parse_comments(text: &str) -> Vec<ReviewComment> {
    let mut comments = Vec::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        // The body may itself contain '|', so only the first one separates it.
        let Some((head, body)) = line.split_once('|') else {
            continue;
        };
        let Some((location, revision)) = split_location_and_revision(head) else {
            continue;
        };
        // rsplit_once keeps drive letters and other ':' in the path intact.
        let Some((path, number)) = location.rsplit_once(':') else {
            continue;
        };
        let Ok(line_no) = number.trim().parse::<usize>() else {
            continue;
        };
        let path = path.trim();
        if path.is_empty() {
            continue;
        }
        comments.push(ReviewComment {
            path: path.to_string(),
            line: line_no,
            revision: revision.to_string(),
            body: body.trim().to_string(),
        });
    }
    // Why: stable sort keeps the input order of two comments on the same line.
    comments.sort_by(|a, b| a.path.cmp(&b.path).then(a.line.cmp(&b.line)));
    comments
}

/// Split `path:line @revision` into the location and the revision (no `@`).
fn split_location_and_revision(head: &str) -> Option<(&str, &str)> {
    let head = head.trim();
    let split = head.rfind(char::is_whitespace)?;
    let location = head[..split].trim();
    let revision = head[split..].trim().strip_prefix('@')?;
    if location.is_empty() || revision.is_empty() {
        return None;
    }
    Some((location, revision))
}

/// Minimal LCS line diff: removed lines are `- old`, added lines are `+ new`.
pub fn line_diff(old: &str, new: &str) -> Vec<String> {
    let old: Vec<&str> = old.lines().collect();
    let new: Vec<&str> = new.lines().collect();
    let n = old.len();
    let m = new.len();

    // lcs[i][j] is the LCS length of old[i..] and new[j..]. Suffix lengths let
    // us walk forward and emit the diff in reading order.
    let mut lcs = vec![vec![0usize; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            lcs[i][j] = if old[i] == new[j] {
                lcs[i + 1][j + 1] + 1
            } else {
                lcs[i + 1][j].max(lcs[i][j + 1])
            };
        }
    }

    let mut diff = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < n && j < m {
        if old[i] == new[j] {
            i += 1;
            j += 1;
        } else if lcs[i + 1][j] >= lcs[i][j + 1] {
            // Why: on ties prefer removals so a replaced line reads
            // "- old" before "+ new".
            diff.push(format!("- {}", old[i]));
            i += 1;
        } else {
            diff.push(format!("+ {}", new[j]));
            j += 1;
        }
    }
    while i < n {
        diff.push(format!("- {}", old[i]));
        i += 1;
    }
    while j < m {
        diff.push(format!("+ {}", new[j]));
        j += 1;
    }
    diff
}

/// Group comments into `path:line` threads, sorted by path then line.
pub fn threads(comments: &[ReviewComment]) -> Vec<(String, Vec<&ReviewComment>)> {
    // Why: the line stays a number in the key, so `path:10` sorts after
    // `path:2` instead of before it as plain string comparison would.
    let mut grouped: BTreeMap<(&str, usize), Vec<&ReviewComment>> = BTreeMap::new();
    for comment in comments {
        grouped
            .entry((comment.path.as_str(), comment.line))
            .or_default()
            .push(comment);
    }
    grouped
        .into_iter()
        .map(|((path, line), thread)| (format!("{}:{}", path, line), thread))
        .collect()
}

/// Whether the comment was written against a revision other than the current one.
pub fn outdated(comment: &ReviewComment, current_revision: &str) -> bool {
    comment.revision != current_revision
}

/// Short display anchor, e.g. `Main.kt:12 @abc123`.
pub fn anchor(comment: &ReviewComment) -> String {
    // Why: the thread list already shows the directory, so the anchor keeps
    // only the file name (both separators appear on Windows paths).
    let file = comment
        .path
        .rsplit(['/', '\\'])
        .find(|part| !part.is_empty())
        .unwrap_or(&comment.path);
    format!("{}:{} @{}", file, comment.line, comment.revision)
}

/// One-line review status, e.g. `5 comment(s), 2 outdated`.
pub fn summary(comments: &[ReviewComment], current_revision: &str) -> String {
    let outdated_count = comments
        .iter()
        .filter(|comment| outdated(comment, current_revision))
        .count();
    format!("{} comment(s), {} outdated", comments.len(), outdated_count)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn comment(path: &str, line: usize, revision: &str, body: &str) -> ReviewComment {
        ReviewComment {
            path: path.to_string(),
            line,
            revision: revision.to_string(),
            body: body.to_string(),
        }
    }

    #[test]
    fn parses_two_comments_sorted_by_path_then_line() {
        let text = "src/Util.kt:3 @def456 | rename\napp/Main.kt:12 @abc123 | looks good";
        let comments = parse_comments(text);
        assert_eq!(comments.len(), 2);
        assert_eq!(comments[0].path, "app/Main.kt");
        assert_eq!(comments[0].line, 12);
        assert_eq!(comments[0].body, "looks good");
        assert_eq!(comments[1].path, "src/Util.kt");
        assert_eq!(comments[1].line, 3);
    }

    #[test]
    fn parse_strips_the_revision_marker() {
        let comments = parse_comments("app/Main.kt:12 @abc123 | looks good");
        assert_eq!(comments.len(), 1);
        assert_eq!(comments[0].revision, "abc123");
    }

    #[test]
    fn line_diff_reports_an_added_line() {
        assert_eq!(line_diff("a\nc", "a\nb\nc"), vec!["+ b".to_string()]);
    }

    #[test]
    fn line_diff_reports_a_removed_line() {
        assert_eq!(line_diff("a\nb\nc", "a\nc"), vec!["- b".to_string()]);
    }

    #[test]
    fn threads_group_comments_by_path_and_line() {
        let comments = vec![
            comment("b.kt", 2, "r1", "first"),
            comment("a.kt", 1, "r1", "only"),
            comment("b.kt", 2, "r2", "second"),
        ];
        let grouped = threads(&comments);
        assert_eq!(grouped.len(), 2);
        assert_eq!(grouped[0].0, "a.kt:1");
        assert_eq!(grouped[0].1.len(), 1);
        assert_eq!(grouped[1].0, "b.kt:2");
        assert_eq!(grouped[1].1.len(), 2);
    }

    #[test]
    fn outdated_is_true_for_another_revision() {
        assert!(outdated(&comment("a.kt", 1, "abc123", "x"), "def456"));
    }

    #[test]
    fn outdated_is_false_for_the_current_revision() {
        assert!(!outdated(&comment("a.kt", 1, "abc123", "x"), "abc123"));
    }

    #[test]
    fn anchor_shows_file_name_only() {
        assert_eq!(
            anchor(&comment("app/Main.kt", 12, "abc123", "x")),
            "Main.kt:12 @abc123"
        );
        assert_eq!(
            anchor(&comment("app\\Main.kt", 12, "abc123", "x")),
            "Main.kt:12 @abc123"
        );
    }

    #[test]
    fn summary_counts_comments_and_outdated_ones() {
        let comments = vec![
            comment("a.kt", 1, "abc123", "x"),
            comment("b.kt", 2, "def456", "y"),
            comment("c.kt", 3, "abc123", "z"),
        ];
        assert_eq!(summary(&comments, "abc123"), "3 comment(s), 1 outdated");
    }

    #[test]
    fn empty_inputs_give_empty_results() {
        assert!(parse_comments("").is_empty());
        assert!(line_diff("", "").is_empty());
        assert!(threads(&[]).is_empty());
        assert_eq!(summary(&[], "abc123"), "0 comment(s), 0 outdated");
    }
}
