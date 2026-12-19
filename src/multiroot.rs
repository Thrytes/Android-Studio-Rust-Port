//! Multi-root Git operations (RS-664).
//!
//! A project can contain more than one independent Git repository: the app
//! module, an included build and a checked-out library each have their own
//! working tree. A branch change then has to run in every root, and the IDE
//! has to say exactly which roots succeeded, which were skipped and which
//! failed. This module is the pure model behind that - it never runs Git and
//! has no UI.
//!
//! The pieces mirror the workflow:
//!
//! - [`parse_status`] reads one root's `git status --porcelain=v1 -b` output
//!   into a [`RepoRoot`]: branch header, upstream, ahead/behind counts and the
//!   number of changed paths.
//! - [`parse_operation`] recognizes an interrupted merge, rebase, cherry-pick,
//!   revert or bisect from the marker files present in `.git`.
//! - [`parse_branches`] reads `git branch` into a per-root inventory.
//! - [`plan_switch`] decides per root: run a switch, nothing to do, or skip
//!   with a reason. Dirty and busy roots are skipped, never stashed, so one
//!   root cannot lose work while another switches.
//! - [`record`] combines the plans with the per-root command results into a
//!   [`Report`], whose [`Report::summary`] names every root.
//!
//! Every parser is tolerant: malformed lines are skipped or fall back to zero
//! counts instead of panicking.

/// An interrupted Git operation, read from `.git` marker files.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GitOperation {
    /// `MERGE_HEAD` is present.
    Merge,
    /// `rebase-merge/` or `rebase-apply/` is present.
    Rebase,
    /// `CHERRY_PICK_HEAD` is present.
    CherryPick,
    /// `REVERT_HEAD` is present.
    Revert,
    /// `BISECT_LOG` is present.
    Bisect,
}

impl GitOperation {
    /// Human label used in skip reasons and reports.
    pub fn label(self) -> &'static str {
        match self {
            GitOperation::Merge => "merge",
            GitOperation::Rebase => "rebase",
            GitOperation::CherryPick => "cherry-pick",
            GitOperation::Revert => "revert",
            GitOperation::Bisect => "bisect",
        }
    }

    /// Rank used when several markers exist at once; smaller wins.
    ///
    /// A rebase drives cherry-picks internally, so its marker describes the
    /// outer state; a cherry-pick or revert is more specific than the merge
    /// machinery they share.
    fn precedence(self) -> u8 {
        match self {
            GitOperation::Rebase => 0,
            GitOperation::CherryPick => 1,
            GitOperation::Revert => 2,
            GitOperation::Merge => 3,
            GitOperation::Bisect => 4,
        }
    }
}

/// One Git root of a multi-root project, as read from its status output.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RepoRoot {
    /// Directory of the working tree, as the caller names it.
    pub path: String,
    /// Checked-out branch; `None` for a detached HEAD or when the status text
    /// had no branch header at all.
    pub branch: Option<String>,
    /// Upstream ref from the header (`origin/main`), when configured.
    pub upstream: Option<String>,
    /// True when the header reported the upstream as `[gone]`.
    pub upstream_gone: bool,
    /// Commits the local branch has that the upstream does not.
    pub ahead: usize,
    /// Commits the upstream has that the local branch does not.
    pub behind: usize,
    /// Changed, untracked or unmerged paths.
    pub changed: usize,
    /// Interrupted operation detected from marker files, if any.
    pub operation: Option<GitOperation>,
}

impl RepoRoot {
    /// True when at least one path differs from HEAD or the index.
    pub fn is_dirty(&self) -> bool {
        self.changed > 0
    }

    /// True when no branch is checked out.
    ///
    /// A status text without a branch header also reports `None`, so this is
    /// "unknown or detached" rather than proof of a detached HEAD.
    pub fn is_detached(&self) -> bool {
        self.branch.is_none()
    }
}

/// Parse `git status --porcelain=v1 -b` for the root at `path`.
///
/// The first header line has one of these shapes:
///
/// ```text
/// ## main...origin/main [ahead 2, behind 1]
/// ## topic
/// ## HEAD (no branch)
/// ## No commits yet on main
/// ```
///
/// Every later line shaped like a porcelain entry (`XY path`) counts as one
/// change; `!!` ignored entries do not. Bad counts (`[ahead two]`) fall back to
/// zero and an unknown header leaves the branch unset.
pub fn parse_status(path: &str, text: &str) -> RepoRoot {
    let mut root = RepoRoot {
        path: path.to_string(),
        branch: None,
        upstream: None,
        upstream_gone: false,
        ahead: 0,
        behind: 0,
        changed: 0,
        operation: None,
    };
    for line in text.lines() {
        match line.strip_prefix("## ") {
            Some(header) => parse_branch_header(header, &mut root),
            None if is_change_line(line) => root.changed += 1,
            None => {}
        }
    }
    root
}

/// Fill branch, upstream and counts from the text after `## `.
fn parse_branch_header(header: &str, root: &mut RepoRoot) {
    let header = header.trim();
    if header.is_empty() {
        return;
    }
    // Detached HEAD. Nothing is checked out, so no branch is recorded.
    if header.starts_with("HEAD (no branch)") {
        return;
    }
    // Unborn branch; older Git spells it `Initial commit on`.
    if let Some(name) = header
        .strip_prefix("No commits yet on ")
        .or_else(|| header.strip_prefix("Initial commit on "))
    {
        let name = name.trim();
        if !name.is_empty() {
            root.branch = Some(name.to_string());
        }
        return;
    }

    // Counts sit in brackets after the branch pair. A missing `]` keeps the
    // rest of the line as counts; unparsable parts simply contribute zero.
    let (main, counts) = match header.find('[') {
        Some(open) => {
            let close = header[open..].find(']').map(|offset| open + offset);
            let end = close.unwrap_or(header.len());
            (header[..open].trim(), Some(&header[open + 1..end]))
        }
        None => (header, None),
    };

    // `local...upstream`; git forbids `..` inside a ref name, so the first
    // `...` is the separator.
    if let Some((local, upstream)) = main.split_once("...") {
        let local = local.trim();
        let upstream = upstream.trim();
        if !local.is_empty() {
            root.branch = Some(local.to_string());
        }
        if !upstream.is_empty() {
            root.upstream = Some(upstream.to_string());
        }
    } else if !main.is_empty() {
        root.branch = Some(main.to_string());
    }

    if let Some(counts) = counts {
        for part in counts.split(',') {
            let part = part.trim();
            if part == "gone" {
                root.upstream_gone = true;
            } else if let Some(value) = part.strip_prefix("ahead ") {
                root.ahead = value.trim().parse().unwrap_or(0);
            } else if let Some(value) = part.strip_prefix("behind ") {
                root.behind = value.trim().parse().unwrap_or(0);
            }
        }
    }
}

/// True for a porcelain v1 entry: two status columns, a space and a path.
///
/// Indexing is safe because the first three bytes of the shape are ASCII;
/// any UTF-8 path starts after them.
fn is_change_line(line: &str) -> bool {
    line.len() >= 4 && line.as_bytes()[2] == b' ' && !line.starts_with("!!")
}

/// Recognize an interrupted operation from `.git` marker paths.
///
/// Only the final path component is inspected, so callers may pass bare names
/// (`"MERGE_HEAD"`) or full paths (`"app/.git/MERGE_HEAD"`,
/// `"app\\.git\\rebase-merge"`). Unknown paths are ignored. When several
/// markers exist the outermost operation wins: rebase, cherry-pick, revert,
/// merge, bisect.
pub fn parse_operation(markers: &[&str]) -> Option<GitOperation> {
    let mut found: Option<GitOperation> = None;
    for marker in markers {
        let name = marker.rsplit(|c| c == '/' || c == '\\').next().unwrap_or(marker);
        let operation = match name {
            "rebase-merge" | "rebase-apply" => GitOperation::Rebase,
            "CHERRY_PICK_HEAD" => GitOperation::CherryPick,
            "REVERT_HEAD" => GitOperation::Revert,
            "MERGE_HEAD" => GitOperation::Merge,
            "BISECT_LOG" => GitOperation::Bisect,
            _ => continue,
        };
        if found.map_or(true, |current| operation.precedence() < current.precedence()) {
            found = Some(operation);
        }
    }
    found
}

/// Parse one root's status text and marker list in a single call.
pub fn inspect(path: &str, status: &str, markers: &[&str]) -> RepoRoot {
    let mut root = parse_status(path, status);
    root.operation = parse_operation(markers);
    root
}

/// Local branches available in one root.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RootBranches {
    /// Directory of the root the listing belongs to.
    pub root: String,
    /// Local branch names, sorted and deduplicated.
    pub branches: Vec<String>,
}

impl RootBranches {
    /// True when `branch` is in the inventory.
    pub fn contains(&self, branch: &str) -> bool {
        self.branches.iter().any(|candidate| candidate == branch)
    }
}

/// Parse `git branch` (or `git branch --format=%(refname:short)`) output.
///
/// Marker columns (`*` current, `+` checked out in another worktree) are
/// dropped, the `(HEAD detached ...)` line is skipped, remote-tracking entries
/// are dropped because they are not local switch targets, and the result is
/// sorted and deduplicated.
pub fn parse_branches(root: &str, text: &str) -> RootBranches {
    let mut branches: Vec<String> = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        let name = line
            .strip_prefix('*')
            .or_else(|| line.strip_prefix('+'))
            .unwrap_or(line)
            .trim();
        if name.is_empty() || name.starts_with('(') || name.starts_with("remotes/") {
            continue;
        }
        branches.push(name.to_string());
    }
    branches.sort();
    branches.dedup();
    RootBranches {
        root: root.to_string(),
        branches,
    }
}

/// Why a root was left untouched.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SkipReason {
    /// The target branch does not exist in that root.
    UnknownBranch,
    /// The working tree has changes that a switch could overwrite.
    LocalChanges,
    /// A merge, rebase or similar operation is still in progress.
    OperationInProgress(GitOperation),
}

impl SkipReason {
    /// Short label for the report.
    pub fn label(&self) -> String {
        match self {
            SkipReason::UnknownBranch => "branch not found".to_string(),
            SkipReason::LocalChanges => "local changes".to_string(),
            SkipReason::OperationInProgress(operation) => {
                format!("{} in progress", operation.label())
            }
        }
    }
}

/// What one root should do for a branch change.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SwitchAction {
    /// Run this command in the root.
    Switch { command: String },
    /// The root is already on the target branch.
    AlreadyOn { branch: String },
    /// Leave the root alone.
    Skip { reason: SkipReason },
}

/// One root's share of a multi-root branch change.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RootPlan {
    /// Directory of the root.
    pub root: String,
    /// What to do there.
    pub action: SwitchAction,
}

/// Plan `target` across every root.
///
/// Roots are evaluated in the order given; inventories are matched by exact
/// root path. Per root the first matching rule wins:
///
/// 1. already on `target` - nothing to do, even if the tree is dirty;
/// 2. an operation is in progress - skip;
/// 3. `target` is not in the inventory - skip;
/// 4. the tree is dirty - skip;
/// 5. otherwise run `git -C <root> switch <target>`.
///
/// Skipping dirty roots instead of stashing means no root can lose work while
/// another one switches.
pub fn plan_switch(roots: &[RepoRoot], inventories: &[RootBranches], target: &str) -> Vec<RootPlan> {
    roots
        .iter()
        .map(|root| RootPlan {
            root: root.path.clone(),
            action: plan_one(root, inventories, target),
        })
        .collect()
}

/// Plan a single root; see [`plan_switch`] for the rule order.
fn plan_one(root: &RepoRoot, inventories: &[RootBranches], target: &str) -> SwitchAction {
    if root.branch.as_deref() == Some(target) {
        return SwitchAction::AlreadyOn {
            branch: target.to_string(),
        };
    }
    if let Some(operation) = root.operation {
        return SwitchAction::Skip {
            reason: SkipReason::OperationInProgress(operation),
        };
    }
    let known = inventories
        .iter()
        .any(|inventory| inventory.root == root.path && inventory.contains(target));
    if !known {
        return SwitchAction::Skip {
            reason: SkipReason::UnknownBranch,
        };
    }
    if root.is_dirty() {
        return SwitchAction::Skip {
            reason: SkipReason::LocalChanges,
        };
    }
    SwitchAction::Switch {
        command: format!("git -C {} switch {}", quote_arg(&root.path), quote_arg(target)),
    }
}

/// The recorded result of running one root's command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandResult {
    /// Directory of the root the command ran in.
    pub root: String,
    /// Whether the command exited successfully.
    pub success: bool,
    /// Captured stderr; only read when `success` is false.
    pub stderr: String,
}

impl CommandResult {
    /// A command that exited successfully.
    pub fn succeeded(root: impl Into<String>) -> Self {
        CommandResult {
            root: root.into(),
            success: true,
            stderr: String::new(),
        }
    }

    /// A command that exited non-zero with `stderr`.
    pub fn failed(root: impl Into<String>, stderr: impl Into<String>) -> Self {
        CommandResult {
            root: root.into(),
            success: false,
            stderr: stderr.into(),
        }
    }
}

/// How Git's error text was classified.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FailureKind {
    /// The branch or pathspec does not exist.
    UnknownBranch,
    /// Local edits would be overwritten.
    LocalChanges,
    /// Another worktree has the branch checked out.
    CheckedOutElsewhere,
    /// A merge, rebase or similar operation is unfinished.
    OperationInProgress,
    /// The directory is not inside a Git repository.
    NotARepository,
    /// Anything the stable fragments did not match.
    Other,
}

impl FailureKind {
    /// Short label for the report.
    pub fn label(&self) -> &'static str {
        match self {
            FailureKind::UnknownBranch => "branch not found",
            FailureKind::LocalChanges => "local changes would be overwritten",
            FailureKind::CheckedOutElsewhere => "branch is checked out in another worktree",
            FailureKind::OperationInProgress => "another operation is in progress",
            FailureKind::NotARepository => "not a git repository",
            FailureKind::Other => "git failed",
        }
    }
}

/// Classify a failed `git switch` from its stderr.
///
/// Matching is case-insensitive on stable message fragments. Unknown text
/// falls back to [`FailureKind::Other`], so no error is swallowed.
pub fn classify_error(stderr: &str) -> FailureKind {
    let text = stderr.to_ascii_lowercase();
    let has = |needle: &str| text.contains(needle);
    if has("not a git repository") {
        FailureKind::NotARepository
    } else if has("did not match any file(s) known to git")
        || has("invalid reference")
        || has("not a valid object name")
        || has("unknown revision")
    {
        FailureKind::UnknownBranch
    } else if has("already checked out at") || has("already used by worktree") {
        FailureKind::CheckedOutElsewhere
    } else if has("would be overwritten by checkout")
        || has("would be overwritten by switch")
        || has("local changes")
        || has("commit your changes or stash them")
    {
        FailureKind::LocalChanges
    } else if has("resolve your current index first")
        || has("in the middle of")
        || has("rebase in progress")
        || has("merge in progress")
        || has("cherry-pick in progress")
    {
        FailureKind::OperationInProgress
    } else {
        FailureKind::Other
    }
}

/// Short report message for a failed command.
///
/// Classified errors use the [`FailureKind`] label; anything else keeps the
/// first non-empty stderr line without Git's `error:`/`fatal:` prefix.
pub fn failure_message(stderr: &str) -> String {
    let kind = classify_error(stderr);
    if kind != FailureKind::Other {
        return kind.label().to_string();
    }
    stderr
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(|line| {
            line.trim_start_matches("error: ")
                .trim_start_matches("fatal: ")
                .to_string()
        })
        .unwrap_or_else(|| kind.label().to_string())
}

/// What happened to one root.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RootResult {
    /// The root ended on this branch.
    Succeeded { branch: String },
    /// The command failed; `message` is short and user-facing.
    Failed { message: String },
    /// The root was deliberately left alone.
    Skipped { reason: SkipReason },
}

/// One root's final line in the report.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RootOutcome {
    /// Directory of the root.
    pub root: String,
    /// What happened there.
    pub result: RootResult,
}

/// Aggregated result of a branch change across roots.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Report {
    /// Branch that was requested.
    pub target: String,
    /// One entry per planned root, in plan order.
    pub outcomes: Vec<RootOutcome>,
}

impl Report {
    /// Roots that ended on the target branch.
    pub fn succeeded(&self) -> Vec<&str> {
        self.roots(RootResult::is_success)
    }

    /// Roots whose command failed.
    pub fn failed(&self) -> Vec<&str> {
        self.roots(RootResult::is_failure)
    }

    /// Roots that were deliberately left alone.
    pub fn skipped(&self) -> Vec<&str> {
        self.roots(RootResult::is_skip)
    }

    /// Collect root names whose result matches `wanted`.
    fn roots(&self, wanted: fn(&RootResult) -> bool) -> Vec<&str> {
        self.outcomes
            .iter()
            .filter(|outcome| wanted(&outcome.result))
            .map(|outcome| outcome.root.as_str())
            .collect()
    }

    /// True when there is at least one root and every one succeeded.
    ///
    /// A skipped root makes this false: the branch was not changed there.
    pub fn all_succeeded(&self) -> bool {
        !self.outcomes.is_empty()
            && self
                .outcomes
                .iter()
                .all(|outcome| outcome.result.is_success())
    }

    /// True when any root failed.
    pub fn has_failures(&self) -> bool {
        self.outcomes
            .iter()
            .any(|outcome| outcome.result.is_failure())
    }

    /// The result recorded for `root`, if it was planned.
    pub fn outcome(&self, root: &str) -> Option<&RootResult> {
        self.outcomes
            .iter()
            .find(|outcome| outcome.root == root)
            .map(|outcome| &outcome.result)
    }

    /// Multi-line report: a count line, then one line per root.
    ///
    /// ```text
    /// switch to feature: 1 succeeded, 1 skipped, 1 failed
    ///   ok   app (feature)
    ///   skip build (local changes)
    ///   fail tools (branch not found)
    /// ```
    pub fn summary(&self) -> String {
        let mut text = format!(
            "switch to {}: {} succeeded, {} skipped, {} failed",
            self.target,
            self.succeeded().len(),
            self.skipped().len(),
            self.failed().len()
        );
        for outcome in &self.outcomes {
            match &outcome.result {
                RootResult::Succeeded { branch } => {
                    text.push_str(&format!("\n  ok   {} ({})", outcome.root, branch));
                }
                RootResult::Skipped { reason } => {
                    text.push_str(&format!("\n  skip {} ({})", outcome.root, reason.label()));
                }
                RootResult::Failed { message } => {
                    text.push_str(&format!("\n  fail {} ({})", outcome.root, message));
                }
            }
        }
        text
    }
}

impl RootResult {
    fn is_success(&self) -> bool {
        matches!(self, RootResult::Succeeded { .. })
    }

    fn is_failure(&self) -> bool {
        matches!(self, RootResult::Failed { .. })
    }

    fn is_skip(&self) -> bool {
        matches!(self, RootResult::Skipped { .. })
    }
}

/// Combine planned actions with the commands that actually ran.
///
/// A switch plan with no matching [`CommandResult`] is reported as failed
/// (`command was not run`), so a missing execution can never look successful.
/// Results for roots that were not planned are ignored, and the first result
/// for a root wins.
pub fn record(target: &str, plans: &[RootPlan], results: &[CommandResult]) -> Report {
    let outcomes = plans
        .iter()
        .map(|plan| {
            let result = match &plan.action {
                SwitchAction::AlreadyOn { branch } => RootResult::Succeeded {
                    branch: branch.clone(),
                },
                SwitchAction::Skip { reason } => RootResult::Skipped {
                    reason: reason.clone(),
                },
                SwitchAction::Switch { .. } => match results
                    .iter()
                    .find(|result| result.root == plan.root)
                {
                    Some(result) if result.success => RootResult::Succeeded {
                        branch: target.to_string(),
                    },
                    Some(result) => RootResult::Failed {
                        message: failure_message(&result.stderr),
                    },
                    None => RootResult::Failed {
                        message: "command was not run".to_string(),
                    },
                },
            };
            RootOutcome {
                root: plan.root.clone(),
                result,
            }
        })
        .collect();
    Report {
        target: target.to_string(),
        outcomes,
    }
}

/// Quote one argument for the command preview.
///
/// Plain path and ref characters stay bare; anything else is wrapped in
/// double quotes with embedded quotes escaped. Backslashes are left alone so
/// Windows paths keep their spelling, and line breaks become spaces.
pub fn quote_arg(arg: &str) -> String {
    let safe = !arg.is_empty()
        && arg.chars().all(|ch| {
            ch.is_ascii_alphanumeric()
                || matches!(ch, '_' | '-' | '.' | '/' | '\\' | ':' | '@' | '+' | '=' | ',')
        });
    if safe {
        return arg.to_string();
    }
    let mut quoted = String::with_capacity(arg.len() + 2);
    quoted.push('"');
    for ch in arg.chars() {
        match ch {
            '"' => quoted.push_str("\\\""),
            '\n' | '\r' => quoted.push(' '),
            _ => quoted.push(ch),
        }
    }
    quoted.push('"');
    quoted
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLEAN: &str = "## main...origin/main\n";

    const AHEAD_BEHIND: &str = "\
## feature/login...origin/feature/login [ahead 2, behind 1]
 M src/login.rs
?? notes.txt
";

    fn root(
        path: &str,
        branch: Option<&str>,
        changed: usize,
        operation: Option<GitOperation>,
    ) -> RepoRoot {
        RepoRoot {
            path: path.to_string(),
            branch: branch.map(str::to_string),
            upstream: None,
            upstream_gone: false,
            ahead: 0,
            behind: 0,
            changed,
            operation,
        }
    }

    fn inventory(root: &str, branches: &[&str]) -> RootBranches {
        RootBranches {
            root: root.to_string(),
            branches: branches.iter().map(|branch| branch.to_string()).collect(),
        }
    }

    fn switch_plan(root: &str, target: &str) -> RootPlan {
        RootPlan {
            root: root.to_string(),
            action: SwitchAction::Switch {
                command: format!("git -C {root} switch {target}"),
            },
        }
    }

    // ----- status parsing -----

    #[test]
    fn parses_clean_branch_header() {
        let parsed = parse_status("app", CLEAN);
        assert_eq!(parsed.path, "app");
        assert_eq!(parsed.branch.as_deref(), Some("main"));
        assert_eq!(parsed.upstream.as_deref(), Some("origin/main"));
        assert_eq!((parsed.ahead, parsed.behind), (0, 0));
        assert_eq!(parsed.changed, 0);
        assert!(!parsed.is_dirty());
        assert!(!parsed.is_detached());
        assert!(parsed.operation.is_none());
    }

    #[test]
    fn parses_ahead_behind_and_changed_paths() {
        let parsed = parse_status("app", AHEAD_BEHIND);
        assert_eq!(parsed.branch.as_deref(), Some("feature/login"));
        assert_eq!(parsed.upstream.as_deref(), Some("origin/feature/login"));
        assert_eq!(parsed.ahead, 2);
        assert_eq!(parsed.behind, 1);
        assert_eq!(parsed.changed, 2);
        assert!(parsed.is_dirty());
    }

    #[test]
    fn parses_single_count_brackets() {
        let ahead = parse_status("a", "## main...origin/main [ahead 3]\n");
        assert_eq!((ahead.ahead, ahead.behind), (3, 0));
        let behind = parse_status("a", "## main...origin/main [behind 4]\n");
        assert_eq!((behind.ahead, behind.behind), (0, 4));
    }

    #[test]
    fn marks_gone_upstream() {
        let parsed = parse_status("a", "## main...origin/main [gone]\n");
        assert_eq!(parsed.upstream.as_deref(), Some("origin/main"));
        assert!(parsed.upstream_gone);
        assert_eq!((parsed.ahead, parsed.behind), (0, 0));
    }

    #[test]
    fn parses_detached_head() {
        let parsed = parse_status("a", "## HEAD (no branch)\n M x.rs\n");
        assert!(parsed.is_detached());
        assert_eq!(parsed.branch, None);
        assert_eq!(parsed.changed, 1);
    }

    #[test]
    fn parses_unborn_branch() {
        let parsed = parse_status("a", "## No commits yet on main\n?? a.txt\n");
        assert_eq!(parsed.branch.as_deref(), Some("main"));
        assert_eq!(parsed.changed, 1);
        let older = parse_status("a", "## Initial commit on trunk\n");
        assert_eq!(older.branch.as_deref(), Some("trunk"));
    }

    #[test]
    fn parses_branch_without_upstream() {
        let parsed = parse_status("a", "## topic\n");
        assert_eq!(parsed.branch.as_deref(), Some("topic"));
        assert_eq!(parsed.upstream, None);
    }

    #[test]
    fn counts_every_entry_kind_once() {
        let text = "\
## main
M  staged.rs
MM both.rs
R  old.rs -> new.rs
UU conflict.rs
?? untracked.txt
!! ignored.log
";
        assert_eq!(parse_status("a", text).changed, 5);
    }

    #[test]
    fn missing_header_leaves_branch_unknown() {
        let parsed = parse_status("a", " M a.rs\n?? b\n");
        assert_eq!(parsed.branch, None);
        assert_eq!(parsed.changed, 2);
    }

    #[test]
    fn bad_counts_fall_back_to_zero() {
        let parsed = parse_status("a", "## main...origin/main [ahead two, behind -3]");
        assert_eq!((parsed.ahead, parsed.behind), (0, 0));
        assert_eq!(parsed.branch.as_deref(), Some("main"));
        // One good count next to a malformed one is still kept.
        let partial = parse_status("a", "## main...origin/main [ahead 1, behind]");
        assert_eq!((partial.ahead, partial.behind), (1, 0));
    }

    #[test]
    fn malformed_status_never_panics() {
        let samples = [
            "",
            "## ",
            "## [ahead x, behind y]",
            "## main...origin/main [",
            "garbage",
            "??",
            " M ",
            "\u{1F600}",
            "## main...origin/main [ahead , behind ]",
        ];
        for sample in samples {
            let parsed = parse_status("a", sample);
            assert_eq!((parsed.ahead, parsed.behind), (0, 0), "sample: {sample:?}");
        }
    }

    #[test]
    fn crlf_status_lines_are_understood() {
        let parsed = parse_status("a", "## main...origin/main [ahead 1]\r\n M a.rs\r\n");
        assert_eq!(parsed.ahead, 1);
        assert_eq!(parsed.changed, 1);
        assert_eq!(parsed.branch.as_deref(), Some("main"));
    }

    // ----- operation markers -----

    #[test]
    fn recognizes_each_operation_marker() {
        assert_eq!(parse_operation(&["MERGE_HEAD"]), Some(GitOperation::Merge));
        assert_eq!(parse_operation(&["rebase-merge"]), Some(GitOperation::Rebase));
        assert_eq!(parse_operation(&["rebase-apply"]), Some(GitOperation::Rebase));
        assert_eq!(
            parse_operation(&["CHERRY_PICK_HEAD"]),
            Some(GitOperation::CherryPick)
        );
        assert_eq!(parse_operation(&["REVERT_HEAD"]), Some(GitOperation::Revert));
        assert_eq!(parse_operation(&["BISECT_LOG"]), Some(GitOperation::Bisect));
    }

    #[test]
    fn operation_markers_match_full_paths() {
        assert_eq!(
            parse_operation(&[".git/MERGE_HEAD"]),
            Some(GitOperation::Merge)
        );
        assert_eq!(
            parse_operation(&["G:\\work\\app\\.git\\rebase-merge"]),
            Some(GitOperation::Rebase)
        );
    }

    #[test]
    fn unknown_markers_are_ignored() {
        assert_eq!(
            parse_operation(&["COMMIT_EDITMSG", ".git/index", ""]),
            None
        );
        assert_eq!(parse_operation(&[]), None);
    }

    #[test]
    fn outer_operation_wins_when_markers_overlap() {
        let markers = ["MERGE_HEAD", "rebase-merge", "CHERRY_PICK_HEAD"];
        assert_eq!(parse_operation(&markers), Some(GitOperation::Rebase));
        assert_eq!(
            parse_operation(&["MERGE_HEAD", "CHERRY_PICK_HEAD"]),
            Some(GitOperation::CherryPick)
        );
    }

    #[test]
    fn inspect_combines_status_and_markers() {
        let parsed = inspect("app", "## main\n M a.rs\n", &[".git/MERGE_HEAD"]);
        assert_eq!(parsed.operation, Some(GitOperation::Merge));
        assert_eq!(parsed.changed, 1);
    }

    // ----- branch inventory -----

    #[test]
    fn parses_branch_listing() {
        let text = "\
* main
  feature/login
+ worktree-fix
  remotes/origin/main
  remotes/origin/HEAD -> origin/main
  (HEAD detached at abc123)
";
        let parsed = parse_branches("app", text);
        assert_eq!(parsed.root, "app");
        assert_eq!(
            parsed.branches,
            vec![
                "feature/login".to_string(),
                "main".to_string(),
                "worktree-fix".to_string()
            ]
        );
        assert!(parsed.contains("main"));
        assert!(!parsed.contains("origin/main"));
    }

    #[test]
    fn branch_listing_dedupes_and_sorts() {
        let parsed = parse_branches("a", "  z\n  a\n  z\n");
        assert_eq!(parsed.branches, vec!["a".to_string(), "z".to_string()]);
    }

    #[test]
    fn empty_branch_listing_is_empty() {
        let parsed = parse_branches("a", "\n \n(HEAD detached from x)\n");
        assert!(parsed.branches.is_empty());
    }

    // ----- planning -----

    #[test]
    fn plans_a_switch_for_clean_roots() {
        let roots = vec![root("app", Some("main"), 0, None)];
        let inventories = vec![inventory("app", &["main", "feature"])];
        let plans = plan_switch(&roots, &inventories, "feature");
        assert_eq!(plans, vec![switch_plan("app", "feature")]);
    }

    #[test]
    fn already_on_target_needs_no_command() {
        let roots = vec![root("app", Some("main"), 3, Some(GitOperation::Merge))];
        let inventories = vec![inventory("app", &["main"])];
        let plans = plan_switch(&roots, &inventories, "main");
        assert_eq!(
            plans[0].action,
            SwitchAction::AlreadyOn {
                branch: "main".to_string()
            }
        );
    }

    #[test]
    fn busy_root_is_skipped() {
        let roots = vec![root("app", Some("main"), 0, Some(GitOperation::Rebase))];
        let inventories = vec![inventory("app", &["main", "dev"])];
        let plans = plan_switch(&roots, &inventories, "dev");
        assert_eq!(
            plans[0].action,
            SwitchAction::Skip {
                reason: SkipReason::OperationInProgress(GitOperation::Rebase)
            }
        );
    }

    #[test]
    fn dirty_root_is_skipped() {
        let roots = vec![root("app", Some("main"), 2, None)];
        let inventories = vec![inventory("app", &["main", "dev"])];
        assert_eq!(
            plan_switch(&roots, &inventories, "dev")[0].action,
            SwitchAction::Skip {
                reason: SkipReason::LocalChanges
            }
        );
    }

    #[test]
    fn unknown_branch_is_skipped() {
        let roots = vec![root("app", Some("main"), 0, None)];
        let inventories = vec![inventory("app", &["main"])];
        assert_eq!(
            plan_switch(&roots, &inventories, "dev")[0].action,
            SwitchAction::Skip {
                reason: SkipReason::UnknownBranch
            }
        );
        // No inventory for that root at all.
        assert_eq!(
            plan_switch(&roots, &[], "dev")[0].action,
            SwitchAction::Skip {
                reason: SkipReason::UnknownBranch
            }
        );
    }

    #[test]
    fn inventory_matches_the_root_path_exactly() {
        let roots = vec![root("app", Some("main"), 0, None)];
        let inventories = vec![inventory("lib", &["dev"])];
        assert_eq!(
            plan_switch(&roots, &inventories, "dev")[0].action,
            SwitchAction::Skip {
                reason: SkipReason::UnknownBranch
            }
        );
    }

    #[test]
    fn paths_with_spaces_are_quoted() {
        let roots = vec![root("C:\\work\\my app", Some("main"), 0, None)];
        let inventories = vec![inventory("C:\\work\\my app", &["dev"])];
        let plans = plan_switch(&roots, &inventories, "dev");
        assert_eq!(
            plans[0].action,
            SwitchAction::Switch {
                command: "git -C \"C:\\work\\my app\" switch dev".to_string()
            }
        );
    }

    #[test]
    fn plan_keeps_root_order() {
        let roots = vec![
            root("b", Some("main"), 0, None),
            root("a", Some("main"), 1, None),
        ];
        let inventories = vec![inventory("a", &["dev"]), inventory("b", &["dev"])];
        let plans = plan_switch(&roots, &inventories, "dev");
        assert_eq!(
            plans.iter().map(|plan| plan.root.as_str()).collect::<Vec<_>>(),
            vec!["b", "a"]
        );
        assert!(matches!(plans[1].action, SwitchAction::Skip { .. }));
    }

    // ----- quoting -----

    #[test]
    fn quotes_only_when_needed() {
        assert_eq!(quote_arg("main"), "main");
        assert_eq!(quote_arg("origin/main"), "origin/main");
        assert_eq!(quote_arg("C:\\work\\app"), "C:\\work\\app");
        assert_eq!(quote_arg("my app"), "\"my app\"");
        assert_eq!(quote_arg("a\"b"), "\"a\\\"b\"");
        assert_eq!(quote_arg(""), "\"\"");
        assert_eq!(quote_arg("line\nbreak"), "\"line break\"");
    }

    // ----- error classification -----

    #[test]
    fn classifies_common_git_errors() {
        assert_eq!(
            classify_error("error: pathspec 'dev' did not match any file(s) known to git"),
            FailureKind::UnknownBranch
        );
        assert_eq!(
            classify_error(
                "error: Your local changes to the following files would be overwritten by checkout:\n\tapp.rs"
            ),
            FailureKind::LocalChanges
        );
        assert_eq!(
            classify_error("fatal: 'dev' is already checked out at 'C:/work/lib'"),
            FailureKind::CheckedOutElsewhere
        );
        assert_eq!(
            classify_error("error: you need to resolve your current index first"),
            FailureKind::OperationInProgress
        );
        assert_eq!(
            classify_error("fatal: not a git repository (or any of the parent directories): .git"),
            FailureKind::NotARepository
        );
        assert_eq!(
            classify_error("fatal: something unexpected"),
            FailureKind::Other
        );
        assert_eq!(classify_error(""), FailureKind::Other);
    }

    #[test]
    fn failure_messages_are_short_and_prefixed_stripped() {
        assert_eq!(
            failure_message("error: pathspec 'dev' did not match any file(s) known to git"),
            "branch not found"
        );
        assert_eq!(
            failure_message(
                "error: Your local changes to the following files would be overwritten by checkout:"
            ),
            "local changes would be overwritten"
        );
        assert_eq!(
            failure_message("fatal: something unexpected\nmore detail"),
            "something unexpected"
        );
        assert_eq!(failure_message(""), "git failed");
    }

    // ----- recording -----

    #[test]
    fn records_success_and_failure_per_root() {
        let plans = vec![switch_plan("app", "dev"), switch_plan("lib", "dev")];
        let results = vec![
            CommandResult::succeeded("app"),
            CommandResult::failed(
                "lib",
                "error: pathspec 'dev' did not match any file(s) known to git",
            ),
        ];
        let report = record("dev", &plans, &results);
        assert_eq!(report.target, "dev");
        assert_eq!(report.succeeded(), vec!["app"]);
        assert_eq!(report.failed(), vec!["lib"]);
        assert!(report.skipped().is_empty());
        assert!(!report.all_succeeded());
        assert!(report.has_failures());
        assert_eq!(
            report.outcome("lib"),
            Some(&RootResult::Failed {
                message: "branch not found".to_string()
            })
        );
    }

    #[test]
    fn skipped_roots_are_reported_without_results() {
        let plans = vec![
            RootPlan {
                root: "app".to_string(),
                action: SwitchAction::Skip {
                    reason: SkipReason::LocalChanges,
                },
            },
            RootPlan {
                root: "lib".to_string(),
                action: SwitchAction::AlreadyOn {
                    branch: "dev".to_string(),
                },
            },
        ];
        let report = record("dev", &plans, &[]);
        assert_eq!(report.skipped(), vec!["app"]);
        assert_eq!(report.succeeded(), vec!["lib"]);
        assert!(!report.all_succeeded());
    }

    #[test]
    fn missing_command_result_is_a_failure() {
        let plans = vec![switch_plan("app", "dev")];
        let report = record("dev", &plans, &[]);
        assert_eq!(report.failed(), vec!["app"]);
        assert_eq!(
            report.outcome("app"),
            Some(&RootResult::Failed {
                message: "command was not run".to_string()
            })
        );
    }

    #[test]
    fn unplanned_results_are_ignored_and_first_result_wins() {
        let plans = vec![switch_plan("app", "dev")];
        let results = vec![
            CommandResult::failed("app", "fatal: unknown"),
            CommandResult::succeeded("app"),
            CommandResult::succeeded("other"),
        ];
        let report = record("dev", &plans, &results);
        assert_eq!(report.failed(), vec!["app"]);
        assert_eq!(report.outcomes.len(), 1);
    }

    #[test]
    fn summary_lists_every_root() {
        let plans = vec![
            switch_plan("app", "feature"),
            RootPlan {
                root: "build".to_string(),
                action: SwitchAction::Skip {
                    reason: SkipReason::LocalChanges,
                },
            },
            switch_plan("tools", "feature"),
        ];
        let results = vec![
            CommandResult::succeeded("app"),
            CommandResult::failed(
                "tools",
                "fatal: 'feature' is already checked out at 'C:/w/lib'",
            ),
        ];
        let report = record("feature", &plans, &results);
        let summary = report.summary();
        assert!(summary.starts_with("switch to feature: 1 succeeded, 1 skipped, 1 failed"));
        assert!(summary.contains("ok   app (feature)"));
        assert!(summary.contains("skip build (local changes)"));
        assert!(summary.contains("fail tools (branch is checked out in another worktree)"));
    }

    #[test]
    fn all_succeeded_requires_at_least_one_root() {
        let empty = Report {
            target: "dev".to_string(),
            outcomes: vec![],
        };
        assert!(!empty.all_succeeded());
        assert!(!empty.has_failures());
        let report = record(
            "dev",
            &[switch_plan("a", "dev")],
            &[CommandResult::succeeded("a")],
        );
        assert!(report.all_succeeded());
        assert_eq!(report.outcome("missing"), None);
    }

    #[test]
    fn labels_are_human_readable() {
        assert_eq!(GitOperation::Merge.label(), "merge");
        assert_eq!(
            SkipReason::OperationInProgress(GitOperation::CherryPick).label(),
            "cherry-pick in progress"
        );
        assert_eq!(SkipReason::UnknownBranch.label(), "branch not found");
        assert_eq!(SkipReason::LocalChanges.label(), "local changes");
        assert_eq!(FailureKind::Other.label(), "git failed");
    }
}
