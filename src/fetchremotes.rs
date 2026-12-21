//! Fetch remotes: refresh remote-tracking refs without touching working files.
//!
//! `git remote -v` lists each remote twice (fetch and push URL); the panel only
//! needs one entry per remote, showing the fetch URL. `git fetch` then prints
//! one summary line per updated ref (`old..new  branch -> remote/branch`, with
//! `+` for forced updates and `* [new branch]` for first sightings). Parsing is
//! plain string work so the model can be tested without a repository.

use std::collections::BTreeMap;

/// One configured git remote.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Remote {
    pub name: String,
    pub url: String,
}

/// Parse `git remote -v` output into one entry per remote.
///
/// Both the fetch and push line appear for each remote, so entries are keyed
/// by name: the fetch URL wins and the result is sorted by name.
pub fn parse_remotes(text: &str) -> Vec<Remote> {
    let mut by_name: BTreeMap<String, (String, bool)> = BTreeMap::new();
    for line in text.lines() {
        let Some((name, url, is_fetch)) = parse_remote_line(line) else {
            continue;
        };
        match by_name.get(&name) {
            // A fetch URL is what the panel shows; never replace it with push.
            Some((_, true)) if !is_fetch => {}
            _ => {
                by_name.insert(name, (url, is_fetch));
            }
        }
    }
    by_name
        .into_iter()
        .map(|(name, (url, _))| Remote { name, url })
        .collect()
}

/// Parse one `git remote -v` line: `origin\thttps://… (fetch)`.
fn parse_remote_line(line: &str) -> Option<(String, String, bool)> {
    let mut parts = line.split_whitespace();
    let name = parts.next()?;
    let url = parts.next()?;
    // Older listings omit the marker; treat those as fetch so they still show.
    let marker = parts.next().unwrap_or("(fetch)");
    Some((name.to_string(), url.to_string(), marker != "(push)"))
}

/// Command that updates remote-tracking refs and prunes deleted branches.
pub fn fetch_command(remote: &str) -> String {
    format!("git fetch {remote} --prune")
}

/// Parse `git fetch` summary output into `(ref, old, new)` updates.
pub fn parse_update(output: &str) -> Vec<(String, String, String)> {
    output.lines().filter_map(parse_update_line).collect()
}

/// Parse one fetch summary line; `None` for headers and deletions.
fn parse_update_line(line: &str) -> Option<(String, String, String)> {
    let line = line.trim();
    if line.is_empty() || line.starts_with("From ") {
        return None;
    }
    // `+` marks a forced update, `*` a new ref, `-` a deletion; only the first
    // two carry a ref worth showing.
    let rest = match line.chars().next() {
        Some(marker @ ('+' | '*' | '-')) => line[marker.len_utf8()..].trim_start(),
        _ => line,
    };
    // Bracket forms have no commit range: `* [new branch] foo -> origin/foo`.
    if let Some(bracketed) = rest.strip_prefix('[') {
        let (kind, after) = bracketed.split_once(']')?;
        if !kind.starts_with("new ") {
            return None;
        }
        let ref_name = after.split_whitespace().next()?;
        // A brand-new ref has no previous commit; the sha is not printed.
        return Some((ref_name.to_string(), String::new(), String::new()));
    }
    let mut parts = rest.split_whitespace();
    let range = parts.next()?;
    let ref_name = parts.next()?;
    // Only ref updates (`a..b ref -> remote/ref`) are interesting.
    if parts.next()? != "->" {
        return None;
    }
    // Forced updates print a three-dot range; split on the longest separator
    // first so `a...b` does not become `a` and `.b`.
    let (old, new) = range
        .split_once("...")
        .or_else(|| range.split_once(".."))?;
    Some((ref_name.to_string(), old.to_string(), new.to_string()))
}

/// Fetching never touches the working tree.
///
/// It only writes remote-tracking refs under `refs/remotes/`, so open editors
/// and the index stay untouched and the IDE can refresh the VCS panel without
/// reloading files.
pub fn touches_working_tree() -> bool {
    false
}

/// One-line result for the fetch notification: `3 ref(s) updated`.
pub fn summary(updates: &[(String, String, String)]) -> String {
    format!("{} ref(s) updated", updates.len())
}

/// What a fetch run did, read from its output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FetchOutcome {
    /// Fetch ran; the parsed ref updates, possibly none.
    Updated(Vec<(String, String, String)>),
    /// Fetch failed; carries the last meaningful output line.
    Failed(String),
}

impl FetchOutcome {
    /// One-line result for the VCS window.
    pub fn summary(&self) -> String {
        match self {
            FetchOutcome::Updated(updates) => summary(updates),
            FetchOutcome::Failed(message) => format!("fetch failed: {message}"),
        }
    }
}

/// Read `git fetch` output into an outcome. `success` is the exit status.
pub fn parse_result(output: &str, success: bool) -> FetchOutcome {
    if success {
        return FetchOutcome::Updated(parse_update(output));
    }
    let message = output
        .lines()
        .rev()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("git fetch failed");
    FetchOutcome::Failed(message.to_string())
}

/// State of the Fetch dialog: the configured remotes and the chosen one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Session {
    pub remotes: Vec<Remote>,
    pub selected: String,
}

impl Session {
    /// Start with the first remote selected (`parse_remotes` sorts by name).
    pub fn new(remotes: Vec<Remote>) -> Session {
        let selected = remotes
            .first()
            .map(|remote| remote.name.clone())
            .unwrap_or_default();
        Session { remotes, selected }
    }

    /// Choose a remote by name; false when it is not configured.
    pub fn select(&mut self, name: &str) -> bool {
        if self.remotes.iter().any(|remote| remote.name == name) {
            self.selected = name.to_string();
            true
        } else {
            false
        }
    }

    /// Whether the selected remote still exists in the list.
    pub fn is_ready(&self) -> bool {
        self.remotes
            .iter()
            .any(|remote| remote.name == self.selected)
    }

    /// Command to run, or None without a remote.
    pub fn command(&self) -> Option<String> {
        self.is_ready().then(|| fetch_command(&self.selected))
    }

    /// Arguments for a shell-free spawn of the same command.
    pub fn args(&self) -> Option<Vec<String>> {
        self.command()
            .map(|command| command.split_whitespace().map(str::to_string).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remotes_dedupe_by_name_and_keep_fetch_url() {
        let text = "\
origin\thttps://github.com/x/y.git (fetch)
origin\thttps://github.com/x/y.git (push)
upstream\thttps://github.com/a/b.git (fetch)
upstream\thttps://github.com/a/b.git (push)
";
        let remotes = parse_remotes(text);
        assert_eq!(
            remotes,
            vec![
                Remote {
                    name: "origin".to_string(),
                    url: "https://github.com/x/y.git".to_string(),
                },
                Remote {
                    name: "upstream".to_string(),
                    url: "https://github.com/a/b.git".to_string(),
                },
            ]
        );
    }

    #[test]
    fn remotes_parse_tab_separated_lines() {
        let remotes = parse_remotes("origin\thttps://github.com/x/y.git (fetch)\n");
        assert_eq!(remotes.len(), 1);
        assert_eq!(remotes[0].name, "origin");
        assert_eq!(remotes[0].url, "https://github.com/x/y.git");
    }

    #[test]
    fn fetch_command_prunes() {
        assert_eq!(fetch_command("origin"), "git fetch origin --prune");
    }

    #[test]
    fn update_parses_normal_line() {
        let updates = parse_update("   abc123..def456  main -> origin/main\n");
        assert_eq!(
            updates,
            vec![(
                "main".to_string(),
                "abc123".to_string(),
                "def456".to_string()
            )]
        );
    }

    #[test]
    fn update_parses_forced_line() {
        let updates = parse_update(" + abc123...def456  main -> origin/main  (forced update)\n");
        assert_eq!(
            updates,
            vec![(
                "main".to_string(),
                "abc123".to_string(),
                "def456".to_string()
            )]
        );
    }

    #[test]
    fn update_parses_new_branch_with_empty_old() {
        let updates = parse_update(" * [new branch]      feature -> origin/feature\n");
        assert_eq!(
            updates,
            vec![(
                "feature".to_string(),
                String::new(),
                String::new()
            )]
        );
    }

    #[test]
    fn summary_counts_updates() {
        let updates = vec![
            ("main".to_string(), "a".to_string(), "b".to_string()),
            ("dev".to_string(), "c".to_string(), "d".to_string()),
            ("feature".to_string(), String::new(), String::new()),
        ];
        assert_eq!(summary(&updates), "3 ref(s) updated");
    }

    #[test]
    fn fetch_does_not_touch_working_tree() {
        assert!(!touches_working_tree());
    }

    #[test]
    fn empty_input_yields_nothing() {
        assert!(parse_remotes("").is_empty());
        assert!(parse_update("").is_empty());
        assert_eq!(summary(&[]), "0 ref(s) updated");
    }

    fn remotes() -> Vec<Remote> {
        parse_remotes(
            "origin\thttps://github.com/x/y.git (fetch)\nupstream\thttps://github.com/a/b.git (fetch)\n",
        )
    }

    #[test]
    fn session_starts_on_the_first_remote() {
        let session = Session::new(remotes());
        assert_eq!(session.selected, "origin");
        assert!(session.is_ready());
        assert_eq!(
            session.command().as_deref(),
            Some("git fetch origin --prune")
        );
        assert_eq!(
            session.args(),
            Some(vec![
                "git".to_string(),
                "fetch".to_string(),
                "origin".to_string(),
                "--prune".to_string(),
            ])
        );
    }

    #[test]
    fn session_select_validates_the_name() {
        let mut session = Session::new(remotes());
        assert!(session.select("upstream"));
        assert_eq!(session.selected, "upstream");
        assert!(!session.select("missing"));
        assert_eq!(session.selected, "upstream");
    }

    #[test]
    fn session_without_remotes_has_no_command() {
        let session = Session::new(Vec::new());
        assert!(!session.is_ready());
        assert_eq!(session.command(), None);
        assert_eq!(session.args(), None);
    }

    #[test]
    fn result_success_parses_updates() {
        let output = "From https://github.com/x/y\n   abc123..def456  main -> origin/main\n";
        assert_eq!(
            parse_result(output, true),
            FetchOutcome::Updated(vec![(
                "main".to_string(),
                "abc123".to_string(),
                "def456".to_string()
            )])
        );
    }

    #[test]
    fn result_success_without_updates_is_still_updated() {
        let outcome = parse_result("From https://github.com/x/y\n", true);
        assert_eq!(outcome, FetchOutcome::Updated(Vec::new()));
        assert_eq!(outcome.summary(), "0 ref(s) updated");
    }

    #[test]
    fn result_failure_keeps_the_last_line() {
        let output = "fatal: unable to access 'https://github.com/x/y.git/':\n\
                      Could not resolve host: github.com\n";
        let outcome = parse_result(output, false);
        assert_eq!(
            outcome,
            FetchOutcome::Failed("Could not resolve host: github.com".to_string())
        );
        assert!(outcome.summary().starts_with("fetch failed:"));
        assert_eq!(
            parse_result("", false),
            FetchOutcome::Failed("git fetch failed".to_string())
        );
    }
}
