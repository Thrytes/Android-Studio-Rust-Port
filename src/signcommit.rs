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
        if let Some(name) = line.strip_prefix('[').and_then(|rest| rest.strip_suffix(']')) {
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
/// `-S` without a key lets git pick the key from `user.signingkey` (or the
/// agent default), so the provider changes how git signs but not the command
/// line. The config is still accepted so callers pass one resolved value.
pub fn args(_config: &SigningConfig, message: &str) -> Vec<String> {
    vec![
        String::from("commit"),
        String::from("-S"),
        String::from("-m"),
        message.to_string(),
    ]
}

/// The independent check: `git verify-commit <commit>`.
pub fn verify_command(commit: &str) -> String {
    format!("git verify-commit {}", commit.trim())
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
            vec!["commit", "-S", "-m", "fix bug"]
        );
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
