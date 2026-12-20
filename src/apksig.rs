//! APK signature verification output.
//!
//! `apksigner verify --verbose` prints one `Verified using vN scheme ...`
//! line per signature scheme and, for a tampered archive, a `DOES NOT VERIFY`
//! banner with `ERROR:` details. This module turns that text into per-scheme
//! verdicts so a signed fixture can be checked and a modified signed APK
//! reported as invalid. It is plain string work, so no Android SDK is needed
//! in tests.

/// One signature scheme verdict from `apksigner verify --verbose`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifyResult {
    /// Scheme token as printed by apksigner: `v1`, `v2`, `v3`, ...
    pub scheme: String,
    /// Whether apksigner verified this scheme.
    pub valid: bool,
    /// Parenthesized scheme description, for example `JAR signing`.
    pub detail: String,
}

/// Prefix of every measured scheme line.
const VERIFIED_USING: &str = "Verified using ";

/// Parse the `Verified using ...` lines, sorted by scheme token.
///
/// Lines without a scheme token or without a trailing `true`/`false` verdict
/// are ignored: they are prose, not measurements.
pub fn parse_apksigner(text: &str) -> Vec<VerifyResult> {
    let mut results = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        let Some(rest) = line.strip_prefix(VERIFIED_USING) else {
            continue;
        };
        let Some(scheme) = rest.split_whitespace().next() else {
            continue;
        };
        if !is_scheme_token(scheme) {
            continue;
        }
        let Some(valid) = verdict(line) else {
            continue;
        };
        results.push(VerifyResult {
            scheme: scheme.to_string(),
            valid,
            detail: detail_for(rest, line),
        });
    }
    // Why: apksigner's line order is an implementation detail, while callers
    // compare fixtures by scheme; sorting makes the parsed list deterministic.
    results.sort_by(|a, b| a.scheme.cmp(&b.scheme));
    results
}

/// Is `token` a scheme name such as `v1`, `v2` or `v3.1`?
fn is_scheme_token(token: &str) -> bool {
    let Some(rest) = token.strip_prefix('v') else {
        return false;
    };
    !rest.is_empty()
        && rest
            .split('.')
            .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
}

/// Read the boolean after the last colon on a scheme line.
fn verdict(line: &str) -> Option<bool> {
    let (_, value) = line.rsplit_once(':')?;
    match value.split_whitespace().next()? {
        value if value.eq_ignore_ascii_case("true") => Some(true),
        value if value.eq_ignore_ascii_case("false") => Some(false),
        _ => None,
    }
}

/// Extract the parenthesized description, falling back to the whole line.
fn detail_for(rest: &str, line: &str) -> String {
    if let Some(open) = rest.find('(') {
        if let Some(close) = rest[open + 1..].find(')') {
            return rest[open + 1..open + 1 + close].trim().to_string();
        }
    }
    line.to_string()
}

/// Overall verdict and the scheme names that were measured.
///
/// Valid means at least one reported scheme verified and apksigner printed no
/// fatal error. A scheme line with `false` only means the APK was not signed
/// with that scheme: a v2-only APK prints `v1 ... false` and still verifies,
/// so requiring every printed scheme to be true would reject valid APKs.
pub fn parse(text: &str) -> (bool, Vec<String>) {
    let results = parse_apksigner(text);
    let schemes = results.iter().map(|r| r.scheme.clone()).collect();
    let any_verified = results.iter().any(|r| r.valid);
    let valid = any_verified && !modified_file(text);
    (valid, schemes)
}

/// Does the output report a modified or unsigned archive?
///
/// `apksigner` prints `DOES NOT VERIFY` for a changed signed file and
/// `ERROR:` for the concrete cause, so either marker is fatal.
pub fn modified_file(text: &str) -> bool {
    text.contains("DOES NOT VERIFY") || text.contains("ERROR:")
}

/// The `ERROR:` reasons apksigner printed, each with its continuation lines.
///
/// apksigner wraps a long reason over several lines, so everything after an
/// `ERROR:` line is joined until the next marker or blank line. Empty when the
/// output is clean.
pub fn errors(text: &str) -> Vec<String> {
    let mut errors: Vec<String> = Vec::new();
    let mut collecting = false;
    for line in text.lines().map(str::trim) {
        if let Some(rest) = line.strip_prefix("ERROR:") {
            errors.push(rest.trim().to_string());
            collecting = true;
        } else if collecting && !line.is_empty() && !starts_new_block(line) {
            if let Some(last) = errors.last_mut() {
                last.push(' ');
                last.push_str(line);
            }
        } else if !line.is_empty() {
            collecting = false;
        }
    }
    errors
}

/// Does this line begin a new apksigner block rather than continue an error?
fn starts_new_block(line: &str) -> bool {
    line.starts_with("DOES NOT VERIFY")
        || line.starts_with("Verified")
        || line.starts_with("Verifies")
        || line.starts_with("Number of")
        || line.starts_with("WARNING")
        || line.starts_with("ERROR:")
}

/// One-line summary: per-scheme booleans, or the fatal verdict.
pub fn summary(text: &str) -> String {
    if modified_file(text) {
        let reasons = errors(text);
        return if reasons.is_empty() {
            "invalid: DOES NOT VERIFY".to_string()
        } else {
            format!("invalid: {}", reasons.join("; "))
        };
    }
    let results = parse_apksigner(text);
    if results.is_empty() {
        return "invalid: no signature schemes".to_string();
    }
    results
        .iter()
        .map(|r| format!("{}: {}", r.scheme, r.valid))
        .collect::<Vec<_>>()
        .join(", ")
}

/// The command that produces the text this module parses.
///
/// The path is quoted because Windows APK paths commonly contain spaces.
pub fn command(apk: &str) -> String {
    format!("apksigner verify --verbose \"{apk}\"")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two verified schemes, deliberately printed newest first.
    const SIGNED: &str = "\
Verified using v2 scheme (APK Signature Scheme v2): true
Verified using v1 scheme (JAR signing): true
";

    /// What apksigner prints after the signed APK was modified.
    const MODIFIED: &str = "\
DOES NOT VERIFY
ERROR: APK Signature Scheme v2 signer #1 block digest mismatch
";

    #[test]
    fn parse_two_schemes_sorted() {
        let results = parse_apksigner(SIGNED);

        let schemes: Vec<&str> = results.iter().map(|r| r.scheme.as_str()).collect();
        assert_eq!(schemes, ["v1", "v2"]);
        assert!(results.iter().all(|r| r.valid));
        assert_eq!(results[0].detail, "JAR signing");
        assert_eq!(results[1].detail, "APK Signature Scheme v2");
    }

    #[test]
    fn parse_v3_false() {
        let results =
            parse_apksigner("Verified using v3 scheme (APK Signature Scheme v3): false\n");

        assert_eq!(results.len(), 1);
        assert_eq!(results[0].scheme, "v3");
        assert!(!results[0].valid);
        assert_eq!(results[0].detail, "APK Signature Scheme v3");
    }

    #[test]
    fn parse_tuple_needs_one_verified_scheme() {
        assert_eq!(
            parse(SIGNED),
            (true, vec!["v1".to_string(), "v2".to_string()])
        );

        // A v2-only APK prints false for the schemes it does not use.
        let v2_only = "\
Verifies
Verified using v1 scheme (JAR signing): false
Verified using v2 scheme (APK Signature Scheme v2): true
";
        assert_eq!(parse(v2_only).0, true);

        let (valid, schemes) = parse("Verified using v3 scheme (APK Signature Scheme v3): false\n");
        assert!(!valid);
        assert_eq!(schemes, ["v3"]);

        assert!(!parse(MODIFIED).0);
    }

    #[test]
    fn modified_file_detects_banner_and_errors() {
        assert!(modified_file(MODIFIED));
        assert!(modified_file("ERROR: digest mismatch"));
        assert!(!modified_file(SIGNED));
        assert!(!modified_file(""));
    }

    #[test]
    fn summary_lists_valid_schemes() {
        assert_eq!(summary(SIGNED), "v1: true, v2: true");
    }

    #[test]
    fn summary_reports_invalid() {
        assert_eq!(
            summary(MODIFIED),
            "invalid: APK Signature Scheme v2 signer #1 block digest mismatch"
        );
        // A bare banner has no reason to quote.
        assert_eq!(summary("DOES NOT VERIFY\n"), "invalid: DOES NOT VERIFY");
    }

    #[test]
    fn errors_collect_the_error_block() {
        let text = "\
DOES NOT VERIFY
ERROR: APK Signature Scheme v2 signer #1: APK integrity check failed. Expected:
<aa>, actual:
<bb>
";
        assert_eq!(
            errors(text),
            vec![
                "APK Signature Scheme v2 signer #1: APK integrity check failed. Expected: <aa>, actual: <bb>"
                    .to_string()
            ]
        );
        assert!(errors(SIGNED).is_empty());
        assert!(errors("").is_empty());
    }

    #[test]
    fn command_invokes_apksigner_verbose() {
        assert_eq!(
            command("app-release.apk"),
            "apksigner verify --verbose \"app-release.apk\""
        );
        assert_eq!(
            command("C:\\build dir\\app release.apk"),
            "apksigner verify --verbose \"C:\\build dir\\app release.apk\""
        );
    }

    #[test]
    fn empty_text_verifies_nothing() {
        assert!(parse_apksigner("").is_empty());
        assert_eq!(parse(""), (false, Vec::new()));
        assert!(!modified_file(""));
        assert_eq!(summary(""), "invalid: no signature schemes");
    }
}
