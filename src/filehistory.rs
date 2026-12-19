//! Show file history for one project file (catalog RS-316).
//!
//! Android Studio's "Show History" lists the revisions that touched the
//! selected file and can follow that file through renames. This module is the
//! pure model and parser behind the view: it runs no Git command and has no UI
//! dependency, so the list, the rename chain and the filters are testable
//! without a repository.
//!
//! # Input format
//!
//! [`parse_log`] reads the plain text of
//!
//! ```text
//! git log --follow --name-status --date=short -- <path>
//! ```
//!
//! One commit per block, newest first:
//!
//! ```text
//! commit 9f2c1a4d3e5b6c7d8e9f0a1b2c3d4e5f6a7b8c9d
//! Merge: 1111111 2222222
//! Author: Alice Smith <alice@example.com>
//! Date:   2026-01-06
//!
//!     Fix parser edge case
//!
//! M	src/main.rs
//! R087	src/old.rs	src/main.rs
//! ```
//!
//! - `commit <hash>` starts a block. Decorations after the hash
//!   (`(HEAD -> main, tag: v1)`) are ignored, and a token that is not
//!   hexadecimal does not start a block.
//! - `Merge:` lists the parent hashes; an octopus merge simply has more.
//! - `Author:` holds `Name <email>`; without brackets the whole text is the
//!   name.
//! - `Date:` is kept verbatim; [`iso_date`] narrows the common formats to
//!   `YYYY-MM-DD`.
//! - Message lines are indented four spaces, so the subject is the first line.
//! - Name-status lines are a status token, a tab and one path, or for `R`/`C`
//!   a similarity score and `old<TAB>new`.
//!
//! Git C-quotes paths that contain quotes, tabs or non-ASCII bytes;
//! [`unquote_path`] decodes them. Every path in the model uses `/`
//! separators ([`normalize_path`]), so a Windows checkout matches the same
//! history as a Linux one.
//!
//! # Following renames
//!
//! [`follow`] walks the log newest to oldest with the selected path. When a
//! revision renamed the file, older revisions are matched against the old
//! name, which is what `git log --follow` shows. Copies are listed but not
//! followed, because the source file keeps its own history.
//!
//! Malformed blocks, unknown header lines and truncated name-status records
//! are skipped. No input can panic the parser.

/// The kind of change recorded for one path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChangeKind {
    /// `A` - the path appeared.
    Added,
    /// `M` - content changed.
    Modified,
    /// `D` - the path disappeared.
    Deleted,
    /// `R` - the path moved, with an old and a new name.
    Renamed,
    /// `C` - the path was copied, with a source and a new name.
    Copied,
    /// `T` - the file type changed (regular file, symlink, submodule).
    TypeChanged,
    /// `U` - the path is unmerged after a conflict.
    Unmerged,
    /// Any other status letter git printed.
    Unknown(char),
}

impl ChangeKind {
    /// Classify a name-status letter. Lowercase input is upper-cased first.
    pub fn from_letter(letter: char) -> ChangeKind {
        match letter.to_ascii_uppercase() {
            'A' => ChangeKind::Added,
            'M' => ChangeKind::Modified,
            'D' => ChangeKind::Deleted,
            'R' => ChangeKind::Renamed,
            'C' => ChangeKind::Copied,
            'T' => ChangeKind::TypeChanged,
            'U' => ChangeKind::Unmerged,
            other => ChangeKind::Unknown(other),
        }
    }

    /// The status letter git prints for this kind.
    pub fn letter(self) -> char {
        match self {
            ChangeKind::Added => 'A',
            ChangeKind::Modified => 'M',
            ChangeKind::Deleted => 'D',
            ChangeKind::Renamed => 'R',
            ChangeKind::Copied => 'C',
            ChangeKind::TypeChanged => 'T',
            ChangeKind::Unmerged => 'U',
            ChangeKind::Unknown(letter) => letter,
        }
    }

    /// Short human label for the history list.
    pub fn label(self) -> &'static str {
        match self {
            ChangeKind::Added => "added",
            ChangeKind::Modified => "modified",
            ChangeKind::Deleted => "deleted",
            ChangeKind::Renamed => "renamed",
            ChangeKind::Copied => "copied",
            ChangeKind::TypeChanged => "type changed",
            ChangeKind::Unmerged => "unmerged",
            ChangeKind::Unknown(_) => "other",
        }
    }
}

/// One path changed by a commit, from a `git log --name-status` line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileChange {
    /// What happened to the path.
    pub kind: ChangeKind,
    /// Path before the change; equal to `new_path` unless renamed or copied.
    pub old_path: String,
    /// Path after the change.
    pub new_path: String,
    /// Similarity percentage git printed for a rename or copy (`R087` -> 87).
    pub similarity: Option<u8>,
}

impl FileChange {
    /// Parse one name-status line such as `M\tsrc/main.rs` or
    /// `R087\tsrc/old.rs\tsrc/main.rs`.
    ///
    /// Returns `None` for anything that is not a complete record: no tab, an
    /// empty path, or a rename/copy without its second path.
    pub fn parse(line: &str) -> Option<FileChange> {
        let tab = line.find('\t')?;
        let status = &line[..tab];
        let rest = &line[tab + 1..];
        let letter = status.chars().next()?;
        let kind = ChangeKind::from_letter(letter);
        let similarity = if matches!(kind, ChangeKind::Renamed | ChangeKind::Copied) {
            status[letter.len_utf8()..].trim().parse::<u8>().ok()
        } else {
            None
        };

        let mut parts = rest.splitn(2, '\t');
        let first = normalize_path(&unquote_path(parts.next()?));
        let second = parts.next().map(|path| normalize_path(&unquote_path(path)));
        let (old_path, new_path) = match (kind, second) {
            (ChangeKind::Renamed | ChangeKind::Copied, Some(new_path)) => (first, new_path),
            // A move record cut in half cannot be followed or reverted.
            (ChangeKind::Renamed | ChangeKind::Copied, None) => return None,
            _ => (first.clone(), first),
        };
        if new_path.is_empty() {
            return None;
        }
        Some(FileChange {
            kind,
            old_path,
            new_path,
            similarity,
        })
    }

    /// True when either side of the change is `path` (normalized first).
    ///
    /// Matching is exact and case sensitive, like git's own path handling.
    pub fn touches(&self, path: &str) -> bool {
        let path = normalize_path(path);
        self.old_path == path || self.new_path == path
    }

    /// True for renames and copies, the records that carry two paths.
    pub fn is_move(&self) -> bool {
        matches!(self.kind, ChangeKind::Renamed | ChangeKind::Copied)
    }
}

/// One commit parsed from `git log`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Revision {
    /// Object name exactly as printed (full or abbreviated).
    pub hash: String,
    /// Parent hashes from the `Merge:` header, in printed order.
    pub parents: Vec<String>,
    /// Author name, without the email.
    pub author: String,
    /// Author email, without the angle brackets.
    pub email: String,
    /// Date line as git printed it.
    pub date: String,
    /// Full commit message, paragraphs separated by `\n`.
    pub message: String,
    /// Paths changed by the commit.
    pub changes: Vec<FileChange>,
}

impl Revision {
    /// True when the commit has more than one parent.
    pub fn is_merge(&self) -> bool {
        self.parents.len() > 1
    }

    /// First `len` characters of the hash, on a character boundary.
    pub fn short(&self, len: usize) -> &str {
        match self.hash.char_indices().nth(len) {
            Some((index, _)) => &self.hash[..index],
            None => &self.hash,
        }
    }

    /// First line of the message.
    pub fn subject(&self) -> &str {
        self.message.lines().next().unwrap_or("")
    }

    /// The date narrowed to `YYYY-MM-DD`, when it is a recognized format.
    pub fn iso_date(&self) -> Option<String> {
        iso_date(&self.date)
    }

    /// The change touching `path`, preferring a match on the new name.
    pub fn change_for(&self, path: &str) -> Option<&FileChange> {
        let path = normalize_path(path);
        self.changes
            .iter()
            .find(|change| change.new_path == path)
            .or_else(|| self.changes.iter().find(|change| change.old_path == path))
    }
}

/// One revision in a followed file's history.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileRevision {
    /// Commit metadata, including every path it changed.
    pub revision: Revision,
    /// Path the file had in this revision, after any rename listed here.
    pub path: String,
    /// Old path when this revision renamed the file, else `None`.
    pub previous_path: Option<String>,
    /// The change that touched the file.
    pub change: FileChange,
}

impl FileRevision {
    /// Commit hash.
    pub fn hash(&self) -> &str {
        &self.revision.hash
    }

    /// Commit subject line.
    pub fn subject(&self) -> &str {
        self.revision.subject()
    }

    /// Author name.
    pub fn author(&self) -> &str {
        &self.revision.author
    }

    /// Date line as git printed it.
    pub fn date(&self) -> &str {
        &self.revision.date
    }

    /// How this revision changed the file.
    pub fn kind(&self) -> ChangeKind {
        self.change.kind
    }

    /// True when the revision is a merge.
    pub fn is_merge(&self) -> bool {
        self.revision.is_merge()
    }
}

/// A rename observed while following one file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rename {
    /// Commit that performed the rename.
    pub hash: String,
    /// Name before the rename.
    pub old_path: String,
    /// Name after the rename.
    pub new_path: String,
    /// Similarity percentage, when git printed one.
    pub similarity: Option<u8>,
}

/// Counts per change kind for one file history.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HistorySummary {
    pub total: usize,
    pub added: usize,
    pub modified: usize,
    pub deleted: usize,
    pub renamed: usize,
    pub copied: usize,
    pub merges: usize,
    /// Type changes, unmerged revisions and unknown statuses.
    pub other: usize,
}

/// The revisions that touched one file, newest first.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FileHistory {
    /// Path that was followed, normalized.
    pub path: String,
    /// Matching revisions in log order.
    pub revisions: Vec<FileRevision>,
}

impl FileHistory {
    /// Parse a `git log --follow --name-status` stream and follow `path`.
    pub fn parse(text: &str, path: &str) -> FileHistory {
        follow(&parse_log(text), path)
    }

    /// Number of revisions.
    pub fn len(&self) -> usize {
        self.revisions.len()
    }

    /// True when no revision touched the file.
    pub fn is_empty(&self) -> bool {
        self.revisions.is_empty()
    }

    /// Newest revision.
    pub fn latest(&self) -> Option<&FileRevision> {
        self.revisions.first()
    }

    /// Oldest followed revision.
    pub fn origin(&self) -> Option<&FileRevision> {
        self.revisions.last()
    }

    /// Oldest revision that added the file.
    pub fn first_added(&self) -> Option<&FileRevision> {
        self.revisions
            .iter()
            .rev()
            .find(|entry| entry.change.kind == ChangeKind::Added)
    }

    /// True when the newest revision deleted the file.
    pub fn was_deleted(&self) -> bool {
        self.revisions
            .first()
            .map_or(false, |entry| entry.change.kind == ChangeKind::Deleted)
    }

    /// Renames in newest-first order.
    pub fn renames(&self) -> Vec<Rename> {
        self.revisions
            .iter()
            .filter(|entry| entry.change.kind == ChangeKind::Renamed)
            .map(|entry| Rename {
                hash: entry.revision.hash.clone(),
                old_path: entry.change.old_path.clone(),
                new_path: entry.change.new_path.clone(),
                similarity: entry.change.similarity,
            })
            .collect()
    }

    /// The path at each run of consecutive revisions, newest first.
    ///
    /// A file renamed `old -> mid -> new` yields `[new, mid, old]`.
    pub fn paths(&self) -> Vec<&str> {
        let mut paths: Vec<&str> = Vec::new();
        for entry in &self.revisions {
            if paths.last().copied() != Some(entry.path.as_str()) {
                paths.push(&entry.path);
            }
        }
        paths
    }

    /// Distinct author names, in first-seen (newest-first) order.
    pub fn authors(&self) -> Vec<&str> {
        let mut authors: Vec<&str> = Vec::new();
        for entry in &self.revisions {
            let author = entry.revision.author.as_str();
            if !author.is_empty() && !authors.contains(&author) {
                authors.push(author);
            }
        }
        authors
    }

    /// Counts per change kind.
    pub fn summary(&self) -> HistorySummary {
        let mut summary = HistorySummary {
            total: self.revisions.len(),
            ..HistorySummary::default()
        };
        for entry in &self.revisions {
            match entry.change.kind {
                ChangeKind::Added => summary.added += 1,
                ChangeKind::Modified => summary.modified += 1,
                ChangeKind::Deleted => summary.deleted += 1,
                ChangeKind::Renamed => summary.renamed += 1,
                ChangeKind::Copied => summary.copied += 1,
                _ => summary.other += 1,
            }
            if entry.is_merge() {
                summary.merges += 1;
            }
        }
        summary
    }

    /// Keep revisions whose author name or email contains `needle`,
    /// case-insensitively.
    pub fn filter_author(&self, needle: &str) -> FileHistory {
        let needle = needle.to_lowercase();
        let revisions = self
            .revisions
            .iter()
            .filter(|entry| {
                entry.revision.author.to_lowercase().contains(&needle)
                    || entry.revision.email.to_lowercase().contains(&needle)
            })
            .cloned()
            .collect();
        FileHistory {
            path: self.path.clone(),
            revisions,
        }
    }

    /// Keep revisions inside an inclusive `YYYY-MM-DD` range.
    ///
    /// Bounds may be written in any format [`iso_date`] understands. With no
    /// bound everything is kept; with a bound, revisions whose date cannot be
    /// parsed are dropped because they cannot be placed in the range.
    pub fn filter_dates(&self, from: Option<&str>, to: Option<&str>) -> FileHistory {
        let from = from.map(|bound| iso_date(bound).unwrap_or_else(|| bound.to_string()));
        let to = to.map(|bound| iso_date(bound).unwrap_or_else(|| bound.to_string()));
        let bounded = from.is_some() || to.is_some();
        let revisions = self
            .revisions
            .iter()
            .filter(|entry| {
                if !bounded {
                    return true;
                }
                let Some(date) = entry.revision.iso_date() else {
                    return false;
                };
                from.as_deref().map_or(true, |from| date.as_str() >= from)
                    && to.as_deref().map_or(true, |to| date.as_str() <= to)
            })
            .cloned()
            .collect();
        FileHistory {
            path: self.path.clone(),
            revisions,
        }
    }

    /// The same revisions oldest first.
    pub fn chronological(&self) -> Vec<&FileRevision> {
        self.revisions.iter().rev().collect()
    }

    /// Header line for the history dialog.
    pub fn title(&self) -> String {
        format!("{} revision(s) of {}", self.revisions.len(), self.path)
    }
}

/// Parse a `git log` stream into revisions, skipping malformed lines.
///
/// Text before the first `commit` header is ignored. A header always starts a
/// new revision, so a truncated block still yields the fields that were read.
pub fn parse_log(text: &str) -> Vec<Revision> {
    let mut revisions: Vec<Revision> = Vec::new();
    let mut current: Option<Revision> = None;
    let mut message: Vec<String> = Vec::new();
    let mut pending_blank = false;

    for line in text.lines() {
        if let Some(header) = line.strip_prefix("commit ") {
            flush(&mut revisions, &mut current, &mut message);
            pending_blank = false;
            current = parse_header_hash(header).map(|hash| Revision {
                hash,
                ..Revision::default()
            });
            continue;
        }
        let Some(revision) = current.as_mut() else {
            continue;
        };
        if let Some(rest) = line.strip_prefix("Merge:") {
            revision.parents = rest.split_whitespace().map(str::to_string).collect();
            pending_blank = false;
        } else if let Some(rest) = line.strip_prefix("Author:") {
            let (author, email) = parse_author(rest.trim());
            revision.author = author;
            revision.email = email;
            pending_blank = false;
        } else if let Some(rest) = line.strip_prefix("Date:") {
            revision.date = rest.trim().to_string();
            pending_blank = false;
        } else if let Some(rest) = line.strip_prefix("    ") {
            // Message lines only come before the name-status block.
            if revision.changes.is_empty() {
                if pending_blank && !message.is_empty() {
                    message.push(String::new());
                }
                message.push(rest.to_string());
            }
            pending_blank = false;
        } else if line.trim().is_empty() {
            pending_blank = true;
        } else if let Some(change) = FileChange::parse(line) {
            revision.changes.push(change);
            pending_blank = false;
        }
        // Anything else (diffstat, notes, unknown headers) is skipped.
    }
    flush(&mut revisions, &mut current, &mut message);
    revisions
}

/// Store the finished revision and clear the message buffer.
fn flush(revisions: &mut Vec<Revision>, current: &mut Option<Revision>, message: &mut Vec<String>) {
    if let Some(mut revision) = current.take() {
        while message.last().map_or(false, |line| line.is_empty()) {
            message.pop();
        }
        revision.message = message.join("\n");
        revisions.push(revision);
    }
    message.clear();
}

/// First token of a `commit` header, when it is a hexadecimal object name.
fn parse_header_hash(header: &str) -> Option<String> {
    let token = header.split_whitespace().next()?;
    if !token.is_empty() && token.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        Some(token.to_string())
    } else {
        None
    }
}

/// `Name <email>` -> `(Name, email)`; without brackets the text is the name.
fn parse_author(text: &str) -> (String, String) {
    let text = text.trim();
    match (text.find('<'), text.rfind('>')) {
        (Some(open), Some(close)) if close > open => (
            text[..open].trim().to_string(),
            text[open + 1..close].trim().to_string(),
        ),
        _ => (text.to_string(), String::new()),
    }
}

/// Follow one file through a parsed log, reproducing `git log --follow`.
///
/// `commits` must be newest first, as git prints them. Each matching revision
/// is recorded with the path the file had at that point; a rename moves the
/// searched path to its old name for everything older. A copy is recorded but
/// does not move the search, so the source file keeps its own history.
pub fn follow(commits: &[Revision], path: &str) -> FileHistory {
    let requested = normalize_path(path);
    let mut wanted = requested.clone();
    let mut revisions: Vec<FileRevision> = Vec::new();

    for revision in commits {
        let change = revision
            .changes
            .iter()
            .find(|change| change.new_path == wanted)
            .or_else(|| {
                revision
                    .changes
                    .iter()
                    .find(|change| change.old_path == wanted)
            });
        let Some(change) = change else {
            continue;
        };

        // Only a rename moves the history to another path for older
        // revisions; a copy leaves the source file's history intact.
        let previous_path = if change.kind == ChangeKind::Renamed && change.new_path == wanted {
            Some(change.old_path.clone())
        } else {
            None
        };

        revisions.push(FileRevision {
            revision: revision.clone(),
            path: wanted.clone(),
            previous_path: previous_path.clone(),
            change: change.clone(),
        });

        if let Some(older) = previous_path {
            wanted = older;
        }
    }

    FileHistory {
        path: requested,
        revisions,
    }
}

/// Decode a path quoted the way git quotes it.
///
/// Git wraps a path in double quotes when it contains a quote, a tab, a
/// newline or non-ASCII bytes, and escapes the inner bytes C-style: `\t`,
/// `\n`, `\\`, `\"` and three-digit octal UTF-8 bytes such as `\303\251` for
/// `é`. Text that is not quoted is returned unchanged, and an unterminated
/// quote is kept verbatim rather than guessed at. Unknown escapes keep the
/// backslash out and the escaped character in.
pub fn unquote_path(text: &str) -> String {
    let quoted = text.len() >= 2 && text.starts_with('"') && text.ends_with('"');
    if !quoted {
        return text.to_string();
    }
    let inner = &text[1..text.len() - 1];
    let bytes = inner.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        let byte = bytes[index];
        if byte == b'\\' && index + 1 < bytes.len() {
            let escape = bytes[index + 1];
            match escape {
                b'0'..=b'7' => {
                    // Up to three octal digits form one byte.
                    let mut value: u16 = 0;
                    let mut used = 0;
                    while used < 3
                        && index + 1 + used < bytes.len()
                        && (b'0'..=b'7').contains(&bytes[index + 1 + used])
                    {
                        value = value * 8 + u16::from(bytes[index + 1 + used] - b'0');
                        used += 1;
                    }
                    out.push((value & 0xff) as u8);
                    index += 1 + used;
                }
                b'a' => {
                    out.push(7);
                    index += 2;
                }
                b'b' => {
                    out.push(8);
                    index += 2;
                }
                b't' => {
                    out.push(b'\t');
                    index += 2;
                }
                b'n' => {
                    out.push(b'\n');
                    index += 2;
                }
                b'v' => {
                    out.push(11);
                    index += 2;
                }
                b'f' => {
                    out.push(12);
                    index += 2;
                }
                b'r' => {
                    out.push(b'\r');
                    index += 2;
                }
                b'"' => {
                    out.push(b'"');
                    index += 2;
                }
                b'\\' => {
                    out.push(b'\\');
                    index += 2;
                }
                _ => {
                    out.push(byte);
                    index += 1;
                }
            }
        } else {
            out.push(byte);
            index += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Normalize a path for matching: `\` becomes `/`, a leading `./` and
/// repeated or trailing `/` are removed.
///
/// Git always prints `/`-separated paths; the IDE hands over Windows paths,
/// so both sides go through this before they are compared.
pub fn normalize_path(path: &str) -> String {
    let mut normalized = path.replace('\\', "/");
    while normalized.starts_with("./") {
        normalized.drain(..2);
    }
    while normalized.contains("//") {
        normalized = normalized.replace("//", "/");
    }
    if normalized.len() > 1 {
        normalized = normalized.trim_end_matches('/').to_string();
    }
    normalized
}

/// Narrow a git date to `YYYY-MM-DD`.
///
/// Accepts the formats the log commonly prints: `--date=short`
/// (`2026-01-06`), ISO (`2026-01-06 10:30:00 +0100`), the default
/// (`Tue Jan 6 10:30:00 2026 +0100`) and RFC 2822
/// (`Tue, 6 Jan 2026 10:30:00 +0100`). The month is recognized by its first
/// three letters, the day is the nearest 1..=31 number around it and the year
/// is the first four-digit number. Returns `None` when no complete date can be
/// recognized.
pub fn iso_date(raw: &str) -> Option<String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    let bytes = raw.as_bytes();
    if bytes.len() >= 10
        && bytes[..4].iter().all(u8::is_ascii_digit)
        && bytes[4] == b'-'
        && bytes[5..7].iter().all(u8::is_ascii_digit)
        && bytes[7] == b'-'
        && bytes[8..10].iter().all(u8::is_ascii_digit)
    {
        return Some(raw[..10].to_string());
    }

    let tokens: Vec<&str> = raw.split_whitespace().collect();
    let month_at = tokens
        .iter()
        .position(|token| month_number(token).is_some())?;
    let month = month_number(tokens[month_at])?;
    let day = tokens[..month_at]
        .iter()
        .rev()
        .chain(tokens[month_at + 1..].iter())
        .filter_map(|token| token.trim_end_matches(',').parse::<u32>().ok())
        .find(|value| (1..=31).contains(value))?;
    let year = tokens
        .iter()
        .filter_map(|token| token.trim_end_matches(',').parse::<u32>().ok())
        .find(|value| (1000..=9999).contains(value))?;
    Some(format!("{:04}-{:02}-{:02}", year, month, day))
}

/// Month number for an English month name or its three-letter prefix.
fn month_number(name: &str) -> Option<u32> {
    let prefix = name.get(..3)?.to_ascii_lowercase();
    let month = match prefix.as_str() {
        "jan" => 1,
        "feb" => 2,
        "mar" => 3,
        "apr" => 4,
        "may" => 5,
        "jun" => 6,
        "jul" => 7,
        "aug" => 8,
        "sep" => 9,
        "oct" => 10,
        "nov" => 11,
        "dec" => 12,
        _ => return None,
    };
    Some(month)
}

/// The git invocation whose output [`parse_log`] reads.
pub fn history_argv(path: &str) -> Vec<String> {
    vec![
        "log".to_string(),
        "--follow".to_string(),
        "--name-status".to_string(),
        "--date=short".to_string(),
        "--".to_string(),
        path.to_string(),
    ]
}

/// The git invocation that restores one revision of `path`.
pub fn restore_argv(hash: &str, path: &str) -> Vec<String> {
    vec![
        "checkout".to_string(),
        hash.to_string(),
        "--".to_string(),
        path.to_string(),
    ]
}

/// The git invocation that shows one revision's change to `path`.
pub fn show_argv(hash: &str, path: &str) -> Vec<String> {
    vec![
        "show".to_string(),
        hash.to_string(),
        "--".to_string(),
        path.to_string(),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Join rows with `\n`, keeping tabs and indentation visible in the test.
    fn lines(rows: &[&str]) -> String {
        rows.join("\n")
    }

    /// A realistic log: edits, a two-step rename, and the original add.
    fn rename_log() -> String {
        lines(&[
            "commit ccccccc",
            "Author: Alice <alice@example.com>",
            "Date:   2026-01-10",
            "",
            "    Touch the new name",
            "",
            "M\tsrc/new.rs",
            "",
            "commit bbbbbbb",
            "Author: Bob <bob@example.com>",
            "Date:   2026-01-05",
            "",
            "    Move to the new name",
            "",
            "R090\tsrc/mid.rs\tsrc/new.rs",
            "",
            "commit aaaaaaa",
            "Author: Alice <alice@example.com>",
            "Date:   2025-12-20",
            "",
            "    Rename the original",
            "",
            "R100\tsrc/old.rs\tsrc/mid.rs",
            "",
            "commit 9999999",
            "Author: Carol <carol@example.com>",
            "Date:   2025-12-01",
            "",
            "    Edit the original",
            "",
            "M\tsrc/old.rs",
            "",
            "commit 8888888",
            "Author: Alice <alice@example.com>",
            "Date:   2025-11-15",
            "",
            "    Add the file",
            "",
            "A\tsrc/old.rs",
        ])
    }

    #[test]
    fn parse_log_reads_a_standard_block() {
        let text = lines(&[
            "commit 9f2c1a4d3e5b6c7d8e9f0a1b2c3d4e5f6a7b8c9d",
            "Merge: 1111111 2222222",
            "Author: Alice Smith <alice@example.com>",
            "Date:   2026-01-06",
            "",
            "    Merge feature/parser",
            "",
            "M\tsrc/main.rs",
            "R087\tsrc/old.rs\tsrc/main.rs",
        ]);

        let revisions = parse_log(&text);

        assert_eq!(revisions.len(), 1);
        let revision = &revisions[0];
        assert_eq!(
            revision.hash,
            "9f2c1a4d3e5b6c7d8e9f0a1b2c3d4e5f6a7b8c9d"
        );
        assert_eq!(revision.parents, ["1111111", "2222222"]);
        assert!(revision.is_merge());
        assert_eq!(revision.author, "Alice Smith");
        assert_eq!(revision.email, "alice@example.com");
        assert_eq!(revision.date, "2026-01-06");
        assert_eq!(revision.subject(), "Merge feature/parser");
        assert_eq!(revision.changes.len(), 2);
        assert_eq!(revision.changes[1].kind, ChangeKind::Renamed);
        assert_eq!(revision.changes[1].similarity, Some(87));
    }

    #[test]
    fn parse_log_keeps_commits_separate_and_in_order() {
        let text = lines(&[
            "commit aaaaaaa (HEAD -> main, tag: v2)",
            "Author: Alice <alice@example.com>",
            "Date:   2026-01-10",
            "",
            "    Newest",
            "",
            "M\tone.rs",
            "",
            "commit bbbbbbb",
            "Author: Bob <bob@example.com>",
            "Date:   2026-01-05",
            "",
            "    Older",
            "",
            "D\ttwo.rs",
        ]);

        let revisions = parse_log(&text);

        assert_eq!(revisions.len(), 2);
        assert_eq!(revisions[0].hash, "aaaaaaa");
        assert_eq!(revisions[0].subject(), "Newest");
        assert_eq!(revisions[0].changes[0].new_path, "one.rs");
        assert_eq!(revisions[1].hash, "bbbbbbb");
        assert_eq!(revisions[1].changes[0].kind, ChangeKind::Deleted);
    }

    #[test]
    fn parse_log_skips_noise_and_bad_headers() {
        let text = lines(&[
            "M\tbefore-any-commit.rs",
            "commit nothex",
            "Author: Nobody <nobody@example.com>",
            "M\tignored.rs",
            "commit abc1234",
            "Author: Alice <alice@example.com>",
            "Date:   Tue Jan 6 10:30:00 2026 +0100",
            "",
            "    Subject",
            "",
            "M\tafter.rs",
            "garbage line",
        ]);

        let revisions = parse_log(&text);

        assert_eq!(revisions.len(), 1);
        assert_eq!(revisions[0].hash, "abc1234");
        assert_eq!(revisions[0].changes.len(), 1);
        assert_eq!(revisions[0].changes[0].new_path, "after.rs");
        assert_eq!(revisions[0].iso_date().as_deref(), Some("2026-01-06"));
    }

    #[test]
    fn parse_log_tolerates_crlf() {
        let text = rename_log().replace('\n', "\r\n");

        let revisions = parse_log(&text);

        assert_eq!(revisions.len(), 5);
        assert_eq!(revisions[0].subject(), "Touch the new name");
        assert_eq!(revisions[2].changes[0].kind, ChangeKind::Renamed);
    }

    #[test]
    fn parse_log_of_empty_and_blank_text_is_empty() {
        assert!(parse_log("").is_empty());
        assert!(parse_log("\n \n\t\n").is_empty());
        assert!(FileHistory::parse("", "src/a.rs").is_empty());
        assert_eq!(FileHistory::parse("", "src/a.rs").title(), "0 revision(s) of src/a.rs");
    }

    #[test]
    fn parse_log_keeps_message_paragraphs_and_trims_trailing_blanks() {
        let text = lines(&[
            "commit abc1234",
            "Author: A <a@example.com>",
            "Date:   2026-01-01",
            "",
            "    Subject",
            "",
            "    Second paragraph",
            "",
            "",
        ]);

        let revisions = parse_log(&text);

        assert_eq!(revisions.len(), 1);
        assert_eq!(revisions[0].message, "Subject\n\nSecond paragraph");
    }

    #[test]
    fn parse_log_ignores_indented_lines_after_changes() {
        let text = lines(&[
            "commit abc1234",
            "Author: A <a@example.com>",
            "M\ta.rs",
            "    stray message",
        ]);

        let revisions = parse_log(&text);

        assert_eq!(revisions.len(), 1);
        assert_eq!(revisions[0].message, "");
        assert_eq!(revisions[0].changes.len(), 1);
    }

    #[test]
    fn author_without_brackets_is_the_whole_name() {
        let text = lines(&["commit abc1234", "Author: Bob", ""]);

        let revisions = parse_log(&text);

        assert_eq!(revisions[0].author, "Bob");
        assert_eq!(revisions[0].email, "");
    }

    #[test]
    fn name_status_parses_every_kind() {
        let modified = FileChange::parse("M\tsrc/a.rs").unwrap();
        assert_eq!(modified.kind, ChangeKind::Modified);
        assert_eq!(modified.old_path, "src/a.rs");
        assert_eq!(modified.new_path, "src/a.rs");
        assert_eq!(modified.similarity, None);
        assert!(!modified.is_move());

        let rename = FileChange::parse("R100\told.rs\tnew.rs").unwrap();
        assert_eq!(rename.kind, ChangeKind::Renamed);
        assert_eq!(rename.old_path, "old.rs");
        assert_eq!(rename.new_path, "new.rs");
        assert_eq!(rename.similarity, Some(100));
        assert!(rename.is_move());

        let copy = FileChange::parse("C75\tfrom.rs\tto.rs").unwrap();
        assert_eq!(copy.kind, ChangeKind::Copied);
        assert_eq!(copy.similarity, Some(75));

        assert_eq!(FileChange::parse("A\tnew.rs").unwrap().kind, ChangeKind::Added);
        assert_eq!(FileChange::parse("D\tgone.rs").unwrap().kind, ChangeKind::Deleted);
        assert_eq!(
            FileChange::parse("T\tlink").unwrap().kind,
            ChangeKind::TypeChanged
        );
        assert_eq!(
            FileChange::parse("U\tconflict.rs").unwrap().kind,
            ChangeKind::Unmerged
        );

        let unknown = FileChange::parse("X\tweird").unwrap();
        assert_eq!(unknown.kind, ChangeKind::Unknown('X'));
        assert_eq!(unknown.kind.label(), "other");
        assert_eq!(ChangeKind::from_letter('m'), ChangeKind::Modified);
        assert_eq!(ChangeKind::Renamed.letter(), 'R');
    }

    #[test]
    fn name_status_rejects_incomplete_records() {
        for line in ["", "M", "M\t", "R100\told-only", "\tpath", "M path"] {
            assert_eq!(FileChange::parse(line), None, "{line:?}");
        }
    }

    #[test]
    fn change_touches_either_side_after_normalizing() {
        let rename = FileChange::parse("R100\tsrc\\old.rs\tsrc/new.rs").unwrap();

        assert_eq!(rename.old_path, "src/old.rs");
        assert!(rename.touches("src/old.rs"));
        assert!(rename.touches("./src/new.rs"));
        assert!(!rename.touches("src/other.rs"));
        // Paths stay case sensitive, like git on a case-sensitive checkout.
        assert!(!rename.touches("SRC/new.rs"));
    }

    #[test]
    fn quoted_paths_are_decoded() {
        assert_eq!(unquote_path("\"src/\\303\\251.rs\""), "src/\u{e9}.rs");
        assert_eq!(unquote_path("\"a\\tb.rs\""), "a\tb.rs");
        assert_eq!(unquote_path("\"quote\\\"q\""), "quote\"q");
        assert_eq!(unquote_path("\"back\\\\slash\""), "back\\slash");
        assert_eq!(unquote_path("plain path"), "plain path");
        // Unterminated quotes are left alone instead of guessed at.
        assert_eq!(unquote_path("\"unterminated"), "\"unterminated");

        let change = FileChange::parse("M\t\"dir with space/file.rs\"").unwrap();
        assert_eq!(change.new_path, "dir with space/file.rs");
    }

    #[test]
    fn normalize_path_speaks_slash() {
        assert_eq!(normalize_path("src\\main\\rs"), "src/main/rs");
        assert_eq!(normalize_path("./src//main.rs/"), "src/main.rs");
        assert_eq!(normalize_path(".\\app\\Main.kt"), "app/Main.kt");
        assert_eq!(normalize_path(""), "");
        assert_eq!(normalize_path("/"), "/");
    }

    #[test]
    fn follow_tracks_a_rename_chain() {
        let history = FileHistory::parse(&rename_log(), "src/new.rs");

        assert_eq!(history.len(), 5);
        assert_eq!(history.path, "src/new.rs");
        assert_eq!(history.paths(), ["src/new.rs", "src/mid.rs", "src/old.rs"]);

        let renames = history.renames();
        assert_eq!(renames.len(), 2);
        assert_eq!(renames[0].hash, "bbbbbbb");
        assert_eq!(renames[0].old_path, "src/mid.rs");
        assert_eq!(renames[0].new_path, "src/new.rs");
        assert_eq!(renames[0].similarity, Some(90));
        assert_eq!(renames[1].old_path, "src/old.rs");
        assert_eq!(renames[1].new_path, "src/mid.rs");

        assert_eq!(history.latest().unwrap().hash(), "ccccccc");
        assert_eq!(history.origin().unwrap().hash(), "8888888");
        assert_eq!(history.first_added().unwrap().hash(), "8888888");
        assert!(!history.was_deleted());
        assert_eq!(
            history.paths().len(),
            history.revisions.len() - 2
        );
    }

    #[test]
    fn follow_matches_windows_paths_and_old_names() {
        let text = rename_log().replace('/', "\\");

        let from_new = FileHistory::parse(&text, "src\\new.rs");
        assert_eq!(from_new.len(), 5);

        // Selecting the original name includes the rename that moved it away,
        // but the search does not move to the new name.
        let from_old = FileHistory::parse(&text, "src/old.rs");
        assert_eq!(
            from_old
                .revisions
                .iter()
                .map(|entry| entry.hash())
                .collect::<Vec<_>>(),
            ["aaaaaaa", "9999999", "8888888"]
        );
        assert_eq!(from_old.revisions[0].kind(), ChangeKind::Renamed);
        assert_eq!(from_old.revisions[0].previous_path, None);
        assert_eq!(from_old.renames().len(), 1);
        assert_eq!(from_old.paths(), ["src/old.rs"]);
    }

    #[test]
    fn follow_does_not_walk_through_copies() {
        let text = lines(&[
            "commit 2222222",
            "Author: A <a@example.com>",
            "",
            "    Edit the source",
            "",
            "M\tbase.rs",
            "",
            "commit 1111111",
            "Author: A <a@example.com>",
            "",
            "    Copy it",
            "",
            "C100\tbase.rs\tderived.rs",
        ]);

        let history = FileHistory::parse(&text, "derived.rs");

        assert_eq!(history.len(), 1);
        assert_eq!(history.revisions[0].hash(), "1111111");
        assert_eq!(history.revisions[0].kind(), ChangeKind::Copied);
        assert_eq!(history.revisions[0].previous_path, None);
        assert_eq!(history.paths(), ["derived.rs"]);
    }

    #[test]
    fn follow_reports_deletion_and_ignores_unrelated_commits() {
        let text = lines(&[
            "commit abc1234",
            "Author: A <a@example.com>",
            "",
            "    Delete it",
            "",
            "D\tgone.rs",
            "",
            "commit def5678",
            "Author: A <a@example.com>",
            "",
            "    Another file",
            "",
            "M\tother.rs",
        ]);

        let history = FileHistory::parse(&text, "gone.rs");

        assert_eq!(history.len(), 1);
        assert!(history.was_deleted());
        assert_eq!(history.summary().deleted, 1);
        assert!(FileHistory::parse(&text, "missing.rs").is_empty());
    }

    #[test]
    fn filters_narrow_author_and_dates() {
        let history = FileHistory::parse(&rename_log(), "src/new.rs");

        let by_bob = history.filter_author("BOB");
        assert_eq!(by_bob.len(), 1);
        assert_eq!(by_bob.latest().unwrap().hash(), "bbbbbbb");

        // The email is searched as well as the name.
        assert_eq!(history.filter_author("example.com").len(), 5);
        assert!(history.filter_author("nobody").is_empty());

        let recent = history.filter_dates(Some("2025-12-01"), None);
        assert_eq!(recent.len(), 4);
        let old = history.filter_dates(None, Some("2025-12-01"));
        assert_eq!(old.len(), 2);
        let window = history.filter_dates(Some("2026-01-01"), Some("2026-01-07"));
        assert_eq!(window.len(), 1);
        assert_eq!(window.latest().unwrap().hash(), "bbbbbbb");
        // No bounds keeps everything.
        assert_eq!(history.filter_dates(None, None).len(), 5);
    }

    #[test]
    fn filter_dates_drops_revisions_without_a_parseable_date() {
        let text = lines(&[
            "commit aaaaaaa",
            "Author: A <a@example.com>",
            "Date:   not a date",
            "",
            "M\ta.rs",
        ]);
        let history = FileHistory::parse(&text, "a.rs");

        assert_eq!(history.filter_dates(None, Some("2026-12-31")).len(), 0);
        assert_eq!(history.filter_dates(None, None).len(), 1);
    }

    #[test]
    fn summary_and_authors_describe_the_history() {
        let history = FileHistory::parse(&rename_log(), "src/new.rs");

        let summary = history.summary();
        assert_eq!(summary.total, 5);
        assert_eq!(summary.added, 1);
        assert_eq!(summary.modified, 2);
        assert_eq!(summary.renamed, 2);
        assert_eq!(summary.deleted, 0);
        assert_eq!(summary.copied, 0);
        assert_eq!(summary.merges, 0);
        assert_eq!(summary.other, 0);
        assert_eq!(history.authors(), ["Alice", "Bob", "Carol"]);

        let chronological: Vec<&str> = history
            .chronological()
            .iter()
            .map(|entry| entry.hash())
            .collect();
        assert_eq!(
            chronological,
            ["8888888", "9999999", "aaaaaaa", "bbbbbbb", "ccccccc"]
        );
    }

    #[test]
    fn summary_counts_merges_and_other_kinds() {
        let text = lines(&[
            "commit aaaaaaa",
            "Merge: 1111111 2222222",
            "Author: A <a@example.com>",
            "",
            "    Merge",
            "",
            "U\ta.rs",
        ]);
        let history = FileHistory::parse(&text, "a.rs");

        let summary = history.summary();
        assert_eq!(summary.total, 1);
        assert_eq!(summary.merges, 1);
        assert_eq!(summary.other, 1);
        assert!(history.latest().unwrap().is_merge());
    }

    #[test]
    fn revision_change_for_prefers_the_new_name() {
        let revision = Revision {
            hash: "abc1234".to_string(),
            changes: vec![
                FileChange::parse("M\tother.rs").unwrap(),
                FileChange::parse("R100\told.rs\tnew.rs").unwrap(),
            ],
            ..Revision::default()
        };

        assert_eq!(
            revision.change_for("new.rs").unwrap().kind,
            ChangeKind::Renamed
        );
        assert_eq!(revision.change_for("./old.rs").unwrap().new_path, "new.rs");
        assert_eq!(
            revision.change_for("other.rs").unwrap().kind,
            ChangeKind::Modified
        );
        assert!(revision.change_for("missing.rs").is_none());
    }

    #[test]
    fn short_hash_never_splits_a_character() {
        let revision = Revision {
            hash: "\u{e9}\u{e9}\u{e9}\u{e9}".to_string(),
            ..Revision::default()
        };

        assert_eq!(revision.short(0), "");
        assert_eq!(revision.short(2), "\u{e9}\u{e9}");
        assert_eq!(revision.short(100), "\u{e9}\u{e9}\u{e9}\u{e9}");
    }

    #[test]
    fn iso_date_understands_the_common_formats() {
        assert_eq!(iso_date("2026-01-06").as_deref(), Some("2026-01-06"));
        assert_eq!(
            iso_date("2026-01-06 10:30:00 +0100").as_deref(),
            Some("2026-01-06")
        );
        assert_eq!(
            iso_date("Tue Jan 6 10:30:00 2026 +0100").as_deref(),
            Some("2026-01-06")
        );
        assert_eq!(
            iso_date("Tue, 06 Jan 2026 10:30:00 +0100").as_deref(),
            Some("2026-01-06")
        );
        assert_eq!(iso_date("6 Jan 2026").as_deref(), Some("2026-01-06"));
        assert_eq!(iso_date("  "), None);
        assert_eq!(iso_date("not a date"), None);
        assert_eq!(iso_date("Jan 40 2026"), None);
    }

    #[test]
    fn argv_builders_name_the_subcommand_and_path() {
        assert_eq!(
            history_argv("src/main.rs"),
            vec![
                "log".to_string(),
                "--follow".to_string(),
                "--name-status".to_string(),
                "--date=short".to_string(),
                "--".to_string(),
                "src/main.rs".to_string(),
            ]
        );
        assert_eq!(
            restore_argv("abc1234", "src/main.rs"),
            vec![
                "checkout".to_string(),
                "abc1234".to_string(),
                "--".to_string(),
                "src/main.rs".to_string(),
            ]
        );
        assert_eq!(
            show_argv("abc1234", "src/main.rs"),
            vec![
                "show".to_string(),
                "abc1234".to_string(),
                "--".to_string(),
                "src/main.rs".to_string(),
            ]
        );
    }

    #[test]
    fn malformed_input_never_panics() {
        let inputs = [
            "",
            "\n",
            "commit",
            "commit ",
            "commit zzzzzzz",
            "commit abc1234",
            "M\t",
            "R100\told",
            "\"unterminated",
            "\"\\999\\\"",
            "Date: garbage",
            "    orphan message",
            "\u{0}\u{1}\u{2}",
            "commit abc1234\n    msg\nM\t\u{e9}.rs\n",
        ];
        for input in inputs {
            let _ = parse_log(input);
            let _ = FileHistory::parse(input, "a.rs");
            let _ = FileChange::parse(input);
            let _ = unquote_path(input);
            let _ = normalize_path(input);
            let _ = iso_date(input);
        }
    }
}
