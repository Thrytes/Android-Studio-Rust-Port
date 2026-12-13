//! Source links for a selected line at a fixed revision.
//!
//! A link that points at a branch moves as soon as the branch does. The editor
//! instead pins the line to the commit it was selected from, using the
//! provider's blob URL. Git prints remotes in several shapes, so parsing
//! normalizes them to `host/owner/repo` before any URL is built.

/// Parse the first remote URL in `text` as `host/path`.
///
/// `git remote -v` lines (`origin https://… (fetch)`) and bare remotes are
/// both accepted; scp syntax (`git@host:path`) normalizes to the same shape.
pub fn parse_remote(text: &str) -> Option<String> {
    text.split_whitespace().find_map(parse_remote_token)
}

/// The provider page for `remote`, or `None` when the host is not supported.
pub fn provider_url(remote: &str) -> Option<String> {
    let (host, path) = provider(remote)?;
    Some(format!("https://{host}/{path}"))
}

/// Link to `path` at `line`, pinned to `commit`.
pub fn pinned_url(remote: &str, commit: &str, path: &str, line: usize) -> Option<String> {
    blob_url(remote, commit, path, line)
}

/// Link to `path` at `line` on the moving `branch`.
pub fn branch_url(remote: &str, branch: &str, path: &str, line: usize) -> Option<String> {
    blob_url(remote, branch, path, line)
}

/// Whether a pinned link points somewhere other than its branch link.
pub fn pinned_differs(pinned: &str, branch: &str) -> bool {
    pinned != branch
}

/// Check that `commit` is a hexadecimal object name of at least 7 characters.
pub fn validate_commit(commit: &str) -> Result<(), String> {
    if commit.len() < 7 {
        return Err("commit must be at least 7 hexadecimal characters".to_string());
    }
    if !commit.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err("commit must contain only hexadecimal characters".to_string());
    }
    Ok(())
}

/// Parse one whitespace-separated token as a remote.
fn parse_remote_token(token: &str) -> Option<String> {
    // `git remote -v` wraps the URL in the fetch/push marker; prose may quote it.
    let token = token.trim_matches(|ch: char| {
        matches!(ch, '"' | '\'' | '(' | ')' | '<' | '>' | ',' | ';')
    });
    if token.is_empty() {
        return None;
    }

    let (host, path) = if let Some((_scheme, rest)) = token.split_once("://") {
        let (authority, path) = rest.split_once('/')?;
        (host_from_authority(authority)?, path)
    } else if let Some((before_colon, path)) = token.split_once(':') {
        // scp syntax is `[user@]host:path`. A Windows drive such as `C:\src`
        // has no host dot and must not be mistaken for a remote.
        let host = before_colon
            .rsplit_once('@')
            .map(|(_, host)| host)
            .or_else(|| before_colon.contains('.').then_some(before_colon))?;
        (host, path)
    } else {
        let (host, path) = token.split_once('/')?;
        (host, path)
    };
    normalize_remote(host, path)
}

/// Strip user info and a port from a URL authority.
fn host_from_authority(authority: &str) -> Option<&str> {
    let host = authority.rsplit('@').next()?;
    let host = host.split(':').next()?;
    (!host.is_empty()).then_some(host)
}

/// Normalize a remote host and repository path, dropping the optional `.git`.
fn normalize_remote(host: &str, path: &str) -> Option<String> {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    // `www.` is presentation, not part of the provider identity.
    let host = host.strip_prefix("www.").unwrap_or(&host);
    if host.is_empty() || !host.contains('.') {
        return None;
    }

    // A query or fragment belongs to the URL, not to the repository path.
    let path = path
        .split(|ch| ch == '?' || ch == '#')
        .next()
        .unwrap_or(path)
        .trim_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    let parts: Vec<&str> = path.split('/').filter(|part| !part.is_empty()).collect();
    // A repository remote needs at least an owner and a repository name.
    if parts.len() < 2 {
        return None;
    }
    Some(format!("{host}/{}", parts.join("/")))
}

/// Recognized provider host and repository path.
fn provider(remote: &str) -> Option<(&'static str, String)> {
    let normalized = parse_remote(remote)?;
    let (host, path) = normalized.split_once('/')?;
    match host {
        "github.com" => Some(("github.com", path.to_string())),
        "gitlab.com" => Some(("gitlab.com", path.to_string())),
        _ => None,
    }
}

/// Provider blob URL for a revision, path and line.
fn blob_url(remote: &str, revision: &str, path: &str, line: usize) -> Option<String> {
    let (host, repo) = provider(remote)?;
    // GitLab keeps project pages under `/-/`; GitHub does not.
    let marker = if host == "gitlab.com" {
        "/-/blob/"
    } else {
        "/blob/"
    };
    let path = clean_path(path)?;
    Some(format!(
        "https://{host}/{repo}{marker}{revision}/{path}#L{line}"
    ))
}

/// Turn a platform path into the slash-separated path used in a URL.
fn clean_path(path: &str) -> Option<String> {
    let path = path.trim().replace('\\', "/");
    let path = path.trim_matches('/');
    if path.is_empty() {
        return None;
    }
    Some(path.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_an_https_remote() {
        assert_eq!(
            parse_remote("origin https://github.com/org/repo.git (fetch)").as_deref(),
            Some("github.com/org/repo")
        );
    }

    #[test]
    fn parses_an_scp_remote() {
        assert_eq!(
            parse_remote("git@github.com:org/repo.git").as_deref(),
            Some("github.com/org/repo")
        );
    }

    #[test]
    fn parses_no_remote() {
        assert_eq!(parse_remote("not a remote"), None);
        assert_eq!(parse_remote(""), None);
    }

    #[test]
    fn builds_provider_urls() {
        assert_eq!(
            provider_url("github.com/org/repo").as_deref(),
            Some("https://github.com/org/repo")
        );
        assert_eq!(
            provider_url("gitlab.com/org/repo").as_deref(),
            Some("https://gitlab.com/org/repo")
        );
        assert_eq!(provider_url("bitbucket.org/org/repo"), None);
    }

    #[test]
    fn pins_a_github_line() {
        assert_eq!(
            pinned_url("github.com/org/repo", "abc1234", "src/main.rs", 12).as_deref(),
            Some("https://github.com/org/repo/blob/abc1234/src/main.rs#L12")
        );
    }

    #[test]
    fn pins_a_gitlab_line() {
        assert_eq!(
            pinned_url("gitlab.com/org/repo", "abc1234", "src/main.rs", 12).as_deref(),
            Some("https://gitlab.com/org/repo/-/blob/abc1234/src/main.rs#L12")
        );
    }

    #[test]
    fn links_the_moving_branch() {
        assert_eq!(
            branch_url("github.com/org/repo", "main", "src/main.rs", 12).as_deref(),
            Some("https://github.com/org/repo/blob/main/src/main.rs#L12")
        );
    }

    #[test]
    fn pinned_differs_from_the_branch() {
        let pinned = pinned_url("github.com/org/repo", "abc1234", "src/main.rs", 12).unwrap();
        let branch = branch_url("github.com/org/repo", "main", "src/main.rs", 12).unwrap();
        assert!(pinned_differs(&pinned, &branch));
        assert!(!pinned_differs(&pinned, &pinned));
    }

    #[test]
    fn validates_commit_names() {
        assert!(validate_commit("abc1234").is_ok());
        assert!(validate_commit("0123456789abcdef0123456789abcdef01234567").is_ok());

        assert!(validate_commit("abc123").is_err());
        assert!(validate_commit("abc123g").is_err());
        assert!(validate_commit("main").is_err());
        assert!(validate_commit("").is_err());
    }
}
