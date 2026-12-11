//! CRC-32 checksums using the IEEE 802.3 polynomial.
//!
//! This module is deliberately self-contained (it has no `crate::` references),
//! so `rustc --test src/crc32.rs` can compile it as its own crate root.

/// Reflected form of the IEEE 802.3 polynomial (0x04C11DB7).
const POLYNOMIAL: u32 = 0xEDB8_8320;

/// Initial value of the CRC register before any bytes are processed.
const INIT: u32 = 0xFFFF_FFFF;

/// Computes the CRC-32 (IEEE 802.3) checksum of `bytes`.
pub fn crc32(bytes: &[u8]) -> u32 {
    !crc32_raw(INIT, bytes)
}

/// Formats the CRC-32 of `bytes` as eight lowercase hexadecimal digits.
pub fn crc32_hex(bytes: &[u8]) -> String {
    format!("{:08x}", crc32(bytes))
}

/// Continues a CRC-32 computation over `bytes`.
///
/// `state` is a finished CRC (the value returned by [`crc32`] or by an earlier
/// call to this function); pass `0` to start. Each call undoes the final xor on
/// entry and reapplies it on exit, so chained calls produce the same result as
/// one call over the concatenated input:
///
/// ```
/// use rstudio::crc32::{crc32, crc32_update};
/// let a = b"1234";
/// let b = b"56789";
/// assert_eq!(crc32_update(crc32_update(0, a), b), crc32(b"123456789"));
/// ```
pub fn crc32_update(state: u32, bytes: &[u8]) -> u32 {
    // The loop works on the raw register (initial 0xFFFF_FFFF, no final xor).
    // Xor in/out per call keeps the public state a normal, finished CRC.
    !crc32_raw(!state, bytes)
}

/// Feeds `bytes` into a raw CRC register.
///
/// This is the shared core of the one-shot and streaming entry points. The
/// caller owns the initial value and final xor so both forms stay consistent.
fn crc32_raw(mut state: u32, bytes: &[u8]) -> u32 {
    for &byte in bytes {
        state ^= u32::from(byte);
        for _ in 0..8 {
            // Branch-free equivalent of `if state & 1 == 1 { ... }`.
            let mask = 0u32.wrapping_sub(state & 1);
            state = (state >> 1) ^ (POLYNOMIAL & mask);
        }
    }
    state
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standard_check_vector() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    }

    #[test]
    fn empty_input_is_zero() {
        assert_eq!(crc32(b""), 0);
        assert_eq!(crc32_update(0, b""), 0);
    }

    #[test]
    fn hex_is_eight_lowercase_digits() {
        assert_eq!(crc32_hex(b"123456789"), "cbf43926");
        assert_eq!(crc32_hex(b""), "00000000");
    }

    #[test]
    fn streaming_matches_one_shot() {
        let data = b"123456789";

        // Each call accepts and returns a finished CRC, starting from 0.
        let first = crc32_update(0, &data[..4]);
        let streamed = crc32_update(first, &data[4..]);

        assert_eq!(streamed, crc32(data));
    }

    #[test]
    fn streaming_many_chunks_matches_one_shot() {
        let data = b"the quick brown fox jumps over the lazy dog";
        let mut state = 0;
        for chunk in data.chunks(3) {
            state = crc32_update(state, chunk);
        }

        assert_eq!(state, crc32(data));
    }

    #[test]
    fn unicode_bytes() {
        let text = "héllo 世界 🦀";
        assert_eq!(crc32(text.as_bytes()), 0x6FE1_3D73);
    }
}
