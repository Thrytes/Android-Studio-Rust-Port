//! Native page-size compatibility for 16 KB Android devices.
//!
//! Android 15 can run on a 16 KB page kernel. A native library has to agree
//! with the device at two independent layers: the ELF inside the `.so` needs
//! every `PT_LOAD` segment aligned to the page size, and the APK has to store
//! that `.so` at a page-aligned archive offset because the loader mmaps it in
//! place. Either layer can be wrong on its own, so they are parsed and checked
//! separately.
//!
//! Everything here works on the text that `readelf -l` and a ZIP listing
//! print; no ELF or ZIP bytes are decoded. Std only.

/// One program header row from `readelf -l`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ElfSegment {
    /// Segment type word, e.g. `LOAD`.
    pub ty: String,
    /// The `Align` column, in bytes.
    pub align: u64,
}

/// One file inside an APK listing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZipEntry {
    pub name: String,
    /// Offset of the entry's data in the archive, in bytes.
    pub compressed_offset: u64,
    /// True for `stored` (no compression), false for `deflated`.
    pub stored: bool,
}

/// Page sizes Android targets: the classic 4 KB and the 16 KB devices.
const PAGE_SIZES: [u64; 2] = [4096, 16384];

/// The page sizes a compatibility report should check.
pub fn page_sizes() -> &'static [u64] {
    &PAGE_SIZES
}

/// Parse `readelf -l` program header rows.
///
/// Each row contributes its type word (`LOAD`, `GNU_STACK`, ...) and the last
/// hex column, which readelf prints as `Align`. Header and section-mapping
/// lines are skipped because they do not end in a hex column. 64-bit rows wrap
/// unless `-W` is passed; a continuation starting with a hex column is folded
/// back into its row so the real `Align` stays last.
pub fn parse_elf(text: &str) -> Vec<ElfSegment> {
    let mut segments = Vec::new();
    let mut lines = text.lines().peekable();
    while let Some(line) = lines.next() {
        let mut words: Vec<&str> = line.split_whitespace().collect();

        // A wrapped row ends after PhysAddr with only four words; the next line
        // starts with the remaining hex columns. Joining keeps the first half
        // from being read as a segment whose align is 0.
        while words.len() < 8 {
            let Some(next) = lines.peek() else { break };
            let continues = next
                .split_whitespace()
                .next()
                .is_some_and(|word| parse_hex(word).is_some());
            if !continues {
                break;
            }
            if let Some(next_line) = lines.next() {
                words.extend(next_line.split_whitespace());
            }
        }

        let Some(ty) = words.first() else { continue };
        // readelf type words are all uppercase (`LOAD`, `GNU_STACK`); prose
        // such as "There are ... offset 64" also ends in a hex-looking number
        // and must not become a segment.
        if !ty.chars().all(|c| c.is_ascii_uppercase() || c == '_') {
            continue;
        }
        let Some(align) = words.last().and_then(|word| parse_hex(word)) else {
            continue;
        };
        segments.push(ElfSegment {
            ty: (*ty).to_string(),
            align,
        });
    }
    segments
}

/// True when every `LOAD` segment is aligned to `page_size`.
///
/// A zero align counts as incompatible even though 0 is technically a
/// multiple of everything: it means the ELF never declared an alignment.
/// Non-`LOAD` segments (stack, notes, ...) are not mapped at the page size and
/// are ignored; an ELF with no `LOAD` segments is vacuously compatible.
pub fn elf_compatible(segments: &[ElfSegment], page_size: u64) -> bool {
    // Guard the modulo: a zero page size is bad caller input, not a match.
    if page_size == 0 {
        return false;
    }
    segments
        .iter()
        .filter(|segment| segment.ty == "LOAD")
        .all(|segment| segment.align != 0 && segment.align % page_size == 0)
}

/// Parse one ZIP entry per line: `name offset stored|deflated`.
///
/// Offsets are decimal bytes, the form a ZIP listing prints; a `0x` prefix is
/// accepted too. Lines with an unknown method or a non-numeric offset are
/// skipped rather than guessed.
pub fn zip_parse(text: &str) -> Vec<ZipEntry> {
    let mut entries = Vec::new();
    for line in text.lines() {
        let mut words = line.split_whitespace();
        let (Some(name), Some(offset), Some(method)) = (words.next(), words.next(), words.next())
        else {
            continue;
        };
        let Some(compressed_offset) = parse_offset(offset) else {
            continue;
        };
        let stored = if method.eq_ignore_ascii_case("stored") {
            true
        } else if method.eq_ignore_ascii_case("deflated") {
            false
        } else {
            continue;
        };
        entries.push(ZipEntry {
            name: name.to_string(),
            compressed_offset,
            stored,
        });
    }
    entries
}

/// True when every stored `.so` starts at a multiple of `page_size`.
///
/// Deflated entries are exempt: the loader inflates them into anonymous memory
/// and never mmaps their archive bytes, so their offset cannot matter. Stored
/// entries that are not `.so` are exempt too - zipalign only promises 4-byte
/// alignment for them, which is all the framework reads.
pub fn apk_aligned(entries: &[ZipEntry], page_size: u64) -> bool {
    // Guard the modulo: a zero page size is bad caller input, not a match.
    if page_size == 0 {
        return false;
    }
    entries
        .iter()
        .filter(|entry| entry.stored && entry.name.ends_with(".so"))
        .all(|entry| entry.compressed_offset % page_size == 0)
}

/// One line for the compatibility report: `ELF aligned, APK aligned` and its
/// three other combinations.
pub fn summary(elf_ok: bool, apk_ok: bool) -> String {
    let elf = if elf_ok {
        "ELF aligned"
    } else {
        "ELF not aligned"
    };
    let apk = if apk_ok {
        "APK aligned"
    } else {
        "APK not aligned"
    };
    format!("{elf}, {apk}")
}

/// One page size checked against both layers of a fixture pair.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Compatibility {
    /// Page size in bytes, e.g. 16384.
    pub page_size: u64,
    /// Every `LOAD` segment is aligned (ELF layer).
    pub elf_ok: bool,
    /// Every stored `.so` starts page-aligned (APK layer).
    pub apk_ok: bool,
}

impl Compatibility {
    /// `16 KB: ELF aligned, APK not aligned`.
    pub fn summary(&self) -> String {
        format!(
            "{} KB: {}",
            self.page_size / 1024,
            summary(self.elf_ok, self.apk_ok)
        )
    }
}

/// Check one page size against both layers of the same fixture pair.
///
/// The two layers stay independent: a library can be ELF-aligned but stored
/// unaligned in the APK, and the result keeps both answers apart.
pub fn check(elf_text: &str, zip_text: &str, page_size: u64) -> Compatibility {
    Compatibility {
        page_size,
        elf_ok: elf_compatible(&parse_elf(elf_text), page_size),
        apk_ok: apk_aligned(&zip_parse(zip_text), page_size),
    }
}

/// Check every Android page size against both layers.
pub fn check_all(elf_text: &str, zip_text: &str) -> Vec<Compatibility> {
    page_sizes()
        .iter()
        .map(|&page_size| check(elf_text, zip_text, page_size))
        .collect()
}

/// Data offset of one ZIP entry from its local header offset.
///
/// A central-directory record points at the local header; the entry data
/// starts after the fixed 30-byte header plus its variable name and extra
/// fields, which is the offset page alignment applies to. Returns `None` for a
/// truncated archive or an offset that is not a local header.
pub fn data_offset(archive: &[u8], local_offset: u64) -> Option<u64> {
    let start = usize::try_from(local_offset).ok()?;
    let header = archive.get(start..start.checked_add(30)?)?;
    if header[0..4] != [0x50, 0x4b, 0x03, 0x04] {
        return None;
    }
    let name = u16::from_le_bytes([header[26], header[27]]) as u64;
    let extra = u16::from_le_bytes([header[28], header[29]]) as u64;
    Some(local_offset + 30 + name + extra)
}

/// Parse a hex column such as `0x4000`; readelf prints every offset this way.
fn parse_hex(word: &str) -> Option<u64> {
    let digits = word
        .strip_prefix("0x")
        .or_else(|| word.strip_prefix("0X"))
        .unwrap_or(word);
    if digits.is_empty() {
        return None;
    }
    u64::from_str_radix(digits, 16).ok()
}

/// Parse a ZIP offset: decimal by default, hex with a `0x` prefix.
fn parse_offset(word: &str) -> Option<u64> {
    match word.strip_prefix("0x").or_else(|| word.strip_prefix("0X")) {
        Some(digits) => u64::from_str_radix(digits, 16).ok(),
        None => word.parse().ok(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Realistic wrapped `readelf -l` output: no `-W`, 64-bit rows.
    const READELF: &str = "\
Elf file type is DYN (Shared object file)
Entry point 0x0
There are 3 program headers, starting at offset 64

Program Headers:
  Type           Offset             VirtAddr           PhysAddr
                 FileSiz            MemSiz              Flags  Align
  LOAD           0x0000000000000000 0x0000000000000000 0x0000000000000000
                 0x0000000000000a1c 0x0000000000000a1c  R E    0x4000
  LOAD           0x0000000000002b28 0x0000000000003b28 0x0000000000003b28
                 0x00000000000001d8 0x00000000000001e0  RW     0x4000
  GNU_STACK      0x0000000000000000 0x0000000000000000 0x0000000000000000
                 0x0000000000000000 0x0000000000000000  RW     0x10

 Section to Segment mapping:
  Segment Sections...
   00
   01     .interp .dynsym
";

    const ZIP_LISTING: &str = "\
lib/arm64-v8a/libfoo.so 0 stored
lib/arm64-v8a/libbar.so 16384 stored
lib/x86_64/libbaz.so 4096 deflated
classes.dex 200 stored
";

    #[test]
    fn parses_program_header_rows_and_skips_headers() {
        let segments = parse_elf(READELF);

        assert_eq!(
            segments,
            vec![
                ElfSegment {
                    ty: "LOAD".into(),
                    align: 0x4000
                },
                ElfSegment {
                    ty: "LOAD".into(),
                    align: 0x4000
                },
                ElfSegment {
                    ty: "GNU_STACK".into(),
                    align: 0x10
                },
            ]
        );
    }

    #[test]
    fn reads_the_align_column_as_hex() {
        let segments = parse_elf("  LOAD 0x0 0x0 0x0 0x0 0x0 0x0 R E 0x4000\n");
        assert_eq!(segments.len(), 1);
        assert_eq!(segments[0].ty, "LOAD");
        assert_eq!(segments[0].align, 16384);

        let segments = parse_elf("  LOAD 0x0 0x0 0x0 0x0 0x0 0x0 R E 0x1000\n");
        assert_eq!(segments[0].align, 4096);
    }

    #[test]
    fn elf_is_compatible_when_load_segments_are_page_multiples() {
        let segments = parse_elf(READELF);

        assert!(elf_compatible(&segments, 4096));
        assert!(elf_compatible(&segments, 16384));
    }

    #[test]
    fn elf_is_incompatible_with_a_smaller_alignment() {
        let segments = parse_elf("  LOAD 0x0 0x0 0x0 0x0 0x0 0x0 R E 0x1000\n");

        assert!(elf_compatible(&segments, 4096));
        assert!(!elf_compatible(&segments, 16384));
    }

    #[test]
    fn zero_align_is_incompatible() {
        let segments = vec![ElfSegment {
            ty: "LOAD".into(),
            align: 0,
        }];

        assert!(!elf_compatible(&segments, 4096));
    }

    #[test]
    fn parses_zip_entries_with_offsets_and_methods() {
        let entries = zip_parse(ZIP_LISTING);

        assert_eq!(entries.len(), 4);
        assert_eq!(entries[0].name, "lib/arm64-v8a/libfoo.so");
        assert_eq!(entries[0].compressed_offset, 0);
        assert!(entries[0].stored);
        assert_eq!(entries[1].compressed_offset, 16384);
        assert!(!entries[2].stored);
        assert!(entries[3].stored);
    }

    #[test]
    fn apk_is_aligned_when_stored_libraries_are_page_multiples() {
        let entries = zip_parse(ZIP_LISTING);

        assert!(apk_aligned(&entries, 4096));
        assert!(apk_aligned(&entries, 16384));
    }

    #[test]
    fn apk_is_misaligned_when_a_stored_library_starts_off_page() {
        let entries = zip_parse("lib/arm64-v8a/libx.so 1234 stored\n");

        assert!(!apk_aligned(&entries, 4096));
        assert!(!apk_aligned(&entries, 16384));
    }

    #[test]
    fn deflated_libraries_are_exempt_from_alignment() {
        let entries = zip_parse("lib/arm64-v8a/libx.so 1234 deflated\n");

        assert!(apk_aligned(&entries, 16384));
    }

    #[test]
    fn stored_non_library_entries_are_not_page_checked() {
        let entries = zip_parse("classes.dex 123 stored\n");

        assert!(apk_aligned(&entries, 16384));
    }

    #[test]
    fn page_sizes_are_the_two_android_targets() {
        assert_eq!(page_sizes(), &[4096, 16384]);
        assert!(page_sizes().contains(&16384));
    }

    #[test]
    fn summary_reports_both_checks() {
        assert_eq!(summary(true, true), "ELF aligned, APK aligned");
        assert_eq!(summary(true, false), "ELF aligned, APK not aligned");
        assert_eq!(summary(false, true), "ELF not aligned, APK aligned");
        assert_eq!(summary(false, false), "ELF not aligned, APK not aligned");
    }

    #[test]
    fn check_reports_each_layer_independently() {
        // A 4 KB-aligned pair: fine for 4 KB, wrong for 16 KB on both layers.
        let elf = "  LOAD 0x0 0x0 0x0 0x0 0x0 0x0 R E 0x1000\n";
        let zip = "lib/arm64-v8a/libx.so 4096 stored\n";
        let at_4k = check(elf, zip, 4096);
        assert!(at_4k.elf_ok && at_4k.apk_ok);
        assert_eq!(at_4k.summary(), "4 KB: ELF aligned, APK aligned");

        let at_16k = check(elf, zip, 16384);
        assert!(!at_16k.elf_ok);
        assert!(!at_16k.apk_ok);
        assert_eq!(at_16k.summary(), "16 KB: ELF not aligned, APK not aligned");

        // One layer can pass while the other fails.
        let mixed = check(elf, "lib/arm64-v8a/libx.so 16384 stored\n", 16384);
        assert!(!mixed.elf_ok);
        assert!(mixed.apk_ok);
    }

    #[test]
    fn check_all_covers_the_android_page_sizes() {
        let report = check_all(READELF, ZIP_LISTING);
        let sizes: Vec<u64> = report.iter().map(|row| row.page_size).collect();
        assert_eq!(sizes, [4096, 16384]);
        assert!(report.iter().all(|row| row.elf_ok && row.apk_ok));
    }

    #[test]
    fn data_offset_skips_the_local_header_and_its_fields() {
        let mut archive = vec![0u8; 64];
        archive[0..4].copy_from_slice(&[0x50, 0x4b, 0x03, 0x04]);
        archive[26] = 5; // name length
        archive[28] = 3; // extra length
        assert_eq!(data_offset(&archive, 0), Some(38));
        // Not a local header.
        assert_eq!(data_offset(&archive, 10), None);
        // Truncated archive and empty input.
        assert_eq!(data_offset(&archive, 40), None);
        assert_eq!(data_offset(&[], 0), None);
    }
}
