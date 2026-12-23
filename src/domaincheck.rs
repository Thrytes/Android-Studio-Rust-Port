//! Domain association check (RS-380).
//!
//! Mirrors the App Links Assistant's "check association" action: read the
//! verification state that `adb shell pm get-app-links <pkg>` reports for the
//! domains an app claims, and compare a fetched `assetlinks.json` against the
//! package and signing certificate the app expects.
//!
//! Everything is `std` only so the module compiles and tests on its own:
//! `rustc --edition 2021 --test src/domaincheck.rs`.

use std::collections::BTreeMap;

/// One domain's association state on the device or in a fetched document.
///
/// `status` is always one of `verified`, `missing`, `unreachable` or
/// `mismatch`; `details` keeps the raw evidence (`adb` state token or the
/// reason the document did not match) so a report can explain the verdict.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssociationCheck {
    pub domain: String,
    pub status: String,
    pub details: String,
}

/// Parse `pm get-app-links` output into one check per domain.
///
/// Lines look like `  example.com: verified` or `  other.com: 1024`. Header
/// lines (`Signatures: [...]`, the package name, per-user sections) have no
/// dot in the left-hand side or no state after the colon, so they are skipped.
/// The result is sorted by domain because `adb` prints them in an arbitrary
/// order.
pub fn parse_output(text: &str) -> Vec<AssociationCheck> {
    // A domain can repeat across user profiles; the strongest state wins so a
    // stale profile cannot hide a verified association. BTreeMap also gives
    // the required domain ordering for free.
    let mut best: BTreeMap<String, AssociationCheck> = BTreeMap::new();
    for line in text.lines() {
        let Some((domain, state)) = line.trim().split_once(':') else {
            continue;
        };
        let domain = domain.trim();
        let state = state.trim();
        if state.is_empty() || !domain.contains('.') {
            continue;
        }
        // A state may carry a trailing note; the first token is the state.
        let token = state.split_whitespace().next().unwrap_or(state);
        let check = AssociationCheck {
            domain: domain.trim_end_matches('.').to_lowercase(),
            status: status_for_state(token).to_string(),
            details: format!("device state: {token}"),
        };
        match best.get(&check.domain) {
            Some(existing) if rank(&existing.status) >= rank(&check.status) => {}
            _ => {
                best.insert(check.domain.clone(), check);
            }
        }
    }
    best.into_values().collect()
}

/// Map one `adb` state token to a check status.
///
/// Older platform releases print a numeric code instead of a name; the three
/// codes the App Links Assistant documents are mapped explicitly. Anything
/// unrecognised counts as not verified, which is the safe answer for a link
/// that would not open.
fn status_for_state(state: &str) -> &'static str {
    match state {
        "1024" => "verified",
        "512" => "missing",  // unverified
        "256" => "mismatch", // package or certificate differs
        _ => match state.to_ascii_lowercase().as_str() {
            "verified" => "verified",
            "unreachable" => "unreachable",
            "mismatch" => "mismatch",
            _ => "missing",
        },
    }
}

/// Precedence used when the same domain is reported more than once.
fn rank(status: &str) -> u8 {
    match status {
        "verified" => 3,
        "mismatch" => 2,
        "unreachable" => 1,
        _ => 0,
    }
}

/// Compare a domain's `assetlinks.json` with the expected app identity.
///
/// `assetlinks` is `None` when the document could not be fetched, which is a
/// missing association rather than a mismatch: nothing was disproved. When a
/// document is present, both the package name and the certificate fingerprint
/// must appear; empty expectations can never match.
pub fn check(
    domain: &str,
    assetlinks: Option<&str>,
    package: &str,
    fingerprint: &str,
) -> AssociationCheck {
    let domain = domain.trim().trim_end_matches('.').to_lowercase();
    let (status, details) = match assetlinks {
        None => ("missing", "assetlinks.json not fetched".to_string()),
        Some(json) => {
            let package_missing = package.is_empty() || !json.contains(package);
            let fingerprint_missing = fingerprint.is_empty() || !json.contains(fingerprint);
            match (package_missing, fingerprint_missing) {
                (false, false) => (
                    "verified",
                    "package and certificate fingerprint listed".to_string(),
                ),
                (true, false) => ("mismatch", format!("package {package} not listed")),
                (false, true) => ("mismatch", format!("fingerprint {fingerprint} not listed")),
                (true, true) => (
                    "mismatch",
                    format!("package {package} and fingerprint {fingerprint} not listed"),
                ),
            }
        }
    };
    AssociationCheck {
        domain,
        status: status.to_string(),
        details,
    }
}

/// Human label for a [`AssociationCheck::status`] value.
pub fn status_label(status: &str) -> &'static str {
    match status {
        "verified" => "Verified",
        "missing" => "Not verified",
        "unreachable" => "Unreachable",
        "mismatch" => "Mismatch",
        _ => "Unknown",
    }
}

/// Extract the lowercased host from a URL.
///
/// A bare host is accepted too, because developers paste domains without a
/// scheme. User info, a port and a trailing root dot are dropped; the result
/// must look like a domain (at least two non-empty labels) or `None` is
/// returned so arbitrary text is not mistaken for a host.
pub fn domain_from_url(url: &str) -> Option<String> {
    let url = url.trim();
    let rest = match url.split_once("://") {
        Some((scheme, rest)) if !scheme.is_empty() => rest,
        Some(_) => return None,
        None => url,
    };
    // The authority ends at the first path, query or fragment delimiter.
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = authority.rsplit('@').next().unwrap_or(authority);
    // A colon after the host is a port; IPv6 literals are not domain names.
    let host = host.split(':').next().unwrap_or(host);
    let host = host.trim().trim_end_matches('.');
    if host.is_empty()
        || !host.contains('.')
        || host.chars().any(char::is_whitespace)
        || host.split('.').any(str::is_empty)
    {
        return None;
    }
    Some(host.to_lowercase())
}

/// One-line overview, e.g. `3 domain(s): 1 verified, 1 missing, 1 mismatch`.
///
/// Only non-zero states are listed, in a fixed order, so the line is stable
/// regardless of the input order.
pub fn summary(checks: &[AssociationCheck]) -> String {
    if checks.is_empty() {
        return "0 domain(s)".to_string();
    }
    let mut parts = Vec::new();
    for status in ["verified", "missing", "unreachable", "mismatch"] {
        let count = checks.iter().filter(|check| check.status == status).count();
        if count > 0 {
            parts.push(format!("{count} {status}"));
        }
    }
    format!("{} domain(s): {}", checks.len(), parts.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ASSETLINKS: &str = concat!(
        "[{\"relation\":[\"delegate_permission/common.handle_all_urls\"],",
        "\"target\":{\"namespace\":\"android_app\",",
        "\"package_name\":\"com.example.app\",",
        "\"sha256_cert_fingerprints\":[\"AA:BB:CC\"]}}]"
    );

    fn statuses(checks: &[AssociationCheck]) -> Vec<&str> {
        checks.iter().map(|check| check.status.as_str()).collect()
    }

    #[test]
    fn parses_verified_and_code_lines() {
        let text = "  example.com: verified\n  other.com: 1024\n";
        let checks = parse_output(text);
        assert_eq!(checks.len(), 2);
        assert_eq!(checks[0].domain, "example.com");
        assert_eq!(checks[0].status, "verified");
        assert_eq!(checks[1].domain, "other.com");
        assert_eq!(checks[1].status, "verified");
    }

    #[test]
    fn parses_unverified_and_mismatch_codes() {
        let text = "  a.com: 512\n  b.com: 256\n  c.com: unreachable\n";
        assert_eq!(
            statuses(&parse_output(text)),
            vec!["missing", "mismatch", "unreachable"]
        );
    }

    #[test]
    fn parse_output_is_sorted_by_domain() {
        let text = "  z.com: verified\n  m.com: 512\n  a.com: 256\n";
        let checks = parse_output(text);
        let domains: Vec<&str> = checks.iter().map(|check| check.domain.as_str()).collect();
        assert_eq!(domains, vec!["a.com", "m.com", "z.com"]);
    }

    #[test]
    fn parse_output_skips_headers() {
        let text = "com.example.app:\n  Signatures: [AA:BB]\n  User 0:\n  example.com: verified\n";
        let checks = parse_output(text);
        assert_eq!(checks.len(), 1);
        assert_eq!(checks[0].domain, "example.com");
    }

    #[test]
    fn check_verified_when_package_and_fingerprint_match() {
        let check = check(
            "example.com",
            Some(ASSETLINKS),
            "com.example.app",
            "AA:BB:CC",
        );
        assert_eq!(check.domain, "example.com");
        assert_eq!(check.status, "verified");
    }

    #[test]
    fn check_missing_without_document() {
        let check = check("example.com", None, "com.example.app", "AA:BB:CC");
        assert_eq!(check.status, "missing");
    }

    #[test]
    fn check_mismatch_on_wrong_package_or_fingerprint() {
        let wrong_package = check("example.com", Some(ASSETLINKS), "com.other.app", "AA:BB:CC");
        assert_eq!(wrong_package.status, "mismatch");
        let wrong_fingerprint = check(
            "example.com",
            Some(ASSETLINKS),
            "com.example.app",
            "DD:EE:FF",
        );
        assert_eq!(wrong_fingerprint.status, "mismatch");
        // Empty expectations must not match everything.
        let empty = check("example.com", Some(ASSETLINKS), "", "");
        assert_eq!(empty.status, "mismatch");
    }

    #[test]
    fn status_labels_cover_every_state() {
        assert_eq!(status_label("verified"), "Verified");
        assert_eq!(status_label("missing"), "Not verified");
        assert_eq!(status_label("unreachable"), "Unreachable");
        assert_eq!(status_label("mismatch"), "Mismatch");
        assert_eq!(status_label("something-else"), "Unknown");
    }

    #[test]
    fn domain_from_url_lowercases_host() {
        assert_eq!(
            domain_from_url("https://Example.COM:8443/open?q=1"),
            Some("example.com".to_string())
        );
        assert_eq!(
            domain_from_url("http://user@Sub.Example.com/path"),
            Some("sub.example.com".to_string())
        );
        assert_eq!(
            domain_from_url("example.com/"),
            Some("example.com".to_string())
        );
    }

    #[test]
    fn domain_from_url_rejects_invalid_input() {
        assert_eq!(domain_from_url(""), None);
        assert_eq!(domain_from_url("https://"), None);
        assert_eq!(domain_from_url("not a url"), None);
        assert_eq!(domain_from_url("example"), None);
        assert_eq!(domain_from_url("://example.com"), None);
    }

    #[test]
    fn summary_counts_each_status() {
        let checks = vec![
            AssociationCheck {
                domain: "a.com".to_string(),
                status: "verified".to_string(),
                details: String::new(),
            },
            AssociationCheck {
                domain: "b.com".to_string(),
                status: "missing".to_string(),
                details: String::new(),
            },
            AssociationCheck {
                domain: "c.com".to_string(),
                status: "mismatch".to_string(),
                details: String::new(),
            },
        ];
        assert_eq!(
            summary(&checks),
            "3 domain(s): 1 verified, 1 missing, 1 mismatch"
        );
        assert_eq!(summary(&[]), "0 domain(s)");
    }

    #[test]
    fn empty_text_has_no_checks() {
        assert!(parse_output("").is_empty());
        assert!(parse_output("\n\n").is_empty());
    }
}
