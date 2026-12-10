//! File encoding detection and conversion (status bar + Convert Encoding).
//!
//! Android Studio exposes the current file encoding in the status bar and lets
//! the user convert a document between encodings. This module keeps that small
//! surface honest: a byte-order mark is authoritative, valid UTF-8 is treated as
//! plain UTF-8, and zero-byte parity is only a fallback for BOM-less UTF-16.
//!
//! Decoding is always lossy. Opening a truncated or corrupt file must never
//! panic or discard the readable parts around the damage.

const UTF8_BOM: &[u8] = &[0xEF, 0xBB, 0xBF];
const UTF16_LE_BOM: &[u8] = &[0xFF, 0xFE];
const UTF16_BE_BOM: &[u8] = &[0xFE, 0xFF];

/// The encodings the editor can name and convert between.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Encoding {
    Utf8,
    Utf8Bom,
    Utf16Le,
    Utf16Be,
}

/// A decoded document plus the encoding that was detected for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decoded {
    pub encoding: Encoding,
    pub text: String,
}

/// Detect the encoding of `bytes`.
///
/// A BOM wins over every heuristic. Otherwise valid UTF-8 is preferred because
/// it is by far the common case on disk; only invalid UTF-8 gets the UTF-16
/// zero-byte guess. Unknown input stays UTF-8 so callers always have a usable
/// answer.
pub fn detect(bytes: &[u8]) -> Encoding {
    if bytes.starts_with(UTF8_BOM) {
        return Encoding::Utf8Bom;
    }
    if bytes.starts_with(UTF16_LE_BOM) {
        return Encoding::Utf16Le;
    }
    if bytes.starts_with(UTF16_BE_BOM) {
        return Encoding::Utf16Be;
    }
    if std::str::from_utf8(bytes).is_ok() {
        return Encoding::Utf8;
    }
    guess_utf16(bytes).unwrap_or(Encoding::Utf8)
}

/// Guess BOM-less UTF-16 from where the zero bytes fall.
///
/// ASCII-heavy UTF-16 puts the zero high byte at odd offsets for little-endian
/// and at even offsets for big-endian. Counting parity is cheap, needs no
/// allocation, and survives arbitrary invalid bytes. A tie is not evidence of
/// UTF-16, so it returns `None`.
fn guess_utf16(bytes: &[u8]) -> Option<Encoding> {
    let mut zeros_even = 0usize;
    let mut zeros_odd = 0usize;
    for (index, byte) in bytes.iter().enumerate() {
        if *byte == 0 {
            if index % 2 == 0 {
                zeros_even += 1;
            } else {
                zeros_odd += 1;
            }
        }
    }
    if zeros_odd > zeros_even {
        Some(Encoding::Utf16Le)
    } else if zeros_even > zeros_odd {
        Some(Encoding::Utf16Be)
    } else {
        None
    }
}

/// Decode `bytes`, replacing invalid sequences instead of failing.
pub fn decode(bytes: &[u8]) -> Decoded {
    let encoding = detect(bytes);
    let body = match encoding {
        Encoding::Utf8 => bytes,
        Encoding::Utf8Bom => strip_bom(bytes, UTF8_BOM),
        Encoding::Utf16Le => strip_bom(bytes, UTF16_LE_BOM),
        Encoding::Utf16Be => strip_bom(bytes, UTF16_BE_BOM),
    };
    let text = match encoding {
        Encoding::Utf8 | Encoding::Utf8Bom => String::from_utf8_lossy(body).into_owned(),
        Encoding::Utf16Le => decode_utf16(body, true),
        Encoding::Utf16Be => decode_utf16(body, false),
    };
    Decoded { encoding, text }
}

/// Drop a BOM that detection already proved is there.
fn strip_bom<'a>(bytes: &'a [u8], bom: &[u8]) -> &'a [u8] {
    bytes.strip_prefix(bom).unwrap_or(bytes)
}

/// Decode UTF-16 code units, keeping surrogate pairs and replacing bad ones.
fn decode_utf16(bytes: &[u8], little_endian: bool) -> String {
    let mut units = Vec::with_capacity(bytes.len() / 2);
    let mut chunks = bytes.chunks_exact(2);
    for chunk in &mut chunks {
        let unit = if little_endian {
            u16::from_le_bytes([chunk[0], chunk[1]])
        } else {
            u16::from_be_bytes([chunk[0], chunk[1]])
        };
        units.push(unit);
    }
    // decode_utf16 joins valid surrogate pairs and reports lone surrogates as
    // Err; a replacement character keeps the surrounding text intact.
    let mut text: String = char::decode_utf16(units)
        .map(|unit| unit.unwrap_or(char::REPLACEMENT_CHARACTER))
        .collect();
    // An odd trailing byte cannot form a code unit, but it still represents
    // damaged input that the user should see.
    if !chunks.remainder().is_empty() {
        text.push(char::REPLACEMENT_CHARACTER);
    }
    text
}

/// Encode `text`, writing the BOM for every encoding that defines one.
pub fn encode(text: &str, encoding: Encoding) -> Vec<u8> {
    match encoding {
        Encoding::Utf8 => text.as_bytes().to_vec(),
        Encoding::Utf8Bom => {
            let mut bytes = UTF8_BOM.to_vec();
            bytes.extend_from_slice(text.as_bytes());
            bytes
        }
        Encoding::Utf16Le => encode_utf16(text, true),
        Encoding::Utf16Be => encode_utf16(text, false),
    }
}

/// Encode UTF-16 code units with the matching BOM.
fn encode_utf16(text: &str, little_endian: bool) -> Vec<u8> {
    let bom = if little_endian {
        UTF16_LE_BOM
    } else {
        UTF16_BE_BOM
    };
    let mut bytes = Vec::with_capacity(bom.len() + text.len() * 2);
    bytes.extend_from_slice(bom);
    for unit in text.encode_utf16() {
        let pair = if little_endian {
            unit.to_le_bytes()
        } else {
            unit.to_be_bytes()
        };
        bytes.extend_from_slice(&pair);
    }
    bytes
}

/// Human-readable name for the status bar and Convert Encoding menu.
pub fn label(encoding: Encoding) -> &'static str {
    match encoding {
        Encoding::Utf8 => "UTF-8",
        Encoding::Utf8Bom => "UTF-8 with BOM",
        Encoding::Utf16Le => "UTF-16 LE",
        Encoding::Utf16Be => "UTF-16 BE",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "Hello, 世界 👋\r\nsecond line";

    #[test]
    fn detects_each_bom() {
        assert_eq!(
            detect(&[0xEF, 0xBB, 0xBF, b'h', b'i']),
            Encoding::Utf8Bom
        );
        assert_eq!(detect(&[0xFF, 0xFE, b'h', 0]), Encoding::Utf16Le);
        assert_eq!(detect(&[0xFE, 0xFF, 0, b'h']), Encoding::Utf16Be);
    }

    #[test]
    fn detects_plain_utf8() {
        assert_eq!(detect(b"plain ascii"), Encoding::Utf8);
        assert_eq!(detect("héllo, 世界".as_bytes()), Encoding::Utf8);
    }

    #[test]
    fn detects_utf16_without_bom_from_zero_parity() {
        // 0xD8 is not valid UTF-8, so the zero-parity fallback gets a chance.
        let le = [0x41, 0x00, 0xD8, 0x00];
        let be = [0x00, 0x41, 0x00, 0xD8];
        assert_eq!(detect(&le), Encoding::Utf16Le);
        assert_eq!(detect(&be), Encoding::Utf16Be);
        // Decode uses the same guess, so BOM-less UTF-16 still opens correctly.
        assert_eq!(decode(&le).text, "AØ");
        assert_eq!(decode(&be).text, "AØ");
    }

    #[test]
    fn round_trips_all_encodings() {
        for encoding in [
            Encoding::Utf8,
            Encoding::Utf8Bom,
            Encoding::Utf16Le,
            Encoding::Utf16Be,
        ] {
            let decoded = decode(&encode(SAMPLE, encoding));
            assert_eq!(decoded.encoding, encoding);
            assert_eq!(decoded.text, SAMPLE);
        }
    }

    #[test]
    fn replaces_invalid_sequences_without_panicking() {
        // Invalid UTF-8, no BOM and no zero-byte evidence: one replacement.
        assert_eq!(decode(&[0x80]).text, "\u{FFFD}");
        // UTF-16 LE BOM, lone high surrogate, a valid code unit, odd tail byte.
        let decoded = decode(&[0xFF, 0xFE, 0x00, 0xD8, 0x41, 0x00, 0x42]);
        assert_eq!(decoded.encoding, Encoding::Utf16Le);
        assert_eq!(decoded.text, "\u{FFFD}A\u{FFFD}");
        // Lone low surrogate in big-endian UTF-16.
        let decoded = decode(&[0xFE, 0xFF, 0xDC, 0x00]);
        assert_eq!(decoded.encoding, Encoding::Utf16Be);
        assert_eq!(decoded.text, "\u{FFFD}");
    }

    #[test]
    fn empty_input_is_utf8_empty_text() {
        assert_eq!(detect(&[]), Encoding::Utf8);
        let decoded = decode(&[]);
        assert_eq!(decoded.encoding, Encoding::Utf8);
        assert_eq!(decoded.text, "");
        assert!(encode("", Encoding::Utf8).is_empty());
        assert_eq!(encode("", Encoding::Utf8Bom), UTF8_BOM);
        assert_eq!(encode("", Encoding::Utf16Le), UTF16_LE_BOM);
        assert_eq!(encode("", Encoding::Utf16Be), UTF16_BE_BOM);
    }
}
