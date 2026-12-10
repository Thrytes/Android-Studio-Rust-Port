//! Blame annotations for the editor gutter.
//!
//! `git blame --line-porcelain` prints one record per source line: a header
//! with the commit and line numbers, metadata such as author and summary,
//! and finally the source text prefixed with a tab. The tab line is the only
//! reliable record terminator, so everything after it must be treated as
//! source, never as metadata. Malformed or truncated output is skipped
//! instead of causing a panic.

use std::collections::BTreeMap;

/// One annotated source line from `git blame --line-porcelain`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BlameLine {
    /// 1-based line number in the final file.
    pub line: usize,
    /// Full object name of the commit that last touched the line.
    pub commit: String,
    pub author: String,
    pub summary: String,
    /// Unix timestamp of the commit, 0 when absent or unparsable.
    pub time: u64,
}

/// Parse every complete porcelain record, skipping malformed ones.
pub fn parse_porcelain(output: &str) -> Vec<BlameLine> {
    let mut parsed = Vec::new();
    let mut pending: Option<Pending> = None;

    for raw in output.lines() {
        // Check the tab first: a source line may itself look like a header or
        // like `author ...`, and must never start or extend a record.
        if raw.starts_with('\t') {
            if let Some(record) = pending.take() {
                parsed.push(record.into_line());
            }
            continue;
        }
        if let Some((commit, line)) = parse_header(raw) {
            // A header without a preceding source line means truncated
            // output; there is nothing to annotate, so drop the fragment.
            pending = Some(Pending {
                commit,
                line,
                author: String::new(),
                summary: String::new(),
                time: 0,
            });
            continue;
        }
        if let Some(record) = pending.as_mut() {
            record.apply_metadata(raw);
        }
    }

    parsed
}

/// Author of the annotation for a 1-based line number.
pub fn author_of<'a>(lines: &'a [BlameLine], line: usize) -> Option<&'a str> {
    // Records are not guaranteed to be ordered, so scan instead of indexing.
    lines
        .iter()
        .find(|entry| entry.line == line)
        .map(|entry| entry.author.as_str())
}

/// Author counts, busiest first; ties are ordered by author name.
pub fn summarize(lines: &[BlameLine]) -> Vec<(String, usize)> {
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for entry in lines {
        *counts.entry(entry.author.as_str()).or_insert(0) += 1;
    }
    let mut ranked: Vec<(String, usize)> = counts
        .into_iter()
        .map(|(author, count)| (author.to_string(), count))
        .collect();
    ranked.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    ranked
}

/// Fields collected between a header line and its tab-terminated source line.
struct Pending {
    commit: String,
    line: usize,
    author: String,
    summary: String,
    time: u64,
}

impl Pending {
    /// Metadata lines are `key value`; unknown keys (mail, tz, filename...)
    /// are ignored, and broken values fall back to the field default.
    fn apply_metadata(&mut self, raw: &str) {
        let Some((key, value)) = raw.split_once(' ') else {
            return;
        };
        match key {
            "author" => self.author = value.to_string(),
            "author-time" => self.time = value.trim().parse().unwrap_or(0),
            "summary" => self.summary = value.to_string(),
            _ => {}
        }
    }

    fn into_line(self) -> BlameLine {
        BlameLine {
            line: self.line,
            commit: self.commit,
            author: self.author,
            summary: self.summary,
            time: self.time,
        }
    }
}

/// Recognize `<40-hex> <orig-line> <final-line> [<group>]` and keep the
/// final line number, which is what the gutter displays.
fn parse_header(raw: &str) -> Option<(String, usize)> {
    let mut parts = raw.split_whitespace();
    let commit = parts.next()?;
    // Porcelain writes the full object name; a short word here is metadata
    // such as `previous`, not a new record.
    if commit.len() != 40 || !commit.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let _orig: usize = parts.next()?.parse().ok()?;
    let final_line: usize = parts.next()?.parse().ok()?;
    Some((commit.to_string(), final_line))
}

#[cfg(test)]
mod tests {
    use super::*;

    // Two complete records, shaped like real `git blame --line-porcelain`.
    const TWO_RECORDS: &str = "\
aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa 1 1 2
author Alice
author-mail <alice@example.com>
author-time 1700000000
author-tz +0000
committer Alice
committer-time 1700000000
summary Add the parser
filename src/lib.rs
\tfn main() {}
bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb 2 2 1
author Bob
author-time 1700000100
summary Fix the bug
\tlet x = 1;";

    fn blame(line: usize, author: &str) -> BlameLine {
        BlameLine {
            line,
            commit: "c".repeat(40),
            author: author.to_string(),
            summary: String::new(),
            time: 0,
        }
    }

    #[test]
    fn parses_two_records() {
        let lines = parse_porcelain(TWO_RECORDS);
        assert_eq!(lines.len(), 2);

        assert_eq!(lines[0].line, 1);
        assert_eq!(lines[0].commit, "a".repeat(40));
        assert_eq!(lines[0].author, "Alice");
        assert_eq!(lines[0].summary, "Add the parser");
        assert_eq!(lines[0].time, 1_700_000_000);

        assert_eq!(lines[1].line, 2);
        assert_eq!(lines[1].commit, "b".repeat(40));
        assert_eq!(lines[1].author, "Bob");
        assert_eq!(lines[1].summary, "Fix the bug");
        assert_eq!(lines[1].time, 1_700_000_100);
    }

    #[test]
    fn tab_prefixed_source_is_never_metadata() {
        let output = format!(
            "{} 1 1 1\nauthor Real\n\tlet s = \"author Fake\"; // summary: nope\n\tauthor Still Fake\n",
            "d".repeat(40)
        );
        let lines = parse_porcelain(&output);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].author, "Real");
        assert_eq!(lines[0].summary, "");
    }

    #[test]
    fn source_line_that_looks_like_header_does_not_start_a_record() {
        let output = format!(
            "{} 1 1 1\nauthor Alice\n\t{} 9 9 1\n",
            "f".repeat(40),
            "a".repeat(40)
        );
        let lines = parse_porcelain(&output);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].line, 1);
        assert_eq!(lines[0].author, "Alice");
    }

    #[test]
    fn missing_fields_default_gracefully() {
        let output = format!(
            "{} 7 9 1\nauthor-time not-a-number\n\tsource\n",
            "d".repeat(40)
        );
        let lines = parse_porcelain(&output);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].line, 9);
        assert_eq!(lines[0].commit, "d".repeat(40));
        assert_eq!(lines[0].author, "");
        assert_eq!(lines[0].summary, "");
        assert_eq!(lines[0].time, 0);
    }

    #[test]
    fn malformed_output_does_not_panic() {
        let lines = parse_porcelain("\nnot a header\nauthor Nobody\n\torphan source\n");
        assert!(lines.is_empty());
    }

    #[test]
    fn author_of_hit_and_miss() {
        let lines = vec![blame(3, "Alice")];
        assert_eq!(author_of(&lines, 3), Some("Alice"));
        assert_eq!(author_of(&lines, 4), None);
    }

    #[test]
    fn summarize_orders_by_count_then_author() {
        let lines = vec![
            blame(1, "Bob"),
            blame(2, "Alice"),
            blame(3, "Alice"),
            blame(4, "Carol"),
            blame(5, "Bob"),
        ];
        let counts = summarize(&lines);
        assert_eq!(
            counts,
            vec![
                ("Alice".to_string(), 2),
                ("Bob".to_string(), 2),
                ("Carol".to_string(), 1),
            ]
        );
        assert!(summarize(&[]).is_empty());
    }
}
