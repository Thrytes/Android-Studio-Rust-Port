//! Native `gitleaks`: offline secret and credential scanner.

use std::path::Path;

use crate::util::{self, Finding, Severity, ToolArgs, ToolReport};

fn is_scannable(path: &Path) -> bool {
    let ext = util::ext_lower(path);
    !matches!(
        ext.as_str(),
        "png"
            | "jpg"
            | "jpeg"
            | "gif"
            | "webp"
            | "ico"
            | "pdf"
            | "zip"
            | "gz"
            | "tar"
            | "exe"
            | "dll"
            | "so"
            | "dylib"
            | "rlib"
            | "wasm"
            | "lock"
    )
}

fn mask_secret(s: &str) -> String {
    if s.len() <= 8 {
        "***".to_string()
    } else {
        format!("{}...{}", &s[..4], &s[s.len() - 4..])
    }
}

fn is_alnum_underscore(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'-'
}

fn find_prefixed_token(line: &str, prefix: &str, min_tail: usize, hex_or_upper: bool) -> Option<String> {
    let mut from = 0usize;
    while let Some(rel) = line[from..].find(prefix) {
        let start = from + rel;
        let before_ok = start == 0 || !is_alnum_underscore(line.as_bytes()[start - 1]);
        let tail_start = start + prefix.len();
        let bytes = line.as_bytes();
        let mut end = tail_start;
        while end < bytes.len() {
            let b = bytes[end];
            let ok = if hex_or_upper {
                b.is_ascii_uppercase() || b.is_ascii_digit()
            } else {
                b.is_ascii_alphanumeric() || b == b'_' || b == b'-'
            };
            if !ok {
                break;
            }
            end += 1;
        }
        if before_ok && end - tail_start >= min_tail {
            return Some(line[start..end].to_string());
        }
        from = tail_start;
    }
    None
}

fn scan_line(line: &str) -> Vec<(&'static str, String)> {
    let mut hits = Vec::new();
    if line.contains("gitleaks:allow") {
        return hits;
    }
    if line.contains("-----BEGIN") && line.contains("PRIVATE KEY-----") {
        hits.push(("private-key", "PEM private key header".to_string()));
    }
    if let Some(tok) = find_prefixed_token(line, "AKIA", 16, true) {
        hits.push(("aws-access-token", format!("detected AWS key {}", mask_secret(&tok))));
    }
    if let Some(tok) = find_prefixed_token(line, "ASIA", 16, true) {
        hits.push(("aws-session-token", format!("detected AWS temp key {}", mask_secret(&tok))));
    }
    if let Some(tok) = find_prefixed_token(line, "ghp_", 20, false) {
        hits.push(("github-pat", format!("detected GitHub PAT {}", mask_secret(&tok))));
    }
    if let Some(tok) = find_prefixed_token(line, "github_pat_", 20, false) {
        hits.push(("github-fine-grained-pat", format!("detected GitHub token {}", mask_secret(&tok))));
    }
    if let Some(tok) = find_prefixed_token(line, "xoxb-", 20, false)
        .or_else(|| find_prefixed_token(line, "xoxp-", 20, false))
    {
        hits.push(("slack-access-token", format!("detected Slack token {}", mask_secret(&tok))));
    }
    if let Some(tok) = find_prefixed_token(line, "sk_live_", 16, false) {
        hits.push(("stripe-access-token", format!("detected Stripe live key {}", mask_secret(&tok))));
    }
    if let Some(tok) = find_prefixed_token(line, "AIza", 30, false) {
        hits.push(("gcp-api-key", format!("detected Google API key {}", mask_secret(&tok))));
    }
    hits
}

pub fn run(args: &ToolArgs) -> Result<ToolReport, String> {
    let root = args.root();
    let mut report = ToolReport::new("gitleaks", 1);

    for path in util::collect_files(&args.paths, is_scannable) {
        let Some(content) = util::read_text_file(&path)? else {
            continue;
        };
        report.files_scanned += 1;
        let rel = util::display_rel(&path, root);
        for (idx, line) in content.lines().enumerate() {
            for (rule, message) in scan_line(line) {
                report.findings.push(Finding::new(
                    "gitleaks",
                    rule,
                    Severity::Error,
                    &rel,
                    idx + 1,
                    1,
                    message,
                ));
            }
        }
    }
    report.sort_findings();
    Ok(report)
}

/// Native `trufflehog` (filesystem secret detector extending `gitleaks` patterns).
pub fn run_trufflehog(args: &ToolArgs) -> Result<ToolReport, String> {
    let root = args.root();
    let mut report = ToolReport::new("trufflehog", 1);

    for path in util::collect_files(&args.paths, is_scannable) {
        let Some(content) = util::read_text_file(&path)? else {
            continue;
        };
        report.files_scanned += 1;
        let rel = util::display_rel(&path, root);
        for (idx, line) in content.lines().enumerate() {
            for (rule, message) in scan_line(line) {
                report.findings.push(Finding::new(
                    "trufflehog",
                    rule,
                    Severity::Error,
                    &rel,
                    idx + 1,
                    1,
                    message,
                ));
            }
            if !line.contains("gitleaks:allow") && !line.contains("trufflehog:ignore") {
                if let Some(tok) = find_prefixed_token(line, "sk-", 32, false) {
                    report.findings.push(Finding::new(
                        "trufflehog",
                        "api-secret-key",
                        Severity::Error,
                        &rel,
                        idx + 1,
                        1,
                        format!("detected API secret key {}", mask_secret(&tok)),
                    ));
                }
                if let Some(pos) = line.find("://") {
                    let after = &line[pos + 3..];
                    if let Some(at) = after.find('@') {
                        let creds = &after[..at];
                        if creds.contains(':')
                            && !creds.contains(' ')
                            && !creds.contains('$')
                            && !creds.contains('{')
                            && !creds.contains("user:pass")
                        {
                            report.findings.push(Finding::new(
                                "trufflehog",
                                "uri-credentials",
                                Severity::Warning,
                                &rel,
                                idx + 1,
                                1,
                                "detected embedded credentials in URI",
                            ));
                        }
                    }
                }
            }
        }
    }
    report.sort_findings();
    Ok(report)
}
