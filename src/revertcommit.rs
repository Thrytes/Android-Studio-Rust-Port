//! Reverting a published commit.
//!
//! A revert is a forward change: git generates the inverse diff and records it
//! as a new commit on top of the branch. The original commit is never rewritten
//! or dropped, which is why [`original_retained`] can check that its hash is
//! still reachable. [`parse`] reads the message git generates, [`command`]
//! builds the revert command, and [`inverse_patch`] inverts a unified diff
//! locally when the patch is shown in the editor.

/// A parsed revert message: the commit being undone and its title.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Revert {
    /// Hash of the commit the revert undoes.
    pub commit: String,
    /// Commit title, normally `Revert "..."`.
    pub message: String,
}

/// Parse a commit message that reverts another commit.
///
/// Git writes the original hash into a `This reverts commit <hash>.` trailer
/// and repeats the title as `Revert "<title>"`. The title line is preferred
/// for display; a message without it falls back to its first line. `None`
/// when the trailer, and therefore the hash, is missing.
pub fn parse(text: &str) -> Option<Revert> {
    let commit = text.lines().find_map(commit_hash)?;
    let message = text
        .lines()
        .map(str::trim)
        .find(|line| line.starts_with("Revert \""))
        .map(str::to_string)
        .unwrap_or_else(|| text.lines().next().unwrap_or("").trim().to_string());
    Some(Revert { commit, message })
}

/// Extract the hash from `This reverts commit abc1234.`.
fn commit_hash(line: &str) -> Option<String> {
    let rest = line.trim().strip_prefix("This reverts commit ")?;
    // The hash is the first token; some git versions append a period.
    let hash: String = rest
        .chars()
        .take_while(|ch| ch.is_ascii_alphanumeric())
        .collect();
    if hash.is_empty() {
        None
    } else {
        Some(hash)
    }
}

/// Command that records the inverse of `commit` as a new commit.
pub fn command(commit: &str) -> String {
    // `--no-edit` keeps the generated `Revert "..."` message, which `parse`
    // can read back later.
    format!("git revert --no-edit {commit}")
}

/// Invert the body of a unified diff.
///
/// `+` and `-` lines swap sides, while hunk headers (`@@`), file headers
/// (`---`/`+++`), context lines and everything outside a hunk stay as they
/// are. Hunk counts decide where the body ends, because a removed line can
/// itself start with `--` and look like a file header.
pub fn inverse_patch(patch: &str) -> String {
    // Keep the patch's line ending style so it still applies on Windows.
    let ending = if patch.contains("\r\n") { "\r\n" } else { "\n" };
    let mut out: Vec<String> = Vec::new();
    // Remaining old/new body lines of the hunk being read; `None` outside.
    let mut hunk: Option<(usize, usize)> = None;

    for line in patch.lines() {
        let in_body = matches!(hunk, Some((old, new)) if old > 0 || new > 0);
        if !in_body {
            if line.starts_with("@@") {
                hunk = hunk_counts(line);
            }
            out.push(line.to_string());
            continue;
        }

        let (old, new) = hunk.as_mut().expect("a body line is always inside a hunk");
        match line.chars().next() {
            // What the patch added must be removed to undo it, and vice versa.
            Some('+') if *new > 0 => {
                *new -= 1;
                out.push(format!("-{}", &line[1..]));
            }
            Some('-') if *old > 0 => {
                *old -= 1;
                out.push(format!("+{}", &line[1..]));
            }
            Some(' ') if *old > 0 && *new > 0 => {
                *old -= 1;
                *new -= 1;
                out.push(line.to_string());
            }
            // `\ No newline at end of file` and malformed lines carry no side.
            _ => out.push(line.to_string()),
        }
    }

    join_lines(&out, ending, patch.ends_with('\n'))
}

/// Read the body line counts from `@@ -old,count +new,count @@`.
fn hunk_counts(header: &str) -> Option<(usize, usize)> {
    let rest = header.strip_prefix("@@ -")?;
    let (_, old_count, rest) = parse_range(rest)?;
    let rest = rest.strip_prefix(" +")?;
    let (_, new_count, _) = parse_range(rest)?;
    Some((old_count, new_count))
}

/// Read `start` or `start,count`; a missing count means one line, as in git.
fn parse_range(text: &str) -> Option<(usize, usize, &str)> {
    let (start, rest) = take_number(text)?;
    if let Some(after_comma) = rest.strip_prefix(',') {
        let (count, rest) = take_number(after_comma)?;
        Some((start, count, rest))
    } else {
        Some((start, 1, rest))
    }
}

fn take_number(text: &str) -> Option<(usize, &str)> {
    let len = text
        .bytes()
        .take_while(|byte| byte.is_ascii_digit())
        .count();
    if len == 0 {
        return None;
    }
    Some((text.get(..len)?.parse().ok()?, text.get(len..)?))
}

/// Rebuild the patch with its original line ending style.
fn join_lines(lines: &[String], ending: &str, trailing_newline: bool) -> String {
    let mut out = lines.join(ending);
    if trailing_newline && !lines.is_empty() {
        out.push_str(ending);
    }
    out
}

/// Whether `commit` is still part of the branch history.
///
/// Reverting appends a commit; it never rewrites or drops the original. A
/// history entry may be a full hash, a short hash or a decorated log line,
/// so each entry is searched for the hash rather than compared exactly.
pub fn original_retained(history: &[String], commit: &str) -> bool {
    let commit = commit.trim();
    !commit.is_empty() && history.iter().any(|entry| entry.contains(commit))
}

/// One-line label for the revert, e.g. `revert abc1234 (Revert "Fix bug")`.
pub fn summary(revert: &Revert) -> String {
    format!("revert {} ({})", revert.commit, revert.message)
}

#[cfg(test)]
mod tests {
    use super::*;

    // concat! keeps the leading space of context lines; a `\` line
    // continuation would strip it.
    const PATCH: &str = concat!(
        "diff --git a/demo.txt b/demo.txt\n",
        "index 1111111..2222222 100644\n",
        "--- a/demo.txt\n",
        "+++ b/demo.txt\n",
        "@@ -1,2 +1,2 @@\n",
        " keep\n",
        "-old\n",
        "+new\n",
    );

    #[test]
    fn parse_git_revert_message() {
        let text = "Revert \"Fix bug\"\n\nThis reverts commit abc1234.\n";

        assert_eq!(
            parse(text),
            Some(Revert {
                commit: "abc1234".to_string(),
                message: "Revert \"Fix bug\"".to_string(),
            })
        );
    }

    #[test]
    fn parse_falls_back_to_first_line() {
        let text = "Undo the broken change\n\nThis reverts commit abc1234\n";

        assert_eq!(
            parse(text),
            Some(Revert {
                commit: "abc1234".to_string(),
                message: "Undo the broken change".to_string(),
            })
        );
    }

    #[test]
    fn parse_without_commit_is_none() {
        assert_eq!(parse("Revert \"Fix bug\"\n\nNo trailer here.\n"), None);
        assert_eq!(parse(""), None);
    }

    #[test]
    fn command_reverts_without_editor() {
        assert_eq!(command("abc1234"), "git revert --no-edit abc1234");
    }

    #[test]
    fn inverse_swaps_plus_and_minus() {
        let inverted = inverse_patch(PATCH);

        assert!(inverted.contains("+old\n"));
        assert!(inverted.contains("-new\n"));
        assert!(!inverted.contains("-old\n"));
        assert!(!inverted.contains("+new\n"));
    }

    #[test]
    fn inverse_keeps_headers_and_context() {
        let inverted = inverse_patch(PATCH);

        assert!(inverted.contains("--- a/demo.txt\n"));
        assert!(inverted.contains("+++ b/demo.txt\n"));
        assert!(inverted.contains("@@ -1,2 +1,2 @@\n"));
        assert!(inverted.contains(" keep\n"));
    }

    #[test]
    fn inverse_treats_header_like_line_as_body_inside_hunk() {
        // `--old` is a removed line whose content starts with `-`; the hunk
        // counts say it is body, so only its marker swaps instead of the
        // whole line staying a file header.
        let patch = "@@ -1,2 +1,1 @@\n--old\n keep\n";

        assert_eq!(inverse_patch(patch), "@@ -1,2 +1,1 @@\n+-old\n keep\n");
    }

    #[test]
    fn original_retained_true_when_hash_in_history() {
        let history = vec![
            "abc1234 Fix bug".to_string(),
            "def5678 Revert \"Fix bug\"".to_string(),
        ];

        assert!(original_retained(&history, "abc1234"));
    }

    #[test]
    fn original_retained_false_when_hash_gone() {
        let history = vec!["def5678 Revert \"Fix bug\"".to_string()];

        assert!(!original_retained(&history, "abc1234"));
    }

    #[test]
    fn summary_labels_revert() {
        let revert = Revert {
            commit: "abc1234".to_string(),
            message: "Revert \"Fix bug\"".to_string(),
        };

        assert_eq!(summary(&revert), "revert abc1234 (Revert \"Fix bug\")");
    }

    #[test]
    fn inverse_empty_patch_is_empty() {
        assert_eq!(inverse_patch(""), "");
    }
}
