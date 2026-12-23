//! Commit signing configuration (RS-686).
//!
//! A commit is signed with whatever provider the repository config selects:
//! OpenPGP through gpg by default, or SSH when `gpg.format = ssh`. The key
//! comes from `user.signingkey`. These helpers read that config, build the
//! `git commit -S` invocation, and classify the output of the independent
//! `git verify-commit` check.

/// Signing settings resolved from git config.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SigningConfig {
    /// `user.signingkey`: key id, fingerprint, file path or literal key.
    pub key: Option<String>,
    /// `gpg.format` collapsed to the two providers git signs with: gpg or ssh.
    pub provider: String,
}

/// Parse `user.signingkey` and `gpg.format` out of git config text.
///
/// Both the dotted form printed by `git config --list` and the section form
/// used by `.gitconfig` are accepted. Missing settings keep git's defaults:
/// no explicit key and the gpg provider.
pub fn parse(text: &str) -> SigningConfig {
    let mut config = SigningConfig {
        key: None,
        provider: String::from("gpg"),
    };
    let mut section = String::new();
    for line in text.lines() {
        let line = line.trim();
        // git treats # and ; at the start of a line as comments.
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if let Some(name) = line
            .strip_prefix('[')
            .and_then(|rest| rest.strip_suffix(']'))
        {
            // `[user]` headers qualify the bare keys that follow them, while
            // dotted keys carry their own section, so track the header here.
            section = name.trim().to_ascii_lowercase();
            continue;
        }
        let Some((name, value)) = line.split_once('=') else {
            // Bare booleans (for example `[commit] gpgsign`) carry no value
            // this module needs.
            continue;
        };
        apply(&mut config, &section, name.trim(), unquote(value.trim()));
    }
    config
}

/// Apply one `name = value` pair, qualifying a bare key with its section.
fn apply(config: &mut SigningConfig, section: &str, name: &str, value: &str) {
    let name = name.to_ascii_lowercase();
    let full = if name.contains('.') || section.is_empty() {
        name
    } else {
        format!("{section}.{name}")
    };
    match full.as_str() {
        "user.signingkey" => {
            // An empty assignment unsets the key, matching `git config`.
            config.key = if value.is_empty() {
                None
            } else {
                Some(value.to_string())
            };
        }
        "gpg.format" => {
            // Only ssh changes how `-S` signs; openpgp (and x509) still go
            // through gpg, so anything else keeps the default provider.
            config.provider = if value.eq_ignore_ascii_case("ssh") {
                String::from("ssh")
            } else {
                String::from("gpg")
            };
        }
        _ => {}
    }
}

/// Strip one pair of surrounding double quotes from a config value.
fn unquote(value: &str) -> &str {
    value
        .strip_prefix('"')
        .and_then(|inner| inner.strip_suffix('"'))
        .unwrap_or(value)
}

/// Arguments for `git commit`, signing with the configured provider.
///
/// With a configured key the key is attached to `-S` (`-S<key>`), so the
/// commit is signed by exactly the key the dialog showed; without one, plain
/// `-S` lets git pick from `user.signingkey` or the agent default.
pub fn args(config: &SigningConfig, message: &str) -> Vec<String> {
    let mut args = vec![String::from("commit")];
    match config.key.as_deref().map(str::trim) {
        Some(key) if !key.is_empty() => args.push(format!("-S{key}")),
        _ => args.push(String::from("-S")),
    }
    args.push(String::from("-m"));
    args.push(message.to_string());
    args
}

/// The independent check: `git verify-commit <commit>`.
pub fn verify_command(commit: &str) -> String {
    format!("git verify-commit {}", commit.trim())
}

/// New commit hash from `git commit` output: `[main abc1234] subject`.
pub fn commit_hash(output: &str) -> Option<String> {
    for line in output.lines() {
        let line = line.trim();
        let Some(rest) = line.strip_prefix('[') else {
            continue;
        };
        let Some(close) = rest.find(']') else {
            continue;
        };
        // The branch (if any) comes first; the hash is the last token and is
        // all hex, which keeps `[main]` from being read as a hash.
        let hash = rest[..close].split_whitespace().last().unwrap_or("");
        if hash.len() >= 4 && hash.chars().all(|ch| ch.is_ascii_hexdigit()) {
            return Some(hash.to_string());
        }
    }
    None
}

/// A created commit plus the independent verification of its signature.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Signed {
    pub commit: String,
    pub check: &'static str,
}

impl Signed {
    /// True only when `git verify-commit` reported a good signature.
    pub fn is_verified(&self) -> bool {
        self.check == "good signature"
    }

    /// One-line result for the commit dialog.
    pub fn summary(&self) -> String {
        format!("{} - {}", self.commit, self.check)
    }
}

/// Combine `git commit` output and `git verify-commit` output.
///
/// `None` when the commit line cannot be read, because there is then no
/// commit to verify.
pub fn signed(commit_output: &str, verify_output: &str) -> Option<Signed> {
    Some(Signed {
        commit: commit_hash(commit_output)?,
        check: check_output(verify_output),
    })
}

/// Classify `git verify-commit` output.
///
/// gpg prints `Good signature` or `BAD signature`; ssh prints
/// `Good "git" signature` or `Could not verify signature`. Matching is
/// case-insensitive because gpg shouts the failure in capitals.
pub fn check_output(output: &str) -> &'static str {
    let lower = output.to_ascii_lowercase();
    if lower.contains("bad signature") || lower.contains("could not verify signature") {
        "bad signature"
    } else if lower.contains("good signature") || lower.contains("good \"git\" signature") {
        "good signature"
    } else {
        "unknown"
    }
}

/// One-line label for the signing settings, for the commit dialog.
pub fn summary(config: &SigningConfig) -> String {
    let key = config.key.as_deref().unwrap_or("(none)");
    let provider = if config.provider.eq_ignore_ascii_case("ssh") {
        "ssh"
    } else {
        "gpg"
    };
    format!("{provider} key {key}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(provider: &str, key: Option<&str>) -> SigningConfig {
        SigningConfig {
            key: key.map(str::to_string),
            provider: provider.to_string(),
        }
    }

    #[test]
    fn parse_reads_key_and_provider() {
        let parsed = parse("user.signingkey = ABC123\ngpg.format = ssh\n");
        assert_eq!(parsed.key.as_deref(), Some("ABC123"));
        assert_eq!(parsed.provider, "ssh");
    }

    #[test]
    fn parse_reads_section_headers_and_quotes() {
        let parsed = parse("[user]\n\tsigningkey = \"ABC123\"\n[gpg]\n\tformat = SSH\n");
        assert_eq!(parsed.key.as_deref(), Some("ABC123"));
        assert_eq!(parsed.provider, "ssh");
    }

    #[test]
    fn parse_defaults_to_gpg_without_key() {
        let parsed = parse("[core]\n\teditor = vim\n");
        assert_eq!(parsed.key, None);
        assert_eq!(parsed.provider, "gpg");
    }

    #[test]
    fn parse_empty_text_is_default() {
        assert_eq!(
            parse(""),
            SigningConfig {
                key: None,
                provider: String::from("gpg"),
            }
        );
    }

    #[test]
    fn args_sign_the_message() {
        assert_eq!(
            args(&config("gpg", Some("ABC123")), "fix bug"),
            vec!["commit", "-SABC123", "-m", "fix bug"]
        );
    }

    #[test]
    fn args_without_a_key_keep_plain_dash_s() {
        assert_eq!(
            args(&config("gpg", None), "fix bug"),
            vec!["commit", "-S", "-m", "fix bug"]
        );
        assert_eq!(
            args(&config("ssh", Some("  ")), "x"),
            vec!["commit", "-S", "-m", "x"]
        );
    }

    #[test]
    fn commit_hash_reads_the_bracket_line() {
        let output = "[main abc1234] fix bug\n 1 file changed, 1 insertion(+)\n";
        assert_eq!(commit_hash(output).as_deref(), Some("abc1234"));
        // A detached HEAD line has no branch name.
        assert_eq!(commit_hash("[abc1234] x").as_deref(), Some("abc1234"));
    }

    #[test]
    fn commit_hash_none_without_a_bracket_line() {
        assert_eq!(commit_hash(""), None);
        assert_eq!(commit_hash("nothing to commit, working tree clean\n"), None);
        assert_eq!(commit_hash("[main] no hash\n"), None);
    }

    #[test]
    fn signed_combines_commit_and_check() {
        let result = signed(
            "[main abc1234] fix bug\n",
            "gpg: Good signature from \"A <a@b>\"\n",
        )
        .unwrap();
        assert_eq!(result.commit, "abc1234");
        assert_eq!(result.check, "good signature");
        assert!(result.is_verified());
        assert_eq!(result.summary(), "abc1234 - good signature");
    }

    #[test]
    fn signed_needs_a_commit_line() {
        assert_eq!(signed("nothing to commit\n", "Good signature"), None);
    }

    #[test]
    fn unsigned_or_bad_commits_are_not_verified() {
        let unknown = signed("[main abc1234] x\n", "fatal: not a git repository").unwrap();
        assert!(!unknown.is_verified());
        assert_eq!(unknown.check, "unknown");
        let bad = signed("[main abc1234] x\n", "gpg: BAD signature from \"A\"").unwrap();
        assert!(!bad.is_verified());
        assert_eq!(bad.check, "bad signature");
    }

    #[test]
    fn verify_command_checks_the_commit() {
        assert_eq!(verify_command("abc123"), "git verify-commit abc123");
    }

    #[test]
    fn check_output_classifies_gpg_and_ssh() {
        assert_eq!(
            check_output("gpg: Good signature from \"A <a@b>\" [ultimate]"),
            "good signature"
        );
        assert_eq!(
            check_output("gpg: BAD signature from \"A <a@b>\" [ultimate]"),
            "bad signature"
        );
        assert_eq!(
            check_output("Good \"git\" signature for a@b with ED25519 key SHA256:x"),
            "good signature"
        );
        assert_eq!(check_output("Could not verify signature"), "bad signature");
        assert_eq!(check_output("fatal: not a git repository"), "unknown");
    }

    #[test]
    fn summary_names_provider_and_key() {
        assert_eq!(summary(&config("ssh", Some("ABC123"))), "ssh key ABC123");
        assert_eq!(summary(&config("gpg", None)), "gpg key (none)");
    }
}
