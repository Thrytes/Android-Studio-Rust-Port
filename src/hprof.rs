//! HPROF heap dump inspection: header, records and class names.
//!
//! Android writes heap dumps as HPROF files: the NUL-terminated ASCII header
//! `JAVA PROFILE 1.0.<n>`, the id width and a timestamp, then a stream of
//! records (`tag`, time delta, payload length, payload). This module is the
//! parsing foundation under the heap inspector: it validates the header,
//! walks the records without trusting their lengths, extracts the UTF-8
//! string table and recognises class names.
//!
//! Dumps are untrusted input, so every function accepts arbitrary bytes and
//! never panics; a malformed header yields `None` and a truncated record
//! simply ends the walk.

/// Top-level record holding one entry of the string table.
const TAG_UTF8: u8 = 0x01;

/// Bytes before a record payload: tag, time delta and length.
const RECORD_HEADER: usize = 9;

/// Parsed HPROF header. The timestamp is not needed by the inspector.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Header {
    pub version: String,
    pub id_size: u8,
}

/// One top-level record.
///
/// `offset` points at the payload, so `bytes[offset..offset + length]` is
/// exactly the record body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    pub tag: u8,
    pub offset: usize,
    pub length: usize,
}

/// Parse the header, returning its fields plus the offset of the first record.
///
/// The version line is NUL-terminated; only the `1.0.x` family and the two
/// JVM id widths (4 and 8) are accepted.
fn header(bytes: &[u8]) -> Option<(Header, usize)> {
    let end = bytes.iter().position(|&byte| byte == 0)?;
    let line = std::str::from_utf8(&bytes[..end]).ok()?;
    let version = line.strip_prefix("JAVA PROFILE ")?;
    let digits = version.strip_prefix("1.0.")?;
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let id_size = read_u4(bytes, end + 1)?;
    if id_size != 4 && id_size != 8 {
        return None;
    }
    // A header cut off inside the timestamp cannot be followed by records,
    // so it is garbage rather than a usable prefix.
    let start = end.checked_add(1 + 4 + 8)?;
    if bytes.len() < start {
        return None;
    }
    let header = Header {
        version: version.to_string(),
        id_size: id_size as u8,
    };
    Some((header, start))
}

/// Parse an HPROF header, or `None` when the bytes are not a dump header.
pub fn parse_header(bytes: &[u8]) -> Option<Header> {
    header(bytes).map(|(header, _)| header)
}

/// Big-endian u4 at `at`, or `None` when fewer than four bytes remain.
fn read_u4(bytes: &[u8], at: usize) -> Option<u32> {
    let end = at.checked_add(4)?;
    let slice = bytes.get(at..end)?;
    Some(u32::from_be_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

/// Walk every top-level record after the header.
///
/// A record whose payload is cut short ends the walk: later bytes can no
/// longer be trusted to start at a record boundary.
pub fn records(bytes: &[u8]) -> Vec<Record> {
    let mut records = Vec::new();
    let Some((_, mut pos)) = header(bytes) else {
        return records;
    };
    while let Some(length) = payload_length(bytes, pos) {
        let offset = pos + RECORD_HEADER;
        let Some(end) = offset.checked_add(length) else {
            break;
        };
        if end > bytes.len() {
            break;
        }
        records.push(Record {
            tag: bytes[pos],
            offset,
            length,
        });
        pos = end;
    }
    records
}

/// Payload length of the record at `pos`, or `None` if its fixed header is
/// not fully present.
fn payload_length(bytes: &[u8], pos: usize) -> Option<usize> {
    read_u4(bytes, pos.checked_add(5)?).map(|length| length as usize)
}

/// All strings from the top-level UTF8 records, in file order.
///
/// `id_size` is accepted for symmetry with the heap-dump sub-record parsers
/// that will need it to skip object ids; top-level strings carry no ids.
pub fn utf8_strings(bytes: &[u8], id_size: u8) -> Vec<String> {
    let _ = id_size;
    records(bytes)
        .into_iter()
        .filter(|record| record.tag == TAG_UTF8)
        .map(|record| {
            let payload = &bytes[record.offset..record.offset + record.length];
            String::from_utf8_lossy(payload).into_owned()
        })
        .collect()
}

/// Recognise class names in the string table and convert them to dotted form.
///
/// Both JVM descriptors (`Lcom/app/Foo;`) and internal names (`com/app/Foo`)
/// occur in dumps; duplicates keep their first position.
pub fn class_names(strings: &[String]) -> Vec<String> {
    let mut names = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for text in strings {
        let Some(name) = class_name(text) else {
            continue;
        };
        if seen.insert(name.clone()) {
            names.push(name);
        }
    }
    names
}

/// Convert one descriptor or internal name to `com.app.Foo`.
fn class_name(text: &str) -> Option<String> {
    // `Lcom/app/Foo;` is the JVM descriptor form found in the string table.
    if let Some(inner) = text
        .strip_prefix('L')
        .and_then(|rest| rest.strip_suffix(';'))
    {
        return (inner.contains('/') && is_identifier_path(inner)).then(|| inner.replace('/', "."));
    }
    // Internal names (`java/lang/String`) and dotted variants
    // (`com.example/Foo`). An uppercase last segment keeps file paths out.
    (text.contains('/')
        && !text.starts_with('[')
        && is_identifier_path(text)
        && has_class_segment(text))
    .then(|| text.replace('/', "."))
}

/// Whether every `/`-separated segment is made of Java identifier characters.
fn is_identifier_path(text: &str) -> bool {
    text.split('/').all(|segment| {
        !segment.is_empty()
            && segment.split('.').all(|part| {
                !part.is_empty()
                    && part
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'$')
            })
    })
}

/// Whether the last segment looks like a class (`Foo`, `Foo$Bar`).
fn has_class_segment(text: &str) -> bool {
    text.rsplit('/')
        .next()
        .and_then(|last| last.chars().next())
        .is_some_and(|first| first.is_ascii_uppercase())
}

/// Human-readable name for a top-level or heap-dump record tag.
pub fn tag_name(tag: u8) -> &'static str {
    match tag {
        0x01 => "UTF8",
        0x02 => "LOAD_CLASS",
        0x03 => "UNLOAD_CLASS",
        0x04 => "STACK_FRAME",
        0x05 => "STACK_TRACE",
        0x06 => "ALLOC_SITES",
        0x07 => "HEAP_SUMMARY",
        0x08 => "START_THREAD",
        0x09 => "END_THREAD",
        0x0A => "HEAP_DUMP",
        0x0B => "CPU_SAMPLES",
        0x0C => "CONTROL_SETTINGS",
        0x1C => "HEAP_DUMP_SEGMENT",
        0x20 => "CLASS_DUMP",
        0x21 => "INSTANCE_DUMP",
        0x22 => "OBJECT_ARRAY_DUMP",
        0x23 => "PRIMITIVE_ARRAY_DUMP",
        0x2C => "HEAP_DUMP_END",
        0x89 => "ROOT_INTERNED_STRING",
        0x8A => "ROOT_FINALIZING",
        0x8B => "ROOT_DEBUGGER",
        0x8C => "ROOT_REFERENCE_CLEANUP",
        0x8D => "ROOT_VM_INTERNAL",
        0x8E => "ROOT_JNI_MONITOR",
        0x90 => "PRIMITIVE_ARRAY_NODATA",
        0xC3 => "HEAP_DUMP_INFO",
        _ => "UNKNOWN",
    }
}

/// One-line overview used by the heap inspector's status bar, for example
/// `JAVA PROFILE 1.0.3, id 4, 120 record(s), 45 string(s)`.
pub fn summary(bytes: &[u8]) -> String {
    let Some(header) = parse_header(bytes) else {
        return "not an HPROF file".to_string();
    };
    let records = records(bytes);
    let strings = records
        .iter()
        .filter(|record| record.tag == TAG_UTF8)
        .count();
    format!(
        "JAVA PROFILE {}, id {}, {} record(s), {} string(s)",
        header.version,
        header.id_size,
        records.len(),
        strings
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A minimal valid header with the given id width.
    fn header_bytes(id_size: u32) -> Vec<u8> {
        let mut bytes = b"JAVA PROFILE 1.0.3\0".to_vec();
        bytes.extend_from_slice(&id_size.to_be_bytes());
        bytes.extend_from_slice(&0u64.to_be_bytes()); // timestamp
        bytes
    }

    /// One record with a zero time delta.
    fn record_bytes(tag: u8, payload: &[u8]) -> Vec<u8> {
        let mut bytes = vec![tag, 0, 0, 0, 0];
        bytes.extend_from_slice(&(payload.len() as u32).to_be_bytes());
        bytes.extend_from_slice(payload);
        bytes
    }

    #[test]
    fn header_parses_version_and_id_size() {
        assert_eq!(
            parse_header(&header_bytes(4)),
            Some(Header {
                version: "1.0.3".to_string(),
                id_size: 4,
            })
        );
    }

    #[test]
    fn header_with_id_size_8() {
        let header = parse_header(&header_bytes(8)).unwrap();
        assert_eq!(header.id_size, 8);
        assert_eq!(header.version, "1.0.3");
    }

    #[test]
    fn header_rejects_garbage() {
        assert_eq!(parse_header(&[]), None);
        assert_eq!(parse_header(b"not an hprof file\0"), None);
        // Valid magic but an id width HPROF never uses.
        assert_eq!(parse_header(&header_bytes(5)), None);
        // Header cut off before the timestamp.
        let mut short = b"JAVA PROFILE 1.0.3\0".to_vec();
        short.extend_from_slice(&4u32.to_be_bytes());
        assert_eq!(parse_header(&short), None);
    }

    #[test]
    fn records_count_and_offsets() {
        let mut bytes = header_bytes(4);
        let first = bytes.len();
        bytes.extend_from_slice(&record_bytes(TAG_UTF8, b"Foo"));
        let second = bytes.len();
        bytes.extend_from_slice(&record_bytes(0x0A, &[0xAA, 0xBB, 0xCC]));

        let records = records(&bytes);
        assert_eq!(records.len(), 2);
        assert_eq!(
            records[0],
            Record {
                tag: TAG_UTF8,
                offset: first + RECORD_HEADER,
                length: 3,
            }
        );
        assert_eq!(
            records[1],
            Record {
                tag: 0x0A,
                offset: second + RECORD_HEADER,
                length: 3,
            }
        );
        // `offset` indexes the payload, so callers can slice it directly.
        assert_eq!(
            &bytes[records[0].offset..records[0].offset + records[0].length],
            b"Foo"
        );
    }

    #[test]
    fn truncated_record_stops_the_walk() {
        let mut bytes = header_bytes(4);
        bytes.extend_from_slice(&record_bytes(TAG_UTF8, b"Ok"));

        // Payload claims ten bytes but only three are present.
        let mut cut = record_bytes(0x0A, b"");
        cut[5..9].copy_from_slice(&10u32.to_be_bytes());
        cut.extend_from_slice(b"abc");
        bytes.extend_from_slice(&cut);
        assert_eq!(records(&bytes).len(), 1);

        // A record header cut in half also stops the walk.
        let mut short = header_bytes(4);
        short.extend_from_slice(&record_bytes(TAG_UTF8, b"Ok"));
        short.extend_from_slice(&[0x0A, 0, 0]);
        assert_eq!(records(&short).len(), 1);
    }

    #[test]
    fn utf8_strings_are_extracted_in_order() {
        let mut bytes = header_bytes(8);
        bytes.extend_from_slice(&record_bytes(TAG_UTF8, b"Lcom/app/Foo;"));
        bytes.extend_from_slice(&record_bytes(0x02, b"not a string"));
        bytes.extend_from_slice(&record_bytes(TAG_UTF8, b"Bar"));
        // Invalid UTF-8 is replaced instead of dropping the string.
        bytes.extend_from_slice(&record_bytes(TAG_UTF8, &[0xFF, b'A']));

        assert_eq!(
            utf8_strings(&bytes, 8),
            vec![
                "Lcom/app/Foo;".to_string(),
                "Bar".to_string(),
                "\u{FFFD}A".to_string(),
            ]
        );
    }

    #[test]
    fn class_names_are_converted_and_deduped() {
        let strings: Vec<String> = [
            "Lcom/app/Foo;",
            "java/lang/String",
            "com/app/Foo",
            "com.example/Widget",
            "plain text",
            "[B",
            "Lcom/app/Bar;",
        ]
        .iter()
        .map(|text| text.to_string())
        .collect();

        assert_eq!(
            class_names(&strings),
            vec![
                "com.app.Foo".to_string(),
                "java.lang.String".to_string(),
                "com.example.Widget".to_string(),
                "com.app.Bar".to_string(),
            ]
        );
    }

    #[test]
    fn tag_names_cover_known_and_unknown() {
        assert_eq!(tag_name(0x01), "UTF8");
        assert_eq!(tag_name(0x0A), "HEAP_DUMP");
        assert_eq!(tag_name(0x1C), "HEAP_DUMP_SEGMENT");
        assert_eq!(tag_name(0x20), "CLASS_DUMP");
        assert_eq!(tag_name(0x21), "INSTANCE_DUMP");
        assert_eq!(tag_name(0xFE), "UNKNOWN");
    }

    #[test]
    fn summary_counts_records_and_strings() {
        let mut bytes = header_bytes(4);
        bytes.extend_from_slice(&record_bytes(TAG_UTF8, b"Foo"));
        bytes.extend_from_slice(&record_bytes(0x0A, &[1, 2]));
        assert_eq!(
            summary(&bytes),
            "JAVA PROFILE 1.0.3, id 4, 2 record(s), 1 string(s)"
        );
        assert_eq!(summary(b"garbage"), "not an HPROF file");
    }
}
