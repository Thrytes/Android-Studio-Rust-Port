//! Extracting one file out of an APK (ZIP) archive.
//!
//! The APK Analyzer lists entries from the central directory; this module turns
//! that list back into bytes. Only stored entries are extracted here: an APK
//! normally deflates its contents, and inflating needs a decompressor this
//! standalone module deliberately does not carry. Paths are validated before
//! saving so a hostile archive cannot escape the directory the user chose.

const CENTRAL_SIG: [u8; 4] = [b'P', b'K', 0x01, 0x02];
const EOCD_SIG: [u8; 4] = [b'P', b'K', 0x05, 0x06];
const LOCAL_SIG: [u8; 4] = [b'P', b'K', 0x03, 0x04];
const CENTRAL_HEADER_LEN: usize = 46;
const LOCAL_HEADER_LEN: usize = 30;
const STORED: u16 = 0;
const DEFLATED: u16 = 8;

/// One file inside an APK, as listed by the ZIP central directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub path: String,
    pub offset: u64,
    pub compressed: u64,
    pub uncompressed: u64,
    pub method: u16,
}

/// Collect every central-directory record in `bytes`.
///
/// The scan starts wherever a `PK\x01\x02` signature appears, so it also works
/// on a bare directory slice without an end record. It stops at `PK\x05\x06`
/// (end of central directory) or as soon as a declared length runs past the
/// buffer, which keeps a truncated archive from producing a half entry.
pub fn parse_central_directory(bytes: &[u8]) -> Vec<Entry> {
    let mut entries = Vec::new();
    let mut at = 0;
    while let Some(rest) = bytes.get(at..) {
        if rest.starts_with(&EOCD_SIG) {
            // The end record closes the directory; nothing past it is an entry.
            break;
        }
        if !rest.starts_with(&CENTRAL_SIG) {
            at += 1;
            continue;
        }
        let Some((entry, end)) = central_record(bytes, at) else {
            // The record promised more bytes than the archive has: stop.
            break;
        };
        entries.push(entry);
        at = end;
    }
    entries
}

/// Extract the bytes of `entry` from the archive in `bytes`.
///
/// Stored entries are a plain slice of the local-header payload. Deflated
/// entries are refused with an explicit error rather than returning wrong
/// bytes: this module carries no inflate implementation.
pub fn extract(bytes: &[u8], entry: &Entry) -> Result<Vec<u8>, String> {
    match entry.method {
        STORED => extract_stored(bytes, entry),
        DEFLATED => Err("deflated entries need a decompressor".to_string()),
        other => Err(format!("unsupported compression method {other}")),
    }
}

/// Reject paths that would leave the chosen save directory.
///
/// Checks are lexical: an absolute path (leading separator or drive prefix) or
/// any `..` component is refused, whether it uses `/` or `\`.
pub fn validate_path(entry: &str) -> Result<(), String> {
    let bytes = entry.as_bytes();
    let absolute = entry.starts_with('/')
        || entry.starts_with('\\')
        || (bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':');
    if absolute {
        return Err(format!("`{entry}` is an absolute path"));
    }
    if entry
        .split(|ch| ch == '/' || ch == '\\')
        .any(|part| part == "..")
    {
        return Err(format!("`{entry}` contains a `..` component"));
    }
    Ok(())
}

/// Build the save path for `entry` inside `dir`.
///
/// Only the basename is kept, so an archive cannot recreate directories, and
/// characters Windows refuses in a file name become `_`. `dir` keeps its own
/// separators; a `/` is inserted when it does not already end with one.
pub fn save_name(entry: &str, dir: &str) -> String {
    // APK names use '/', but entries built by hand may carry a backslash.
    let base = entry
        .rsplit(|ch| ch == '/' || ch == '\\')
        .next()
        .unwrap_or(entry);
    let mut name = String::with_capacity(base.len());
    for ch in base.chars() {
        if ch.is_control() || matches!(ch, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') {
            name.push('_');
        } else {
            name.push(ch);
        }
    }
    // An entry ending in a separator has no basename; `_` is still a valid file.
    if name.is_empty() {
        name.push('_');
    }
    if dir.is_empty() {
        name
    } else if dir.ends_with('/') || dir.ends_with('\\') {
        format!("{dir}{name}")
    } else {
        format!("{dir}/{name}")
    }
}

/// One-line tally of the entry list for the Analyzer header.
pub fn summary(entries: &[Entry]) -> String {
    let stored = entries
        .iter()
        .filter(|entry| entry.method == STORED)
        .count();
    let deflated = entries
        .iter()
        .filter(|entry| entry.method == DEFLATED)
        .count();
    let other = entries.len() - stored - deflated;
    let base = format!(
        "{} entr(ies), {stored} stored, {deflated} deflated",
        entries.len()
    );
    if other == 0 {
        base
    } else {
        // Unknown methods are reported separately instead of being mislabelled.
        format!("{base}, {other} other")
    }
}

/// Parse the fixed part of one central-directory record at `at`.
///
/// Returns the entry and the offset just past its variable-length fields, or
/// `None` when the record is incomplete.
fn central_record(bytes: &[u8], at: usize) -> Option<(Entry, usize)> {
    let header = bytes.get(at..at.checked_add(CENTRAL_HEADER_LEN)?)?;
    if !header.starts_with(&CENTRAL_SIG) {
        return None;
    }

    let method = read_u16(header, 10);
    let compressed = read_u32(header, 20) as u64;
    let uncompressed = read_u32(header, 24) as u64;
    let name_len = read_u16(header, 28) as usize;
    let extra_len = read_u16(header, 30) as usize;
    let comment_len = read_u16(header, 32) as usize;
    let offset = read_u32(header, 42) as u64;

    let name_at = at.checked_add(CENTRAL_HEADER_LEN)?;
    let name = bytes.get(name_at..name_at.checked_add(name_len)?)?;
    // ZIP names are not guaranteed UTF-8; lossy keeps an entry instead of
    // dropping the whole list over one bad byte.
    let path = String::from_utf8_lossy(name).into_owned();

    let end = name_at
        .checked_add(name_len)?
        .checked_add(extra_len)?
        .checked_add(comment_len)?;
    if end > bytes.len() {
        return None;
    }

    Some((
        Entry {
            path,
            offset,
            compressed,
            uncompressed,
            method,
        },
        end,
    ))
}

/// Slice a stored entry out of its local header payload.
fn extract_stored(bytes: &[u8], entry: &Entry) -> Result<Vec<u8>, String> {
    let at = usize::try_from(entry.offset)
        .map_err(|_| format!("offset of `{}` does not fit this platform", entry.path))?;
    let header_end = at
        .checked_add(LOCAL_HEADER_LEN)
        .ok_or_else(|| format!("local header of `{}` overflows", entry.path))?;
    let header = bytes
        .get(at..header_end)
        .ok_or_else(|| format!("local header of `{}` is truncated", entry.path))?;
    if !header.starts_with(&LOCAL_SIG) {
        return Err(format!("bad local header signature for `{}`", entry.path));
    }

    // The payload starts after the name and extra field repeated in the local
    // header; their lengths can differ from the central directory copy.
    let name_len = read_u16(header, 26) as usize;
    let extra_len = read_u16(header, 28) as usize;
    let data_at = header_end
        .checked_add(name_len)
        .and_then(|start| start.checked_add(extra_len))
        .ok_or_else(|| format!("data offset of `{}` overflows", entry.path))?;
    let len = usize::try_from(entry.compressed)
        .map_err(|_| format!("size of `{}` does not fit this platform", entry.path))?;
    let data_end = data_at
        .checked_add(len)
        .ok_or_else(|| format!("data range of `{}` overflows", entry.path))?;

    bytes
        .get(data_at..data_end)
        .map(<[u8]>::to_vec)
        .ok_or_else(|| format!("data of `{}` is truncated", entry.path))
}

/// Read a little-endian `u16`; the caller passes a slice long enough for it.
fn read_u16(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([bytes[at], bytes[at + 1]])
}

/// Read a little-endian `u32`; the caller passes a slice long enough for it.
fn read_u32(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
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

    fn push_local(out: &mut Vec<u8>, name: &str, data: &[u8], method: u16) {
        out.extend_from_slice(&LOCAL_SIG);
        put_u16(out, 20); // version needed
        put_u16(out, 0); // flags
        put_u16(out, method);
        put_u16(out, 0); // mod time
        put_u16(out, 0); // mod date
        put_u32(out, 0); // crc, not checked here
        put_u32(out, data.len() as u32); // compressed size
        put_u32(out, data.len() as u32); // uncompressed size
        put_u16(out, name.len() as u16);
        put_u16(out, 0); // extra field
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(data);
    }

    fn push_central(out: &mut Vec<u8>, name: &str, size: u32, method: u16, local_offset: u32) {
        out.extend_from_slice(&CENTRAL_SIG);
        put_u16(out, 20); // version made by
        put_u16(out, 20); // version needed
        put_u16(out, 0); // flags
        put_u16(out, method);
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
        out.extend_from_slice(&EOCD_SIG);
        put_u16(out, 0); // this disk
        put_u16(out, 0); // central directory disk
        put_u16(out, count); // entries on this disk
        put_u16(out, count); // entries total
        put_u32(out, cd_size);
        put_u32(out, cd_offset);
        put_u16(out, 0); // comment length
    }

    /// Minimal ZIP: local headers and payloads, then the central directory.
    fn build_zip(files: &[(&str, &[u8], u16)]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut central = Vec::new();
        for (name, data, method) in files {
            let local_offset = out.len() as u32;
            push_local(&mut out, name, data, *method);
            push_central(&mut central, name, data.len() as u32, *method, local_offset);
        }
        let cd_offset = out.len() as u32;
        let cd_size = central.len() as u32;
        out.extend_from_slice(&central);
        push_eocd(&mut out, files.len() as u16, cd_size, cd_offset);
        out
    }

    fn entry(path: &str, method: u16) -> Entry {
        Entry {
            path: path.to_string(),
            offset: 0,
            compressed: 1,
            uncompressed: 1,
            method,
        }
    }

    #[test]
    fn parses_one_stored_entry() {
        let zip = build_zip(&[("res/values/strings.xml", b"hello", STORED)]);
        let entries = parse_central_directory(&zip);

        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].path, "res/values/strings.xml");
        assert_eq!(entries[0].offset, 0);
        assert_eq!(entries[0].compressed, 5);
        assert_eq!(entries[0].uncompressed, 5);
        assert_eq!(entries[0].method, STORED);
    }

    #[test]
    fn parses_two_entries_in_order() {
        let zip = build_zip(&[
            ("AndroidManifest.xml", b"manifest", STORED),
            ("classes.dex", b"dex bytes", DEFLATED),
        ]);
        let entries = parse_central_directory(&zip);

        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].path, "AndroidManifest.xml");
        assert_eq!(entries[1].path, "classes.dex");
        assert_eq!(entries[1].method, DEFLATED);
        let second_local = LOCAL_HEADER_LEN + "AndroidManifest.xml".len() + "manifest".len();
        assert_eq!(entries[1].offset, second_local as u64);
    }

    #[test]
    fn truncated_record_stops_the_scan() {
        let mut bytes = Vec::new();
        push_central(&mut bytes, "first.txt", 3, STORED, 0);
        push_central(&mut bytes, "second.txt", 4, STORED, 0);
        // Cut two bytes off the second name: its record can no longer be complete.
        bytes.truncate(bytes.len() - 2);

        let entries = parse_central_directory(&bytes);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].path, "first.txt");
    }

    #[test]
    fn extracts_stored_bytes_unchanged() {
        let payload = b"payload \x00 bytes";
        let zip = build_zip(&[("assets/data.bin", payload, STORED)]);
        let entries = parse_central_directory(&zip);

        assert_eq!(extract(&zip, &entries[0]).unwrap(), payload);
    }

    #[test]
    fn deflated_extract_is_an_honest_error() {
        let err = extract(&[], &entry("classes.dex", DEFLATED)).unwrap_err();
        assert_eq!(err, "deflated entries need a decompressor");
    }

    #[test]
    fn validates_relative_paths_and_rejects_escapes() {
        assert!(validate_path("res/values/strings.xml").is_ok());
        assert!(validate_path("assets/icon.png").is_ok());
        assert!(validate_path("/etc/passwd").is_err());
        assert!(validate_path("\\windows\\system32").is_err());
        assert!(validate_path("C:/temp/out.bin").is_err());
        assert!(validate_path("../secret").is_err());
        assert!(validate_path("res/../../secret").is_err());
    }

    #[test]
    fn save_name_keeps_basename_and_sanitizes() {
        assert_eq!(save_name("res/values/strings.xml", "out"), "out/strings.xml");
        assert_eq!(
            save_name("res/weird:name?.txt", "out"),
            "out/weird_name_.txt"
        );
        assert_eq!(save_name("res/values/strings.xml", "out/"), "out/strings.xml");
        assert_eq!(save_name("classes.dex", ""), "classes.dex");
    }

    #[test]
    fn summary_counts_stored_and_deflated() {
        let entries = [
            entry("a", STORED),
            entry("b", DEFLATED),
            entry("c", DEFLATED),
        ];
        assert_eq!(summary(&entries), "3 entr(ies), 1 stored, 2 deflated");
        assert_eq!(summary(&[]), "0 entr(ies), 0 stored, 0 deflated");
    }

    #[test]
    fn empty_bytes_parse_as_no_entries() {
        assert!(parse_central_directory(&[]).is_empty());
    }
}
