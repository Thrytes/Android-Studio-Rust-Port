//! APK zip alignment check for the build tools (`zipalign`), parity item RS-712.
//!
//! An APK is a ZIP archive, and Android maps stored (uncompressed) entries
//! directly out of the file. Every such entry must start on a 4-byte boundary,
//! otherwise the package manager has to copy it at install time. This module
//! parses an entry listing, reports the offending entries and renders the
//! diagnostic and fix command the IDE shows.

/// APK alignment required by `zipalign` and the package manager.
const ALIGNMENT: u64 = 4;

/// One file inside an APK, as listed by the alignment report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub offset: u64,
    pub stored: bool,
}

/// Parse `name offset stored|deflated` lines into entries sorted by name.
///
/// Also reads the real `zipalign -c -v 4` report (`offset name (OK|BAD - n)`),
/// so the IDE can feed the tool's own listing to [`diagnostic`]. The two
/// formats never share a line: one starts with a name, the other with a
/// number.
///
/// Malformed lines are skipped rather than rejected: the listing is a tool
/// report, and one odd line should not hide every other entry.
pub fn parse(text: &str) -> Vec<Entry> {
    let mut entries = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if let Some(entry) = parse_zipalign_line(line) {
            entries.push(entry);
            continue;
        }
        let mut fields = line.split_whitespace();
        let (name, offset, method) =
            match (fields.next(), fields.next(), fields.next(), fields.next()) {
                (Some(name), Some(offset), Some(method), None) => (name, offset, method),
                _ => continue,
            };
        let offset = match offset.parse::<u64>() {
            Ok(offset) => offset,
            Err(_) => continue,
        };
        let stored = match method {
            "stored" => true,
            "deflated" => false,
            _ => continue,
        };
        entries.push(Entry {
            name: name.to_string(),
            offset,
            stored,
        });
    }
    // Sorted by name so two listings can be diffed directly.
    entries.sort_by(|a, b| a.name.cmp(&b.name));
    entries
}

/// Read one `zipalign -c -v` line: `offset name (STATUS)`.
///
/// `(OK)` is a stored entry on the boundary, `(OK - compressed)` is exempt,
/// and `(BAD - n)` is a stored entry `n` bytes past the boundary. Header and
/// verdict lines have no parenthesized status and are ignored.
fn parse_zipalign_line(line: &str) -> Option<Entry> {
    let (offset, rest) = line.split_once(char::is_whitespace)?;
    let offset = offset.parse::<u64>().ok()?;
    let (name, status) = rest.trim_start().rsplit_once(" (")?;
    let status = status.strip_suffix(')')?;
    let stored = if status.starts_with("BAD") {
        true
    } else if status.starts_with("OK") {
        !status.contains("compressed")
    } else {
        return None;
    };
    Some(Entry {
        name: name.to_string(),
        offset,
        stored,
    })
}

/// Whether `entry` violates the alignment boundary.
///
/// Deflated entries are exempt: their bytes must be inflated before use, so
/// they are copied anyway and their file offset never reaches the loader.
/// A zero alignment means no boundary was requested, so nothing can violate it.
fn needs_alignment(entry: &Entry, alignment: u64) -> bool {
    entry.stored && alignment > 0 && !entry.offset.is_multiple_of(alignment)
}

/// Names of the stored entries whose offset is not a multiple of `alignment`, sorted.
pub fn misaligned(entries: &[Entry], alignment: u64) -> Vec<String> {
    let mut names = Vec::new();
    for entry in entries {
        if needs_alignment(entry, alignment) {
            names.push(entry.name.clone());
        }
    }
    names.sort();
    names
}

/// Whether every stored entry starts on the alignment boundary.
pub fn is_aligned(entries: &[Entry], alignment: u64) -> bool {
    !entries
        .iter()
        .any(|entry| needs_alignment(entry, alignment))
}

/// One line per misaligned entry, sorted by entry name.
pub fn diagnostic(entries: &[Entry], alignment: u64) -> Vec<String> {
    let mut lines = Vec::new();
    for entry in entries {
        if needs_alignment(entry, alignment) {
            lines.push(format!(
                "{} at {} (offset {}) not {}-byte aligned",
                entry.name,
                entry.offset,
                entry.offset % alignment,
                alignment
            ));
        }
    }
    lines.sort();
    lines
}

/// The `zipalign` command that rewrites `apk` with 4-byte aligned entries.
pub fn fix_command(apk: &str) -> String {
    format!("zipalign -f {ALIGNMENT} {apk} {apk}.aligned.apk")
}

/// One-line report: `5 entr(ies), 1 misaligned (4-byte)`.
pub fn summary(entries: &[Entry], alignment: u64) -> String {
    format!(
        "{} entr(ies), {} misaligned ({}-byte)",
        entries.len(),
        misaligned(entries, alignment).len(),
        alignment
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, offset: u64, stored: bool) -> Entry {
        Entry {
            name: name.to_string(),
            offset,
            stored,
        }
    }

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|name| name.to_string()).collect()
    }

    #[test]
    fn parse_reads_entries_and_sorts_by_name() {
        let text = "\
res/layout/a.xml 1234 stored
classes.dex 4096 deflated
";
        let entries = parse(text);

        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].name, "classes.dex");
        assert_eq!(entries[0].offset, 4096);
        assert!(!entries[0].stored);
        assert_eq!(entries[1].name, "res/layout/a.xml");
        assert_eq!(entries[1].offset, 1234);
        assert!(entries[1].stored);
    }

    #[test]
    fn parse_skips_malformed_lines() {
        let text = "\
not a listing
missing-method 10
bad-offset nope stored
unknown-method 20 packed
res/layout/a.xml 1234 stored
";
        let entries = parse(text);

        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].name, "res/layout/a.xml");
    }

    #[test]
    fn misaligned_lists_only_stored_offenders_sorted() {
        let entries = vec![
            entry("res/x.xml", 1235, true),
            entry("classes.dex", 4097, false),
            entry("lib/arm64-v8a/libapp.so", 1234, true),
            entry("resources.arsc", 4096, true),
        ];

        assert_eq!(
            misaligned(&entries, 4),
            names(&["lib/arm64-v8a/libapp.so", "res/x.xml"])
        );
    }

    #[test]
    fn is_aligned_checks_the_boundary() {
        let aligned = vec![entry("a.xml", 0, true), entry("b.xml", 4096, true)];
        assert!(is_aligned(&aligned, 4));

        let off = vec![entry("a.xml", 1234, true)];
        assert!(!is_aligned(&off, 4));
    }

    #[test]
    fn deflated_entries_are_exempt() {
        let entries = vec![entry("classes.dex", 4097, false)];

        assert!(is_aligned(&entries, 4));
        assert!(misaligned(&entries, 4).is_empty());
        assert!(diagnostic(&entries, 4).is_empty());
    }

    #[test]
    fn diagnostic_names_offset_and_alignment() {
        let entries = vec![
            entry("res/layout/a.xml", 1234, true),
            entry("ok.bin", 4096, true),
        ];

        assert_eq!(
            diagnostic(&entries, 4),
            names(&["res/layout/a.xml at 1234 (offset 2) not 4-byte aligned"])
        );
    }

    #[test]
    fn fix_command_aligns_to_four_bytes() {
        assert_eq!(
            fix_command("app.apk"),
            "zipalign -f 4 app.apk app.apk.aligned.apk"
        );
    }

    #[test]
    fn summary_counts_entries_and_offenders() {
        let entries = vec![
            entry("a", 0, true),
            entry("b", 4, true),
            entry("c", 8, true),
            entry("d", 4096, true),
            entry("e", 1234, true),
        ];

        assert_eq!(summary(&entries, 4), "5 entr(ies), 1 misaligned (4-byte)");
    }

    #[test]
    fn parse_real_zipalign_report_of_misaligned_apk() {
        // Captured from build-tools 35.0.1 on a deliberately misaligned zip:
        // res/raw/data.bin is stored at offset 111 (111 % 4 == 3).
        let text = "\
Verifying alignment of .\\misaligned.apk (4)...
      49 AndroidManifest.xml (OK - compressed)
     111 res/raw/data.bin (BAD - 3)
Verification FAILED
";
        let entries = parse(text);

        assert_eq!(entries.len(), 2);
        assert!(!is_aligned(&entries, 4));
        assert_eq!(misaligned(&entries, 4), names(&["res/raw/data.bin"]));
        assert_eq!(
            diagnostic(&entries, 4),
            names(&["res/raw/data.bin at 111 (offset 3) not 4-byte aligned"])
        );
    }

    #[test]
    fn parse_real_zipalign_report_of_aligned_apk() {
        // Captured from the signed demo APK: odd offsets are all compressed.
        let text = "\
Verifying alignment of app.apk (4)...
      87 META-INF/com/android/build/gradle/app-metadata.properties (OK - compressed)
    1719 classes3.dex (OK - compressed)
     864 resources.arsc (OK)
Verification succesful
";
        let entries = parse(text);

        assert_eq!(entries.len(), 3);
        assert!(is_aligned(&entries, 4));
        assert!(diagnostic(&entries, 4).is_empty());
    }

    #[test]
    fn empty_input_is_aligned() {
        assert!(parse("").is_empty());
        assert!(misaligned(&[], 4).is_empty());
        assert!(is_aligned(&[], 4));
        assert!(diagnostic(&[], 4).is_empty());
        assert_eq!(summary(&[], 4), "0 entr(ies), 0 misaligned (4-byte)");
    }

    #[test]
    fn zero_alignment_is_unconstrained() {
        let entries = vec![entry("a", 1234, true)];

        assert!(is_aligned(&entries, 0));
        assert!(misaligned(&entries, 0).is_empty());
    }
}
