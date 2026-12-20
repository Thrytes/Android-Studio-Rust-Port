//! Copy commit hash for the VCS log window.
//!
//! The log can arrive as Git's compact `--oneline` view or as the full
//! `git log` output, whose commit header starts with `commit <hash>`. Both
//! forms are plain text, so lines that do not start with a hex object name are
//! skipped instead of taking the window down.

/// Length of the abbreviated hash shown in the UI.
const SHORT_LEN: usize = 7;

/// Collect commit hashes from `git log` text, keeping the first occurrence.
pub fn parse_log(text: &str) -> Vec<String> {
    let mut hashes: Vec<String> = Vec::new();
    for line in text.lines() {
        if let Some(hash) = parse_line(line) {
            // The same commit can appear twice when an oneline view and a full
            // log are pasted together; keep one entry in first-seen order.
            if !hashes.iter().any(|known| known.as_str() == hash) {
                hashes.push(hash.to_owned());
            }
        }
    }
    hashes
}

fn parse_line(line: &str) -> Option<&str> {
    let line = line.trim();
    let candidate = match line.strip_prefix("commit ") {
        // A full log header is `commit <hash>`, possibly followed by
        // decorations such as `(HEAD -> main)`.
        Some(rest) => rest.split_whitespace().next()?,
        // Otherwise the first token of an oneline row is the hash.
        None => line.split_whitespace().next()?,
    };
    if is_hex(candidate) {
        Some(candidate)
    } else {
        None
    }
}

fn is_hex(token: &str) -> bool {
    // Object names are hex; this keeps prose and diff lines out of the result.
    !token.is_empty() && token.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// First seven characters of `hash`, or the whole hash when it is shorter.
pub fn short(hash: &str) -> &str {
    // Slice on a character boundary so non-ASCII input cannot panic.
    match hash.char_indices().nth(SHORT_LEN) {
        Some((index, _)) => &hash[..index],
        None => hash,
    }
}

/// Resolve a prefix to the single known hash it identifies.
pub fn full_hash(short: &str, known: &[String]) -> Option<String> {
    let mut matches = known.iter().filter(|hash| hash.starts_with(short));
    let first = matches.next()?;
    // More than one candidate means the prefix is ambiguous; copying either
    // one could silently copy the wrong commit.
    if matches.next().is_some() {
        return None;
    }
    Some(first.clone())
}

/// Whether `short` matches more than one known hash.
pub fn is_ambiguous(short: &str, known: &[String]) -> bool {
    known
        .iter()
        .filter(|hash| hash.starts_with(short))
        .count()
        > 1
}

/// Clipboard payload for a commit hash: the full identifier, trimmed.
pub fn copy_text(hash: &str) -> String {
    hash.trim().to_owned()
}

/// Status line shown after copying, e.g. `copied abc1234 (abc1234def...)`.
pub fn summary(hash: &str) -> String {
    let hash = hash.trim();
    // Nothing was copied, so there is nothing worth reporting.
    if hash.is_empty() {
        return String::new();
    }
    format!("copied {} ({})", short(hash), hash)
}

/// Clipboard payload for `selected` in a log listing: the full identifier.
///
/// `selected` may be a short prefix (what the UI shows) or a full hash. An
/// ambiguous prefix is an error naming the problem, never a silent first
/// match - copying the wrong commit is worse than copying nothing.
pub fn copy_commit(log_text: &str, selected: &str) -> Result<String, String> {
    let selected = selected.trim();
    if selected.is_empty() {
        return Err("no commit selected".to_string());
    }
    let known = parse_log(log_text);
    if let Some(hash) = known.iter().find(|hash| hash.as_str() == selected) {
        return Ok(copy_text(hash));
    }
    match full_hash(selected, &known) {
        Some(hash) => Ok(copy_text(&hash)),
        None if is_ambiguous(selected, &known) => {
            Err(format!("ambiguous commit prefix: {selected}"))
        }
        None => Err(format!("unknown commit: {selected}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn known() -> Vec<String> {
        vec![
            "abc1234def5678".to_owned(),
            "abc9999aaaaaaa".to_owned(),
            "def000011112222".to_owned(),
        ]
    }

    #[test]
    fn parses_oneline_rows() {
        let text = "abc1234 Fix the bug\n\n  def5678  Add a feature  \nnot-a-hash Subject\n";
        assert_eq!(parse_log(text), ["abc1234", "def5678"]);
    }

    #[test]
    fn parses_commit_headers() {
        let text = "commit abc1234def5678 (HEAD -> main)\nAuthor: Dev\n\n    Subject\n";
        assert_eq!(parse_log(text), ["abc1234def5678"]);
    }

    #[test]
    fn dedupes_in_order() {
        let text = "commit abc1234\n\n    One\n\ncommit def5678\n\n    Two\n\nabc1234 One again\n";
        assert_eq!(parse_log(text), ["abc1234", "def5678"]);
    }

    #[test]
    fn shortens_long_hash() {
        assert_eq!(short("abc1234def5678"), "abc1234");
    }

    #[test]
    fn keeps_short_hash_whole() {
        assert_eq!(short("abc12"), "abc12");
    }

    #[test]
    fn resolves_unique_prefix() {
        assert_eq!(
            full_hash("def", &known()).as_deref(),
            Some("def000011112222")
        );
    }

    #[test]
    fn ambiguous_prefix_is_none() {
        assert_eq!(full_hash("abc", &known()), None);
        assert_eq!(full_hash("ffff", &known()), None);
    }

    #[test]
    fn detects_ambiguous_prefix() {
        assert!(is_ambiguous("abc", &known()));
        assert!(!is_ambiguous("def", &known()));
        assert!(!is_ambiguous("ffff", &known()));
    }

    #[test]
    fn copy_text_trims() {
        assert_eq!(copy_text("  abc1234def5678\n"), "abc1234def5678");
    }

    #[test]
    fn summary_names_short_and_full_hash() {
        assert_eq!(summary("abc1234def5678"), "copied abc1234 (abc1234def5678)");
    }

    #[test]
    fn empty_input_is_harmless() {
        assert!(parse_log("").is_empty());
        assert_eq!(short(""), "");
        assert_eq!(full_hash("", &[]), None);
        assert!(!is_ambiguous("", &[]));
        assert_eq!(copy_text("   "), "");
        assert_eq!(summary(""), "");
    }

    #[test]
    fn copy_commit_resolves_the_selected_row() {
        let log = "abc1234 first\nabc9999 second\ndef0000 third\n";
        // A short prefix from the listing becomes the full hash.
        assert_eq!(copy_commit(log, "abc12").unwrap(), "abc1234");
        // An exact row is kept as-is.
        assert_eq!(copy_commit(log, "def0000").unwrap(), "def0000");
        // Ambiguous and unknown prefixes are errors, not guesses.
        let error = copy_commit(log, "abc").unwrap_err();
        assert!(error.contains("ambiguous"), "unexpected error: {error}");
        assert!(copy_commit(log, "ffff").unwrap_err().contains("unknown"));
        assert!(copy_commit(log, "  ").unwrap_err().contains("no commit"));
        // A full hash that is not in the listing is still unknown.
        assert!(copy_commit(log, "abc1234def5678").is_err());
    }
}
