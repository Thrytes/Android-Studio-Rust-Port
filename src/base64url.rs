//! URL-safe Base64 for JWT-style tokens.
//!
//! Tokens such as JWTs use the URL- and filename-safe alphabet (`-` and `_`
//! instead of `+` and `/`) and usually omit `=` padding. This module is
//! deliberately standalone: it uses only `std`, so it can also be compiled as
//! its own crate root, and it treats input as untrusted - malformed text is an
//! error, never a panic.

/// URL-safe Base64 alphabet, indexed by a six-bit value.
const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

/// Encode bytes as unpadded URL-safe Base64.
pub fn encode(bytes: &[u8]) -> String {
    // Four output characters per three input bytes, rounded up.
    let groups = bytes.len().saturating_add(2) / 3;
    let mut out = String::with_capacity(groups.saturating_mul(4));
    for chunk in bytes.chunks(3) {
        // A short final chunk is zero-extended; because the output is
        // unpadded, the extra bits are simply not emitted.
        let first = u32::from(chunk.first().copied().unwrap_or(0));
        let second = u32::from(chunk.get(1).copied().unwrap_or(0));
        let third = u32::from(chunk.get(2).copied().unwrap_or(0));
        let triple = (first << 16) | (second << 8) | third;

        out.push(sextet(triple >> 18));
        out.push(sextet(triple >> 12));
        if chunk.len() > 1 {
            out.push(sextet(triple >> 6));
        }
        if chunk.len() > 2 {
            out.push(sextet(triple));
        }
    }
    out
}

/// Decode URL-safe Base64, accepting optional trailing `=` padding.
pub fn decode(text: &str) -> Result<Vec<u8>, String> {
    let bytes = text.as_bytes();

    // Padding is optional, so strip a trailing run first and validate it as a
    // suffix. Everything before it must be alphabet characters.
    let data_len = bytes
        .iter()
        .rposition(|&byte| byte != b'=')
        .map_or(0, |index| index + 1);
    let padding = bytes.len() - data_len;

    if padding > 2 {
        return Err(format!(
            "invalid Base64URL padding: {padding} '=' characters (at most 2 allowed)"
        ));
    }
    if padding > 0 && !bytes.len().is_multiple_of(4) {
        return Err(format!(
            "invalid Base64URL padding: length {} is not a multiple of 4",
            bytes.len()
        ));
    }
    // A lone leftover sextet carries only six bits, not even one byte.
    if data_len % 4 == 1 {
        return Err(format!(
            "invalid Base64URL length: {data_len} data characters cannot be decoded"
        ));
    }

    let mut out = Vec::with_capacity(data_len / 4 * 3 + 2);
    let mut bits = 0u32;
    let mut bit_count = 0u32;
    for (index, &byte) in bytes[..data_len].iter().enumerate() {
        let value = value(byte)
            .ok_or_else(|| format!("invalid Base64URL character 0x{byte:02X} at byte {index}"))?;
        bits = (bits << 6) | u32::from(value);
        bit_count += 6;
        if bit_count >= 8 {
            bit_count -= 8;
            out.push((bits >> bit_count) as u8);
            // Drop emitted bits so the accumulator stays small and the next
            // sextet cannot overflow it.
            bits &= (1u32 << bit_count) - 1;
        }
    }
    Ok(out)
}

/// Encode a string's UTF-8 bytes as URL-safe Base64.
pub fn encode_str(text: &str) -> String {
    encode(text.as_bytes())
}

/// Decode URL-safe Base64 into a string, rejecting invalid UTF-8.
pub fn decode_str(text: &str) -> Result<String, String> {
    let bytes = decode(text)?;
    String::from_utf8(bytes)
        .map_err(|error| format!("decoded Base64URL is not valid UTF-8: {error}"))
}

/// Map a six-bit value to its URL-safe alphabet character.
fn sextet(value: u32) -> char {
    // Masking first keeps the index in range for any caller mistake.
    char::from(ALPHABET[(value & 0x3f) as usize])
}

/// Map one URL-safe alphabet byte to its six-bit value.
fn value(byte: u8) -> Option<u8> {
    match byte {
        b'A'..=b'Z' => Some(byte - b'A'),
        b'a'..=b'z' => Some(byte - b'a' + 26),
        b'0'..=b'9' => Some(byte - b'0' + 52),
        b'-' => Some(62),
        b'_' => Some(63),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_vector(bytes: &[u8], encoded: &str) {
        assert_eq!(encode(bytes), encoded);
        assert_eq!(decode(encoded).unwrap().as_slice(), bytes);
    }

    #[test]
    fn known_vectors() {
        assert_vector(b"", "");
        assert_vector(b"f", "Zg");
        assert_vector(b"fo", "Zm8");
        assert_vector(b"foo", "Zm9v");
        assert_vector(&[0xFB, 0xFF], "-_8");
    }

    #[test]
    fn padding_is_optional_but_validated() {
        assert_eq!(decode("Zg").unwrap(), b"f".to_vec());
        assert_eq!(decode("Zg==").unwrap(), b"f".to_vec());
        assert_eq!(decode("Zm8=").unwrap(), b"fo".to_vec());
        assert_eq!(decode("Zm9v").unwrap(), b"foo".to_vec());

        assert!(decode("Zg=").is_err());
        assert!(decode("Zg===").is_err());
        assert!(decode("Zm8==").is_err());
    }

    #[test]
    fn invalid_characters_are_rejected() {
        for bad in ["Zg!", "Z+g", "Z/g", "Z=g", "Zg$", "Zg\u{e9}"] {
            assert!(decode(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn invalid_utf8_is_rejected() {
        assert_eq!(decode("_w").unwrap(), vec![0xFF]);
        assert!(decode_str("_w").is_err());
    }

    #[test]
    fn round_trips_bytes() {
        for len in 0..=64 {
            let bytes: Vec<u8> = (0..len).map(|index| (index * 37 + 11) as u8).collect();
            let encoded = encode(&bytes);
            assert_eq!(decode(&encoded).unwrap(), bytes, "len {len}");
        }
    }

    #[test]
    fn round_trips_text() {
        for text in [
            "",
            "f",
            "foo",
            "h\u{e9}llo",
            "\u{65e5}\u{672c}\u{8a9e}",
            "\u{1f980}",
        ] {
            assert_eq!(decode_str(&encode_str(text)).unwrap(), text);
        }
    }
}
