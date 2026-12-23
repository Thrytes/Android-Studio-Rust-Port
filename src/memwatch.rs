//! Native memory watches: inspect memory at an address and refresh it while
//! stepping the debugger.
//!
//! A watch remembers the address it was opened on and the bytes it first saw
//! (`original`), so a refresh can show what changed between two stops. This
//! module is deliberately self-contained (it has no `crate::` references), so
//! `rustc --test src/memwatch.rs` can compile it as its own crate root.

/// One watched memory region.
pub struct MemoryWatch {
    /// Address the watch was opened on.
    pub address: u64,
    /// Most recently read bytes at `address`.
    pub bytes: Vec<u8>,
    /// Bytes from the first read; kept across refreshes for diffing.
    pub original: Vec<u8>,
    /// How many times the watch has been refreshed.
    pub refresh_count: u32,
}

/// Parse an address as typed or pasted from a log.
///
/// `0x7ffd1234` and `7ffd1234` are hexadecimal, `1407321684` is decimal. An
/// unprefixed value made only of decimal digits is read as decimal, because
/// that is how fully expanded addresses appear in logs; anything containing a
/// hex letter is read as hexadecimal.
pub fn parse_address(text: &str) -> Option<u64> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let (digits, radix) = match text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
        Some(hex) => (hex, 16),
        // No prefix: plain digits are decimal, everything else is hex.
        None if text.chars().all(|c| c.is_ascii_digit()) => (text, 10),
        None => (text, 16),
    };
    // Reject signs, underscores and other clutter `from_str_radix` tolerates.
    if digits.is_empty() || !digits.chars().all(|c| c.is_digit(radix)) {
        return None;
    }
    u64::from_str_radix(digits, radix).ok()
}

/// Decode one hex dump token, or `None` if it is not exactly two hex digits.
fn hex_byte(token: &str) -> Option<u8> {
    if token.len() != 2 {
        return None;
    }
    u8::from_str_radix(token, 16).ok()
}

/// Collect the hex byte pairs from a dump such as
/// `7ffd1234: 48 65 6c 6c 6f 20 Hello`.
///
/// The address prefix before the colon and the trailing ASCII column are
/// ignored. The ASCII column starts at the first token that is not exactly
/// two hex digits, so it is dropped along with everything after it on a line.
pub fn parse_dump(text: &str) -> Vec<u8> {
    let mut out = Vec::new();
    for line in text.lines() {
        // Everything before the colon is the address, not data.
        let body = match line.find(':') {
            Some(i) => &line[i + 1..],
            None => line,
        };
        for token in body.split_whitespace() {
            match hex_byte(token) {
                Some(byte) => out.push(byte),
                // First non-pair token marks the ASCII column (or junk).
                None => break,
            }
        }
    }
    out
}

/// Open a watch: the dump becomes both the current bytes and the original.
pub fn new(address: u64, dump: &[u8]) -> MemoryWatch {
    MemoryWatch {
        address,
        bytes: dump.to_vec(),
        original: dump.to_vec(),
        refresh_count: 0,
    }
}

/// Re-read the watched address while stepping.
///
/// The new dump replaces `bytes`, the original snapshot and the address are
/// kept, and the refresh counter advances (saturating at `u32::MAX`).
pub fn refresh(watch: &MemoryWatch, dump: &[u8]) -> MemoryWatch {
    MemoryWatch {
        address: watch.address,
        bytes: dump.to_vec(),
        original: watch.original.clone(),
        refresh_count: watch.refresh_count.saturating_add(1),
    }
}

/// Indices where the current bytes differ from the original snapshot.
///
/// A byte with no original counterpart (the region grew) counts as changed.
pub fn changed(watch: &MemoryWatch) -> Vec<usize> {
    (0..watch.bytes.len())
        .filter(|&i| watch.original.get(i) != Some(&watch.bytes[i]))
        .collect()
}

/// Read four bytes at `offset` as a `u32`, or `None` when the watch is short.
pub fn as_u32(watch: &MemoryWatch, offset: usize, little_endian: bool) -> Option<u32> {
    let end = offset.checked_add(4)?;
    let slice = watch.bytes.get(offset..end)?;
    let mut raw = [0u8; 4];
    raw.copy_from_slice(slice);
    Some(if little_endian {
        u32::from_le_bytes(raw)
    } else {
        u32::from_be_bytes(raw)
    })
}

/// One-line status: `0x7ffd1234: 16 byte(s), 2 changed, 3 refresh(es)`.
pub fn summary(watch: &MemoryWatch) -> String {
    format!(
        "0x{:x}: {} byte(s), {} changed, {} refresh(es)",
        watch.address,
        watch.bytes.len(),
        changed(watch).len(),
        watch.refresh_count
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_address_forms() {
        assert_eq!(parse_address("0x7ffd1234"), Some(0x7ffd_1234));
        assert_eq!(parse_address("0X7FFD1234"), Some(0x7ffd_1234));
        assert_eq!(parse_address("7ffd1234"), Some(0x7ffd_1234));
        assert_eq!(parse_address("1407321684"), Some(1_407_321_684));
        assert_eq!(parse_address("  0x10  "), Some(16));
    }

    #[test]
    fn parse_address_invalid() {
        assert_eq!(parse_address(""), None);
        assert_eq!(parse_address("0x"), None);
        assert_eq!(parse_address("nope"), None);
        assert_eq!(parse_address("12g4"), None);
        assert_eq!(parse_address("0xzz"), None);
        assert_eq!(parse_address("-5"), None);
        assert_eq!(parse_address("0x1_0000"), None);
        assert_eq!(parse_address("0x1ffffffffffffffff"), None);
    }

    #[test]
    fn parse_dump_two_lines() {
        let text = "7ffd1234: 48 65 6c 6c 6f 20 57 6f 72 6c 64  Hello World\n\
                    7ffd1240: 21 00  !.\n";
        assert_eq!(parse_dump(text), b"Hello World!\0".to_vec());
    }

    #[test]
    fn new_sets_original() {
        let watch = new(0x1000, &[1, 2, 3]);
        assert_eq!(watch.address, 0x1000);
        assert_eq!(watch.bytes, vec![1, 2, 3]);
        assert_eq!(watch.original, vec![1, 2, 3]);
        assert_eq!(watch.refresh_count, 0);
    }

    #[test]
    fn refresh_keeps_original_and_counts() {
        let watch = new(0x1000, &[1, 2, 3]);
        let once = refresh(&watch, &[1, 9, 3]);
        assert_eq!(once.address, 0x1000);
        assert_eq!(once.bytes, vec![1, 9, 3]);
        assert_eq!(once.original, vec![1, 2, 3]);
        assert_eq!(once.refresh_count, 1);

        // Refreshing a refreshed watch chains: original stays the first read.
        let twice = refresh(&once, &[0, 0, 0]);
        assert_eq!(twice.original, vec![1, 2, 3]);
        assert_eq!(twice.refresh_count, 2);
    }

    #[test]
    fn changed_indices() {
        let watch = refresh(&new(0, &[1, 2, 3, 4]), &[1, 9, 3, 8]);
        assert_eq!(changed(&watch), vec![1, 3]);

        // Shrunk region: missing originals are not reported.
        let shorter = refresh(&new(0, &[1, 2, 3]), &[1, 2]);
        assert_eq!(changed(&shorter), Vec::<usize>::new());

        // Grown region: bytes with no original counterpart count as changed.
        let longer = refresh(&new(0, &[1]), &[1, 2]);
        assert_eq!(changed(&longer), vec![1]);
    }

    #[test]
    fn as_u32_little_and_big_endian() {
        let watch = new(0, &[0x01, 0x02, 0x03, 0x04, 0x05]);
        assert_eq!(as_u32(&watch, 0, true), Some(0x0403_0201));
        assert_eq!(as_u32(&watch, 0, false), Some(0x0102_0304));
        assert_eq!(as_u32(&watch, 1, true), Some(0x0504_0302));
    }

    #[test]
    fn as_u32_short_is_none() {
        let watch = new(0, &[1, 2, 3]);
        assert_eq!(as_u32(&watch, 0, true), None);
        assert_eq!(as_u32(&watch, 1, true), None);
        assert_eq!(as_u32(&new(0, &[]), 0, false), None);
        // Out-of-range offset must not overflow `offset + 4`.
        assert_eq!(as_u32(&new(0, &[1, 2, 3, 4]), usize::MAX, true), None);
    }

    #[test]
    fn summary_line() {
        let watch = new(0x7ffd_1234, &[0u8; 16]);
        let watch = refresh(&watch, &[0u8; 16]);
        let watch = refresh(&watch, &[0u8; 16]);
        assert_eq!(
            summary(&watch),
            "0x7ffd1234: 16 byte(s), 0 changed, 2 refresh(es)"
        );

        let mut dump = vec![0u8; 16];
        dump[0] = 1;
        dump[1] = 2;
        let watch = refresh(&watch, &dump);
        assert_eq!(
            summary(&watch),
            "0x7ffd1234: 16 byte(s), 2 changed, 3 refresh(es)"
        );
    }

    #[test]
    fn empty_dump() {
        let watch = new(0x1000, &[]);
        assert!(watch.bytes.is_empty());
        assert!(watch.original.is_empty());
        assert!(changed(&watch).is_empty());
        assert_eq!(
            summary(&watch),
            "0x1000: 0 byte(s), 0 changed, 0 refresh(es)"
        );
        assert_eq!(parse_dump(""), Vec::<u8>::new());
    }
}
