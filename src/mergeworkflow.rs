//! Branch merge workflow: plan a merge, read its console output back and
//! track the conflict state (catalog RS-666).
//!
//! Merging is the one Git operation an IDE cannot reduce to a single button:
//! the user picks a branch, Git may fast-forward, create a merge commit, stop
//! with conflicts or refuse outright, and the IDE has to say which happened
//! and how to continue. This module is the pure model behind that surface. It
//! runs no process, touches no file and has no UI dependency.
//!
//! # Console format
//!
//! [`parse_report`] reads what `git merge` prints. A fast-forward looks like:
//!
//! ```text
//! Updating 1a2b3c4..9f8e7d6
//! Fast-forward
//!  app/src/Main.kt | 2 +-
//!  1 file changed, 1 insertion(+), 1 deletion(-)
//! ```
//!
//! A clean merge with a merge commit prints
//! `Merge made by the 'ort' strategy.` (`recursive` on older Git).
//! `--no-commit` stops with
//! `Automatic merge went well; stopped before committing as requested`, and
//! `--squash` adds `Squash commit -- not updating HEAD`. A conflicted merge
//! mixes auto-merged paths with conflict lines:
//!
//! ```text
//! Auto-merging app/src/Main.kt
//! CONFLICT (content): Merge conflict in app/src/Main.kt
//! Automatic merge failed; fix conflicts and then commit the result.
//! ```
//!
//! Every line is optional, so the parser keys on prefixes and ignores
//! everything else. Malformed or truncated input yields an empty or partial
//! [`MergeReport`], never a panic.
//!
//! # Conflict list
//!
//! After a conflicted merge the unmerged paths come from two places:
//! `git status --porcelain=v1` (two-letter codes such as `UU`, `AA`, `DU`,
//! handled by [`parse_status_conflicts`]) and `git ls-files -u` (one row per
//! index stage: 1 base, 2 ours, 3 theirs, handled by [`parse_unmerged`]).
//!
//! # Command planning
//!
//! [`merge_argv`] validates the branch name and turns [`MergeOptions`] into an
//! argument vector, so no caller ever quotes a branch or message into a shell
//! string. [`abort_argv`], [`continue_argv`] and [`checkout_argv`] cover the
//! follow-up actions of a stopped merge.

use std::fmt;

/// Characters of a commit hash shown in compact UI.
const SHORT_HASH_LEN: usize = 7;

/// How a `git merge` run ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MergeOutcome {
    /// `Already up to date.` - nothing to do.
    AlreadyUpToDate,
    /// `Updating a..b` plus `Fast-forward` - the branch tip simply moved.
    FastForward,
    /// `Merge made by the '<strategy>' strategy.` - a merge commit exists.
    Merged,
    /// The result is merged but not committed (`--no-commit`).
    Stopped,
    /// `--squash`: staged changes, no commit, `HEAD` unchanged.
    Squashed,
    /// Stopped with unmerged paths that need resolution.
    Conflicted,
    /// Git refused, or the strategy failed, before a usable result existed.
    Failed,
    /// Nothing in the text was recognized.
    Unknown,
}

impl MergeOutcome {
    /// Short human-readable label for status bars.
    pub fn label(self) -> &'static str {
        match self {
            MergeOutcome::AlreadyUpToDate => "already up to date",
            MergeOutcome::FastForward => "fast-forward",
            MergeOutcome::Merged => "merge commit created",
            MergeOutcome::Stopped => "merged, not committed",
            MergeOutcome::Squashed => "squashed, not committed",
            MergeOutcome::Conflicted => "conflicts",
            MergeOutcome::Failed => "failed",
            MergeOutcome::Unknown => "unknown",
        }
    }
}

/// What kind of disagreement Git reported for one path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConflictKind {
    /// Both sides edited the same lines (`UU`, `CONFLICT (content)`).
    Content,
    /// Both sides added the same file (`AA`, `CONFLICT (add/add)`).
    AddAdd,
    /// One side modified, the other deleted (`DU`, `UD`).
    ModifyDelete,
    /// A rename clashed with another rename or a delete.
    Rename,
    /// A file on one side is a directory on the other.
    Directory,
    /// Both sides deleted the path (`DD`).
    BothDeleted,
    /// Any unmerged code not covered above (`AU`, `UA`, unknown labels).
    Other,
}

impl ConflictKind {
    /// Label used in menus and counts.
    pub fn label(self) -> &'static str {
        match self {
            ConflictKind::Content => "content",
            ConflictKind::AddAdd => "add/add",
            ConflictKind::ModifyDelete => "modify/delete",
            ConflictKind::Rename => "rename",
            ConflictKind::Directory => "file/directory",
            ConflictKind::BothDeleted => "both deleted",
            ConflictKind::Other => "other",
        }
    }

    /// Map the parenthesized label of a `CONFLICT (...)` line.
    pub fn from_merge_label(label: &str) -> Self {
        match label {
            "content" => ConflictKind::Content,
            "add/add" => ConflictKind::AddAdd,
            "modify/delete" => ConflictKind::ModifyDelete,
            "rename/delete" | "rename/rename" | "rename/add" => ConflictKind::Rename,
            "file/directory" | "directory/file" => ConflictKind::Directory,
            "delete/delete" => ConflictKind::BothDeleted,
            _ => ConflictKind::Other,
        }
    }

    /// Map the two porcelain status letters, `None` when the entry is merged.
    ///
    /// Only the seven unmerged combinations are accepted: `DD`, `AU`, `UD`,
    /// `UA`, `DU`, `AA` and `UU`.
    pub fn from_status(x: char, y: char) -> Option<Self> {
        match (x, y) {
            ('U', 'U') => Some(ConflictKind::Content),
            ('A', 'A') => Some(ConflictKind::AddAdd),
            ('D', 'U') | ('U', 'D') => Some(ConflictKind::ModifyDelete),
            ('D', 'D') => Some(ConflictKind::BothDeleted),
            ('R', 'U') | ('U', 'R') | ('R', 'D') | ('D', 'R') => Some(ConflictKind::Rename),
            ('A', 'U') | ('U', 'A') => Some(ConflictKind::Other),
            _ => None,
        }
    }
}

/// One unmerged path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Conflict {
    pub path: String,
    pub kind: ConflictKind,
}

impl Conflict {
    /// Build a conflict from its path and kind.
    pub fn new(path: impl Into<String>, kind: ConflictKind) -> Self {
        Conflict {
            path: path.into(),
            kind,
        }
    }
}

/// Everything one `git merge` run said, plus its verdict.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MergeReport {
    pub outcome: MergeOutcome,
    /// Tip before the merge, from `Updating <old>..<new>`.
    pub old_head: Option<String>,
    /// Tip after the merge, from `Updating <old>..<new>`.
    pub new_head: Option<String>,
    /// Merge strategy named in `Merge made by the '<strategy>' strategy.`
    pub strategy: Option<String>,
    /// Paths Git could not merge, in first-seen order and without duplicates.
    pub conflicts: Vec<Conflict>,
    /// Paths Git merged automatically (`Auto-merging <path>`).
    pub auto_merged: Vec<String>,
    /// `error:`, `fatal:` and `merge:` lines, kept verbatim.
    pub errors: Vec<String>,
}

impl Default for MergeReport {
    fn default() -> Self {
        MergeReport::new()
    }
}

impl MergeReport {
    /// An empty report with [`MergeOutcome::Unknown`].
    pub fn new() -> Self {
        MergeReport {
            outcome: MergeOutcome::Unknown,
            old_head: None,
            new_head: None,
            strategy: None,
            conflicts: Vec::new(),
            auto_merged: Vec::new(),
            errors: Vec::new(),
        }
    }

    /// Whether any unmerged path was reported.
    pub fn has_conflicts(&self) -> bool {
        !self.conflicts.is_empty()
    }

    /// Conflicted paths in report order.
    pub fn conflict_paths(&self) -> Vec<&str> {
        self.conflicts
            .iter()
            .map(|conflict| conflict.path.as_str())
            .collect()
    }

    /// One-line summary for the notification area.
    pub fn summary(&self) -> String {
        match self.outcome {
            MergeOutcome::AlreadyUpToDate => "already up to date".to_string(),
            MergeOutcome::FastForward => match (&self.old_head, &self.new_head) {
                (Some(old), Some(new)) => format!("fast-forward {old}..{new}"),
                (None, Some(new)) => format!("fast-forward to {new}"),
                _ => "fast-forward".to_string(),
            },
            MergeOutcome::Merged => match &self.strategy {
                Some(strategy) => format!("merge commit created ({strategy})"),
                None => "merge commit created".to_string(),
            },
            MergeOutcome::Stopped => "merged, waiting for a commit".to_string(),
            MergeOutcome::Squashed => "squashed, waiting for a commit".to_string(),
            MergeOutcome::Conflicted => {
                format!("{} conflict(s) to resolve", self.conflicts.len())
            }
            MergeOutcome::Failed => match self.errors.first() {
                Some(error) => format!("merge failed: {error}"),
                None => "merge failed".to_string(),
            },
            MergeOutcome::Unknown => "no merge result recognized".to_string(),
        }
    }
}

/// Parse the console output of `git merge`.
///
/// Recognized prefixes:
///
/// - `Already up to date.` / `Already up-to-date.`
/// - `Updating <old>..<new>`
/// - `Fast-forward`
/// - `Merge made by the '<strategy>' strategy.`
/// - `Squash commit -- not updating HEAD`
/// - `Automatic merge went well; stopped before committing as requested`
/// - `Automatic merge failed; ...`
/// - `CONFLICT (<label>): ...`
/// - `Auto-merging <path>`
/// - `error: ...`, `fatal: ...`, `merge: ...`
///
/// Unknown lines are ignored, so statistics, progress output and localized
/// noise do not disturb the verdict. Conflicted paths win over a later
/// `Failed`, and an explicit squash/stop wins over a clean-merge marker.
pub fn parse_report(text: &str) -> MergeReport {
    let mut report = MergeReport::new();
    let mut up_to_date = false;
    let mut fast_forward = false;
    let mut merged = false;
    let mut stopped = false;
    let mut squashed = false;
    let mut merge_failed = false;

    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }

        if line == "Already up to date." || line == "Already up-to-date." {
            up_to_date = true;
            continue;
        }
        if line == "Fast-forward" {
            fast_forward = true;
            continue;
        }
        if let Some(rest) = line.strip_prefix("Updating ") {
            record_update(&mut report, rest);
            continue;
        }
        if let Some(strategy) = strategy_from(line) {
            report.strategy = Some(strategy);
            merged = true;
            continue;
        }
        if line.starts_with("Squash commit") {
            squashed = true;
            continue;
        }
        if line.starts_with("Automatic merge went well") {
            stopped = true;
            continue;
        }
        if line.starts_with("Automatic merge failed") {
            merge_failed = true;
            continue;
        }
        if line.starts_with("Merge with strategy") && line.ends_with("failed.") {
            merge_failed = true;
            continue;
        }
        if let Some(conflict) = parse_conflict_line(line) {
            if !report.conflicts.contains(&conflict) {
                report.conflicts.push(conflict);
            }
            continue;
        }
        if let Some(rest) = line.strip_prefix("Auto-merging ") {
            let path = unquote(rest);
            if !path.is_empty() && !report.auto_merged.contains(&path) {
                report.auto_merged.push(path);
            }
            continue;
        }
        if is_error_line(line) {
            report.errors.push(line.to_string());
        }
    }

    report.outcome = if !report.conflicts.is_empty() {
        MergeOutcome::Conflicted
    } else if merge_failed || !report.errors.is_empty() {
        MergeOutcome::Failed
    } else if squashed {
        MergeOutcome::Squashed
    } else if stopped {
        MergeOutcome::Stopped
    } else if merged {
        MergeOutcome::Merged
    } else if fast_forward {
        MergeOutcome::FastForward
    } else if up_to_date {
        MergeOutcome::AlreadyUpToDate
    } else {
        MergeOutcome::Unknown
    };
    report
}

/// `Updating <old>..<new>` (or the forced `<old>...<new>` form).
fn record_update(report: &mut MergeReport, rest: &str) {
    let rest = rest.trim();
    if rest.is_empty() {
        return;
    }
    match rest.split_once("..") {
        Some((old, new)) => {
            report.old_head = Some(old.trim().to_string());
            report.new_head = Some(new.trim_start_matches('.').trim().to_string());
        }
        None => report.new_head = Some(rest.to_string()),
    }
}

/// Extract the strategy from `Merge made by the 'ort' strategy.`
fn strategy_from(line: &str) -> Option<String> {
    let rest = line.strip_prefix("Merge made by the '")?;
    let end = rest.find('\'')?;
    Some(rest[..end].to_string())
}

fn is_error_line(line: &str) -> bool {
    line.starts_with("error:")
        || line.starts_with("fatal:")
        || line.starts_with("merge:")
        || line.starts_with("warning: Cannot merge binary files")
}

/// Parse one `CONFLICT (<label>): ...` line.
///
/// Returns `None` for any other line, including a truncated conflict line
/// without the `):` separator.
pub fn parse_conflict_line(line: &str) -> Option<Conflict> {
    let line = line.trim();
    let rest = line.strip_prefix("CONFLICT (")?;
    let (label, rest) = rest.split_once("): ")?;
    let kind = ConflictKind::from_merge_label(label);
    let path = conflict_path(rest)?;
    Some(Conflict::new(path, kind))
}

/// Pull the path out of the text after `CONFLICT (<label>): `.
///
/// Git uses several sentence shapes:
///
/// - `Merge conflict in <path>`
/// - `<path> deleted in HEAD and modified in <branch>. Version ...`
/// - `<old> renamed to <new> in <branch>, but deleted in HEAD.`
/// - `There is a directory with the same name as <path>. Renaming ...`
fn conflict_path(rest: &str) -> Option<String> {
    let rest = rest.trim();
    let raw = if let Some(after) = rest.strip_prefix("Merge conflict in ") {
        after
    } else if rest.contains(" renamed to ") {
        rest.split(" renamed to ").next().unwrap_or(rest)
    } else if let Some(after) = rest.split_once("same name as ").map(|(_, tail)| tail) {
        directory_path(after)
    } else if let Some((before, _)) = rest.split_once(" deleted in ") {
        before
    } else if let Some((before, _)) = rest.split_once(" modified in ") {
        before
    } else if let Some((before, _)) = rest.split_once(" added in ") {
        before
    } else {
        rest.split_whitespace().next().unwrap_or("")
    };
    let path = unquote(raw.trim());
    if path.is_empty() {
        None
    } else {
        Some(path)
    }
}

/// Cut `src/app. Renaming src/app to ...` down to `src/app`.
fn directory_path(after: &str) -> &str {
    let after = after.trim();
    match after.find(". Renaming ") {
        Some(index) => &after[..index],
        None => after.trim_end_matches('.'),
    }
}

/// Parse `git status --porcelain=v1` lines into unmerged paths.
///
/// Merged and untracked entries (` M`, `??`, ...) are skipped, as are
/// truncated lines. Quoted paths are unquoted.
pub fn parse_status_conflicts(text: &str) -> Vec<Conflict> {
    text.lines().filter_map(parse_status_line).collect()
}

fn parse_status_line(line: &str) -> Option<Conflict> {
    let bytes = line.as_bytes();
    // "XY <path>": two status letters, one space, then the path.
    if bytes.len() < 4 || bytes[2] != b' ' {
        return None;
    }
    let x = bytes[0] as char;
    let y = bytes[1] as char;
    let kind = ConflictKind::from_status(x, y)?;
    let path = unquote(&line[3..]);
    if path.is_empty() {
        return None;
    }
    Some(Conflict::new(path, kind))
}

/// One path with its unmerged index stages.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnmergedFile {
    pub path: String,
    /// Stage 1 object id (common ancestor), when the index still has it.
    pub base: Option<String>,
    /// Stage 2 object id (ours).
    pub ours: Option<String>,
    /// Stage 3 object id (theirs).
    pub theirs: Option<String>,
}

/// Parse `git ls-files -u` into one entry per path.
///
/// Each line is `<mode> <object> <stage>\t<path>` with stage 1 base,
/// 2 ours and 3 theirs. Rows with a bad stage or missing fields are skipped;
/// paths keep their order of first appearance.
pub fn parse_unmerged(text: &str) -> Vec<UnmergedFile> {
    let mut files: Vec<UnmergedFile> = Vec::new();
    for line in text.lines() {
        // The path may contain spaces, so split the fixed part at the tab.
        let Some((meta, path)) = line.split_once('\t') else {
            continue;
        };
        let path = unquote(path);
        if path.is_empty() {
            continue;
        }
        let mut parts = meta.split_whitespace();
        let Some(_mode) = parts.next() else {
            continue;
        };
        let Some(object) = parts.next() else {
            continue;
        };
        let Some(stage) = parts.next().and_then(|stage| stage.parse::<u8>().ok()) else {
            continue;
        };
        if !(1..=3).contains(&stage) || !is_hash(object) {
            continue;
        }

        let index = match files.iter().position(|file| file.path == path) {
            Some(index) => index,
            None => {
                files.push(UnmergedFile {
                    path: path.clone(),
                    base: None,
                    ours: None,
                    theirs: None,
                });
                files.len() - 1
            }
        };
        let file = &mut files[index];
        let slot = match stage {
            1 => &mut file.base,
            2 => &mut file.ours,
            _ => &mut file.theirs,
        };
        *slot = Some(object.to_string());
    }
    files
}

/// Which side of a conflict to keep.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MergeSide {
    /// The checked-out branch (`--ours`).
    Ours,
    /// The branch being merged in (`--theirs`).
    Theirs,
}

impl MergeSide {
    /// Git checkout flag for this side.
    pub fn flag(self) -> &'static str {
        match self {
            MergeSide::Ours => "--ours",
            MergeSide::Theirs => "--theirs",
        }
    }

    /// Short label for menus.
    pub fn label(self) -> &'static str {
        match self {
            MergeSide::Ours => "ours",
            MergeSide::Theirs => "theirs",
        }
    }
}

/// Options for a merge invocation.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MergeOptions {
    /// Always create a merge commit (`--no-ff`).
    pub no_ff: bool,
    /// Refuse anything but a fast-forward (`--ff-only`).
    pub ff_only: bool,
    /// Stage the result without committing (`--squash`).
    pub squash: bool,
    /// Merge but leave the commit to the user (`--no-commit`).
    pub no_commit: bool,
    /// Commit message for the merge commit (`-m`).
    pub message: Option<String>,
}

/// Why a merge command could not be built.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MergeError {
    /// No branch was selected.
    EmptyBranch,
    /// The branch name breaks Git's ref rules.
    InvalidBranch(String),
    /// Two options cannot be combined.
    ConflictingOptions(&'static str),
    /// `-m` was given an empty message.
    EmptyMessage,
    /// A path argument was empty.
    EmptyPath,
}

impl fmt::Display for MergeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MergeError::EmptyBranch => f.write_str("branch name is empty"),
            MergeError::InvalidBranch(reason) => write!(f, "invalid branch name: {reason}"),
            MergeError::ConflictingOptions(what) => write!(f, "conflicting merge options: {what}"),
            MergeError::EmptyMessage => f.write_str("merge message is empty"),
            MergeError::EmptyPath => f.write_str("path is empty"),
        }
    }
}

impl std::error::Error for MergeError {}

/// Check a branch name against Git's ref rules.
///
/// Rejects empty names, a leading `-` (which would read as an option), control
/// characters, space, `~ ^ : ? * [ \`, `..`, `@{`, a lone `@`, a trailing `.`,
/// empty path components and components that start with `.` or end in
/// `.lock`. `HEAD` and remote-tracking names such as `origin/main` are valid.
pub fn validate_branch(name: &str) -> Result<(), MergeError> {
    if name.is_empty() {
        return Err(MergeError::EmptyBranch);
    }
    if name.starts_with('-') {
        return Err(MergeError::InvalidBranch(
            "must not start with '-'".to_string(),
        ));
    }
    if name == "@" {
        return Err(MergeError::InvalidBranch("must not be '@'".to_string()));
    }
    for ch in name.chars() {
        if ch.is_control() || matches!(ch, ' ' | '~' | '^' | ':' | '?' | '*' | '[' | '\\') {
            return Err(MergeError::InvalidBranch(format!(
                "contains forbidden character {ch:?}"
            )));
        }
    }
    if name.contains("..") {
        return Err(MergeError::InvalidBranch("must not contain '..'".to_string()));
    }
    if name.contains("@{") {
        return Err(MergeError::InvalidBranch("must not contain '@{'".to_string()));
    }
    if name.ends_with('.') {
        return Err(MergeError::InvalidBranch("must not end with '.'".to_string()));
    }
    for part in name.split('/') {
        if part.is_empty() {
            return Err(MergeError::InvalidBranch(
                "has an empty path component".to_string(),
            ));
        }
        if part.starts_with('.') {
            return Err(MergeError::InvalidBranch(
                "component must not start with '.'".to_string(),
            ));
        }
        if part.ends_with(".lock") {
            return Err(MergeError::InvalidBranch(
                "component must not end with '.lock'".to_string(),
            ));
        }
    }
    Ok(())
}

/// Build `git merge` arguments for `branch`.
///
/// Flags are emitted in a fixed order (`--no-ff`, `--ff-only`, `--squash`,
/// `--no-commit`, `-m <message>`), then the branch. `--no-ff` together with
/// `--ff-only` is rejected, as is an empty message.
pub fn merge_argv(branch: &str, options: &MergeOptions) -> Result<Vec<String>, MergeError> {
    validate_branch(branch)?;
    if options.no_ff && options.ff_only {
        return Err(MergeError::ConflictingOptions("--no-ff and --ff-only"));
    }
    if let Some(message) = &options.message {
        if message.trim().is_empty() {
            return Err(MergeError::EmptyMessage);
        }
    }

    let mut argv = vec!["git".to_string(), "merge".to_string()];
    if options.no_ff {
        argv.push("--no-ff".to_string());
    }
    if options.ff_only {
        argv.push("--ff-only".to_string());
    }
    if options.squash {
        argv.push("--squash".to_string());
    }
    if options.no_commit {
        argv.push("--no-commit".to_string());
    }
    if let Some(message) = &options.message {
        argv.push("-m".to_string());
        argv.push(message.clone());
    }
    argv.push(branch.to_string());
    Ok(argv)
}

/// `git merge --abort`, the way out of a conflicted merge.
pub fn abort_argv() -> Vec<String> {
    command(&["merge", "--abort"])
}

/// `git merge --continue`, after every conflict is resolved.
pub fn continue_argv() -> Vec<String> {
    command(&["merge", "--continue"])
}

fn command(rest: &[&str]) -> Vec<String> {
    let mut argv = vec!["git".to_string()];
    argv.extend(rest.iter().map(|part| part.to_string()));
    argv
}

/// `git checkout --ours|--theirs -- <path>` for one conflicted file.
///
/// Returns [`MergeError::EmptyPath`] when `path` is blank.
pub fn checkout_argv(side: MergeSide, path: &str) -> Result<Vec<String>, MergeError> {
    if path.trim().is_empty() {
        return Err(MergeError::EmptyPath);
    }
    Ok(vec![
        "git".to_string(),
        "checkout".to_string(),
        side.flag().to_string(),
        "--".to_string(),
        path.to_string(),
    ])
}

/// Parents listed in `.git/MERGE_HEAD` (one object id per line).
///
/// Non-hash lines are skipped and repeats are dropped.
pub fn parse_merge_head(text: &str) -> Vec<String> {
    let mut parents: Vec<String> = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if !is_hash(line) {
            continue;
        }
        if !parents.iter().any(|known| known == line) {
            parents.push(line.to_string());
        }
    }
    parents
}

/// First meaningful line of `.git/MERGE_MODE` (for example `no-ff`).
pub fn parse_merge_mode(text: &str) -> Option<String> {
    text.lines()
        .map(str::trim)
        .find(|line| !line.is_empty() && !line.starts_with('#'))
        .map(str::to_string)
}

/// The prepared commit message from `.git/MERGE_MSG`.
///
/// Comment lines (`# ...`, which Git appends for the conflict list) are
/// removed and the remaining text is trimmed. `None` when nothing is left.
pub fn merge_message(text: &str) -> Option<String> {
    let kept: Vec<&str> = text
        .lines()
        .filter(|line| !line.trim_start().starts_with('#'))
        .map(|line| line.trim_end())
        .collect();
    let joined = kept.join("\n");
    let trimmed = joined.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

/// Parent hashes from `git log -1 --pretty=%P` or a `Merge:` header.
///
/// A line is read when it is a `Merge:` header or consists only of hashes;
/// the `commit <hash>` header line is therefore ignored. Repeats are dropped.
pub fn parse_parents(text: &str) -> Vec<String> {
    let mut parents: Vec<String> = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        let tokens: Vec<&str> = match line.strip_prefix("Merge:") {
            Some(rest) => rest.split_whitespace().collect(),
            None => {
                let tokens: Vec<&str> = line.split_whitespace().collect();
                if tokens.is_empty() || !tokens.iter().all(|token| is_hash(token)) {
                    continue;
                }
                tokens
            }
        };
        for token in tokens {
            if is_hash(token) && !parents.iter().any(|known| known == token) {
                parents.push(token.to_string());
            }
        }
    }
    parents
}

/// A commit is a merge when it has at least two parents.
pub fn is_merge_commit(parents: &[String]) -> bool {
    parents.len() >= 2
}

/// First seven characters of a hash, or the whole hash when shorter.
pub fn short_hash(hash: &str) -> &str {
    let hash = hash.trim();
    match hash.char_indices().nth(SHORT_HASH_LEN) {
        Some((index, _)) => &hash[..index],
        None => hash,
    }
}

/// An object id: 4 to 64 hexadecimal characters.
fn is_hash(token: &str) -> bool {
    (4..=64).contains(&token.len()) && token.chars().all(|ch| ch.is_ascii_hexdigit())
}

/// Undo Git's C-style path quoting.
///
/// Git wraps paths with special characters in double quotes and escapes
/// `\t`, `\n`, `\r`, `\"` and `\\`. Unknown escapes (including octal byte
/// escapes) are kept verbatim rather than guessed, and an unterminated quote
/// is accepted up to the end of the input.
fn unquote(text: &str) -> String {
    let text = text.trim();
    if !text.starts_with('"') {
        return text.to_string();
    }
    let inner = match text.rfind('"') {
        Some(end) if end > 0 => &text[1..end],
        _ => &text[1..],
    };
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r') => out.push('\r'),
            Some('"') => out.push('"'),
            Some('\\') => out.push('\\'),
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => break,
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const FAST_FORWARD: &str = "\
Updating 1a2b3c4..9f8e7d6
Fast-forward
 app/src/Main.kt | 2 +-
 1 file changed, 1 insertion(+), 1 deletion(-)
";

    const CLEAN_MERGE: &str = "\
Merge made by the 'ort' strategy.
 app/src/Main.kt | 1 +
 1 file changed, 1 insertion(+)
";

    const CONFLICTED: &str = "\
Auto-merging app/src/Main.kt
CONFLICT (content): Merge conflict in app/src/Main.kt
Auto-merging app/build.gradle.kts
CONFLICT (modify/delete): docs/readme.md deleted in HEAD and modified in feature. Version feature of docs/readme.md left in tree.
CONFLICT (rename/delete): src/old.kt renamed to src/new.kt in feature, but deleted in HEAD.
Automatic merge failed; fix conflicts and then commit the result.
";

    #[test]
    fn fast_forward_records_both_heads() {
        let report = parse_report(FAST_FORWARD);
        assert_eq!(report.outcome, MergeOutcome::FastForward);
        assert_eq!(report.old_head.as_deref(), Some("1a2b3c4"));
        assert_eq!(report.new_head.as_deref(), Some("9f8e7d6"));
        assert!(report.conflicts.is_empty());
        assert_eq!(report.summary(), "fast-forward 1a2b3c4..9f8e7d6");
    }

    #[test]
    fn already_up_to_date_accepts_both_spellings() {
        assert_eq!(
            parse_report("Already up to date.\n").outcome,
            MergeOutcome::AlreadyUpToDate
        );
        assert_eq!(
            parse_report("Already up-to-date.\n").outcome,
            MergeOutcome::AlreadyUpToDate
        );
        assert_eq!(
            parse_report("").outcome,
            MergeOutcome::Unknown
        );
    }

    #[test]
    fn clean_merge_extracts_strategy() {
        let report = parse_report(CLEAN_MERGE);
        assert_eq!(report.outcome, MergeOutcome::Merged);
        assert_eq!(report.strategy.as_deref(), Some("ort"));
        assert_eq!(report.summary(), "merge commit created (ort)");
    }

    #[test]
    fn older_recursive_strategy_is_read_too() {
        let report = parse_report("Merge made by the 'recursive' strategy.\n");
        assert_eq!(report.outcome, MergeOutcome::Merged);
        assert_eq!(report.strategy.as_deref(), Some("recursive"));
    }

    #[test]
    fn conflicted_merge_lists_every_path() {
        let report = parse_report(CONFLICTED);
        assert_eq!(report.outcome, MergeOutcome::Conflicted);
        assert!(report.has_conflicts());
        assert_eq!(
            report.conflict_paths(),
            [
                "app/src/Main.kt",
                "docs/readme.md",
                "src/old.kt"
            ]
        );
        assert_eq!(
            report.conflicts[0].kind,
            ConflictKind::Content
        );
        assert_eq!(
            report.conflicts[1].kind,
            ConflictKind::ModifyDelete
        );
        assert_eq!(report.conflicts[2].kind, ConflictKind::Rename);
        assert_eq!(
            report.auto_merged,
            ["app/src/Main.kt", "app/build.gradle.kts"]
        );
        assert_eq!(report.summary(), "3 conflict(s) to resolve");
    }

    #[test]
    fn add_add_and_file_directory_conflicts_keep_the_path() {
        let add_add = parse_conflict_line("CONFLICT (add/add): Merge conflict in src/New.kt");
        assert_eq!(
            add_add,
            Some(Conflict::new("src/New.kt", ConflictKind::AddAdd))
        );

        let directory = parse_conflict_line(
            "CONFLICT (file/directory): There is a directory with the same name as src/app. Renaming src/app to src/app~HEAD instead.",
        );
        assert_eq!(
            directory,
            Some(Conflict::new("src/app", ConflictKind::Directory))
        );
    }

    #[test]
    fn quoted_conflict_paths_are_unquoted() {
        let conflict = parse_conflict_line(
            "CONFLICT (content): Merge conflict in \"dir/my file.txt\"",
        );
        assert_eq!(
            conflict,
            Some(Conflict::new("dir/my file.txt", ConflictKind::Content))
        );
    }

    #[test]
    fn squash_and_no_commit_have_their_own_outcomes() {
        let squash = parse_report(
            "Squash commit -- not updating HEAD\nAutomatic merge went well; stopped before committing as requested\n",
        );
        assert_eq!(squash.outcome, MergeOutcome::Squashed);

        let no_commit = parse_report(
            "Automatic merge went well; stopped before committing as requested\n",
        );
        assert_eq!(no_commit.outcome, MergeOutcome::Stopped);
    }

    #[test]
    fn refused_merge_collects_error_lines() {
        let text = "\
error: Your local changes to the following files would be overwritten by merge:
\tsrc/Main.kt
Please commit your changes or stash them before you merge.
Aborting
";
        let report = parse_report(text);
        assert_eq!(report.outcome, MergeOutcome::Failed);
        assert_eq!(report.errors.len(), 1);
        assert!(report.errors[0].starts_with("error: Your local changes"));
        assert!(report.summary().starts_with("merge failed: error:"));
    }

    #[test]
    fn not_something_we_can_merge_is_a_failure() {
        let report = parse_report("merge: nope - not something we can merge\n");
        assert_eq!(report.outcome, MergeOutcome::Failed);
        assert_eq!(report.errors.len(), 1);
    }

    #[test]
    fn malformed_and_truncated_input_never_panics() {
        for text in [
            "",
            "random noise\n",
            "CONFLICT (content\n",
            "CONFLICT (content): \n",
            "CONFLICT (): Merge conflict in x\n",
            "Updating \n",
            "Updating 1a2b3c4..\n",
            "Merge made by the 'unterminated strategy.\n",
            "Auto-merging \n",
            "CONFLICT (content): Merge conflict in \"unclosed\n",
        ] {
            let report = parse_report(text);
            assert_eq!(report.outcome.label(), report.outcome.label());
        }
    }

    #[test]
    fn duplicate_conflicts_are_kept_once() {
        let text = "\
CONFLICT (content): Merge conflict in a.kt
CONFLICT (content): Merge conflict in a.kt
CONFLICT (content): Merge conflict in b.kt
";
        let report = parse_report(text);
        assert_eq!(report.conflict_paths(), ["a.kt", "b.kt"]);
    }

    #[test]
    fn status_conflicts_read_unmerged_codes() {
        let text = "\
 M app/src/Main.kt
UU app/src/Main.kt
AA src/New.kt
DU docs/readme.md
UD docs/gone.md
DD old/thing.txt
AU added/by-us.txt
?? scratch.txt
";
        let conflicts = parse_status_conflicts(text);
        assert_eq!(
            conflicts,
            vec![
                Conflict::new("app/src/Main.kt", ConflictKind::Content),
                Conflict::new("src/New.kt", ConflictKind::AddAdd),
                Conflict::new("docs/readme.md", ConflictKind::ModifyDelete),
                Conflict::new("docs/gone.md", ConflictKind::ModifyDelete),
                Conflict::new("old/thing.txt", ConflictKind::BothDeleted),
                Conflict::new("added/by-us.txt", ConflictKind::Other),
            ]
        );
    }

    #[test]
    fn status_conflicts_unquote_paths_and_skip_short_lines() {
        let text = "\
UU \"dir/my file.txt\"
UU \"a\\tb.txt\"
UU
UU 
 M only-modified.txt
";
        let conflicts = parse_status_conflicts(text);
        assert_eq!(
            conflicts,
            vec![
                Conflict::new("dir/my file.txt", ConflictKind::Content),
                Conflict::new("a\tb.txt", ConflictKind::Content),
            ]
        );
    }

    #[test]
    fn unmerged_groups_index_stages() {
        let text = "\
100644 3b18e512dba79e4c8300dd08aeb37f8e728b8dad 1\tapp/src/Main.kt
100644 4c2a1b05e2e2c3e1f0d9c8b7a6958473625142a0 2\tapp/src/Main.kt
100755 9f2c1a4d3e5b6c7d8e9f0a1b2c3d4e5f6a7b8c9d 3\tapp/src/Main.kt
100644 1111111111111111111111111111111111111111 2\tsrc/New.kt
100644 2222222222222222222222222222222222222222 3\tsrc/New.kt
not a row
100644 zzzz 9\tbad stage
100644 3333333333333333333333333333333333333333 2\t
";
        let files = parse_unmerged(text);
        assert_eq!(files.len(), 2);
        assert_eq!(files[0].path, "app/src/Main.kt");
        assert_eq!(
            files[0].base.as_deref(),
            Some("3b18e512dba79e4c8300dd08aeb37f8e728b8dad")
        );
        assert_eq!(
            files[0].ours.as_deref(),
            Some("4c2a1b05e2e2c3e1f0d9c8b7a6958473625142a0")
        );
        assert_eq!(
            files[0].theirs.as_deref(),
            Some("9f2c1a4d3e5b6c7d8e9f0a1b2c3d4e5f6a7b8c9d")
        );
        assert_eq!(files[1].base, None);
        assert!(files[1].ours.is_some());
        assert!(files[1].theirs.is_some());
    }

    #[test]
    fn merge_argv_default_is_plain() {
        let argv = merge_argv("feature/login", &MergeOptions::default()).unwrap();
        assert_eq!(argv, ["git", "merge", "feature/login"]);
    }

    #[test]
    fn merge_argv_orders_flags_and_message() {
        let options = MergeOptions {
            no_ff: true,
            squash: true,
            message: Some("Merge feature".to_string()),
            ..MergeOptions::default()
        };
        let argv = merge_argv("feature", &options).unwrap();
        assert_eq!(
            argv,
            ["git", "merge", "--no-ff", "--squash", "-m", "Merge feature", "feature"]
        );

        let options = MergeOptions {
            ff_only: true,
            no_commit: true,
            ..MergeOptions::default()
        };
        assert_eq!(
            merge_argv("main", &options).unwrap(),
            ["git", "merge", "--ff-only", "--no-commit", "main"]
        );
    }

    #[test]
    fn merge_argv_rejects_conflicting_options() {
        let options = MergeOptions {
            no_ff: true,
            ff_only: true,
            ..MergeOptions::default()
        };
        assert_eq!(
            merge_argv("main", &options),
            Err(MergeError::ConflictingOptions("--no-ff and --ff-only"))
        );
    }

    #[test]
    fn merge_argv_rejects_bad_branch_and_message() {
        assert_eq!(
            merge_argv("", &MergeOptions::default()),
            Err(MergeError::EmptyBranch)
        );
        assert!(matches!(
            merge_argv("-x", &MergeOptions::default()),
            Err(MergeError::InvalidBranch(_))
        ));

        let options = MergeOptions {
            message: Some("   ".to_string()),
            ..MergeOptions::default()
        };
        assert_eq!(merge_argv("main", &options), Err(MergeError::EmptyMessage));
    }

    #[test]
    fn validate_branch_accepts_real_names() {
        for name in ["main", "feature/login", "release/1.0", "fix-123", "HEAD", "origin/main"] {
            assert_eq!(validate_branch(name), Ok(()), "{name}");
        }
    }

    #[test]
    fn validate_branch_rejects_evil_names() {
        for name in [
            "",
            "-x",
            "a b",
            "a..b",
            "a@{b}",
            "a~1",
            "a^",
            "a:b",
            "a?",
            "a*",
            "a[",
            "a\\b",
            "a//b",
            "/a",
            "a/",
            "a.",
            "a/.b",
            "a/b.lock",
            "@",
        ] {
            assert!(validate_branch(name).is_err(), "{name:?} should be rejected");
        }
    }

    #[test]
    fn abort_continue_and_checkout_commands() {
        assert_eq!(abort_argv(), ["git", "merge", "--abort"]);
        assert_eq!(continue_argv(), ["git", "merge", "--continue"]);
        assert_eq!(
            checkout_argv(MergeSide::Ours, "app/src/Main.kt").unwrap(),
            ["git", "checkout", "--ours", "--", "app/src/Main.kt"]
        );
        assert_eq!(
            checkout_argv(MergeSide::Theirs, "docs/readme.md").unwrap(),
            ["git", "checkout", "--theirs", "--", "docs/readme.md"]
        );
        assert_eq!(
            checkout_argv(MergeSide::Ours, "  "),
            Err(MergeError::EmptyPath)
        );
    }

    #[test]
    fn merge_head_parses_parents_without_repeats() {
        let text = "\
9f2c1a4d3e5b6c7d8e9f0a1b2c3d4e5f6a7b8c9d
9f2c1a4d3e5b6c7d8e9f0a1b2c3d4e5f6a7b8c9d
# a comment
not-a-hash
";
        assert_eq!(
            parse_merge_head(text),
            ["9f2c1a4d3e5b6c7d8e9f0a1b2c3d4e5f6a7b8c9d"]
        );
        assert!(parse_merge_head("").is_empty());
    }

    #[test]
    fn parents_come_from_percent_p_or_merge_header() {
        let from_merge = parse_parents(
            "commit abc1234\nMerge: 1111111 2222222\nAuthor: A <a@x>\n",
        );
        assert_eq!(from_merge, ["1111111", "2222222"]);
        assert!(is_merge_commit(&from_merge));

        let from_percent_p =
            parse_parents("abc1234def5678 9999999aaaaaaa\n");
        assert_eq!(from_percent_p, ["abc1234def5678", "9999999aaaaaaa"]);
        assert!(is_merge_commit(&from_percent_p));

        let single = parse_parents("commit abc1234\n");
        assert!(single.is_empty());
        assert!(!is_merge_commit(&single));
    }

    #[test]
    fn short_hash_keeps_short_input() {
        assert_eq!(
            short_hash("9f2c1a4d3e5b6c7d8e9f0a1b2c3d4e5f6a7b8c9d"),
            "9f2c1a4"
        );
        assert_eq!(short_hash("abc"), "abc");
        assert_eq!(short_hash(""), "");
        assert_eq!(short_hash("  abc1234  "), "abc1234");
    }

    #[test]
    fn merge_message_drops_comments() {
        let text = "\
Merge branch 'feature'

# Conflicts:
#\tapp/src/Main.kt
";
        assert_eq!(
            merge_message(text).as_deref(),
            Some("Merge branch 'feature'")
        );
        assert_eq!(merge_message("# only comments\n\n"), None);
        assert_eq!(merge_message(""), None);
    }

    #[test]
    fn merge_mode_takes_first_meaningful_line() {
        assert_eq!(parse_merge_mode("no-ff\n"), Some("no-ff".to_string()));
        assert_eq!(parse_merge_mode("\n# x\n"), None);
        assert_eq!(parse_merge_mode(""), None);
    }

    #[test]
    fn outcome_labels_are_stable() {
        assert_eq!(MergeOutcome::AlreadyUpToDate.label(), "already up to date");
        assert_eq!(MergeOutcome::FastForward.label(), "fast-forward");
        assert_eq!(MergeOutcome::Merged.label(), "merge commit created");
        assert_eq!(MergeOutcome::Stopped.label(), "merged, not committed");
        assert_eq!(MergeOutcome::Squashed.label(), "squashed, not committed");
        assert_eq!(MergeOutcome::Conflicted.label(), "conflicts");
        assert_eq!(MergeOutcome::Failed.label(), "failed");
        assert_eq!(MergeOutcome::Unknown.label(), "unknown");
    }

    #[test]
    fn conflict_kind_labels_round_trip() {
        assert_eq!(ConflictKind::from_merge_label("content").label(), "content");
        assert_eq!(ConflictKind::from_merge_label("add/add").label(), "add/add");
        assert_eq!(
            ConflictKind::from_merge_label("modify/delete").label(),
            "modify/delete"
        );
        assert_eq!(ConflictKind::from_merge_label("rename/delete").label(), "rename");
        assert_eq!(
            ConflictKind::from_merge_label("file/directory").label(),
            "file/directory"
        );
        assert_eq!(
            ConflictKind::from_merge_label("delete/delete").label(),
            "both deleted"
        );
        assert_eq!(ConflictKind::from_merge_label("evil").label(), "other");
    }

    #[test]
    fn merge_error_display_is_readable() {
        assert_eq!(MergeError::EmptyBranch.to_string(), "branch name is empty");
        assert_eq!(
            MergeError::InvalidBranch("x".to_string()).to_string(),
            "invalid branch name: x"
        );
        assert_eq!(
            MergeError::ConflictingOptions("a and b").to_string(),
            "conflicting merge options: a and b"
        );
        assert_eq!(MergeError::EmptyMessage.to_string(), "merge message is empty");
        assert_eq!(MergeError::EmptyPath.to_string(), "path is empty");
    }

    #[test]
    fn merge_side_labels() {
        assert_eq!(MergeSide::Ours.flag(), "--ours");
        assert_eq!(MergeSide::Theirs.flag(), "--theirs");
        assert_eq!(MergeSide::Ours.label(), "ours");
        assert_eq!(MergeSide::Theirs.label(), "theirs");
    }
}
