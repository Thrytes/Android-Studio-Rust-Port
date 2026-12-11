//! UUID text parsing and formatting.
//!
//! UUIDs reach the IDE in several spellings: canonical text in manifests,
//! `{...}` in Windows-style identifiers, and `urn:uuid:` in resource values.
//! The rest of the app wants one internal representation, so parsing accepts
//! those wrappers while formatting always emits lowercase 8-4-4-4-12.

/// Parse a UUID into its 16 bytes.
///
/// Braces and a `urn:uuid:` prefix are presentation, not identity, so they are
/// tolerated in either order. Hex digits are case-insensitive, but the dash
/// positions stay strict: a 36-character string with a dash in the wrong place
/// is a typo, not a UUID.
pub fn parse(text: &str) -> Option<[u8; 16]> {
    let mut body = text;

    // Strip at most one layer of braces and one URN prefix. Doing both checks
    // twice accepts `urn:uuid:{...}` and `{urn:uuid:...}` without accepting
    // arbitrary nesting.
    if let Some(inner) = strip_braces(body) {
        body = inner;
    }
    if let Some(inner) = strip_urn_prefix(body) {
        body = inner;
    }
    if let Some(inner) = strip_braces(body) {
        body = inner;
    }

    let text = body.as_bytes();
    if text.len() != 36 {
        return None;
    }

    let mut bytes = [0u8; 16];
    let mut nibble = 0;
    for (index, byte) in text.iter().copied().enumerate() {
        if matches!(index, 8 | 13 | 18 | 23) {
            if byte != b'-' {
                return None;
            }
            continue;
        }

        let value = hex_value(byte)?;
        let slot = &mut bytes[nibble / 2];
        if nibble % 2 == 0 {
            *slot = value << 4;
        } else {
            *slot |= value;
        }
        nibble += 1;
    }

    Some(bytes)
}

/// Format bytes as lowercase canonical 8-4-4-4-12 text.
pub fn format(bytes: [u8; 16]) -> String {
    let mut out = String::with_capacity(36);
    for (index, byte) in bytes.into_iter().enumerate() {
        // A UUID groups 4, 2, 2, 2 and 6 bytes, so a dash precedes byte 4, 6,
        // 8 and 10.
        if matches!(index, 4 | 6 | 8 | 10) {
            out.push('-');
        }
        push_hex(&mut out, byte);
    }
    out
}

/// The first 8 hex digits, as used by compact labels and log prefixes.
pub fn short(bytes: [u8; 16]) -> String {
    let mut out = String::with_capacity(8);
    for byte in bytes[..4].iter().copied() {
        push_hex(&mut out, byte);
    }
    out
}

/// Whether `text` is a UUID in any form accepted by [`parse`].
pub fn is_valid(text: &str) -> bool {
    parse(text).is_some()
}

/// The UUID version nibble, when it is one of the defined versions 1-8.
///
/// Version lives in the high nibble of byte 6. Zero means the field was never
/// set and values above 8 are outside the standard, so both are reported as
/// unknown rather than as a version.
pub fn version(bytes: [u8; 16]) -> Option<u8> {
    match bytes[6] >> 4 {
        version @ 1..=8 => Some(version),
        _ => None,
    }
}

/// Strip one matching pair of braces.
fn strip_braces(text: &str) -> Option<&str> {
    text.strip_prefix('{')?.strip_suffix('}')
}

/// Strip a case-insensitive `urn:uuid:` prefix.
fn strip_urn_prefix(text: &str) -> Option<&str> {
    const PREFIX: &str = "urn:uuid:";
    // `get` keeps the slice on a char boundary even when `text` starts with a
    // multi-byte character.
    let prefix = text.get(..PREFIX.len())?;
    if prefix.eq_ignore_ascii_case(PREFIX) {
        text.get(PREFIX.len()..)
    } else {
        None
    }
}

/// One hexadecimal digit, uppercase or lowercase.
fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// Append one byte as two lowercase hex digits.
fn push_hex(out: &mut String, byte: u8) {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    out.push(DIGITS[(byte >> 4) as usize] as char);
    out.push(DIGITS[(byte & 0x0f) as usize] as char);
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "550e8400-e29b-41d4-a716-446655440000";
    const SAMPLE_BYTES: [u8; 16] = [
        0x55, 0x0e, 0x84, 0x00, 0xe2, 0x9b, 0x41, 0xd4, 0xa7, 0x16, 0x44, 0x66, 0x55, 0x44, 0x00,
        0x00,
    ];

    #[test]
    fn parses_canonical_lowercase() {
        assert_eq!(parse(SAMPLE), Some(SAMPLE_BYTES));
    }

    #[test]
    fn parses_braced_and_urn_forms() {
        assert_eq!(parse(&format!("{{{SAMPLE}}}")), Some(SAMPLE_BYTES));
        assert_eq!(parse(&format!("urn:uuid:{SAMPLE}")), Some(SAMPLE_BYTES));
        assert_eq!(parse(&format!("urn:uuid:{{{SAMPLE}}}")), Some(SAMPLE_BYTES));
        assert_eq!(parse(&format!("{{urn:uuid:{SAMPLE}}}")), Some(SAMPLE_BYTES));
    }

    #[test]
    fn parses_uppercase_hex_and_urn_prefix() {
        assert_eq!(parse(&SAMPLE.to_ascii_uppercase()), Some(SAMPLE_BYTES));
        assert_eq!(parse(&format!("URN:UUID:{SAMPLE}")), Some(SAMPLE_BYTES));
    }

    #[test]
    fn rejects_wrong_length() {
        assert_eq!(parse(""), None);
        assert_eq!(parse(&SAMPLE[..35]), None);
        assert_eq!(parse(&format!("{SAMPLE}0")), None);
        assert_eq!(parse(&format!("urn:uuid:{SAMPLE}")), Some(SAMPLE_BYTES));
        assert_eq!(parse("urn:uuid:"), None);
    }

    #[test]
    fn rejects_bad_hex_characters() {
        assert_eq!(parse("550e8400-e29b-41d4-a716-44665544000g"), None);
        assert_eq!(parse("550e8400-e29b-41d4-a716-44665544000 "), None);
    }

    #[test]
    fn rejects_misplaced_dashes() {
        assert_eq!(parse("550e840-0e29b-41d4-a716-446655440000"), None);
        assert_eq!(parse("550e8400-e29b-41d4-a716446655440000-"), None);
        assert_eq!(parse("550e8400-e29b-41d4-a716-44665544000"), None);
    }

    #[test]
    fn formats_lowercase_canonical_and_round_trips() {
        assert_eq!(format(SAMPLE_BYTES), SAMPLE);
        assert_eq!(parse(&format(SAMPLE_BYTES)), Some(SAMPLE_BYTES));
        assert_eq!(
            format([0; 16]),
            "00000000-0000-0000-0000-000000000000"
        );
    }

    #[test]
    fn short_is_the_first_eight_hex_digits() {
        assert_eq!(short(SAMPLE_BYTES), "550e8400");
        assert_eq!(short([0; 16]), "00000000");
        assert_eq!(short([0xff; 16]), "ffffffff");
    }

    #[test]
    fn extracts_every_defined_version() {
        assert_eq!(version(SAMPLE_BYTES), Some(4));

        for expected in 1u8..=8 {
            let mut bytes = SAMPLE_BYTES;
            bytes[6] = (bytes[6] & 0x0f) | (expected << 4);
            assert_eq!(version(bytes), Some(expected), "version {expected}");
        }
    }

    #[test]
    fn rejects_zero_and_out_of_range_versions() {
        let mut bytes = SAMPLE_BYTES;

        bytes[6] = 0x0f;
        assert_eq!(version(bytes), None);

        bytes[6] = 0x9f;
        assert_eq!(version(bytes), None);

        bytes[6] = 0xff;
        assert_eq!(version(bytes), None);
    }
}
