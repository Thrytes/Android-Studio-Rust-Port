//! Topology rendering for the VCS log graph.
//!
//! A history is a list of commits newest first, each naming its parents. The
//! graph view keeps one lane per live first-parent chain: a commit stays in
//! the lane that expected it, a merge opens a lane to the right, and a branch
//! that rejoins its base closes with `/` on the shared ancestor's row.
//!
//! Everything is `std` only and never refers to the rest of the crate, so the
//! module can be compiled and tested on its own:
//! `rustc --edition 2021 --test src/gitgraph.rs`.

use std::collections::BTreeSet;

/// One commit row shown in the graph log.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Commit {
    pub hash: String,
    /// First parent is the mainline; the rest are merged branches.
    pub parents: Vec<String>,
    pub subject: String,
    pub branch: Option<String>,
}

/// Parse graph or plain log lines, keeping the first commit for each hash.
///
/// Accepted shapes are `hash parent... refs subject` and the decorated
/// `* hash (HEAD -> branch) subject`; leading graph characters are noise.
pub fn parse(text: &str) -> Vec<Commit> {
    let mut commits = Vec::new();
    let mut seen = BTreeSet::new();
    for line in text.lines() {
        if let Some(commit) = parse_line(line) {
            // A graph log repeats commits across lane rows; the first row is
            // the one with the most complete decoration.
            if seen.insert(commit.hash.clone()) {
                commits.push(commit);
            }
        }
    }
    commits
}

/// Parse one line, returning `None` when it carries no commit.
fn parse_line(line: &str) -> Option<Commit> {
    let rest = line.trim_start_matches(|ch: char| {
        ch.is_whitespace() || matches!(ch, '*' | '|' | '/' | '\\')
    });
    let tokens: Vec<&str> = rest.split_whitespace().collect();
    let hash = *tokens.first()?;

    let mut parents = Vec::new();
    let mut branch = None;
    let mut index = 1;
    // Parents come first, then refs, then free-text subject. Once a ref or a
    // non-hash word appears, every later token belongs to the subject.
    while index < tokens.len() {
        let token = tokens[index];
        if token.starts_with('(') {
            let mut decoration = String::new();
            while index < tokens.len() {
                if !decoration.is_empty() {
                    decoration.push(' ');
                }
                decoration.push_str(tokens[index]);
                let closed = tokens[index].ends_with(')');
                index += 1;
                if closed {
                    break;
                }
            }
            if branch.is_none() {
                branch = branch_from_decoration(&decoration);
            }
            continue;
        }
        if token.starts_with("refs/") || token == "HEAD" || token.starts_with("tag:") {
            if branch.is_none() {
                branch = branch_from_ref(token);
            }
            index += 1;
            continue;
        }
        if looks_like_hash(token) {
            parents.push(token.to_string());
            index += 1;
            continue;
        }
        break;
    }

    Some(Commit {
        hash: hash.to_string(),
        parents,
        subject: tokens[index..].join(" "),
        branch,
    })
}

/// A short object name: hex and long enough to be a hash, not a word.
///
/// The log format has no delimiter between parents and subject, so this is a
/// heuristic; four characters is the shortest abbreviation Git emits.
fn looks_like_hash(token: &str) -> bool {
    token.len() >= 4 && token.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// Local branch named by a `refs/...` token, if it is a head.
fn branch_from_ref(token: &str) -> Option<String> {
    token
        .strip_prefix("refs/heads/")
        .filter(|name| !name.is_empty())
        .map(|name| name.to_string())
}

/// Branch from `(HEAD -> main)`, `(main)` or `(HEAD -> main, origin/main)`.
fn branch_from_decoration(text: &str) -> Option<String> {
    // Tolerate a fragment that lost its opening or closing parenthesis
    // because the graph line was cut mid-decoration.
    let inner = text.trim();
    let inner = inner.strip_prefix('(').unwrap_or(inner);
    let inner = inner.strip_suffix(')').unwrap_or(inner);
    for part in inner.split(',') {
        let part = part.trim();
        // Tags decorate a commit but do not name a branch.
        if part.is_empty() || part.starts_with("tag:") {
            continue;
        }
        if let Some(name) = part.strip_prefix("HEAD -> ") {
            return non_empty(name);
        }
        // Any other `a -> b` is a symbolic remote ref, not a local branch.
        if part.contains("->") {
            continue;
        }
        return non_empty(part);
    }
    None
}

/// Trimmed string, or `None` when nothing is left.
fn non_empty(text: &str) -> Option<String> {
    let text = text.trim();
    if text.is_empty() {
        None
    } else {
        Some(text.to_string())
    }
}

/// Parents recorded for `hash`, empty when the commit is unknown.
pub fn parents_of(commits: &[Commit], hash: &str) -> Vec<String> {
    commits
        .iter()
        .find(|commit| commit.hash == hash)
        .map(|commit| commit.parents.clone())
        .unwrap_or_default()
}

/// True when the commit joins more than one parent.
pub fn is_merge(commit: &Commit) -> bool {
    commit.parents.len() > 1
}

/// Branch attached by the log decoration, if any.
pub fn branch_of(commit: &Commit) -> Option<&str> {
    commit.branch.as_deref()
}

/// One line describing the history: commits and merges.
pub fn summary(commits: &[Commit]) -> String {
    let merges = commits.iter().filter(|commit| is_merge(commit)).count();
    format!("{} commit(s), {} merge", commits.len(), merges)
}

/// Newest commit, which is the first row of the log.
pub fn head(commits: &[Commit]) -> Option<&Commit> {
    commits.first()
}

/// Render one graph row per commit, newest first, capped at `width` chars.
///
/// Each row is the lane graph, then the hash, then the subject. Lane slots
/// hold the commit each lane expects next; a commit keeps the lane that
/// expected it, and a commit that was never expected opens a lane.
pub fn render(commits: &[Commit], width: usize) -> Vec<String> {
    let mut lanes: Vec<Option<String>> = Vec::new();
    let mut rows = Vec::with_capacity(commits.len());

    for commit in commits {
        // Several lanes can expect one commit when a branch rejoins its base;
        // the leftmost becomes the commit's lane and the others close.
        let matching: Vec<usize> = lanes
            .iter()
            .enumerate()
            .filter(|(_, slot)| slot.as_deref() == Some(commit.hash.as_str()))
            .map(|(index, _)| index)
            .collect();
        let lane = match matching.first() {
            Some(&index) => index,
            None => open_lane(&mut lanes),
        };

        let mut cells: Vec<char> = lanes
            .iter()
            .map(|slot| if slot.is_some() { '|' } else { ' ' })
            .collect();
        cells[lane] = '*';
        for &closed in matching.iter().skip(1) {
            cells[closed] = '/';
            lanes[closed] = None;
        }

        // Every parent after the first starts a new line to the right, unless
        // that line already exists (two merges sharing a branch).
        for parent in commit.parents.iter().skip(1) {
            if lanes.iter().any(|slot| slot.as_deref() == Some(parent.as_str())) {
                continue;
            }
            lanes.push(Some(parent.clone()));
            cells.push('\\');
        }

        // The first parent continues this commit's lane; a root ends it.
        lanes[lane] = commit.parents.first().cloned();
        while matches!(lanes.last(), Some(None)) {
            lanes.pop();
        }

        let row = row_text(&graph_string(&cells), commit);
        rows.push(fit_row(row, width));
    }

    rows
}

/// Index of a free lane, reusing holes before growing to the right.
fn open_lane(lanes: &mut Vec<Option<String>>) -> usize {
    match lanes.iter().position(Option::is_none) {
        Some(index) => index,
        None => {
            lanes.push(None);
            lanes.len() - 1
        }
    }
}

/// Join lane cells with one space each, dropping trailing blanks.
fn graph_string(cells: &[char]) -> String {
    let mut graph = String::new();
    for (index, cell) in cells.iter().enumerate() {
        if index > 0 {
            graph.push(' ');
        }
        graph.push(*cell);
    }
    while graph.ends_with(' ') {
        graph.pop();
    }
    graph
}

/// Graph prefix plus hash and subject, omitting empty fields.
fn row_text(graph: &str, commit: &Commit) -> String {
    let mut row = String::from(graph);
    if !commit.hash.is_empty() {
        row.push(' ');
        row.push_str(&commit.hash);
    }
    if !commit.subject.is_empty() {
        row.push(' ');
        row.push_str(&commit.subject);
    }
    row
}

/// Truncate `row` to `width` characters, marking the cut with `...`.
fn fit_row(row: String, width: usize) -> String {
    if width == 0 {
        return String::new();
    }
    if row.chars().count() <= width {
        return row;
    }
    if width <= 3 {
        // No room for content beside the marker; keep the row inside the cap.
        return "...".chars().take(width).collect();
    }
    let mut out: String = row.chars().take(width - 3).collect();
    out.push_str("...");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn commit(hash: &str, parents: &[&str]) -> Commit {
        Commit {
            hash: hash.to_string(),
            parents: parents.iter().map(|parent| parent.to_string()).collect(),
            subject: String::new(),
            branch: None,
        }
    }

    #[test]
    fn parse_plain_line() {
        let commits = parse("abc123 def456 refs/heads/main Subject text\n");
        assert_eq!(commits.len(), 1);
        assert_eq!(commits[0].hash, "abc123");
        assert_eq!(commits[0].parents, vec!["def456"]);
        assert_eq!(commits[0].subject, "Subject text");
        assert_eq!(commits[0].branch.as_deref(), Some("main"));
    }

    #[test]
    fn parse_decorated_line_with_head() {
        let commits = parse("| * abc123 (HEAD -> main) Subject\n");
        assert_eq!(commits.len(), 1);
        assert_eq!(commits[0].hash, "abc123");
        assert!(commits[0].parents.is_empty());
        assert_eq!(commits[0].subject, "Subject");
        assert_eq!(commits[0].branch.as_deref(), Some("main"));
    }

    #[test]
    fn branch_extraction() {
        let commits = parse(
            "a1b2c3 refs/heads/feature Work\n\
             d4e5f6 (main) Plain\n\
             f7a8b9 (tag: v1.0) Tagged\n",
        );
        assert_eq!(branch_of(&commits[0]), Some("feature"));
        assert_eq!(branch_of(&commits[1]), Some("main"));
        assert_eq!(branch_of(&commits[2]), None);
        assert_eq!(branch_of(&commit("dead", &[])), None);
    }

    #[test]
    fn dedupe_keeps_first() {
        let commits = parse("abc123 First\nabc123 Second\n");
        assert_eq!(commits.len(), 1);
        assert_eq!(commits[0].subject, "First");
    }

    #[test]
    fn parents_of_finds_and_misses() {
        let commits = parse("aaa111 bbb222 ccc333 Merge\n");
        assert_eq!(
            parents_of(&commits, "aaa111"),
            vec!["bbb222".to_string(), "ccc333".to_string()]
        );
        assert!(parents_of(&commits, "missing").is_empty());
    }

    #[test]
    fn is_merge_needs_two_parents() {
        assert!(is_merge(&commit("m", &["a", "b"])));
        assert!(!is_merge(&commit("c", &["a"])));
        assert!(!is_merge(&commit("r", &[])));
    }

    #[test]
    fn render_simple_two_commits_same_lane() {
        let commits = vec![commit("aaa", &["bbb"]), commit("bbb", &[])];
        let rows = render(&commits, 80);
        assert_eq!(rows.len(), 2);
        assert!(rows[0].starts_with("* aaa"));
        assert!(rows[1].starts_with("* bbb"));
        assert_eq!(rows[0].find('*'), rows[1].find('*'));
    }

    #[test]
    fn render_merge_row_contains_backslash() {
        let commits = vec![
            commit("merge", &["main1", "side1"]),
            commit("main1", &[]),
            commit("side1", &[]),
        ];
        let rows = render(&commits, 80);
        assert!(rows[0].contains('\\'), "merge row was {:?}", rows[0]);
    }

    #[test]
    fn render_closes_rejoined_lane_with_slash() {
        let commits = vec![
            commit("merge", &["main1", "side1"]),
            commit("main1", &["base"]),
            commit("side1", &["base"]),
            commit("base", &[]),
        ];
        let rows = render(&commits, 80);
        assert!(rows[0].contains('\\'));
        assert!(rows[1].contains('|'));
        assert!(rows[3].contains('/'), "base row was {:?}", rows[3]);
    }

    #[test]
    fn width_caps_rows_with_ellipsis() {
        let mut top = commit("abcdef", &[]);
        top.subject = "A subject that is much too long for the cap".to_string();
        let rows = render(&[top], 12);
        assert_eq!(rows[0].chars().count(), 12);
        assert!(rows[0].ends_with("..."));
        assert_eq!(render(&[commit("abcdef", &[])], 0), vec![String::new()]);
    }

    #[test]
    fn summary_counts_commits_and_merges() {
        let commits = parse("m111 a111 b111 Merge\na111 Base\nb111 Side\n");
        assert_eq!(summary(&commits), "3 commit(s), 1 merge");
        assert_eq!(summary(&[]), "0 commit(s), 0 merge");
    }

    #[test]
    fn head_is_first_commit() {
        let commits = parse("first One\nsecond Two\n");
        assert_eq!(head(&commits).map(|commit| commit.hash.as_str()), Some("first"));
        assert!(head(&[]).is_none());
    }

    #[test]
    fn empty_input() {
        assert!(parse("").is_empty());
        assert!(parse("|\\\n").is_empty());
        assert!(render(&[], 80).is_empty());
    }
}
