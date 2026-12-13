//! SHA-256 checksums for release artifacts.
//!
//! Release pages publish an artifact next to a checksum file, usually a line
//! like `<hex>  app-release.apk` or `<hex> *app-release.apk`. This module keeps
//! the digest, checksum-file parsing and comparison together so the artifact
//! view can report a match without pulling in a hashing crate.

/// SHA-256 of `bytes` as 64 lowercase hex characters.
pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = sha256_digest(bytes);
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut text = String::with_capacity(64);
    for byte in digest {
        // One byte is two hex digits; indexing avoids a formatting dependency.
        text.push(HEX[(byte >> 4) as usize] as char);
        text.push(HEX[(byte & 0x0f) as usize] as char);
    }
    text
}

fn sha256_digest(bytes: &[u8]) -> [u8; 32] {
    let mut state = SHA256_INITIAL;
    let mut blocks = bytes.chunks_exact(64);
    for block in &mut blocks {
        let Ok(block) = <&[u8; 64]>::try_from(block) else {
            continue;
        };
        sha256_compress(&mut state, block);
    }

    // Pad the tail in one or two blocks. With 56 or more remaining bytes the
    // 0x80 marker and the 64-bit length no longer fit in one block.
    let remainder = blocks.remainder();
    let mut tail = [0u8; 128];
    tail[..remainder.len()].copy_from_slice(remainder);
    tail[remainder.len()] = 0x80;
    let tail_len = if remainder.len() < 56 { 64 } else { 128 };
    let bit_len = (bytes.len() as u64).wrapping_mul(8);
    tail[tail_len - 8..tail_len].copy_from_slice(&bit_len.to_be_bytes());

    for block in tail[..tail_len].chunks_exact(64) {
        let Ok(block) = <&[u8; 64]>::try_from(block) else {
            continue;
        };
        sha256_compress(&mut state, block);
    }

    let mut digest = [0u8; 32];
    for (index, word) in state.iter().enumerate() {
        digest[index * 4..index * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    digest
}

fn sha256_compress(state: &mut [u32; 8], block: &[u8; 64]) {
    let mut schedule = [0u32; 64];
    for (word, bytes) in schedule.iter_mut().zip(block.chunks_exact(4)) {
        *word = u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
    }
    for index in 16..64 {
        let s0 = schedule[index - 15].rotate_right(7)
            ^ schedule[index - 15].rotate_right(18)
            ^ (schedule[index - 15] >> 3);
        let s1 = schedule[index - 2].rotate_right(17)
            ^ schedule[index - 2].rotate_right(19)
            ^ (schedule[index - 2] >> 10);
        schedule[index] = schedule[index - 16]
            .wrapping_add(s0)
            .wrapping_add(schedule[index - 7])
            .wrapping_add(s1);
    }

    let mut a = state[0];
    let mut b = state[1];
    let mut c = state[2];
    let mut d = state[3];
    let mut e = state[4];
    let mut f = state[5];
    let mut g = state[6];
    let mut h = state[7];

    for index in 0..64 {
        let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
        let choice = (e & f) ^ ((!e) & g);
        let temp1 = h
            .wrapping_add(s1)
            .wrapping_add(choice)
            .wrapping_add(SHA256_K[index])
            .wrapping_add(schedule[index]);
        let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
        let majority = (a & b) ^ (a & c) ^ (b & c);
        let temp2 = s0.wrapping_add(majority);

        h = g;
        g = f;
        f = e;
        e = d.wrapping_add(temp1);
        d = c;
        c = b;
        b = a;
        a = temp1.wrapping_add(temp2);
    }

    state[0] = state[0].wrapping_add(a);
    state[1] = state[1].wrapping_add(b);
    state[2] = state[2].wrapping_add(c);
    state[3] = state[3].wrapping_add(d);
    state[4] = state[4].wrapping_add(e);
    state[5] = state[5].wrapping_add(f);
    state[6] = state[6].wrapping_add(g);
    state[7] = state[7].wrapping_add(h);
}

/// Split one `sha256sum`-style line into `(hex, file)`.
///
/// The two separators emitted by common checksum tools are accepted: two
/// spaces for text mode and ` *` for binary mode. The digest must be a complete
/// 64-digit SHA-256 value and the file name must be present.
pub fn parse_checksum_text(text: &str) -> Option<(String, String)> {
    // Checksum files usually end with a newline; it is not part of the name.
    let line = text.trim_end_matches(|c| c == '\r' || c == '\n');
    let separator = line.find(' ')?;
    let hex = &line[..separator];
    let rest = &line[separator + 1..];

    if hex.len() != 64 || !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }

    let file = if let Some(file) = rest.strip_prefix(' ') {
        file
    } else if let Some(file) = rest.strip_prefix('*') {
        file
    } else {
        return None;
    };

    // A checksum without a file name cannot identify the artifact, and a
    // second line would not fit the single `(hex, file)` result.
    if file.is_empty() || file.contains('\r') || file.contains('\n') {
        return None;
    }

    Some((hex.to_string(), file.to_string()))
}

/// Compare two hex digests without caring about their case.
pub fn matches(computed: &str, expected: &str) -> bool {
    computed.eq_ignore_ascii_case(expected)
}

/// True when `bytes` hash to `expected`.
pub fn verify(bytes: &[u8], expected: &str) -> bool {
    matches(&sha256_hex(bytes), expected)
}

/// One-line result for the artifact view.
pub fn summary(ok: bool, file: &str) -> String {
    format!("{file}: checksum {}", if ok { "ok" } else { "mismatch" })
}

const SHA256_INITIAL: [u32; 8] = [
    0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
];

const SHA256_K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_empty_input_matches_fips_vector() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
    }

    #[test]
    fn sha256_abc_matches_fips_vector() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn sha256_56_byte_input_needs_two_padding_blocks() {
        // 56 bytes leave exactly 8 bytes in the first block after 0x80, so the
        // length must move to a second block.
        let input = b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq";
        assert_eq!(input.len(), 56);
        assert_eq!(
            sha256_hex(input),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
    }

    #[test]
    fn parses_two_space_checksum_line() {
        let line = concat!(
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
            "  app-release.apk"
        );
        assert_eq!(
            parse_checksum_text(line),
            Some((
                "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad".to_string(),
                "app-release.apk".to_string()
            ))
        );
    }

    #[test]
    fn parses_binary_mode_star_checksum_line() {
        let line = concat!(
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
            " *app-release.apk"
        );
        assert_eq!(
            parse_checksum_text(line),
            Some((
                "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad".to_string(),
                "app-release.apk".to_string()
            ))
        );
    }

    #[test]
    fn malformed_checksum_text_is_none() {
        assert_eq!(parse_checksum_text("not a checksum"), None);
        assert_eq!(parse_checksum_text("abc  app-release.apk"), None);
        assert_eq!(
            parse_checksum_text(
                "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad  "
            ),
            None
        );
    }

    #[test]
    fn matches_ignores_hex_case() {
        assert!(matches("ABC123", "abc123"));
        assert!(!matches("abc123", "abc124"));
    }

    #[test]
    fn verify_compares_the_computed_digest() {
        let digest = sha256_hex(b"artifact");
        assert!(verify(b"artifact", &digest.to_ascii_uppercase()));
        assert!(!verify(b"artifact", &sha256_hex(b"other")));
    }

    #[test]
    fn summary_reports_file_and_result() {
        assert_eq!(summary(true, "app-release.apk"), "app-release.apk: checksum ok");
        assert_eq!(
            summary(false, "app-release.apk"),
            "app-release.apk: checksum mismatch"
        );
    }
}
