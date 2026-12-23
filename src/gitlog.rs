//! Commit history for the VCS log window.
//!
//! The window accepts either a custom `git log --pretty=format:%H|%h|%an|%ad|%s`
//! stream or Git's compact `--oneline` view. Both are plain text, so malformed
//! lines are skipped instead of taking the tool window down.

/// One commit row shown in the VCS log.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Commit {
    pub hash: String,
    pub short: String,
    pub author: String,
    pub date: String,
    pub message: String,
}

/// Parse `%H|%h|%an|%ad|%s` output, skipping malformed lines.
pub fn parse_pipe(text: &str) -> Vec<Commit> {
    text.lines().filter_map(parse_pipe_line).collect()
}

fn parse_pipe_line(line: &str) -> Option<Commit> {
    // The subject is free text and may contain `|`; only the first four
    // separators belong to the format, so split into at most five fields.
    let mut fields = line.splitn(5, '|');
    let hash = fields.next()?.trim();
    let short = fields.next()?.trim();
    let author = fields.next()?.trim();
    let date = fields.next()?.trim();
    let message = fields.next()?.trim();

    // Every real commit has both object names. Requiring them keeps arbitrary
    // pipe-separated text out of the log.
    if hash.is_empty() || short.is_empty() {
        return None;
    }

    Some(Commit {
        hash: hash.to_string(),
        short: short.to_string(),
        author: author.to_string(),
        date: date.to_string(),
        message: message.to_string(),
    })
}

/// Parse `git log --oneline` output.
pub fn parse_oneline(text: &str) -> Vec<Commit> {
    text.lines().filter_map(parse_oneline_line).collect()
}

fn parse_oneline_line(line: &str) -> Option<Commit> {
    let line = line.trim();
    // The first token is the abbreviated hash; the rest is the subject.
    let split_at = line.find(char::is_whitespace);
    let (hash, message) = match split_at {
        Some(index) => (&line[..index], line[index..].trim_start()),
        None => (line, ""),
    };
    if hash.is_empty() {
        return None;
    }

    Some(Commit {
        hash: hash.to_string(),
        short: hash.to_string(),
        author: String::new(),
        date: String::new(),
        message: message.to_string(),
    })
}

/// Commits by exactly this author, ignoring case.
pub fn by_author<'a>(commits: &'a [Commit], author: &str) -> Vec<&'a Commit> {
    commits
        .iter()
        .filter(|commit| same_author(&commit.author, author))
        .collect()
}

/// Case-insensitive author equality without allocating for ASCII names.
fn same_author(left: &str, right: &str) -> bool {
    if left.is_ascii() && right.is_ascii() {
        return left.eq_ignore_ascii_case(right);
    }
    left.to_lowercase() == right.to_lowercase()
}

/// The first `count` commits, in log order.
pub fn recent(commits: &[Commit], count: usize) -> Vec<&Commit> {
    commits.iter().take(count).collect()
}

/// One file a commit changed, from `git show --name-status`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangedFile {
    /// Git status: `A`, `M`, `D`, `R100`, ...
    pub status: String,
    pub path: String,
}

/// A commit row plus the details the history inspector shows for it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommitEntry {
    pub commit: Commit,
    pub files: Vec<ChangedFile>,
    pub refs: Vec<String>,
}

/// Parse `git show --name-status` output.
///
/// Lines are `<status>\t<path>`; a rename or copy (`R100`, `C75`) carries the
/// old and new path, and the new path is kept because that is where the file
/// is now. Malformed lines are skipped.
pub fn parse_name_status(text: &str) -> Vec<ChangedFile> {
    text.lines()
        .filter_map(|line| {
            let mut fields = line.split('\t');
            let status = fields.next()?.trim();
            if status.is_empty() {
                return None;
            }
            let paths: Vec<&str> = fields
                .map(str::trim)
                .filter(|path| !path.is_empty())
                .collect();
            let path = paths.last()?;
            Some(ChangedFile {
                status: status.to_string(),
                path: path.to_string(),
            })
        })
        .collect()
}

/// Refs named in a decorated log line, e.g. `(HEAD -> main, origin/main)`.
///
/// The `HEAD -> ` pointer is reduced to the branch it points at; tags keep
/// their `tag: ` prefix. A line without a parenthesized decoration has none.
pub fn parse_refs(line: &str) -> Vec<String> {
    let Some(open) = line.find('(') else {
        return Vec::new();
    };
    let Some(close) = line[open..].find(')') else {
        return Vec::new();
    };
    line[open + 1..open + close]
        .split(',')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(|part| part.strip_prefix("HEAD -> ").unwrap_or(part).to_string())
        .collect()
}

/// Commit filter for the history browser: an unset field matches everything.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Filter {
    pub path: Option<String>,
    pub author: Option<String>,
    pub branch: Option<String>,
}

impl Filter {
    /// Whether `entry` passes every set field.
    ///
    /// Paths match the file itself or anything below it, with either slash
    /// style; branches match exactly or as the remote suffix (`origin/main`).
    pub fn matches(&self, entry: &CommitEntry) -> bool {
        if let Some(author) = non_empty(&self.author) {
            if !same_author(&entry.commit.author, author) {
                return false;
            }
        }
        if let Some(branch) = non_empty(&self.branch) {
            if !entry
                .refs
                .iter()
                .any(|reference| same_branch(reference, branch))
            {
                return false;
            }
        }
        if let Some(path) = non_empty(&self.path) {
            if !entry
                .files
                .iter()
                .any(|file| path_matches(&file.path, path))
            {
                return false;
            }
        }
        true
    }
}

/// Entries passing `filter`, in log order.
pub fn filter<'a>(entries: &'a [CommitEntry], filter: &Filter) -> Vec<&'a CommitEntry> {
    entries
        .iter()
        .filter(|entry| filter.matches(entry))
        .collect()
}

fn non_empty(value: &Option<String>) -> Option<&str> {
    value
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty())
}

fn same_branch(reference: &str, branch: &str) -> bool {
    reference == branch || reference.ends_with(&format!("/{branch}"))
}

fn path_matches(file: &str, wanted: &str) -> bool {
    let file = file.replace('\\', "/");
    let wanted = wanted.replace('\\', "/");
    let wanted = wanted.trim_end_matches('/');
    file == wanted || file.starts_with(&format!("{wanted}/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pipe_subject_may_contain_pipes() {
        let text = "aaaaaaaa|aaaaaaa| Alice | 2026-01-02 | Fix parser | edge case\n";

        let commits = parse_pipe(text);

        assert_eq!(commits.len(), 1);
        assert_eq!(commits[0].hash, "aaaaaaaa");
        assert_eq!(commits[0].short, "aaaaaaa");
        assert_eq!(commits[0].author, "Alice");
        assert_eq!(commits[0].date, "2026-01-02");
        assert_eq!(commits[0].message, "Fix parser | edge case");
    }

    #[test]
    fn pipe_skips_malformed_lines() {
        let text = "\
not a commit
bbbbbbbb|bbbbbbb|Bob|2026-01-03
|ccccccc|Carol|2026-01-04|Missing hash
dddddddd||Dave|2026-01-05|Missing short hash
eeeeeeee|eeeeeee|Eve|2026-01-06|Valid
";

        let commits = parse_pipe(text);

        assert_eq!(commits.len(), 1);
        assert_eq!(commits[0].hash, "eeeeeeee");
        assert_eq!(commits[0].message, "Valid");
    }

    #[test]
    fn oneline_splits_hash_and_message() {
        let text = "abc1234 Add parser\n\n  def5678 Fix\ttabs  \n";

        let commits = parse_oneline(text);

        assert_eq!(commits.len(), 2);
        assert_eq!(commits[0].hash, "abc1234");
        assert_eq!(commits[0].short, "abc1234");
        assert_eq!(commits[0].message, "Add parser");
        assert!(commits[0].author.is_empty());
        assert!(commits[0].date.is_empty());
        assert_eq!(commits[1].hash, "def5678");
        assert_eq!(commits[1].message, "Fix\ttabs");
    }

    fn commit(hash: &str, author: &str) -> Commit {
        Commit {
            hash: hash.to_string(),
            short: hash.to_string(),
            author: author.to_string(),
            date: String::new(),
            message: String::new(),
        }
    }

    #[test]
    fn by_author_is_exact_and_case_insensitive() {
        let commits = [
            commit("a", "Alice"),
            commit("b", "alice"),
            commit("c", "Alicia"),
            commit("d", "Bob"),
        ];

        let matches = by_author(&commits, "ALICE");

        assert_eq!(
            matches
                .iter()
                .map(|entry| entry.hash.as_str())
                .collect::<Vec<_>>(),
            ["a", "b"]
        );
    }

    #[test]
    fn recent_caps_without_reordering() {
        let commits = [
            commit("a", "Alice"),
            commit("b", "Bob"),
            commit("c", "Carol"),
        ];

        let first_two = recent(&commits, 2);
        assert_eq!(
            first_two
                .iter()
                .map(|entry| entry.hash.as_str())
                .collect::<Vec<_>>(),
            ["a", "b"]
        );

        let all = recent(&commits, 10);
        assert_eq!(all.len(), 3);

        let none = recent(&commits, 0);
        assert!(none.is_empty());
    }

    #[test]
    fn name_status_keeps_the_new_path_of_a_rename() {
        let text = "M\tapp/src/Main.kt\nA\tapp/src/New.kt\nR100\tapp/src/Old.kt\tapp/src/Renamed.kt\nD\tapp/src/Gone.kt\nbroken line\n";

        let files = parse_name_status(text);

        assert_eq!(files.len(), 4);
        assert_eq!(
            files[0],
            ChangedFile {
                status: "M".to_string(),
                path: "app/src/Main.kt".to_string()
            }
        );
        assert_eq!(files[2].status, "R100");
        assert_eq!(files[2].path, "app/src/Renamed.kt");
    }

    #[test]
    fn refs_parse_from_a_decorated_line() {
        assert_eq!(
            parse_refs("abc1234 (HEAD -> main, origin/main, tag: v1) Fix"),
            vec![
                "main".to_string(),
                "origin/main".to_string(),
                "tag: v1".to_string()
            ]
        );
        assert!(parse_refs("abc1234 plain subject").is_empty());
    }

    fn entry(hash: &str, author: &str, files: &[&str], refs: &[&str]) -> CommitEntry {
        CommitEntry {
            commit: commit(hash, author),
            files: files
                .iter()
                .map(|path| ChangedFile {
                    status: "M".to_string(),
                    path: path.to_string(),
                })
                .collect(),
            refs: refs.iter().map(|reference| reference.to_string()).collect(),
        }
    }

    #[test]
    fn filter_narrows_by_path_author_and_branch() {
        let entries = vec![
            entry("a", "Alice", &["app/src/main/Main.kt"], &["main"]),
            entry("b", "Bob", &["shared/Util.kt"], &["feature/x"]),
            entry("c", "Alice", &["app/src/main/Other.kt"], &["origin/main"]),
        ];

        let by_author = filter(
            &entries,
            &Filter {
                author: Some("alice".to_string()),
                ..Filter::default()
            },
        );
        assert_eq!(
            by_author
                .iter()
                .map(|e| e.commit.hash.as_str())
                .collect::<Vec<_>>(),
            ["a", "c"]
        );

        let by_branch = filter(
            &entries,
            &Filter {
                branch: Some("main".to_string()),
                ..Filter::default()
            },
        );
        assert_eq!(
            by_branch
                .iter()
                .map(|e| e.commit.hash.as_str())
                .collect::<Vec<_>>(),
            ["a", "c"]
        );

        let by_path = filter(
            &entries,
            &Filter {
                path: Some("app/src/main".to_string()),
                ..Filter::default()
            },
        );
        assert_eq!(
            by_path
                .iter()
                .map(|e| e.commit.hash.as_str())
                .collect::<Vec<_>>(),
            ["a", "c"]
        );

        let combined = filter(
            &entries,
            &Filter {
                path: Some("app/src/main".to_string()),
                author: Some("Bob".to_string()),
                branch: None,
            },
        );
        assert!(combined.is_empty());
    }
}
