//! Text conversions for the editor's "Convert selection" actions.
//!
//! Every entry point takes `&str` and returns either a `String` or a
//! human-readable error. These run on arbitrary user selections, so malformed
//! input must surface as a message, never a panic. The decoders are byte
//! oriented (base64, percent, hex) and therefore re-validate UTF-8 before
//! handing text back: silently lossy conversion would corrupt the buffer.

/// One "Convert selection" action.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Conversion {
    Base64Encode,
    Base64Decode,
    UrlEncode,
    UrlDecode,
    HexEncode,
    HexDecode,
    JsonEscape,
    JsonUnescape,
}

impl Conversion {
    /// Menu label shown to the user.
    pub fn label(self) -> &'static str {
        match self {
            Conversion::Base64Encode => "Base64 Encode",
            Conversion::Base64Decode => "Base64 Decode",
            Conversion::UrlEncode => "URL Encode",
            Conversion::UrlDecode => "URL Decode",
            Conversion::HexEncode => "Hex Encode",
            Conversion::HexDecode => "Hex Decode",
            Conversion::JsonEscape => "JSON Escape",
            Conversion::JsonUnescape => "JSON Unescape",
        }
    }
}

/// Apply `conversion` to `text`.
pub fn convert(text: &str, conversion: Conversion) -> Result<String, String> {
    match conversion {
        Conversion::Base64Encode => Ok(base64_encode(text)),
        Conversion::Base64Decode => base64_decode(text),
        Conversion::UrlEncode => Ok(url_encode(text)),
        Conversion::UrlDecode => url_decode(text),
        Conversion::HexEncode => Ok(hex_encode(text)),
        Conversion::HexDecode => hex_decode(text),
        Conversion::JsonEscape => Ok(json_escape(text)),
        Conversion::JsonUnescape => json_unescape(text),
    }
}

const BASE64_ALPHABET: &[u8; 64] =
    b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Standard Base64 with `=` padding.
fn base64_encode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        // A short final chunk is padded with zero bytes; the padding characters
        // below tell the decoder to ignore those bits.
        let triple = (u32::from(chunk[0]) << 16)
            | (u32::from(chunk.get(1).copied().unwrap_or(0)) << 8)
            | u32::from(chunk.get(2).copied().unwrap_or(0));
        out.push(BASE64_ALPHABET[(triple >> 18) as usize & 0x3f] as char);
        out.push(BASE64_ALPHABET[(triple >> 12) as usize & 0x3f] as char);
        if chunk.len() > 1 {
            out.push(BASE64_ALPHABET[(triple >> 6) as usize & 0x3f] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(BASE64_ALPHABET[triple as usize & 0x3f] as char);
        } else {
            out.push('=');
        }
    }
    out
}

/// Decode Base64, tolerating omitted trailing padding.
fn base64_decode(text: &str) -> Result<String, String> {
    let trimmed = text.trim_end_matches('=');
    let padding = text.len() - trimmed.len();
    if padding > 2 {
        return Err(format!(
            "invalid Base64: {padding} padding characters (at most 2 allowed)"
        ));
    }
    if padding > 0 && !text.len().is_multiple_of(4) {
        return Err(format!(
            "invalid Base64: {padding} padding characters but length {} is not a multiple of 4",
            text.len()
        ));
    }
    // A lone leftover sextet carries only 6 bits, not even one byte.
    if trimmed.len() % 4 == 1 {
        return Err(format!(
            "invalid Base64: length {} cannot be decoded",
            trimmed.len()
        ));
    }
    let mut out = Vec::with_capacity(trimmed.len() / 4 * 3 + 2);
    let mut bits = 0u32;
    let mut bit_count = 0u32;
    for (index, byte) in trimmed.bytes().enumerate() {
        let value = base64_value(byte)
            .ok_or_else(|| format!("invalid Base64 character 0x{byte:02X} at byte {index}"))?;
        bits = (bits << 6) | u32::from(value);
        bit_count += 6;
        if bit_count >= 8 {
            bit_count -= 8;
            out.push((bits >> bit_count) as u8);
            bits &= (1 << bit_count) - 1;
        }
    }
    String::from_utf8(out).map_err(|err| format!("decoded Base64 is not valid UTF-8: {err}"))
}

fn base64_value(byte: u8) -> Option<u8> {
    match byte {
        b'A'..=b'Z' => Some(byte - b'A'),
        b'a'..=b'z' => Some(byte - b'a' + 26),
        b'0'..=b'9' => Some(byte - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

/// Percent-encode every byte except ASCII alphanumerics and `-_.~`.
fn url_encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            out.push('%');
            out.push(hex_digit(byte >> 4));
            out.push(hex_digit(byte & 0xf));
        }
    }
    out
}

/// Decode `%XX` escapes; `+` means space, as in form data.
fn url_decode(text: &str) -> Result<String, String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'+' => {
                out.push(b' ');
                index += 1;
            }
            b'%' => {
                let high = bytes.get(index + 1).copied().and_then(hex_value);
                let low = bytes.get(index + 2).copied().and_then(hex_value);
                match (high, low) {
                    (Some(high), Some(low)) => {
                        out.push(high << 4 | low);
                        index += 3;
                    }
                    _ => {
                        return Err(format!(
                            "invalid URL escape at byte {index}: expected %XX with two hex digits"
                        ));
                    }
                }
            }
            byte => {
                out.push(byte);
                index += 1;
            }
        }
    }
    String::from_utf8(out).map_err(|err| format!("decoded URL text is not valid UTF-8: {err}"))
}

/// Lowercase hex pairs, one pair per UTF-8 byte.
fn hex_encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len() * 2);
    for byte in text.bytes() {
        out.push(hex_digit(byte >> 4));
        out.push(hex_digit(byte & 0xf));
    }
    out
}

/// Decode hex pairs, ignoring spaces and an optional `0x` prefix.
fn hex_decode(text: &str) -> Result<String, String> {
    let mut body = text.trim();
    if let Some(rest) = body.strip_prefix("0x").or_else(|| body.strip_prefix("0X")) {
        body = rest;
    }
    let mut digits = Vec::with_capacity(body.len());
    for byte in body.bytes() {
        if byte == b' ' {
            continue;
        }
        match hex_value(byte) {
            Some(value) => digits.push(value),
            None => return Err(format!("invalid hex character 0x{byte:02X}")),
        }
    }
    if digits.len() % 2 != 0 {
        return Err(format!(
            "invalid hex: {} digits is an odd count",
            digits.len()
        ));
    }
    let out: Vec<u8> = digits
        .chunks(2)
        .map(|pair| pair[0] << 4 | pair[1])
        .collect();
    String::from_utf8(out).map_err(|err| format!("decoded hex is not valid UTF-8: {err}"))
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn hex_digit(nibble: u8) -> char {
    const DIGITS: &[u8; 16] = b"0123456789ABCDEF";
    // Masking first keeps the index in range for any caller mistake.
    DIGITS[usize::from(nibble & 0xf)] as char
}

/// Escape a string for use inside a JSON string literal.
fn json_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            c if c.is_control() => out.push_str(&format!("\\u{:04X}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

/// Reverse [`json_escape`], also accepting the standard JSON escapes.
fn json_unescape(text: &str) -> Result<String, String> {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        let escaped = chars
            .next()
            .ok_or_else(|| "invalid JSON escape: trailing backslash".to_string())?;
        match escaped {
            '"' => out.push('"'),
            '\\' => out.push('\\'),
            '/' => out.push('/'),
            'b' => out.push('\u{0008}'),
            'f' => out.push('\u{000C}'),
            'n' => out.push('\n'),
            'r' => out.push('\r'),
            't' => out.push('\t'),
            'u' => out.push(parse_unicode_escape(&mut chars)?),
            other => return Err(format!("invalid JSON escape: \\{other}")),
        }
    }
    Ok(out)
}

/// Parse the four hex digits after `\u`, combining surrogate pairs.
fn parse_unicode_escape(chars: &mut impl Iterator<Item = char>) -> Result<char, String> {
    let first = read_hex_quad(chars)?;
    if (0xD800..=0xDBFF).contains(&first) {
        // A high surrogate is not a character on its own; JSON encodes the
        // real character as a high/low pair.
        if chars.next() != Some('\\') || chars.next() != Some('u') {
            return Err("invalid JSON escape: unpaired high surrogate".to_string());
        }
        let second = read_hex_quad(chars)?;
        if !(0xDC00..=0xDFFF).contains(&second) {
            return Err("invalid JSON escape: unpaired high surrogate".to_string());
        }
        let combined = 0x10000 + ((first - 0xD800) << 10) + (second - 0xDC00);
        return char::from_u32(combined)
            .ok_or_else(|| "invalid JSON escape: bad surrogate pair".to_string());
    }
    char::from_u32(first)
        .ok_or_else(|| format!("invalid JSON escape: \\u{first:04X} is not a character"))
}

fn read_hex_quad(chars: &mut impl Iterator<Item = char>) -> Result<u32, String> {
    let mut value = 0u32;
    for _ in 0..4 {
        let c = chars
            .next()
            .ok_or_else(|| "invalid JSON escape: \\u needs 4 hex digits".to_string())?;
        let digit = c
            .to_digit(16)
            .ok_or_else(|| format!("invalid JSON escape: {c:?} is not a hex digit"))?;
        value = (value << 4) | digit;
    }
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "Grüße, 世界! a+b=c? \"quoted\"\n";

    #[test]
    fn every_pair_round_trips() {
        let pairs = [
            (Conversion::Base64Encode, Conversion::Base64Decode),
            (Conversion::UrlEncode, Conversion::UrlDecode),
            (Conversion::HexEncode, Conversion::HexDecode),
            (Conversion::JsonEscape, Conversion::JsonUnescape),
        ];
        for (encode, decode) in pairs {
            let encoded = convert(SAMPLE, encode).expect("encode should succeed");
            let decoded = convert(&encoded, decode).expect("decode should succeed");
            assert_eq!(
                decoded, SAMPLE,
                "round trip failed for {encode:?} -> {decode:?}"
            );
        }
    }

    #[test]
    fn base64_literals() {
        assert_eq!(convert("hi", Conversion::Base64Encode).unwrap(), "aGk=");
        assert_eq!(convert("aGk=", Conversion::Base64Decode).unwrap(), "hi");
        // Missing padding is accepted.
        assert_eq!(convert("aGk", Conversion::Base64Decode).unwrap(), "hi");
        assert_eq!(convert("", Conversion::Base64Encode).unwrap(), "");
        assert_eq!(convert("", Conversion::Base64Decode).unwrap(), "");
    }

    #[test]
    fn url_literals() {
        assert_eq!(convert("a b", Conversion::UrlEncode).unwrap(), "a%20b");
        assert_eq!(convert("a%20b", Conversion::UrlDecode).unwrap(), "a b");
        // `+` is a space only when decoding, as in form data.
        assert_eq!(convert("a+b", Conversion::UrlDecode).unwrap(), "a b");
        assert_eq!(
            convert("A-z_0.9~", Conversion::UrlEncode).unwrap(),
            "A-z_0.9~"
        );
        assert_eq!(convert("ü", Conversion::UrlEncode).unwrap(), "%C3%BC");
    }

    #[test]
    fn hex_literals() {
        assert_eq!(convert("hi", Conversion::HexEncode).unwrap(), "6869");
        assert_eq!(convert("6869", Conversion::HexDecode).unwrap(), "hi");
        assert_eq!(convert("0x68 69", Conversion::HexDecode).unwrap(), "hi");
        assert_eq!(convert("0X6869", Conversion::HexDecode).unwrap(), "hi");
    }

    #[test]
    fn json_literals() {
        let escaped = convert("a\"b\\c\n\t\r", Conversion::JsonEscape).unwrap();
        assert_eq!(escaped, r#"a\"b\\c\n\t\r"#);
        assert_eq!(
            convert(&escaped, Conversion::JsonUnescape).unwrap(),
            "a\"b\\c\n\t\r"
        );
        // Control characters without a named escape keep the \u00XX form.
        assert_eq!(
            convert("\u{0001}", Conversion::JsonEscape).unwrap(),
            "\\u0001"
        );
        assert_eq!(
            convert("\\u0001", Conversion::JsonUnescape).unwrap(),
            "\u{0001}"
        );
        // A surrogate pair is one character, e.g. an emoji.
        assert_eq!(
            convert("\\ud83d\\ude00", Conversion::JsonUnescape).unwrap(),
            "😀"
        );
    }

    #[test]
    fn invalid_decodes_are_errors() {
        // Base64: bad alphabet, bad padding, non-UTF-8 payload.
        assert!(convert("aGk*", Conversion::Base64Decode).is_err());
        assert!(convert("aGk==", Conversion::Base64Decode).is_err());
        assert!(convert("/w==", Conversion::Base64Decode).is_err());
        // URL: malformed or truncated escapes, non-UTF-8 payload.
        assert!(convert("%zz", Conversion::UrlDecode).is_err());
        assert!(convert("%2", Conversion::UrlDecode).is_err());
        assert!(convert("%FF", Conversion::UrlDecode).is_err());
        // Hex: odd count, bad digit, non-UTF-8 payload.
        assert!(convert("abc", Conversion::HexDecode).is_err());
        assert!(convert("zz", Conversion::HexDecode).is_err());
        assert!(convert("ff", Conversion::HexDecode).is_err());
        // JSON: trailing backslash, short \u, non-hex \u, unknown escape.
        assert!(convert("trailing\\", Conversion::JsonUnescape).is_err());
        assert!(convert("\\u12", Conversion::JsonUnescape).is_err());
        assert!(convert("\\uZZZZ", Conversion::JsonUnescape).is_err());
        assert!(convert("\\q", Conversion::JsonUnescape).is_err());
    }

    #[test]
    fn labels_are_distinct() {
        let all = [
            Conversion::Base64Encode,
            Conversion::Base64Decode,
            Conversion::UrlEncode,
            Conversion::UrlDecode,
            Conversion::HexEncode,
            Conversion::HexDecode,
            Conversion::JsonEscape,
            Conversion::JsonUnescape,
        ];
        for (index, first) in all.iter().enumerate() {
            assert!(!first.label().is_empty());
            for second in &all[index + 1..] {
                assert_ne!(first.label(), second.label());
            }
        }
    }
}
