//! Signing certificate fingerprints (RS-711).
//!
//! `apksigner verify --print-certs` prints one SHA-256 and SHA-1 digest per
//! signer, and `keytool -list -v` prints the same pair for a keystore entry.
//! This module reads both formats, canonicalizes the hex, and compares a
//! signer against a fixture certificate so a wrong signing key is caught
//! before an APK is uploaded.
//!
//! Everything is `std` only so the module compiles and tests on its own:
//! `rustc --edition 2021 --test src/certfingerprint.rs`.

/// One certificate's digests, normalized to lowercase hex without separators.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Fingerprint {
    /// SHA-256 digest: the identity Android and Play compare.
    pub sha256: String,
    /// SHA-1 digest: printed for legacy tooling, informational here.
    pub sha1: String,
}

/// Prefix that starts every measured signer line.
const SIGNER: &str = "Signer #";

/// Canonicalize a hex digest: lowercase, no colons, no whitespace.
///
/// apksigner and keytool print `AB:CD:...`, while pasted fingerprints arrive
/// with spaces or no separators at all; comparison must not depend on layout.
pub fn normalize(hex: &str) -> String {
    hex.chars()
        .filter(|c| *c != ':' && !c.is_whitespace())
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

/// Parse `apksigner verify --print-certs` output into one entry per signer.
///
/// Both digest lines of a signer share the `Signer #N` prefix, so the ordinal
/// pairs them even when other lines sit between them. Entries are sorted by
/// SHA-256 because apksigner's signer order is an implementation detail and
/// callers compare fingerprints, not positions. A signer without a SHA-256
/// digest is dropped: it cannot be identified, and SHA-1 alone is not what
/// Android matches.
pub fn parse(text: &str) -> Vec<Fingerprint> {
    let mut signers: Vec<(u32, Fingerprint)> = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        let Some(rest) = line.strip_prefix(SIGNER) else {
            continue;
        };
        let Some((ordinal, rest)) = rest.split_once(' ') else {
            continue;
        };
        let Ok(ordinal) = ordinal.parse::<u32>() else {
            continue;
        };
        if let Some(value) = rest.strip_prefix("certificate SHA-256 digest:") {
            signer(&mut signers, ordinal).sha256 = normalize(value);
        } else if let Some(value) = rest.strip_prefix("certificate SHA-1 digest:") {
            signer(&mut signers, ordinal).sha1 = normalize(value);
        }
    }
    let mut fingerprints: Vec<Fingerprint> = signers
        .into_iter()
        .filter(|(_, fingerprint)| !fingerprint.sha256.is_empty())
        .map(|(_, fingerprint)| fingerprint)
        .collect();
    fingerprints.sort_by(|a, b| a.sha256.cmp(&b.sha256));
    fingerprints
}

/// Entry for `ordinal`, created on first sight.
fn signer(signers: &mut Vec<(u32, Fingerprint)>, ordinal: u32) -> &mut Fingerprint {
    if let Some(index) = signers.iter().position(|(number, _)| *number == ordinal) {
        return &mut signers[index].1;
    }
    signers.push((ordinal, Fingerprint::default()));
    // Why: the entry was just pushed, so the last slot is the one asked for.
    &mut signers.last_mut().expect("entry just pushed").1
}

/// Do two fingerprints name the same certificate?
///
/// Only SHA-256 is compared: SHA-1 is collision-broken and kept for display.
pub fn matches(a: &Fingerprint, b: &Fingerprint) -> bool {
    normalize(&a.sha256) == normalize(&b.sha256)
}

/// Read the certificate pair from `keytool -list -v` output.
///
/// keytool prints `SHA1:` and `SHA256:` among MD5 and signature algorithm
/// lines; only those two labels are read. `None` means no SHA-256 digest was
/// found, so the text is not a certificate listing.
pub fn parse_fixture(text: &str) -> Option<Fingerprint> {
    let mut fingerprint = Fingerprint::default();
    for line in text.lines() {
        let line = line.trim();
        if let Some(value) = line.strip_prefix("SHA256:") {
            fingerprint.sha256 = normalize(value);
        } else if let Some(value) = line.strip_prefix("SHA1:") {
            fingerprint.sha1 = normalize(value);
        }
    }
    if fingerprint.sha256.is_empty() {
        None
    } else {
        Some(fingerprint)
    }
}

/// One line listing every certificate by the first 8 hex chars.
///
/// Eight chars are enough to tell the upload key from the Play signing key in
/// a build log, while the full digest stays available on the struct.
pub fn summary(fingerprints: &[Fingerprint]) -> String {
    let mut out = format!("{} certificate(s):", fingerprints.len());
    for (index, fingerprint) in fingerprints.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        out.push(' ');
        out.extend(fingerprint.sha256.chars().take(8));
        out.push_str("...");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Fixture certificate digests, written out independently of the parsers.
    const FIXTURE_SHA256: &str = "d7a8fbb307d7809469ca9abcb0082e4f8d5651e46d3cdb762d02d0bf37c9e592";
    const FIXTURE_SHA1: &str = "2fd4e1c67a2d28fced849ee1bb76e7391b93eb12";
    /// A second certificate whose SHA-256 sorts before the fixture.
    const OTHER_SHA256: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
    const OTHER_SHA1: &str = "a9993e364706816aba3e25717850c26c9cd0d89d";

    /// Render a digest the way apksigner and keytool do: uppercase with colons.
    fn colonized(hex: &str) -> String {
        hex.as_bytes()
            .chunks(2)
            .map(|pair| std::str::from_utf8(pair).unwrap())
            .collect::<Vec<_>>()
            .join(":")
            .to_uppercase()
    }

    /// apksigner block for one signer, digests in colon form.
    fn apksigner_block(ordinal: u32, sha256: &str, sha1: &str) -> String {
        format!(
            "Signer #{ordinal} certificate DN: CN=Android Debug\n\
             Signer #{ordinal} certificate SHA-256 digest: {}\n\
             Signer #{ordinal} certificate SHA-1 digest: {}\n",
            colonized(sha256),
            colonized(sha1)
        )
    }

    #[test]
    fn parse_apksigner_block() {
        let fingerprints = parse(&apksigner_block(1, FIXTURE_SHA256, FIXTURE_SHA1));

        assert_eq!(
            fingerprints,
            [Fingerprint {
                sha256: FIXTURE_SHA256.to_string(),
                sha1: FIXTURE_SHA1.to_string(),
            }]
        );
    }

    #[test]
    fn parse_two_sorted() {
        // apksigner lists signers in signing order; the parser must sort.
        let text = format!(
            "{}{}",
            apksigner_block(2, FIXTURE_SHA256, FIXTURE_SHA1),
            apksigner_block(1, OTHER_SHA256, OTHER_SHA1)
        );

        let fingerprints = parse(&text);
        let digests: Vec<&str> = fingerprints.iter().map(|f| f.sha256.as_str()).collect();

        assert_eq!(digests, [OTHER_SHA256, FIXTURE_SHA256]);
    }

    #[test]
    fn normalize_colon_form() {
        assert_eq!(normalize("AB:CD: EF\t01"), "abcdef01");
        assert_eq!(normalize("ab12 cd34"), "ab12cd34");
    }

    #[test]
    fn matches_compares_normalized_sha256() {
        let fixture = Fingerprint {
            sha256: FIXTURE_SHA256.to_string(),
            sha1: String::new(),
        };
        let signed = Fingerprint {
            sha256: colonized(FIXTURE_SHA256),
            sha1: FIXTURE_SHA1.to_string(),
        };
        let other = Fingerprint {
            sha256: OTHER_SHA256.to_string(),
            sha1: FIXTURE_SHA1.to_string(),
        };

        assert!(matches(&fixture, &signed));
        assert!(!matches(&fixture, &other));
    }

    #[test]
    fn parse_keytool_fixture() {
        // keytool -list -v shape, with unrelated fingerprint lines around.
        let text = format!(
            "Certificate fingerprints:\n\t MD5:   00:11:22:33:44:55:66:77:88:99:AA:BB:CC:DD:EE:FF\n\t SHA1: {}\n\t SHA256: {}\nSignature algorithm name: SHA256withRSA\n",
            colonized(FIXTURE_SHA1),
            colonized(FIXTURE_SHA256)
        );

        let fixture = parse_fixture(&text).expect("fixture certificate");

        assert_eq!(fixture.sha256, FIXTURE_SHA256);
        assert_eq!(fixture.sha1, FIXTURE_SHA1);
    }

    #[test]
    fn parse_fixture_without_sha256_is_none() {
        assert_eq!(parse_fixture(""), None);
        assert_eq!(
            parse_fixture("SHA1: 2FD4E1C67A2D28FCED849EE1BB76E7391B93EB12\n"),
            None
        );
        // A signature algorithm name is not a fingerprint line.
        assert_eq!(
            parse_fixture("Signature algorithm name: SHA256withRSA\n"),
            None
        );
    }

    #[test]
    fn summary_lists_first_eight_chars() {
        let fingerprints = [
            Fingerprint {
                sha256: FIXTURE_SHA256.to_string(),
                sha1: String::new(),
            },
            Fingerprint {
                sha256: OTHER_SHA256.to_string(),
                sha1: String::new(),
            },
        ];

        assert_eq!(
            summary(&fingerprints),
            "2 certificate(s): d7a8fbb3..., ba7816bf..."
        );
    }

    #[test]
    fn empty_input_parses_to_nothing() {
        assert!(parse("").is_empty());
        assert_eq!(summary(&[]), "0 certificate(s):");
        assert_eq!(normalize(""), "");
    }
}
