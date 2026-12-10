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
            matches.iter().map(|entry| entry.hash.as_str()).collect::<Vec<_>>(),
            ["a", "b"]
        );
    }

    #[test]
    fn recent_caps_without_reordering() {
        let commits = [commit("a", "Alice"), commit("b", "Bob"), commit("c", "Carol")];

        let first_two = recent(&commits, 2);
        assert_eq!(
            first_two.iter().map(|entry| entry.hash.as_str()).collect::<Vec<_>>(),
            ["a", "b"]
        );

        let all = recent(&commits, 10);
        assert_eq!(all.len(), 3);

        let none = recent(&commits, 0);
        assert!(none.is_empty());
    }
}
