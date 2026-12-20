//! Commit signature verification.
//!
//! `git log --show-signature` interleaves commit headers with gpg status
//! lines. This module parses that text into [`Commit`] blocks, classifies each
//! signature against a list of trusted signers and summarizes a log. It is
//! plain string work, so every rule is testable without git or gpg installed.

/// One commit block from a signed `git log`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Commit {
    /// Abbreviated or full commit hash.
    pub hash: String,
    /// The gpg status line when the commit carries a signature.
    pub signature: Option<String>,
    /// Signer identity (`Alice <a@x>`) when gpg could verify it.
    pub signer: Option<String>,
}

/// Prefixes of the gpg lines git prints under a signed commit.
const GOOD_SIGNATURE: &str = "gpg: Good signature from ";
const UNCHECKED_SIGNATURE: &str = "gpg: Can't check signature";
const BAD_SIGNATURE: &str = "gpg: BAD signature from ";

/// Parse `git log --show-signature` text into commits sorted by hash.
///
/// A block starts at `commit <hash>`; following lines fill the signature
/// fields until the next block. Other header and message lines are ignored.
pub fn parse(text: &str) -> Vec<Commit> {
    let mut commits: Vec<Commit> = Vec::new();
    let mut current: Option<Commit> = None;

    for line in text.lines() {
        let line = line.trim_end();
        if let Some(rest) = line.strip_prefix("commit ") {
            // Why: flush before starting the next block so a gpg line can
            // never leak into the preceding commit.
            if let Some(commit) = current.take() {
                commits.push(commit);
            }
            // Why: decorations such as `commit abc123 (HEAD -> main)` follow
            // the hash, and only the first token is the hash itself.
            let hash = rest.split_whitespace().next().unwrap_or("").to_string();
            current = Some(Commit {
                hash,
                signature: None,
                signer: None,
            });
            continue;
        }
        let Some(commit) = current.as_mut() else {
            continue;
        };
        let gpg = line.trim_start();
        if let Some(rest) = gpg.strip_prefix(GOOD_SIGNATURE) {
            commit.signature = Some(gpg.to_string());
            commit.signer = parse_signer(rest);
        } else if gpg.starts_with(UNCHECKED_SIGNATURE) {
            // Why: a signature exists, but gpg has no public key to name the
            // signer, so signer stays None and classify calls it unknown.
            commit.signature = Some(gpg.to_string());
        } else if gpg.starts_with(BAD_SIGNATURE) {
            // Why: a corrupt signature is still a signature. Leaving it out
            // would classify the commit as unsigned and hide a security
            // problem; with the line kept it is an untrusted signer.
            commit.signature = Some(gpg.to_string());
        }
    }
    if let Some(commit) = current {
        commits.push(commit);
    }

    // Why: callers compare logs, and git prints newest first; a hash order
    // makes the parsed list independent of log direction.
    commits.sort_by(|a, b| a.hash.cmp(&b.hash));
    commits
}

/// Extract `Alice <a@x>` from the quoted part of a good-signature line.
fn parse_signer(rest: &str) -> Option<String> {
    let rest = rest.trim();
    let inner = rest.strip_prefix('"')?;
    let end = inner.find('"')?;
    Some(inner[..end].to_string())
}

/// True when the commit block carried any gpg signature status.
pub fn has_signature(commit: &Commit) -> bool {
    commit.signature.is_some()
}

/// Classify a commit as `"trusted"`, `"unknown signer"` or `"unsigned"`.
pub fn classify(commit: &Commit, trusted: &[String]) -> &'static str {
    if !has_signature(commit) {
        return "unsigned";
    }
    match &commit.signer {
        Some(signer) if trusted.iter().any(|known| known == signer) => "trusted",
        // Why: a signed commit whose signer is missing or untrusted still
        // proves someone signed it, just not someone we trust.
        _ => "unknown signer",
    }
}

/// One-line tally: `3 commit(s): 1 trusted, 1 unknown signer, 1 unsigned`.
pub fn summary(commits: &[Commit], trusted: &[String]) -> String {
    let mut trusted_count = 0;
    let mut unknown = 0;
    let mut unsigned = 0;
    for commit in commits {
        match classify(commit, trusted) {
            "trusted" => trusted_count += 1,
            "unknown signer" => unknown += 1,
            _ => unsigned += 1,
        }
    }
    format!(
        "{} commit(s): {} trusted, {} unknown signer, {} unsigned",
        commits.len(),
        trusted_count,
        unknown,
        unsigned
    )
}

/// Signer identities from an `allowed_signers` file, sorted and unique.
///
/// Each line starts with one or more comma-separated principals, then
/// optional key options and the key itself; comments and blank lines are
/// skipped. A principal may be a bare mail or a `Name <mail>` pair.
pub fn trusted_signers(text: &str) -> Vec<String> {
    const KEY_TYPES: [&str; 5] = ["ssh-", "ecdsa-", "sk-", "pgp:", "rsa-"];
    let mut signers: Vec<String> = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        // Everything before the key type is principals plus options.
        let cut = KEY_TYPES
            .iter()
            .filter_map(|kind| line.find(kind))
            .min()
            .unwrap_or(line.len());
        for part in line[..cut].split(',') {
            let part = part.trim();
            if part.is_empty() {
                continue;
            }
            let principal = match (part.find('<'), part.find('>')) {
                (Some(open), Some(close)) if close > open => part[..=close].to_string(),
                _ => part.split_whitespace().next().unwrap_or("").to_string(),
            };
            if !principal.is_empty() {
                signers.push(principal);
            }
        }
    }
    signers.sort();
    signers.dedup();
    signers
}

/// One `(hash, class)` pair per commit, in hash order.
pub fn report(commits: &[Commit], trusted: &[String]) -> Vec<(String, &'static str)> {
    commits
        .iter()
        .map(|commit| (commit.hash.clone(), classify(commit, trusted)))
        .collect()
}

/// Signed commits whose signer is not trusted, in hash order.
pub fn untrusted<'a>(commits: &'a [Commit], trusted: &[String]) -> Vec<&'a Commit> {
    commits
        .iter()
        .filter(|commit| has_signature(commit) && classify(commit, trusted) != "trusted")
        .collect()
}

/// Command that prints recent commits with their signature status.
pub fn log_command(limit: usize) -> String {
    format!("git log --show-signature -n {limit}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn trusted(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| name.to_string()).collect()
    }

    /// One good, one uncheckable and one unsigned commit, deliberately not in
    /// hash order.
    const LOG: &str = "\
commit ccc333\n\
Author: Carol\n\
\n\
commit aaa111\n\
gpg: Good signature from \"Alice <a@x>\"\n\
\n\
commit bbb222\n\
gpg: Can't check signature: No public key\n";

    #[test]
    fn parse_good_and_bad_signature() {
        let commits = parse(LOG);

        let good = &commits[0];
        assert_eq!(good.hash, "aaa111");
        assert_eq!(good.signer.as_deref(), Some("Alice <a@x>"));
        assert_eq!(
            good.signature.as_deref(),
            Some("gpg: Good signature from \"Alice <a@x>\"")
        );

        let bad = &commits[1];
        assert_eq!(bad.hash, "bbb222");
        assert_eq!(bad.signer, None);
        assert_eq!(
            bad.signature.as_deref(),
            Some("gpg: Can't check signature: No public key")
        );
    }

    #[test]
    fn parse_signer_ignores_trust_suffix() {
        let commits = parse("commit aaa111\ngpg: Good signature from \"Alice <a@x>\" [ultimate]\n");
        assert_eq!(commits[0].signer.as_deref(), Some("Alice <a@x>"));
    }

    #[test]
    fn parse_unsigned_commit() {
        let commits = parse("commit ddd444\nAuthor: Dave\n\nJust a message.\n");
        assert_eq!(commits.len(), 1);
        assert_eq!(commits[0].hash, "ddd444");
        assert_eq!(commits[0].signature, None);
        assert_eq!(commits[0].signer, None);
        assert!(!has_signature(&commits[0]));
    }

    #[test]
    fn parse_sorts_by_hash() {
        let commits = parse(LOG);
        let hashes: Vec<&str> = commits.iter().map(|c| c.hash.as_str()).collect();
        assert_eq!(hashes, ["aaa111", "bbb222", "ccc333"]);
    }

    #[test]
    fn classify_each_kind() {
        let commits = parse(LOG);
        let trusted_signers = trusted(&["Alice <a@x>"]);
        assert_eq!(classify(&commits[0], &trusted_signers), "trusted");
        assert_eq!(classify(&commits[1], &trusted_signers), "unknown signer");
        assert_eq!(classify(&commits[2], &trusted_signers), "unsigned");
    }

    #[test]
    fn classify_good_signature_from_untrusted_signer() {
        let commits = parse(LOG);
        assert_eq!(
            classify(&commits[0], &trusted(&["Bob <b@x>"])),
            "unknown signer"
        );
    }

    #[test]
    fn has_signature_distinguishes_signed_from_unsigned() {
        let commits = parse(LOG);
        assert!(has_signature(&commits[0]));
        assert!(has_signature(&commits[1]));
        assert!(!has_signature(&commits[2]));
    }

    #[test]
    fn summary_counts_each_kind() {
        assert_eq!(
            summary(&parse(LOG), &trusted(&["Alice <a@x>"])),
            "3 commit(s): 1 trusted, 1 unknown signer, 1 unsigned"
        );
    }

    #[test]
    fn empty_input() {
        assert!(parse("").is_empty());
        assert!(parse("\n  \n\t\n").is_empty());
        assert_eq!(
            summary(&[], &[]),
            "0 commit(s): 0 trusted, 0 unknown signer, 0 unsigned"
        );
    }

    #[test]
    fn bad_signature_is_signed_not_unsigned() {
        let commits = parse(
            "commit eee555\ngpg: Signature made Mon\n\ngpg: BAD signature from \"Mallory <m@x>\"\n",
        );
        assert_eq!(commits.len(), 1);
        assert!(has_signature(&commits[0]));
        assert_eq!(commits[0].signer, None);
        assert_eq!(
            classify(&commits[0], &trusted(&["Alice <a@x>"])),
            "unknown signer"
        );
    }

    #[test]
    fn trusted_signers_reads_principals() {
        let text = "# comment\n\
                    alice@example.com ssh-ed25519 AAAA\n\
                    Bob <b@x>,bob@example.com namespaces=\"git\" ssh-rsa BBBB\n\
                    \n";
        assert_eq!(
            trusted_signers(text),
            vec![
                "Bob <b@x>".to_string(),
                "alice@example.com".to_string(),
                "bob@example.com".to_string()
            ]
        );
    }

    #[test]
    fn report_pairs_each_hash_with_its_class() {
        assert_eq!(
            report(&parse(LOG), &trusted(&["Alice <a@x>"])),
            vec![
                ("aaa111".to_string(), "trusted"),
                ("bbb222".to_string(), "unknown signer"),
                ("ccc333".to_string(), "unsigned"),
            ]
        );
    }

    #[test]
    fn untrusted_lists_signed_untrusted_only() {
        let commits = parse(LOG);
        let hashes: Vec<&str> = untrusted(&commits, &trusted(&["Alice <a@x>"]))
            .iter()
            .map(|commit| commit.hash.as_str())
            .collect();
        assert_eq!(hashes, ["bbb222"]);
    }

    #[test]
    fn log_command_names_signature_and_limit() {
        assert_eq!(log_command(20), "git log --show-signature -n 20");
    }

    #[test]
    fn new_helpers_on_empty_input() {
        assert!(trusted_signers("").is_empty());
        assert!(report(&[], &[]).is_empty());
        assert!(untrusted(&[], &[]).is_empty());
    }
}
