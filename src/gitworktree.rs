//! Git worktree management model.
//!
//! `git worktree list --porcelain` prints one block per worktree, blocks
//! separated by a blank line:
//!
//! ```text
//! worktree C:/dev/app
//! HEAD 9f2c1a4d3e5b6c7d8e9f0a1b2c3d4e5f6a7b8c9d
//! branch refs/heads/main
//!
//! worktree C:/dev/app-feature
//! HEAD 1a2b3c4d5e6f7a8b9c0d1e2f3a4b5c6d7e8f9a0b
//! branch refs/heads/feature/login
//! locked index.lock present
//!
//! worktree C:/dev/app-detached
//! HEAD 0123456789abcdef0123456789abcdef01234567
//! detached
//!
//! worktree C:/dev/app-bare
//! bare
//! ```
//!
//! Every block starts with `worktree <path>`. `HEAD <object>` and
//! `branch <ref>` describe what is checked out, while `bare`, `detached`,
//! `locked [<reason>]` and `prunable [<reason>]` are flags; `locked` and
//! `prunable` may carry a reason after a space on the same line. Git lists
//! the main worktree first, so the first parsed entry is the primary
//! checkout and the rest are linked worktrees.
//!
//! Parsing is line oriented and tolerates CRLF. Unknown attributes are
//! ignored so a newer Git cannot break the model, and a block without a
//! usable `worktree` path is dropped instead of panicking.
//!
//! On top of the parser the module plans the three management operations as
//! data ([`AddPlan`], [`RemovePlan`], [`PrunePlan`]) so the UI can show the
//! exact command before running it. The planner never touches the file
//! system or a repository itself.

use std::fmt;

/// Length of the abbreviated commit hash shown in the UI.
const SHORT_LEN: usize = 7;

/// Prefix Git uses for local branch refs.
const HEADS_PREFIX: &str = "refs/heads/";

// ---------------------------------------------------------------- worktree

/// One worktree from `git worktree list --porcelain`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Worktree {
    /// Path of the working tree exactly as Git printed it.
    pub path: String,
    /// Commit checked out there, when Git reports one.
    pub head: Option<String>,
    /// Full branch ref, normally `refs/heads/<name>`.
    pub branch: Option<String>,
    /// True for a bare entry with no working files.
    pub bare: bool,
    /// True when `HEAD` is detached instead of on a branch.
    pub detached: bool,
    /// Lock reason; `Some("")` when locked without a reason.
    pub locked: Option<String>,
    /// Why Git considers the entry prunable; `Some("")` without a reason.
    pub prunable: Option<String>,
}

impl Worktree {
    fn new(path: &str) -> Self {
        Self {
            path: path.to_owned(),
            head: None,
            branch: None,
            bare: false,
            detached: false,
            locked: None,
            prunable: None,
        }
    }

    /// Apply one attribute line to this entry.
    fn apply(&mut self, line: &str) {
        if let Some(rest) = line.strip_prefix("HEAD ") {
            self.head = Some(rest.to_owned());
        } else if let Some(rest) = line.strip_prefix("branch ") {
            self.branch = Some(rest.to_owned());
        } else if line == "bare" {
            self.bare = true;
        } else if line == "detached" {
            self.detached = true;
        } else if line == "locked" {
            self.locked = Some(String::new());
        } else if let Some(rest) = line.strip_prefix("locked ") {
            self.locked = Some(rest.to_owned());
        } else if line == "prunable" {
            self.prunable = Some(String::new());
        } else if let Some(rest) = line.strip_prefix("prunable ") {
            self.prunable = Some(rest.to_owned());
        }
        // Anything else is an attribute this model does not know yet; keeping
        // the rest of the block is better than dropping a whole worktree.
    }

    /// Short branch name: `main` for `refs/heads/main`.
    ///
    /// A ref outside `refs/heads/` is returned unchanged rather than guessed
    /// at, so a tag or a remote ref stays recognizable.
    pub fn branch_short(&self) -> Option<&str> {
        self.branch
            .as_deref()
            .map(|branch| branch.strip_prefix(HEADS_PREFIX).unwrap_or(branch))
    }

    /// Label for the branch column.
    pub fn display_branch(&self) -> &str {
        if let Some(branch) = self.branch_short() {
            return branch;
        }
        if self.bare {
            "(bare)"
        } else if self.detached {
            "(detached)"
        } else {
            "(unknown)"
        }
    }

    /// Last path segment, for a tab or list title.
    pub fn display_name(&self) -> &str {
        let trimmed = self.path.trim_end_matches(['/', '\\']);
        match trimmed.rfind(['/', '\\']) {
            // The separator is one byte, so `index + 1` is a char boundary.
            Some(index) => &trimmed[index + 1..],
            None => trimmed,
        }
    }

    /// Abbreviated `HEAD`, safe for short and non-ASCII values.
    pub fn short_head(&self) -> Option<&str> {
        let head = self.head.as_deref()?;
        // Slice on a char boundary so a malformed hash cannot panic.
        match head.char_indices().nth(SHORT_LEN) {
            Some((index, _)) => Some(&head[..index]),
            None => Some(head),
        }
    }

    /// Whether Git locked this worktree.
    pub fn is_locked(&self) -> bool {
        self.locked.is_some()
    }

    /// Whether Git would prune this entry.
    pub fn is_prunable(&self) -> bool {
        self.prunable.is_some()
    }
}

// ------------------------------------------------------------ worktree list

/// All worktrees of one repository in `git worktree list` order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WorktreeList {
    worktrees: Vec<Worktree>,
}

impl WorktreeList {
    /// Wrap already parsed entries.
    pub fn new(worktrees: Vec<Worktree>) -> Self {
        Self { worktrees }
    }

    /// Parsed entries, main worktree first.
    pub fn worktrees(&self) -> &[Worktree] {
        &self.worktrees
    }

    /// Number of worktrees.
    pub fn len(&self) -> usize {
        self.worktrees.len()
    }

    /// Whether the repository has no parsed worktree.
    pub fn is_empty(&self) -> bool {
        self.worktrees.is_empty()
    }

    /// The primary checkout Git lists first.
    pub fn main(&self) -> Option<&Worktree> {
        self.worktrees.first()
    }

    /// Everything after the main worktree.
    pub fn linked(&self) -> &[Worktree] {
        if self.worktrees.is_empty() {
            &[]
        } else {
            &self.worktrees[1..]
        }
    }

    /// Find by path, ignoring separator style, a trailing separator and case.
    ///
    /// Git prints forward slashes on every platform while users paste
    /// `C:\dev\app`, and Windows paths are case insensitive, so the lookup is
    /// deliberately forgiving. The stored path keeps its original spelling.
    pub fn find_by_path(&self, path: &str) -> Option<&Worktree> {
        let wanted = normalize_path(path);
        self.worktrees
            .iter()
            .find(|worktree| normalize_path(&worktree.path) == wanted)
    }

    /// Find by branch, accepting either `main` or `refs/heads/main`.
    pub fn find_by_branch(&self, branch: &str) -> Option<&Worktree> {
        let wanted = branch.trim();
        let wanted_short = wanted.strip_prefix(HEADS_PREFIX).unwrap_or(wanted);
        self.worktrees.iter().find(|worktree| {
            worktree.branch.as_deref().map_or(false, |refname| {
                let short = refname.strip_prefix(HEADS_PREFIX).unwrap_or(refname);
                refname == wanted || short == wanted_short
            })
        })
    }

    /// Short branch names currently checked out, in listing order.
    pub fn branches(&self) -> Vec<&str> {
        self.worktrees
            .iter()
            .filter_map(Worktree::branch_short)
            .collect()
    }

    /// Entries Git would prune.
    pub fn prunable(&self) -> Vec<&Worktree> {
        self.worktrees
            .iter()
            .filter(|worktree| worktree.is_prunable())
            .collect()
    }

    /// Counts for a status line.
    pub fn summary(&self) -> Summary {
        let total = self.worktrees.len();
        Summary {
            total,
            linked: total.saturating_sub(1),
            locked: self.worktrees.iter().filter(|w| w.is_locked()).count(),
            prunable: self.worktrees.iter().filter(|w| w.is_prunable()).count(),
            detached: self.worktrees.iter().filter(|w| w.detached).count(),
            bare: self.worktrees.iter().filter(|w| w.bare).count(),
        }
    }

    /// Plan `git worktree add` after checking the request against the list.
    ///
    /// Only the worktrees in this list are known, so a branch that exists in
    /// the repository but is checked out nowhere cannot be validated here;
    /// Git still rejects an unknown branch when the plan runs.
    pub fn plan_add(&self, request: &AddRequest) -> Result<AddPlan, AddError> {
        let path = request.path.trim();
        if path.is_empty() {
            return Err(AddError::EmptyPath);
        }
        let branch = request.branch.trim();
        if branch.is_empty() {
            return Err(AddError::EmptyBranch);
        }
        if let Some(existing) = self.find_by_path(path) {
            return Err(AddError::PathAlreadyRegistered {
                path: existing.path.clone(),
            });
        }
        if let Some(existing) = self.find_by_branch(branch) {
            return Err(AddError::BranchAlreadyCheckedOut {
                branch: branch.strip_prefix(HEADS_PREFIX).unwrap_or(branch).to_owned(),
                path: existing.path.clone(),
            });
        }

        let args = if request.create_branch {
            // `git worktree add -b <new-branch> <path>` starts at HEAD.
            vec!["-b".to_owned(), branch.to_owned(), path.to_owned()]
        } else {
            // `git worktree add <path> <commit-ish>` checks the branch out.
            vec![path.to_owned(), branch.to_owned()]
        };
        Ok(AddPlan {
            args,
            creates_branch: request.create_branch,
        })
    }

    /// Plan `git worktree remove` for `path`.
    ///
    /// `dirty` says whether the working tree has modified or untracked files;
    /// `discard` says the user accepted losing them. A dirty worktree is
    /// refused unless both are set, and then the plan forces the removal.
    pub fn plan_remove(
        &self,
        path: &str,
        dirty: bool,
        discard: bool,
    ) -> Result<RemovePlan, RemoveError> {
        let Some(worktree) = self.find_by_path(path) else {
            return Err(RemoveError::NotFound {
                path: path.trim().to_owned(),
            });
        };
        // Git refuses to remove the main worktree; there is nothing to plan.
        if self.main().map(|main| main.path == worktree.path) == Some(true) {
            return Err(RemoveError::IsMainWorktree {
                path: worktree.path.clone(),
            });
        }
        if let Some(reason) = &worktree.locked {
            return Err(RemoveError::Locked {
                path: worktree.path.clone(),
                reason: reason.clone(),
            });
        }
        if worktree.is_prunable() {
            // The directory is already gone; `remove` cannot help, `prune` can.
            return Err(RemoveError::Prunable {
                path: worktree.path.clone(),
            });
        }
        if dirty && !discard {
            return Err(RemoveError::DirtyWorktree {
                path: worktree.path.clone(),
            });
        }
        Ok(RemovePlan {
            path: worktree.path.clone(),
            force: dirty && discard,
        })
    }

    /// Plan `git worktree prune`, listing the entries it would drop.
    pub fn plan_prune(&self) -> PrunePlan {
        PrunePlan {
            paths: self
                .prunable()
                .into_iter()
                .map(|worktree| worktree.path.clone())
                .collect(),
        }
    }
}

/// Parse `git worktree list --porcelain` text.
pub fn parse(text: &str) -> WorktreeList {
    let mut worktrees: Vec<Worktree> = Vec::new();
    let mut current: Option<Worktree> = None;

    for raw in text.lines() {
        // Why: accept CRLF input without leaking '\r' into paths or reasons.
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        if line.is_empty() {
            if let Some(worktree) = current.take() {
                worktrees.push(worktree);
            }
            continue;
        }
        if let Some(path) = line.strip_prefix("worktree ") {
            // A new path always starts a block, even if the blank separator
            // is missing, so a stray attribute cannot leak into the next one.
            if let Some(worktree) = current.take() {
                worktrees.push(worktree);
            }
            if !path.trim().is_empty() {
                current = Some(Worktree::new(path));
            }
            continue;
        }
        if let Some(worktree) = current.as_mut() {
            worktree.apply(line);
        }
        // Attributes before the first `worktree` line belong to no entry.
    }
    if let Some(worktree) = current {
        worktrees.push(worktree);
    }
    WorktreeList { worktrees }
}

fn normalize_path(path: &str) -> String {
    path.trim()
        .trim_end_matches(['/', '\\'])
        .replace('\\', "/")
        .to_lowercase()
}

// ------------------------------------------------------------------ summary

/// Counts over a [`WorktreeList`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Summary {
    /// All entries, including the main worktree.
    pub total: usize,
    /// Entries after the main worktree.
    pub linked: usize,
    pub locked: usize,
    pub prunable: usize,
    pub detached: usize,
    pub bare: usize,
}

// ----------------------------------------------------------------- add plan

/// What the user asked `git worktree add` to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AddRequest {
    /// Where the new working tree goes.
    pub path: String,
    /// Branch to check out, short or full ref.
    pub branch: String,
    /// Create the branch with `-b` instead of checking an existing one out.
    pub create_branch: bool,
}

impl AddRequest {
    /// Check an existing branch out in a new worktree.
    pub fn checkout(path: impl Into<String>, branch: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            branch: branch.into(),
            create_branch: false,
        }
    }

    /// Create a branch at `HEAD` and check it out in a new worktree.
    pub fn create(path: impl Into<String>, branch: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            branch: branch.into(),
            create_branch: true,
        }
    }
}

/// A validated `git worktree add` invocation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AddPlan {
    /// Arguments after `git worktree add`.
    pub args: Vec<String>,
    /// Whether `-b` will create the branch.
    pub creates_branch: bool,
}

impl AddPlan {
    /// Full argument vector for spawning without a shell.
    pub fn argv(&self) -> Vec<String> {
        let mut argv = vec!["git".to_owned(), "worktree".to_owned(), "add".to_owned()];
        argv.extend(self.args.iter().cloned());
        argv
    }

    /// Human-readable command with quoting for the UI.
    pub fn command(&self) -> String {
        shell_join(&self.argv())
    }
}

/// Why a worktree cannot be added.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AddError {
    /// The path was empty or only whitespace.
    EmptyPath,
    /// The branch was empty or only whitespace.
    EmptyBranch,
    /// Another worktree already lives at that path.
    PathAlreadyRegistered { path: String },
    /// Git allows one checkout per branch, and that one is somewhere else.
    BranchAlreadyCheckedOut { branch: String, path: String },
}

impl fmt::Display for AddError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyPath => f.write_str("worktree path is empty"),
            Self::EmptyBranch => f.write_str("branch name is empty"),
            Self::PathAlreadyRegistered { path } => {
                write!(f, "{path} is already a worktree")
            }
            Self::BranchAlreadyCheckedOut { branch, path } => {
                write!(f, "branch {branch} is already checked out at {path}")
            }
        }
    }
}

impl std::error::Error for AddError {}

// --------------------------------------------------------------- remove plan

/// A validated `git worktree remove` invocation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemovePlan {
    /// Worktree to remove, as Git printed it.
    pub path: String,
    /// Whether `--force` is needed to discard local changes.
    pub force: bool,
}

impl RemovePlan {
    /// Full argument vector for spawning without a shell.
    pub fn argv(&self) -> Vec<String> {
        let mut argv = vec![
            "git".to_owned(),
            "worktree".to_owned(),
            "remove".to_owned(),
            self.path.clone(),
        ];
        if self.force {
            argv.push("--force".to_owned());
        }
        argv
    }

    /// Human-readable command with quoting for the UI.
    pub fn command(&self) -> String {
        shell_join(&self.argv())
    }
}

/// Why a worktree cannot be removed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RemoveError {
    /// No worktree matched the path.
    NotFound { path: String },
    /// The main worktree is the repository itself and cannot be removed.
    IsMainWorktree { path: String },
    /// A locked worktree must be unlocked first.
    Locked { path: String, reason: String },
    /// The directory is gone; prune the entry instead.
    Prunable { path: String },
    /// Local changes would be lost and the caller did not accept that.
    DirtyWorktree { path: String },
}

impl fmt::Display for RemoveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound { path } => write!(f, "no worktree at {path}"),
            Self::IsMainWorktree { path } => {
                write!(f, "{path} is the main worktree and cannot be removed")
            }
            Self::Locked { path, reason } => {
                if reason.is_empty() {
                    write!(f, "{path} is locked; unlock it first")
                } else {
                    write!(f, "{path} is locked ({reason}); unlock it first")
                }
            }
            Self::Prunable { path } => {
                write!(f, "{path} is prunable; prune it instead of removing it")
            }
            Self::DirtyWorktree { path } => {
                write!(f, "{path} has local changes; confirm discarding them")
            }
        }
    }
}

impl std::error::Error for RemoveError {}

// ---------------------------------------------------------------- prune plan

/// What `git worktree prune` would drop.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PrunePlan {
    /// Paths whose administrative entry is stale.
    pub paths: Vec<String>,
}

impl PrunePlan {
    /// Whether there is anything to prune.
    pub fn is_empty(&self) -> bool {
        self.paths.is_empty()
    }

    /// Full argument vector for spawning without a shell.
    pub fn argv(&self) -> Vec<String> {
        // `prune` has no per-path form; it drops every stale entry at once.
        vec!["git".to_owned(), "worktree".to_owned(), "prune".to_owned()]
    }

    /// Human-readable command with quoting for the UI.
    pub fn command(&self) -> String {
        shell_join(&self.argv())
    }
}

// -------------------------------------------------------------------- shell

fn shell_join(argv: &[String]) -> String {
    argv.iter()
        .map(|arg| quote_arg(arg))
        .collect::<Vec<_>>()
        .join(" ")
}

fn quote_arg(arg: &str) -> String {
    if !arg.is_empty() && !arg.chars().any(|c| c.is_whitespace() || c == '"') {
        return arg.to_owned();
    }
    let mut quoted = String::with_capacity(arg.len() + 2);
    quoted.push('"');
    for c in arg.chars() {
        if c == '"' {
            quoted.push('\\');
        }
        quoted.push(c);
    }
    quoted.push('"');
    quoted
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "\
worktree C:/dev/app
HEAD 9f2c1a4d3e5b6c7d8e9f0a1b2c3d4e5f6a7b8c9d
branch refs/heads/main

worktree C:/dev/app-feature
HEAD 1a2b3c4d5e6f7a8b9c0d1e2f3a4b5c6d7e8f9a0b
branch refs/heads/feature/login
locked index.lock present

worktree C:/dev/app-detached
HEAD 0123456789abcdef0123456789abcdef01234567
detached

worktree C:/dev/app-bare
bare
";

    fn sample_list() -> WorktreeList {
        parse(SAMPLE)
    }

    #[test]
    fn parses_full_porcelain_list() {
        let list = sample_list();
        assert_eq!(list.len(), 4);

        let main = list.main().expect("main worktree");
        assert_eq!(main.path, "C:/dev/app");
        assert_eq!(main.head.as_deref(), Some("9f2c1a4d3e5b6c7d8e9f0a1b2c3d4e5f6a7b8c9d"));
        assert_eq!(main.branch.as_deref(), Some("refs/heads/main"));
        assert!(!main.bare && !main.detached && !main.is_locked() && !main.is_prunable());

        let feature = &list.worktrees()[1];
        assert_eq!(feature.branch_short(), Some("feature/login"));
        assert_eq!(feature.locked.as_deref(), Some("index.lock present"));

        let detached = &list.worktrees()[2];
        assert!(detached.detached);
        assert_eq!(detached.display_branch(), "(detached)");

        let bare = &list.worktrees()[3];
        assert!(bare.bare);
        assert_eq!(bare.display_branch(), "(bare)");
        assert_eq!(bare.head, None);
    }

    #[test]
    fn crlf_input_is_equivalent() {
        let lf = parse(SAMPLE);
        let crlf = parse(&SAMPLE.replace('\n', "\r\n"));
        assert_eq!(lf, crlf);
        // A stray '\r' must not reach the stored path.
        assert_eq!(crlf.main().unwrap().path, "C:/dev/app");
    }

    #[test]
    fn locked_and_prunable_keep_reasons() {
        let text = "\
worktree /a
HEAD abc
branch refs/heads/a
locked

worktree /b
HEAD def
locked maintenance window
prunable gitdir file points to non-existent location
";
        let list = parse(text);
        assert_eq!(list.worktrees()[0].locked.as_deref(), Some(""));
        assert_eq!(list.worktrees()[1].locked.as_deref(), Some("maintenance window"));
        assert_eq!(
            list.worktrees()[1].prunable.as_deref(),
            Some("gitdir file points to non-existent location")
        );
        assert!(list.worktrees()[0].is_locked());
        assert!(!list.worktrees()[0].is_prunable());
        assert!(list.worktrees()[1].is_prunable());
    }

    #[test]
    fn malformed_blocks_are_skipped() {
        let text = "\
HEAD deadbeef
branch refs/heads/orphan

worktree /valid
HEAD abc
unknown-key value
branch refs/heads/valid

worktree
bare

worktree /second
bare
";
        let list = parse(text);
        assert_eq!(list.len(), 2);
        assert_eq!(list.worktrees()[0].path, "/valid");
        assert_eq!(list.worktrees()[1].path, "/second");
        assert!(list.worktrees()[1].bare);
    }

    #[test]
    fn a_new_worktree_line_flushes_the_previous_block() {
        // No blank separator: the second `worktree` must still start a block.
        let list = parse("worktree /a\nHEAD abc\nworktree /b\nHEAD def\n");
        assert_eq!(list.len(), 2);
        assert_eq!(list.worktrees()[0].path, "/a");
        assert_eq!(list.worktrees()[0].head.as_deref(), Some("abc"));
        assert_eq!(list.worktrees()[1].head.as_deref(), Some("def"));
    }

    #[test]
    fn branch_helpers_strip_only_the_heads_prefix() {
        let list = parse(
            "worktree /a\nbranch refs/heads/main\n\nworktree /b\nbranch refs/tags/v1\n\nworktree /c\n",
        );
        assert_eq!(list.worktrees()[0].branch_short(), Some("main"));
        assert_eq!(list.worktrees()[1].branch_short(), Some("refs/tags/v1"));
        assert_eq!(list.worktrees()[2].branch_short(), None);
        assert_eq!(list.worktrees()[2].display_branch(), "(unknown)");
    }

    #[test]
    fn display_name_uses_the_last_segment() {
        let list = parse(
            "worktree C:/dev/app\n\nworktree C:\\dev\\other\n\nworktree /home/dev/trailing/\n\nworktree plain\n",
        );
        let names: Vec<&str> = list.worktrees().iter().map(Worktree::display_name).collect();
        assert_eq!(names, ["app", "other", "trailing", "plain"]);
    }

    #[test]
    fn short_head_is_char_boundary_safe() {
        let list = parse("worktree /a\nHEAD 0123456789abcdef\n\nworktree /b\nHEAD abc\n\nworktree /c\nHEAD héllo-wörld-more\n");
        assert_eq!(list.worktrees()[0].short_head(), Some("0123456"));
        assert_eq!(list.worktrees()[1].short_head(), Some("abc"));
        // Multi-byte input must not panic; it yields whole characters.
        assert_eq!(list.worktrees()[2].short_head(), Some("héllo-w"));
    }

    #[test]
    fn find_by_path_normalizes_separators_case_and_trailing_slash() {
        let list = parse("worktree C:/Dev/App\nbranch refs/heads/main\n");
        assert!(list.find_by_path("C:/Dev/App").is_some());
        assert!(list.find_by_path("c:\\dev\\app\\").is_some());
        assert!(list.find_by_path(" C:/DEV/APP ").is_some());
        assert!(list.find_by_path("C:/Dev/Other").is_none());
    }

    #[test]
    fn find_by_branch_accepts_short_and_full_refs() {
        let list = sample_list();
        assert_eq!(
            list.find_by_branch("main").map(|w| w.path.as_str()),
            Some("C:/dev/app")
        );
        assert_eq!(
            list.find_by_branch("refs/heads/main").map(|w| w.path.as_str()),
            Some("C:/dev/app")
        );
        assert_eq!(
            list.find_by_branch("feature/login").map(|w| w.path.as_str()),
            Some("C:/dev/app-feature")
        );
        assert!(list.find_by_branch("release").is_none());
        assert!(list.find_by_branch("").is_none());
    }

    #[test]
    fn branches_and_linked_views() {
        let list = sample_list();
        assert_eq!(list.branches(), ["main", "feature/login"]);
        assert_eq!(list.linked().len(), 3);
        assert_eq!(list.linked()[0].branch_short(), Some("feature/login"));
    }

    #[test]
    fn summary_counts_states() {
        let summary = sample_list().summary();
        assert_eq!(
            summary,
            Summary {
                total: 4,
                linked: 3,
                locked: 1,
                prunable: 0,
                detached: 1,
                bare: 1,
            }
        );
    }

    #[test]
    fn prunable_entries_feed_the_prune_plan() {
        let text = "\
worktree /alive
HEAD abc
branch refs/heads/main

worktree /gone
HEAD def
prunable gitdir file points to non-existent location
";
        let list = parse(text);
        let paths: Vec<&str> = list.prunable().iter().map(|w| w.path.as_str()).collect();
        assert_eq!(paths, ["/gone"]);

        let plan = list.plan_prune();
        assert!(!plan.is_empty());
        assert_eq!(plan.paths, ["/gone"]);
        assert_eq!(plan.command(), "git worktree prune");

        let clean = parse("worktree /alive\nHEAD abc\n");
        assert!(clean.plan_prune().is_empty());
    }

    #[test]
    fn plan_add_checks_out_an_existing_branch() {
        let list = sample_list();
        let plan = list
            .plan_add(&AddRequest::checkout("C:/dev/app-release", "release/2.0"))
            .expect("plan");
        assert_eq!(plan.args, ["C:/dev/app-release", "release/2.0"]);
        assert!(!plan.creates_branch);
        assert_eq!(
            plan.command(),
            "git worktree add C:/dev/app-release release/2.0"
        );
    }

    #[test]
    fn plan_add_creates_a_branch_with_b() {
        let list = sample_list();
        let plan = list
            .plan_add(&AddRequest::create("C:/dev/hotfix", "hotfix/crash"))
            .expect("plan");
        assert_eq!(plan.args, ["-b", "hotfix/crash", "C:/dev/hotfix"]);
        assert!(plan.creates_branch);
        assert_eq!(
            plan.command(),
            "git worktree add -b hotfix/crash C:/dev/hotfix"
        );
        assert_eq!(
            plan.argv(),
            [
                "git",
                "worktree",
                "add",
                "-b",
                "hotfix/crash",
                "C:/dev/hotfix"
            ]
        );
    }

    #[test]
    fn plan_add_quotes_paths_with_spaces() {
        let list = sample_list();
        let plan = list
            .plan_add(&AddRequest::checkout("C:/dev/my app", "release/2.0"))
            .expect("plan");
        assert_eq!(plan.command(), "git worktree add \"C:/dev/my app\" release/2.0");
    }

    #[test]
    fn plan_add_rejects_bad_input() {
        let list = sample_list();
        assert_eq!(
            list.plan_add(&AddRequest::checkout("  ", "main")),
            Err(AddError::EmptyPath)
        );
        assert_eq!(
            list.plan_add(&AddRequest::checkout("C:/dev/new", "\t")),
            Err(AddError::EmptyBranch)
        );
        assert_eq!(
            list.plan_add(&AddRequest::checkout("c:\\DEV\\app\\", "new")),
            Err(AddError::PathAlreadyRegistered {
                path: "C:/dev/app".to_owned()
            })
        );
        assert_eq!(
            list.plan_add(&AddRequest::create("C:/dev/new", "main")),
            Err(AddError::BranchAlreadyCheckedOut {
                branch: "main".to_owned(),
                path: "C:/dev/app".to_owned()
            })
        );
    }

    #[test]
    fn add_error_display_is_specific() {
        let err = AddError::BranchAlreadyCheckedOut {
            branch: "main".to_owned(),
            path: "C:/dev/app".to_owned(),
        };
        assert_eq!(
            err.to_string(),
            "branch main is already checked out at C:/dev/app"
        );
    }

    #[test]
    fn plan_remove_refuses_the_main_worktree() {
        let list = sample_list();
        assert_eq!(
            list.plan_remove("C:/dev/app", false, false),
            Err(RemoveError::IsMainWorktree {
                path: "C:/dev/app".to_owned()
            })
        );
    }

    #[test]
    fn plan_remove_reports_unknown_paths() {
        let list = sample_list();
        assert_eq!(
            list.plan_remove("C:/elsewhere", false, false),
            Err(RemoveError::NotFound {
                path: "C:/elsewhere".to_owned()
            })
        );
    }

    #[test]
    fn plan_remove_locked_needs_unlock_first() {
        let list = sample_list();
        assert_eq!(
            list.plan_remove("C:/dev/app-feature", false, false),
            Err(RemoveError::Locked {
                path: "C:/dev/app-feature".to_owned(),
                reason: "index.lock present".to_owned()
            })
        );
    }

    #[test]
    fn plan_remove_prunable_points_at_prune() {
        let list = parse("worktree /alive\nHEAD abc\n\nworktree /gone\nprunable gone\n");
        assert_eq!(
            list.plan_remove("/gone", false, false),
            Err(RemoveError::Prunable {
                path: "/gone".to_owned()
            })
        );
    }

    #[test]
    fn plan_remove_dirty_requires_discard() {
        let list = sample_list();
        assert_eq!(
            list.plan_remove("C:/dev/app-detached", true, false),
            Err(RemoveError::DirtyWorktree {
                path: "C:/dev/app-detached".to_owned()
            })
        );

        let forced = list
            .plan_remove("C:/dev/app-detached", true, true)
            .expect("discard accepted");
        assert!(forced.force);
        assert_eq!(
            forced.command(),
            "git worktree remove C:/dev/app-detached --force"
        );

        let clean = list
            .plan_remove("C:/dev/app-detached", false, false)
            .expect("clean removal");
        assert!(!clean.force);
        assert_eq!(
            clean.argv(),
            ["git", "worktree", "remove", "C:/dev/app-detached"]
        );
    }

    #[test]
    fn remove_error_display_covers_reasons() {
        let locked = RemoveError::Locked {
            path: "/w".to_owned(),
            reason: String::new(),
        };
        assert_eq!(locked.to_string(), "/w is locked; unlock it first");
        let dirty = RemoveError::DirtyWorktree {
            path: "/w".to_owned(),
        };
        assert_eq!(
            dirty.to_string(),
            "/w has local changes; confirm discarding them"
        );
    }

    #[test]
    fn empty_input_is_harmless() {
        let list = parse("");
        assert!(list.is_empty());
        assert_eq!(list.len(), 0);
        assert!(list.main().is_none());
        assert!(list.linked().is_empty());
        assert!(list.branches().is_empty());
        assert!(list.prunable().is_empty());
        assert_eq!(list.summary(), Summary::default());
        assert!(list.plan_prune().is_empty());
        assert!(list.find_by_path("").is_none());
        assert_eq!(list.plan_prune().command(), "git worktree prune");
    }

    #[test]
    fn garbage_never_panics() {
        let text = "\
\u{0}\u{0}
worktree
worktree
locked only-a-reason
HEAD
branch
prunable

worktree / spaced path
HEAD
branch refs/heads/
locked   
prunable
detached extra words
bare extra words
unknown 

worktree /
HEAD é
";
        let list = parse(text);
        // `/ spaced path` is a valid path (the path may contain spaces).
        assert_eq!(list.worktrees()[0].path, "/ spaced path");
        assert_eq!(list.worktrees()[0].branch.as_deref(), Some("refs/heads/"));
        assert_eq!(list.worktrees()[0].branch_short(), Some(""));
        assert_eq!(list.worktrees()[0].locked.as_deref(), Some("  "));
        // The last block keeps a root path and a non-hex head without panic.
        assert_eq!(list.worktrees()[1].path, "/");
        assert_eq!(list.worktrees()[1].short_head(), Some("é"));
        assert_eq!(list.worktrees()[1].display_name(), "");
        // Every lookup stays total.
        for worktree in list.worktrees() {
            let _ = worktree.display_branch();
            let _ = worktree.short_head();
            let _ = worktree.is_locked();
            let _ = worktree.is_prunable();
        }
        let _ = list.summary();
        let _ = list.plan_prune();
    }
}
