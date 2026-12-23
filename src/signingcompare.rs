//! Compare APK signing identities across releases (RS-719).
//!
//! A release report is a list of `release=<name> sha256=<digest>` lines, while
//! `apksigner verify --print-certs` names the signer of the current build. This
//! module reads both, canonicalizes the digest, and answers which releases were
//! signed by the same certificate.
//!
//! Everything is `std` only so the module compiles and tests on its own:
//! `rustc --edition 2021 --test src/signingcompare.rs`.

/// One release and the SHA-256 fingerprint of the certificate that signed it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Certificate {
    /// Release label from the report, for example `1.0`.
    pub release: String,
    /// SHA-256 digest as reported; compare with [`normalize`] or [`matches`].
    pub sha256: String,
}

/// Canonicalize a hex digest: lowercase, no colons, no whitespace.
///
/// apksigner prints `AB:CD:...`, while pasted fingerprints arrive with spaces
/// or no separators at all; comparison must not depend on layout.
pub fn normalize(hex: &str) -> String {
    hex.chars()
        .filter(|c| *c != ':' && !c.is_whitespace())
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

/// Parse `release=<name> sha256=<digest>` lines, sorted by release.
///
/// A line is kept only when it carries both fields. Other tokens are ignored
/// so a report can grow extra columns without breaking this reader.
pub fn parse(text: &str) -> Vec<Certificate> {
    let mut certificates = Vec::new();
    for line in text.lines() {
        let mut release = None;
        let mut sha256 = None;
        for field in line.split_whitespace() {
            if let Some(value) = field.strip_prefix("release=") {
                release = Some(value);
            } else if let Some(value) = field.strip_prefix("sha256=") {
                sha256 = Some(value);
            }
        }
        // Why: a release without a signer cannot answer the parity question,
        // and an empty digest would match every other empty digest.
        let (Some(release), Some(sha256)) = (release, sha256) else {
            continue;
        };
        if release.is_empty() || sha256.is_empty() {
            continue;
        }
        certificates.push(Certificate {
            release: release.to_string(),
            sha256: sha256.to_string(),
        });
    }
    // Why: the report's line order is not meaningful, while callers display
    // releases in order; sorting here makes every later result deterministic.
    certificates.sort_by(|a, b| a.release.cmp(&b.release));
    certificates
}

/// Do two certificates carry the same signing identity?
///
/// Formatting differences (case, colons, spaces) are ignored: the digest is
/// the identity, not the way a tool happened to print it.
pub fn matches(a: &Certificate, b: &Certificate) -> bool {
    normalize(&a.sha256) == normalize(&b.sha256)
}

/// Per release, whether it matches `other`, sorted by release.
pub fn compare(certs: &[Certificate], other: &Certificate) -> Vec<(String, bool)> {
    let mut rows: Vec<(String, bool)> = certs
        .iter()
        .map(|cert| (cert.release.clone(), matches(cert, other)))
        .collect();
    rows.sort_by(|a, b| a.0.cmp(&b.0));
    rows
}

/// One-line tally: `2 of 3 release(s) match`.
pub fn summary(certs: &[Certificate], other: &Certificate) -> String {
    let matching = certs.iter().filter(|cert| matches(cert, other)).count();
    format!("{matching} of {} release(s) match", certs.len())
}

/// Read the signer digest from `apksigner verify --print-certs` output.
///
/// The current build has no release label in that output, so it is reported as
/// `current`. `None` means no non-empty `SHA-256 digest:` line was found.
pub fn parse_apksigner(text: &str) -> Option<Certificate> {
    for line in text.lines() {
        let Some((_, value)) = line.split_once("SHA-256 digest:") else {
            continue;
        };
        let sha256 = value.trim();
        if sha256.is_empty() {
            continue;
        }
        return Some(Certificate {
            release: "current".to_string(),
            sha256: sha256.to_string(),
        });
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cert(release: &str, sha256: &str) -> Certificate {
        Certificate {
            release: release.to_string(),
            sha256: sha256.to_string(),
        }
    }

    #[test]
    fn parses_two_releases_sorted() {
        let certs = parse("release=2.0 sha256=BB:BB\nrelease=1.0 sha256=AA:AA\n");

        assert_eq!(certs, [cert("1.0", "AA:AA"), cert("2.0", "BB:BB")]);
    }

    #[test]
    fn normalizes_case_separators_and_whitespace() {
        assert_eq!(normalize("AB:CD: EF\t01"), "abcdef01");
        assert_eq!(normalize("ab12 cd34"), "ab12cd34");
        assert_eq!(normalize(""), "");
    }

    #[test]
    fn matches_ignores_digest_layout() {
        let signed = cert("1.0", "AB:CD:EF");
        let pasted = cert("2.0", "abcdef");
        let other = cert("2.0", "abcedf");

        assert!(matches(&signed, &pasted));
        assert!(!matches(&signed, &other));
    }

    #[test]
    fn compares_each_release_sorted() {
        let certs = [cert("2.0", "BB"), cert("1.0", "AA")];
        let other = cert("current", "aa");

        assert_eq!(
            compare(&certs, &other),
            [("1.0".to_string(), true), ("2.0".to_string(), false)]
        );
    }

    #[test]
    fn summarizes_matching_releases() {
        let certs = [cert("1.0", "AA"), cert("2.0", "BB"), cert("3.0", "aa")];

        assert_eq!(
            summary(&certs, &cert("current", "AA")),
            "2 of 3 release(s) match"
        );
    }

    #[test]
    fn parses_apksigner_digest() {
        let text = "\
Signer #1 certificate DN: CN=Android Debug
Signer #1 certificate SHA-256 digest: AB:CD:EF
Signer #1 certificate SHA-1 digest: 12:34:56
";
        let current = parse_apksigner(text).expect("SHA-256 digest");

        assert_eq!(current.release, "current");
        assert_eq!(current.sha256, "AB:CD:EF");
    }

    #[test]
    fn apksigner_without_sha256_is_none() {
        assert_eq!(parse_apksigner(""), None);
        assert_eq!(
            parse_apksigner("Signer #1 certificate SHA-1 digest: 12:34:56\n"),
            None
        );
        assert_eq!(parse_apksigner("SHA-256 digest:   \n"), None);
    }

    #[test]
    fn empty_input_has_no_certificates() {
        assert!(parse("").is_empty());
        assert_eq!(compare(&[], &cert("current", "AA")), []);
        assert_eq!(
            summary(&[], &cert("current", "AA")),
            "0 of 0 release(s) match"
        );
        assert_eq!(parse_apksigner(""), None);
    }
}
