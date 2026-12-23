//! Git worktree management for the VCS sidebar.
//!
//! `git worktree list` prints one line per checkout:
//!
//! ```text
//! D:/proj          abc1234 [main]
//! D:/proj-feature  def5678 [feature]
//! ```
//!
//! The path comes first, then the checked-out commit, then the branch in
//! brackets. A detached HEAD has no branch bracket, so the commit plays the
//! branch role. Paths are normalized to forward slashes and the listing is
//! sorted by path so the sidebar order is stable.

use std::collections::BTreeSet;

/// One linked worktree: its checkout directory, branch and tip commit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Worktree {
    /// Checkout directory, normalized to forward slashes.
    pub path: String,
    /// Branch checked out here; the commit when HEAD is detached.
    pub branch: String,
    /// Tip commit, short or full hash.
    pub head: String,
}

/// Parse `git worktree list` output into worktrees sorted by path.
pub fn parse(text: &str) -> Vec<Worktree> {
    let mut worktrees: Vec<Worktree> = text.lines().filter_map(parse_line).collect();
    // git lists worktrees in creation order; the sidebar wants a stable,
    // path-ordered list, so sort once here instead of at every call site.
    worktrees.sort_by(|a, b| a.path.cmp(&b.path));
    worktrees
}

/// Parse one listing line; `None` for blank lines.
fn parse_line(line: &str) -> Option<Worktree> {
    let line = line.trim();
    if line.is_empty() {
        return None;
    }
    // Strip the trailing annotation first so a path containing spaces stays
    // intact: `[branch]` is a branch, while `(detached HEAD)`, `(bare)` and
    // `(locked)` are notes that leave the branch empty.
    let (rest, branch) = if line.ends_with(']') {
        match line.rfind('[') {
            Some(open) => (&line[..open], Some(line[open + 1..line.len() - 1].trim())),
            None => (line, None),
        }
    } else if line.ends_with(')') {
        match line.rfind('(') {
            Some(open) => (line[..open].trim_end(), None),
            None => (line, None),
        }
    } else {
        (line, None)
    };
    // The head is the last whitespace-separated token; everything before it
    // is the path, which may itself contain spaces on Windows. Trim the gap
    // left by the stripped annotation first, or the last token would be empty.
    let rest = rest.trim_end();
    let split = rest.rfind(char::is_whitespace)?;
    let path = rest[..split].trim_end();
    let head = rest[split..].trim();
    if path.is_empty() || head.is_empty() {
        return None;
    }
    // Detached HEAD keeps the commit as the branch name so the model always
    // has something to display and compare.
    let branch = branch.filter(|branch| !branch.is_empty()).unwrap_or(head);
    Some(Worktree {
        path: normalize_path(path),
        branch: branch.to_string(),
        head: head.to_string(),
    })
}

/// Normalize a path for comparison: forward slashes, no trailing separator.
fn normalize_path(path: &str) -> String {
    let path = path.trim().replace('\\', "/");
    // git and Windows both accept a trailing separator; drop it so
    // `D:/proj/` and `D:/proj` compare equal.
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() {
        path
    } else {
        trimmed.to_string()
    }
}

/// Git command that creates a worktree for `branch` at `path`.
pub fn add_command(path: &str, branch: &str) -> String {
    format!("git worktree add {path} {branch}")
}

/// Git command that deletes the worktree at `path`.
pub fn remove_command(path: &str) -> String {
    format!("git worktree remove {path}")
}

/// True when the two worktrees share neither a directory nor a branch.
pub fn independent(a: &Worktree, b: &Worktree) -> bool {
    // Same directory (in any separator spelling) or same branch means the two
    // checkouts can interfere; only both differences make them independent.
    normalize_path(&a.path) != normalize_path(&b.path) && a.branch != b.branch
}

/// Files from `files` that live under the worktree's directory.
pub fn working_files<'a>(worktree: &Worktree, files: &'a [String]) -> Vec<&'a String> {
    let root = normalize_path(&worktree.path);
    // Require a separator after the root so `D:/proj` does not claim files of
    // the sibling `D:/proj-feature`.
    let prefix = format!("{root}/");
    files
        .iter()
        .filter(|file| {
            let path = normalize_path(file);
            path == root || path.starts_with(&prefix)
        })
        .collect()
}

/// One-line count of worktrees and the branches they cover.
pub fn summary(worktrees: &[Worktree]) -> String {
    // A set, not a list: two worktrees on the same branch are one branch.
    let branches: BTreeSet<&str> = worktrees
        .iter()
        .map(|worktree| worktree.branch.as_str())
        .collect();
    format!(
        "{} worktree(s) on {} branch(es)",
        worktrees.len(),
        branches.len()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn worktree(path: &str, branch: &str, head: &str) -> Worktree {
        Worktree {
            path: path.to_string(),
            branch: branch.to_string(),
            head: head.to_string(),
        }
    }

    fn files(list: &[&str]) -> Vec<String> {
        list.iter().map(|file| file.to_string()).collect()
    }

    const LISTING: &str = "\
D:/proj-feature  def5678 [feature]
D:/proj  abc1234 [main]
";

    #[test]
    fn parse_two_sorted_by_path() {
        assert_eq!(
            parse(LISTING),
            vec![
                worktree("D:/proj", "main", "abc1234"),
                worktree("D:/proj-feature", "feature", "def5678"),
            ]
        );
    }

    #[test]
    fn parse_normalizes_backslashes() {
        let parsed = parse("D:\\proj\\  abc1234 [main]\n");
        assert_eq!(parsed[0].path, "D:/proj");
    }

    #[test]
    fn parse_detached_head_uses_head_as_branch() {
        let annotated = parse("D:/proj  abc1234 (detached HEAD)\n");
        assert_eq!(annotated, vec![worktree("D:/proj", "abc1234", "abc1234")]);
        let plain = parse("D:/proj  abc1234\n");
        assert_eq!(plain[0].branch, "abc1234");
    }

    #[test]
    fn add_command_names_path_and_branch() {
        assert_eq!(
            add_command("D:/proj-feature", "feature"),
            "git worktree add D:/proj-feature feature"
        );
    }

    #[test]
    fn remove_command_names_path() {
        assert_eq!(
            remove_command("D:/proj-feature"),
            "git worktree remove D:/proj-feature"
        );
    }

    #[test]
    fn independent_true_for_other_path_and_branch() {
        let main = worktree("D:/proj", "main", "abc1234");
        let feature = worktree("D:/proj-feature", "feature", "def5678");
        assert!(independent(&main, &feature));
    }

    #[test]
    fn independent_false_for_same_path() {
        let a = worktree("D:/proj", "main", "abc1234");
        let b = worktree("D:\\proj\\", "feature", "def5678");
        assert!(!independent(&a, &b));
    }

    #[test]
    fn independent_false_for_same_branch() {
        let a = worktree("D:/proj", "main", "abc1234");
        let b = worktree("D:/proj-feature", "main", "def5678");
        assert!(!independent(&a, &b));
    }

    #[test]
    fn working_files_stay_under_their_worktree() {
        let feature = worktree("D:/proj-feature", "feature", "def5678");
        let all = files(&[
            "D:/proj/src/Main.kt",
            "D:/proj-feature/src/Main.kt",
            "D:/proj-feature/README.md",
            "D:/other/notes.md",
        ]);
        assert_eq!(working_files(&feature, &all), vec![&all[1], &all[2]]);
    }

    #[test]
    fn working_files_do_not_match_sibling_prefix() {
        let main = worktree("D:/proj", "main", "abc1234");
        let all = files(&["D:/proj-feature/src/Main.kt", "D:/proj/src/Main.kt"]);
        assert_eq!(working_files(&main, &all), vec![&all[1]]);
    }

    #[test]
    fn summary_counts_worktrees_and_distinct_branches() {
        assert_eq!(summary(&parse(LISTING)), "2 worktree(s) on 2 branch(es)");
        let same_branch = vec![
            worktree("D:/proj", "main", "abc1234"),
            worktree("D:/proj-feature", "main", "def5678"),
        ];
        assert_eq!(summary(&same_branch), "2 worktree(s) on 1 branch(es)");
    }

    #[test]
    fn empty_input_yields_nothing() {
        assert!(parse("").is_empty());
        assert!(parse("\n  \n\t\n").is_empty());
        assert!(working_files(&worktree("D:/proj", "main", "abc1234"), &[]).is_empty());
        assert_eq!(summary(&[]), "0 worktree(s) on 0 branch(es)");
    }
}
