//! Merge coverage sessions: combine complementary runs from the same build and
//! report coverage over the union of their lines.
//!
//! Input is one record per line: `session=<name> <file>:<line> hit|miss`.
//! Lines are 1-based. Std-only so this module also compiles as its own crate
//! root for a quick `rustc --test` check.

use std::collections::{BTreeMap, BTreeSet};

/// One coverage run: session name plus `(file, line, hit)` records.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Session {
    pub name: String,
    pub lines: Vec<(String, usize, bool)>,
}

/// Parse session text into sessions ordered by name, lines by file then line.
pub fn parse(text: &str) -> Vec<Session> {
    let mut by_name: BTreeMap<String, Vec<(String, usize, bool)>> = BTreeMap::new();
    for raw in text.lines() {
        if let Some((name, record)) = parse_record(raw) {
            by_name.entry(name.to_string()).or_default().push(record);
        }
    }
    // BTreeMap already yields sessions ordered by name.
    by_name
        .into_iter()
        .map(|(name, mut lines)| {
            lines.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
            Session { name, lines }
        })
        .collect()
}

/// Split one record into `(session name, (file, line, hit))`.
///
/// Returns `None` for malformed records: one bad line should not throw away a
/// whole coverage log.
fn parse_record(raw: &str) -> Option<(&str, (String, usize, bool))> {
    let mut fields = raw.split_whitespace();
    let tag = fields.next()?;
    let location = fields.next()?;
    let state = fields.next()?;
    if fields.next().is_some() {
        return None; // trailing junk, not a record we understand
    }
    let name = tag.strip_prefix("session=")?;
    let (file, line) = location.rsplit_once(':')?;
    let line: usize = line.parse().ok()?;
    if name.is_empty() || file.is_empty() || line == 0 {
        return None; // lines are 1-based, so 0 is never valid
    }
    let hit = match state {
        "hit" => true,
        "miss" => false,
        _ => return None,
    };
    Some((name, (file.to_string(), line, hit)))
}

/// Merge two sessions from the same build: a line is covered when either run
/// hit it, and lines seen by only one run are kept.
pub fn merge(a: &Session, b: &Session) -> Session {
    let mut lines = BTreeMap::new();
    or_hits(&mut lines, &a.lines);
    or_hits(&mut lines, &b.lines);
    Session {
        name: format!("{}+{}", a.name, b.name),
        lines: lines
            .into_iter()
            .map(|((file, line), hit)| (file, line, hit))
            .collect(),
    }
}

/// Whether both sessions come from the same build.
///
/// Only file sets are compared on purpose: merging sessions from different
/// builds would claim coverage for code that moved or vanished, and hits alone
/// cannot prove that the two runs saw the same source tree.
pub fn same_build(a: &Session, b: &Session) -> bool {
    let files_a: BTreeSet<&str> = a.lines.iter().map(|(file, _, _)| file.as_str()).collect();
    let files_b: BTreeSet<&str> = b.lines.iter().map(|(file, _, _)| file.as_str()).collect();
    files_a == files_b
}

/// Covered lines divided by total lines over all sessions merged, rounded to
/// two decimals; `0.0` when there is nothing to measure.
pub fn combined_ratio(sessions: &[Session]) -> f32 {
    let merged = merged_lines(sessions);
    if merged.is_empty() {
        return 0.0;
    }
    let covered = merged.values().filter(|hit| **hit).count() as f32;
    round2(covered / merged.len() as f32)
}

/// Per file `(file, covered, total)` over the merged sessions, sorted by file.
pub fn per_file(sessions: &[Session]) -> Vec<(String, usize, usize)> {
    let mut totals: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    for ((file, _), hit) in merged_lines(sessions) {
        let entry = totals.entry(file).or_insert((0, 0));
        entry.1 += 1;
        if hit {
            entry.0 += 1;
        }
    }
    totals
        .into_iter()
        .map(|(file, (covered, total))| (file, covered, total))
        .collect()
}

/// One-line report, e.g. `2 session(s), 12 line(s), 75% covered`.
pub fn summary(sessions: &[Session]) -> String {
    let merged = merged_lines(sessions);
    let total = merged.len();
    let covered = merged.values().filter(|hit| **hit).count();
    // Whole percent, rounded to nearest; integer math avoids float display drift.
    let percent = if total == 0 {
        0
    } else {
        (covered * 100 + total / 2) / total
    };
    format!(
        "{} session(s), {} line(s), {}% covered",
        sessions.len(),
        total,
        percent
    )
}

/// OR every session's hit flags into one `(file, line) -> hit` map.
fn merged_lines(sessions: &[Session]) -> BTreeMap<(String, usize), bool> {
    let mut merged = BTreeMap::new();
    for session in sessions {
        or_hits(&mut merged, &session.lines);
    }
    merged
}

/// Fold records into a map, keeping a line covered if any record hit it.
fn or_hits(map: &mut BTreeMap<(String, usize), bool>, lines: &[(String, usize, bool)]) {
    for (file, line, hit) in lines {
        let entry = map.entry((file.clone(), *line)).or_insert(false);
        *entry |= *hit;
    }
}

/// Round to two decimals for the public ratio.
fn round2(value: f32) -> f32 {
    (value * 100.0).round() / 100.0
}

#[cfg(test)]
mod tests {
    use super::*;

    const RUNS: &str = "\
session=1 Main.kt:12 hit
session=1 Util.kt:3 miss
session=1 Main.kt:50 miss
session=2 Main.kt:12 miss
session=2 Util.kt:3 hit
session=2 Main.kt:40 hit
";

    fn runs() -> Vec<Session> {
        parse(RUNS)
    }

    #[test]
    fn parses_two_sessions_sorted() {
        let sessions = runs();
        assert_eq!(sessions.len(), 2);
        assert_eq!(sessions[0].name, "1");
        assert_eq!(
            sessions[0].lines,
            vec![
                ("Main.kt".to_string(), 12, true),
                ("Main.kt".to_string(), 50, false),
                ("Util.kt".to_string(), 3, false),
            ]
        );
        assert_eq!(sessions[1].name, "2");
        assert_eq!(
            sessions[1].lines,
            vec![
                ("Main.kt".to_string(), 12, false),
                ("Main.kt".to_string(), 40, true),
                ("Util.kt".to_string(), 3, true),
            ]
        );
    }

    #[test]
    fn merge_takes_hit_from_either_run() {
        let sessions = runs();
        let merged = merge(&sessions[0], &sessions[1]);
        assert_eq!(merged.name, "1+2");
        assert_eq!(
            merged.lines,
            vec![
                ("Main.kt".to_string(), 12, true),
                ("Main.kt".to_string(), 40, true),
                ("Main.kt".to_string(), 50, false),
                ("Util.kt".to_string(), 3, true),
            ]
        );
    }

    #[test]
    fn same_build_compares_file_sets() {
        let sessions = runs();
        assert!(same_build(&sessions[0], &sessions[1]));
        let other = Session {
            name: "other".to_string(),
            lines: vec![("Main.kt".to_string(), 12, true)],
        };
        assert!(!same_build(&sessions[0], &other));
    }

    #[test]
    fn combined_ratio_uses_merged_lines() {
        // 3 of 4 merged lines covered: Main.kt:12, Main.kt:40, Util.kt:3.
        assert_eq!(combined_ratio(&runs()), 0.75);
        assert_eq!(combined_ratio(&[]), 0.0);
    }

    #[test]
    fn per_file_counts_covered_and_total() {
        assert_eq!(
            per_file(&runs()),
            vec![
                ("Main.kt".to_string(), 2, 3),
                ("Util.kt".to_string(), 1, 1),
            ]
        );
        assert!(per_file(&[]).is_empty());
    }

    #[test]
    fn summary_reports_sessions_lines_percent() {
        assert_eq!(summary(&runs()), "2 session(s), 4 line(s), 75% covered");
    }

    #[test]
    fn empty_input_reports_zero() {
        let sessions = parse("");
        assert!(sessions.is_empty());
        assert_eq!(combined_ratio(&sessions), 0.0);
        assert!(per_file(&sessions).is_empty());
        assert_eq!(summary(&sessions), "0 session(s), 0 line(s), 0% covered");
    }
}
