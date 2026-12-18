//! Entry listing for the APK Analyzer, read straight from the ZIP central directory.
//!
//! An APK is a ZIP archive, so the entry list can be recovered without inflating
//! anything: the end of central directory record points at a table that already
//! holds every name and both sizes. Only that table is parsed here; local headers
//! and entry data are never touched.

const EOCD_SIG: u32 = 0x0605_4b50;
const CENTRAL_SIG: u32 = 0x0201_4b50;
const EOCD_LEN: usize = 22;
const CENTRAL_HEADER_LEN: usize = 46;
const ZIP64_U16: u16 = 0xffff;
const ZIP64_U32: u32 = 0xffff_ffff;

/// One file inside an APK.
#[derive(Debug, Clone)]
pub struct ApkEntry {
    pub name: String,
    pub compressed: u64,
    pub uncompressed: u64,
}

impl ApkEntry {
    /// Bytes saved by compression; negative when the stored form is larger.
    ///
    /// The APK holds `compressed` bytes, so this is the difference between
    /// what the file is when inflated and what it costs in the package.
    pub fn saved(&self) -> i64 {
        self.uncompressed as i64 - self.compressed as i64
    }

    /// Compressed size as a percentage of the uncompressed size.
    ///
    /// `0.0` for an empty entry, where the ratio is undefined.
    pub fn ratio(&self) -> f32 {
        if self.uncompressed == 0 {
            return 0.0;
        }
        (self.compressed as f64 / self.uncompressed as f64 * 100.0) as f32
    }
}

/// Why an entry's APK contribution differs from its uncompressed size.
///
/// ZIP entries are either stored (both sizes equal) or deflated: usually
/// smaller in the APK, but already-compressed payloads such as PNG or JAR
/// entries can grow by a few framing bytes.
pub fn size_explanation(entry: &ApkEntry) -> String {
    if entry.compressed == entry.uncompressed {
        return format!(
            "{} is stored: {} bytes on disk and in memory",
            entry.name, entry.compressed
        );
    }
    if entry.compressed < entry.uncompressed {
        let saved = entry.uncompressed - entry.compressed;
        return format!(
            "{}: {} bytes in the APK vs {} uncompressed ({} bytes saved, {:.1}%)",
            entry.name,
            entry.compressed,
            entry.uncompressed,
            saved,
            entry.ratio()
        );
    }
    format!(
        "{}: {} bytes in the APK vs {} uncompressed ({} bytes larger - already-compressed data)",
        entry.name,
        entry.compressed,
        entry.uncompressed,
        entry.compressed - entry.uncompressed
    )
}

/// Read every entry from the ZIP central directory of `bytes`.
///
/// The central directory is authoritative for names and sizes, and it is the
/// only part of the archive that has to be walked to build the Analyzer list.
pub fn entries(bytes: &[u8]) -> Result<Vec<ApkEntry>, String> {
    let eocd = find_eocd(bytes)?;
    let count = read_u16(bytes, eocd + 10, "central directory entry count")?;
    let cd_size = read_u32(bytes, eocd + 12, "central directory size")?;
    let cd_offset = read_u32(bytes, eocd + 16, "central directory offset")?;

    // ZIP64 moves the real values into an extra record; refusing loudly is
    // better than reporting the 0xffffffff placeholder as a real offset.
    if count == ZIP64_U16 || cd_size == ZIP64_U32 || cd_offset == ZIP64_U32 {
        return Err("zip64 is not supported".to_string());
    }

    let cd_offset = cd_offset as usize;
    let cd_end = cd_offset
        .checked_add(cd_size as usize)
        .ok_or_else(|| "central directory range overflows".to_string())?;
    if cd_end > bytes.len() {
        return Err(format!(
            "central directory spans {cd_offset}..{cd_end}, past the end of the file ({} bytes)",
            bytes.len()
        ));
    }

    let mut at = cd_offset;
    let mut result = Vec::with_capacity(count as usize);
    for index in 0..count {
        // Check the fixed header against the declared directory end first, so a
        // short directory is reported as truncated instead of reading EOCD bytes.
        let header_end = at
            .checked_add(CENTRAL_HEADER_LEN)
            .ok_or_else(|| format!("central directory entry {index} offset overflows"))?;
        if header_end > cd_end {
            return Err(format!(
                "central directory entry {index} is truncated: header at {at} does not fit \
                 before the directory end {cd_end}"
            ));
        }

        let signature = read_u32(bytes, at, "central directory signature")?;
        if signature != CENTRAL_SIG {
            return Err(format!(
                "bad central directory signature at offset {at}: expected \
                 0x{CENTRAL_SIG:08x}, found 0x{signature:08x}"
            ));
        }

        let compressed = read_u32(bytes, at + 20, "compressed size")?;
        let uncompressed = read_u32(bytes, at + 24, "uncompressed size")?;
        if compressed == ZIP64_U32 || uncompressed == ZIP64_U32 {
            return Err("zip64 is not supported".to_string());
        }

        let name_len = read_u16(bytes, at + 28, "file name length")? as usize;
        let extra_len = read_u16(bytes, at + 30, "extra field length")? as usize;
        let comment_len = read_u16(bytes, at + 32, "file comment length")? as usize;

        let name_at = at
            .checked_add(CENTRAL_HEADER_LEN)
            .ok_or_else(|| format!("central directory entry {index} name offset overflows"))?;
        let name_bytes = read_bytes(bytes, name_at, name_len, "file name")?;
        // ZIP names are not guaranteed UTF-8; lossy decoding keeps an entry in
        // the list instead of dropping it over one bad byte.
        let name = String::from_utf8_lossy(name_bytes).into_owned();

        let record_end = name_at
            .checked_add(name_len)
            .and_then(|end| end.checked_add(extra_len))
            .and_then(|end| end.checked_add(comment_len))
            .ok_or_else(|| format!("central directory entry {index} length overflows"))?;
        if record_end > cd_end {
            return Err(format!(
                "central directory entry {index} (`{name}`) is truncated: record ends at \
                 {record_end}, central directory ends at {cd_end}"
            ));
        }

        result.push(ApkEntry {
            name,
            compressed: compressed as u64,
            uncompressed: uncompressed as u64,
        });
        at = record_end;
    }
    Ok(result)
}

/// Total uncompressed size of every entry.
pub fn total_uncompressed(entries: &[ApkEntry]) -> u64 {
    // Saturating: only hand-built entries can overflow, and a clamped total is
    // more useful in the Analyzer than a panic.
    entries
        .iter()
        .fold(0u64, |total, entry| total.saturating_add(entry.uncompressed))
}

/// The `count` largest entries by uncompressed size, largest first.
pub fn largest(entries: &[ApkEntry], count: usize) -> Vec<ApkEntry> {
    let mut sorted = entries.to_vec();
    // Stable sort keeps archive order for equal sizes, so the list is deterministic.
    sorted.sort_by(|a, b| b.uncompressed.cmp(&a.uncompressed));
    sorted.truncate(count);
    sorted
}

/// One APK component and the sizes of the entries that belong to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComponentSize {
    /// Component name: `dex`, `resources`, `native`, `assets`, `manifest`,
    /// `signing`, `kotlin` or `other`.
    pub component: String,
    pub entries: usize,
    pub compressed: u64,
    pub uncompressed: u64,
}

impl ComponentSize {
    /// This component's share of `total` uncompressed bytes, as a percentage.
    pub fn share(&self, total: u64) -> f32 {
        if total == 0 {
            return 0.0;
        }
        (self.uncompressed as f64 / total as f64 * 100.0) as f32
    }
}

/// The Analyzer component an APK entry belongs to.
///
/// Follows the APK layout Android packages use: code, resources, native
/// libraries, assets, the manifest, signing metadata and the Kotlin builtins,
/// with anything unrecognised kept as `other` instead of being dropped.
pub fn component_of(name: &str) -> &'static str {
    let normalized = name.replace('\\', "/");
    if normalized == "AndroidManifest.xml" {
        return "manifest";
    }
    if normalized == "resources.arsc" || normalized.starts_with("res/") {
        return "resources";
    }
    if normalized.starts_with("lib/") {
        return "native";
    }
    if normalized.starts_with("assets/") {
        return "assets";
    }
    if normalized.starts_with("META-INF/") {
        return "signing";
    }
    if normalized.starts_with("kotlin/") {
        return "kotlin";
    }
    if normalized.ends_with(".dex") {
        return "dex";
    }
    "other"
}

/// Aggregate entries per component, largest uncompressed first.
///
/// Sums saturate like [`total_uncompressed`], and equal sizes fall back to the
/// component name so the table order is deterministic.
pub fn by_component(entries: &[ApkEntry]) -> Vec<ComponentSize> {
    let mut groups: Vec<ComponentSize> = Vec::new();
    for entry in entries {
        let component = component_of(&entry.name);
        match groups.iter_mut().find(|group| group.component == component) {
            Some(group) => {
                group.entries += 1;
                group.compressed = group.compressed.saturating_add(entry.compressed);
                group.uncompressed = group.uncompressed.saturating_add(entry.uncompressed);
            }
            None => groups.push(ComponentSize {
                component: component.to_string(),
                entries: 1,
                compressed: entry.compressed,
                uncompressed: entry.uncompressed,
            }),
        }
    }
    groups.sort_by(|a, b| {
        b.uncompressed
            .cmp(&a.uncompressed)
            .then_with(|| a.component.cmp(&b.component))
    });
    groups
}

/// Locate the end of central directory record by scanning backwards.
///
/// The record sits at the end of the file, before an optional archive comment,
/// so the search starts at the earliest position it could occupy.
fn find_eocd(bytes: &[u8]) -> Result<usize, String> {
    if bytes.len() < EOCD_LEN {
        return Err(format!(
            "not a zip file: {} bytes is too short for an end of central directory record",
            bytes.len()
        ));
    }

    let mut at = bytes.len() - EOCD_LEN;
    loop {
        // The range is always in bounds here, so this read only fails on a bug.
        if read_u32(bytes, at, "end of central directory signature")? == EOCD_SIG {
            let comment_len =
                read_u16(bytes, at + 20, "end of central directory comment length")? as usize;
            // A signature that happens to sit inside the archive comment would
            // not line up with the recorded comment length, so it is skipped.
            let record_end = at
                .checked_add(EOCD_LEN)
                .and_then(|end| end.checked_add(comment_len));
            if record_end == Some(bytes.len()) {
                return Ok(at);
            }
        }
        if at == 0 {
            break;
        }
        at -= 1;
    }
    Err("not a zip file: end of central directory record not found".to_string())
}

fn read_bytes<'a>(
    bytes: &'a [u8],
    at: usize,
    len: usize,
    what: &str,
) -> Result<&'a [u8], String> {
    let end = at
        .checked_add(len)
        .ok_or_else(|| format!("{what} at offset {at} overflows"))?;
    bytes.get(at..end).ok_or_else(|| {
        format!(
            "{what} is truncated: needs bytes {at}..{end}, file is {} bytes",
            bytes.len()
        )
    })
}

fn read_u16(bytes: &[u8], at: usize, what: &str) -> Result<u16, String> {
    let slice = read_bytes(bytes, at, 2, what)?;
    Ok(u16::from_le_bytes([slice[0], slice[1]]))
}

fn read_u32(bytes: &[u8], at: usize, what: &str) -> Result<u32, String> {
    let slice = read_bytes(bytes, at, 4, what)?;
    Ok(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put_u16(out: &mut Vec<u8>, value: u16) {
        out.extend_from_slice(&value.to_le_bytes());
    }

    fn put_u32(out: &mut Vec<u8>, value: u32) {
        out.extend_from_slice(&value.to_le_bytes());
    }

    fn push_local(out: &mut Vec<u8>, name: &str, data: &[u8]) {
        put_u32(out, 0x0403_4b50);
        put_u16(out, 20); // version needed
        put_u16(out, 0); // flags
        put_u16(out, 0); // stored
        put_u16(out, 0); // mod time
        put_u16(out, 0); // mod date
        put_u32(out, 0); // crc, not checked by the entry list
        put_u32(out, data.len() as u32);
        put_u32(out, data.len() as u32);
        put_u16(out, name.len() as u16);
        put_u16(out, 0); // extra field
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(data);
    }

    fn push_central(out: &mut Vec<u8>, name: &str, size: u32, local_offset: u32) {
        put_u32(out, CENTRAL_SIG);
        put_u16(out, 20); // version made by
        put_u16(out, 20); // version needed
        put_u16(out, 0); // flags
        put_u16(out, 0); // stored
        put_u16(out, 0); // mod time
        put_u16(out, 0); // mod date
        put_u32(out, 0); // crc
        put_u32(out, size); // compressed size
        put_u32(out, size); // uncompressed size
        put_u16(out, name.len() as u16);
        put_u16(out, 0); // extra field
        put_u16(out, 0); // comment
        put_u16(out, 0); // disk number
        put_u16(out, 0); // internal attributes
        put_u32(out, 0); // external attributes
        put_u32(out, local_offset);
        out.extend_from_slice(name.as_bytes());
    }

    fn push_eocd(out: &mut Vec<u8>, count: u16, cd_size: u32, cd_offset: u32) {
        put_u32(out, EOCD_SIG);
        put_u16(out, 0); // this disk
        put_u16(out, 0); // central directory disk
        put_u16(out, count); // entries on this disk
        put_u16(out, count); // entries total
        put_u32(out, cd_size);
        put_u32(out, cd_offset);
        put_u16(out, 0); // comment length
    }

    /// Minimal stored ZIP: local headers and data, then the central directory.
    fn build_zip(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut central = Vec::new();
        for (name, data) in files {
            let local_offset = out.len() as u32;
            push_local(&mut out, name, data);
            push_central(&mut central, name, data.len() as u32, local_offset);
        }
        let cd_offset = out.len() as u32;
        let cd_size = central.len() as u32;
        out.extend_from_slice(&central);
        push_eocd(&mut out, files.len() as u16, cd_size, cd_offset);
        out
    }

    fn sample() -> Vec<u8> {
        build_zip(&[
            ("AndroidManifest.xml", &[1u8; 10][..]),
            ("classes.dex", &[2u8; 30][..]),
        ])
    }

    fn eocd_at(zip: &[u8]) -> usize {
        // The zips built above carry no archive comment.
        zip.len() - EOCD_LEN
    }

    #[test]
    fn reads_names_and_sizes_from_the_central_directory() {
        let parsed = entries(&sample()).unwrap();

        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].name, "AndroidManifest.xml");
        assert_eq!(parsed[0].compressed, 10);
        assert_eq!(parsed[0].uncompressed, 10);
        assert_eq!(parsed[1].name, "classes.dex");
        assert_eq!(parsed[1].compressed, 30);
        assert_eq!(parsed[1].uncompressed, 30);
        assert_eq!(total_uncompressed(&parsed), 40);
    }

    #[test]
    fn missing_eocd_is_an_error() {
        let zip = sample();
        let err = entries(&zip[..zip.len() - EOCD_LEN]).unwrap_err();
        assert!(err.contains("end of central directory"), "{err}");
    }

    #[test]
    fn truncated_central_directory_is_an_error() {
        let zip = sample();
        let eocd = eocd_at(&zip);
        let cd_size = read_u32(&zip, eocd + 12, "test").unwrap();
        let cd_offset = read_u32(&zip, eocd + 16, "test").unwrap() as usize;

        // Keep the EOCD claiming two entries, but cut four bytes off the
        // directory itself; the second record can no longer fit.
        let cut = cd_offset + cd_size as usize - 4;
        let mut broken = zip[..cut].to_vec();
        push_eocd(&mut broken, 2, cd_size - 4, cd_offset as u32);

        let err = entries(&broken).unwrap_err();
        assert!(err.contains("truncated"), "{err}");
    }

    #[test]
    fn zip64_markers_are_rejected() {
        let mut by_count = sample();
        let eocd = eocd_at(&by_count);
        by_count[eocd + 10..eocd + 12].copy_from_slice(&ZIP64_U16.to_le_bytes());
        assert_eq!(entries(&by_count).unwrap_err(), "zip64 is not supported");

        let mut by_size = sample();
        let eocd = eocd_at(&by_size);
        let cd_offset = read_u32(&by_size, eocd + 16, "test").unwrap() as usize;
        by_size[cd_offset + 20..cd_offset + 24].copy_from_slice(&ZIP64_U32.to_le_bytes());
        assert_eq!(entries(&by_size).unwrap_err(), "zip64 is not supported");
    }

    #[test]
    fn largest_sorts_by_uncompressed_size_and_caps() {
        let list = vec![
            ApkEntry {
                name: "small".into(),
                compressed: 1,
                uncompressed: 5,
            },
            ApkEntry {
                name: "big".into(),
                compressed: 1,
                uncompressed: 100,
            },
            ApkEntry {
                name: "middle".into(),
                compressed: 1,
                uncompressed: 40,
            },
        ];

        let top = largest(&list, 2);
        assert_eq!(top.len(), 2);
        assert_eq!(top[0].name, "big");
        assert_eq!(top[1].name, "middle");
        assert_eq!(largest(&list, 10).len(), 3);
        // The input keeps its own order.
        assert_eq!(list[0].name, "small");
    }

    #[test]
    fn components_attribute_entries_by_apk_layout() {
        assert_eq!(component_of("classes.dex"), "dex");
        assert_eq!(component_of("classes2.dex"), "dex");
        assert_eq!(component_of("AndroidManifest.xml"), "manifest");
        assert_eq!(component_of("resources.arsc"), "resources");
        assert_eq!(component_of("res/drawable/icon.png"), "resources");
        assert_eq!(component_of("lib/x86_64/libfoo.so"), "native");
        assert_eq!(component_of("assets/data.json"), "assets");
        assert_eq!(component_of("META-INF/CERT.RSA"), "signing");
        assert_eq!(component_of("kotlin/kotlin.kotlin_builtins"), "kotlin");
        assert_eq!(component_of("unknown.bin"), "other");
    }

    #[test]
    fn by_component_sums_and_sorts_sizes() {
        let entries = vec![
            ApkEntry {
                name: "classes.dex".into(),
                compressed: 10,
                uncompressed: 100,
            },
            ApkEntry {
                name: "classes2.dex".into(),
                compressed: 5,
                uncompressed: 50,
            },
            ApkEntry {
                name: "res/layout/main.xml".into(),
                compressed: 4,
                uncompressed: 20,
            },
            ApkEntry {
                name: "AndroidManifest.xml".into(),
                compressed: 1,
                uncompressed: 8,
            },
        ];

        let groups = by_component(&entries);

        assert_eq!(groups[0].component, "dex");
        assert_eq!(groups[0].entries, 2);
        assert_eq!(groups[0].compressed, 15);
        assert_eq!(groups[0].uncompressed, 150);
        assert_eq!(groups[1].component, "resources");
        assert_eq!(groups[2].component, "manifest");

        // The attribution accounts for every byte and every share.
        let total: u64 = groups.iter().map(|group| group.uncompressed).sum();
        assert_eq!(total, total_uncompressed(&entries));
        let share: f32 = groups.iter().map(|group| group.share(total)).sum();
        assert!((share - 100.0).abs() < 0.01, "{share}");

        assert!(by_component(&[]).is_empty());
        assert_eq!(
            ComponentSize {
                component: "empty".to_string(),
                entries: 0,
                compressed: 0,
                uncompressed: 0,
            }
            .share(0),
            0.0
        );
    }

    #[test]
    fn explains_compressed_and_stored_sizes() {
        let deflated = ApkEntry {
            name: "res/x.xml".into(),
            compressed: 40,
            uncompressed: 100,
        };
        assert_eq!(deflated.saved(), 60);
        assert_eq!(deflated.ratio(), 40.0);
        assert!(size_explanation(&deflated).contains("60 bytes saved"));

        let stored = ApkEntry {
            name: "resources.arsc".into(),
            compressed: 100,
            uncompressed: 100,
        };
        assert_eq!(stored.saved(), 0);
        assert!(size_explanation(&stored).contains("stored"));

        let larger = ApkEntry {
            name: "assets/photo.png".into(),
            compressed: 105,
            uncompressed: 100,
        };
        assert_eq!(larger.saved(), -5);
        assert!(size_explanation(&larger).contains("larger"));

        let empty = ApkEntry {
            name: "empty".into(),
            compressed: 0,
            uncompressed: 0,
        };
        assert_eq!(empty.ratio(), 0.0);
    }
}
