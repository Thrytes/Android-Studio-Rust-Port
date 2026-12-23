//! Failed-test attachments rendered inline in their result entry.
//!
//! A failing instrumentation test writes screenshots, logs and traces into the
//! build's outputs directory. Making the user locate that file by hand breaks
//! the failure flow, so the result entry lists the test's own attachments and
//! opens them in place. This module is deliberately self-contained (no
//! `crate::` references), so `rustc --test src/inlineattach.rs` can verify it
//! as its own crate root.

/// One file a test emitted, tagged with the test that produced it.
///
/// `kind` is `"screenshot"`, `"log"` or `"trace"`; `path` is as reported by the
/// test runner (usually relative to the build outputs directory).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attachment {
    pub test: String,
    pub kind: String,
    pub path: String,
}

/// Parses `test kind path` lines from a test report.
///
/// Blank and malformed lines are skipped rather than failing the whole report:
/// one bad row must not hide every attachment. The result is sorted by test
/// then kind so a test's entries stay together in a stable display order.
pub fn parse(text: &str) -> Vec<Attachment> {
    let mut attachments = Vec::new();
    for line in text.lines() {
        let mut fields = line.split_whitespace();
        // A row without all three fields carries no usable attachment.
        let (Some(test), Some(kind), Some(path)) = (fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        attachments.push(Attachment {
            test: test.to_string(),
            kind: kind.to_string(),
            path: path.to_string(),
        });
    }
    attachments.sort_by(|a, b| a.test.cmp(&b.test).then_with(|| a.kind.cmp(&b.kind)));
    attachments
}

/// All attachments belonging to exactly `test`.
///
/// Exact matching keeps a test from inheriting files of a similarly named one
/// (for example `testA` versus `testAB`).
pub fn for_test<'a>(attachments: &'a [Attachment], test: &str) -> Vec<&'a Attachment> {
    attachments.iter().filter(|a| a.test == test).collect()
}

/// One-line header for an attachment: `[screenshot] shot.png (max 480 px)`.
///
/// Only the file name is shown; the full path lives in the tooltip/opener, and
/// `max_width` is the width the preview will be scaled to.
pub fn inline(attachment: &Attachment, max_width: u32) -> String {
    format!(
        "[{}] {} (max {} px)",
        attachment.kind,
        file_name(&attachment.path),
        max_width
    )
}

/// Attachments whose path is not in `existing`, sorted by path.
///
/// `existing` is what the runner actually wrote to disk; entries missing from
/// it are reported instead of opening a dead link.
pub fn missing<'a>(attachments: &'a [Attachment], existing: &[String]) -> Vec<&'a Attachment> {
    let mut missing: Vec<&Attachment> = attachments
        .iter()
        .filter(|a| !existing.iter().any(|path| path == &a.path))
        .collect();
    missing.sort_by(|a, b| a.path.cmp(&b.path));
    missing
}

/// `N attachment(s) for M test(s)`, counting distinct tests.
pub fn summary(attachments: &[Attachment]) -> String {
    let mut tests: Vec<&str> = attachments.iter().map(|a| a.test.as_str()).collect();
    tests.sort_unstable();
    tests.dedup();
    format!(
        "{} attachment(s) for {} test(s)",
        attachments.len(),
        tests.len()
    )
}

/// Last path component, accepting both separators (reports mix `/` and `\`).
fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    const REPORT: &str = "\
com.app.B.testB log outputs/b.log
com.app.A.testA screenshot outputs/shot.png
com.app.A.testA log outputs/a.log
";

    fn names<'a>(attachments: &'a [&'a Attachment]) -> Vec<&'a str> {
        attachments.iter().map(|a| a.path.as_str()).collect()
    }

    #[test]
    fn parses_two_sorted() {
        let parsed = parse(
            "com.app.B.testB log outputs/b.log\n\
             com.app.A.testA screenshot outputs/shot.png\n",
        );

        assert_eq!(parsed.len(), 2);
        // Sorted by test, so A comes before B even though B was listed first.
        assert_eq!(parsed[0].test, "com.app.A.testA");
        assert_eq!(parsed[0].kind, "screenshot");
        assert_eq!(parsed[1].test, "com.app.B.testB");
    }

    #[test]
    fn filters_by_test() {
        let parsed = parse(REPORT);
        let found = for_test(&parsed, "com.app.A.testA");

        // Both of A's entries, sorted by kind: log before screenshot.
        assert_eq!(names(&found), vec!["outputs/a.log", "outputs/shot.png"]);
    }

    #[test]
    fn unknown_test_is_empty() {
        let parsed = parse(REPORT);

        assert!(for_test(&parsed, "com.app.A").is_empty());
        assert!(for_test(&parsed, "com.app.A.testAB").is_empty());
    }

    #[test]
    fn formats_inline() {
        let attachment = Attachment {
            test: "com.app.A.testA".into(),
            kind: "screenshot".into(),
            path: "outputs/shot.png".into(),
        };

        assert_eq!(
            inline(&attachment, 480),
            "[screenshot] shot.png (max 480 px)"
        );

        // Windows-style paths must reduce to the same file name.
        let windows = Attachment {
            path: r"outputs\shot.png".into(),
            ..attachment
        };
        assert_eq!(inline(&windows, 480), "[screenshot] shot.png (max 480 px)");
    }

    #[test]
    fn missing_none() {
        let parsed = parse(REPORT);
        let existing = vec![
            "outputs/a.log".to_string(),
            "outputs/b.log".to_string(),
            "outputs/shot.png".to_string(),
        ];

        assert!(missing(&parsed, &existing).is_empty());
    }

    #[test]
    fn missing_one() {
        let parsed = parse(REPORT);
        let existing = vec!["outputs/a.log".to_string(), "outputs/b.log".to_string()];

        assert_eq!(
            names(&missing(&parsed, &existing)),
            vec!["outputs/shot.png"]
        );
    }

    #[test]
    fn summarizes() {
        assert_eq!(summary(&parse(REPORT)), "3 attachment(s) for 2 test(s)");
    }

    #[test]
    fn empty_report() {
        let parsed = parse("");

        assert!(parsed.is_empty());
        assert_eq!(summary(&parsed), "0 attachment(s) for 0 test(s)");
        assert!(for_test(&parsed, "com.app.A.testA").is_empty());
        assert!(missing(&parsed, &[]).is_empty());
    }
}
