//! Remote configuration editor for the VCS settings panel.
//!
//! A `.git/config` remote block carries more than one destination:
//!
//! ```text
//! [remote "origin"]
//!     url = https://example.com/repo.git
//!     pushurl = git@example.com:repo.git
//! ```
//!
//! `url` is the fetch address (and the push address when `pushurl` is absent);
//! `pushurl` overrides it for pushes only. Editing a remote by rebuilding its
//! block from the new fetch URL silently drops `pushurl`, so every function
//! here works on the whole [`RemoteConfig`] and only touches the requested
//! field. Parsing is plain string work so the editor can be tested without a
//! repository.

/// One `[remote "..."]` block, reduced to the destinations the editor edits.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteConfig {
    /// Remote name, as written between the quotes of the section header.
    pub name: String,
    /// `url` - where fetch goes, and where push goes without a `pushurl`.
    pub fetch: String,
    /// `pushurl` - push-only override, kept verbatim when the fetch URL changes.
    pub push: Option<String>,
}

/// Parse every `[remote "..."]` block out of git-config text.
///
/// Repeated sections with the same name are merged: git treats them as one
/// remote, so the editor must too. The result is sorted by name so callers and
/// tests do not depend on file order.
pub fn parse(text: &str) -> Vec<RemoteConfig> {
    let mut configs: Vec<RemoteConfig> = Vec::new();
    // Index of the block currently being read; `None` outside remote sections.
    let mut current: Option<usize> = None;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if line.starts_with('[') {
            current = parse_header(line).map(|name| match find(&configs, &name) {
                Some(index) => index,
                None => {
                    configs.push(RemoteConfig {
                        name,
                        fetch: String::new(),
                        push: None,
                    });
                    configs.len() - 1
                }
            });
            continue;
        }
        let Some(index) = current else { continue };
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let value = clean_value(value);
        if value.is_empty() {
            continue;
        }
        let config = &mut configs[index];
        // Git uses the first value of each key as the primary destination and
        // treats extra `url` values as additional push targets, which this
        // one-fetch model cannot represent; keeping the first avoids silently
        // repointing fetch at a push-only mirror.
        if key.trim().eq_ignore_ascii_case("url") && config.fetch.is_empty() {
            config.fetch = value.to_string();
        } else if key.trim().eq_ignore_ascii_case("pushurl") && config.push.is_none() {
            config.push = Some(value.to_string());
        }
    }
    // A block without `url` has no fetch address, and the model has no way to
    // represent that, so drop it rather than inventing one.
    configs.retain(|config| !config.fetch.is_empty());
    configs.sort_by(|a, b| a.name.cmp(&b.name));
    configs
}

/// Return `configs` with the fetch URL of `name` replaced by `url`.
///
/// Only `fetch` is touched: `push` survives the edit, which is the reason this
/// editor exists. Unknown names are left alone, so a stale selection cannot
/// create a remote.
pub fn set_url(configs: &[RemoteConfig], name: &str, url: &str) -> Vec<RemoteConfig> {
    configs
        .iter()
        .map(|config| {
            let mut edited = config.clone();
            if edited.name == name {
                edited.fetch = url.to_string();
            }
            edited
        })
        .collect()
}

/// Address a push actually goes to: `pushurl` when set, else the fetch URL.
pub fn effective_push(config: &RemoteConfig) -> &str {
    config.push.as_deref().unwrap_or(&config.fetch)
}

/// Shell command that edits the fetch URL in place.
pub fn command(name: &str, url: &str) -> String {
    format!("git remote set-url {name} {url}")
}

/// One-line description of the configured remotes, e.g.
/// `2 remote(s): origin, upstream`.
pub fn summary(configs: &[RemoteConfig]) -> String {
    let names: Vec<&str> = configs.iter().map(|config| config.name.as_str()).collect();
    if names.is_empty() {
        // No dangling `: ` when there is nothing to list.
        return format!("{} remote(s)", names.len());
    }
    format!("{} remote(s): {}", names.len(), names.join(", "))
}

/// Index of the block called `name`, if a reopened section already created it.
fn find(configs: &[RemoteConfig], name: &str) -> Option<usize> {
    configs.iter().position(|config| config.name == name)
}

/// Remote name from a `[remote "origin"]` header, or `None` for other sections.
fn parse_header(line: &str) -> Option<String> {
    let rest = line.strip_prefix('[')?;
    // Stop at `]` so a comment after the header does not hide the section.
    let inner = rest[..rest.find(']')?].trim();
    // Section keywords are case-insensitive in git config.
    if !inner.to_ascii_lowercase().starts_with("remote") {
        return None;
    }
    let rest = inner["remote".len()..].trim_start();
    let name = if let Some(quoted) = rest.strip_prefix('"') {
        quoted.strip_suffix('"')?
    } else {
        // Legacy dotted form `[remote.origin]` is still valid git config.
        rest.strip_prefix('.')?
    }
    .trim();
    if name.is_empty() {
        None
    } else {
        Some(name.to_string())
    }
}

/// Config value with surrounding whitespace and quotes removed and a trailing
/// comment dropped.
///
/// Git starts a comment with `#` or `;` at the beginning of a value or after
/// whitespace and outside quotes; scanning instead of splitting on the first
/// `#` keeps a `#fragment` inside a URL intact.
fn clean_value(raw: &str) -> &str {
    let mut quoted = false;
    let mut end = raw.len();
    let mut prev = ' ';
    for (index, ch) in raw.char_indices() {
        match ch {
            '"' => quoted = !quoted,
            '#' | ';' if !quoted && prev.is_whitespace() => {
                end = index;
                break;
            }
            _ => {}
        }
        prev = ch;
    }
    let value = raw[..end].trim();
    // Quotes around a value are config syntax that keeps spaces, not part of
    // the address itself.
    value
        .strip_prefix('"')
        .and_then(|inner| inner.strip_suffix('"'))
        .unwrap_or(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TWO_REMOTES: &str = "\
[remote \"upstream\"]
\turl = https://example.com/upstream.git
[remote \"origin\"]
\turl = https://example.com/origin.git
\tpushurl = git@example.com:origin.git
";

    fn config(name: &str, fetch: &str, push: Option<&str>) -> RemoteConfig {
        RemoteConfig {
            name: name.to_string(),
            fetch: fetch.to_string(),
            push: push.map(str::to_string),
        }
    }

    #[test]
    fn parse_two_blocks_sorted() {
        assert_eq!(
            parse(TWO_REMOTES),
            vec![
                config(
                    "origin",
                    "https://example.com/origin.git",
                    Some("git@example.com:origin.git"),
                ),
                config("upstream", "https://example.com/upstream.git", None),
            ]
        );
    }

    #[test]
    fn parse_without_pushurl() {
        let configs = parse("[remote \"origin\"]\n\turl = https://example.com/repo.git\n");
        assert_eq!(
            configs,
            vec![config("origin", "https://example.com/repo.git", None)]
        );
        assert!(configs[0].push.is_none());
    }

    #[test]
    fn set_url_changes_fetch_only() {
        let configs = parse(TWO_REMOTES);
        let edited = set_url(&configs, "origin", "https://new.example.com/origin.git");
        assert_eq!(edited[0].fetch, "https://new.example.com/origin.git");
        assert_eq!(
            edited[0].push.as_deref(),
            Some("git@example.com:origin.git")
        );
        // The other remote is copied through untouched.
        assert_eq!(edited[1], configs[1]);
    }

    #[test]
    fn set_url_missing_unchanged() {
        let configs = parse(TWO_REMOTES);
        assert_eq!(
            set_url(&configs, "ghost", "https://example.com/ghost.git"),
            configs
        );
    }

    #[test]
    fn effective_push_prefers_pushurl() {
        let with_push = config("origin", "https://fetch", Some("https://push"));
        assert_eq!(effective_push(&with_push), "https://push");
        let without_push = config("origin", "https://fetch", None);
        assert_eq!(effective_push(&without_push), "https://fetch");
    }

    #[test]
    fn command_is_git_set_url() {
        assert_eq!(
            command("origin", "https://example.com/repo.git"),
            "git remote set-url origin https://example.com/repo.git"
        );
    }

    #[test]
    fn summary_lists_names_in_order() {
        assert_eq!(
            summary(&parse(TWO_REMOTES)),
            "2 remote(s): origin, upstream"
        );
        assert_eq!(summary(&[]), "0 remote(s)");
    }

    #[test]
    fn empty_text_parses_to_nothing() {
        assert!(parse("").is_empty());
        assert!(parse("\n  \n\t\n").is_empty());
        // Non-remote sections and remote blocks without a url are not remotes
        // this editor can represent.
        assert!(parse("[core]\n\tbare = true\n[remote \"origin\"]\n\tpushurl = x\n").is_empty());
    }
}
