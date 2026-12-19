//! Changelist organization for the commit workflow (parity catalog RS-681).
//!
//! A *changelist* is a named local list of uncommitted edits. Splitting work
//! into lists lets one feature be committed while an unrelated experiment
//! stays in the working tree - the catalog acceptance check is "place
//! uncommitted edits in two named local lists and submit only one list".
//!
//! This module is the pure model behind that workflow. It owns the lists,
//! which file belongs to which list, which list is active, and the submit plan
//! for one list. It never runs Git and has no UI, so it is headless-testable.
//!
//! # Persisted format
//!
//! [`ChangelistSet::to_text`] and [`ChangelistSet::parse`] round-trip the model
//! through a small, line-oriented format:
//!
//! ```text
//! # rust-studio changelists 1
//! active 2
//! list 1 Default
//! comment 1 Work in progress
//! file 1 M src/main.rs
//! file 1 R src/old.rs -> src/new.rs
//! list 2 Feature
//! file 2 ? notes.txt
//! ```
//!
//! - `#` starts a comment; blank lines are ignored.
//! - `active <id>` selects the list that Submit acts on. The last one wins.
//! - `list <id> <name>` starts a list; the name is the rest of the line and
//!   must be unique (ASCII case-insensitively) and non-empty.
//! - `comment <id> <text>` attaches a commit-message draft. Repeating the
//!   command for the same list appends a newline and the next line, so a
//!   multi-line comment survives the round trip.
//! - `file <id> <status> <path>` adds a file to a list declared earlier. A
//!   rename is written `<original> -> <path>`; the first ` -> ` separates it.
//!
//! Status letters follow `git status --porcelain`: `A` added, `M` modified,
//! `D` deleted, `R` renamed, `U` conflicted and `?` untracked.
//!
//! Paths are normalized to forward slashes and a leading `./` is dropped, so a
//! workspace saved on Windows opens anywhere. A path may live in exactly one
//! list; moving it keeps its status and rename source.
//!
//! Everything is `std` only: the module is its own crate root and verifies
//! with `rustc --edition 2021 --test src/changelists.rs`.

use std::fmt;

/// Identifier of one changelist inside a [`ChangelistSet`].
pub type ChangelistId = u32;

/// Name of the list a fresh workspace starts with.
pub const DEFAULT_LIST_NAME: &str = "Default";

/// First line of the persisted text form.
pub const FORMAT_HEADER: &str = "# rust-studio changelists 1";

/// Version-control state of one changed file.
///
/// The variants mirror the porcelain status letters that a changelist header
/// shows next to a file. The exact upstream detail (`AM` vs `A `, staged vs
/// unstaged) is deliberately collapsed: a changelist cares that the file is
/// a new path, not which index holds it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FileStatus {
    /// A new path (`A`, `??`, or a copy).
    Added,
    /// Content changed (`M`).
    Modified,
    /// The path was removed (`D`).
    Deleted,
    /// The path moved from an earlier name (`R`).
    Renamed,
    /// Not tracked by version control yet (`??`).
    Untracked,
    /// Merge conflict (`UU`, `U`, ...).
    Conflicted,
}

impl FileStatus {
    /// Parse a porcelain status code.
    ///
    /// Accepts a two-column `git status --porcelain` code (` M`, `A `, `??`,
    /// `UU`, `R `) or a single letter. The index column wins over the worktree
    /// column, so `RM` is a rename and `AM` is an addition. `C` (copied) is
    /// reported as [`FileStatus::Added`] because a copy is a new path. Returns
    /// `None` for an empty or unknown code.
    pub fn parse(code: &str) -> Option<Self> {
        let mut letters = code.chars().filter(|ch| !ch.is_whitespace());
        let first = letters.next()?;
        let second = letters.next().unwrap_or(' ');
        // These two combinations mean the same thing in either column.
        if first == '?' || second == '?' {
            return Some(Self::Untracked);
        }
        if first == 'U' || second == 'U' {
            return Some(Self::Conflicted);
        }
        for letter in [first, second] {
            if letter != ' ' {
                return Self::parse_code(letter);
            }
        }
        None
    }

    /// Parse the single letter written by [`ChangelistSet::to_text`].
    pub fn parse_code(code: char) -> Option<Self> {
        match code.to_ascii_uppercase() {
            'A' | 'C' => Some(Self::Added),
            'M' => Some(Self::Modified),
            'D' => Some(Self::Deleted),
            'R' => Some(Self::Renamed),
            '?' => Some(Self::Untracked),
            'U' => Some(Self::Conflicted),
            _ => None,
        }
    }

    /// The single letter used by the persisted format.
    pub fn code(self) -> char {
        match self {
            Self::Added => 'A',
            Self::Modified => 'M',
            Self::Deleted => 'D',
            Self::Renamed => 'R',
            Self::Untracked => '?',
            Self::Conflicted => 'U',
        }
    }
}

/// One changed file inside a changelist.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangeFile {
    /// Repository-relative path with `/` separators.
    pub path: String,
    /// Current version-control state.
    pub status: FileStatus,
    /// Previous path when the file was renamed.
    pub original_path: Option<String>,
}

impl ChangeFile {
    /// Create a file entry from a path and status.
    ///
    /// The path is normalized by [`normalize_path`] but otherwise kept as
    /// written; duplicate detection happens when the file is added to a
    /// [`ChangelistSet`].
    pub fn new(path: &str, status: FileStatus) -> Self {
        Self {
            path: normalize_path(path),
            status,
            original_path: None,
        }
    }

    /// Create a renamed file entry: `original_path` was moved to `path`.
    pub fn renamed(original_path: &str, path: &str) -> Self {
        Self {
            path: normalize_path(path),
            status: FileStatus::Renamed,
            original_path: Some(normalize_path(original_path)),
        }
    }
}

/// One named list of changed files.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Changelist {
    /// Stable numeric id, unique inside its [`ChangelistSet`].
    pub id: ChangelistId,
    /// Display name, trimmed and unique (case-insensitively) in the set.
    pub name: String,
    /// Commit-message draft; may contain newlines.
    pub comment: String,
    /// Files in insertion order.
    pub files: Vec<ChangeFile>,
}

impl Changelist {
    /// True when the list holds no files.
    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    /// Find a file by path, normalizing the argument first.
    pub fn find(&self, path: &str) -> Option<&ChangeFile> {
        let wanted = normalize_path(path);
        self.files.iter().find(|file| file.path == wanted)
    }

    /// Every path in the list, in order.
    pub fn paths(&self) -> Vec<&str> {
        self.files.iter().map(|file| file.path.as_str()).collect()
    }
}

/// What Submit would commit for one changelist.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SubmitPlan {
    /// The list being submitted.
    pub list_id: ChangelistId,
    /// Its display name at planning time.
    pub name: String,
    /// Its commit-message draft.
    pub comment: String,
    /// A snapshot of its files, in list order.
    pub files: Vec<ChangeFile>,
}

impl SubmitPlan {
    /// True when there is nothing to commit.
    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    /// Paths covered by the plan.
    pub fn paths(&self) -> Vec<&str> {
        self.files.iter().map(|file| file.path.as_str()).collect()
    }
}

/// Counts returned by [`ChangelistSet::refresh`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RefreshSummary {
    /// Files whose status or rename source changed.
    pub updated: usize,
    /// Files that were not in any list and joined the active list.
    pub added: usize,
    /// Files that were in a list but are no longer changed.
    pub removed: usize,
}

/// Everything that can go wrong while organizing changelists.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChangelistError {
    /// No list carries this id.
    UnknownList(ChangelistId),
    /// No list contains this (normalized) path.
    UnknownFile(String),
    /// Another list already uses this name.
    DuplicateName(String),
    /// A list name was empty or only whitespace.
    EmptyName,
    /// Another list already owns this (normalized) path.
    DuplicatePath(String),
    /// A name, path or comment cannot be represented in the model.
    Invalid(String),
    /// The only remaining list cannot be deleted.
    LastList,
    /// Every `u32` id is taken.
    IdSpaceExhausted,
    /// The persisted text form is malformed.
    Parse {
        /// 1-based line number.
        line: usize,
        /// What was expected.
        message: String,
    },
}

impl fmt::Display for ChangelistError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownList(id) => write!(f, "unknown changelist {id}"),
            Self::UnknownFile(path) => write!(f, "`{path}` is not in any changelist"),
            Self::DuplicateName(name) => write!(f, "a changelist named `{name}` already exists"),
            Self::EmptyName => write!(f, "a changelist needs a non-empty name"),
            Self::DuplicatePath(path) => write!(f, "`{path}` is already in a changelist"),
            Self::Invalid(message) => write!(f, "{message}"),
            Self::LastList => write!(f, "the last changelist cannot be deleted"),
            Self::IdSpaceExhausted => write!(f, "no free changelist id"),
            Self::Parse { line, message } => write!(f, "line {line}: {message}"),
        }
    }
}

impl std::error::Error for ChangelistError {}

/// All local changelists of one workspace plus the active one.
///
/// The set always holds at least one list (a fresh one holds
/// [`DEFAULT_LIST_NAME`]), and [`active_id`](Self::active_id) always names a
/// list in the set. Mutators keep both invariants.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangelistSet {
    lists: Vec<Changelist>,
    active: ChangelistId,
}

impl Default for ChangelistSet {
    fn default() -> Self {
        Self::new()
    }
}

impl ChangelistSet {
    /// Create a workspace with one empty, active `Default` list.
    pub fn new() -> Self {
        Self {
            lists: vec![Changelist {
                id: 1,
                name: DEFAULT_LIST_NAME.to_string(),
                comment: String::new(),
                files: Vec::new(),
            }],
            active: 1,
        }
    }

    /// The lists, in display order.
    pub fn lists(&self) -> &[Changelist] {
        &self.lists
    }

    /// Id of the list Submit acts on.
    pub fn active_id(&self) -> ChangelistId {
        self.active
    }

    /// The active list, or `None` if the invariant was broken by a bug.
    pub fn active(&self) -> Option<&Changelist> {
        self.list(self.active)
    }

    /// Find a list by id.
    pub fn list(&self, id: ChangelistId) -> Option<&Changelist> {
        self.lists.iter().find(|list| list.id == id)
    }

    /// Find a list by name (ASCII case-insensitive).
    pub fn list_by_name(&self, name: &str) -> Option<&Changelist> {
        self.lists
            .iter()
            .find(|list| list.name.eq_ignore_ascii_case(name.trim()))
    }

    /// Make `id` the list Submit acts on.
    pub fn set_active(&mut self, id: ChangelistId) -> Result<(), ChangelistError> {
        if self.list(id).is_none() {
            return Err(ChangelistError::UnknownList(id));
        }
        self.active = id;
        Ok(())
    }

    /// Create a list and return its id.
    ///
    /// The new list does not become active; call [`set_active`](Self::set_active)
    /// to switch. The name is trimmed and must be non-empty and unique
    /// (ASCII case-insensitively).
    pub fn create(&mut self, name: &str) -> Result<ChangelistId, ChangelistError> {
        let name = self.unique_name(name, None)?;
        let id = self.fresh_id()?;
        self.lists.push(Changelist {
            id,
            name,
            comment: String::new(),
            files: Vec::new(),
        });
        Ok(id)
    }

    /// Rename a list, keeping ids and files untouched.
    pub fn rename(&mut self, id: ChangelistId, name: &str) -> Result<(), ChangelistError> {
        let name = self.unique_name(name, Some(id))?;
        let list = self
            .lists
            .iter_mut()
            .find(|list| list.id == id)
            .ok_or(ChangelistError::UnknownList(id))?;
        list.name = name;
        Ok(())
    }

    /// Replace a list's commit-message draft. Newlines are allowed and are
    /// encoded by the persisted format.
    pub fn set_comment(&mut self, id: ChangelistId, comment: &str) -> Result<(), ChangelistError> {
        let list = self
            .lists
            .iter_mut()
            .find(|list| list.id == id)
            .ok_or(ChangelistError::UnknownList(id))?;
        list.comment = comment.to_string();
        Ok(())
    }

    /// Delete a list, moving its files into a surviving list.
    ///
    /// Files move to the active list when a different list is deleted, and to
    /// the first remaining list when the active one is deleted (which then
    /// becomes active). The last list cannot be deleted.
    pub fn delete(&mut self, id: ChangelistId) -> Result<(), ChangelistError> {
        if self.lists.len() == 1 {
            return Err(ChangelistError::LastList);
        }
        let index = self
            .lists
            .iter()
            .position(|list| list.id == id)
            .ok_or(ChangelistError::UnknownList(id))?;
        let removed = self.lists.remove(index);
        let destination = if self.active == id {
            // The first surviving list; the set is non-empty here.
            self.lists.first().map(|list| list.id).unwrap_or(self.active)
        } else {
            self.active
        };
        if let Some(target) = self.lists.iter_mut().find(|list| list.id == destination) {
            target.files.extend(removed.files);
        }
        if self.active == id {
            self.active = destination;
        }
        Ok(())
    }

    /// Add a file to a list.
    ///
    /// Fails when the path is empty or contains a line break, is already owned
    /// by any list, or the list id is unknown.
    pub fn add_file(
        &mut self,
        id: ChangelistId,
        file: ChangeFile,
    ) -> Result<(), ChangelistError> {
        validate_path(&file.path)?;
        if self.owner(&file.path).is_some() {
            return Err(ChangelistError::DuplicatePath(file.path));
        }
        let list = self
            .lists
            .iter_mut()
            .find(|list| list.id == id)
            .ok_or(ChangelistError::UnknownList(id))?;
        list.files.push(file);
        Ok(())
    }

    /// Move a file to another list, keeping its status and rename source.
    ///
    /// Moving a file to the list that already owns it is a no-op.
    pub fn move_file(&mut self, path: &str, to: ChangelistId) -> Result<(), ChangelistError> {
        let path = normalize_path(path);
        if self.list(to).is_none() {
            return Err(ChangelistError::UnknownList(to));
        }
        let (from_index, file_index) = self
            .lists
            .iter()
            .enumerate()
            .find_map(|(list_index, list)| {
                list.files
                    .iter()
                    .position(|file| file.path == path)
                    .map(|file_index| (list_index, file_index))
            })
            .ok_or_else(|| ChangelistError::UnknownFile(path.clone()))?;
        if self.lists[from_index].id == to {
            return Ok(());
        }
        let file = self.lists[from_index].files.remove(file_index);
        if let Some(target) = self.lists.iter_mut().find(|list| list.id == to) {
            target.files.push(file);
        }
        Ok(())
    }

    /// Remove a file from whichever list owns it and return it.
    pub fn remove_file(&mut self, path: &str) -> Result<ChangeFile, ChangelistError> {
        let path = normalize_path(path);
        let (list_index, file_index) = self
            .lists
            .iter()
            .enumerate()
            .find_map(|(list_index, list)| {
                list.files
                    .iter()
                    .position(|file| file.path == path)
                    .map(|file_index| (list_index, file_index))
            })
            .ok_or_else(|| ChangelistError::UnknownFile(path.clone()))?;
        Ok(self.lists[list_index].files.remove(file_index))
    }

    /// The list owning `path`, if any.
    pub fn owner(&self, path: &str) -> Option<ChangelistId> {
        let wanted = normalize_path(path);
        self.lists
            .iter()
            .find(|list| list.files.iter().any(|file| file.path == wanted))
            .map(|list| list.id)
    }

    /// The list and file entry owning `path`, if any.
    pub fn file(&self, path: &str) -> Option<(&Changelist, &ChangeFile)> {
        let wanted = normalize_path(path);
        self.lists.iter().find_map(|list| {
            list.files
                .iter()
                .find(|file| file.path == wanted)
                .map(|file| (list, file))
        })
    }

    /// Total number of files across every list.
    pub fn total_files(&self) -> usize {
        self.lists.iter().map(|list| list.files.len()).sum()
    }

    /// Build the submit plan for one list.
    ///
    /// The plan is a snapshot: later edits to the set do not change it. It may
    /// be empty, which means there is nothing to commit for that list.
    pub fn submit_plan(&self, id: ChangelistId) -> Result<SubmitPlan, ChangelistError> {
        let list = self
            .list(id)
            .ok_or(ChangelistError::UnknownList(id))?;
        Ok(SubmitPlan {
            list_id: list.id,
            name: list.name.clone(),
            comment: list.comment.clone(),
            files: list.files.clone(),
        })
    }

    /// Submit plan of the active list, or `None` if the invariant was broken.
    pub fn active_submit_plan(&self) -> Option<SubmitPlan> {
        self.submit_plan(self.active).ok()
    }

    /// Reconcile the lists with a fresh set of changed files.
    ///
    /// This is what happens after the IDE re-reads version-control status:
    /// files that still exist keep their list and position but take the new
    /// status and rename source; new files join the active list; files that
    /// are no longer changed are dropped. Duplicate paths in `files` keep the
    /// last entry.
    pub fn refresh(&mut self, files: Vec<ChangeFile>) -> RefreshSummary {
        // Last entry wins, matching the "current state" semantics.
        let mut incoming: Vec<ChangeFile> = Vec::new();
        for file in files {
            if let Some(slot) = incoming.iter_mut().find(|known| known.path == file.path) {
                *slot = file;
            } else {
                incoming.push(file);
            }
        }

        let mut summary = RefreshSummary::default();
        for list in &mut self.lists {
            let mut kept = Vec::with_capacity(list.files.len());
            for mut existing in list.files.drain(..) {
                if let Some(position) = incoming
                    .iter()
                    .position(|fresh| fresh.path == existing.path)
                {
                    let fresh = incoming.remove(position);
                    if fresh.status != existing.status
                        || fresh.original_path != existing.original_path
                    {
                        summary.updated += 1;
                    }
                    existing.status = fresh.status;
                    existing.original_path = fresh.original_path;
                    kept.push(existing);
                } else {
                    summary.removed += 1;
                }
            }
            list.files = kept;
        }

        summary.added = incoming.len();
        let active = self.active;
        if !incoming.is_empty() {
            if let Some(list) = self.lists.iter_mut().find(|list| list.id == active) {
                list.files.extend(incoming);
            }
        }
        summary
    }

    /// Render the whole set in the persisted text format.
    ///
    /// Lists and their files keep their order. The output always reparses to
    /// an equal set.
    pub fn to_text(&self) -> String {
        let mut out = String::new();
        out.push_str(FORMAT_HEADER);
        out.push('\n');
        out.push_str(&format!("active {}\n", self.active));
        for list in &self.lists {
            out.push_str(&format!("list {} {}\n", list.id, list.name));
            if !list.comment.is_empty() {
                for segment in list.comment.split('\n') {
                    out.push_str(&format!("comment {} {}\n", list.id, segment));
                }
            }
            for file in &list.files {
                match &file.original_path {
                    Some(original) => out.push_str(&format!(
                        "file {} {} {} -> {}\n",
                        list.id,
                        file.status.code(),
                        original,
                        file.path
                    )),
                    None => out.push_str(&format!(
                        "file {} {} {}\n",
                        list.id,
                        file.status.code(),
                        file.path
                    )),
                }
            }
        }
        out
    }

    /// Parse the persisted text format.
    ///
    /// An empty or comment-only document yields a fresh workspace. Every
    /// malformed line is reported with its 1-based line number; no input can
    /// panic.
    pub fn parse(text: &str) -> Result<Self, ChangelistError> {
        let mut lists: Vec<Changelist> = Vec::new();
        let mut active: Option<(ChangelistId, usize)> = None;

        for (index, raw) in text.lines().enumerate() {
            let line_number = index + 1;
            let line = raw.trim_end_matches('\r');
            if line.trim().is_empty() || line.trim_start().starts_with('#') {
                continue;
            }
            let mut head = line.splitn(2, char::is_whitespace);
            let command = head.next().unwrap_or("");
            let rest = head.next().unwrap_or("");
            match command {
                "active" => {
                    let id = parse_id(rest, line_number)?;
                    active = Some((id, line_number));
                }
                "list" => {
                    let mut parts = rest.splitn(2, char::is_whitespace);
                    let id = parse_id(parts.next().unwrap_or(""), line_number)?;
                    let name = parts.next().unwrap_or("").trim();
                    if name.is_empty() {
                        return Err(ChangelistError::Parse {
                            line: line_number,
                            message: "list name is empty".to_string(),
                        });
                    }
                    if lists.iter().any(|list| list.id == id) {
                        return Err(ChangelistError::Parse {
                            line: line_number,
                            message: format!("duplicate list id {id}"),
                        });
                    }
                    if lists
                        .iter()
                        .any(|list| list.name.eq_ignore_ascii_case(name))
                    {
                        return Err(ChangelistError::Parse {
                            line: line_number,
                            message: format!("duplicate list name `{name}`"),
                        });
                    }
                    lists.push(Changelist {
                        id,
                        name: name.to_string(),
                        comment: String::new(),
                        files: Vec::new(),
                    });
                }
                "comment" => {
                    let mut parts = rest.splitn(2, char::is_whitespace);
                    let id = parse_id(parts.next().unwrap_or(""), line_number)?;
                    let segment = parts.next().unwrap_or("");
                    let list = lists
                        .iter_mut()
                        .find(|list| list.id == id)
                        .ok_or_else(|| ChangelistError::Parse {
                            line: line_number,
                            message: format!("comment for unknown list {id}"),
                        })?;
                    if list.comment.is_empty() {
                        list.comment.push_str(segment);
                    } else {
                        list.comment.push('\n');
                        list.comment.push_str(segment);
                    }
                }
                "file" => {
                    let mut parts = rest.splitn(3, char::is_whitespace);
                    let id = parse_id(parts.next().unwrap_or(""), line_number)?;
                    let code = parts.next().unwrap_or("").trim();
                    let path_text = parts.next().unwrap_or("").trim();
                    let status = code
                        .chars()
                        .next()
                        .and_then(FileStatus::parse_code)
                        .ok_or_else(|| ChangelistError::Parse {
                            line: line_number,
                            message: format!("unknown file status `{code}`"),
                        })?;
                    if path_text.is_empty() {
                        return Err(ChangelistError::Parse {
                            line: line_number,
                            message: "file path is empty".to_string(),
                        });
                    }
                    let (original_path, path) = match path_text.split_once(" -> ") {
                        Some((original, path)) => {
                            (Some(normalize_path(original)), normalize_path(path))
                        }
                        None => (None, normalize_path(path_text)),
                    };
                    validate_path(&path).map_err(|error| ChangelistError::Parse {
                        line: line_number,
                        message: error.to_string(),
                    })?;
                    if lists
                        .iter()
                        .any(|list| list.files.iter().any(|file| file.path == path))
                    {
                        return Err(ChangelistError::Parse {
                            line: line_number,
                            message: format!("duplicate file path `{path}`"),
                        });
                    }
                    let list = lists
                        .iter_mut()
                        .find(|list| list.id == id)
                        .ok_or_else(|| ChangelistError::Parse {
                            line: line_number,
                            message: format!("file for unknown list {id}"),
                        })?;
                    list.files.push(ChangeFile {
                        path,
                        status,
                        original_path,
                    });
                }
                other => {
                    return Err(ChangelistError::Parse {
                        line: line_number,
                        message: format!("unknown command `{other}`"),
                    });
                }
            }
        }

        if lists.is_empty() {
            if let Some((id, line)) = active {
                return Err(ChangelistError::Parse {
                    line,
                    message: format!("active list {id} does not exist"),
                });
            }
            return Ok(Self::new());
        }
        let active = match active {
            Some((id, _)) if lists.iter().any(|list| list.id == id) => id,
            Some((id, line)) => {
                return Err(ChangelistError::Parse {
                    line,
                    message: format!("active list {id} does not exist"),
                });
            }
            None => lists.first().map(|list| list.id).unwrap_or(1),
        };
        Ok(Self { lists, active })
    }

    /// Name after trimming and checking emptiness/uniqueness.
    ///
    /// `except` is the list being renamed, which may keep its own name.
    fn unique_name(
        &self,
        name: &str,
        except: Option<ChangelistId>,
    ) -> Result<String, ChangelistError> {
        let name = name.trim();
        if name.is_empty() {
            return Err(ChangelistError::EmptyName);
        }
        if name.contains('\n') || name.contains('\r') {
            return Err(ChangelistError::Invalid(format!(
                "changelist name {name:?} contains a line break"
            )));
        }
        let clash = self.lists.iter().any(|list| {
            Some(list.id) != except && list.name.eq_ignore_ascii_case(name)
        });
        if clash {
            return Err(ChangelistError::DuplicateName(name.to_string()));
        }
        Ok(name.to_string())
    }

    /// Smallest unused positive id.
    fn fresh_id(&self) -> Result<ChangelistId, ChangelistError> {
        let mut id = 1u32;
        loop {
            if self.list(id).is_none() {
                return Ok(id);
            }
            id = id
                .checked_add(1)
                .ok_or(ChangelistError::IdSpaceExhausted)?;
        }
    }
}

/// Normalize a path for identity comparisons.
///
/// Backslashes become `/`, surrounding whitespace is trimmed, and repeated
/// leading `./` is dropped. Nothing else is canonicalized: `a//b` and `a/b`
/// stay distinct on purpose, because guessing how a build system collapses
/// them would hide real path bugs.
pub fn normalize_path(path: &str) -> String {
    let mut normalized = path.trim().replace('\\', "/");
    while let Some(rest) = normalized.strip_prefix("./") {
        if rest.is_empty() {
            break;
        }
        normalized = rest.to_string();
    }
    normalized
}

/// Reject paths the line-oriented format cannot represent.
fn validate_path(path: &str) -> Result<(), ChangelistError> {
    if path.is_empty() {
        return Err(ChangelistError::Invalid(
            "changelist path is empty".to_string(),
        ));
    }
    if path.contains('\n') || path.contains('\r') {
        return Err(ChangelistError::Invalid(format!(
            "changelist path {path:?} contains a line break"
        )));
    }
    Ok(())
}

/// Parse a numeric list id from one field of a persisted line.
fn parse_id(text: &str, line: usize) -> Result<ChangelistId, ChangelistError> {
    text.trim()
        .parse::<u32>()
        .map_err(|_| ChangelistError::Parse {
            line,
            message: format!("expected a numeric list id, found `{}`", text.trim()),
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "\
# rust-studio changelists 1
active 2
list 1 Default
comment 1 WIP: parser cleanup
file 1 M src/main.rs
file 1 D src/old.rs
list 2 Feature
comment 2 Add changelists
comment 2 second line
file 2 A src/changelists.rs
file 2 R src/legacy.rs -> src/new.rs
file 2 ? notes.txt
";

    fn sample_set() -> ChangelistSet {
        ChangelistSet::parse(SAMPLE).expect("sample parses")
    }

    #[test]
    fn new_workspace_has_one_active_default_list() {
        let set = ChangelistSet::new();
        assert_eq!(set.lists().len(), 1);
        assert_eq!(set.active_id(), 1);
        assert_eq!(set.active().map(|list| list.name.as_str()), Some(DEFAULT_LIST_NAME));
        assert_eq!(set.total_files(), 0);
    }

    #[test]
    fn create_adds_a_list_without_stealing_active() {
        let mut set = ChangelistSet::new();
        let feature = set.create("Feature").unwrap();
        assert_eq!(feature, 2);
        assert_eq!(set.active_id(), 1);
        assert_eq!(set.lists().len(), 2);
        assert_eq!(set.list(feature).map(|list| list.name.as_str()), Some("Feature"));
    }

    #[test]
    fn create_rejects_empty_and_duplicate_names() {
        let mut set = ChangelistSet::new();
        set.create("Feature").unwrap();
        assert_eq!(set.create("  "), Err(ChangelistError::EmptyName));
        assert_eq!(
            set.create("Feature"),
            Err(ChangelistError::DuplicateName("Feature".to_string()))
        );
        assert_eq!(
            set.create("feature"),
            Err(ChangelistError::DuplicateName("feature".to_string()))
        );
    }

    #[test]
    fn set_active_requires_a_known_list() {
        let mut set = ChangelistSet::new();
        let second = set.create("Second").unwrap();
        set.set_active(second).unwrap();
        assert_eq!(set.active_id(), second);
        assert_eq!(set.set_active(99), Err(ChangelistError::UnknownList(99)));
    }

    #[test]
    fn rename_updates_the_name_and_rejects_collisions() {
        let mut set = ChangelistSet::new();
        let second = set.create("Second").unwrap();
        set.rename(second, "Second Work").unwrap();
        assert_eq!(set.list(second).map(|list| list.name.as_str()), Some("Second Work"));
        assert_eq!(
            set.rename(second, "Default"),
            Err(ChangelistError::DuplicateName("Default".to_string()))
        );
        assert_eq!(set.rename(second, " "), Err(ChangelistError::EmptyName));
        assert_eq!(set.rename(99, "X"), Err(ChangelistError::UnknownList(99)));
        // Renaming to its own name is allowed.
        set.rename(second, "Second Work").unwrap();
    }

    #[test]
    fn delete_moves_files_to_the_active_list() {
        let mut set = ChangelistSet::new();
        let second = set.create("Second").unwrap();
        set.add_file(second, ChangeFile::new("a.rs", FileStatus::Modified))
            .unwrap();

        set.delete(second).unwrap();

        assert_eq!(set.lists().len(), 1);
        assert_eq!(set.owner("a.rs"), Some(1));
    }

    #[test]
    fn deleting_the_active_list_repoints_to_a_survivor() {
        let mut set = ChangelistSet::new();
        let second = set.create("Second").unwrap();
        set.add_file(second, ChangeFile::new("a.rs", FileStatus::Modified))
            .unwrap();
        set.set_active(second).unwrap();

        set.delete(second).unwrap();

        assert_eq!(set.active_id(), 1);
        assert_eq!(set.owner("a.rs"), Some(1));
    }

    #[test]
    fn delete_refuses_the_last_list() {
        let mut set = ChangelistSet::new();
        assert_eq!(set.delete(1), Err(ChangelistError::LastList));
        assert_eq!(set.delete(99), Err(ChangelistError::LastList));
    }

    #[test]
    fn add_file_rejects_duplicate_paths_across_lists() {
        let mut set = ChangelistSet::new();
        let second = set.create("Second").unwrap();
        set.add_file(1, ChangeFile::new("a.rs", FileStatus::Modified))
            .unwrap();
        assert_eq!(
            set.add_file(second, ChangeFile::new("a.rs", FileStatus::Added)),
            Err(ChangelistError::DuplicatePath("a.rs".to_string()))
        );
        assert_eq!(
            set.add_file(99, ChangeFile::new("b.rs", FileStatus::Added)),
            Err(ChangelistError::UnknownList(99))
        );
    }

    #[test]
    fn add_file_normalizes_windows_paths() {
        let mut set = ChangelistSet::new();
        set.add_file(
            1,
            ChangeFile::new(r"src\main\java\App.kt", FileStatus::Modified),
        )
        .unwrap();

        assert_eq!(set.owner("src/main/java/App.kt"), Some(1));
        assert_eq!(set.owner("./src/main/java/App.kt"), Some(1));
        assert_eq!(
            set.file("src/main/java/App.kt").map(|(_, file)| file.path.as_str()),
            Some("src/main/java/App.kt")
        );
    }

    #[test]
    fn add_file_rejects_unusable_paths() {
        let mut set = ChangelistSet::new();
        assert!(matches!(
            set.add_file(1, ChangeFile::new("", FileStatus::Modified)),
            Err(ChangelistError::Invalid(_))
        ));
        let mut file = ChangeFile::new("ok.rs", FileStatus::Modified);
        file.path = "bad\npath.rs".to_string();
        assert!(matches!(
            set.add_file(1, file),
            Err(ChangelistError::Invalid(_))
        ));
    }

    #[test]
    fn move_file_moves_between_lists() {
        let mut set = ChangelistSet::new();
        let second = set.create("Second").unwrap();
        set.add_file(1, ChangeFile::new("a.rs", FileStatus::Modified))
            .unwrap();

        set.move_file("a.rs", second).unwrap();

        assert_eq!(set.owner("a.rs"), Some(second));
        assert_eq!(set.file("a.rs").map(|(_, file)| file.status), Some(FileStatus::Modified));
        // Moving within the owning list is a no-op.
        set.move_file("a.rs", second).unwrap();
        assert_eq!(set.total_files(), 1);
    }

    #[test]
    fn move_file_reports_unknown_inputs() {
        let mut set = ChangelistSet::new();
        let second = set.create("Second").unwrap();
        assert_eq!(
            set.move_file("missing.rs", second),
            Err(ChangelistError::UnknownFile("missing.rs".to_string()))
        );
        set.add_file(1, ChangeFile::new("a.rs", FileStatus::Modified))
            .unwrap();
        assert_eq!(
            set.move_file("a.rs", 99),
            Err(ChangelistError::UnknownList(99))
        );
    }

    #[test]
    fn remove_file_returns_it_and_updates_owner() {
        let mut set = ChangelistSet::new();
        set.add_file(1, ChangeFile::new("a.rs", FileStatus::Deleted))
            .unwrap();

        let removed = set.remove_file("a.rs").unwrap();

        assert_eq!(removed.path, "a.rs");
        assert_eq!(removed.status, FileStatus::Deleted);
        assert_eq!(set.owner("a.rs"), None);
        assert_eq!(
            set.remove_file("a.rs"),
            Err(ChangelistError::UnknownFile("a.rs".to_string()))
        );
    }

    #[test]
    fn submit_plan_contains_only_the_chosen_list() {
        let set = sample_set();
        let plan = set.submit_plan(2).unwrap();
        assert_eq!(plan.list_id, 2);
        assert_eq!(plan.name, "Feature");
        assert_eq!(plan.comment, "Add changelists\nsecond line");
        assert_eq!(
            plan.paths(),
            vec!["src/changelists.rs", "src/new.rs", "notes.txt"]
        );
        assert!(!plan.is_empty());
        assert_eq!(
            set.submit_plan(99),
            Err(ChangelistError::UnknownList(99))
        );
    }

    #[test]
    fn active_submit_plan_follows_active() {
        let mut set = sample_set();
        assert_eq!(set.active_submit_plan().unwrap().list_id, 2);
        set.set_active(1).unwrap();
        assert_eq!(set.active_submit_plan().unwrap().list_id, 1);
    }

    #[test]
    fn empty_list_plan_is_empty() {
        let set = ChangelistSet::new();
        let plan = set.submit_plan(1).unwrap();
        assert!(plan.is_empty());
        assert!(plan.paths().is_empty());
    }

    #[test]
    fn text_round_trip() {
        let set = sample_set();
        assert_eq!(set.lists().len(), 2);
        assert_eq!(set.active_id(), 2);
        assert_eq!(set.list(1).map(|list| list.comment.as_str()), Some("WIP: parser cleanup"));
        assert_eq!(
            set.list(2).map(|list| list.comment.as_str()),
            Some("Add changelists\nsecond line")
        );
        let text = set.to_text();
        assert!(text.starts_with(FORMAT_HEADER));
        let reparsed = ChangelistSet::parse(&text).expect("round trip parses");
        assert_eq!(set, reparsed);
    }

    #[test]
    fn text_round_trip_after_mutations() {
        let mut set = ChangelistSet::new();
        let second = set.create("Second").unwrap();
        set.set_active(second).unwrap();
        set.set_comment(second, "line one\n\nline three ").unwrap();
        set.add_file(second, ChangeFile::renamed("old/A.kt", "new/A.kt"))
            .unwrap();
        set.add_file(1, ChangeFile::new(r"src\Main.kt", FileStatus::Conflicted))
            .unwrap();

        let reparsed = ChangelistSet::parse(&set.to_text()).unwrap();

        assert_eq!(set, reparsed);
        assert_eq!(
            reparsed.list(second).map(|list| list.comment.as_str()),
            Some("line one\n\nline three ")
        );
    }

    #[test]
    fn parse_accepts_crlf_and_comments() {
        let set = ChangelistSet::parse(
            "# a note\r\n\r\nlist 1 Mine\r\nfile 1 M a.rs\r\nactive 1\r\n",
        )
        .unwrap();
        assert_eq!(set.active_id(), 1);
        assert_eq!(set.list(1).unwrap().paths(), vec!["a.rs"]);
    }

    #[test]
    fn parse_empty_document_gives_default_workspace() {
        assert_eq!(ChangelistSet::parse(""), Ok(ChangelistSet::new()));
        assert_eq!(
            ChangelistSet::parse("# only a comment\n\n"),
            Ok(ChangelistSet::new())
        );
    }

    #[test]
    fn parse_rejects_unknown_command() {
        assert!(matches!(
            ChangelistSet::parse("bogus 1"),
            Err(ChangelistError::Parse { line: 1, .. })
        ));
    }

    #[test]
    fn parse_rejects_bad_status() {
        let error = ChangelistSet::parse("list 1 A\nfile 1 X a.rs").unwrap_err();
        assert!(matches!(error, ChangelistError::Parse { line: 2, .. }));
        assert!(error.to_string().contains("X"));
    }

    #[test]
    fn parse_rejects_file_for_unknown_list() {
        assert!(matches!(
            ChangelistSet::parse("list 1 A\nfile 2 M a.rs"),
            Err(ChangelistError::Parse { line: 2, .. })
        ));
    }

    #[test]
    fn parse_rejects_duplicate_paths() {
        assert!(matches!(
            ChangelistSet::parse("list 1 A\nlist 2 B\nfile 1 M a.rs\nfile 2 M a.rs"),
            Err(ChangelistError::Parse { line: 4, .. })
        ));
    }

    #[test]
    fn parse_rejects_duplicate_list_id_and_name() {
        assert!(matches!(
            ChangelistSet::parse("list 1 A\nlist 1 B"),
            Err(ChangelistError::Parse { line: 2, .. })
        ));
        assert!(matches!(
            ChangelistSet::parse("list 1 A\nlist 2 a"),
            Err(ChangelistError::Parse { line: 2, .. })
        ));
    }

    #[test]
    fn parse_rejects_unknown_active_list() {
        assert!(matches!(
            ChangelistSet::parse("active 9\nlist 1 A"),
            Err(ChangelistError::Parse { line: 1, .. })
        ));
        assert!(matches!(
            ChangelistSet::parse("active 9"),
            Err(ChangelistError::Parse { line: 1, .. })
        ));
    }

    #[test]
    fn parse_rejects_empty_path_and_bad_id() {
        assert!(matches!(
            ChangelistSet::parse("list 1 A\nfile 1 M"),
            Err(ChangelistError::Parse { line: 2, .. })
        ));
        assert!(matches!(
            ChangelistSet::parse("list x A"),
            Err(ChangelistError::Parse { line: 1, .. })
        ));
    }

    #[test]
    fn file_status_parses_porcelain_codes() {
        assert_eq!(FileStatus::parse(" M"), Some(FileStatus::Modified));
        assert_eq!(FileStatus::parse("M "), Some(FileStatus::Modified));
        assert_eq!(FileStatus::parse("MM"), Some(FileStatus::Modified));
        assert_eq!(FileStatus::parse("A "), Some(FileStatus::Added));
        assert_eq!(FileStatus::parse("AM"), Some(FileStatus::Added));
        assert_eq!(FileStatus::parse("??"), Some(FileStatus::Untracked));
        assert_eq!(FileStatus::parse("UU"), Some(FileStatus::Conflicted));
        assert_eq!(FileStatus::parse("U "), Some(FileStatus::Conflicted));
        assert_eq!(FileStatus::parse("R "), Some(FileStatus::Renamed));
        assert_eq!(FileStatus::parse(" D"), Some(FileStatus::Deleted));
        assert_eq!(FileStatus::parse("C "), Some(FileStatus::Added));
        assert_eq!(FileStatus::parse("M"), Some(FileStatus::Modified));
        assert_eq!(FileStatus::parse(""), None);
        assert_eq!(FileStatus::parse("  "), None);
        assert_eq!(FileStatus::parse("Z"), None);
    }

    #[test]
    fn file_status_code_round_trips() {
        for status in [
            FileStatus::Added,
            FileStatus::Modified,
            FileStatus::Deleted,
            FileStatus::Renamed,
            FileStatus::Untracked,
            FileStatus::Conflicted,
        ] {
            assert_eq!(FileStatus::parse_code(status.code()), Some(status));
        }
    }

    #[test]
    fn refresh_reconciles_while_keeping_assignments() {
        let mut set = ChangelistSet::new();
        let second = set.create("Second").unwrap();
        set.add_file(second, ChangeFile::new("keep.rs", FileStatus::Modified))
            .unwrap();
        set.add_file(1, ChangeFile::new("gone.rs", FileStatus::Modified))
            .unwrap();

        let summary = set.refresh(vec![
            ChangeFile::new("keep.rs", FileStatus::Deleted),
            ChangeFile::new("new.rs", FileStatus::Added),
        ]);

        assert_eq!(
            summary,
            RefreshSummary {
                updated: 1,
                added: 1,
                removed: 1
            }
        );
        assert_eq!(set.owner("keep.rs"), Some(second));
        assert_eq!(set.owner("new.rs"), Some(1));
        assert_eq!(set.owner("gone.rs"), None);
        assert_eq!(
            set.file("keep.rs").map(|(_, file)| file.status),
            Some(FileStatus::Deleted)
        );
    }

    #[test]
    fn refresh_keeps_the_last_duplicate() {
        let mut set = ChangelistSet::new();
        let summary = set.refresh(vec![
            ChangeFile::new("a.rs", FileStatus::Modified),
            ChangeFile::new("a.rs", FileStatus::Deleted),
        ]);
        assert_eq!(summary.added, 1);
        assert_eq!(
            set.file("a.rs").map(|(_, file)| file.status),
            Some(FileStatus::Deleted)
        );
    }

    #[test]
    fn rename_source_survives_text_round_trip() {
        let mut set = ChangelistSet::new();
        set.add_file(1, ChangeFile::renamed("old/A.kt", "new/A.kt"))
            .unwrap();
        let reparsed = ChangelistSet::parse(&set.to_text()).unwrap();
        let (_, file) = reparsed.file("new/A.kt").unwrap();
        assert_eq!(file.status, FileStatus::Renamed);
        assert_eq!(file.original_path.as_deref(), Some("old/A.kt"));
    }

    #[test]
    fn unicode_names_paths_and_comments_round_trip() {
        let mut set = ChangelistSet::new();
        let id = set.create("Функция 🚀").unwrap();
        set.add_file(
            id,
            ChangeFile::new("app/src/main/kotlin/Ünïcode.kt", FileStatus::Added),
        )
        .unwrap();
        set.set_comment(id, "메모 ✓").unwrap();

        assert_eq!(ChangelistSet::parse(&set.to_text()).unwrap(), set);
    }

    #[test]
    fn list_by_name_is_case_insensitive() {
        let set = sample_set();
        assert_eq!(set.list_by_name("feature").map(|list| list.id), Some(2));
        assert_eq!(set.list_by_name(" missing "), None);
    }

    #[test]
    fn normalize_path_only_does_documented_rewrites() {
        assert_eq!(normalize_path(r" a\b\c "), "a/b/c");
        assert_eq!(normalize_path("./src/Main.kt"), "src/Main.kt");
        assert_eq!(normalize_path(".//src/Main.kt"), "/src/Main.kt");
        assert_eq!(normalize_path("a//b"), "a//b");
        assert_eq!(normalize_path("./"), "./");
    }

    #[test]
    fn parse_never_panics_on_truncated_or_garbage_input() {
        // Every prefix of a realistic document, plus hostile fragments.
        for (index, _) in SAMPLE.char_indices() {
            let _ = ChangelistSet::parse(&SAMPLE[..index]);
        }
        for garbage in [
            "",
            "#",
            "active",
            "active x",
            "active 4294967295",
            "list",
            "list 1",
            "list 1 A\nfile 1",
            "list 1 A\nfile 1 M a",
            "list 1 A\r\nfile 1 R a -> ",
            "list 1 A\nfile 1 ? ???",
            "list 4294967295 A\nactive 4294967295",
            "list 4294967295 A\nlist 4294967295 B",
            "file 1 M a",
            "comment 1 x",
            "\u{0}\u{1}\u{2}",
            "list 1 A\nfile 1 M \u{0}",
        ] {
            let _ = ChangelistSet::parse(garbage);
        }
    }

    #[test]
    fn every_parsed_prefix_round_trips() {
        for (index, _) in SAMPLE.char_indices() {
            if let Ok(set) = ChangelistSet::parse(&SAMPLE[..index]) {
                let reparsed = ChangelistSet::parse(&set.to_text()).expect("round trip");
                assert_eq!(set, reparsed, "prefix {index} did not round trip");
            }
        }
    }
}
