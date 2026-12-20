//! Binary AndroidManifest (AXML) decoding for the APK inspector.
//!
//! An APK ships `AndroidManifest.xml` compiled to Android binary XML: a chunked
//! container with one string pool and a stream of element records whose names
//! and values are string-pool indices. Plain-text manifests (preview builds,
//! hand-written fixtures) are scanned with the same tiny tag scanner, so both
//! forms produce the same [`Element`] list for the UI.

const RES_XML: u16 = 0x0003;
const RES_STRING_POOL: u16 = 0x0001;
const RES_XML_START_ELEMENT: u16 = 0x0102;
const RES_XML_END_ELEMENT: u16 = 0x0103;
const UTF8_FLAG: u32 = 0x0000_0100;
const NO_INDEX: u32 = 0xffff_ffff;
const ATTRIBUTE_SIZE: usize = 20;

/// One element from the manifest, in document order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Element {
    pub tag: String,
    pub attributes: Vec<(String, String)>,
}

/// Whether `bytes` starts with the RES_XML header of Android binary XML.
pub fn is_binary_manifest(bytes: &[u8]) -> bool {
    // The chunk type is the only reliable discriminator: a text manifest starts
    // with '<', never with the little-endian value 0x0003.
    read_u16(bytes, 0) == Some(RES_XML)
        && read_u16(bytes, 2) == Some(8)
        && read_u32(bytes, 4).is_some_and(|size| size >= 8)
}

/// Decode the string pool chunk (type 0x0001) of a binary manifest.
///
/// Strings are returned in pool order so attribute indices stay meaningful.
pub fn string_pool(bytes: &[u8]) -> Vec<String> {
    // Full files start after the 8-byte RES_XML header; a bare pool chunk is
    // also accepted so the decoder can be exercised in isolation.
    let mut at = if read_u16(bytes, 0) == Some(RES_STRING_POOL) {
        0
    } else {
        8
    };
    while let Some((kind, header, size)) = chunk_at(bytes, at) {
        if kind == RES_STRING_POOL {
            return parse_string_pool(bytes, at, header, size);
        }
        at += size;
    }
    Vec::new()
}

/// Walk the chunk list and return every start element in document order.
pub fn elements(bytes: &[u8]) -> Vec<Element> {
    let pool = string_pool(bytes);
    let mut result = Vec::new();
    let mut open = Vec::new();
    let mut at = 8;
    while let Some((kind, header, size)) = chunk_at(bytes, at) {
        match kind {
            RES_XML_START_ELEMENT => {
                if let Some(element) = start_element(bytes, at, header, &pool) {
                    open.push(result.len());
                    result.push(element);
                }
            }
            RES_XML_END_ELEMENT => {
                // The public list is flat, but keeping the stack honest catches
                // stray end tags instead of letting them underflow later.
                open.pop();
            }
            _ => {}
        }
        at += size;
    }
    result
}

/// Pull the fields the inspector shows from decoded elements.
///
/// Returns `(package, versionCode, permissions)`. Missing values stay at their
/// defaults so a partially decoded manifest still produces a useful summary.
pub fn manifest_summary(elements: &[Element]) -> (String, u32, Vec<String>) {
    let mut package = String::new();
    let mut version_code = 0;
    let mut permissions = Vec::new();
    for element in elements {
        match element.tag.as_str() {
            "manifest" => {
                for (name, value) in &element.attributes {
                    if name == "package" {
                        package = value.clone();
                    } else if local_name(name) == "versionCode" {
                        version_code = value.parse().unwrap_or(0);
                    }
                }
            }
            // Newer SDKs use the -sdk-23 variant for permissions that are only
            // requested on those platforms; both are real permissions.
            "uses-permission" | "uses-permission-sdk-23" => {
                for (name, value) in &element.attributes {
                    if local_name(name) == "name" {
                        permissions.push(value.clone());
                    }
                }
            }
            _ => {}
        }
    }
    (package, version_code, permissions)
}

/// One declared app component.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Component {
    /// `activity`, `activity-alias`, `service`, `receiver` or `provider`.
    pub kind: String,
    pub name: String,
    /// `android:exported`, when declared.
    pub exported: Option<bool>,
}

/// Components declared in the manifest, in document order.
pub fn components(elements: &[Element]) -> Vec<Component> {
    let mut result = Vec::new();
    for element in elements {
        let kind = element.tag.as_str();
        if !matches!(
            kind,
            "activity" | "activity-alias" | "service" | "receiver" | "provider"
        ) {
            continue;
        }
        let mut name = String::new();
        let mut exported = None;
        for (attribute, value) in &element.attributes {
            match local_name(attribute) {
                "name" => name = value.clone(),
                "exported" => {
                    exported = match value.as_str() {
                        "true" => Some(true),
                        "false" => Some(false),
                        _ => None,
                    }
                }
                _ => {}
            }
        }
        if !name.is_empty() {
            result.push(Component {
                kind: kind.to_string(),
                name,
                exported,
            });
        }
    }
    result
}

/// `(minSdk, targetSdk)` from `uses-sdk`, `0` when absent or unparsable.
pub fn uses_sdk(elements: &[Element]) -> (u32, u32) {
    let mut min = 0;
    let mut target = 0;
    for element in elements {
        if element.tag != "uses-sdk" {
            continue;
        }
        for (attribute, value) in &element.attributes {
            match local_name(attribute) {
                "minSdkVersion" => min = value.parse().unwrap_or(min),
                "targetSdkVersion" => target = value.parse().unwrap_or(target),
                _ => {}
            }
        }
    }
    (min, target)
}

/// Multi-line inspection block: package, SDK levels, permissions, components.
pub fn report(elements: &[Element]) -> String {
    let (package, version_code, permissions) = manifest_summary(elements);
    let (min_sdk, target_sdk) = uses_sdk(elements);
    let components = components(elements);
    let mut lines = vec![
        format!("package: {package}"),
        format!("versionCode: {version_code}"),
        format!("minSdk: {min_sdk}, targetSdk: {target_sdk}"),
        format!("permissions ({}):", permissions.len()),
    ];
    for permission in &permissions {
        lines.push(format!("  {permission}"));
    }
    lines.push(format!("components ({}):", components.len()));
    for component in &components {
        let exported = match component.exported {
            Some(exported) => format!(" (exported={exported})"),
            None => String::new(),
        };
        lines.push(format!("  {} {}{exported}", component.kind, component.name));
    }
    lines.join("\n")
}

/// Decode a manifest from either binary XML or plain XML text.
pub fn decode(path: &str, bytes: &[u8]) -> Result<Vec<Element>, String> {
    if is_binary_manifest(bytes) {
        return Ok(elements(bytes));
    }
    let text = std::str::from_utf8(bytes)
        .map_err(|_| format!("{path}: neither binary Android XML nor UTF-8 text"))?;
    // Editors may leave a BOM or whitespace before the declaration.
    let text = text.trim_start_matches('\u{feff}').trim_start();
    if text.starts_with('<') {
        return Ok(scan_xml(text));
    }
    Err(format!("{path}: not an AndroidManifest (binary or XML)"))
}

fn parse_string_pool(bytes: &[u8], start: usize, header: usize, size: usize) -> Vec<String> {
    let end = start + size;
    let count = read_u32(bytes, start + 8).unwrap_or(0) as usize;
    let flags = read_u32(bytes, start + 16).unwrap_or(0);
    let strings_start = read_u32(bytes, start + 20).unwrap_or(0) as usize;
    let offsets_at = start + header;
    let utf8 = flags & UTF8_FLAG != 0;
    let mut strings = Vec::with_capacity(count);
    for index in 0..count {
        let Some(offset) = read_u32(bytes, offsets_at + index * 4) else {
            break;
        };
        let Some(at) = start
            .checked_add(strings_start)
            .and_then(|base| base.checked_add(offset as usize))
        else {
            break;
        };
        if at >= end {
            // A damaged pool still has to line up with attribute indices, so
            // keep the slot instead of dropping it.
            strings.push(String::new());
            continue;
        }
        strings.push(if utf8 {
            decode_utf8(bytes, at, end)
        } else {
            decode_utf16(bytes, at, end)
        });
    }
    strings
}

fn decode_utf16(bytes: &[u8], at: usize, end: usize) -> String {
    let Some(first) = read_u16(bytes, at) else {
        return String::new();
    };
    let mut len = first as usize;
    let mut pos = at + 2;
    if first & 0x8000 != 0 {
        // Long strings split the length across two u16s: 15 high bits first.
        let Some(low) = read_u16(bytes, pos) else {
            return String::new();
        };
        len = ((len & 0x7fff) << 16) | low as usize;
        pos += 2;
    }
    let mut units = Vec::with_capacity(len.min(end.saturating_sub(pos) / 2));
    for _ in 0..len {
        if pos + 2 > end {
            break;
        }
        let Some(unit) = read_u16(bytes, pos) else {
            break;
        };
        units.push(unit);
        pos += 2;
    }
    String::from_utf16_lossy(&units)
}

fn decode_utf8(bytes: &[u8], at: usize, end: usize) -> String {
    let mut pos = at;
    // UTF-8 pools store the character count first, then the byte count; only
    // the byte count matters for slicing.
    let Some(_chars) = read_len8(bytes, &mut pos, end) else {
        return String::new();
    };
    let Some(len) = read_len8(bytes, &mut pos, end) else {
        return String::new();
    };
    let stop = pos.saturating_add(len).min(end);
    let Some(slice) = bytes.get(pos..stop) else {
        return String::new();
    };
    String::from_utf8_lossy(slice).into_owned()
}

fn read_len8(bytes: &[u8], pos: &mut usize, end: usize) -> Option<usize> {
    if *pos >= end {
        return None;
    }
    let first = *bytes.get(*pos)? as usize;
    *pos += 1;
    if first & 0x80 == 0 {
        return Some(first);
    }
    if *pos >= end {
        return None;
    }
    let second = *bytes.get(*pos)? as usize;
    *pos += 1;
    Some(((first & 0x7f) << 8) | second)
}

fn start_element(bytes: &[u8], at: usize, header: usize, pool: &[String]) -> Option<Element> {
    let ext = at.checked_add(header)?;
    let tag = pool.get(read_u32(bytes, ext + 4)? as usize)?.clone();
    let attr_start = read_u16(bytes, ext + 8)? as usize;
    let attr_size = read_u16(bytes, ext + 10)? as usize;
    let attr_count = read_u16(bytes, ext + 12)? as usize;
    let attributes_at = ext.checked_add(attr_start)?;
    let stride = attr_size.max(ATTRIBUTE_SIZE);
    let mut attributes = Vec::with_capacity(attr_count);
    for index in 0..attr_count {
        let attr = attributes_at + index * stride;
        let Some(name_index) = read_u32(bytes, attr + 4) else {
            break;
        };
        let Some(raw) = read_u32(bytes, attr + 8) else {
            break;
        };
        let name = pool.get(name_index as usize).cloned().unwrap_or_default();
        let value = if raw != NO_INDEX {
            // A raw string index is the original text; typed values below are
            // the compiled fallback when the compiler dropped it.
            pool.get(raw as usize).cloned().unwrap_or_default()
        } else {
            let Some(kind) = bytes.get(attr + 15).copied() else {
                break;
            };
            let Some(data) = read_u32(bytes, attr + 16) else {
                break;
            };
            typed_value(kind, data, pool)
        };
        attributes.push((name, value));
    }
    Some(Element { tag, attributes })
}

fn typed_value(kind: u8, data: u32, pool: &[String]) -> String {
    match kind {
        // TYPE_STRING: data is an index into the same pool.
        0x03 => pool.get(data as usize).cloned().unwrap_or_default(),
        // TYPE_INT_DEC / TYPE_INT_HEX / TYPE_INT_BOOLEAN.
        0x10 => data.to_string(),
        0x11 => format!("0x{data:x}"),
        0x12 => {
            if data == 0 {
                "false".to_string()
            } else {
                "true".to_string()
            }
        }
        // References and anything else have no text form here; keep the raw
        // payload so the inspector can still show something meaningful.
        _ => format!("0x{data:08x}"),
    }
}

fn scan_xml(xml: &str) -> Vec<Element> {
    let mut result = Vec::new();
    let mut pos = 0;
    while let Some(offset) = xml[pos..].find('<') {
        pos += offset;
        let rest = &xml[pos..];
        // Comments, CDATA and declarations may contain '>' or even tag-like
        // text, so consume the whole construct before looking for the next one.
        if rest.starts_with("<!--") {
            let Some(end) = rest.find("-->") else { break };
            pos += end + 3;
            continue;
        }
        if rest.starts_with("<![CDATA[") {
            let Some(end) = rest.find("]]>") else { break };
            pos += end + 3;
            continue;
        }
        if rest.starts_with("<?") {
            let Some(end) = rest.find("?>") else { break };
            pos += end + 2;
            continue;
        }
        if rest.starts_with("<!") {
            let Some(end) = rest.find('>') else { break };
            pos += end + 1;
            continue;
        }
        let Some(end) = tag_end(rest) else { break };
        let raw = &rest[..end];
        pos += end;
        if raw.starts_with("</") {
            continue;
        }
        let body = raw
            .strip_prefix('<')
            .and_then(|body| body.strip_suffix('>'))
            .unwrap_or(raw)
            .trim_end_matches('/');
        let split = body.find(char::is_whitespace).unwrap_or(body.len());
        let tag = &body[..split];
        if tag.is_empty() {
            continue;
        }
        let attributes = parse_xml_attributes(&body[split..]);
        result.push(Element {
            tag: tag.to_string(),
            attributes,
        });
    }
    result
}

/// Find the closing `>` of a tag, ignoring `>` inside quoted attribute values.
fn tag_end(text: &str) -> Option<usize> {
    let mut quote = None;
    for (offset, ch) in text.char_indices() {
        match quote {
            Some(open) => {
                if ch == open {
                    quote = None;
                }
            }
            None => match ch {
                '"' | '\'' => quote = Some(ch),
                '>' => return Some(offset + 1),
                _ => {}
            },
        }
    }
    None
}

fn parse_xml_attributes(text: &str) -> Vec<(String, String)> {
    let bytes = text.as_bytes();
    let mut result = Vec::new();
    let mut pos = 0;
    while pos < bytes.len() {
        while pos < bytes.len() && bytes[pos].is_ascii_whitespace() {
            pos += 1;
        }
        let name_start = pos;
        while pos < bytes.len() && !bytes[pos].is_ascii_whitespace() && bytes[pos] != b'=' {
            pos += 1;
        }
        if name_start == pos {
            break;
        }
        let name = &text[name_start..pos];
        while pos < bytes.len() && bytes[pos].is_ascii_whitespace() {
            pos += 1;
        }
        if pos >= bytes.len() || bytes[pos] != b'=' {
            break;
        }
        pos += 1;
        while pos < bytes.len() && bytes[pos].is_ascii_whitespace() {
            pos += 1;
        }
        if pos >= bytes.len() {
            break;
        }
        let quote = bytes[pos];
        if quote != b'"' && quote != b'\'' {
            break;
        }
        pos += 1;
        let value_start = pos;
        while pos < bytes.len() && bytes[pos] != quote {
            pos += 1;
        }
        let value = &text[value_start..pos];
        if pos < bytes.len() {
            pos += 1;
        }
        result.push((name.to_string(), unescape(value)));
    }
    result
}

fn unescape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut rest = value;
    while let Some(index) = rest.find('&') {
        out.push_str(&rest[..index]);
        let tail = &rest[index..];
        if let Some(end) = tail.find(';') {
            let decoded = match &tail[1..end] {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                _ => None,
            };
            if let Some(ch) = decoded {
                out.push(ch);
                rest = &tail[end + 1..];
                continue;
            }
        }
        out.push('&');
        rest = &tail[1..];
    }
    out.push_str(rest);
    out
}

fn local_name(name: &str) -> &str {
    name.rsplit_once(':').map_or(name, |(_, local)| local)
}

fn read_u16(bytes: &[u8], at: usize) -> Option<u16> {
    let end = at.checked_add(2)?;
    let slice = bytes.get(at..end)?;
    Some(u16::from_le_bytes([slice[0], slice[1]]))
}

fn read_u32(bytes: &[u8], at: usize) -> Option<u32> {
    let end = at.checked_add(4)?;
    let slice = bytes.get(at..end)?;
    Some(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

/// Read one chunk header, refusing sizes that would walk past the buffer.
fn chunk_at(bytes: &[u8], at: usize) -> Option<(u16, usize, usize)> {
    let kind = read_u16(bytes, at)?;
    let header = read_u16(bytes, at + 2)? as usize;
    let size = read_u32(bytes, at + 4)? as usize;
    if header < 8 || size < header || at.checked_add(size)? > bytes.len() {
        return None;
    }
    Some((kind, header, size))
}

#[cfg(test)]
mod tests {
    use super::*;

    const STRINGS: [&str; 8] = [
        "manifest",
        "package",
        "com.example.app",
        "versionCode",
        "uses-permission",
        "name",
        "android.permission.INTERNET",
        "debuggable",
    ];

    struct Attr {
        name: u32,
        raw: u32,
        kind: u8,
        data: u32,
    }

    fn push_u16(out: &mut Vec<u8>, value: u16) {
        out.extend_from_slice(&value.to_le_bytes());
    }

    fn push_u32(out: &mut Vec<u8>, value: u32) {
        out.extend_from_slice(&value.to_le_bytes());
    }

    fn push_len8(out: &mut Vec<u8>, len: usize) {
        if len > 0x7f {
            out.push(((len >> 8) as u8) | 0x80);
            out.push(len as u8);
        } else {
            out.push(len as u8);
        }
    }

    fn string_pool_chunk(strings: &[&str], utf8: bool) -> Vec<u8> {
        let mut data = Vec::new();
        let mut offsets = Vec::new();
        for string in strings {
            offsets.push(data.len() as u32);
            if utf8 {
                push_len8(&mut data, string.chars().count());
                push_len8(&mut data, string.len());
                data.extend_from_slice(string.as_bytes());
                data.push(0);
            } else {
                let units: Vec<u16> = string.encode_utf16().collect();
                push_u16(&mut data, units.len() as u16);
                for unit in units {
                    push_u16(&mut data, unit);
                }
                push_u16(&mut data, 0);
            }
        }
        let header = 28u32;
        let strings_start = header + strings.len() as u32 * 4;
        let mut chunk = Vec::new();
        push_u16(&mut chunk, RES_STRING_POOL);
        push_u16(&mut chunk, header as u16);
        push_u32(&mut chunk, strings_start + data.len() as u32);
        push_u32(&mut chunk, strings.len() as u32);
        push_u32(&mut chunk, 0); // style count
        push_u32(&mut chunk, if utf8 { UTF8_FLAG } else { 0 });
        push_u32(&mut chunk, strings_start);
        push_u32(&mut chunk, 0); // styles start
        for offset in offsets {
            push_u32(&mut chunk, offset);
        }
        chunk.extend_from_slice(&data);
        chunk
    }

    fn start_element_chunk(name: u32, attrs: &[Attr]) -> Vec<u8> {
        let mut chunk = Vec::new();
        push_u16(&mut chunk, RES_XML_START_ELEMENT);
        push_u16(&mut chunk, 16);
        push_u32(&mut chunk, (16 + 20 + attrs.len() * ATTRIBUTE_SIZE) as u32);
        push_u32(&mut chunk, 1); // line number
        push_u32(&mut chunk, NO_INDEX); // comment
        push_u32(&mut chunk, NO_INDEX); // namespace
        push_u32(&mut chunk, name);
        push_u16(&mut chunk, 20); // attribute start
        push_u16(&mut chunk, ATTRIBUTE_SIZE as u16);
        push_u16(&mut chunk, attrs.len() as u16);
        push_u16(&mut chunk, 0); // id index
        push_u16(&mut chunk, 0); // class index
        push_u16(&mut chunk, 0); // style index
        for attr in attrs {
            push_u32(&mut chunk, NO_INDEX); // namespace
            push_u32(&mut chunk, attr.name);
            push_u32(&mut chunk, attr.raw);
            push_u16(&mut chunk, 8); // value size
            chunk.push(0); // res0
            chunk.push(attr.kind);
            push_u32(&mut chunk, attr.data);
        }
        chunk
    }

    fn end_element_chunk(name: u32) -> Vec<u8> {
        let mut chunk = Vec::new();
        push_u16(&mut chunk, RES_XML_END_ELEMENT);
        push_u16(&mut chunk, 16);
        push_u32(&mut chunk, 24);
        push_u32(&mut chunk, 2); // line number
        push_u32(&mut chunk, NO_INDEX); // comment
        push_u32(&mut chunk, NO_INDEX); // namespace
        push_u32(&mut chunk, name);
        chunk
    }

    fn xml_file(chunks: &[Vec<u8>]) -> Vec<u8> {
        let total = 8 + chunks.iter().map(Vec::len).sum::<usize>();
        let mut file = Vec::new();
        push_u16(&mut file, RES_XML);
        push_u16(&mut file, 8);
        push_u32(&mut file, total as u32);
        for chunk in chunks {
            file.extend_from_slice(chunk);
        }
        file
    }

    fn sample_manifest(utf8: bool) -> Vec<u8> {
        let pool = string_pool_chunk(&STRINGS, utf8);
        let manifest = start_element_chunk(
            0,
            &[
                Attr {
                    name: 1,
                    raw: 2,
                    kind: 0x03,
                    data: 0,
                },
                Attr {
                    name: 3,
                    raw: NO_INDEX,
                    kind: 0x10,
                    data: 7,
                },
                Attr {
                    name: 7,
                    raw: NO_INDEX,
                    kind: 0x12,
                    data: 1,
                },
            ],
        );
        let permission = start_element_chunk(
            4,
            &[Attr {
                name: 5,
                raw: NO_INDEX,
                kind: 0x03,
                data: 6,
            }],
        );
        xml_file(&[
            pool,
            manifest,
            permission,
            end_element_chunk(4),
            end_element_chunk(0),
        ])
    }

    #[test]
    fn binary_header_and_pool() {
        let bytes = sample_manifest(false);
        assert!(is_binary_manifest(&bytes));
        assert_eq!(
            string_pool(&bytes),
            STRINGS.iter().map(|s| s.to_string()).collect::<Vec<_>>()
        );
        assert!(!is_binary_manifest(b"<manifest/>"));
    }

    #[test]
    fn binary_elements_and_summary() {
        let elements = elements(&sample_manifest(false));
        assert_eq!(elements.len(), 2);
        assert_eq!(elements[0].tag, "manifest");
        assert_eq!(
            elements[0].attributes,
            vec![
                ("package".to_string(), "com.example.app".to_string()),
                ("versionCode".to_string(), "7".to_string()),
                ("debuggable".to_string(), "true".to_string()),
            ]
        );
        assert_eq!(elements[1].tag, "uses-permission");
        assert_eq!(
            elements[1].attributes,
            vec![(
                "name".to_string(),
                "android.permission.INTERNET".to_string()
            )]
        );
        assert_eq!(
            manifest_summary(&elements),
            (
                "com.example.app".to_string(),
                7,
                vec!["android.permission.INTERNET".to_string()],
            )
        );
    }

    #[test]
    fn utf8_pool() {
        let bytes = sample_manifest(true);
        assert_eq!(
            string_pool(&bytes),
            STRINGS.iter().map(|s| s.to_string()).collect::<Vec<_>>()
        );
        assert_eq!(elements(&bytes).len(), 2);
    }

    #[test]
    fn utf16_pool_round_trip() {
        let strings = ["manifest", "café"];
        let bytes = xml_file(&[string_pool_chunk(&strings, false)]);
        assert_eq!(
            string_pool(&bytes),
            strings.iter().map(|s| s.to_string()).collect::<Vec<_>>()
        );
    }

    #[test]
    fn plain_xml_decodes() {
        let xml = br#"<?xml version="1.0" encoding="utf-8"?>
<manifest package="com.example.app" android:versionCode="3">
    <uses-permission android:name="android.permission.CAMERA" />
</manifest>"#;
        let elements = decode("AndroidManifest.xml", xml).expect("plain XML should decode");
        assert_eq!(
            manifest_summary(&elements),
            (
                "com.example.app".to_string(),
                3,
                vec!["android.permission.CAMERA".to_string()],
            )
        );
    }

    #[test]
    fn garbage_is_rejected() {
        let error = decode("junk.bin", b"not a manifest").unwrap_err();
        assert!(error.contains("junk.bin"));
        assert!(!is_binary_manifest(b"not a manifest"));
        assert!(string_pool(b"not a manifest").is_empty());
        assert!(elements(b"not a manifest").is_empty());
    }

    const COMPONENTS_XML: &str = r#"<manifest package="com.example.app">
    <uses-sdk android:minSdkVersion="24" android:targetSdkVersion="34" />
    <uses-permission android:name="android.permission.INTERNET" />
    <application>
        <activity android:name=".MainActivity" android:exported="true" />
        <activity-alias android:name=".Alias" android:exported="false" />
        <service android:name=".SyncService" />
        <receiver android:name=".BootReceiver" android:exported="true" />
        <provider android:name=".DataProvider" />
    </application>
</manifest>"#;

    fn component_elements() -> Vec<Element> {
        decode("AndroidManifest.xml", COMPONENTS_XML.as_bytes()).unwrap()
    }

    #[test]
    fn components_keep_kind_name_and_exported() {
        let components = components(&component_elements());
        assert_eq!(components.len(), 5);
        assert_eq!(components[0].kind, "activity");
        assert_eq!(components[0].name, ".MainActivity");
        assert_eq!(components[0].exported, Some(true));
        assert_eq!(components[1].kind, "activity-alias");
        assert_eq!(components[1].exported, Some(false));
        // Not declared: keep None instead of guessing.
        assert_eq!(components[2].exported, None);
        assert_eq!(components[3].kind, "receiver");
        assert_eq!(components[4].kind, "provider");
    }

    #[test]
    fn uses_sdk_reads_both_levels() {
        assert_eq!(uses_sdk(&component_elements()), (24, 34));
        assert_eq!(uses_sdk(&[]), (0, 0));
    }

    #[test]
    fn report_lists_the_inspected_values() {
        let text = report(&component_elements());
        assert!(text.contains("package: com.example.app"));
        assert!(text.contains("minSdk: 24, targetSdk: 34"));
        assert!(text.contains("permissions (1):"));
        assert!(text.contains("android.permission.INTERNET"));
        assert!(text.contains("components (5):"));
        assert!(text.contains("activity .MainActivity (exported=true)"));
        assert!(text.contains("service .SyncService"));
        // A manifest with no components still reports the counts.
        let empty = report(&[]);
        assert!(empty.contains("components (0):"));
        assert!(empty.contains("permissions (0):"));
    }
}
