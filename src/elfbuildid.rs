//! ELF build-id extraction.
//!
//! An unstripped ELF binary carries a GNU build-id note written by the linker.
//! Reading that note and matching it against the id the toolchain reports
//! proves the artifact and the reported build are the same binary. This module
//! is std-only and self-contained so it can be compiled and tested on its own.

/// ELF magic: `0x7f` followed by `ELF`.
pub fn elf_magic(bytes: &[u8]) -> bool {
    bytes.starts_with(&[0x7f, b'E', b'L', b'F'])
}

/// Read a little-endian `u32` at `at`, or `None` when four bytes do not fit.
fn u32_le(bytes: &[u8], at: usize) -> Option<u32> {
    let raw = bytes.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]))
}

/// Lowercase hex, two digits per byte.
fn to_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut text = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        // One byte is two hex digits; indexing avoids a formatting dependency.
        text.push(HEX[(byte >> 4) as usize] as char);
        text.push(HEX[(byte & 0x0f) as usize] as char);
    }
    text
}

/// Scan `bytes` for the first GNU build-id note and return its descriptor as
/// lowercase hex.
///
/// A note is a 12-byte header (`namesz`, `descsz`, `type`, all little-endian)
/// followed by the padded name and descriptor. The header values are checked
/// before slicing so arbitrary or truncated input cannot panic. The scan is
/// byte by byte because a note blob may start at any offset inside a section.
pub fn parse_elf_notes(bytes: &[u8]) -> Option<String> {
    const NOTE_HEADER: usize = 12;
    const GNU_NAME_LEN: usize = 4;
    const NT_GNU_BUILD_ID: u32 = 3;

    for start in 0..bytes.len() {
        let Some(namesz) = u32_le(bytes, start) else {
            continue;
        };
        let Some(descsz) = u32_le(bytes, start + 4) else {
            continue;
        };
        let Some(kind) = u32_le(bytes, start + 8) else {
            continue;
        };
        // The build-id note has a 4-byte owner name and an 8..=64 byte id; the
        // range rejects unrelated notes whose descriptor is a different size.
        if namesz != GNU_NAME_LEN as u32 || kind != NT_GNU_BUILD_ID || !(8..=64).contains(&descsz)
        {
            continue;
        }

        let name_start = start + NOTE_HEADER;
        let Some(name) = bytes.get(name_start..name_start + GNU_NAME_LEN) else {
            continue;
        };
        if name != b"GNU\0".as_slice() {
            continue;
        }

        // The name is exactly four bytes, so the descriptor starts right after
        // it; the descriptor's own padding is irrelevant once the id is read.
        let desc_start = name_start + GNU_NAME_LEN;
        let Some(desc) = bytes.get(desc_start..desc_start + descsz as usize) else {
            continue;
        };
        return Some(to_hex(desc));
    }
    None
}

/// Extract the `Build ID: <hex>` value from `readelf -n` output.
pub fn parse_readelf(text: &str) -> Option<String> {
    const MARKER: &str = "Build ID:";
    for line in text.lines() {
        let Some(at) = line.find(MARKER) else {
            continue;
        };
        // readelf prints the id as the first token after the marker; anything
        // after it (or an empty value) is not part of the id.
        let rest = line[at + MARKER.len()..].trim();
        let id = rest.split_whitespace().next().unwrap_or("");
        if !id.is_empty() {
            return Some(id.to_string());
        }
    }
    None
}

/// Canonical build-id form: lowercase with spaces and colons removed.
pub fn format(id: &str) -> String {
    id.chars()
        .filter(|ch| !ch.is_whitespace() && *ch != ':')
        .map(|ch| ch.to_ascii_lowercase())
        .collect()
}

/// Compare two build ids after normalization.
pub fn matches(a: &str, b: &str) -> bool {
    format(a) == format(b)
}

/// Human-readable one-line summary for the build-id view.
pub fn summary(id: Option<&str>) -> String {
    match id {
        Some(id) => std::format!("build id {id}"),
        None => "no build id".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Hand-build a GNU build-id note: header, owner name, descriptor, padding.
    fn note_fixture(desc: &[u8]) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&4u32.to_le_bytes()); // namesz, "GNU\0"
        bytes.extend_from_slice(&(desc.len() as u32).to_le_bytes()); // descsz
        bytes.extend_from_slice(&3u32.to_le_bytes()); // NT_GNU_BUILD_ID
        bytes.extend_from_slice(b"GNU\0");
        bytes.extend_from_slice(desc);
        // Notes are 4-byte aligned; pad the tail like the linker does.
        while bytes.len() % 4 != 0 {
            bytes.push(0);
        }
        bytes
    }

    const DESC: [u8; 16] = [
        0x01, 0x23, 0x45, 0x67, 0x89, 0xab, 0xcd, 0xef, 0xfe, 0xdc, 0xba, 0x98, 0x76, 0x54, 0x32,
        0x10,
    ];
    const DESC_HEX: &str = "0123456789abcdeffedcba9876543210";

    #[test]
    fn elf_magic_accepts_elf_header() {
        assert!(elf_magic(b"\x7fELF"));
        assert!(elf_magic(b"\x7fELF\x02\x01\x01"));
    }

    #[test]
    fn elf_magic_rejects_other_bytes() {
        assert!(!elf_magic(b"ELF"));
        assert!(!elf_magic(b"\x7fELG"));
        assert!(!elf_magic(b"\x7f\x45\x4c"));
    }

    #[test]
    fn parses_gnu_build_id_note() {
        let note = note_fixture(&DESC);
        assert_eq!(parse_elf_notes(&note), Some(DESC_HEX.to_string()));
    }

    #[test]
    fn skips_garbage_before_note() {
        let mut blob = vec![0xaa; 7];
        blob.extend_from_slice(&note_fixture(&DESC));
        assert_eq!(parse_elf_notes(&blob), Some(DESC_HEX.to_string()));
    }

    #[test]
    fn parse_elf_notes_returns_none_without_build_id() {
        assert_eq!(parse_elf_notes(&[0u8; 32]), None);

        // Right shape but the wrong note type.
        let mut wrong_type = note_fixture(&DESC);
        wrong_type[8..12].copy_from_slice(&1u32.to_le_bytes());
        assert_eq!(parse_elf_notes(&wrong_type), None);

        // Descriptor outside the accepted 8..=64 byte range.
        assert_eq!(parse_elf_notes(&note_fixture(&[0u8; 7])), None);
        assert_eq!(parse_elf_notes(&note_fixture(&[0u8; 65])), None);

        // Header claims a descriptor that the input does not contain.
        let mut truncated = note_fixture(&DESC);
        truncated.truncate(truncated.len() - 4);
        assert_eq!(parse_elf_notes(&truncated), None);
    }

    #[test]
    fn parses_readelf_build_id() {
        let text = "ELF Header:\n  Class: ELF64\n\nDisplaying notes found in: \
                    .note.gnu.build-id\n  Owner                Data size        \
                    Description\n  GNU                  0x00000010       \
                    NT_GNU_BUILD_ID (unique build ID bitstring)\n    Build ID: \
                    0123456789abcdef\n";
        assert_eq!(parse_readelf(text), Some("0123456789abcdef".to_string()));
    }

    #[test]
    fn parse_readelf_without_build_id_is_none() {
        assert_eq!(parse_readelf("ELF Header:\n  Class: ELF64\n"), None);
        assert_eq!(parse_readelf("    Build ID:   \n"), None);
    }

    #[test]
    fn matches_ignores_case_spaces_and_colons() {
        assert!(matches("AB:CD EF", "abcdef"));
        assert!(matches("0123:4567", "01234567"));
    }

    #[test]
    fn matches_rejects_different_ids() {
        assert!(!matches("abcdef", "abcdee"));
        assert!(!matches("abc", "abcd"));
    }

    #[test]
    fn format_canonicalizes_id() {
        assert_eq!(format(" AB:CD:EF "), "abcdef");
        assert_eq!(format("0123456789ABCDEF"), "0123456789abcdef");
    }

    #[test]
    fn summary_reports_id_or_absence() {
        assert_eq!(summary(Some("abc123")), "build id abc123");
        assert_eq!(summary(None), "no build id");
    }

    #[test]
    fn empty_input_has_no_magic_or_note() {
        assert!(!elf_magic(&[]));
        assert_eq!(parse_elf_notes(&[]), None);
    }
}
