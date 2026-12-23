//! New branch from current revision.
//!
//! The "New Branch" action lists local branches together with the commit each
//! one points at, validates the name the user typed against git's ref rules and
//! builds the `git branch` command that creates it. Everything here is plain
//! string work so the dialog can be tested without a repository.

/// One local branch and the commit it points at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Branch {
    /// Branch name as git prints it (`feature/login`).
    pub name: String,
    /// Short or full commit hash the branch points at.
    pub commit: String,
}

/// Parse `git branch -v` style lines such as `* main abc123` or `  feature def456`.
///
/// The marker column (`*` for the checked-out branch, `+` for a branch checked
/// out in another worktree) is dropped: this model only needs name and commit.
/// Repeated names are collapsed and the result is sorted by name so the list is
/// stable regardless of git's listing order.
pub fn parse(text: &str) -> Vec<Branch> {
    let mut branches: Vec<Branch> = Vec::new();

    for line in text.lines() {
        let body = line.trim_start();
        let body = body
            .strip_prefix('*')
            .or_else(|| body.strip_prefix('+'))
            .unwrap_or(body)
            .trim();
        let mut parts = body.split_whitespace();
        let (Some(name), Some(commit)) = (parts.next(), parts.next()) else {
            // A bare name has no revision to branch from, so it cannot be a
            // base for the new branch and is skipped.
            continue;
        };
        // Why: keep the first entry for a name; later duplicates would only
        // repeat the branch with a different display hash.
        if branches.iter().any(|branch| branch.name == name) {
            continue;
        }
        branches.push(Branch {
            name: name.to_string(),
            commit: commit.to_string(),
        });
    }

    branches.sort_by(|a, b| a.name.cmp(&b.name));
    branches
}

/// Check a proposed branch name against git's ref naming rules.
///
/// Returns the first violated rule as a message the dialog can show inline.
pub fn validate_name(name: &str) -> Result<(), String> {
    if name.is_empty() {
        return Err("branch name must not be empty".to_string());
    }
    if name.chars().any(char::is_whitespace) {
        return Err("branch name must not contain spaces".to_string());
    }
    if name.contains("..") {
        return Err("branch name must not contain '..'".to_string());
    }
    if name.starts_with('-') {
        return Err("branch name must not start with '-'".to_string());
    }
    if name.starts_with('/') {
        return Err("branch name must not start with '/'".to_string());
    }
    if name.ends_with('/') {
        return Err("branch name must not end with '/'".to_string());
    }
    if name.ends_with(".lock") {
        return Err("branch name must not end with '.lock'".to_string());
    }
    if name.contains("@{") {
        return Err("branch name must not contain '@{'".to_string());
    }
    // Why: these characters are special to git's revision syntax or to the
    // shell glob it uses for refspecs, so git refuses them in ref names.
    for forbidden in ['~', '^', ':', '?', '*', '[', '\\'] {
        if name.contains(forbidden) {
            return Err(format!("branch name must not contain '{}'", forbidden));
        }
    }
    Ok(())
}

/// True when `name` is already a local branch.
pub fn exists(branches: &[Branch], name: &str) -> bool {
    branches.iter().any(|branch| branch.name == name)
}

/// Build the git command that creates `name` at `commit`.
pub fn create_command(name: &str, commit: &str) -> String {
    format!("git branch {} {}", name, commit)
}

/// Pick a free branch name based on `base`.
///
/// The base itself is used when free; otherwise the first free `base-N` with
/// `N` starting at 2 is returned, matching the `feature-2`, `feature-3` names
/// the dialog offers when a name is already taken.
pub fn suggest(existing: &[Branch], base: &str) -> String {
    if !exists(existing, base) {
        return base.to_string();
    }
    let mut suffix = 2;
    loop {
        let candidate = format!("{}-{}", base, suffix);
        if !exists(existing, &candidate) {
            return candidate;
        }
        suffix += 1;
    }
}

/// One-line summary of the branch list for the dialog header.
pub fn summary(branches: &[Branch]) -> String {
    // Why: `Branch` deliberately carries no current flag, so the conventional
    // default branch is reported as current; without one, the first branch in
    // the (sorted) list is the best available guess.
    let current = branches
        .iter()
        .find(|branch| branch.name == "main")
        .or_else(|| branches.first())
        .map(|branch| branch.name.as_str())
        .unwrap_or("none");
    format!("{} branch(es), current {}", branches.len(), current)
}

/// State of the New Branch dialog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dialog {
    /// Local branches shown in the list.
    pub branches: Vec<Branch>,
    /// Branch name being typed.
    pub name: String,
    /// Commit the branch starts at (the selected revision).
    pub base: String,
}

impl Dialog {
    /// Start at `base`, suggesting a free name derived from `feature`.
    pub fn new(branches: Vec<Branch>, base: &str) -> Dialog {
        let name = suggest(&branches, "feature");
        Dialog {
            branches,
            name,
            base: base.trim().to_string(),
        }
    }

    /// Point the base at a listed branch's commit; false for a stale index.
    pub fn select_base(&mut self, index: usize) -> bool {
        match self.branches.get(index) {
            Some(branch) => {
                self.base = branch.commit.clone();
                true
            }
            None => false,
        }
    }

    /// First problem that blocks creation, or None when ready.
    pub fn problem(&self) -> Option<String> {
        if self.base.is_empty() {
            return Some("choose a commit to branch from".to_string());
        }
        if let Err(message) = validate_name(&self.name) {
            return Some(message);
        }
        if exists(&self.branches, &self.name) {
            return Some(format!("branch {} already exists", self.name));
        }
        None
    }

    pub fn can_create(&self) -> bool {
        self.problem().is_none()
    }

    /// Command to run, only when the dialog is valid.
    pub fn command(&self) -> Option<String> {
        self.can_create()
            .then(|| create_command(&self.name, &self.base))
    }

    /// Header line: the blocking problem, or the command that will run.
    pub fn status(&self) -> String {
        match self.problem() {
            Some(problem) => problem,
            None => format!("ready: {}", create_command(&self.name, &self.base)),
        }
    }

    /// Branch list summary plus the base revision.
    pub fn summary(&self) -> String {
        format!("{} at {}", summary(&self.branches), self.base)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn branch(name: &str, commit: &str) -> Branch {
        Branch {
            name: name.to_string(),
            commit: commit.to_string(),
        }
    }

    #[test]
    fn parse_reads_markers_and_sorts_by_name() {
        let branches = parse("* main abc123\n  feature def456\n  zeta 789abc\n");
        assert_eq!(
            branches,
            vec![
                branch("feature", "def456"),
                branch("main", "abc123"),
                branch("zeta", "789abc"),
            ]
        );
        // The marker column is not part of the name.
        assert!(branches.iter().all(|b| !b.name.starts_with('*')));
    }

    #[test]
    fn parse_dedupes_repeated_names() {
        let branches = parse("  feature def456\n  feature 999999\n  main abc123\n");
        assert_eq!(
            branches,
            vec![branch("feature", "def456"), branch("main", "abc123")]
        );
    }

    #[test]
    fn validate_accepts_git_style_names() {
        for name in ["main", "feature/login", "release-1.0", "fix_123"] {
            assert!(validate_name(name).is_ok(), "{name:?} should be valid");
        }
    }

    #[test]
    fn validate_rejects_each_bad_form() {
        let bad = [
            "",
            "has space",
            "a..b",
            "-dash",
            "/slash",
            "a~b",
            "a^b",
            "a:b",
            "a?b",
            "a*b",
            "a[b",
            "a\\b",
            "trailing/",
            "trailing.lock",
            "a@{b",
        ];
        for name in bad {
            assert!(validate_name(name).is_err(), "{name:?} should be rejected");
        }
    }

    #[test]
    fn exists_matches_exact_name() {
        let branches = parse("* main abc123\n  feature def456\n");
        assert!(exists(&branches, "main"));
        assert!(exists(&branches, "feature"));
        assert!(!exists(&branches, "feature-2"));
        assert!(!exists(&branches, "mai"));
        assert!(!exists(&[], "main"));
    }

    #[test]
    fn create_command_uses_name_and_commit() {
        assert_eq!(
            create_command("feature/login", "abc123"),
            "git branch feature/login abc123"
        );
    }

    #[test]
    fn suggest_uses_base_when_free() {
        let branches = parse("  main abc123\n");
        assert_eq!(suggest(&branches, "feature"), "feature");
        assert_eq!(suggest(&[], "feature"), "feature");
    }

    #[test]
    fn suggest_skips_taken_names() {
        let branches = parse("  feature aaa\n  feature-2 bbb\n");
        assert_eq!(suggest(&branches, "feature"), "feature-3");
        let branches = parse("  feature aaa\n");
        assert_eq!(suggest(&branches, "feature"), "feature-2");
    }

    #[test]
    fn summary_reports_count_and_current() {
        let branches = parse("* main abc123\n  feature def456\n  zeta 789abc\n");
        assert_eq!(summary(&branches), "3 branch(es), current main");
    }

    #[test]
    fn summary_falls_back_to_first_branch() {
        let branches = parse("  dev abc123\n  zeta def456\n");
        assert_eq!(summary(&branches), "2 branch(es), current dev");
    }

    #[test]
    fn empty_input_is_handled() {
        assert!(parse("").is_empty());
        assert!(parse("\n  \n\t\n").is_empty());
        assert_eq!(summary(&[]), "0 branch(es), current none");
        assert!(!exists(&[], "main"));
        assert_eq!(suggest(&[], "feature"), "feature");
    }

    #[test]
    fn dialog_suggests_a_free_name_and_trims_base() {
        let branches = parse("  feature aaa\n");
        let dialog = Dialog::new(branches, "  abc123  ");
        assert_eq!(dialog.name, "feature-2");
        assert_eq!(dialog.base, "abc123");
    }

    #[test]
    fn dialog_selects_a_base_from_the_list() {
        let branches = parse("  main abc123\n  feature def456\n");
        let mut dialog = Dialog::new(branches, "abc123");
        // parse sorts by name: feature (def456) is index 0, main (abc123) is 1.
        assert!(dialog.select_base(0));
        assert_eq!(dialog.base, "def456");
        assert!(!dialog.select_base(9));
        assert_eq!(dialog.base, "def456");
    }

    #[test]
    fn dialog_reports_an_invalid_name() {
        let mut dialog = Dialog::new(parse("  main abc\n"), "abc");
        dialog.name = "bad name".to_string();
        assert_eq!(
            dialog.problem().as_deref(),
            Some("branch name must not contain spaces")
        );
        assert!(!dialog.can_create());
        assert!(dialog.command().is_none());
    }

    #[test]
    fn dialog_reports_an_existing_branch() {
        let mut dialog = Dialog::new(parse("  main abc\n"), "abc");
        dialog.name = "main".to_string();
        assert_eq!(
            dialog.problem().as_deref(),
            Some("branch main already exists")
        );
    }

    #[test]
    fn dialog_reports_a_missing_base() {
        let dialog = Dialog::new(Vec::new(), "   ");
        assert_eq!(
            dialog.problem().as_deref(),
            Some("choose a commit to branch from")
        );
    }

    #[test]
    fn dialog_command_only_when_ready() {
        let mut dialog = Dialog::new(parse("  main abc\n"), "abc");
        dialog.name = "feature/login".to_string();
        assert!(dialog.can_create());
        assert_eq!(
            dialog.command().as_deref(),
            Some("git branch feature/login abc")
        );
    }

    #[test]
    fn dialog_status_and_summary() {
        let mut dialog = Dialog::new(parse("  main abc\n  dev def\n"), "abc");
        dialog.name = "main".to_string();
        assert!(dialog.status().contains("already exists"));
        dialog.name = "feature".to_string();
        assert_eq!(dialog.status(), "ready: git branch feature abc");
        assert_eq!(dialog.summary(), "2 branch(es), current main at abc");
    }
}
