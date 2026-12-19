//! Cherry-pick planning and sequencer state (catalog RS-308).
//!
//! Android Studio's "Cherry-pick" action applies a chosen commit onto the
//! current branch and then reports whether it landed or stopped on a
//! conflict. The IDE never re-implements Git's merge: it builds the
//! `git cherry-pick` invocation, watches the sequencer files and offers
//! Continue / Skip / Abort. This module models exactly that surface, std only
//! and without spawning a process:
//!
//! - [`plan`] validates a selection and turns it into one command per commit
//!   ([`PickPlan::commands`]) carrying the flags from [`PickOptions`].
//! - [`parse_sequencer`] reads the on-disk state back:
//!   `.git/CHERRY_PICK_HEAD`, `.git/sequencer/head`, `.git/sequencer/todo` and
//!   `git status --porcelain`.
//! - [`Stage`] turns that state into the next UI decision, and
//!   [`SequencerState::guidance`] spells the decision out.
//! - [`classify_output`] reads the command's own report when no state file
//!   exists yet.
//!
//! # Formats
//!
//! `CHERRY_PICK_HEAD` and `sequencer/head` hold one commit hash, hex, 4 to 64
//! characters. The todo file holds one command per line
//! (`pick <hash> <subject>`); blank lines and `#` comments are ignored,
//! commands other than `pick`/`p` are kept verbatim, and a line without a
//! hash is dropped. `git status --porcelain` lines are understood in the v1
//! shape (`XY path`) and the v2 unmerged shape
//! (`u XY sub m1 m2 m3 mW h1 h2 h3 path`), including Git's C-style quoted
//! paths (`"caf\303\251.kt"`). CRLF is accepted everywhere.
//!
//! Nothing here trusts its input: malformed hashes, truncated quoting,
//! unknown status codes and garbage lines are dropped or kept literally,
//! never panicked on.

use std::fmt;

/// One commit offered to the cherry-pick dialog.
///
/// The dialog already has the commit list from the VCS log; this type only
/// carries what the pick needs: an identity, a label and the parent count
/// that decides whether Git requires a mainline parent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommitRef {
    /// Object name, full or abbreviated, hex.
    pub hash: String,
    /// First line of the commit message, shown in the plan.
    pub subject: String,
    /// Number of parents: 0 for a root commit, 1 for an ordinary commit,
    /// 2 or more for a merge.
    pub parents: usize,
}

impl CommitRef {
    /// An ordinary commit reference with an explicit parent count.
    pub fn new(hash: impl Into<String>, subject: impl Into<String>, parents: usize) -> Self {
        CommitRef {
            hash: hash.into(),
            subject: subject.into(),
            parents,
        }
    }

    /// A merge commit reference (two parents).
    pub fn merge(hash: impl Into<String>, subject: impl Into<String>) -> Self {
        CommitRef::new(hash, subject, 2)
    }

    /// Whether Git treats this as a merge and needs `-m <parent>`.
    pub fn is_merge(&self) -> bool {
        self.parents > 1
    }

    /// The first seven characters of the hash, for display.
    ///
    /// Operates on char boundaries, so a hash that is not plain ASCII can
    /// never split a UTF-8 sequence.
    pub fn short_hash(&self) -> &str {
        match self.hash.char_indices().nth(7) {
            Some((index, _)) => &self.hash[..index],
            None => &self.hash,
        }
    }
}

/// Flags for one `git cherry-pick` invocation.
///
/// [`PickOptions::args`] renders them in a fixed order so previews and tests
/// stay stable: mainline, `--no-commit`, `-x`, `--signoff`, `--edit`,
/// `--keep-redundant-commits`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PickOptions {
    /// 1-based parent of a merge commit to diff against (`-m N`).
    pub mainline: Option<u32>,
    /// Apply the changes without committing them (`--no-commit`).
    pub no_commit: bool,
    /// Append "(cherry picked from commit ...)" to the message (`-x`).
    pub record_origin: bool,
    /// Add the committer's sign-off (`--signoff`).
    pub signoff: bool,
    /// Open the editor for the picked message (`--edit`).
    pub edit: bool,
    /// Keep a commit that becomes empty (`--keep-redundant-commits`).
    pub keep_redundant: bool,
}

impl PickOptions {
    /// Empty options: one plain pick.
    pub fn new() -> Self {
        PickOptions::default()
    }

    /// Set the mainline parent.
    pub fn with_mainline(mut self, parent: u32) -> Self {
        self.mainline = Some(parent);
        self
    }

    /// Apply without committing.
    pub fn with_no_commit(mut self) -> Self {
        self.no_commit = true;
        self
    }

    /// Record the origin commit in the message.
    pub fn with_record_origin(mut self) -> Self {
        self.record_origin = true;
        self
    }

    /// Add a sign-off.
    pub fn with_signoff(mut self) -> Self {
        self.signoff = true;
        self
    }

    /// Edit the message.
    pub fn with_edit(mut self) -> Self {
        self.edit = true;
        self
    }

    /// Keep an emptied commit.
    pub fn with_keep_redundant(mut self) -> Self {
        self.keep_redundant = true;
        self
    }

    /// The flag arguments, without the commit hash.
    ///
    /// The mainline is rendered even when it is 0 or the commit is not a
    /// merge: validation belongs to [`plan`], not to formatting.
    pub fn args(&self) -> Vec<String> {
        let mut args = Vec::new();
        if let Some(parent) = self.mainline {
            args.push("-m".to_string());
            args.push(parent.to_string());
        }
        if self.no_commit {
            args.push("--no-commit".to_string());
        }
        if self.record_origin {
            args.push("-x".to_string());
        }
        if self.signoff {
            args.push("--signoff".to_string());
        }
        if self.edit {
            args.push("--edit".to_string());
        }
        if self.keep_redundant {
            args.push("--keep-redundant-commits".to_string());
        }
        args
    }
}

/// Why a cherry-pick selection cannot be planned.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PickError {
    /// The dialog confirmed with no commit selected.
    NothingSelected,
    /// A hash is empty, non-hex or outside 4..=64 characters.
    InvalidHash {
        /// The offending hash, verbatim.
        hash: String,
    },
    /// `-m 0` was requested; parents are 1-based.
    ZeroMainline,
    /// A merge commit was selected without choosing its mainline parent.
    MergeNeedsMainline {
        /// Hash of the first merge lacking a mainline.
        hash: String,
    },
    /// A mainline parent was chosen but every selected commit is ordinary.
    MainlineOnNonMerge {
        /// Hash of the first selected commit.
        hash: String,
    },
}

impl fmt::Display for PickError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PickError::NothingSelected => write!(formatter, "select at least one commit to cherry-pick"),
            PickError::InvalidHash { hash } => {
                write!(formatter, "not a hex commit hash: {hash:?}")
            }
            PickError::ZeroMainline => {
                write!(formatter, "the mainline parent is 1-based and cannot be 0")
            }
            PickError::MergeNeedsMainline { hash } => write!(
                formatter,
                "{hash} is a merge commit: choose which parent is the mainline"
            ),
            PickError::MainlineOnNonMerge { hash } => write!(
                formatter,
                "a mainline parent only applies to a merge commit, and {hash} is not a merge"
            ),
        }
    }
}

impl std::error::Error for PickError {}

/// One validated step of a cherry-pick plan.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlanStep {
    /// The selected commit.
    pub commit: CommitRef,
    /// Mainline parent for this step, only set for merges.
    pub mainline: Option<u32>,
}

/// A validated cherry-pick selection.
///
/// Produced by [`plan`]; each step becomes its own `git cherry-pick` command
/// so the UI can report progress commit by commit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PickPlan {
    /// Commits in application order.
    pub steps: Vec<PlanStep>,
    /// Flags shared by every step.
    pub options: PickOptions,
}

impl PickPlan {
    /// Number of commits to pick.
    pub fn len(&self) -> usize {
        self.steps.len()
    }

    /// Whether the plan picks nothing (never true for a `plan` result).
    pub fn is_empty(&self) -> bool {
        self.steps.is_empty()
    }

    /// One argument vector per commit, ready for the process runner.
    pub fn commands(&self) -> Vec<Vec<String>> {
        self.steps
            .iter()
            .map(|step| {
                let mut options = self.options.clone();
                options.mainline = step.mainline;
                let mut command = vec!["cherry-pick".to_string()];
                command.extend(options.args());
                command.push(step.commit.hash.clone());
                command
            })
            .collect()
    }

    /// The commands as one shell-style line for the confirmation dialog.
    pub fn preview(&self) -> String {
        self.commands()
            .iter()
            .map(|command| command.join(" "))
            .collect::<Vec<_>>()
            .join(" && ")
    }
}

/// Validate a selection and build its plan.
///
/// Checks run in a fixed order: empty selection, hash validity, mainline
/// range, merge/mainline agreement. The first failure is returned.
pub fn plan(commits: &[CommitRef], options: &PickOptions) -> Result<PickPlan, PickError> {
    if commits.is_empty() {
        return Err(PickError::NothingSelected);
    }
    for commit in commits {
        if !is_hash(&commit.hash) {
            return Err(PickError::InvalidHash {
                hash: commit.hash.clone(),
            });
        }
    }
    if options.mainline == Some(0) {
        return Err(PickError::ZeroMainline);
    }
    if let Some(merge) = commits
        .iter()
        .find(|commit| commit.is_merge() && options.mainline.is_none())
    {
        return Err(PickError::MergeNeedsMainline {
            hash: merge.hash.clone(),
        });
    }
    if options.mainline.is_some() && !commits.iter().any(CommitRef::is_merge) {
        return Err(PickError::MainlineOnNonMerge {
            hash: commits[0].hash.clone(),
        });
    }
    let steps = commits
        .iter()
        .map(|commit| PlanStep {
            commit: commit.clone(),
            mainline: if commit.is_merge() {
                options.mainline
            } else {
                None
            },
        })
        .collect();
    Ok(PickPlan {
        steps,
        options: options.clone(),
    })
}

/// How an unmerged path differs between the index and the working tree.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConflictKind {
    /// `UU`: both sides modified the file.
    BothModified,
    /// `AA`: both sides added the file.
    BothAdded,
    /// `DD`: both sides deleted the file.
    BothDeleted,
    /// `AU`: we added it, they did not.
    AddedByUs,
    /// `UA`: they added it, we did not.
    AddedByThem,
    /// `DU`: we deleted it, they changed it.
    DeletedByUs,
    /// `UD`: they deleted it, we changed it.
    DeletedByThem,
}

impl ConflictKind {
    /// Map a two-letter porcelain status to a conflict kind.
    ///
    /// Only the seven unmerged pairs are conflicts; everything else
    /// (modified, untracked, ignored, renamed) returns `None`.
    pub fn from_code(index: char, worktree: char) -> Option<Self> {
        match (index, worktree) {
            ('U', 'U') => Some(ConflictKind::BothModified),
            ('A', 'A') => Some(ConflictKind::BothAdded),
            ('D', 'D') => Some(ConflictKind::BothDeleted),
            ('A', 'U') => Some(ConflictKind::AddedByUs),
            ('U', 'A') => Some(ConflictKind::AddedByThem),
            ('D', 'U') => Some(ConflictKind::DeletedByUs),
            ('U', 'D') => Some(ConflictKind::DeletedByThem),
            _ => None,
        }
    }

    /// The porcelain status pair, e.g. `"UU"`.
    pub fn code(self) -> &'static str {
        match self {
            ConflictKind::BothModified => "UU",
            ConflictKind::BothAdded => "AA",
            ConflictKind::BothDeleted => "DD",
            ConflictKind::AddedByUs => "AU",
            ConflictKind::AddedByThem => "UA",
            ConflictKind::DeletedByUs => "DU",
            ConflictKind::DeletedByThem => "UD",
        }
    }

    /// Short human label for the conflict list.
    pub fn label(self) -> &'static str {
        match self {
            ConflictKind::BothModified => "both modified",
            ConflictKind::BothAdded => "both added",
            ConflictKind::BothDeleted => "both deleted",
            ConflictKind::AddedByUs => "added by us",
            ConflictKind::AddedByThem => "added by them",
            ConflictKind::DeletedByUs => "deleted by us",
            ConflictKind::DeletedByThem => "deleted by them",
        }
    }

    /// What the developer has to decide before staging the path.
    pub fn resolution_hint(self) -> &'static str {
        match self {
            ConflictKind::BothModified => "combine the two edits, then stage the file",
            ConflictKind::BothAdded => "choose or combine the two new versions, then stage the file",
            ConflictKind::BothDeleted => "decide whether the file stays deleted, then stage the deletion",
            ConflictKind::AddedByUs => "we added it and they did not: keep it or remove it, then stage",
            ConflictKind::AddedByThem => "they added it: keep it and stage, or remove it",
            ConflictKind::DeletedByUs => "we deleted it but they changed it: keep their version or confirm the deletion",
            ConflictKind::DeletedByThem => "they deleted it but we changed it: confirm the deletion or keep our version",
        }
    }
}

/// One unmerged path reported by `git status`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Conflict {
    /// Repository-relative path, unquoted.
    pub path: String,
    /// What each side did to the path.
    pub kind: ConflictKind,
}

/// Parse `git status --porcelain` (v1 and v2) into unmerged paths.
///
/// Non-conflict lines are ignored and repeated (path, kind) pairs collapse
/// to one entry. Paths keep Git's C-style quoting unless it is well formed,
/// in which case [`unquote_path`] decodes it.
pub fn parse_conflicts(status: &str) -> Vec<Conflict> {
    let mut conflicts: Vec<Conflict> = Vec::new();
    for line in status.lines() {
        let found = match line.strip_prefix("u ") {
            Some(rest) => parse_v2_unmerged(rest),
            None => parse_v1_unmerged(line),
        };
        if let Some(conflict) = found {
            if !conflicts.contains(&conflict) {
                conflicts.push(conflict);
            }
        }
    }
    conflicts
}

/// Parse one porcelain v1 line (`XY path`).
fn parse_v1_unmerged(line: &str) -> Option<Conflict> {
    let mut chars = line.char_indices();
    let (_, index) = chars.next()?;
    let (worktree_at, worktree) = chars.next()?;
    let kind = ConflictKind::from_code(index, worktree)?;
    let rest = &line[worktree_at + worktree.len_utf8()..];
    let raw_path = rest.strip_prefix(' ').unwrap_or(rest);
    let path = unquote_path(raw_path);
    if path.is_empty() {
        return None;
    }
    Some(Conflict { path, kind })
}

/// Parse the part of a porcelain v2 unmerged line after `"u "`.
fn parse_v2_unmerged(rest: &str) -> Option<Conflict> {
    // u XY sub m1 m2 m3 mW h1 h2 h3 path - ten fields, the path last.
    let mut fields = rest.splitn(10, ' ');
    let status = fields.next()?;
    let mut status_chars = status.chars();
    let index = status_chars.next()?;
    let worktree = status_chars.next()?;
    let kind = ConflictKind::from_code(index, worktree)?;
    for _ in 0..8 {
        fields.next()?;
    }
    let path = unquote_path(fields.next()?);
    if path.is_empty() {
        return None;
    }
    Some(Conflict { path, kind })
}

/// Decode Git's C-style quoted path, e.g. `"caf\303\251.kt"`.
///
/// The surrounding quotes are removed and `\\ \" \t \n \r \a \b \f \v` plus
/// one-to-three digit octal byte escapes are decoded; the bytes are then read
/// as UTF-8 lossily. Input that is not fully quoted, or whose escapes are
/// truncated, is returned literally (the trailing backslash is kept) instead
/// of being dropped or panicking.
pub fn unquote_path(raw: &str) -> String {
    if raw.len() < 2 || !raw.starts_with('"') || !raw.ends_with('"') {
        return raw.to_string();
    }
    let inner = &raw[1..raw.len() - 1];
    let mut bytes = inner.bytes().peekable();
    let mut out: Vec<u8> = Vec::with_capacity(inner.len());
    while let Some(byte) = bytes.next() {
        if byte != b'\\' {
            out.push(byte);
            continue;
        }
        match bytes.next() {
            None => out.push(b'\\'),
            Some(b'n') => out.push(b'\n'),
            Some(b't') => out.push(b'\t'),
            Some(b'r') => out.push(b'\r'),
            Some(b'a') => out.push(0x07),
            Some(b'b') => out.push(0x08),
            Some(b'f') => out.push(0x0c),
            Some(b'v') => out.push(0x0b),
            Some(b'\\') => out.push(b'\\'),
            Some(b'"') => out.push(b'"'),
            Some(first @ b'0'..=b'7') => {
                let mut value = u32::from(first - b'0');
                for _ in 0..2 {
                    match bytes.peek() {
                        Some(&next) if next.is_ascii_digit() && next < b'8' => {
                            value = value * 8 + u32::from(next - b'0');
                            bytes.next();
                        }
                        _ => break,
                    }
                }
                out.push((value & 0xFF) as u8);
            }
            Some(other) => {
                // Unknown escape: keep both bytes so no information is lost.
                out.push(b'\\');
                out.push(other);
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// One command of a cherry-pick sequencer todo file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TodoStep {
    /// Command as written, e.g. `pick` or `p`.
    pub command: String,
    /// Commit hash the command applies to.
    pub commit: String,
    /// Subject Git wrote after the hash; may be empty.
    pub subject: String,
}

impl TodoStep {
    /// Whether this step is a plain pick (the only command a cherry-pick
    /// sequencer normally writes).
    pub fn is_pick(&self) -> bool {
        self.command == "pick" || self.command == "p"
    }
}

/// Parse a `.git/sequencer/todo` file.
///
/// Each line is `<command> <hash> [subject]`. Blank lines and `#` comments
/// are skipped; a line without a hash is dropped; an unknown command is kept
/// so the caller can decide what to do with it.
pub fn parse_todo(text: &str) -> Vec<TodoStep> {
    text.lines().filter_map(parse_todo_line).collect()
}

fn parse_todo_line(line: &str) -> Option<TodoStep> {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') {
        return None;
    }
    let mut fields = line.splitn(2, char::is_whitespace);
    let command = fields.next()?.to_string();
    let rest = fields.next()?.trim();
    if rest.is_empty() {
        return None;
    }
    let mut rest_fields = rest.splitn(2, char::is_whitespace);
    let commit = rest_fields.next()?.to_string();
    let subject = rest_fields.next().unwrap_or("").trim().to_string();
    Some(TodoStep {
        command,
        commit,
        subject,
    })
}

/// Read the first non-empty line of a state file as a commit hash.
///
/// Accepts 4 to 64 hex characters and returns them lowercased. Anything
/// else (a message, a truncated hash, garbage) returns `None`.
pub fn parse_hash(text: &str) -> Option<String> {
    let line = text.lines().find(|line| !line.trim().is_empty())?.trim();
    if is_hash(line) {
        Some(line.to_ascii_lowercase())
    } else {
        None
    }
}

/// The cherry-pick sequencer as found on disk.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SequencerState {
    /// `.git/CHERRY_PICK_HEAD`: the commit whose changes are in the index.
    pub current: Option<String>,
    /// `.git/sequencer/head`: HEAD before the sequence started (abort target).
    pub head: Option<String>,
    /// `.git/sequencer/todo`: commits not yet attempted.
    pub remaining: Vec<TodoStep>,
    /// Unmerged paths from `git status --porcelain`.
    pub conflicts: Vec<Conflict>,
}

impl SequencerState {
    /// The next UI decision implied by this state.
    pub fn stage(&self) -> Stage {
        if !self.conflicts.is_empty() {
            Stage::Conflicted
        } else if self.current.is_some() {
            Stage::PendingCommit
        } else if !self.remaining.is_empty() {
            Stage::Running
        } else {
            Stage::Idle
        }
    }

    /// One sentence telling the developer what to do next.
    pub fn guidance(&self) -> &'static str {
        self.stage().guidance()
    }

    /// Whether `git cherry-pick --continue` is safe right now.
    pub fn can_continue(&self) -> bool {
        self.current.is_some() && self.conflicts.is_empty()
    }

    /// Whether `git cherry-pick --skip` is available.
    pub fn can_skip(&self) -> bool {
        self.current.is_some()
    }

    /// Whether `git cherry-pick --abort` is available.
    pub fn can_abort(&self) -> bool {
        self.current.is_some() || !self.remaining.is_empty() || !self.conflicts.is_empty()
    }

    /// Unmerged paths, in status order.
    pub fn conflicted_paths(&self) -> Vec<&str> {
        self.conflicts
            .iter()
            .map(|conflict| conflict.path.as_str())
            .collect()
    }

    /// Commits still to process: the one in flight plus the queued ones.
    pub fn pending_count(&self) -> usize {
        usize::from(self.current.is_some()) + self.remaining.len()
    }
}

/// The phase of an in-progress cherry-pick.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    /// No sequencer files and no conflicts.
    Idle,
    /// Commits are queued but none is in flight.
    Running,
    /// The index has unmerged paths.
    Conflicted,
    /// The picked changes are staged and the commit is not written yet.
    PendingCommit,
}

impl Stage {
    /// Short label for a status widget.
    pub fn label(self) -> &'static str {
        match self {
            Stage::Idle => "idle",
            Stage::Running => "running",
            Stage::Conflicted => "conflicts",
            Stage::PendingCommit => "pending commit",
        }
    }

    /// One sentence telling the developer what to do next.
    pub fn guidance(self) -> &'static str {
        match self {
            Stage::Idle => "No cherry-pick is in progress.",
            Stage::Running => {
                "Commits remain in the sequencer; the next pick starts when the current process moves on."
            }
            Stage::Conflicted => {
                "Resolve the listed files, stage them, then continue the cherry-pick."
            }
            Stage::PendingCommit => {
                "The picked changes are staged: continue to commit them, or skip to drop this commit."
            }
        }
    }
}

/// Rebuild [`SequencerState`] from the four inputs the IDE can read.
///
/// `cherry_pick_head` and `head` are the raw file contents (or `None` when
/// the file is absent), `todo` is the raw todo file and `status` is
/// `git status --porcelain` output.
pub fn parse_sequencer(
    cherry_pick_head: Option<&str>,
    todo: &str,
    head: Option<&str>,
    status: &str,
) -> SequencerState {
    SequencerState {
        current: cherry_pick_head.and_then(parse_hash),
        head: head.and_then(parse_hash),
        remaining: parse_todo(todo),
        conflicts: parse_conflicts(status),
    }
}

/// What `git cherry-pick` reported on its output stream.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PickReport {
    /// The commit landed; the hash is present when the summary line has one.
    Committed {
        /// Hash from `[branch hash] subject`, when Git printed it.
        hash: Option<String>,
    },
    /// The pick stopped on a merge conflict.
    Conflict,
    /// The commit became empty (often after a conflict resolution).
    Empty,
    /// There was nothing to commit.
    NothingToCommit,
    /// Output that matches none of the known shapes.
    Unknown,
}

impl PickReport {
    /// Whether the pick did not land.
    pub fn is_failure(&self) -> bool {
        matches!(
            self,
            PickReport::Conflict | PickReport::Empty | PickReport::NothingToCommit
        )
    }

    /// One line describing the outcome.
    pub fn summary(&self) -> &'static str {
        match self {
            PickReport::Committed { .. } => "the commit was applied",
            PickReport::Conflict => "the commit stopped on a conflict",
            PickReport::Empty => "the commit became empty after conflict resolution",
            PickReport::NothingToCommit => "there were no changes to commit",
            PickReport::Unknown => "unrecognized cherry-pick output",
        }
    }
}

/// Classify the stdout/stderr of a `git cherry-pick` run.
///
/// The shapes are checked in this order: empty commit, nothing to commit,
/// conflict, commit summary line, unknown. `--no-commit` runs print nothing
/// on success and therefore classify as [`PickReport::Unknown`].
pub fn classify_output(text: &str) -> PickReport {
    let lower = text.to_ascii_lowercase();
    if lower.contains("cherry-pick is now empty") || lower.contains("previous cherry-pick is empty") {
        return PickReport::Empty;
    }
    if lower.contains("nothing to commit") || lower.contains("no changes added to commit") {
        return PickReport::NothingToCommit;
    }
    if lower.contains("could not apply")
        || text.contains("CONFLICT (")
        || lower.contains("after resolving the conflicts")
    {
        return PickReport::Conflict;
    }
    for line in text.lines() {
        if let Some(hash) = parse_commit_summary(line) {
            return PickReport::Committed { hash };
        }
    }
    PickReport::Unknown
}

/// Read `[branch hash] subject` and return the hash token when present.
fn parse_commit_summary(line: &str) -> Option<Option<String>> {
    let line = line.trim();
    let end = line.strip_prefix('[')?.find(']')?;
    let inside = &line[1..end + 1];
    let hash = inside
        .split_whitespace()
        .find(|token| is_hash_like(token))
        .map(str::to_string);
    Some(hash)
}

/// 4 to 64 hex characters: a full or abbreviated object name.
fn is_hash(text: &str) -> bool {
    (4..=64).contains(&text.len()) && text.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// A hash-like token inside a log or summary line (SHA-1 or SHA-256).
fn is_hash_like(token: &str) -> bool {
    (4..=64).contains(&token.len()) && token.bytes().all(|byte| byte.is_ascii_hexdigit())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strs(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| item.to_string()).collect()
    }

    #[test]
    fn commit_is_merge_when_multiple_parents() {
        assert!(!CommitRef::new("abc1234", "root", 0).is_merge());
        assert!(!CommitRef::new("abc1234", "plain", 1).is_merge());
        assert!(CommitRef::new("abc1234", "merge", 2).is_merge());
        assert!(CommitRef::merge("abc1234", "merge").is_merge());
    }

    #[test]
    fn short_hash_truncates_and_keeps_short() {
        assert_eq!(CommitRef::new("0123456789abcdef", "x", 1).short_hash(), "0123456");
        assert_eq!(CommitRef::new("abc", "x", 1).short_hash(), "abc");
        // Multi-byte text must not be split.
        assert_eq!(CommitRef::new("éééééééé", "x", 1).short_hash(), "ééééééé");
    }

    #[test]
    fn default_options_have_no_args() {
        assert!(PickOptions::default().args().is_empty());
        assert!(PickOptions::new().args().is_empty());
    }

    #[test]
    fn options_render_all_flags_in_order() {
        let options = PickOptions {
            mainline: Some(1),
            no_commit: true,
            record_origin: true,
            signoff: true,
            edit: true,
            keep_redundant: true,
        };
        assert_eq!(
            options.args(),
            strs(&[
                "-m",
                "1",
                "--no-commit",
                "-x",
                "--signoff",
                "--edit",
                "--keep-redundant-commits"
            ])
        );
    }

    #[test]
    fn options_builder_sets_flags() {
        let options = PickOptions::new()
            .with_mainline(2)
            .with_no_commit()
            .with_record_origin()
            .with_signoff()
            .with_edit()
            .with_keep_redundant();
        assert_eq!(options.mainline, Some(2));
        assert!(options.no_commit);
        assert!(options.record_origin);
        assert!(options.signoff);
        assert!(options.edit);
        assert!(options.keep_redundant);
    }

    #[test]
    fn plan_single_commit() {
        let commits = [CommitRef::new("abc1234", "Add the parser", 1)];
        let plan = plan(&commits, &PickOptions::default()).unwrap();
        assert_eq!(plan.len(), 1);
        assert!(!plan.is_empty());
        assert_eq!(plan.commands(), vec![strs(&["cherry-pick", "abc1234"])]);
    }

    #[test]
    fn plan_merge_with_mainline() {
        let commits = [CommitRef::merge("abc1234", "Merge feature")];
        let options = PickOptions::new().with_mainline(2);
        let plan = plan(&commits, &options).unwrap();
        assert_eq!(plan.steps[0].mainline, Some(2));
        assert_eq!(
            plan.commands(),
            vec![strs(&["cherry-pick", "-m", "2", "abc1234"])]
        );
    }

    #[test]
    fn plan_multiple_commits_keeps_order() {
        let commits = [
            CommitRef::new("aaa1111", "first", 1),
            CommitRef::new("bbb2222", "second", 1),
        ];
        let plan = plan(&commits, &PickOptions::default()).unwrap();
        assert_eq!(
            plan.commands(),
            vec![
                strs(&["cherry-pick", "aaa1111"]),
                strs(&["cherry-pick", "bbb2222"])
            ]
        );
    }

    #[test]
    fn plan_preview_chains_commands() {
        let commits = [
            CommitRef::new("aaa1111", "first", 1),
            CommitRef::new("bbb2222", "second", 1),
        ];
        let plan = plan(&commits, &PickOptions::default()).unwrap();
        assert_eq!(plan.preview(), "cherry-pick aaa1111 && cherry-pick bbb2222");
    }

    #[test]
    fn plan_rejects_empty_selection() {
        assert_eq!(
            plan(&[], &PickOptions::default()),
            Err(PickError::NothingSelected)
        );
    }

    #[test]
    fn plan_rejects_merge_without_mainline() {
        let commits = [CommitRef::merge("abc1234", "Merge feature")];
        assert_eq!(
            plan(&commits, &PickOptions::default()),
            Err(PickError::MergeNeedsMainline {
                hash: "abc1234".to_string()
            })
        );
    }

    #[test]
    fn plan_rejects_mainline_on_non_merge() {
        let commits = [CommitRef::new("abc1234", "plain", 1)];
        let options = PickOptions::new().with_mainline(1);
        assert_eq!(
            plan(&commits, &options),
            Err(PickError::MainlineOnNonMerge {
                hash: "abc1234".to_string()
            })
        );
    }

    #[test]
    fn plan_rejects_zero_mainline() {
        let commits = [CommitRef::merge("abc1234", "Merge feature")];
        let options = PickOptions::new().with_mainline(0);
        assert_eq!(plan(&commits, &options), Err(PickError::ZeroMainline));
    }

    #[test]
    fn plan_rejects_invalid_hash() {
        let commits = [CommitRef::new("not-a-hash", "x", 1)];
        assert_eq!(
            plan(&commits, &PickOptions::default()),
            Err(PickError::InvalidHash {
                hash: "not-a-hash".to_string()
            })
        );
    }

    #[test]
    fn pick_error_messages_are_readable() {
        let message = PickError::MergeNeedsMainline {
            hash: "abc1234".to_string(),
        }
        .to_string();
        assert!(message.contains("abc1234"));
        assert!(message.contains("mainline"));
    }

    #[test]
    fn parse_conflicts_understands_all_v1_codes() {
        let status = "\
 M src/edited.kt
UU src/Main.kt
AA src/New.kt
DD src/Gone.kt
AU src/Ours.kt
UA src/Theirs.kt
DU src/DeletedByUs.kt
UD src/DeletedByThem.kt
?? notes.txt
!! build/";
        let conflicts = parse_conflicts(status);
        assert_eq!(conflicts.len(), 7);
        assert_eq!(
            conflicts[0],
            Conflict {
                path: "src/Main.kt".to_string(),
                kind: ConflictKind::BothModified
            }
        );
        assert_eq!(conflicts[1].kind, ConflictKind::BothAdded);
        assert_eq!(conflicts[2].kind, ConflictKind::BothDeleted);
        assert_eq!(conflicts[3].kind, ConflictKind::AddedByUs);
        assert_eq!(conflicts[4].kind, ConflictKind::AddedByThem);
        assert_eq!(conflicts[5].kind, ConflictKind::DeletedByUs);
        assert_eq!(conflicts[6].kind, ConflictKind::DeletedByThem);
    }

    #[test]
    fn parse_conflicts_ignores_non_conflict_status() {
        assert!(parse_conflicts("").is_empty());
        assert!(parse_conflicts("?? untracked\n M modified\nR  old -> new\n").is_empty());
        // A bare code without a path is not a conflict entry.
        assert!(parse_conflicts("UU\n").is_empty());
    }

    #[test]
    fn parse_conflicts_keeps_spaces_in_v1_paths() {
        let conflicts = parse_conflicts("UU src/my file.kt\n");
        assert_eq!(conflicts.len(), 1);
        assert_eq!(conflicts[0].path, "src/my file.kt");
    }

    #[test]
    fn parse_conflicts_understands_v2_lines() {
        let status = "\
1 .M N... 100644 100644 100644 abc1234 def5678 src/edited.kt
u UU N... 100644 100644 100644 100644 abc1234 def5678 0123456 src/Main.kt
u AA N... 100644 100644 100644 100644 abc1234 def5678 0123456 \"src/with space.kt\"
? notes.txt";
        let conflicts = parse_conflicts(status);
        assert_eq!(conflicts.len(), 2);
        assert_eq!(conflicts[0].path, "src/Main.kt");
        assert_eq!(conflicts[0].kind, ConflictKind::BothModified);
        assert_eq!(conflicts[1].path, "src/with space.kt");
        assert_eq!(conflicts[1].kind, ConflictKind::BothAdded);
    }

    #[test]
    fn parse_conflicts_dedupes_repeated_entries() {
        let status = "\
UU src/Main.kt
u UU N... 100644 100644 100644 100644 abc1234 def5678 0123456 src/Main.kt";
        assert_eq!(parse_conflicts(status).len(), 1);
    }

    #[test]
    fn unquote_plain_path() {
        assert_eq!(unquote_path("src/my file.kt"), "src/my file.kt");
        assert_eq!(unquote_path(""), "");
        assert_eq!(unquote_path("\""), "\"");
    }

    #[test]
    fn unquote_decodes_simple_escapes() {
        assert_eq!(unquote_path(r#""a\tb\\c\"d""#), "a\tb\\c\"d");
    }

    #[test]
    fn unquote_decodes_octal_utf8() {
        assert_eq!(unquote_path(r#""src/caf\303\251.kt""#), "src/café.kt");
    }

    #[test]
    fn unquote_keeps_unterminated_quote() {
        assert_eq!(unquote_path("\"unterminated"), "\"unterminated");
    }

    #[test]
    fn unquote_truncated_escapes_never_panic() {
        assert_eq!(unquote_path(r#""a\3""#), "a\u{3}");
        assert_eq!(unquote_path(r#""a\""#), "a\\");
    }

    #[test]
    fn conflict_kind_round_trips_its_code() {
        for code in ["UU", "AA", "DD", "AU", "UA", "DU", "UD"] {
            let mut chars = code.chars();
            let kind = ConflictKind::from_code(chars.next().unwrap(), chars.next().unwrap())
                .expect("known conflict code");
            assert_eq!(kind.code(), code);
            assert!(!kind.label().is_empty());
            assert!(!kind.resolution_hint().is_empty());
        }
        assert_eq!(ConflictKind::from_code('M', ' '), None);
    }

    #[test]
    fn parse_hash_accepts_hex_and_rejects_junk() {
        assert_eq!(parse_hash("DEADBEEF\n"), Some("deadbeef".to_string()));
        assert_eq!(parse_hash("  abc123  \nmore"), Some("abc123".to_string()));
        assert_eq!(parse_hash("xyzzy"), None);
        assert_eq!(parse_hash("abc"), None);
        assert_eq!(parse_hash(""), None);
        assert_eq!(parse_hash(&"a".repeat(65)), None);
    }

    #[test]
    fn parse_todo_reads_a_real_sequencer_file() {
        let todo = "pick 332e2b1 Add the parser\npick 9a1c0d2 Fix a typo\n\n# This is the todo list of a cherry-pick sequence\n";
        let steps = parse_todo(todo);
        assert_eq!(steps.len(), 2);
        assert_eq!(steps[0].command, "pick");
        assert_eq!(steps[0].commit, "332e2b1");
        assert_eq!(steps[0].subject, "Add the parser");
        assert!(steps[0].is_pick());
        assert_eq!(steps[1].subject, "Fix a typo");
    }

    #[test]
    fn parse_todo_skips_blank_comments_and_bare_commands() {
        let todo = "pick\npick \n# pick abc nope\nnoop\npick abc\np def456 subject with  spaces\n";
        let steps = parse_todo(todo);
        assert_eq!(steps.len(), 2);
        assert_eq!(steps[0].commit, "abc");
        assert_eq!(steps[0].subject, "");
        assert_eq!(steps[1].command, "p");
        assert_eq!(steps[1].subject, "subject with  spaces");
        assert!(steps[1].is_pick());
    }

    #[test]
    fn crlf_is_accepted_everywhere() {
        let todo = "pick abc1234 one\r\npick def5678 two\r\n";
        assert_eq!(parse_todo(todo).len(), 2);
        let status = "UU src/Main.kt\r\nAA src/New.kt\r\n";
        assert_eq!(parse_conflicts(status).len(), 2);
        assert_eq!(parse_hash("abcdef12\r\n"), Some("abcdef12".to_string()));
        assert_eq!(
            classify_output("[main abc1234] msg\r\n"),
            PickReport::Committed {
                hash: Some("abc1234".to_string())
            }
        );
    }

    #[test]
    fn parse_sequencer_integrates_all_inputs() {
        let current = "0123456789abcdef0123456789abcdef01234567";
        let state = parse_sequencer(
            Some(current),
            "pick 89abcdef0 second\npick 0123456 third\n",
            Some("fedcba9876543210fedcba9876543210fedcba98"),
            "UU src/Main.kt\n",
        );
        assert_eq!(state.current.as_deref(), Some(current));
        assert_eq!(
            state.head.as_deref(),
            Some("fedcba9876543210fedcba9876543210fedcba98")
        );
        assert_eq!(state.remaining.len(), 2);
        assert_eq!(state.conflicts.len(), 1);
        assert_eq!(state.conflicted_paths(), vec!["src/Main.kt"]);
        assert_eq!(state.pending_count(), 3);
        assert_eq!(state.stage(), Stage::Conflicted);
        assert!(!state.can_continue());
        assert!(state.can_skip());
        assert!(state.can_abort());
    }

    #[test]
    fn stage_is_idle_without_state() {
        let state = parse_sequencer(None, "", None, "");
        assert_eq!(state.stage(), Stage::Idle);
        assert_eq!(state.stage().label(), "idle");
        assert_eq!(state.guidance(), "No cherry-pick is in progress.");
        assert!(!state.can_continue());
        assert!(!state.can_skip());
        assert!(!state.can_abort());
    }

    #[test]
    fn stage_is_running_with_remaining_picks() {
        let state = parse_sequencer(None, "pick abc1234 next\n", None, "");
        assert_eq!(state.stage(), Stage::Running);
        assert!(state.guidance().contains("sequencer"));
        assert!(!state.can_continue());
        assert!(!state.can_skip());
        assert!(state.can_abort());
    }

    #[test]
    fn stage_is_pending_commit_after_conflicts_resolved() {
        let state = parse_sequencer(Some("deadbeef"), "", None, "");
        assert_eq!(state.stage(), Stage::PendingCommit);
        assert!(state.guidance().contains("continue"));
        assert!(state.can_continue());
        assert!(state.can_skip());
        assert!(state.can_abort());
    }

    #[test]
    fn classify_committed_summary_line() {
        assert_eq!(
            classify_output("[detached HEAD 1a2b3c4] Fix the parser"),
            PickReport::Committed {
                hash: Some("1a2b3c4".to_string())
            }
        );
        assert_eq!(
            classify_output("[main (root-commit) abcdef1] initial"),
            PickReport::Committed {
                hash: Some("abcdef1".to_string())
            }
        );
    }

    #[test]
    fn classify_commit_summary_without_hash() {
        let report = classify_output("[main] wip");
        assert_eq!(report, PickReport::Committed { hash: None });
        assert!(!report.is_failure());
        assert_eq!(report.summary(), "the commit was applied");
    }

    #[test]
    fn classify_conflict_output() {
        let output = "\
error: could not apply 332e2b1... Add the parser
hint: After resolving the conflicts, mark the corrected paths
hint: with 'git add <paths>' or 'git rm <paths>'";
        let report = classify_output(output);
        assert_eq!(report, PickReport::Conflict);
        assert!(report.is_failure());
        assert_eq!(report.summary(), "the commit stopped on a conflict");
    }

    #[test]
    fn classify_empty_and_nothing_to_commit() {
        assert_eq!(
            classify_output(
                "The previous cherry-pick is now empty, possibly due to conflict resolution."
            ),
            PickReport::Empty
        );
        assert_eq!(
            classify_output("nothing to commit, working tree clean"),
            PickReport::NothingToCommit
        );
    }

    #[test]
    fn classify_unknown_output() {
        assert_eq!(classify_output(""), PickReport::Unknown);
        assert_eq!(classify_output("fatal: bad revision 'xyz'"), PickReport::Unknown);
        assert!(!classify_output("").is_failure());
    }

    #[test]
    fn all_parsers_survive_garbage() {
        let garbage = [
            "",
            "\u{0}\u{1}\u{2}",
            "UU",
            "UU ",
            "u ",
            "u UU",
            "\"",
            "\"\\",
            "\"\\9",
            "pick",
            "pick ",
            "#",
            "\r\n\r\n",
            "😀😀😀",
            "1 .M N... 100644",
            "u UU N...",
        ];
        for sample in garbage {
            let _ = parse_conflicts(sample);
            let _ = parse_todo(sample);
            let _ = parse_hash(sample);
            let _ = unquote_path(sample);
            let _ = classify_output(sample);
            let _ = parse_sequencer(Some(sample), sample, Some(sample), sample);
        }
    }
}
