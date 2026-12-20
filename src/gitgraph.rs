//! Parsing for the Git log / history graph and name-status diffs.
//!
//! `git log --graph --oneline --decorate` mixes a graph column drawn with
//! `|`, `/`, `\`, `*` and `_` with, on commit lines, an abbreviated hash,
//! optional decorations in parentheses and the commit subject.
//! `git diff --name-status` is a separate tab-separated stream of status
//! tokens and paths. Both parsers are line oriented, tolerate CRLF, and skip
//! malformed lines instead of panicking.

use std::collections::BTreeMap;

/// Minimum length of an abbreviated commit hash (`--oneline` uses 7).
const MIN_HASH_LEN: usize = 7;
/// A full SHA-1 hash is 40 hex characters.
const MAX_HASH_LEN: usize = 40;

/// One commit from `git log --graph --oneline --decorate`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GraphCommit {
    /// Abbreviated (or full) commit hash.
    pub hash: String,
    /// Commit subject, with decorations removed.
    pub subject: String,
    /// Decoration entries, e.g. `HEAD -> main`, `tag: v1.0`, `origin/main`.
    pub refs: Vec<String>,
    /// Graph column prefix of the commit's line, e.g. `| *`.
    pub graph: String,
}

/// One entry from `git diff --name-status`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileChange {
    /// Status letter: `M`, `A`, `D`, `R`, `C`, ...
    pub status: char,
    /// Destination path (the new name for renames and copies).
    pub path: String,
}

/// Parse a `git log --graph --oneline --decorate` dump into commits.
///
/// Graph continuation lines (`|\`, `|/`, `| _`, ...) carry no commit and are
/// skipped. Lines whose graph prefix is not made of graph characters, or that
/// have no valid abbreviated hash, are skipped too.
pub fn parse_log(text: &str) -> Vec<GraphCommit> {
    let mut commits = Vec::new();
    for raw in text.split('\n') {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        if let Some(commit) = parse_commit_line(line) {
            commits.push(commit);
        }
    }
    commits
}

fn parse_commit_line(line: &str) -> Option<GraphCommit> {
    let star = line.find('*')?;
    // Everything before the commit marker must be graph drawing, otherwise
    // this is some other line that happens to contain a star.
    if !line[..star].chars().all(is_graph_char) {
        return None;
    }

    // Merge lines pad between `*` and the hash with connectors (`*   hash`,
    // `*---.   hash`) and with other lanes (`* | hash`).
    let after = &line[star + 1..];
    let padding = after.len()
        - after
            .trim_start_matches(|ch: char| is_graph_char(ch) || ch == '-' || ch == '.')
            .len();
    let rest = &after[padding..];

    let hash_end = rest.find(char::is_whitespace).unwrap_or(rest.len());
    let hash = &rest[..hash_end];
    if !is_abbrev_hash(hash) {
        return None;
    }

    let tail = rest[hash_end..].trim_start();
    let (refs, subject) = split_decorations(tail);
    Some(GraphCommit {
        hash: hash.to_string(),
        subject,
        refs,
        graph: line[..star + 1 + padding].trim_end().to_string(),
    })
}

fn is_abbrev_hash(token: &str) -> bool {
    (MIN_HASH_LEN..=MAX_HASH_LEN).contains(&token.len())
        && token.chars().all(|ch| ch.is_ascii_hexdigit())
}

/// Split `(HEAD -> main, tag: v1.0) Subject` into refs and subject.
fn split_decorations(rest: &str) -> (Vec<String>, String) {
    let Some(inner) = rest.strip_prefix('(') else {
        return (Vec::new(), rest.trim().to_string());
    };
    let Some(close) = inner.find(')') else {
        return (Vec::new(), rest.trim().to_string());
    };
    let refs = inner[..close]
        .split(',')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(str::to_string)
        .collect();
    (refs, inner[close + 1..].trim().to_string())
}

/// Maximum number of lanes visible at once in the graph column.
///
/// In a git graph row every non-space glyph occupies its own column, so the
/// widest row's glyph count is the number of concurrent lanes. Commit lines
/// contribute only their graph prefix; the hash and subject are ignored.
pub fn lane_count(lines: &[&str]) -> usize {
    lines.iter().map(|line| graph_lanes(line)).max().unwrap_or(0)
}

fn graph_lanes(line: &str) -> usize {
    let mut lanes = 0;
    for ch in line.chars() {
        if is_graph_glyph(ch) {
            lanes += 1;
        } else if !ch.is_whitespace() {
            break;
        }
    }
    lanes
}

fn is_graph_glyph(ch: char) -> bool {
    matches!(ch, '|' | '/' | '\\' | '*' | '_')
}

fn is_graph_char(ch: char) -> bool {
    ch == ' ' || is_graph_glyph(ch)
}

/// Render a commit's refs for a compact label: HEAD first, then tags, then
/// branches sorted alphabetically.
pub fn pretty_refs(commit: &GraphCommit) -> String {
    let mut head = Vec::new();
    let mut tags = Vec::new();
    let mut branches = Vec::new();
    for reference in &commit.refs {
        let reference = reference.trim();
        if reference.is_empty() {
            continue;
        }
        if reference == "HEAD" || reference.starts_with("HEAD ") {
            head.push(reference.to_string());
        } else if reference.starts_with("tag: ") {
            tags.push(reference.to_string());
        } else {
            branches.push(reference.to_string());
        }
    }
    tags.sort();
    branches.sort();
    head.into_iter()
        .chain(tags)
        .chain(branches)
        .collect::<Vec<_>>()
        .join(", ")
}

/// One commit with its parent hashes from `git log --pretty=format:%H %P`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Node {
    pub hash: String,
    pub parents: Vec<String>,
}

/// Parse `%H %P` lines into nodes; lines without a valid hash are skipped.
pub fn parse_parents(text: &str) -> Vec<Node> {
    text.split('\n')
        .filter_map(|raw| {
            let line = raw.strip_suffix('\r').unwrap_or(raw);
            let mut tokens = line.split_whitespace();
            let hash = tokens.next()?;
            if !is_abbrev_hash(hash) {
                return None;
            }
            Some(Node {
                hash: hash.to_string(),
                parents: tokens
                    .filter(|parent| is_abbrev_hash(parent))
                    .map(str::to_string)
                    .collect(),
            })
        })
        .collect()
}

/// Parent relationships across merges, built from `%H %P` lines.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Topology {
    /// Commit -> its parents, in the order git printed them.
    parents: BTreeMap<String, Vec<String>>,
}

impl Topology {
    pub fn from_nodes(nodes: &[Node]) -> Topology {
        let mut parents = BTreeMap::new();
        for node in nodes {
            parents
                .entry(node.hash.clone())
                .or_insert_with(|| node.parents.clone());
        }
        Topology { parents }
    }

    pub fn from_text(text: &str) -> Topology {
        Self::from_nodes(&parse_parents(text))
    }

    pub fn commits(&self) -> usize {
        self.parents.len()
    }

    pub fn parents(&self, hash: &str) -> &[String] {
        self.parents.get(hash).map(Vec::as_slice).unwrap_or(&[])
    }

    /// Commits that name `hash` as a parent, sorted.
    pub fn children(&self, hash: &str) -> Vec<String> {
        self.parents
            .iter()
            .filter(|(_, parents)| parents.iter().any(|parent| parent == hash))
            .map(|(child, _)| child.clone())
            .collect()
    }

    pub fn is_merge(&self, hash: &str) -> bool {
        self.parents(hash).len() > 1
    }

    /// Merge commits, sorted.
    pub fn merge_points(&self) -> Vec<String> {
        self.parents
            .keys()
            .filter(|hash| self.is_merge(hash))
            .cloned()
            .collect()
    }

    /// Commits whose parents are all outside the graph (the oldest shown).
    pub fn roots(&self) -> Vec<String> {
        self.parents
            .iter()
            .filter(|(_, parents)| {
                parents
                    .iter()
                    .all(|parent| !self.parents.contains_key(parent))
            })
            .map(|(hash, _)| hash.clone())
            .collect()
    }

    /// Commits that no other commit names as a parent (the tips).
    pub fn heads(&self) -> Vec<String> {
        self.parents
            .keys()
            .filter(|hash| self.children(hash).is_empty())
            .cloned()
            .collect()
    }

    /// Longest distance to a root; 0 for a root. Malformed cycles stop at the
    /// repeated commit instead of recursing forever.
    pub fn depth(&self, hash: &str) -> usize {
        let mut visiting = Vec::new();
        self.depth_inner(hash, &mut visiting)
    }

    fn depth_inner(&self, hash: &str, visiting: &mut Vec<String>) -> usize {
        if visiting.iter().any(|seen| seen == hash) {
            return 0;
        }
        visiting.push(hash.to_string());
        let depth = self
            .parents(hash)
            .iter()
            .map(|parent| 1 + self.depth_inner(parent, visiting))
            .max()
            .unwrap_or(0);
        visiting.pop();
        depth
    }

    /// All `(parent, child)` edges, sorted.
    pub fn edges(&self) -> Vec<(String, String)> {
        let mut edges = Vec::new();
        for (child, parents) in &self.parents {
            for parent in parents {
                edges.push((parent.clone(), child.clone()));
            }
        }
        edges.sort();
        edges
    }

    /// One-line totals for the graph window header.
    pub fn summary(&self) -> String {
        format!(
            "{} commit(s), {} merge(s), {} head(s)",
            self.commits(),
            self.merge_points().len(),
            self.heads().len()
        )
    }
}

/// Parse `git diff --name-status` output.
///
/// Each line is a status token (`M`, `A`, `D`, `R100`, `C75`, ...) followed by
/// one or two tab-separated paths. Renames and copies keep the destination
/// path, matching the VCS window's `git status` view. The `old -> new` form is
/// understood too, including paths that contain the arrow inside quotes.
pub fn parse_name_status(text: &str) -> Vec<FileChange> {
    let mut changes = Vec::new();
    for raw in text.split('\n') {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        if line.trim().is_empty() {
            continue;
        }
        if let Some(change) = parse_name_status_line(line) {
            changes.push(change);
        }
    }
    changes
}

fn parse_name_status_line(line: &str) -> Option<FileChange> {
    let (token, rest) = match line.split_once('\t') {
        Some((token, rest)) => (token, rest),
        None => {
            let (token, rest) = line.trim_start().split_once(char::is_whitespace)?;
            (token, rest.trim_start())
        }
    };
    let status = token.trim().chars().next()?;
    if !status.is_ascii_alphabetic() || rest.trim().is_empty() {
        return None;
    }

    let path = if status == 'R' || status == 'C' {
        rename_destination(rest)
    } else {
        first_field(rest)
    };
    Some(FileChange {
        status,
        path: unquote_path(path.trim()),
    })
}

fn first_field(text: &str) -> &str {
    text.split('\t').next().unwrap_or(text)
}

/// Pick the destination of a rename/copy: the second tab-separated field when
/// present, otherwise the text after ` -> ` (ignoring arrows in quotes).
fn rename_destination(text: &str) -> &str {
    let mut fields = text.split('\t');
    let first = fields.next().unwrap_or("");
    if let Some(destination) = fields.next() {
        return destination;
    }
    split_rename_arrow(first).unwrap_or(first)
}

fn split_rename_arrow(text: &str) -> Option<&str> {
    let mut quoted = false;
    let mut escaped = false;
    for (index, ch) in text.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' if quoted => escaped = true,
            '"' => quoted = !quoted,
            ' ' if !quoted => {
                if let Some(rest) = text
                    .get(index..)
                    .and_then(|tail| tail.strip_prefix(" -> "))
                {
                    return Some(rest);
                }
            }
            _ => {}
        }
    }
    None
}

/// Remove Git's surrounding quotes and the escapes name-status emits.
fn unquote_path(path: &str) -> String {
    let Some(inner) = path
        .strip_prefix('"')
        .and_then(|text| text.strip_suffix('"'))
    else {
        return path.to_string();
    };

    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        match chars.next() {
            Some('\\') => out.push('\\'),
            Some('"') => out.push('"'),
            Some('t') => out.push('\t'),
            Some('n') => out.push('\n'),
            // Keep unknown escapes (e.g. octal UTF-8) visible.
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const MERGE_LOG: &str = r"*   d1e2f3a (HEAD -> main) Merge branch 'feature'
|\
| * 9a8b7c6 (feature) Feature commit
| * 5d4c3b2 More feature work
* | 1f2e3d4 Mainline commit
|/
* 0a1b2c3 (tag: v0.9, origin/main) Base commit
";

    fn commit_with_refs(refs: &[&str]) -> GraphCommit {
        GraphCommit {
            hash: "abc1234".to_string(),
            subject: "Subject".to_string(),
            refs: refs.iter().map(|reference| reference.to_string()).collect(),
            graph: "*".to_string(),
        }
    }

    #[test]
    fn parses_realistic_graph_log() {
        let commits = parse_log(MERGE_LOG);
        let hashes: Vec<&str> = commits.iter().map(|commit| commit.hash.as_str()).collect();
        assert_eq!(
            hashes,
            vec!["d1e2f3a", "9a8b7c6", "5d4c3b2", "1f2e3d4", "0a1b2c3"]
        );
        assert_eq!(commits[0].subject, "Merge branch 'feature'");
        assert_eq!(commits[0].refs, vec!["HEAD -> main"]);
        assert_eq!(commits[2].subject, "More feature work");
        assert_eq!(commits[4].refs, vec!["tag: v0.9", "origin/main"]);
    }

    #[test]
    fn keeps_graph_column() {
        let commits = parse_log(MERGE_LOG);
        let graphs: Vec<&str> = commits.iter().map(|commit| commit.graph.as_str()).collect();
        assert_eq!(graphs, vec!["*", "| *", "| *", "* |", "*"]);
    }

    #[test]
    fn extracts_decorations() {
        let commits = parse_log("* abc1234 (HEAD -> main, origin/main, tag: v1.0) Subject\n");
        assert_eq!(
            commits[0].refs,
            vec!["HEAD -> main", "origin/main", "tag: v1.0"]
        );
        assert_eq!(commits[0].subject, "Subject");
    }

    #[test]
    fn commit_without_decorations() {
        let commits = parse_log("* abc1234 Plain subject\n");
        assert_eq!(commits.len(), 1);
        assert!(commits[0].refs.is_empty());
        assert_eq!(commits[0].subject, "Plain subject");
    }

    #[test]
    fn subject_keeps_parentheses_after_decorations() {
        let commits = parse_log("* abc1234 (HEAD -> main) fix (parser) edge\n");
        assert_eq!(commits[0].refs, vec!["HEAD -> main"]);
        assert_eq!(commits[0].subject, "fix (parser) edge");
    }

    #[test]
    fn skips_graph_lines_and_invalid_hashes() {
        let log = "|\\\n|/\n| _\n* abc123 too short\n* zzz1234 not hex\n*\n";
        assert!(parse_log(log).is_empty());
    }

    #[test]
    fn accepts_full_hash() {
        let hash = "0123456789abcdef0123456789abcdef01234567";
        let commits = parse_log(&format!("* {} Full hash\n", hash));
        assert_eq!(commits.len(), 1);
        assert_eq!(commits[0].hash, hash);
    }

    #[test]
    fn handles_crlf() {
        let log = "* abc1234 (HEAD -> main) First\r\n|\\\r\n* def5678 Second\r\n";
        let commits = parse_log(log);
        assert_eq!(commits.len(), 2);
        assert_eq!(commits[0].subject, "First");
        assert_eq!(commits[1].hash, "def5678");
        assert_eq!(commits[1].graph, "*");
    }

    #[test]
    fn empty_log() {
        assert!(parse_log("").is_empty());
        assert!(parse_log("\n\r\n").is_empty());
    }

    #[test]
    fn octopus_merge_connectors_still_find_the_hash() {
        let commits = parse_log("*-.   abc1234 Merge branches 'a' and 'b'\n|\\ \\\n");
        assert_eq!(commits.len(), 1);
        assert_eq!(commits[0].hash, "abc1234");
        assert_eq!(commits[0].graph, "*-.");
    }

    #[test]
    fn lane_count_tracks_widest_row() {
        let lines = [
            "*   abc1234 merge",
            "|\\",
            "| * def5678 feature",
            "| | * 1234567 other",
            "|/",
            "* 7654321 base",
        ];
        assert_eq!(lane_count(&lines), 3);
    }

    #[test]
    fn lane_count_empty() {
        assert_eq!(lane_count(&[]), 0);
        assert_eq!(lane_count(&["", "   "]), 0);
    }

    #[test]
    fn lane_count_ignores_subject_characters() {
        let lines = ["* abc1234 subject | with * stars"];
        assert_eq!(lane_count(&lines), 1);
    }

    #[test]
    fn pretty_refs_orders_head_tags_branches() {
        let commit = commit_with_refs(&["origin/main", "tag: v1.0", "HEAD -> main", "dev"]);
        assert_eq!(
            pretty_refs(&commit),
            "HEAD -> main, tag: v1.0, dev, origin/main"
        );
    }

    #[test]
    fn pretty_refs_handles_empty_and_plain_head() {
        assert_eq!(pretty_refs(&commit_with_refs(&[])), "");
        assert_eq!(
            pretty_refs(&commit_with_refs(&["main", "HEAD", "tag: v2"])),
            "HEAD, tag: v2, main"
        );
    }

    #[test]
    fn parses_name_status_mixed() {
        let diff = "M\tsrc/main.rs\nA\tsrc/new.rs\nD\tgone.rs\nT\tlink\n";
        assert_eq!(
            parse_name_status(diff),
            vec![
                FileChange {
                    status: 'M',
                    path: "src/main.rs".to_string(),
                },
                FileChange {
                    status: 'A',
                    path: "src/new.rs".to_string(),
                },
                FileChange {
                    status: 'D',
                    path: "gone.rs".to_string(),
                },
                FileChange {
                    status: 'T',
                    path: "link".to_string(),
                },
            ]
        );
    }

    #[test]
    fn rename_keeps_destination_path() {
        let diff = "R100\tsrc/old.rs\tsrc/new.rs\nC75\ta.rs\tb.rs\n";
        let changes = parse_name_status(diff);
        assert_eq!(changes[0].status, 'R');
        assert_eq!(changes[0].path, "src/new.rs");
        assert_eq!(changes[1].status, 'C');
        assert_eq!(changes[1].path, "b.rs");
    }

    #[test]
    fn rename_arrow_form_and_quoted_paths() {
        let diff = "R087\t\"old -> name.rs\" -> \"new -> name.rs\"\n";
        assert_eq!(
            parse_name_status(diff),
            vec![FileChange {
                status: 'R',
                path: "new -> name.rs".to_string(),
            }]
        );
    }

    #[test]
    fn modified_path_keeps_arrow_text() {
        let changes = parse_name_status("M\tsrc/a -> b.rs\n");
        assert_eq!(changes[0].path, "src/a -> b.rs");
    }

    #[test]
    fn name_status_handles_crlf_and_empty() {
        assert!(parse_name_status("").is_empty());
        let changes = parse_name_status("M\ta.rs\r\nD\tb.rs\r\n");
        assert_eq!(changes.len(), 2);
        assert_eq!(changes[0].path, "a.rs");
        assert_eq!(changes[1].status, 'D');
    }

    #[test]
    fn name_status_unquotes_paths() {
        let changes = parse_name_status("M\t\"dir/my file.txt\"\n");
        assert_eq!(changes[0].path, "dir/my file.txt");
    }

    #[test]
    fn parse_parents_reads_hashes_and_skips_junk() {
        let text = "d1e2f3a 9a8b7c6 5d4c3b2\n\
                    1f2e3d4\n\
                    not-a-hash zzz\n\
                    \n";
        let nodes = parse_parents(text);
        assert_eq!(nodes.len(), 2);
        assert_eq!(nodes[0].hash, "d1e2f3a");
        assert_eq!(nodes[0].parents, vec!["9a8b7c6", "5d4c3b2"]);
        assert!(nodes[1].parents.is_empty());
    }

    /// d (merge) -> b, c; b -> a; c -> a. Hashes are 7 hex chars like git's.
    fn diamond() -> Topology {
        Topology::from_text(
            "ddddddd bbbbbbb ccccccc\nbbbbbbb aaaaaaa\nccccccc aaaaaaa\naaaaaaa\n",
        )
    }

    #[test]
    fn topology_reads_parents_children_and_merges() {
        let graph = diamond();
        assert_eq!(graph.commits(), 4);
        assert_eq!(
            graph.parents("ddddddd"),
            ["bbbbbbb".to_string(), "ccccccc".to_string()]
        );
        assert_eq!(
            graph.children("aaaaaaa"),
            ["bbbbbbb".to_string(), "ccccccc".to_string()]
        );
        assert!(graph.is_merge("ddddddd"));
        assert!(!graph.is_merge("bbbbbbb"));
        assert_eq!(graph.merge_points(), vec!["ddddddd".to_string()]);
    }

    #[test]
    fn topology_roots_heads_and_depth() {
        let graph = diamond();
        assert_eq!(graph.roots(), vec!["aaaaaaa".to_string()]);
        assert_eq!(graph.heads(), vec!["ddddddd".to_string()]);
        assert_eq!(graph.depth("aaaaaaa"), 0);
        assert_eq!(graph.depth("ddddddd"), 2);
    }

    #[test]
    fn topology_depth_is_cycle_safe() {
        let graph = Topology::from_text("aaaaaaa bbbbbbb\nbbbbbbb aaaaaaa\n");
        assert!(graph.depth("aaaaaaa") <= 2);
        assert!(graph.depth("bbbbbbb") <= 2);
    }

    #[test]
    fn topology_edges_are_sorted() {
        assert_eq!(
            diamond().edges(),
            vec![
                ("aaaaaaa".to_string(), "bbbbbbb".to_string()),
                ("aaaaaaa".to_string(), "ccccccc".to_string()),
                ("bbbbbbb".to_string(), "ddddddd".to_string()),
                ("ccccccc".to_string(), "ddddddd".to_string()),
            ]
        );
    }

    #[test]
    fn topology_summary_counts() {
        assert_eq!(diamond().summary(), "4 commit(s), 1 merge(s), 1 head(s)");
    }

    #[test]
    fn topology_empty_is_quiet() {
        let graph = Topology::default();
        assert_eq!(graph.commits(), 0);
        assert_eq!(graph.depth("missing"), 0);
        assert!(graph.parents("missing").is_empty());
        assert_eq!(graph.summary(), "0 commit(s), 0 merge(s), 0 head(s)");
    }

    #[test]
    fn topology_keeps_the_first_node_for_a_repeated_hash() {
        let nodes = vec![
            Node {
                hash: "a".to_string(),
                parents: vec!["b".to_string()],
            },
            Node {
                hash: "a".to_string(),
                parents: vec!["c".to_string()],
            },
        ];
        let graph = Topology::from_nodes(&nodes);
        assert_eq!(graph.parents("a"), ["b".to_string()]);
    }
}
