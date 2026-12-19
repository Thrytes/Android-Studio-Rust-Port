//! Git stash management (catalog RS-665): the stash stack, its console
//! output and the commands that drive it.
//!
//! `git stash` saves a dirty working tree as a commit on a side ref and
//! restores it later. The IDE lists that stack, creates entries (including
//! untracked files), pops or applies them and drops the ones no longer
//! needed. This module is the pure model behind those actions: it parses the
//! plain text Git prints, keeps the stack consistent after a push or a drop
//! and builds argument vectors. It never runs Git and has no UI.
//!
//! # Input formats
//!
//! **Stack listing** ([`StashList::parse`]) - `git stash list`:
//!
//! ```text
//! stash@{0}: WIP on main: 1a2b3c4 Fix the parser
//! stash@{1}: On feature/login: try a shorter timeout
//! stash@{2}: WIP on (no branch): 9f8e7d6 experiment
//! ```
//!
//! Each line is `stash@{<n>}: <subject>`. A subject is either
//! `WIP on <branch>: <base> <message>` for a plain `git stash push`, or
//! `On <branch>: <message>` for one created with `-m`. `(no branch)` means a
//! detached HEAD and `<base>` is an abbreviated object name. Anything else is
//! kept as [`StashKind::Other`] with the subject as its message.
//!
//! **Diffstat** ([`DiffStat::parse`]) - `git stash show --stat stash@{0}`:
//!
//! ```text
//!  src/main.rs | 10 +++++-----
//!  logo.png    | Bin 0 -> 1234 bytes
//!  2 files changed, 5 insertions(+), 5 deletions(-)
//! ```
//!
//! **Push output** ([`PushOutcome::parse`]):
//!
//! ```text
//! Saved working directory and index state WIP on main: 1a2b3c4 Fix parser
//! No local changes to save
//! ```
//!
//! **Restore output** ([`RestoreOutcome::parse`]) - `git stash pop` or
//! `git stash apply`:
//!
//! ```text
//! On branch main
//! Changes not staged for commit:
//! 	modified:   src/main.rs
//!
//! Untracked files:
//! 	src/new.rs
//!
//! Dropped refs/stash@{0} (83ed8f4c2b1a9d0e)
//! ```
//!
//! On a conflict Git keeps the entry and prints
//! `CONFLICT (content): Merge conflict in <path>` followed by
//! `The stash entry is kept in case you need it again.`
//!
//! Every parser is line oriented, tolerates CRLF and skips malformed lines
//! instead of panicking.

use std::fmt;

/// Prefix of a stash reference such as `stash@{0}`.
pub const STASH_REF_PREFIX: &str = "stash@{";

/// Minimum length accepted for an abbreviated object name.
const MIN_OBJECT_NAME: usize = 4;

// ---------------------------------------------------------------- stash entry

/// What the subject of a `git stash list` line describes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StashKind {
    /// `WIP on <branch>: <base> <message>` - a plain `git stash push`.
    Wip,
    /// `On <branch>: <message>` - a stash created with `-m`.
    Named,
    /// Any other subject, kept verbatim.
    #[default]
    Other,
}

impl StashKind {
    /// Short lowercase name for labels.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Wip => "wip",
            Self::Named => "named",
            Self::Other => "other",
        }
    }
}

/// One entry of the stash stack.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StashEntry {
    /// Stack position: `0` is the newest entry.
    pub index: u32,
    /// Shape of the subject this entry was parsed from.
    pub kind: StashKind,
    /// Branch the stash was created on, `(no branch)` for a detached HEAD.
    pub branch: Option<String>,
    /// Abbreviated commit the stash was taken from, for [`StashKind::Wip`].
    pub base: Option<String>,
    /// Human message: the part after the base hash.
    pub message: String,
    /// The whole subject exactly as Git printed it.
    pub subject: String,
}

impl StashEntry {
    /// An entry from its stack position and raw subject.
    ///
    /// The subject is decomposed when it has one of Git's two standard
    /// shapes; otherwise `kind` stays [`StashKind::Other`].
    pub fn from_subject(index: u32, subject: &str) -> Self {
        let subject = subject.trim();
        let mut entry = Self {
            index,
            kind: StashKind::Other,
            branch: None,
            base: None,
            message: subject.to_string(),
            subject: subject.to_string(),
        };

        if let Some(rest) = subject.strip_prefix("WIP on ") {
            entry.kind = StashKind::Wip;
            match rest.split_once(':') {
                Some((branch, tail)) => {
                    entry.branch = Some(branch.trim().to_string());
                    let tail = tail.trim();
                    let (head, message) = match tail.split_once(char::is_whitespace) {
                        Some((head, message)) => (head, message.trim()),
                        None => (tail, ""),
                    };
                    if looks_like_object(head) {
                        entry.base = Some(head.to_string());
                        entry.message = message.to_string();
                    } else {
                        entry.message = tail.to_string();
                    }
                }
                None => entry.branch = Some(rest.trim().to_string()),
            }
        } else if let Some(rest) = subject.strip_prefix("On ") {
            entry.kind = StashKind::Named;
            match rest.split_once(':') {
                Some((branch, message)) => {
                    entry.branch = Some(branch.trim().to_string());
                    entry.message = message.trim().to_string();
                }
                None => entry.branch = Some(rest.trim().to_string()),
            }
        }

        entry
    }

    /// Parse one `stash@{n}: subject` line, `None` when it is not one.
    pub fn parse_line(line: &str) -> Option<Self> {
        let line = line.strip_suffix('\r').unwrap_or(line).trim();
        let rest = line.strip_prefix(STASH_REF_PREFIX)?;
        let (index, rest) = rest.split_once("}:")?;
        let index: u32 = index.trim().parse().ok()?;
        let subject = rest.strip_prefix(' ').unwrap_or(rest).trim_end();
        Some(Self::from_subject(index, subject))
    }

    /// The Git reference for this entry, e.g. `stash@{2}`.
    pub fn reference(&self) -> String {
        format!("{}{}}}", STASH_REF_PREFIX, self.index)
    }

    /// Reference plus message, for a list row.
    pub fn label(&self) -> String {
        if self.message.is_empty() {
            self.reference()
        } else {
            format!("{} {}", self.reference(), self.message)
        }
    }

    /// The base object name clipped to the usual seven characters.
    pub fn short_base(&self) -> Option<&str> {
        self.base
            .as_deref()
            .map(|base| base.get(..7).unwrap_or(base))
    }

    /// True for a plain `git stash push` entry.
    pub fn is_wip(&self) -> bool {
        self.kind == StashKind::Wip
    }
}

/// True when `text` could be an abbreviated object name (`4+` hex digits).
fn looks_like_object(text: &str) -> bool {
    text.len() >= MIN_OBJECT_NAME && text.chars().all(|ch| ch.is_ascii_hexdigit())
}

// ---------------------------------------------------------------- stash stack

/// The stash stack as printed by `git stash list`, newest first.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StashList {
    entries: Vec<StashEntry>,
}

impl StashList {
    /// An empty stack.
    pub fn new() -> Self {
        Self::default()
    }

    /// Parse the listing, skipping lines that are not stash entries.
    pub fn parse(text: &str) -> Self {
        Self {
            entries: text.lines().filter_map(StashEntry::parse_line).collect(),
        }
    }

    /// Entries in listing order (normally newest first).
    pub fn entries(&self) -> &[StashEntry] {
        &self.entries
    }

    /// Number of entries.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// True when the stack has no entries.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Entry at `stash@{index}`.
    pub fn get(&self, index: u32) -> Option<&StashEntry> {
        self.entries.iter().find(|entry| entry.index == index)
    }

    /// Whether `stash@{index}` is present.
    pub fn contains(&self, index: u32) -> bool {
        self.get(index).is_some()
    }

    /// The `stash@{0}` entry: the smallest index, `None` when empty.
    pub fn newest(&self) -> Option<&StashEntry> {
        self.entries.iter().min_by_key(|entry| entry.index)
    }

    /// The entry with the largest index: the oldest stash.
    pub fn oldest(&self) -> Option<&StashEntry> {
        self.entries.iter().max_by_key(|entry| entry.index)
    }

    /// Indices in listing order.
    pub fn indices(&self) -> Vec<u32> {
        self.entries.iter().map(|entry| entry.index).collect()
    }

    /// Entries whose message, branch or subject contains `needle`,
    /// case-insensitively.
    pub fn find(&self, needle: &str) -> Vec<&StashEntry> {
        let needle = needle.to_lowercase();
        self.entries
            .iter()
            .filter(|entry| {
                entry.message.to_lowercase().contains(&needle)
                    || entry.subject.to_lowercase().contains(&needle)
                    || entry
                        .branch
                        .as_deref()
                        .map(|branch| branch.to_lowercase().contains(&needle))
                        .unwrap_or(false)
            })
            .collect()
    }

    /// Remove `stash@{index}` and renumber the entries above it down by one,
    /// mirroring what `git stash drop` does to the stack.
    ///
    /// Returns the removed entry, or `None` when the index is not present.
    pub fn remove(&mut self, index: u32) -> Option<StashEntry> {
        let position = self
            .entries
            .iter()
            .position(|entry| entry.index == index)?;
        let removed = self.entries.remove(position);
        for entry in &mut self.entries {
            if entry.index > index {
                entry.index -= 1;
            }
        }
        Some(removed)
    }

    /// Record a freshly created stash: every existing entry shifts up one and
    /// the new one becomes `stash@{0}`.
    ///
    /// Indices saturate at [`u32::MAX`] rather than wrapping.
    pub fn insert_newest(&mut self, subject: &str) -> StashEntry {
        for entry in &mut self.entries {
            entry.index = entry.index.saturating_add(1);
        }
        let entry = StashEntry::from_subject(0, subject);
        self.entries.insert(0, entry.clone());
        entry
    }

    /// Drop every entry, like `git stash clear`.
    pub fn clear(&mut self) {
        self.entries.clear();
    }
}

/// Parse a stash reference such as `stash@{3}` or `refs/stash@{3}`.
pub fn parse_reference(text: &str) -> Option<u32> {
    let text = text.trim();
    let text = text.strip_prefix("refs/").unwrap_or(text);
    let rest = text.strip_prefix(STASH_REF_PREFIX)?;
    let index = rest.strip_suffix('}')?;
    index.parse().ok()
}

// ---------------------------------------------------------------- diffstat

/// One file row of `git stash show --stat`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileStat {
    /// Path as Git printed it (may be quoted for unusual names).
    pub path: String,
    /// Total changed lines Git reported after the `|`.
    pub changes: u32,
    /// The graph after the count, e.g. `++++--` or `Bin 0 -> 1234 bytes`.
    pub graph: String,
}

impl FileStat {
    /// Parse `<path> | <changes> <graph>`.
    pub fn parse(line: &str) -> Option<Self> {
        let (left, right) = line.split_once('|')?;
        let path = left.trim();
        let right = right.trim();
        if path.is_empty() || right.is_empty() {
            return None;
        }
        let mut parts = right.splitn(2, char::is_whitespace);
        let first = parts.next().unwrap_or("");
        let rest = parts.next().unwrap_or("").trim();
        let (changes, graph) = match first.parse::<u32>() {
            Ok(changes) => (changes, rest.to_string()),
            // Binary rows read `Bin 0 -> 1234 bytes`: no line count.
            Err(_) => (0, right.to_string()),
        };
        Some(Self {
            path: path.to_string(),
            changes,
            graph,
        })
    }

    /// Plus signs drawn in the graph. The graph is scaled to the terminal
    /// width, so this is a visual count, not the real number of insertions.
    pub fn insertions_shown(&self) -> u32 {
        self.graph.chars().filter(|ch| *ch == '+').count() as u32
    }

    /// Minus signs drawn in the graph, with the same caveat as
    /// [`FileStat::insertions_shown`].
    pub fn deletions_shown(&self) -> u32 {
        self.graph.chars().filter(|ch| *ch == '-').count() as u32
    }

    /// True for a `Bin <old> -> <new> bytes` row.
    pub fn is_binary(&self) -> bool {
        self.graph.starts_with("Bin ")
    }
}

/// The `N files changed, X insertions(+), Y deletions(-)` tail.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DiffStatSummary {
    /// Number of files touched.
    pub files_changed: u32,
    /// Lines added.
    pub insertions: u32,
    /// Lines removed.
    pub deletions: u32,
}

impl DiffStatSummary {
    /// Parse the summary line, `None` when `line` is not one.
    pub fn parse(line: &str) -> Option<Self> {
        let line = line.trim();
        if line.contains('|') || !line.contains("changed") {
            return None;
        }
        let files_changed = number_before(line, "file")?;
        Some(Self {
            files_changed,
            insertions: number_before(line, "insertion").unwrap_or(0),
            deletions: number_before(line, "deletion").unwrap_or(0),
        })
    }
}

/// The last unsigned integer before `marker` in `text`.
fn number_before(text: &str, marker: &str) -> Option<u32> {
    let position = text.find(marker)?;
    text[..position]
        .split(|ch: char| !ch.is_ascii_digit())
        .filter(|part| !part.is_empty())
        .last()?
        .parse()
        .ok()
}

/// A whole `git stash show --stat` block.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DiffStat {
    /// One row per changed file, in printed order.
    pub files: Vec<FileStat>,
    /// The summary line, when present.
    pub summary: Option<DiffStatSummary>,
}

impl DiffStat {
    /// Parse file rows and the summary, skipping anything else.
    pub fn parse(text: &str) -> Self {
        let mut files = Vec::new();
        let mut summary = None;
        for raw in text.lines() {
            let line = raw.strip_suffix('\r').unwrap_or(raw);
            if line.trim().is_empty() {
                continue;
            }
            if let Some(parsed) = DiffStatSummary::parse(line) {
                summary = Some(parsed);
                continue;
            }
            if let Some(file) = FileStat::parse(line) {
                files.push(file);
            }
        }
        Self { files, summary }
    }

    /// Nothing parsed at all.
    pub fn is_empty(&self) -> bool {
        self.files.is_empty() && self.summary.is_none()
    }

    /// Sum of the per-file change counts.
    pub fn total_changes(&self) -> u32 {
        self.files.iter().map(|file| file.changes).sum()
    }
}

// ---------------------------------------------------------------- commands

/// Why a stash command could not be built.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StashError {
    /// `--staged` and `--keep-index` ask for opposite index handling.
    ConflictingIndexOptions,
    /// A pathspec was empty or contained a NUL byte.
    InvalidPathspec(String),
    /// A branch name Git would refuse.
    InvalidBranchName(String),
    /// The stash message contained a NUL byte.
    InvalidMessage,
}

impl fmt::Display for StashError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ConflictingIndexOptions => {
                write!(f, "`--staged` and `--keep-index` cannot be combined")
            }
            Self::InvalidPathspec(path) => write!(f, "invalid pathspec: {path:?}"),
            Self::InvalidBranchName(name) => write!(f, "invalid branch name: {name:?}"),
            Self::InvalidMessage => write!(f, "stash message contains a NUL byte"),
        }
    }
}

impl std::error::Error for StashError {}

/// Options for `git stash push`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PushOptions {
    /// `-m <message>`; blank messages are omitted.
    pub message: Option<String>,
    /// `--include-untracked`: stash untracked files too.
    pub include_untracked: bool,
    /// `--keep-index`: leave staged changes in the working tree.
    pub keep_index: bool,
    /// `--staged`: stash only what is already staged.
    pub staged_only: bool,
    /// Paths after `--`; empty means the whole tree.
    pub pathspecs: Vec<String>,
}

impl PushOptions {
    /// No options: stash everything tracked.
    pub fn new() -> Self {
        Self::default()
    }

    /// Set the stash message.
    pub fn message(mut self, message: impl Into<String>) -> Self {
        self.message = Some(message.into());
        self
    }

    /// Also stash untracked files.
    pub fn include_untracked(mut self) -> Self {
        self.include_untracked = true;
        self
    }

    /// Keep staged changes in the working tree.
    pub fn keep_index(mut self) -> Self {
        self.keep_index = true;
        self
    }

    /// Stash only staged changes.
    pub fn staged_only(mut self) -> Self {
        self.staged_only = true;
        self
    }

    /// Limit the stash to one path.
    pub fn pathspec(mut self, path: impl Into<String>) -> Self {
        self.pathspecs.push(path.into());
        self
    }

    /// Check that the options can be turned into one command.
    pub fn validate(&self) -> Result<(), StashError> {
        if self.staged_only && self.keep_index {
            return Err(StashError::ConflictingIndexOptions);
        }
        if let Some(message) = &self.message {
            if message.contains('\0') {
                return Err(StashError::InvalidMessage);
            }
        }
        for path in &self.pathspecs {
            if path.is_empty() || path.contains('\0') {
                return Err(StashError::InvalidPathspec(path.clone()));
            }
        }
        Ok(())
    }

    /// The argv for `git stash push`, without shell quoting.
    pub fn argv(&self) -> Result<Vec<String>, StashError> {
        self.validate()?;
        let mut argv = vec!["git".to_string(), "stash".to_string(), "push".to_string()];
        if let Some(message) = &self.message {
            if !message.trim().is_empty() {
                argv.push("-m".to_string());
                argv.push(message.clone());
            }
        }
        if self.include_untracked {
            argv.push("--include-untracked".to_string());
        }
        if self.keep_index {
            argv.push("--keep-index".to_string());
        }
        if self.staged_only {
            argv.push("--staged".to_string());
        }
        if !self.pathspecs.is_empty() {
            argv.push("--".to_string());
            argv.extend(self.pathspecs.iter().cloned());
        }
        Ok(argv)
    }

    /// The command as one display string. Use [`PushOptions::argv`] to run it.
    pub fn command(&self) -> Result<String, StashError> {
        self.argv().map(|argv| render_argv(&argv))
    }
}

/// Whether a stash is restored destructively or non-destructively.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RestoreMode {
    /// `git stash pop`: apply and drop on success.
    #[default]
    Pop,
    /// `git stash apply`: apply and keep the entry.
    Apply,
}

impl RestoreMode {
    /// The `git stash` verb.
    pub fn verb(self) -> &'static str {
        match self {
            Self::Pop => "pop",
            Self::Apply => "apply",
        }
    }
}

/// Options for `git stash pop` or `git stash apply`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RestoreOptions {
    /// Which entry to restore.
    pub index: u32,
    /// Pop or apply.
    pub mode: RestoreMode,
    /// `--index`: try to restore staged changes too.
    pub reinstate_index: bool,
}

impl RestoreOptions {
    /// Pop the entry at `index`.
    pub fn pop(index: u32) -> Self {
        Self {
            index,
            mode: RestoreMode::Pop,
            reinstate_index: false,
        }
    }

    /// Apply the entry at `index`, keeping it on the stack.
    pub fn apply(index: u32) -> Self {
        Self {
            index,
            mode: RestoreMode::Apply,
            reinstate_index: false,
        }
    }

    /// Also try to restore the index state.
    pub fn reinstate_index(mut self) -> Self {
        self.reinstate_index = true;
        self
    }

    /// The argv for the restore command.
    pub fn argv(&self) -> Vec<String> {
        let mut argv = vec![
            "git".to_string(),
            "stash".to_string(),
            self.mode.verb().to_string(),
        ];
        if self.reinstate_index {
            argv.push("--index".to_string());
        }
        argv.push(format!("stash@{{{}}}", self.index));
        argv
    }

    /// The command as one display string.
    pub fn command(&self) -> String {
        render_argv(&self.argv())
    }
}

/// How much of an entry `git stash show` prints.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ShowFormat {
    /// `--stat`: per-file counts.
    #[default]
    Stat,
    /// `-p`: the full patch.
    Patch,
}

/// Options for `git stash show`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ShowOptions {
    /// Which entry to inspect.
    pub index: u32,
    /// Stat or patch output.
    pub format: ShowFormat,
    /// `-u`: include untracked files in the output.
    pub include_untracked: bool,
}

impl ShowOptions {
    /// A stat view of `index`.
    pub fn stat(index: u32) -> Self {
        Self {
            index,
            ..Self::default()
        }
    }

    /// A patch view of `index`.
    pub fn patch(index: u32) -> Self {
        Self {
            index,
            format: ShowFormat::Patch,
            include_untracked: false,
        }
    }

    /// Include untracked files.
    pub fn include_untracked(mut self) -> Self {
        self.include_untracked = true;
        self
    }

    /// The argv for the show command.
    pub fn argv(&self) -> Vec<String> {
        let mut argv = vec!["git".to_string(), "stash".to_string(), "show".to_string()];
        argv.push(
            match self.format {
                ShowFormat::Stat => "--stat",
                ShowFormat::Patch => "-p",
            }
            .to_string(),
        );
        if self.include_untracked {
            argv.push("--include-untracked".to_string());
        }
        argv.push(format!("stash@{{{}}}", self.index));
        argv
    }
}

/// argv for `git stash list`.
pub fn list_argv() -> Vec<String> {
    vec!["git".to_string(), "stash".to_string(), "list".to_string()]
}

/// argv for `git stash drop stash@{index}`.
pub fn drop_argv(index: u32) -> Vec<String> {
    vec![
        "git".to_string(),
        "stash".to_string(),
        "drop".to_string(),
        format!("stash@{{{}}}", index),
    ]
}

/// argv for `git stash clear`.
pub fn clear_argv() -> Vec<String> {
    vec!["git".to_string(), "stash".to_string(), "clear".to_string()]
}

/// argv for `git stash branch <name> stash@{index}`.
///
/// Fails when `name` is not a valid branch name.
pub fn branch_argv(name: &str, index: u32) -> Result<Vec<String>, StashError> {
    if !valid_branch_name(name) {
        return Err(StashError::InvalidBranchName(name.to_string()));
    }
    Ok(vec![
        "git".to_string(),
        "stash".to_string(),
        "branch".to_string(),
        name.to_string(),
        format!("stash@{{{}}}", index),
    ])
}

/// Check a branch name the way `git check-ref-format` does for
/// `refs/heads/<name>`.
pub fn valid_branch_name(name: &str) -> bool {
    if name.is_empty() || name == "@" || name == "HEAD" {
        return false;
    }
    if name.starts_with('-') || name.starts_with('/') || name.ends_with('/') {
        return false;
    }
    if name.contains("..") || name.contains("@{") || name.contains("//") {
        return false;
    }
    for ch in name.chars() {
        if ch.is_control() || ch.is_whitespace() {
            return false;
        }
        if matches!(ch, '~' | '^' | ':' | '?' | '*' | '[' | '\\') {
            return false;
        }
    }
    for component in name.split('/') {
        if component.is_empty()
            || component.starts_with('.')
            || component.ends_with('.')
            || component.ends_with(".lock")
        {
            return false;
        }
    }
    true
}

/// Quote one argument for display in a shell-like command string.
fn quote_arg(arg: &str) -> String {
    let plain = !arg.is_empty()
        && arg.chars().all(|ch| {
            ch.is_ascii_alphanumeric()
                || matches!(ch, '-' | '_' | '.' | '/' | ':' | '@' | '{' | '}' | '+' | '=' | ',')
        });
    if plain {
        return arg.to_string();
    }
    let mut quoted = String::with_capacity(arg.len() + 2);
    quoted.push('"');
    for ch in arg.chars() {
        match ch {
            '"' => quoted.push_str("\\\""),
            '\n' => quoted.push_str("\\n"),
            '\r' => quoted.push_str("\\r"),
            _ => quoted.push(ch),
        }
    }
    quoted.push('"');
    quoted
}

/// Render an argv as a display string. This is for showing the user what
/// will run; the argv itself is what should be executed.
pub fn render_argv(argv: &[String]) -> String {
    argv.iter()
        .map(|arg| quote_arg(arg))
        .collect::<Vec<_>>()
        .join(" ")
}

// ---------------------------------------------------------------- outcomes

/// A stash ref Git removed, as printed by `drop` or a successful `pop`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DroppedRef {
    /// Reference Git printed, e.g. `refs/stash@{0}`.
    pub reference: String,
    /// Object name of the dropped stash commit.
    pub hash: String,
}

impl DroppedRef {
    /// Stack index parsed out of [`DroppedRef::reference`].
    pub fn index(&self) -> Option<u32> {
        parse_reference(&self.reference)
    }
}

/// Parse a `Dropped <ref> (<hash>)` line.
pub fn parse_dropped(line: &str) -> Option<DroppedRef> {
    let rest = line.trim().strip_prefix("Dropped ")?;
    let (reference, tail) = rest.split_once(' ')?;
    let open = tail.find('(')?;
    let close = tail.rfind(')')?;
    if close <= open {
        return None;
    }
    let hash = tail[open + 1..close].trim();
    // A real dropped ref carries an object name; anything else is noise.
    if !looks_like_object(hash) {
        return None;
    }
    Some(DroppedRef {
        reference: reference.to_string(),
        hash: hash.to_string(),
    })
}

/// First dropped ref in `git stash drop` output.
pub fn parse_drop(output: &str) -> Option<DroppedRef> {
    output.lines().find_map(parse_dropped)
}

/// What `git stash push` reported.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PushOutcome {
    /// False for `No local changes to save`.
    pub saved: bool,
    /// The new top entry, when Git named it.
    pub entry: Option<StashEntry>,
    /// Last `error:` or `fatal:` line.
    pub error: Option<String>,
}

impl PushOutcome {
    /// Parse push output. Unknown lines are ignored.
    pub fn parse(output: &str) -> Self {
        let mut outcome = Self::default();
        for raw in output.lines() {
            let line = raw.strip_suffix('\r').unwrap_or(raw).trim();
            if line.is_empty() {
                continue;
            }
            if let Some(subject) = line.strip_prefix("Saved working directory and index state ") {
                outcome.saved = true;
                outcome.entry = Some(StashEntry::from_subject(0, subject));
            } else if line.starts_with("No local changes to save") {
                outcome.saved = false;
            } else if line.starts_with("error:") || line.starts_with("fatal:") {
                outcome.error = Some(line.to_string());
            }
        }
        outcome
    }
}

/// What `git stash pop` or `git stash apply` reported.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RestoreOutcome {
    /// The command that produced this output.
    pub mode: RestoreMode,
    /// The entry the command targeted.
    pub index: u32,
    /// Branch named in the `On branch <name>` header.
    pub branch: Option<String>,
    /// The entry Git dropped after a clean pop.
    pub dropped: Option<DroppedRef>,
    /// Paths Git reported as conflicted.
    pub conflicts: Vec<String>,
    /// Git kept the entry after a conflict (`The stash entry is kept...`).
    pub kept: bool,
    /// Tracked paths Git listed as changed.
    pub changed: Vec<String>,
    /// Untracked paths restored from the stash.
    pub untracked: Vec<String>,
    /// Last `error:` or `fatal:` line.
    pub error: Option<String>,
}

impl RestoreOutcome {
    /// Parse restore output. `mode` and `index` are the request that ran,
    /// `output` is what Git printed.
    pub fn parse(mode: RestoreMode, index: u32, output: &str) -> Self {
        let mut outcome = Self {
            mode,
            index,
            branch: None,
            dropped: None,
            conflicts: Vec::new(),
            kept: false,
            changed: Vec::new(),
            untracked: Vec::new(),
            error: None,
        };
        let mut in_untracked = false;

        for raw in output.lines() {
            let line = raw.strip_suffix('\r').unwrap_or(raw);
            let trimmed = line.trim();

            if trimmed.is_empty() {
                in_untracked = false;
                continue;
            }
            if trimmed == "Untracked files:" {
                in_untracked = true;
                continue;
            }
            if let Some(branch) = trimmed.strip_prefix("On branch ") {
                outcome.branch = Some(branch.trim().to_string());
                in_untracked = false;
                continue;
            }
            if let Some(dropped) = parse_dropped(trimmed) {
                outcome.dropped = Some(dropped);
                in_untracked = false;
                continue;
            }
            if trimmed.starts_with("CONFLICT") {
                let path = trimmed
                    .rsplit_once(" in ")
                    .map(|(_, path)| path.trim())
                    .unwrap_or(trimmed);
                outcome.conflicts.push(path.to_string());
                in_untracked = false;
                continue;
            }
            if trimmed.starts_with("The stash entry is kept") {
                outcome.kept = true;
                in_untracked = false;
                continue;
            }
            if trimmed.starts_with("error:") || trimmed.starts_with("fatal:") {
                outcome.error = Some(trimmed.to_string());
                in_untracked = false;
                continue;
            }
            if line.starts_with('\t') {
                if in_untracked {
                    outcome.untracked.push(trimmed.to_string());
                } else if let Some(path) = status_path(trimmed) {
                    outcome.changed.push(path);
                }
            }
        }
        outcome
    }

    /// True when the command finished without an error or conflict.
    pub fn completed(&self) -> bool {
        self.error.is_none() && self.conflicts.is_empty()
    }

    /// True when the entry left the stack.
    pub fn dropped_entry(&self) -> bool {
        self.dropped.is_some()
    }

    /// True when a human should look at the result: a failure, a conflict or
    /// an entry Git kept.
    pub fn needs_attention(&self) -> bool {
        !self.completed() || self.kept
    }
}

/// The path of a `modified: <path>` style status line.
fn status_path(line: &str) -> Option<String> {
    for prefix in [
        "modified:",
        "new file:",
        "deleted:",
        "renamed:",
        "both modified:",
        "both added:",
    ] {
        if let Some(path) = line.strip_prefix(prefix) {
            return Some(path.trim().to_string());
        }
    }
    None
}

// ---------------------------------------------------------------- tests

#[cfg(test)]
mod tests {
    use super::*;

    const LISTING: &str = "stash@{0}: WIP on main: 1a2b3c4 Fix the parser\n\
stash@{1}: On feature/login: try a shorter timeout\n\
stash@{2}: WIP on (no branch): 9f8e7d6 experiment\n";

    // -- entry and stack parsing

    #[test]
    fn parses_wip_named_and_detached() {
        let list = StashList::parse(LISTING);
        assert_eq!(list.len(), 3);
        assert_eq!(list.indices(), vec![0, 1, 2]);

        let wip = list.get(0).unwrap();
        assert_eq!(wip.kind, StashKind::Wip);
        assert_eq!(wip.branch.as_deref(), Some("main"));
        assert_eq!(wip.base.as_deref(), Some("1a2b3c4"));
        assert_eq!(wip.short_base(), Some("1a2b3c4"));
        assert_eq!(wip.message, "Fix the parser");
        assert!(wip.is_wip());

        let named = list.get(1).unwrap();
        assert_eq!(named.kind, StashKind::Named);
        assert_eq!(named.branch.as_deref(), Some("feature/login"));
        assert_eq!(named.base, None);
        assert_eq!(named.message, "try a shorter timeout");

        let detached = list.get(2).unwrap();
        assert_eq!(detached.branch.as_deref(), Some("(no branch)"));
        assert_eq!(detached.base.as_deref(), Some("9f8e7d6"));
    }

    #[test]
    fn parses_colons_and_unicode_in_messages() {
        let list = StashList::parse("stash@{7}: On main: coréção: açúcar\n");
        let entry = list.get(7).unwrap();
        assert_eq!(entry.branch.as_deref(), Some("main"));
        assert_eq!(entry.message, "coréção: açúcar");
        assert_eq!(entry.reference(), "stash@{7}");
        assert_eq!(entry.label(), "stash@{7} coréção: açúcar");
    }

    #[test]
    fn wip_without_message_is_still_an_entry() {
        let entry = StashEntry::parse_line("stash@{3}: WIP on main: abcdef1").unwrap();
        assert_eq!(entry.base.as_deref(), Some("abcdef1"));
        assert_eq!(entry.message, "");
        assert_eq!(entry.label(), "stash@{3}");
    }

    #[test]
    fn malformed_listing_lines_are_skipped() {
        let text = "garbage\n\
stash@{x}: nope\n\
stash@{}: nope\n\
stash@{4294967296}: overflow\n\
stash@{3}: WIP on main: zzzz not a hash\n\
stash@{4}:\n";
        let list = StashList::parse(text);
        assert_eq!(list.indices(), vec![3, 4]);
        let weird = list.get(3).unwrap();
        assert_eq!(weird.base, None);
        assert_eq!(weird.message, "zzzz not a hash");
        assert_eq!(list.get(4).unwrap().message, "");
    }

    #[test]
    fn crlf_is_tolerated() {
        let list = StashList::parse("stash@{0}: WIP on main: 1a2b3c4 msg\r\nstash@{1}: On dev: other\r\n");
        assert_eq!(list.len(), 2);
        assert_eq!(list.get(0).unwrap().message, "msg");
        assert_eq!(list.get(1).unwrap().branch.as_deref(), Some("dev"));
    }

    #[test]
    fn unknown_subject_keeps_whole_text() {
        let entry = StashEntry::from_subject(2, "autosave something");
        assert_eq!(entry.kind, StashKind::Other);
        assert_eq!(entry.branch, None);
        assert_eq!(entry.message, "autosave something");
        assert_eq!(entry.subject, "autosave something");
    }

    // -- stack maintenance

    #[test]
    fn newest_and_oldest_use_the_indices() {
        let list = StashList::parse(LISTING);
        assert_eq!(list.newest().unwrap().index, 0);
        assert_eq!(list.oldest().unwrap().index, 2);
        assert!(StashList::new().newest().is_none());
    }

    #[test]
    fn remove_drops_and_renumbers() {
        let mut list = StashList::parse("stash@{0}: a\nstash@{1}: b\nstash@{2}: c\n");
        let removed = list.remove(1).unwrap();
        assert_eq!(removed.message, "b");
        assert_eq!(list.len(), 2);
        assert_eq!(list.indices(), vec![0, 1]);
        assert_eq!(list.get(1).unwrap().message, "c");
        assert!(list.remove(9).is_none());
    }

    #[test]
    fn insert_newest_shifts_the_stack() {
        let mut list = StashList::parse("stash@{0}: old\nstash@{1}: older\n");
        let entry = list.insert_newest("WIP on main: 1a2b3c4 new");
        assert_eq!(entry.index, 0);
        assert_eq!(list.indices(), vec![0, 1, 2]);
        assert_eq!(list.get(0).unwrap().message, "new");
        assert_eq!(list.get(1).unwrap().message, "old");
        assert_eq!(list.get(2).unwrap().message, "older");
    }

    #[test]
    fn find_matches_message_branch_and_subject() {
        let list = StashList::parse(LISTING);
        assert_eq!(list.find("parser").len(), 1);
        assert_eq!(list.find("FEATURE").len(), 1);
        assert_eq!(list.find("main").len(), 1);
        assert_eq!(list.find("").len(), 3);
        assert_eq!(list.find("missing").len(), 0);
    }

    #[test]
    fn clear_empties_the_stack() {
        let mut list = StashList::parse(LISTING);
        list.clear();
        assert!(list.is_empty());
        assert_eq!(list.len(), 0);
    }

    #[test]
    fn parse_reference_forms() {
        assert_eq!(parse_reference("stash@{12}"), Some(12));
        assert_eq!(parse_reference("refs/stash@{3}"), Some(3));
        assert_eq!(parse_reference("  stash@{0}  "), Some(0));
        assert_eq!(parse_reference("refs/heads/main"), None);
        assert_eq!(parse_reference("stash@{}"), None);
        assert_eq!(parse_reference("stash@{99999999999999999999}"), None);
    }

    // -- command building

    #[test]
    fn push_default_argv() {
        let argv = PushOptions::new().argv().unwrap();
        assert_eq!(argv, vec!["git", "stash", "push"]);
        assert_eq!(PushOptions::new().command().unwrap(), "git stash push");
    }

    #[test]
    fn push_message_untracked_and_index_flags() {
        let options = PushOptions::new()
            .message("fix parser")
            .include_untracked()
            .keep_index();
        assert_eq!(
            options.argv().unwrap(),
            vec![
                "git",
                "stash",
                "push",
                "-m",
                "fix parser",
                "--include-untracked",
                "--keep-index"
            ]
        );

        let staged = PushOptions::new().staged_only();
        assert_eq!(
            staged.argv().unwrap(),
            vec!["git", "stash", "push", "--staged"]
        );
    }

    #[test]
    fn push_blank_message_is_omitted() {
        let options = PushOptions::new().message("   ");
        assert_eq!(options.argv().unwrap(), vec!["git", "stash", "push"]);
    }

    #[test]
    fn push_pathspecs_go_after_double_dash() {
        let options = PushOptions::new()
            .pathspec("src/main.rs")
            .pathspec("docs/read me.md");
        assert_eq!(
            options.argv().unwrap(),
            vec!["git", "stash", "push", "--", "src/main.rs", "docs/read me.md"]
        );
    }

    #[test]
    fn push_rejects_contradictory_index_options() {
        let options = PushOptions::new().keep_index().staged_only();
        assert_eq!(options.validate(), Err(StashError::ConflictingIndexOptions));
        assert_eq!(options.argv(), Err(StashError::ConflictingIndexOptions));
        assert_eq!(
            options.command(),
            Err(StashError::ConflictingIndexOptions)
        );
    }

    #[test]
    fn push_rejects_bad_pathspecs_and_messages() {
        let empty = PushOptions::new().pathspec("");
        assert_eq!(
            empty.argv(),
            Err(StashError::InvalidPathspec(String::new()))
        );
        let nul = PushOptions::new().pathspec("a\0b");
        assert_eq!(
            nul.argv(),
            Err(StashError::InvalidPathspec("a\0b".to_string()))
        );
        let message = PushOptions::new().message("bad\0message");
        assert_eq!(message.argv(), Err(StashError::InvalidMessage));
    }

    #[test]
    fn restore_commands() {
        assert_eq!(
            RestoreOptions::pop(2).argv(),
            vec!["git", "stash", "pop", "stash@{2}"]
        );
        assert_eq!(
            RestoreOptions::apply(0).reinstate_index().argv(),
            vec!["git", "stash", "apply", "--index", "stash@{0}"]
        );
        assert_eq!(
            RestoreOptions::pop(1).command(),
            "git stash pop stash@{1}"
        );
        assert_eq!(RestoreMode::Pop.verb(), "pop");
        assert_eq!(RestoreMode::Apply.verb(), "apply");
    }

    #[test]
    fn list_drop_clear_and_show_commands() {
        assert_eq!(list_argv(), vec!["git", "stash", "list"]);
        assert_eq!(drop_argv(3), vec!["git", "stash", "drop", "stash@{3}"]);
        assert_eq!(clear_argv(), vec!["git", "stash", "clear"]);
        assert_eq!(
            ShowOptions::stat(0).argv(),
            vec!["git", "stash", "show", "--stat", "stash@{0}"]
        );
        assert_eq!(
            ShowOptions::patch(1).include_untracked().argv(),
            vec!["git", "stash", "show", "-p", "--include-untracked", "stash@{1}"]
        );
    }

    #[test]
    fn branch_command_validates_the_name() {
        assert_eq!(
            branch_argv("fix/parser", 2).unwrap(),
            vec!["git", "stash", "branch", "fix/parser", "stash@{2}"]
        );
        assert_eq!(
            branch_argv("bad name", 0),
            Err(StashError::InvalidBranchName("bad name".to_string()))
        );
    }

    #[test]
    fn branch_name_rules() {
        for good in [
            "main",
            "feature/login",
            "release/1.2",
            "fix-123",
            "user/name.with.dots",
        ] {
            assert!(valid_branch_name(good), "{good:?} should be valid");
        }
        for bad in [
            "", "-x", "a b", "a..b", "a@{b", "a~b", "a^b", "a:b", "a?b", "a*b", "a[b",
            "a\\b", "a/", "/a", "a.", ".a", "a//b", "a.lock", "a.lock/b", "a/.hidden",
            "HEAD", "@",
        ] {
            assert!(!valid_branch_name(bad), "{bad:?} should be invalid");
        }
    }

    #[test]
    fn render_argv_quotes_only_when_needed() {
        let argv = vec![
            "git".to_string(),
            "stash".to_string(),
            "push".to_string(),
            "-m".to_string(),
            "fix the parser".to_string(),
        ];
        assert_eq!(render_argv(&argv), "git stash push -m \"fix the parser\"");
        assert_eq!(render_argv(&drop_argv(0)), "git stash drop stash@{0}");
        assert_eq!(quote_arg(""), "\"\"");
        assert_eq!(quote_arg("a\"b"), "\"a\\\"b\"");
    }

    // -- outcome parsing

    #[test]
    fn push_outcome_saved() {
        let outcome = PushOutcome::parse(
            "Saved working directory and index state WIP on main: 1a2b3c4 Fix parser\n",
        );
        assert!(outcome.saved);
        assert_eq!(outcome.error, None);
        let entry = outcome.entry.unwrap();
        assert_eq!(entry.index, 0);
        assert_eq!(entry.branch.as_deref(), Some("main"));
        assert_eq!(entry.base.as_deref(), Some("1a2b3c4"));
        assert_eq!(entry.message, "Fix parser");
    }

    #[test]
    fn push_outcome_no_changes_and_error() {
        let outcome = PushOutcome::parse("No local changes to save\n");
        assert!(!outcome.saved);
        assert!(outcome.entry.is_none());

        let outcome = PushOutcome::parse("error: could not write stash\n");
        assert!(!outcome.saved);
        assert_eq!(outcome.error.as_deref(), Some("error: could not write stash"));
    }

    #[test]
    fn restore_outcome_success_drops_and_lists_files() {
        let output = "On branch main\n\
Changes not staged for commit:\n\
\tmodified:   src/main.rs\n\
\tnew file:   src/extra.rs\n\
\n\
Untracked files:\n\
\tsrc/new.rs\n\
\n\
Dropped refs/stash@{0} (83ed8f4c2b1a9d0e)\n";
        let outcome = RestoreOutcome::parse(RestoreMode::Pop, 0, output);
        assert_eq!(outcome.mode, RestoreMode::Pop);
        assert_eq!(outcome.index, 0);
        assert_eq!(outcome.branch.as_deref(), Some("main"));
        assert!(outcome.completed());
        assert!(outcome.dropped_entry());
        assert!(!outcome.needs_attention());
        assert_eq!(outcome.changed, vec!["src/main.rs", "src/extra.rs"]);
        assert_eq!(outcome.untracked, vec!["src/new.rs"]);
        let dropped = outcome.dropped.unwrap();
        assert_eq!(dropped.reference, "refs/stash@{0}");
        assert_eq!(dropped.hash, "83ed8f4c2b1a9d0e");
        assert_eq!(dropped.index(), Some(0));
    }

    #[test]
    fn restore_outcome_conflict_keeps_entry() {
        let output = "On branch main\n\
CONFLICT (content): Merge conflict in src/main.rs\n\
\n\
The stash entry is kept in case you need it again.\n";
        let outcome = RestoreOutcome::parse(RestoreMode::Pop, 0, output);
        assert!(!outcome.completed());
        assert!(outcome.kept);
        assert!(outcome.needs_attention());
        assert!(!outcome.dropped_entry());
        assert_eq!(outcome.conflicts, vec!["src/main.rs"]);
    }

    #[test]
    fn restore_outcome_error() {
        let outcome = RestoreOutcome::parse(
            RestoreMode::Pop,
            2,
            "error: Your local changes would be overwritten by merge\n",
        );
        assert_eq!(
            outcome.error.as_deref(),
            Some("error: Your local changes would be overwritten by merge")
        );
        assert!(!outcome.completed());
        assert!(outcome.needs_attention());
    }

    #[test]
    fn apply_outcome_never_drops() {
        let outcome = RestoreOutcome::parse(RestoreMode::Apply, 4, "On branch dev\n");
        assert!(outcome.completed());
        assert!(!outcome.dropped_entry());
        assert_eq!(outcome.branch.as_deref(), Some("dev"));
    }

    #[test]
    fn dropped_ref_parsing() {
        let dropped = parse_dropped("Dropped stash@{2} (abc123)").unwrap();
        assert_eq!(dropped.reference, "stash@{2}");
        assert_eq!(dropped.hash, "abc123");
        assert_eq!(dropped.index(), Some(2));
        assert_eq!(parse_drop("nothing\nDropped refs/stash@{1} (def456)\n").unwrap().hash, "def456");
        assert_eq!(parse_drop("nothing\n"), None);
        assert_eq!(parse_dropped("Dropped x"), None);
        assert_eq!(parse_dropped("Dropped x ()"), None);
        assert_eq!(parse_dropped("Dropped x ()y)"), None);
    }

    // -- diffstat

    #[test]
    fn diffstat_parses_files_and_summary() {
        let text = " src/main.rs | 10 +++++-----\n\
 logo.png    | Bin 0 -> 1234 bytes\n\
 2 files changed, 5 insertions(+), 5 deletions(-)\n";
        let stat = DiffStat::parse(text);
        assert_eq!(stat.files.len(), 2);
        assert_eq!(stat.files[0].path, "src/main.rs");
        assert_eq!(stat.files[0].changes, 10);
        assert_eq!(stat.files[0].graph, "+++++-----");
        assert_eq!(stat.files[0].insertions_shown(), 5);
        assert_eq!(stat.files[0].deletions_shown(), 5);
        assert!(!stat.files[0].is_binary());
        assert!(stat.files[1].is_binary());
        assert_eq!(stat.files[1].changes, 0);
        let summary = stat.summary.unwrap();
        assert_eq!(summary.files_changed, 2);
        assert_eq!(summary.insertions, 5);
        assert_eq!(summary.deletions, 5);
        assert_eq!(stat.total_changes(), 10);
        assert!(!stat.is_empty());
    }

    #[test]
    fn diffstat_summary_variants() {
        let only_added = DiffStatSummary::parse(" 1 file changed, 3 insertions(+)").unwrap();
        assert_eq!(only_added.files_changed, 1);
        assert_eq!(only_added.insertions, 3);
        assert_eq!(only_added.deletions, 0);

        let only_removed = DiffStatSummary::parse(" 1 file changed, 2 deletions(-)").unwrap();
        assert_eq!(only_removed.insertions, 0);
        assert_eq!(only_removed.deletions, 2);

        assert_eq!(DiffStatSummary::parse("src/main.rs | 2 +-"), None);
        assert_eq!(DiffStatSummary::parse("no numbers here"), None);
    }

    #[test]
    fn diffstat_malformed_lines_are_skipped() {
        let stat = DiffStat::parse("|\n---\nnot a diffstat\n src/x.rs | \n src/y.rs | 3\n");
        assert_eq!(stat.files.len(), 1);
        assert_eq!(stat.files[0].path, "src/y.rs");
        assert_eq!(stat.files[0].changes, 3);
        assert_eq!(stat.files[0].graph, "");
        assert!(stat.summary.is_none());
        assert!(!stat.is_empty());
        assert!(DiffStat::parse("").is_empty());
    }

    // -- robustness

    #[test]
    fn malformed_input_never_panics() {
        let samples = [
            "",
            "\r\n",
            "stash@{",
            "stash@{}",
            "stash@{0",
            "stash@{0}:",
            "stash@{-1}: x",
            "stash@{4294967296}: overflow",
            "stash@{0}: WIP on",
            "stash@{0}: WIP on main",
            "stash@{0}: WIP on main:",
            "stash@{0}: On",
            "stash@{0}: On :",
            "stash@{0}: \u{0}\u{1}é",
            "stash@{0}: WIP on a:b: c d e",
            "|",
            " | ",
            "src | 99999999999999999999 +",
            "0 files changed, , ,",
            "Dropped ",
            "Dropped x",
            "Dropped x ()",
            "Dropped x ()y)",
            "CONFLICT",
            "CONFLICT ()",
            "On branch",
            "Saved working directory and index state",
        ];
        for sample in samples {
            let list = StashList::parse(sample);
            let _ = list.newest();
            let _ = list.oldest();
            let _ = list.find("x");
            let _ = DiffStat::parse(sample);
            let _ = DiffStatSummary::parse(sample);
            let _ = FileStat::parse(sample);
            let _ = PushOutcome::parse(sample);
            let _ = RestoreOutcome::parse(RestoreMode::Pop, 0, sample);
            let _ = parse_reference(sample);
            let _ = parse_dropped(sample);
            let _ = parse_drop(sample);
        }
    }
}
