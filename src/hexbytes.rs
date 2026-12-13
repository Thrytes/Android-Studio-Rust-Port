//! Byte-array formatting for hex views and debugger diagnostics.
//!
//! The IDE shows the same bytes in several shapes: a plain hex column, the
//! bytes that need an unsigned interpretation, an ASCII gutter and a one-line
//! summary. Keeping the conversions together makes their round-trip explicit.

/// Render every byte as a lower-case, two-digit hex value separated by spaces.
pub fn hex(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<Vec<_>>()
        .join(" ")
}

/// List bytes above 127 with both their hex spelling and unsigned value.
///
/// `u8` is already unsigned; the decimal half exists because debugger UIs
/// often show the same byte as a signed Java value (`-1` for `0xff`).
pub fn hex_high(bytes: &[u8]) -> Vec<String> {
    bytes
        .iter()
        .filter(|&&byte| byte > 127)
        .map(|&byte| format!("0x{byte:02x} -> {byte}"))
        .collect()
}

/// Parse space-separated hex pairs back into bytes.
///
/// Tokens may carry a `0x` or `0X` prefix. Anything that is not exactly two
/// hex digits is skipped rather than aborting the parse, so a pasted dump with
/// a stray label still yields the valid bytes around it.
pub fn parse_hex(text: &str) -> Vec<u8> {
    text.split_whitespace()
        .filter_map(|token| {
            let digits = token
                .strip_prefix("0x")
                .or_else(|| token.strip_prefix("0X"))
                .unwrap_or(token);
            // A byte is exactly two digits; shorter or longer tokens are
            // labels or words, not pairs.
            if digits.len() != 2 {
                return None;
            }
            u8::from_str_radix(digits, 16).ok()
        })
        .collect()
}

/// Printable ASCII stays itself; every other byte becomes a dot.
pub fn ascii(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|&byte| {
            if (0x20..=0x7e).contains(&byte) {
                byte as char
            } else {
                '.'
            }
        })
        .collect()
}

/// One-line size report, e.g. `3 byte(s): 2 high`.
pub fn summary(bytes: &[u8]) -> String {
    let high = bytes.iter().filter(|&&byte| byte > 127).count();
    format!("{} byte(s): {high} high", bytes.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_uses_lower_case_two_digit_pairs() {
        assert_eq!(hex(&[0x00, 0x0f, 0xa5, 0xff]), "00 0f a5 ff");
    }

    #[test]
    fn empty_hex_is_empty() {
        assert_eq!(hex(&[]), "");
        assert!(hex_high(&[]).is_empty());
        assert!(parse_hex("").is_empty());
        assert_eq!(ascii(&[]), "");
        assert_eq!(summary(&[]), "0 byte(s): 0 high");
    }

    #[test]
    fn high_filter_keeps_only_bytes_above_127() {
        assert_eq!(
            hex_high(&[0x7f, 0x80, 0xfe, 0xff]),
            vec!["0x80 -> 128", "0xfe -> 254", "0xff -> 255"]
        );
    }

    #[test]
    fn parse_round_trips_hex_output() {
        let bytes = [0x00, 0x01, 0x7f, 0x80, 0xab, 0xff];
        assert_eq!(parse_hex(&hex(&bytes)), bytes);
    }

    #[test]
    fn parse_skips_prefixes_and_invalid_pairs() {
        assert_eq!(
            parse_hex("0x41 42 0X0a nope 1 0x 0x123 zz"),
            vec![0x41, 0x42, 0x0a]
        );
    }

    #[test]
    fn ascii_shows_printables_and_dots() {
        assert_eq!(ascii(b"Hi \x00\x1f\x7f\x80~"), "Hi ....~");
    }

    #[test]
    fn summary_counts_high_bytes() {
        assert_eq!(summary(&[0x01, 0x80, 0xff]), "3 byte(s): 2 high");
    }

    #[test]
    fn all_low_bytes_report_no_high() {
        assert_eq!(summary(&[0x00, 0x41, 0x7f]), "3 byte(s): 0 high");
        assert!(hex_high(&[0x00, 0x41, 0x7f]).is_empty());
    }
}
