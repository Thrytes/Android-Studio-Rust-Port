//! Local History: IDE-owned file revisions that survive without Git.
//!
//! Local History is the recovery mechanism behind "Show Local History" and
//! "Revert" in the IDE (catalog RS-305): every save, external change or IDE
//! rewrite of a file is snapshotted so an earlier revision can be restored
//! even before the first commit. This module is the pure model and journal
//! parser for that feature. It performs no file I/O and has no UI
//! dependencies; the caller decides where the journal lives and what to write
//! back.
//!
//! # Journal format
//!
//! The history of a project is one UTF-8, line-oriented journal:
//!
//! ```text
//! # local-history journal v1
//! @snapshot <stamp> <kind> <lines> <path>
//! <content line>
//! ...
//! @label <stamp> <label text>
//! @delete <stamp>
//! ```
//!
//! * `stamp` - milliseconds since the Unix epoch, decimal.
//! * `kind` - `save`, `external`, `ide`, `test`, `revert`, `checkout`, or any
//!   other single word, kept as [`ChangeKind::Unknown`].
//! * `lines` - decimal number of content lines that follow the header.
//! * `path` - the rest of the header line, so paths may contain spaces.
//!
//! Content lines are joined with `\n` to rebuild the snapshot text, which
//! makes trailing newlines and empty lines exact. A content line that begins
//! with `@` or `\` is escaped with one extra leading `\`; reading removes one
//! leading backslash again (`\@x` -> `@x`, `\\x` -> `\x`). That keeps a saved
//! file which itself contains `@snapshot ...` from being mistaken for a
//! record.
//!
//! [`Journal::label`] writes an `@label` record that attaches to the most
//! recently parsed snapshot with that stamp, and `@delete` drops every
//! snapshot with that stamp. Comment lines (`#`) and blank lines between
//! records are ignored.
//!
//! Parsing never fails. A malformed record is skipped together with the lines
//! up to the next record, unknown records are ignored, and input is treated as
//! CRLF-tolerant (one trailing `\r` per line is stripped). Content recorded
//! through [`Journal::record`] is normalized to `\n` line endings first.
//!
//! # Ordering
//!
//! Snapshots are stored in the order they were recorded, but every listing
//! walks them newest first by stamp. Two snapshots with the same stamp keep
//! the more recently recorded one first, so a later write wins.
//!
//! # On-disk snapshot names
//!
//! The store keeps one text file per revision, named `<stamp>.txt` or
//! `<stamp>-<sequence>.txt` when several revisions share a millisecond.
//! [`parse_snapshot_name`] reads those names back.

/// First line written by [`Journal::render`]; a comment for the parser.
pub const JOURNAL_HEADER: &str = "# local-history journal v1";

// ---------------------------------------------------------------- change kind

/// What produced a snapshot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChangeKind {
    /// The file was saved from the editor.
    Save,
    /// The file changed on disk outside the IDE.
    External,
    /// An IDE action (refactor, format, quick fix) rewrote the file.
    Ide,
    /// A test or build run touched the file.
    Test,
    /// The file was restored from Local History.
    Revert,
    /// A VCS update or branch switch replaced the file.
    Checkout,
    /// A token this version does not know, kept verbatim. The token must be a
    /// single word so a rendered header stays parseable.
    Unknown(String),
}

impl ChangeKind {
    /// Read a header token. Matching is ASCII case-insensitive; anything
    /// unrecognized becomes [`ChangeKind::Unknown`] with the original token.
    pub fn parse(token: &str) -> Self {
        match token.to_ascii_lowercase().as_str() {
            "save" => Self::Save,
            "external" => Self::External,
            "ide" => Self::Ide,
            "test" => Self::Test,
            "revert" => Self::Revert,
            "checkout" => Self::Checkout,
            _ => Self::Unknown(token.to_string()),
        }
    }

    /// The token written to the journal.
    pub fn as_str(&self) -> &str {
        match self {
            Self::Save => "save",
            Self::External => "external",
            Self::Ide => "ide",
            Self::Test => "test",
            Self::Revert => "revert",
            Self::Checkout => "checkout",
            Self::Unknown(token) => token,
        }
    }
}

// ------------------------------------------------------------------ snapshot

/// One stored revision of one file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Snapshot {
    /// Project-relative or absolute path, exactly as recorded.
    pub path: String,
    /// Milliseconds since the Unix epoch.
    pub stamp: u64,
    /// What produced this revision.
    pub kind: ChangeKind,
    /// Full file text at this revision, `\n` line endings.
    pub text: String,
    /// Optional name pinned to this revision.
    pub label: Option<String>,
}

// -------------------------------------------------------------- record result

/// Outcome of [`Journal::record`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecordOutcome {
    /// A new snapshot was stored.
    Recorded,
    /// The text equals the newest snapshot of the same path, so nothing was
    /// stored. Local History does not keep identical consecutive revisions.
    Duplicate,
    /// The path was empty, only whitespace, or contained a line break.
    InvalidPath,
}

// ----------------------------------------------------------------- retention

/// How much history [`Journal::purge`] keeps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Retention {
    /// Snapshots kept per path, counting from the newest. `0` keeps none.
    pub max_per_file: usize,
    /// Optional age limit in milliseconds; `None` disables the age check.
    pub max_age_millis: Option<u64>,
    /// Labeled snapshots are exempt from both limits.
    pub keep_labeled: bool,
}

impl Default for Retention {
    fn default() -> Self {
        // Matches the store's fixed newest-50-per-file policy.
        Self {
            max_per_file: 50,
            max_age_millis: None,
            keep_labeled: true,
        }
    }
}

// -------------------------------------------------------------------- summary

/// Aggregate view of one file's history.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistorySummary {
    pub path: String,
    pub revisions: usize,
    /// Oldest stamp in the history.
    pub first_stamp: u64,
    /// Newest stamp in the history.
    pub last_stamp: u64,
    /// Total bytes of stored text.
    pub bytes: usize,
}

// --------------------------------------------------------------- restore plan

/// Preview of a Local History revert: the text to restore plus what it would
/// replace.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RestorePlan {
    pub path: String,
    pub stamp: u64,
    pub kind: ChangeKind,
    pub label: Option<String>,
    /// Snapshot text that would become the file content.
    pub text: String,
    /// True when the snapshot already equals the current file text.
    pub identical: bool,
}

// -------------------------------------------------------------------- journal

/// All Local History snapshots of a project, plus journal parsing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Journal {
    entries: Vec<Snapshot>,
}

impl Journal {
    /// An empty journal.
    pub fn new() -> Self {
        Self::default()
    }

    /// Number of stored snapshots.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// True when nothing has been recorded.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Every snapshot in recording order.
    pub fn entries(&self) -> &[Snapshot] {
        &self.entries
    }

    /// Store `text` as a revision of `path`.
    ///
    /// `text` is normalized to `\n` line endings. An empty or multi-line path
    /// is rejected, and text identical to the newest revision of the same
    /// path is not stored twice.
    pub fn record(
        &mut self,
        path: &str,
        stamp: u64,
        kind: ChangeKind,
        text: &str,
    ) -> RecordOutcome {
        if path.trim().is_empty() || path.contains('\n') || path.contains('\r') {
            return RecordOutcome::InvalidPath;
        }
        // Why: snapshot files are diffed and restored as text, so CRLF input
        // is normalized once here instead of leaking '\r' into every line.
        let text = text.replace("\r\n", "\n");
        let duplicate = self
            .latest(path)
            .map(|entry| entry.text == text)
            .unwrap_or(false);
        if duplicate {
            return RecordOutcome::Duplicate;
        }
        self.entries.push(Snapshot {
            path: path.to_string(),
            stamp,
            kind,
            text,
            label: None,
        });
        RecordOutcome::Recorded
    }

    /// Name the most recently recorded snapshot with `stamp`.
    ///
    /// Returns false when no snapshot has that stamp or the label is empty or
    /// contains a line break (which the journal could not store).
    pub fn label(&mut self, stamp: u64, label: &str) -> bool {
        if label.is_empty() || label.contains('\n') || label.contains('\r') {
            return false;
        }
        match self.entries.iter_mut().rev().find(|entry| entry.stamp == stamp) {
            Some(entry) => {
                entry.label = Some(label.to_string());
                true
            }
            None => false,
        }
    }

    /// Drop every snapshot with `stamp`; returns how many were removed.
    pub fn remove(&mut self, stamp: u64) -> usize {
        let before = self.entries.len();
        self.entries.retain(|entry| entry.stamp != stamp);
        before - self.entries.len()
    }

    /// Snapshots of `path`, newest first.
    pub fn revisions_of(&self, path: &str) -> Vec<&Snapshot> {
        self.ordered_for(path)
            .into_iter()
            .map(|index| &self.entries[index])
            .collect()
    }

    /// Newest snapshot of `path`.
    pub fn latest(&self, path: &str) -> Option<&Snapshot> {
        self.revisions_of(path).into_iter().next()
    }

    /// Newest snapshot of `path` at or before `stamp`.
    pub fn at_or_before(&self, path: &str, stamp: u64) -> Option<&Snapshot> {
        self.revisions_of(path)
            .into_iter()
            .find(|entry| entry.stamp <= stamp)
    }

    /// Snapshot of `path` carrying `label`.
    pub fn labeled(&self, path: &str, label: &str) -> Option<&Snapshot> {
        self.revisions_of(path)
            .into_iter()
            .find(|entry| entry.label.as_deref() == Some(label))
    }

    /// Unique paths in first-recorded order.
    pub fn paths(&self) -> Vec<&str> {
        let mut paths: Vec<&str> = Vec::new();
        for entry in &self.entries {
            if !paths.contains(&entry.path.as_str()) {
                paths.push(&entry.path);
            }
        }
        paths
    }

    /// Aggregate history of `path`, or `None` when it has no snapshots.
    pub fn summary(&self, path: &str) -> Option<HistorySummary> {
        let revisions = self.ordered_for(path);
        if revisions.is_empty() {
            return None;
        }
        let mut first_stamp = u64::MAX;
        let mut last_stamp = 0;
        let mut bytes = 0;
        for &index in &revisions {
            let entry = &self.entries[index];
            first_stamp = first_stamp.min(entry.stamp);
            last_stamp = last_stamp.max(entry.stamp);
            bytes += entry.text.len();
        }
        Some(HistorySummary {
            path: path.to_string(),
            revisions: revisions.len(),
            first_stamp,
            last_stamp,
            bytes,
        })
    }

    /// Apply a [`Retention`] policy; returns how many snapshots were dropped.
    ///
    /// `now` is the current time in milliseconds, used by the age limit.
    pub fn purge(&mut self, now: u64, retention: &Retention) -> usize {
        let paths: Vec<String> = self.paths().into_iter().map(str::to_string).collect();
        let mut keep = vec![true; self.entries.len()];
        for path in &paths {
            let mut counted = 0usize;
            for index in self.ordered_for(path) {
                let entry = &self.entries[index];
                if retention.keep_labeled && entry.label.is_some() {
                    continue;
                }
                let too_old = retention
                    .max_age_millis
                    .map(|age| now.saturating_sub(entry.stamp) > age)
                    .unwrap_or(false);
                if too_old || counted >= retention.max_per_file {
                    keep[index] = false;
                } else {
                    counted += 1;
                }
            }
        }
        let mut index = 0;
        let before = self.entries.len();
        self.entries.retain(|_| {
            let kept = keep[index];
            index += 1;
            kept
        });
        before - self.entries.len()
    }

    /// Preview restoring the revision of `path` with exactly `stamp` over
    /// `current`. `None` when that revision does not exist.
    pub fn restore(&self, path: &str, stamp: u64, current: &str) -> Option<RestorePlan> {
        let entry = self
            .revisions_of(path)
            .into_iter()
            .find(|entry| entry.stamp == stamp)?;
        Some(plan(entry, current))
    }

    /// Preview restoring the newest revision of `path` over `current`.
    pub fn restore_latest(&self, path: &str, current: &str) -> Option<RestorePlan> {
        self.latest(path).map(|entry| plan(entry, current))
    }

    /// Read a journal. Malformed records are skipped, never fatal.
    pub fn parse(text: &str) -> Self {
        let lines: Vec<&str> = text.split('\n').map(strip_cr).collect();
        let mut journal = Self::new();
        let mut index = 0;

        while index < lines.len() {
            let line = lines[index];
            if !line.starts_with('@') {
                index += 1;
                continue;
            }
            index += 1;

            if let Some(rest) = line.strip_prefix("@snapshot ") {
                match split_fields(rest, 3) {
                    Some((fields, path)) if !path.is_empty() => {
                        match (fields[0].parse::<u64>(), fields[2].parse::<usize>()) {
                            (Ok(stamp), Ok(count)) => {
                                let kind = ChangeKind::parse(fields[1]);
                                let mut parts: Vec<&str> = Vec::new();
                                // Why: valid content lines that start with '@'
                                // are escaped, so an unescaped '@' always marks
                                // the next record and a bogus count can be cut
                                // short instead of swallowing it.
                                while parts.len() < count
                                    && index < lines.len()
                                    && !lines[index].starts_with('@')
                                {
                                    parts.push(unescape(lines[index]));
                                    index += 1;
                                }
                                journal.entries.push(Snapshot {
                                    path: path.to_string(),
                                    stamp,
                                    kind,
                                    text: parts.join("\n"),
                                    label: None,
                                });
                            }
                            _ => skip_body(&lines, &mut index),
                        }
                    }
                    _ => skip_body(&lines, &mut index),
                }
            } else if let Some(rest) = line.strip_prefix("@label ") {
                if let Some((stamp_token, label)) = split_once_field(rest) {
                    if let Ok(stamp) = stamp_token.parse::<u64>() {
                        if !label.is_empty() {
                            if let Some(entry) =
                                journal.entries.iter_mut().rev().find(|entry| entry.stamp == stamp)
                            {
                                entry.label = Some(label.to_string());
                            }
                        }
                    }
                }
            } else if let Some(rest) = line.strip_prefix("@delete ") {
                if let Some((stamp_token, _)) = split_once_field(rest) {
                    if let Ok(stamp) = stamp_token.parse::<u64>() {
                        journal.entries.retain(|entry| entry.stamp != stamp);
                    }
                }
            } else {
                skip_body(&lines, &mut index);
            }
        }

        journal
    }

    /// Write the journal back in the documented format.
    ///
    /// Single-line paths, kinds and labels round-trip through [`Journal::parse`].
    pub fn render(&self) -> String {
        let mut out = String::from(JOURNAL_HEADER);
        out.push('\n');
        for entry in &self.entries {
            let line_count = entry.text.split('\n').count();
            out.push_str(&format!(
                "@snapshot {} {} {} {}\n",
                entry.stamp,
                entry.kind.as_str(),
                line_count,
                entry.path
            ));
            for line in entry.text.split('\n') {
                out.push_str(&escape(line));
                out.push('\n');
            }
            if let Some(label) = &entry.label {
                out.push_str(&format!("@label {} {}\n", entry.stamp, label));
            }
        }
        out
    }

    /// Indices of snapshots of `path`, newest first, later records first on a
    /// stamp tie.
    fn ordered_for(&self, path: &str) -> Vec<usize> {
        let mut indices: Vec<usize> = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| entry.path == path)
            .map(|(index, _)| index)
            .collect();
        indices.sort_by(|&a, &b| {
            self.entries[b]
                .stamp
                .cmp(&self.entries[a].stamp)
                .then_with(|| b.cmp(&a))
        });
        indices
    }
}

fn plan(entry: &Snapshot, current: &str) -> RestorePlan {
    RestorePlan {
        path: entry.path.clone(),
        stamp: entry.stamp,
        kind: entry.kind.clone(),
        label: entry.label.clone(),
        text: entry.text.clone(),
        identical: entry.text == current,
    }
}

// ------------------------------------------------------------ name parsing

/// Stamp encoded in a snapshot file name.
///
/// Accepts `<stamp>.txt`, `<stamp>-<sequence>.txt` and the bare `<stamp>`.
/// Anything else - a non-numeric stem, a foreign extension - is `None`.
pub fn parse_snapshot_name(name: &str) -> Option<u64> {
    let (stem, extension) = match name.rsplit_once('.') {
        Some((stem, extension)) => (stem, Some(extension)),
        None => (name, None),
    };
    if let Some(extension) = extension {
        if extension != "txt" {
            return None;
        }
    }
    let (stamp, sequence) = match stem.split_once('-') {
        Some((stamp, sequence)) => (stamp, Some(sequence)),
        None => (stem, None),
    };
    if stamp.is_empty() || !stamp.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    if let Some(sequence) = sequence {
        if sequence.is_empty() || !sequence.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
    }
    stamp.parse().ok()
}

// ----------------------------------------------------------------- helpers

/// Drop one trailing carriage return so CRLF journals read like LF ones.
fn strip_cr(line: &str) -> &str {
    line.strip_suffix('\r').unwrap_or(line)
}

/// Escape a content line that could otherwise be read as a record.
fn escape(line: &str) -> String {
    if line.starts_with('@') || line.starts_with('\\') {
        let mut escaped = String::with_capacity(line.len() + 1);
        escaped.push('\\');
        escaped.push_str(line);
        escaped
    } else {
        line.to_string()
    }
}

/// Undo one level of [`escape`].
fn unescape(line: &str) -> &str {
    line.strip_prefix('\\').unwrap_or(line)
}

/// Skip lines until the next record line.
fn skip_body(lines: &[&str], index: &mut usize) {
    while *index < lines.len() && !lines[*index].starts_with('@') {
        *index += 1;
    }
}

/// Split `count` whitespace-separated fields off `line`, returning them plus
/// the remainder (used for paths, which may contain spaces).
fn split_fields(line: &str, count: usize) -> Option<(Vec<&str>, &str)> {
    let mut rest = line;
    let mut fields = Vec::with_capacity(count);
    for _ in 0..count {
        rest = rest.trim_start_matches(char::is_whitespace);
        if rest.is_empty() {
            return None;
        }
        let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
        fields.push(&rest[..end]);
        rest = &rest[end..];
    }
    Some((fields, rest.trim_start_matches(char::is_whitespace)))
}

/// Split one token off `line`, returning it with the trimmed remainder.
fn split_once_field(line: &str) -> Option<(&str, &str)> {
    let line = line.trim_start_matches(char::is_whitespace);
    if line.is_empty() {
        return None;
    }
    match line.find(char::is_whitespace) {
        Some(end) => {
            let rest = line[end..].trim_start_matches(char::is_whitespace);
            Some((&line[..end], rest))
        }
        None => Some((line, "")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two revisions of a Kotlin file plus one XML revision, one labeled.
    fn sample() -> Journal {
        let mut journal = Journal::new();
        assert_eq!(
            journal.record("src/Main.kt", 1_700_000_000_000, ChangeKind::Save, "fun main() {}\n"),
            RecordOutcome::Recorded
        );
        assert_eq!(
            journal.record(
                "src/Main.kt",
                1_700_000_060_000,
                ChangeKind::External,
                "fun main() {\n    println(\"hi\")\n}\n"
            ),
            RecordOutcome::Recorded
        );
        assert_eq!(
            journal.record(
                "res/values/strings.xml",
                1_700_000_120_000,
                ChangeKind::Ide,
                "<resources>\n    <string name=\"app\">Demo</string>\n</resources>\n"
            ),
            RecordOutcome::Recorded
        );
        assert!(journal.label(1_700_000_060_000, "before println"));
        journal
    }

    #[test]
    fn record_and_list_newest_first() {
        let journal = sample();

        assert_eq!(journal.len(), 3);
        let revisions = journal.revisions_of("src/Main.kt");
        assert_eq!(revisions.len(), 2);
        assert_eq!(revisions[0].stamp, 1_700_000_060_000);
        assert_eq!(revisions[0].kind, ChangeKind::External);
        assert_eq!(revisions[1].stamp, 1_700_000_000_000);
        assert_eq!(journal.latest("src/Main.kt").unwrap().stamp, 1_700_000_060_000);
        assert!(journal.latest("missing.kt").is_none());
    }

    #[test]
    fn record_dedupes_identical_text() {
        let mut journal = Journal::new();
        assert_eq!(
            journal.record("a.txt", 10, ChangeKind::Save, "one\n"),
            RecordOutcome::Recorded
        );
        assert_eq!(
            journal.record("a.txt", 20, ChangeKind::Save, "one\n"),
            RecordOutcome::Duplicate
        );
        assert_eq!(
            journal.record("a.txt", 30, ChangeKind::Save, "two\n"),
            RecordOutcome::Recorded
        );
        // A different path starts its own comparison chain.
        assert_eq!(
            journal.record("b.txt", 40, ChangeKind::Save, "one\n"),
            RecordOutcome::Recorded
        );
        assert_eq!(journal.len(), 3);
    }

    #[test]
    fn record_rejects_empty_or_multiline_paths() {
        let mut journal = Journal::new();
        assert_eq!(
            journal.record("", 1, ChangeKind::Save, "x"),
            RecordOutcome::InvalidPath
        );
        assert_eq!(
            journal.record("   ", 1, ChangeKind::Save, "x"),
            RecordOutcome::InvalidPath
        );
        assert_eq!(
            journal.record("a\nb.kt", 1, ChangeKind::Save, "x"),
            RecordOutcome::InvalidPath
        );
        assert_eq!(
            journal.record("a\rb.kt", 1, ChangeKind::Save, "x"),
            RecordOutcome::InvalidPath
        );
        assert!(journal.is_empty());
    }

    #[test]
    fn record_normalizes_crlf() {
        let mut journal = Journal::new();
        assert_eq!(
            journal.record("a.txt", 1, ChangeKind::Save, "one\r\ntwo\r\n"),
            RecordOutcome::Recorded
        );
        assert_eq!(journal.latest("a.txt").unwrap().text, "one\ntwo\n");
        // The normalized form is what dedupe compares against.
        assert_eq!(
            journal.record("a.txt", 2, ChangeKind::Save, "one\ntwo\n"),
            RecordOutcome::Duplicate
        );
    }

    #[test]
    fn at_or_before_walks_back_from_a_stamp() {
        let mut journal = Journal::new();
        for stamp in [10, 20, 30] {
            journal.record("a.txt", stamp, ChangeKind::Save, &format!("v{stamp}"));
        }
        journal.record("b.txt", 25, ChangeKind::Save, "other");

        assert_eq!(journal.at_or_before("a.txt", 25).unwrap().stamp, 20);
        assert_eq!(journal.at_or_before("a.txt", 20).unwrap().stamp, 20);
        assert_eq!(journal.at_or_before("a.txt", 999).unwrap().stamp, 30);
        assert!(journal.at_or_before("a.txt", 5).is_none());
        assert_eq!(journal.at_or_before("b.txt", 25).unwrap().stamp, 25);
    }

    #[test]
    fn label_attaches_and_is_searchable() {
        let journal = sample();

        let labeled = journal.labeled("src/Main.kt", "before println").unwrap();
        assert_eq!(labeled.stamp, 1_700_000_060_000);
        assert!(journal.labeled("src/Main.kt", "other").is_none());
        assert!(journal.labeled("res/values/strings.xml", "before println").is_none());
    }

    #[test]
    fn label_rejects_unknown_stamp_and_bad_text() {
        let mut journal = sample();
        let stamp = 1_700_000_000_000;

        assert!(!journal.label(999, "nowhere"));
        assert!(!journal.label(stamp, ""));
        assert!(!journal.label(stamp, "two\nlines"));
        assert!(!journal.label(stamp, "two\rlines"));
        assert!(journal.label(stamp, "first save"));
        // The newest revision already carried the sample label.
        assert_eq!(
            journal.latest("src/Main.kt").unwrap().label,
            Some("before println".to_string())
        );
        assert_eq!(
            journal.labeled("src/Main.kt", "first save").unwrap().stamp,
            stamp
        );
    }

    #[test]
    fn remove_by_stamp() {
        let mut journal = sample();
        assert_eq!(journal.remove(1_700_000_060_000), 1);
        assert_eq!(journal.len(), 2);
        assert_eq!(journal.remove(1_700_000_060_000), 0);
        assert!(journal.labeled("src/Main.kt", "before println").is_none());
    }

    #[test]
    fn purge_keeps_newest_per_file() {
        let mut journal = Journal::new();
        for stamp in [10, 20, 30, 40] {
            journal.record("a.txt", stamp, ChangeKind::Save, &format!("a{stamp}"));
        }
        for stamp in [10, 20] {
            journal.record("b.txt", stamp, ChangeKind::Save, &format!("b{stamp}"));
        }

        let retention = Retention {
            max_per_file: 2,
            max_age_millis: None,
            keep_labeled: false,
        };
        assert_eq!(journal.purge(1_000, &retention), 2);

        let a: Vec<u64> = journal.revisions_of("a.txt").iter().map(|e| e.stamp).collect();
        assert_eq!(a, [40, 30]);
        let b: Vec<u64> = journal.revisions_of("b.txt").iter().map(|e| e.stamp).collect();
        assert_eq!(b, [20, 10]);
    }

    #[test]
    fn purge_drops_expired() {
        let mut journal = Journal::new();
        for stamp in [850, 900, 950] {
            journal.record("a.txt", stamp, ChangeKind::Save, &format!("v{stamp}"));
        }

        let retention = Retention {
            max_per_file: 10,
            max_age_millis: Some(100),
            keep_labeled: false,
        };
        // At now = 1000: ages are 150 (drop), 100 (keep, not strictly older), 50.
        assert_eq!(journal.purge(1_000, &retention), 1);
        let left: Vec<u64> = journal.revisions_of("a.txt").iter().map(|e| e.stamp).collect();
        assert_eq!(left, [950, 900]);
    }

    #[test]
    fn purge_spares_labeled() {
        let mut journal = Journal::new();
        for stamp in [10, 20, 30, 40] {
            journal.record("a.txt", stamp, ChangeKind::Save, &format!("v{stamp}"));
        }
        assert!(journal.label(20, "keep me"));

        let retention = Retention {
            max_per_file: 1,
            max_age_millis: None,
            keep_labeled: true,
        };
        // Kept: 40 (quota), 20 (labeled). Dropped: 30 (quota), 10 (quota).
        assert_eq!(journal.purge(1_000, &retention), 2);
        let left: Vec<u64> = journal.revisions_of("a.txt").iter().map(|e| e.stamp).collect();
        assert_eq!(left, [40, 20]);
    }

    #[test]
    fn restore_returns_the_revision_text() {
        let journal = sample();
        let current = "fun main() {\n    println(\"hi\")\n}\n";

        let plan = journal.restore("src/Main.kt", 1_700_000_060_000, current).unwrap();
        assert!(plan.identical);
        assert_eq!(plan.label.as_deref(), Some("before println"));
        assert_eq!(plan.kind, ChangeKind::External);

        let older = journal.restore("src/Main.kt", 1_700_000_000_000, current).unwrap();
        assert!(!older.identical);
        assert_eq!(older.text, "fun main() {}\n");

        assert!(journal.restore("src/Main.kt", 42, current).is_none());
        assert!(journal.restore("nope.kt", 1_700_000_000_000, current).is_none());
    }

    #[test]
    fn restore_latest_uses_newest() {
        let journal = sample();
        let plan = journal.restore_latest("src/Main.kt", "").unwrap();
        assert_eq!(plan.stamp, 1_700_000_060_000);
        assert!(!plan.identical);
        assert!(journal.restore_latest("missing.kt", "").is_none());
    }

    #[test]
    fn summary_reports_revision_range_and_bytes() {
        let journal = sample();
        let summary = journal.summary("src/Main.kt").unwrap();

        assert_eq!(summary.path, "src/Main.kt");
        assert_eq!(summary.revisions, 2);
        assert_eq!(summary.first_stamp, 1_700_000_000_000);
        assert_eq!(summary.last_stamp, 1_700_000_060_000);
        assert_eq!(
            summary.bytes,
            "fun main() {}\n".len() + "fun main() {\n    println(\"hi\")\n}\n".len()
        );
        assert!(journal.summary("missing.kt").is_none());
    }

    #[test]
    fn paths_are_unique_in_first_seen_order() {
        let mut journal = Journal::new();
        journal.record("b.rs", 1, ChangeKind::Save, "b1");
        journal.record("a.rs", 2, ChangeKind::Save, "a1");
        journal.record("b.rs", 3, ChangeKind::Save, "b2");

        assert_eq!(journal.paths(), ["b.rs", "a.rs"]);
    }

    #[test]
    fn duplicate_stamps_newest_recorded_wins() {
        let mut journal = Journal::new();
        journal.record("a.txt", 10, ChangeKind::Save, "x");
        journal.record("a.txt", 10, ChangeKind::External, "y");

        assert_eq!(journal.latest("a.txt").unwrap().text, "y");
        assert_eq!(journal.revisions_of("a.txt")[0].text, "y");
        assert_eq!(journal.at_or_before("a.txt", 10).unwrap().text, "y");
    }

    #[test]
    fn render_parse_roundtrip() {
        let journal = sample();

        let rendered = journal.render();
        let parsed = Journal::parse(&rendered);

        assert_eq!(parsed, journal);
        assert_eq!(parsed.render(), rendered);
    }

    #[test]
    fn parse_realistic_journal() {
        let text = "\
# local-history journal v1
@snapshot 1700000000000 save 2 src/Main.kt
fun main() {
}
@snapshot 1700000060000 external 3 src/Main.kt
fun main() {
    println(\"hi\")
}
@label 1700000060000 before println
@delete 1700000000000
@snapshot 1700000120000 ide 1 src/Main.kt
fun main() { println(\"hi\") }
";
        let journal = Journal::parse(text);

        assert_eq!(journal.len(), 2);
        let revisions = journal.revisions_of("src/Main.kt");
        assert_eq!(revisions[0].stamp, 1_700_000_120_000);
        assert_eq!(revisions[0].text, "fun main() { println(\"hi\") }");
        assert_eq!(revisions[1].stamp, 1_700_000_060_000);
        assert_eq!(
            revisions[1].text,
            "fun main() {\n    println(\"hi\")\n}"
        );
        assert_eq!(revisions[1].label.as_deref(), Some("before println"));
        assert_eq!(revisions[1].kind, ChangeKind::External);
    }

    #[test]
    fn parse_skips_malformed_records() {
        let text = "\
@snapshot
@snapshot 12 save x swallowed.txt
body of the malformed record
@snapshot notanumber save 1 bad-stamp.txt
also swallowed
@snapshot 34 save notanumber bad-count.txt
@label
@label 34
@label notanumber label without stamp
@delete
@delete notanumber
@frobnicate 1 2 3
unknown body
@snapshot 56 save 2 ok.txt
kept
line
@label 56 good label
";
        let journal = Journal::parse(text);

        assert_eq!(journal.len(), 1);
        let entry = journal.latest("ok.txt").unwrap();
        assert_eq!(entry.stamp, 56);
        assert_eq!(entry.text, "kept\nline");
        assert_eq!(entry.label.as_deref(), Some("good label"));
    }

    #[test]
    fn parse_tolerates_crlf() {
        let journal = sample();
        let crlf = journal.render().replace('\n', "\r\n");

        assert_eq!(Journal::parse(&crlf), journal);
    }

    #[test]
    fn parse_unescapes_content_lines() {
        let text = "\
@snapshot 1 save 4 notes.txt
\\@not a record
\\\\leading backslash
\\q unknown escape
plain
";
        let journal = Journal::parse(text);
        let entry = journal.latest("notes.txt").unwrap();

        assert_eq!(
            entry.text,
            "@not a record\n\\leading backslash\nq unknown escape\nplain"
        );
    }

    #[test]
    fn parse_preserves_trailing_newlines() {
        for text in ["", "one line", "one line\n", "a\nb", "a\nb\n", "a\n\n"] {
            let mut journal = Journal::new();
            journal.record("f.txt", 7, ChangeKind::Save, text);

            let parsed = Journal::parse(&journal.render());

            assert_eq!(parsed.latest("f.txt").unwrap().text, text, "text {text:?}");
        }
    }

    #[test]
    fn parse_content_stops_at_next_record() {
        let text = "\
@snapshot 1 save 99 a.txt
first
@snapshot 2 save 1 b.txt
second
";
        let journal = Journal::parse(text);

        assert_eq!(journal.len(), 2);
        assert_eq!(journal.latest("a.txt").unwrap().text, "first");
        assert_eq!(journal.latest("b.txt").unwrap().text, "second");
    }

    #[test]
    fn parse_empty_journal_is_empty() {
        assert!(Journal::parse("").is_empty());
        assert!(Journal::parse("# only comments\n\n").is_empty());
        assert!(Journal::parse("\r\n\r\n").is_empty());
    }

    #[test]
    fn parse_never_panics_on_garbage() {
        let inputs = [
            "",
            "@",
            "@snapshot",
            "@snapshot ",
            "@snapshot 1",
            "@snapshot 1 save",
            "@snapshot 1 save 2",
            "@snapshot 1 save 2 ",
            "@snapshot 18446744073709551616 save 1 huge.txt",
            "@snapshot 1 save 18446744073709551616 huge.txt",
            "@label",
            "@label ",
            "@delete ",
            "\\\\@snapshot 1 save 1 x\ncontent",
            "\u{0}\u{1}\u{2}",
            "😀 @snapshot 😀",
            "@snapshot 1 save 1 a\r\n\r\nb",
            "@snapshot 1 save 2 a\n@snapshot",
        ];

        for input in inputs {
            let journal = Journal::parse(input);
            // Whatever came out must render and re-read to the same model.
            assert_eq!(Journal::parse(&journal.render()), journal, "input {input:?}");
        }
    }

    #[test]
    fn snapshot_name_parses_store_files() {
        assert_eq!(parse_snapshot_name("1700000000123.txt"), Some(1_700_000_000_123));
        assert_eq!(parse_snapshot_name("1700000000123-2.txt"), Some(1_700_000_000_123));
        assert_eq!(parse_snapshot_name("123"), Some(123));
        assert_eq!(parse_snapshot_name("007.txt"), Some(7));

        assert_eq!(parse_snapshot_name("notatime.txt"), None);
        assert_eq!(parse_snapshot_name("123.md"), None);
        assert_eq!(parse_snapshot_name("123-.txt"), None);
        assert_eq!(parse_snapshot_name("-123.txt"), None);
        assert_eq!(parse_snapshot_name("123-abc.txt"), None);
        assert_eq!(parse_snapshot_name(".txt"), None);
        assert_eq!(parse_snapshot_name(""), None);
    }

    #[test]
    fn change_kind_parses_known_and_unknown_tokens() {
        assert_eq!(ChangeKind::parse("SAVE"), ChangeKind::Save);
        assert_eq!(ChangeKind::parse("external"), ChangeKind::External);
        assert_eq!(ChangeKind::parse("Ide"), ChangeKind::Ide);
        assert_eq!(
            ChangeKind::parse("weird"),
            ChangeKind::Unknown("weird".to_string())
        );
        assert_eq!(ChangeKind::Unknown("weird".to_string()).as_str(), "weird");
        assert_eq!(ChangeKind::Checkout.as_str(), "checkout");
    }

    #[test]
    fn default_retention_matches_store_limit() {
        let retention = Retention::default();
        assert_eq!(retention.max_per_file, 50);
        assert_eq!(retention.max_age_millis, None);
        assert!(retention.keep_labeled);
    }
}
