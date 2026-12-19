//! History browser model for the Git log window.
//!
//! The browser parses a `git log` stream, filters commits by path, author or
//! branch, and exposes one selected commit's change for inspection.
//!
//! # Input format
//!
//! One commit per block, usually newest first:
//!
//! ```text
//! commit <hash> [<parent>...] [(<ref>[, <ref>...])]
//! Merge: <parent> [<parent>...]
//! Author: <name> <email>
//! Date: <date>
//!
//!     <message line>
//!     ...
//!
//! <STATUS>	<path>
//! <STATUS>	<old path>	<new path>
//! ```
//!
//! This is the output of `git log --format="commit %H %P%d" --name-status`
//! (parents on every header line, decorations in parentheses) and it also
//! accepts the classic `git log --decorate --name-status`, where parents only
//! appear on `Merge:` lines. `AuthorDate:` and `CommitDate:` headers are
//! understood; the committer identity itself is ignored. Change lines use
//! `git diff --name-status` tokens (`M`, `A`, `D`, `R100`, `C75`, ...) and
//! renames keep the source path in [`Change::old_path`]. Quoted paths are
//! unquoted the way Git quotes them.
//!
//! Parsing is line oriented, tolerates CRLF, and skips malformed lines instead
//! of panicking.
//!
//! # Branch filter
//!
//! A commit belongs to a branch when the branch names one of its refs, or when
//! it is an ancestor of such a commit. Ancestry follows parent hashes, so the
//! header must carry `%P` (or `Merge:` lines) for the branch filter to see
//! history beyond the branch tip.

/// Shortest hash prefix accepted when matching an abbreviated hash.
const MIN_PREFIX: usize = 4;
/// Length of the abbreviated hash shown in the UI.
const SHORT_LEN: usize = 7;

// ---------------------------------------------------------------- changes

/// One path changed by a commit, from `git diff --name-status`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    /// Status letter, upper-cased: `M`, `A`, `D`, `R`, `C`, `T`, `U`, ...
    pub status: char,
    /// Destination path (the new name for renames and copies).
    pub path: String,
    /// Source path for renames and copies.
    pub old_path: Option<String>,
}

impl Change {
    /// A rename (`R`) or copy (`C`) carries an old path.
    pub fn is_rename(&self) -> bool {
        self.status == 'R'
    }

    pub fn is_copy(&self) -> bool {
        self.status == 'C'
    }

    /// One-line label: `M src/main.rs`, `R src/a.rs -> src/b.rs`.
    pub fn label(&self) -> String {
        match &self.old_path {
            Some(old) => format!("{} {} -> {}", self.status, old, self.path),
            None => format!("{} {}", self.status, self.path),
        }
    }
}

/// Counts per change kind for one commit.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ChangeSummary {
    /// Total number of changed paths.
    pub files: usize,
    pub added: usize,
    pub modified: usize,
    pub deleted: usize,
    pub renamed: usize,
    /// Copies, type changes, conflicts and anything else.
    pub other: usize,
}

impl ChangeSummary {
    pub fn is_empty(&self) -> bool {
        self.files == 0
    }
}

// ---------------------------------------------------------------- commits

/// One commit of the history.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Commit {
    /// Object name exactly as printed in the header.
    pub hash: String,
    /// Parent object names, in header order, without duplicates.
    pub parents: Vec<String>,
    /// Author name.
    pub author: String,
    /// Author email, empty when the header had none.
    pub email: String,
    /// Author date as printed by Git.
    pub date: String,
    /// Decoration entries: `HEAD -> main`, `tag: v1.0`, `origin/main`.
    pub refs: Vec<String>,
    /// First non-empty message line.
    pub subject: String,
    /// Full message, without the four-space Git indentation.
    pub message: String,
    /// Paths changed by the commit.
    pub changes: Vec<Change>,
}

impl Commit {
    /// Abbreviated hash for display, safe for short or non-ASCII names.
    pub fn short_hash(&self) -> &str {
        self.hash.get(..SHORT_LEN).unwrap_or(self.hash.as_str())
    }

    /// A merge commit has more than one parent.
    pub fn is_merge(&self) -> bool {
        self.parents.len() > 1
    }

    /// True when the commit changed `path`.
    ///
    /// Both sides are normalized to `/` separators and compared
    /// case-insensitively, so a Windows path or a directory prefix matches.
    /// An empty query matches every commit, including one without changes.
    pub fn touches(&self, path: &str) -> bool {
        let needle = normalize_path(path).to_lowercase();
        if needle.is_empty() {
            return true;
        }
        self.changes.iter().any(|change| {
            normalize_path(&change.path)
                .to_lowercase()
                .contains(&needle)
                || change.old_path.as_deref().map_or(false, |old| {
                    normalize_path(old).to_lowercase().contains(&needle)
                })
        })
    }

    /// True when `author` is a case-insensitive substring of the name or email.
    /// An empty query matches every commit.
    pub fn authored_by(&self, author: &str) -> bool {
        let needle = author.trim().to_lowercase();
        if needle.is_empty() {
            return true;
        }
        self.author.to_lowercase().contains(&needle)
            || self.email.to_lowercase().contains(&needle)
    }

    /// Destination paths of all changes, in name-status order.
    pub fn changed_paths(&self) -> Vec<&str> {
        self.changes.iter().map(|change| change.path.as_str()).collect()
    }

    /// Count the changes by kind.
    pub fn summary(&self) -> ChangeSummary {
        let mut summary = ChangeSummary::default();
        for change in &self.changes {
            summary.files += 1;
            match change.status {
                'A' => summary.added += 1,
                'M' => summary.modified += 1,
                'D' => summary.deleted += 1,
                'R' => summary.renamed += 1,
                _ => summary.other += 1,
            }
        }
        summary
    }
}

/// Parse a `git log` stream into commits, skipping malformed lines.
///
/// Text before the first `commit` header is ignored. A header always starts a
/// new commit, so a truncated block still yields the fields that were read.
pub fn parse_log(text: &str) -> Vec<Commit> {
    let mut commits = Vec::new();
    let mut current: Option<Commit> = None;
    let mut message: Vec<String> = Vec::new();

    for raw in text.split('\n') {
        let line = raw.strip_suffix('\r').unwrap_or(raw);

        if let Some((hash, parents, refs)) = parse_header(line) {
            if let Some(mut commit) = current.take() {
                finish_message(&mut commit, &mut message);
                commits.push(commit);
            }
            current = Some(Commit {
                hash,
                parents,
                author: String::new(),
                email: String::new(),
                date: String::new(),
                refs,
                subject: String::new(),
                message: String::new(),
                changes: Vec::new(),
            });
            continue;
        }

        let Some(commit) = current.as_mut() else {
            continue;
        };

        if let Some(rest) = line.strip_prefix("Merge:") {
            for parent in rest.split_whitespace() {
                if !commit.parents.iter().any(|known| known == parent) {
                    commit.parents.push(parent.to_string());
                }
            }
        } else if let Some(rest) = line.strip_prefix("Author:") {
            let (name, email) = split_identity(rest);
            commit.author = name;
            commit.email = email;
        } else if let Some(rest) = line.strip_prefix("AuthorDate:") {
            commit.date = rest.trim().to_string();
        } else if let Some(rest) = line.strip_prefix("Date:") {
            commit.date = rest.trim().to_string();
        } else if line.starts_with("Commit:") || line.starts_with("CommitDate:") {
            // Committer identity and date are not shown by the browser.
        } else if let Some(change) = parse_change(line) {
            commit.changes.push(change);
        } else if let Some(rest) = line.strip_prefix("    ") {
            message.push(rest.to_string());
        } else if line.trim().is_empty() && !message.is_empty() {
            message.push(String::new());
        }
        // Anything else is decoration this parser does not understand.
    }

    if let Some(mut commit) = current.take() {
        finish_message(&mut commit, &mut message);
        commits.push(commit);
    }
    commits
}

/// `commit <hash> [<parent>...] [(<refs>)]` -> hash, parents, refs.
fn parse_header(line: &str) -> Option<(String, Vec<String>, Vec<String>)> {
    let rest = line.strip_prefix("commit ")?.trim();
    if rest.is_empty() {
        return None;
    }

    let (body, refs) = match rest.rfind('(') {
        Some(open) if rest.ends_with(')') => {
            let inner = &rest[open + 1..rest.len() - 1];
            (&rest[..open], parse_refs(inner))
        }
        _ => (rest, Vec::new()),
    };

    let mut tokens = body.split_whitespace();
    let hash = tokens.next()?.to_string();
    let parents = tokens
        .filter(|token| looks_like_hash(token))
        .map(str::to_string)
        .collect();
    Some((hash, parents, refs))
}

fn parse_refs(inner: &str) -> Vec<String> {
    inner
        .split(',')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(str::to_string)
        .collect()
}

fn looks_like_hash(token: &str) -> bool {
    token.len() >= MIN_PREFIX && token.chars().all(|ch| ch.is_ascii_hexdigit())
}

/// `Name <email>` -> `(Name, email)`; without brackets the whole text is the name.
fn split_identity(value: &str) -> (String, String) {
    let value = value.trim();
    if let Some(open) = value.rfind('<') {
        if let Some(close) = value[open..].find('>') {
            let name = value[..open].trim();
            let email = &value[open + 1..open + close];
            return (name.to_string(), email.to_string());
        }
    }
    (value.to_string(), String::new())
}

/// Move the collected message lines into the commit and reset the buffer.
fn finish_message(commit: &mut Commit, message: &mut Vec<String>) {
    while message.last().map_or(false, |line| line.is_empty()) {
        message.pop();
    }
    commit.subject = message
        .iter()
        .find(|line| !line.is_empty())
        .cloned()
        .unwrap_or_default();
    commit.message = message.join("\n");
    message.clear();
}

/// `M\tpath` or `R100\told\tnew` -> [`Change`], skipping malformed lines.
fn parse_change(line: &str) -> Option<Change> {
    if line.is_empty() || line.starts_with(char::is_whitespace) {
        return None;
    }
    let (token, rest) = line.split_once('\t')?;
    if rest.is_empty() {
        return None;
    }

    let mut chars = token.chars();
    let status = chars.next()?.to_ascii_uppercase();
    if !status.is_ascii_alphabetic() || !chars.all(|ch| ch.is_ascii_digit()) {
        return None;
    }

    if status == 'R' || status == 'C' {
        let mut fields = rest.split('\t');
        let old = fields.next()?;
        let new = fields.next()?;
        if old.is_empty() || new.is_empty() {
            return None;
        }
        Some(Change {
            status,
            path: unquote(new),
            old_path: Some(unquote(old)),
        })
    } else {
        let path = rest.split('\t').next().unwrap_or(rest);
        if path.is_empty() {
            return None;
        }
        Some(Change {
            status,
            path: unquote(path),
            old_path: None,
        })
    }
}

/// Remove Git's surrounding quotes and the escapes it emits. Unknown escapes
/// stay visible instead of being dropped. An unterminated quote is returned
/// unchanged.
fn unquote(path: &str) -> String {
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
            Some('r') => out.push('\r'),
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out
}

// ---------------------------------------------------------------- filters

/// Path, author and branch constraints for the history list. Empty fields do
/// not constrain anything.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HistoryFilter {
    pub path: Option<String>,
    pub author: Option<String>,
    pub branch: Option<String>,
}

impl HistoryFilter {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_path(mut self, path: impl Into<String>) -> Self {
        self.path = Some(path.into());
        self
    }

    pub fn with_author(mut self, author: impl Into<String>) -> Self {
        self.author = Some(author.into());
        self
    }

    pub fn with_branch(mut self, branch: impl Into<String>) -> Self {
        self.branch = Some(branch.into());
        self
    }

    /// No constraint set, so every commit matches.
    pub fn is_empty(&self) -> bool {
        self.path.is_none() && self.author.is_none() && self.branch.is_none()
    }
}

/// Keep the commits that satisfy every constraint of `query`, in log order.
pub fn filter<'a>(commits: &'a [Commit], query: &HistoryFilter) -> Vec<&'a Commit> {
    let branch_mask = query
        .branch
        .as_deref()
        .map(|branch| reachable_mask(commits, branch));
    let mut out = Vec::new();
    for (index, commit) in commits.iter().enumerate() {
        if let Some(path) = query.path.as_deref() {
            if !commit.touches(path) {
                continue;
            }
        }
        if let Some(author) = query.author.as_deref() {
            if !commit.authored_by(author) {
                continue;
            }
        }
        if let Some(mask) = branch_mask.as_ref() {
            if !mask[index] {
                continue;
            }
        }
        out.push(commit);
    }
    out
}

/// Commits reachable from `branch`, in log order.
pub fn branch_commits<'a>(commits: &'a [Commit], branch: &str) -> Vec<&'a Commit> {
    let mask = reachable_mask(commits, branch);
    let mut out = Vec::new();
    for (commit, keep) in commits.iter().zip(mask) {
        if keep {
            out.push(commit);
        }
    }
    out
}

/// Find one commit by full hash or unambiguous prefix (at least
/// [`MIN_PREFIX`] characters). Ambiguous prefixes return `None`.
pub fn find<'a>(commits: &'a [Commit], hash: &str) -> Option<&'a Commit> {
    resolve(commits, hash).map(|index| &commits[index])
}

/// Mark the branch tips and everything reachable through their parents.
///
/// The visited mask doubles as cycle protection, so a malformed log whose
/// parents loop can never hang the walk.
fn reachable_mask(commits: &[Commit], branch: &str) -> Vec<bool> {
    let mut mask = vec![false; commits.len()];
    let mut stack: Vec<usize> = (0..commits.len())
        .filter(|&index| {
            commits[index]
                .refs
                .iter()
                .any(|reference| ref_matches_branch(reference, branch))
        })
        .collect();

    while let Some(index) = stack.pop() {
        if mask[index] {
            continue;
        }
        mask[index] = true;
        for parent in &commits[index].parents {
            if let Some(parent_index) = resolve(commits, parent) {
                if !mask[parent_index] {
                    stack.push(parent_index);
                }
            }
        }
    }
    mask
}

/// True when a decoration entry names `branch`: exact name, `HEAD -> name`,
/// or a remote-tracking ref such as `origin/name`.
fn ref_matches_branch(reference: &str, branch: &str) -> bool {
    let branch = branch.trim();
    if branch.is_empty() {
        return false;
    }
    let reference = reference.trim();
    // `HEAD -> main` and `origin/HEAD -> origin/main` name their target last.
    let target = reference.rsplit(" -> ").next().unwrap_or(reference);
    if target == branch {
        return true;
    }
    target
        .strip_suffix(branch)
        .map_or(false, |prefix| prefix.ends_with('/'))
}

/// Index of the commit named by `hash`, exact match first, then a unique
/// prefix in either direction (a log may abbreviate hashes that parents keep
/// full, or the other way round).
fn resolve(commits: &[Commit], hash: &str) -> Option<usize> {
    let hash = hash.trim();
    if hash.is_empty() {
        return None;
    }
    if let Some(index) = commits.iter().position(|commit| commit.hash == hash) {
        return Some(index);
    }

    let mut found = None;
    for (index, commit) in commits.iter().enumerate() {
        if hashes_compatible(&commit.hash, hash) {
            if found.is_some() {
                // Two commits share the prefix; refusing to guess is safer.
                return None;
            }
            found = Some(index);
        }
    }
    found
}

fn hashes_compatible(left: &str, right: &str) -> bool {
    if left == right {
        return true;
    }
    let (short, long) = if left.len() <= right.len() {
        (left, right)
    } else {
        (right, left)
    };
    short.len() >= MIN_PREFIX && long.starts_with(short)
}

/// `/`-separated path with a leading `./` removed.
fn normalize_path(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    let mut chars = path.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\\' => out.push('/'),
            '.' if out.is_empty() && chars.peek() == Some(&'/') => {
                chars.next();
            }
            _ => out.push(ch),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `git log --format="commit %H %P%d" --name-status` style sample.
    const LOG: &str = concat!(
        "commit c0ffee1 9f2c1ab (HEAD -> main, origin/main)\n",
        "Author: Alice Example <alice@example.com>\n",
        "Date:   Mon Jan 4 12:30:00 2026 +0100\n",
        "\n",
        "    Fix parser edge case\n",
        "\n",
        "    Handle empty input without panicking.\n",
        "\n",
        "M\tsrc/parser.rs\n",
        "A\tsrc/tests/parser_tests.rs\n",
        "\n",
        "commit 9f2c1ab\n",
        "Merge: 1a2b3c4 5d6e7f8\n",
        "Author: Bob Builder <bob@example.com>\n",
        "Date:   Sun Jan 3 09:00:00 2026 +0100\n",
        "\n",
        "    Merge branch 'feature/login'\n",
        "\n",
        "R100\tsrc/old_session.rs\tsrc/session.rs\n",
        "D\tsrc/legacy.rs\n",
        "\n",
        "commit 1a2b3c4 5d6e7f8\n",
        "Author: Carol <carol@example.com>\n",
        "Date:   Sat Jan 2 08:00:00 2026 +0100\n",
        "\n",
        "    Add login screen\n",
        "\n",
        "A\tsrc/login.rs\n",
        "\n",
        "commit 5d6e7f8\n",
        "Author: Dave <dave@example.com>\n",
        "Date:   Fri Jan 1 07:00:00 2026 +0100\n",
        "\n",
        "    Initial import\n",
        "\n",
        "A\tsrc/main.rs\n",
    );

    /// Two divergent branches over a shared base.
    const BRANCHED: &str = concat!(
        "commit a4a4a4a a3a3a3a (HEAD -> main)\n",
        "Author: Ann <ann@example.com>\n",
        "\n",
        "    Main two\n",
        "\n",
        "commit d3d3d3d d2d2d2d (release/1.0)\n",
        "Author: Rex <rex@example.com>\n",
        "\n",
        "    Release two\n",
        "\n",
        "commit a3a3a3a b0b0b0b\n",
        "Author: Ann <ann@example.com>\n",
        "\n",
        "    Main one\n",
        "\n",
        "commit d2d2d2d b0b0b0b\n",
        "Author: Rex <rex@example.com>\n",
        "\n",
        "    Release one\n",
        "\n",
        "commit b0b0b0b\n",
        "Author: Base <base@example.com>\n",
        "\n",
        "    Base\n",
    );

    fn sample() -> Vec<Commit> {
        parse_log(LOG)
    }

    fn hashes<'a>(commits: impl IntoIterator<Item = &'a Commit>) -> Vec<&'a str> {
        commits.into_iter().map(|commit| commit.hash.as_str()).collect()
    }

    #[test]
    fn parses_realistic_log() {
        let commits = sample();
        assert_eq!(commits.len(), 4);
        assert_eq!(commits[0].hash, "c0ffee1");
        assert_eq!(commits[0].author, "Alice Example");
        assert_eq!(commits[0].email, "alice@example.com");
        assert!(commits[0].date.starts_with("Mon Jan 4"));
        assert_eq!(commits[0].refs, vec!["HEAD -> main", "origin/main"]);
        assert_eq!(commits[0].subject, "Fix parser edge case");
        assert_eq!(commits[0].changes.len(), 2);
    }

    #[test]
    fn parses_parents_from_header_and_merge() {
        let commits = sample();
        assert_eq!(commits[0].parents, vec!["9f2c1ab"]);
        assert!(!commits[0].is_merge());
        assert_eq!(commits[1].parents, vec!["1a2b3c4", "5d6e7f8"]);
        assert!(commits[1].is_merge());
        assert!(commits[3].parents.is_empty());
    }

    #[test]
    fn merge_header_does_not_duplicate_parents() {
        let commits = parse_log(
            "commit abc1234 aaa1111 bbb2222 (HEAD -> main)\nMerge: aaa1111 ccc3333\n",
        );
        assert_eq!(commits[0].parents, vec!["aaa1111", "bbb2222", "ccc3333"]);
    }

    #[test]
    fn parses_decorations_and_refs() {
        let commits = parse_log("commit abc1234 (HEAD -> main, tag: v1.0, origin/main)\n");
        assert_eq!(
            commits[0].refs,
            vec!["HEAD -> main", "tag: v1.0", "origin/main"]
        );
    }

    #[test]
    fn rename_and_delete_changes() {
        let commits = sample();
        let merge = &commits[1];
        assert_eq!(merge.changes[0].status, 'R');
        assert!(merge.changes[0].is_rename());
        assert!(!merge.changes[0].is_copy());
        assert_eq!(
            merge.changes[0].old_path.as_deref(),
            Some("src/old_session.rs")
        );
        assert_eq!(merge.changes[0].path, "src/session.rs");
        assert_eq!(merge.changes[0].label(), "R src/old_session.rs -> src/session.rs");
        assert_eq!(merge.changes[1].status, 'D');
        assert_eq!(merge.changes[1].old_path, None);
        assert_eq!(merge.changes[1].label(), "D src/legacy.rs");
    }

    #[test]
    fn summary_counts() {
        let commits = sample();
        let summary = commits[1].summary();
        assert_eq!(summary.files, 2);
        assert_eq!(summary.renamed, 1);
        assert_eq!(summary.deleted, 1);
        assert_eq!(summary.added, 0);
        assert!(!summary.is_empty());

        let bare = parse_log("commit abc1234\n");
        assert!(bare[0].summary().is_empty());
    }

    #[test]
    fn changed_paths_lists_destinations() {
        let commits = sample();
        assert_eq!(
            commits[0].changed_paths(),
            vec!["src/parser.rs", "src/tests/parser_tests.rs"]
        );
    }

    #[test]
    fn message_keeps_body() {
        let commits = sample();
        assert_eq!(
            commits[0].message,
            "Fix parser edge case\n\nHandle empty input without panicking."
        );
    }

    #[test]
    fn commit_without_changes() {
        let commits = parse_log(
            "commit abc1234 (main)\nAuthor: Solo <solo@example.com>\n\n    Only a message\n",
        );
        assert_eq!(commits.len(), 1);
        assert!(commits[0].changes.is_empty());
        assert_eq!(commits[0].summary().files, 0);
        assert_eq!(commits[0].subject, "Only a message");
    }

    #[test]
    fn author_without_email() {
        let commits = parse_log("commit abc1234\nAuthor: Just A Name\n");
        assert_eq!(commits[0].author, "Just A Name");
        assert_eq!(commits[0].email, "");
    }

    #[test]
    fn path_filter_matches_file_and_directory() {
        let commits = sample();
        let file = HistoryFilter::new().with_path("parser.rs");
        assert_eq!(hashes(filter(&commits, &file)), vec!["c0ffee1"]);

        let dir = HistoryFilter::new().with_path("src/tests/");
        assert_eq!(hashes(filter(&commits, &dir)), vec!["c0ffee1"]);
    }

    #[test]
    fn path_filter_matches_rename_source_and_is_case_insensitive() {
        let commits = sample();
        let renamed = HistoryFilter::new().with_path("old_session");
        assert_eq!(hashes(filter(&commits, &renamed)), vec!["9f2c1ab"]);

        let windows = HistoryFilter::new().with_path("SRC\\Parser.RS");
        assert_eq!(hashes(filter(&commits, &windows)), vec!["c0ffee1"]);
    }

    #[test]
    fn author_filter_matches_name_and_email() {
        let commits = sample();
        let alice = HistoryFilter::new().with_author("ALICE");
        assert_eq!(hashes(filter(&commits, &alice)), vec!["c0ffee1"]);

        let mail = HistoryFilter::new().with_author("bob@example");
        assert_eq!(hashes(filter(&commits, &mail)), vec!["9f2c1ab"]);
    }

    #[test]
    fn branch_filter_follows_parents() {
        let commits = parse_log(BRANCHED);
        let main = HistoryFilter::new().with_branch("main");
        assert_eq!(
            hashes(filter(&commits, &main)),
            vec!["a4a4a4a", "a3a3a3a", "b0b0b0b"]
        );
    }

    #[test]
    fn branch_filter_excludes_other_branch() {
        let commits = parse_log(BRANCHED);
        let release = HistoryFilter::new().with_branch("release/1.0");
        assert_eq!(
            hashes(filter(&commits, &release)),
            vec!["d3d3d3d", "d2d2d2d", "b0b0b0b"]
        );
    }

    #[test]
    fn branch_filter_matches_remote_refs() {
        let commits = parse_log("commit aaa1111 (origin/main)\nAuthor: A <a@x>\n");
        assert_eq!(branch_commits(&commits, "main").len(), 1);
    }

    #[test]
    fn branch_filter_unknown_branch_matches_nothing() {
        let commits = parse_log(BRANCHED);
        assert!(branch_commits(&commits, "nope").is_empty());
        assert!(branch_commits(&commits, "").is_empty());
    }

    #[test]
    fn branch_filter_survives_parent_cycles() {
        let commits = parse_log("commit aaa1111 bbb2222 (HEAD -> main)\ncommit bbb2222 aaa1111\n");
        assert_eq!(branch_commits(&commits, "main").len(), 2);
    }

    #[test]
    fn combined_filters_intersect() {
        let commits = sample();
        let miss = HistoryFilter::new()
            .with_author("alice")
            .with_path("login.rs");
        assert!(filter(&commits, &miss).is_empty());

        let hit = HistoryFilter::new()
            .with_author("alice")
            .with_path("parser.rs");
        assert_eq!(hashes(filter(&commits, &hit)), vec!["c0ffee1"]);
    }

    #[test]
    fn empty_filter_keeps_every_commit() {
        let commits = sample();
        assert_eq!(filter(&commits, &HistoryFilter::new()).len(), commits.len());
        assert!(HistoryFilter::new().is_empty());
        assert!(!HistoryFilter::new().with_path("x").is_empty());
    }

    #[test]
    fn find_by_prefix() {
        let commits = sample();
        assert_eq!(find(&commits, "c0ff").map(|c| c.hash.as_str()), Some("c0ffee1"));
        assert_eq!(
            find(&commits, "9f2c1ab").map(|c| c.hash.as_str()),
            Some("9f2c1ab")
        );
        assert!(find(&commits, "ffff").is_none());
        assert!(find(&commits, "").is_none());
    }

    #[test]
    fn find_rejects_ambiguous_prefix() {
        let commits = parse_log("commit abcd111\ncommit abcd222\n");
        assert!(find(&commits, "abcd").is_none());
        assert_eq!(
            find(&commits, "abcd1").map(|c| c.hash.as_str()),
            Some("abcd111")
        );
    }

    #[test]
    fn malformed_lines_do_not_panic() {
        let text = concat!(
            "not a commit\n",
            "Author: Nobody\n",
            "M\tsrc/orphan.rs\n",
            "commit \n",
            "commit \u{fc}\u{fc}\u{fc}\n",
            "Author: \u{540d}\u{524d} <a@b>\n",
            "M\t\u{30d5}\u{30a1}\u{30a4}\u{30eb}.rs\n",
            "R100\tonly-one-path\n",
            "\u{0}\n",
        );
        let commits = parse_log(text);
        assert_eq!(commits.len(), 1);
        assert_eq!(commits[0].hash, "\u{fc}\u{fc}\u{fc}");
        assert_eq!(commits[0].author, "\u{540d}\u{524d}");
        assert_eq!(commits[0].changes.len(), 1);
        assert_eq!(commits[0].changes[0].path, "\u{30d5}\u{30a1}\u{30a4}\u{30eb}.rs");

        assert!(parse_log("").is_empty());
        assert!(parse_log("\n\r\n").is_empty());
    }

    #[test]
    fn handles_crlf() {
        let text = LOG.replace('\n', "\r\n");
        let commits = parse_log(&text);
        assert_eq!(commits.len(), 4);
        assert_eq!(commits[0].subject, "Fix parser edge case");
        assert_eq!(
            commits[0].message,
            "Fix parser edge case\n\nHandle empty input without panicking."
        );
        assert_eq!(commits[1].changes.len(), 2);
    }

    #[test]
    fn unquotes_paths_with_escapes() {
        let commits = parse_log(
            "commit abc1234\nM\t\"dir/my file.txt\"\nA\t\"a\\tb\\n\\\"c\\\\d.txt\"\n",
        );
        assert_eq!(commits[0].changes[0].path, "dir/my file.txt");
        assert_eq!(commits[0].changes[1].path, "a\tb\n\"c\\d.txt");
    }

    #[test]
    fn unterminated_quote_is_kept_verbatim() {
        let commits = parse_log("commit abc1234\nM\t\"unclosed\n");
        assert_eq!(commits[0].changes[0].path, "\"unclosed");
    }

    #[test]
    fn short_hash_is_safe_for_multibyte() {
        let commits = parse_log("commit \u{fc}\u{fc}\u{fc}\n");
        assert_eq!(commits[0].short_hash(), "\u{fc}\u{fc}\u{fc}");

        let commits = parse_log("commit 0123456789abcdef\n");
        assert_eq!(commits[0].short_hash(), "0123456");
    }

    #[test]
    fn empty_path_matches_everything() {
        let commits = sample();
        assert!(commits[0].touches(""));
        let bare = parse_log("commit abc1234\n");
        assert!(bare[0].touches(""));
    }
}
