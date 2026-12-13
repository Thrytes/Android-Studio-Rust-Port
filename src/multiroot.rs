//! Multi-root Git operations.
//!
//! A workspace can contain several independent repositories ("roots"). A
//! branch switch has to run in every root separately, and the UI must report
//! exactly which roots accepted the branch. Root listings are line oriented:
//!
//! ```text
//! app D:/proj/app main [main,feature]
//! ```
//!
//! The first token is the display name, the last token before the bracketed
//! list is the checked-out branch, and everything between them is the path.
//! Paths may contain spaces on Windows, so the path is taken as the whole
//! middle span rather than as a single token. Roots are sorted by name and
//! each root's available branches are sorted, giving the sidebar a stable
//! order no matter how git printed the listing.

use std::collections::BTreeSet;

/// One independent repository root and the branches it can check out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Root {
    /// Display name that identifies the root in the workspace.
    pub name: String,
    /// Repository directory as listed.
    pub path: String,
    /// Branch currently checked out in this root.
    pub branch: String,
    /// Branches this root can switch to, sorted by name.
    pub available: Vec<String>,
}

/// Parse root listing lines into roots sorted by name.
pub fn parse(text: &str) -> Vec<Root> {
    let mut roots: Vec<Root> = text.lines().filter_map(parse_line).collect();
    // The listing order is whatever the workspace stored; the sidebar wants a
    // stable name order, so sort once here instead of at every call site.
    roots.sort_by(|a, b| a.name.cmp(&b.name));
    roots
}

/// Parse one listing line; `None` for blank or incomplete lines.
fn parse_line(line: &str) -> Option<Root> {
    let line = line.trim();
    if line.is_empty() {
        return None;
    }
    let (head, available) = split_available(line);
    // Keep the path span intact: split off the name at the first whitespace
    // and the branch at the last one, leaving everything between as the path.
    let name_end = head.find(char::is_whitespace)?;
    let name = head[..name_end].trim();
    let rest = head[name_end..].trim();
    let branch_start = rest.rfind(char::is_whitespace)?;
    let path = rest[..branch_start].trim();
    let branch = rest[branch_start..].trim();
    if name.is_empty() || path.is_empty() || branch.is_empty() {
        return None;
    }
    Some(Root {
        name: name.to_string(),
        path: path.to_string(),
        branch: branch.to_string(),
        available,
    })
}

/// Split a trailing `[branch,branch]` list from a listing line.
fn split_available(line: &str) -> (&str, Vec<String>) {
    if !line.ends_with(']') {
        return (line, Vec::new());
    }
    let Some(open) = line.rfind('[') else {
        return (line, Vec::new());
    };
    let mut available: Vec<String> = line[open + 1..line.len() - 1]
        .split(',')
        .map(str::trim)
        .filter(|branch| !branch.is_empty())
        .map(str::to_string)
        .collect();
    available.sort();
    (line[..open].trim_end(), available)
}

/// Switch every root that has `branch`; return the updated roots and failures.
///
/// Both collections are sorted by name so the result can be shown directly.
/// A root already on the branch succeeds without being reported as failed,
/// even if its listing omitted the current branch from `available`.
pub fn switch(roots: &[Root], branch: &str) -> (Vec<Root>, Vec<String>) {
    let mut switched = roots.to_vec();
    let mut failed = Vec::new();
    for root in &mut switched {
        if root.branch == branch || root.available.iter().any(|name| name == branch) {
            root.branch = branch.to_string();
        } else {
            failed.push(root.name.clone());
        }
    }
    switched.sort_by(|a, b| a.name.cmp(&b.name));
    failed.sort();
    (switched, failed)
}

/// Names of the roots currently on `branch`, in root order.
pub fn succeeded(roots: &[Root], branch: &str) -> Vec<String> {
    roots
        .iter()
        .filter(|root| root.branch == branch)
        .map(|root| root.name.clone())
        .collect()
}

/// One-line count of roots and the distinct branches they are on.
pub fn summary(roots: &[Root]) -> String {
    // A set, not a list: several roots on the same branch count as one branch.
    let branches: BTreeSet<&str> = roots.iter().map(|root| root.branch.as_str()).collect();
    format!("{} root(s) on {} branch(es)", roots.len(), branches.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root(name: &str, branch: &str, available: &[&str]) -> Root {
        Root {
            name: name.to_string(),
            path: format!("D:/proj/{name}"),
            branch: branch.to_string(),
            available: available.iter().map(|branch| branch.to_string()).collect(),
        }
    }

    const LISTING: &str = "\
zeta D:/proj/zeta main [main,dev]
app D:/proj/app feature [feature,main]
";

    #[test]
    fn parse_two_sorted() {
        let roots = parse(LISTING);
        let names: Vec<&str> = roots.iter().map(|root| root.name.as_str()).collect();
        assert_eq!(names, ["app", "zeta"]);
        assert_eq!(roots[0].branch, "feature");
        assert_eq!(roots[0].available, ["feature", "main"]);
        assert_eq!(roots[1].available, ["dev", "main"]);
    }

    #[test]
    fn parse_keeps_spaces_in_path() {
        let roots = parse("app D:/my projects/app main [main]\n");
        assert_eq!(roots[0].path, "D:/my projects/app");
    }

    #[test]
    fn switch_success_and_failure() {
        let roots = vec![
            root("docs", "main", &["main"]),
            root("app", "main", &["main", "feature"]),
        ];
        let (switched, failed) = switch(&roots, "feature");
        assert_eq!(switched[0].name, "app");
        assert_eq!(switched[0].branch, "feature");
        assert_eq!(switched[1].branch, "main");
        assert_eq!(failed, ["docs"]);
        // The caller's snapshot is not mutated; the result is the new state.
        assert_eq!(roots[0].branch, "main");
    }

    #[test]
    fn switch_already_on_branch() {
        let roots = vec![root("app", "main", &["main", "feature"])];
        let (switched, failed) = switch(&roots, "main");
        assert_eq!(switched[0].branch, "main");
        assert!(failed.is_empty());
    }

    #[test]
    fn succeeded_lists_roots_on_branch() {
        let roots = vec![
            root("app", "feature", &["feature"]),
            root("docs", "main", &["main"]),
            root("tools", "feature", &["feature"]),
        ];
        assert_eq!(succeeded(&roots, "feature"), ["app", "tools"]);
        assert!(succeeded(&roots, "missing").is_empty());
    }

    #[test]
    fn summary_counts_roots_and_distinct_branches() {
        let roots = vec![
            root("app", "feature", &["feature"]),
            root("docs", "main", &["main"]),
            root("tools", "feature", &["feature"]),
        ];
        assert_eq!(summary(&roots), "3 root(s) on 2 branch(es)");
    }

    #[test]
    fn empty_input_yields_nothing() {
        assert!(parse("").is_empty());
        assert!(parse("\n  \n\t\n").is_empty());
        let (switched, failed) = switch(&[], "main");
        assert!(switched.is_empty());
        assert!(failed.is_empty());
        assert!(succeeded(&[], "main").is_empty());
        assert_eq!(summary(&[]), "0 root(s) on 0 branch(es)");
    }
}
