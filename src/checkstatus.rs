//! Hosted review check status for a revision.
//!
//! A hosted review reports every check attached to a revision as one line:
//!
//! ```text
//! build pass https://ci.example.com/log/1
//! test fail
//! ```
//!
//! The name comes first, then the status, then an optional log URL. This
//! module parses those lines, surfaces the failing checks, resolves the
//! provider pipeline URL from the git remote, and links a check to its log.

/// One check attached to a hosted review revision.
///
/// `status` is always one of `pass`, `fail`, `pending` or `skipped`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    pub name: String,
    pub status: String,
    pub log_url: Option<String>,
}

/// Parse check lines, sorted by name.
///
/// Blank lines and lines without a status are ignored. The log URL is
/// optional because a check that never started has no log.
pub fn parse(text: &str) -> Vec<Check> {
    let mut checks: Vec<Check> = text.lines().filter_map(parse_line).collect();
    // The UI lists checks alphabetically regardless of the order the
    // provider printed them in.
    checks.sort_by(|left, right| left.name.cmp(&right.name));
    checks
}

/// The checks whose status is `fail`, sorted by name.
pub fn failing<'a>(checks: &'a [Check]) -> Vec<&'a Check> {
    let mut failed: Vec<&'a Check> = checks
        .iter()
        .filter(|check| check.status == "fail")
        .collect();
    failed.sort_by(|left, right| left.name.cmp(&right.name));
    failed
}

/// The provider page that hosts the pipelines for `remote`.
///
/// GitHub remotes map to the Actions page and GitLab remotes to the pipelines
/// page. Anything else yields an empty string: there is no provider page we
/// know how to build without an API call.
pub fn provider_url(remote: &str, check_name: &str) -> String {
    // The check name identifies the job inside the provider UI; the best link
    // we can build from a remote alone is the pipeline root.
    let _ = check_name;
    let Some((host, path)) = host_and_path(remote) else {
        return String::new();
    };
    let Some((owner, repo)) = owner_and_repo(path) else {
        return String::new();
    };
    match host.to_ascii_lowercase().as_str() {
        "github.com" | "www.github.com" => {
            format!("https://github.com/{owner}/{repo}/actions")
        }
        "gitlab.com" | "www.gitlab.com" => {
            format!("https://gitlab.com/{owner}/{repo}/-/pipelines")
        }
        // Unknown host: no provider page to link to.
        _ => String::new(),
    }
}

/// Link a check to its log, or say that no log exists.
pub fn link(check: &Check) -> String {
    check
        .log_url
        .clone()
        .unwrap_or_else(|| "no log available".to_string())
}

/// One-line overview, e.g. `3 check(s): 2 pass, 1 fail`.
///
/// Statuses with a zero count are omitted; the total always counts every
/// check, including any status the summary does not know about.
pub fn summary(checks: &[Check]) -> String {
    const ORDER: [&str; 4] = ["pass", "fail", "pending", "skipped"];
    let mut counts = [0usize; ORDER.len()];
    for check in checks {
        if let Some(index) = ORDER
            .iter()
            .position(|status| *status == check.status.as_str())
        {
            counts[index] += 1;
        }
    }
    let detail: Vec<String> = ORDER
        .iter()
        .zip(counts)
        .filter(|(_, count)| *count > 0)
        .map(|(status, count)| format!("{count} {status}"))
        .collect();
    if detail.is_empty() {
        format!("{} check(s)", checks.len())
    } else {
        format!("{} check(s): {}", checks.len(), detail.join(", "))
    }
}

/// One revision's hosted checks with the remote they came from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Review {
    pub revision: String,
    pub remote: String,
    pub checks: Vec<Check>,
}

impl Review {
    /// Parse checks for `revision` from `text`, keeping the remote.
    pub fn new(revision: &str, remote: &str, text: &str) -> Review {
        Review {
            revision: revision.trim().to_string(),
            remote: remote.trim().to_string(),
            checks: parse(text),
        }
    }

    /// The provider pipeline page for this remote, or "" when unknown.
    pub fn provider(&self) -> String {
        provider_url(&self.remote, "")
    }

    /// Checks with status fail, sorted.
    pub fn failing(&self) -> Vec<&Check> {
        failing(&self.checks)
    }

    /// The best URL for one check: its log, else the provider page, else None.
    pub fn check_url(&self, name: &str) -> Option<String> {
        let check = self.checks.iter().find(|check| check.name == name)?;
        check.log_url.clone().or_else(|| {
            let provider = self.provider();
            if provider.is_empty() {
                None
            } else {
                Some(provider)
            }
        })
    }

    /// Log URL of every check that has one, sorted by check name.
    pub fn log_links(&self) -> Vec<(String, String)> {
        self.checks
            .iter()
            .filter_map(|check| {
                check
                    .log_url
                    .clone()
                    .map(|url| (check.name.clone(), url))
            })
            .collect()
    }

    /// One-line header: revision, counts and the failing check names.
    pub fn summary(&self) -> String {
        let base = format!("{} - {}", self.revision, summary(&self.checks));
        let names: Vec<&str> = self
            .failing()
            .iter()
            .map(|check| check.name.as_str())
            .collect();
        if names.is_empty() {
            base
        } else {
            format!("{base} - failing: {}", names.join(", "))
        }
    }
}

/// Parse one check line: `name status [log_url]`.
fn parse_line(line: &str) -> Option<Check> {
    let mut parts = line.split_whitespace();
    let name = parts.next()?;
    // Comment lines are not checks even when they contain two words.
    if name.starts_with('#') {
        return None;
    }
    let status = parts.next()?;
    let log_url = parts.next().map(str::to_string);
    Some(Check {
        name: name.to_string(),
        status: normalize_status(status),
        log_url,
    })
}

/// Collapse provider spellings into `pass`, `fail`, `pending` or `skipped`.
fn normalize_status(raw: &str) -> String {
    // Hosted providers spell the same outcome differently; keep only the four
    // states the UI knows. Anything not final yet counts as pending.
    let status = match raw.to_ascii_lowercase().as_str() {
        "pass" | "passed" | "success" | "succeeded" | "ok" => "pass",
        "fail" | "failed" | "failure" | "error" | "errored" => "fail",
        "skip" | "skipped" | "neutral" | "cancelled" | "canceled" => "skipped",
        _ => "pending",
    };
    status.to_string()
}

/// Split a git remote into `(host, path)`.
///
/// Handles URL remotes (`https://`, `ssh://`, optional user info) and the
/// scp-like `git@host:path` form.
fn host_and_path(remote: &str) -> Option<(&str, &str)> {
    let remote = remote.trim().trim_end_matches('/');
    // scp-like git syntax: git@github.com:org/repo.git
    if let Some(rest) = remote.strip_prefix("git@") {
        return rest.split_once(':');
    }
    // URL syntax, with or without a scheme and user info.
    let rest = remote.split_once("://").map_or(remote, |(_, rest)| rest);
    let rest = rest.rsplit_once('@').map_or(rest, |(_, rest)| rest);
    rest.split_once('/')
}

/// Split a remote path into `(namespace, repo)`.
///
/// The namespace keeps GitLab subgroups (`group/sub/repo`); on GitHub it is
/// always the single owner segment.
fn owner_and_repo(path: &str) -> Option<(String, String)> {
    let path = path.trim_end_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    let segments: Vec<&str> = path.split('/').filter(|part| !part.is_empty()).collect();
    let (repo, namespace) = segments.split_last()?;
    if namespace.is_empty() {
        return None;
    }
    Some((namespace.join("/"), (*repo).to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_returns_two_checks_sorted_by_name() {
        let checks = parse("test fail\nbuild pass https://ci/log/1\n");
        assert_eq!(checks.len(), 2);
        assert_eq!(checks[0].name, "build");
        assert_eq!(checks[0].status, "pass");
        assert_eq!(checks[0].log_url.as_deref(), Some("https://ci/log/1"));
        assert_eq!(checks[1].name, "test");
        assert_eq!(checks[1].status, "fail");
        assert_eq!(checks[1].log_url, None);
    }

    #[test]
    fn parse_normalizes_status() {
        let checks = parse("a PASSED\nb failure\nc Running\nd skipped\ne queued");
        let statuses: Vec<&str> = checks.iter().map(|check| check.status.as_str()).collect();
        assert_eq!(statuses, ["pass", "fail", "pending", "skipped", "pending"]);
    }

    #[test]
    fn failing_lists_failures_sorted() {
        let checks = parse("zeta fail\nalpha pass\nbeta fail\n");
        let names: Vec<&str> = failing(&checks)
            .iter()
            .map(|check| check.name.as_str())
            .collect();
        assert_eq!(names, ["beta", "zeta"]);
    }

    #[test]
    fn provider_url_github() {
        assert_eq!(
            provider_url("git@github.com:org/repo.git", "build"),
            "https://github.com/org/repo/actions"
        );
        assert_eq!(
            provider_url("https://github.com/org/repo", "build"),
            "https://github.com/org/repo/actions"
        );
    }

    #[test]
    fn provider_url_gitlab() {
        assert_eq!(
            provider_url("https://gitlab.com/org/repo.git", "test"),
            "https://gitlab.com/org/repo/-/pipelines"
        );
    }

    #[test]
    fn provider_url_unknown_is_empty() {
        assert_eq!(provider_url("https://example.com/org/repo", "build"), "");
        assert_eq!(provider_url("not a remote", "build"), "");
    }

    #[test]
    fn link_uses_log_url_or_placeholder() {
        let with_log = Check {
            name: "build".to_string(),
            status: "fail".to_string(),
            log_url: Some("https://ci/log/1".to_string()),
        };
        let without_log = Check {
            name: "test".to_string(),
            status: "fail".to_string(),
            log_url: None,
        };
        assert_eq!(link(&with_log), "https://ci/log/1");
        assert_eq!(link(&without_log), "no log available");
    }

    #[test]
    fn summary_counts_by_status() {
        let checks = parse("build pass\ntest fail\nlint pass\n");
        assert_eq!(summary(&checks), "3 check(s): 2 pass, 1 fail");
    }

    #[test]
    fn empty_inputs_are_harmless() {
        assert!(parse("").is_empty());
        assert!(parse("\n  \n\t\n").is_empty());
        assert!(failing(&[]).is_empty());
        assert_eq!(summary(&[]), "0 check(s)");
        assert_eq!(provider_url("", "build"), "");
    }

    const REVIEW_TEXT: &str = "\
build pass https://ci.example.com/log/1
test fail
lint pending
docs skipped
";

    fn review() -> Review {
        Review::new("abc1234", "git@github.com:org/repo.git", REVIEW_TEXT)
    }

    #[test]
    fn review_keeps_revision_remote_and_checks() {
        let review = review();
        assert_eq!(review.revision, "abc1234");
        assert_eq!(review.remote, "git@github.com:org/repo.git");
        assert_eq!(review.checks.len(), 4);
    }

    #[test]
    fn review_provider_comes_from_the_remote() {
        assert_eq!(review().provider(), "https://github.com/org/repo/actions");
        let unknown = Review::new("abc", "https://example.com/org/repo", "");
        assert_eq!(unknown.provider(), "");
    }

    #[test]
    fn review_check_url_prefers_the_log_then_the_provider() {
        let review = review();
        assert_eq!(
            review.check_url("build").as_deref(),
            Some("https://ci.example.com/log/1")
        );
        // The failing check has no log: fall back to the provider page.
        assert_eq!(
            review.check_url("test").as_deref(),
            Some("https://github.com/org/repo/actions")
        );
        assert_eq!(review.check_url("missing"), None);
    }

    #[test]
    fn review_check_url_none_without_provider_or_log() {
        let mut review = Review::new("abc", "https://example.com/org/repo", "test fail\n");
        assert_eq!(review.check_url("test"), None);
        review.remote = "git@github.com:org/repo.git".to_string();
        assert_eq!(
            review.check_url("test").as_deref(),
            Some("https://github.com/org/repo/actions")
        );
    }

    #[test]
    fn review_log_links_only_lists_checks_with_urls() {
        assert_eq!(
            review().log_links(),
            vec![(
                "build".to_string(),
                "https://ci.example.com/log/1".to_string()
            )]
        );
    }

    #[test]
    fn review_summary_names_failures() {
        assert_eq!(
            review().summary(),
            "abc1234 - 4 check(s): 1 pass, 1 fail, 1 pending, 1 skipped - failing: test"
        );
        let clean = Review::new("abc", "", "build pass\n");
        assert_eq!(clean.summary(), "abc - 1 check(s): 1 pass");
    }

    #[test]
    fn review_empty_is_harmless() {
        let empty = Review::new("", "", "");
        assert!(empty.checks.is_empty());
        assert!(empty.failing().is_empty());
        assert!(empty.log_links().is_empty());
        assert_eq!(empty.check_url("x"), None);
        assert_eq!(empty.summary(), " - 0 check(s)");
    }
}
