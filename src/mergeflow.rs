//! Branch merge workflow for the VCS tool window.
//!
//! A merge request is one line of user input:
//!
//! ```text
//! feature -> main --no-ff --squash -m "merge feature"
//! ```
//!
//! [`parse`] turns that line into a [`MergeRequest`], [`command`] builds the
//! git command line, and [`verify`] checks the resulting commit against the
//! requested shape: `--no-ff` must produce a merge commit with both parents,
//! `--squash` must produce a single ordinary commit, and a plain merge may
//! fast-forward. [`parents`] reads the parent hashes back from `git show`.

/// One requested merge: source branch into target branch, plus flags.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MergeRequest {
    /// Branch merged in, e.g. `feature`.
    pub source: String,
    /// Branch checked out first, e.g. `main`.
    pub target: String,
    /// Force a merge commit even when a fast-forward would work.
    pub no_ff: bool,
    /// Stage the changes without recording a merge commit.
    pub squash: bool,
    /// Commit message passed with `-m`.
    pub message: Option<String>,
}

/// Parse one merge request line; unknown words are ignored.
pub fn parse(text: &str) -> MergeRequest {
    // The message is free text, so peel it off before looking for branches
    // and flags.
    let (head, message) = split_message(text);
    let mut request = MergeRequest {
        message,
        ..MergeRequest::default()
    };

    // Accept both `feature -> main` and `feature->main` by spacing the arrow
    // out before splitting on whitespace.
    let normalized = head.replace("->", " -> ");
    let words: Vec<&str> = normalized.split_whitespace().collect();

    if let Some(index) = words.iter().position(|word| *word == "->") {
        // Branch names never contain whitespace, so the words next to the
        // arrow are the source and the target.
        if index > 0 {
            request.source = words[index - 1].to_string();
        }
        if let Some(target) = words.get(index + 1) {
            request.target = target.to_string();
        }
    }

    for word in &words {
        match *word {
            "--no-ff" => request.no_ff = true,
            "--squash" => request.squash = true,
            _ => {}
        }
    }

    request
}

/// Split the trailing `-m` message from the branch and flag part.
fn split_message(text: &str) -> (&str, Option<String>) {
    // Everything after a standalone `-m` belongs to the message: it may
    // contain spaces, quotes and even the arrow, and must not reach the
    // branch parser.
    for (index, _) in text.match_indices("-m") {
        let before = text[..index].chars().next_back();
        let after = text[index + 2..].chars().next();
        let standalone =
            before.is_none_or(char::is_whitespace) && after.is_none_or(char::is_whitespace);
        if !standalone {
            continue;
        }

        let raw = text[index + 2..].trim();
        if raw.is_empty() {
            return (text[..index].trim_end(), None);
        }
        return (text[..index].trim_end(), Some(unquote(raw)));
    }
    (text, None)
}

/// Strip one matching pair of surrounding quotes.
fn unquote(text: &str) -> String {
    let bytes = text.as_bytes();
    if bytes.len() >= 2 {
        let first = bytes[0];
        let last = bytes[bytes.len() - 1];
        // The quotes are ASCII, so slicing inside them stays on char
        // boundaries even when the message itself is not ASCII.
        if (first == b'"' && last == b'"') || (first == b'\'' && last == b'\'') {
            return text[1..text.len() - 1].to_string();
        }
    }
    text.to_string()
}

/// Shell command that checks out the target and merges the source.
pub fn command(request: &MergeRequest) -> String {
    let mut flags = String::new();
    if request.no_ff {
        flags.push_str(" --no-ff");
    }
    if request.squash {
        flags.push_str(" --squash");
    }
    if let Some(message) = &request.message {
        // Keep the message one argument and escape embedded quotes so the
        // generated line stays valid in a shell.
        flags.push_str(&format!(" -m \"{}\"", message.replace('"', "\\\"")));
    }
    format!(
        "git checkout {} && git merge{} {}",
        request.target, flags, request.source
    )
}

/// Parent hashes from the `Merge:` line of `git show`, in order.
pub fn parents(output: &str) -> Vec<String> {
    for line in output.lines() {
        let Some(rest) = line.trim_start().strip_prefix("Merge:") else {
            continue;
        };
        return rest.split_whitespace().map(str::to_string).collect();
    }
    Vec::new()
}

/// A merge commit has exactly two parents; octopus merges are not expected.
pub fn has_merge_commit(parents: &[String]) -> bool {
    parents.len() == 2
}

/// Check the resulting parents against the requested merge shape.
pub fn verify(request: &MergeRequest, parents: &[String]) -> bool {
    if request.squash {
        // `git merge --squash` only stages changes; the follow-up commit is
        // ordinary and has no `Merge:` line, hence no parents here.
        return parents.is_empty();
    }
    if request.no_ff {
        // --no-ff always records a merge commit with both branch tips.
        return parents.len() == 2;
    }
    // A plain merge may fast-forward (one parent) or record a merge commit
    // when the branches diverged (two parents); both are valid outcomes.
    parents.len() == 1 || parents.len() == 2
}

/// One-line description with the set flags, e.g. `feature -> main (no-ff)`.
pub fn summary(request: &MergeRequest) -> String {
    let mut flags = Vec::new();
    if request.no_ff {
        flags.push("no-ff");
    }
    if request.squash {
        flags.push("squash");
    }

    let line = format!("{} -> {}", request.source, request.target);
    if flags.is_empty() {
        line
    } else {
        format!("{line} ({})", flags.join(", "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hashes(list: &[&str]) -> Vec<String> {
        list.iter().map(|hash| hash.to_string()).collect()
    }

    #[test]
    fn parse_defaults() {
        let parsed = parse("feature -> main");
        assert_eq!(parsed.source, "feature");
        assert_eq!(parsed.target, "main");
        assert!(!parsed.no_ff);
        assert!(!parsed.squash);
        assert_eq!(parsed.message, None);
    }

    #[test]
    fn parse_flags_and_message() {
        let parsed = parse("feature -> main --no-ff --squash -m \"merge feature\"");
        assert_eq!(parsed.source, "feature");
        assert_eq!(parsed.target, "main");
        assert!(parsed.no_ff);
        assert!(parsed.squash);
        assert_eq!(parsed.message.as_deref(), Some("merge feature"));
    }

    #[test]
    fn command_no_ff() {
        let parsed = parse("feature -> main --no-ff");
        assert_eq!(
            command(&parsed),
            "git checkout main && git merge --no-ff feature"
        );
    }

    #[test]
    fn command_squash() {
        let parsed = parse("feature -> main --squash");
        assert_eq!(
            command(&parsed),
            "git checkout main && git merge --squash feature"
        );
    }

    #[test]
    fn command_message() {
        let parsed = parse("feature -> main -m \"ship it\"");
        assert_eq!(
            command(&parsed),
            "git checkout main && git merge -m \"ship it\" feature"
        );
    }

    #[test]
    fn parents_two() {
        let output = "commit abc1234\nMerge: abc1234 def5678\nAuthor: A\n";
        assert_eq!(parents(output), hashes(&["abc1234", "def5678"]));
    }

    #[test]
    fn parents_none() {
        assert!(parents("commit abc1234\nAuthor: A\n").is_empty());
        assert!(parents("").is_empty());
    }

    #[test]
    fn has_merge_commit_true() {
        assert!(has_merge_commit(&hashes(&["abc1234", "def5678"])));
    }

    #[test]
    fn has_merge_commit_false() {
        assert!(!has_merge_commit(&[]));
        assert!(!has_merge_commit(&hashes(&["abc1234"])));
        assert!(!has_merge_commit(&hashes(&["a", "b", "c"])));
    }

    #[test]
    fn verify_no_ff_two_parents() {
        let parsed = parse("feature -> main --no-ff");
        assert!(verify(&parsed, &hashes(&["abc1234", "def5678"])));
    }

    #[test]
    fn verify_no_ff_one_parent() {
        let parsed = parse("feature -> main --no-ff");
        assert!(!verify(&parsed, &hashes(&["abc1234"])));
        assert!(!verify(&parsed, &[]));
    }

    #[test]
    fn verify_squash_zero() {
        let parsed = parse("feature -> main --squash");
        assert!(verify(&parsed, &[]));
        assert!(!verify(&parsed, &hashes(&["abc1234"])));

        // Squash wins over --no-ff: no merge commit is recorded.
        let both = parse("feature -> main --no-ff --squash");
        assert!(verify(&both, &[]));
        assert!(!verify(&both, &hashes(&["abc1234", "def5678"])));
    }

    #[test]
    fn verify_fast_forward_one() {
        let parsed = parse("feature -> main");
        assert!(verify(&parsed, &hashes(&["abc1234"])));
        // A diverged plain merge also produces two parents.
        assert!(verify(&parsed, &hashes(&["abc1234", "def5678"])));
        assert!(!verify(&parsed, &[]));
    }

    #[test]
    fn summary_flags() {
        assert_eq!(summary(&parse("feature -> main")), "feature -> main");
        assert_eq!(
            summary(&parse("feature -> main --no-ff")),
            "feature -> main (no-ff)"
        );
        assert_eq!(
            summary(&parse("feature -> main --no-ff --squash")),
            "feature -> main (no-ff, squash)"
        );
    }

    #[test]
    fn empty_text() {
        let parsed = parse("");
        assert_eq!(parsed, MergeRequest::default());
        assert_eq!(parsed.message, None);
        assert!(!parsed.no_ff);
        assert!(!parsed.squash);
        assert!(parents("").is_empty());
        assert!(!has_merge_commit(&[]));
        assert!(!verify(&parsed, &[]));
    }
}
