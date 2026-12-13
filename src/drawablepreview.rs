//! Drawable preview metadata for the resource list (RS-115).
//!
//! A resource-list row only knows a path until its bytes are inspected. This
//! module reads the small headers that decide what a preview can show - PNG
//! IHDR, WebP VP8X/VP8 canvas sizes, and Android vector viewport/path data -
//! without decoding pixels or pulling in an image or XML crate.
//!
//! Everything is std only and free of crate references, so the file compiles
//! and tests on its own as a crate root.

/// Size and pixel format read from an image header.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BitmapInfo {
    pub width: u32,
    pub height: u32,
    pub bits: u8,
    pub color_type: u8,
}

/// Read the IHDR chunk from a PNG header.
///
/// The PNG magic is only checked as far as `89 50 4E 47`; the rest of the
/// signature is accepted when present. That keeps hand-built fixtures and
/// partially streamed headers usable while still requiring a real IHDR chunk
/// before any dimensions are trusted.
pub fn png_info(bytes: &[u8]) -> Option<BitmapInfo> {
    if bytes.get(0..4)? != b"\x89PNG" {
        return None;
    }

    // A complete signature is eight bytes, but the four magic bytes above are
    // enough to identify a PNG. Start the chunk at 8 for a normal file and at
    // 4 for an abbreviated fixture that begins with the chunk length.
    let chunk_start = if bytes.get(4..8)? == b"\r\n\x1a\n" {
        8
    } else {
        4
    };
    let length = be_u32(bytes, chunk_start)? as usize;
    let kind = bytes.get(chunk_start + 4..chunk_start + 8)?;
    if kind != b"IHDR" || length < 13 {
        return None;
    }

    let data = bytes.get(chunk_start + 8..chunk_start + 21)?;
    Some(BitmapInfo {
        width: be_u32(data, 0)?,
        height: be_u32(data, 4)?,
        bits: *data.get(8)?,
        color_type: *data.get(9)?,
    })
}

/// Read the canvas size from a WebP VP8X or lossy VP8 header.
///
/// WebP has no bit-depth field in these headers, so callers get the 8-bit,
/// color-type-0 placeholder that the preview uses for every WebP.
pub fn webp_info(bytes: &[u8]) -> Option<BitmapInfo> {
    if bytes.get(0..4)? != b"RIFF" || bytes.get(8..12)? != b"WEBP" {
        return None;
    }

    let mut offset = 12;
    while offset + 8 <= bytes.len() {
        let fourcc = bytes.get(offset..offset + 4)?;
        let size = le_u32(bytes, offset + 4)? as usize;
        let data_start = offset + 8;
        let data_end = data_start.checked_add(size)?;
        if data_end > bytes.len() {
            return None;
        }
        let data = &bytes[data_start..data_end];

        if fourcc == b"VP8X" {
            if let Some(info) = vp8x_info(data) {
                return Some(info);
            }
        } else if fourcc == b"VP8 " {
            if let Some(info) = vp8_info(data) {
                return Some(info);
            }
        }

        // RIFF chunks are padded to an even byte boundary.
        offset = data_end + (size & 1);
    }
    None
}

/// Look up bitmap metadata by the path's extension.
pub fn image_info(path: &str, bytes: &[u8]) -> Option<BitmapInfo> {
    if has_extension(path, "png") {
        png_info(bytes)
    } else if has_extension(path, "webp") {
        webp_info(bytes)
    } else {
        None
    }
}

/// Human-readable preview lines for a vector drawable.
///
/// The viewport is emitted first (when the document declares one), followed by
/// one numbered line per `<path android:pathData="...">`.
pub fn vector_preview(xml: &str) -> Vec<String> {
    let parts = vector_parts(xml);
    let mut lines = Vec::new();
    if let Some((width, height)) = parts.viewport {
        lines.push(format!(
            "viewport: {}x{}",
            format_number(width),
            format_number(height)
        ));
    }
    for (index, path) in parts.paths.iter().enumerate() {
        lines.push(format!("path {}: {path}", index + 1));
    }
    lines
}

/// One-line description of a drawable, for the resource list.
pub fn describe(path: &str, bytes: &[u8]) -> String {
    if let Some(info) = image_info(path, bytes) {
        if has_extension(path, "webp") {
            return format!("{path}: {}x{} WebP (8-bit)", info.width, info.height);
        }
        let color = match info.color_type {
            0 => "grayscale".to_string(),
            2 => "RGB".to_string(),
            3 => "indexed".to_string(),
            4 => "grayscale+alpha".to_string(),
            6 => "RGBA".to_string(),
            other => format!("color type {other}"),
        };
        return format!(
            "{path}: {}x{} PNG ({}-bit {})",
            info.width, info.height, info.bits, color
        );
    }

    if has_extension(path, "xml") {
        if let Ok(xml) = std::str::from_utf8(bytes) {
            let parts = vector_parts(xml);
            // An XML file with neither a viewport nor path data is not a
            // vector drawable worth previewing.
            if parts.viewport.is_some() || !parts.paths.is_empty() {
                let size = match parts.viewport {
                    Some((width, height)) => {
                        format!("{}x{}", format_number(width), format_number(height))
                    }
                    None => "?".to_string(),
                };
                return format!("{path}: vector {size}, {} path(s)", parts.paths.len());
            }
        }
    }

    "unsupported".to_string()
}

/// Count bitmap and vector entries in `(name, kind-or-description)` pairs.
///
/// The second field may be a short kind (`bitmap`, `vector`) or the text
/// returned by [`describe`]; both forms are classified. Empty input keeps the
/// header-only form used elsewhere in the IDE: `0 drawable(s)`.
pub fn summary(items: &[(String, String)]) -> String {
    if items.is_empty() {
        return "0 drawable(s)".to_string();
    }

    let mut bitmaps = 0;
    let mut vectors = 0;
    for (name, detail) in items {
        if is_vector_item(name, detail) {
            vectors += 1;
        } else if is_bitmap_item(name, detail) {
            bitmaps += 1;
        }
    }

    let mut parts = Vec::new();
    if bitmaps > 0 {
        parts.push(format!("{bitmaps} bitmap"));
    }
    if vectors > 0 {
        parts.push(format!("{vectors} vector"));
    }
    if parts.is_empty() {
        format!("{} drawable(s)", items.len())
    } else {
        format!("{} drawable(s): {}", items.len(), parts.join(", "))
    }
}

/// Parsed pieces of a vector drawable.
struct VectorParts {
    viewport: Option<(f64, f64)>,
    paths: Vec<String>,
}

/// Collect the viewport and normalized path data from vector XML.
fn vector_parts(xml: &str) -> VectorParts {
    let width = attribute_value(xml, "android:viewportWidth")
        .or_else(|| attribute_value(xml, "viewportWidth"))
        .or_else(|| attribute_value(xml, "android:width"));
    let height = attribute_value(xml, "android:viewportHeight")
        .or_else(|| attribute_value(xml, "viewportHeight"))
        .or_else(|| attribute_value(xml, "android:height"));

    let viewport = match (
        width.and_then(parse_dimension),
        height.and_then(parse_dimension),
    ) {
        (Some(width), Some(height)) => Some((width, height)),
        _ => None,
    };

    let mut paths = Vec::new();
    for tag in path_tags(xml) {
        if let Some(data) =
            attribute_value(tag, "android:pathData").or_else(|| attribute_value(tag, "pathData"))
        {
            let data = normalize_path_data(data);
            if !data.is_empty() {
                paths.push(data);
            }
        }
    }

    VectorParts { viewport, paths }
}

/// All `<path ...>` tags in `xml`.
fn path_tags(xml: &str) -> Vec<&str> {
    let mut tags = Vec::new();
    let mut search = 0;
    while let Some(relative) = xml[search..].find("<path") {
        let start = search + relative;
        let after = start + "<path".len();
        let boundary = xml[after..]
            .chars()
            .next()
            .map_or(true, |ch| ch.is_whitespace() || ch == '>' || ch == '/');
        if !boundary {
            search = after;
            continue;
        }
        let Some(end_relative) = xml[after..].find('>') else {
            break;
        };
        let end = after + end_relative;
        tags.push(&xml[start..=end]);
        search = end + 1;
    }
    tags
}

/// Value of the first `name="..."` attribute in a tag or document fragment.
///
/// This is a scanner, not an XML parser: the drawable headers are generated
/// markup, so a name followed by `=` and a quoted value is enough. A match
/// that is not followed by `=` (for example `pathDataCompat`) is skipped.
fn attribute_value<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    let mut search = 0;
    while let Some(relative) = text[search..].find(name) {
        let start = search + relative;
        let after = start + name.len();
        let rest = text[after..].trim_start();
        let Some(rest) = rest.strip_prefix('=') else {
            search = after;
            continue;
        };
        let rest = rest.trim_start();
        let quote = rest.chars().next()?;
        if quote != '"' && quote != '\'' {
            return None;
        }
        let value = &rest[quote.len_utf8()..];
        let end = value.find(quote)?;
        return Some(&value[..end]);
    }
    None
}

/// Parse a viewport number, accepting the `dp`/`dip`/`px` suffixes Android
/// uses on the `width`/`height` fallbacks.
fn parse_dimension(value: &str) -> Option<f64> {
    let value = value.trim();
    let value = ["dp", "dip", "px", "sp"]
        .iter()
        .find_map(|suffix| value.strip_suffix(suffix))
        .unwrap_or(value)
        .trim();
    value
        .parse::<f64>()
        .ok()
        .filter(|number| number.is_finite() && *number >= 0.0)
}

/// Normalize whitespace in path data for a compact preview line.
fn normalize_path_data(data: &str) -> String {
    let mut out = String::new();
    let mut pending_space = false;
    for ch in data.trim().chars() {
        if ch.is_whitespace() {
            pending_space = true;
            continue;
        }
        if ch == ',' {
            out.push(',');
            pending_space = false;
            continue;
        }
        if pending_space && !out.is_empty() {
            out.push(' ');
        }
        out.push(ch);
        pending_space = false;
    }
    out
}

/// Render an integer viewport without a trailing `.0`.
fn format_number(number: f64) -> String {
    if number.fract() == 0.0 {
        format!("{}", number as i64)
    } else {
        let text = format!("{number}");
        text.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

/// Extract a 24-bit little-endian canvas dimension and add the stored -1.
fn vp8x_dimension(data: &[u8], offset: usize) -> Option<u32> {
    let bytes = data.get(offset..offset + 3)?;
    Some(1 + u32::from(bytes[0]) + (u32::from(bytes[1]) << 8) + (u32::from(bytes[2]) << 16))
}

/// Canvas size from a VP8X chunk payload.
fn vp8x_info(data: &[u8]) -> Option<BitmapInfo> {
    if data.len() < 10 {
        return None;
    }
    Some(BitmapInfo {
        width: vp8x_dimension(data, 4)?,
        height: vp8x_dimension(data, 7)?,
        bits: 8,
        color_type: 0,
    })
}

/// Frame size from a lossy VP8 key-frame header.
fn vp8_info(data: &[u8]) -> Option<BitmapInfo> {
    if data.len() < 10 {
        return None;
    }
    // Only a key frame carries the start code and full dimensions.
    if data[0] & 1 != 0 || data.get(3..6)? != [0x9d, 0x01, 0x2a] {
        return None;
    }
    let width = u16::from_le_bytes([data[6], data[7]]) & 0x3fff;
    let height = u16::from_le_bytes([data[8], data[9]]) & 0x3fff;
    if width == 0 || height == 0 {
        return None;
    }
    Some(BitmapInfo {
        width: u32::from(width),
        height: u32::from(height),
        bits: 8,
        color_type: 0,
    })
}

fn be_u32(bytes: &[u8], offset: usize) -> Option<u32> {
    let value: [u8; 4] = bytes.get(offset..offset + 4)?.try_into().ok()?;
    Some(u32::from_be_bytes(value))
}

fn le_u32(bytes: &[u8], offset: usize) -> Option<u32> {
    let value: [u8; 4] = bytes.get(offset..offset + 4)?.try_into().ok()?;
    Some(u32::from_le_bytes(value))
}

/// Whether `path` ends in `extension`, ignoring case and directory style.
fn has_extension(path: &str, extension: &str) -> bool {
    let name = path
        .rsplit(|ch| ch == '/' || ch == '\\')
        .next()
        .unwrap_or(path);
    name.rsplit_once('.')
        .is_some_and(|(_, actual)| actual.eq_ignore_ascii_case(extension))
}

fn is_vector_item(name: &str, detail: &str) -> bool {
    let detail = detail.to_ascii_lowercase();
    has_extension(name, "xml") || detail == "xml" || detail == "vector" || detail.contains("vector")
}

fn is_bitmap_item(name: &str, detail: &str) -> bool {
    let detail = detail.to_ascii_lowercase();
    ["png", "webp", "jpg", "jpeg", "gif", "bmp"]
        .iter()
        .any(|extension| has_extension(name, extension))
        || detail.contains("bitmap")
        || detail.contains("png")
        || detail.contains("webp")
        || detail.contains("jpeg")
        || detail.contains("jpg")
        || detail.contains("gif")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png_fixture(width: u32, height: u32, bits: u8, color_type: u8) -> Vec<u8> {
        let mut bytes = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
        bytes.extend_from_slice(&13u32.to_be_bytes());
        bytes.extend_from_slice(b"IHDR");
        bytes.extend_from_slice(&width.to_be_bytes());
        bytes.extend_from_slice(&height.to_be_bytes());
        bytes.push(bits);
        bytes.push(color_type);
        bytes.extend_from_slice(&[0, 0, 0]); // compression, filter and interlace
        bytes.extend_from_slice(&[0, 0, 0, 0]); // CRC
        bytes
    }

    fn vp8x_fixture(width: u32, height: u32) -> Vec<u8> {
        let mut bytes = b"RIFF".to_vec();
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes.extend_from_slice(b"WEBP");
        bytes.extend_from_slice(b"VP8X");
        bytes.extend_from_slice(&10u32.to_le_bytes());
        bytes.push(0);
        bytes.extend_from_slice(&[0, 0, 0]);
        for value in [width - 1, height - 1] {
            bytes.extend_from_slice(&[value as u8, (value >> 8) as u8, (value >> 16) as u8]);
        }
        bytes
    }

    #[test]
    fn png_info_reads_ihdr() {
        let png = png_fixture(24, 16, 8, 6);
        assert_eq!(
            png_info(&png),
            Some(BitmapInfo {
                width: 24,
                height: 16,
                bits: 8,
                color_type: 6,
            })
        );
    }

    #[test]
    fn png_info_rejects_invalid_header() {
        assert_eq!(png_info(b"not a png"), None);
        assert_eq!(png_info(&[0x89, b'P', b'N', b'G']), None);
    }

    #[test]
    fn webp_info_reads_vp8x() {
        let webp = vp8x_fixture(32, 12);
        assert_eq!(
            webp_info(&webp),
            Some(BitmapInfo {
                width: 32,
                height: 12,
                bits: 8,
                color_type: 0,
            })
        );
    }

    #[test]
    fn webp_info_rejects_invalid_header() {
        assert_eq!(webp_info(b"RIFF\0\0\0\0NOPE"), None);
        assert_eq!(webp_info(b"not a webp"), None);
    }

    #[test]
    fn image_info_selects_by_extension() {
        let png = png_fixture(8, 9, 8, 2);
        let webp = vp8x_fixture(10, 11);
        assert_eq!(image_info("icon.PNG", &png).map(|info| info.width), Some(8));
        assert_eq!(
            image_info("photo.webp", &webp).map(|info| info.height),
            Some(11)
        );
        assert_eq!(image_info("notes.txt", &png), None);
    }

    #[test]
    fn vector_preview_lists_viewport_and_two_paths() {
        let xml = r#"<vector xmlns:android="http://schemas.android.com/apk/res/android"
            android:viewportWidth="24" android:viewportHeight="24">
            <path android:pathData="M0,0 L10,10"/>
            <path android:pathData="M10,10 L20,20"/>
        </vector>"#;
        assert_eq!(
            vector_preview(xml),
            vec![
                "viewport: 24x24".to_string(),
                "path 1: M0,0 L10,10".to_string(),
                "path 2: M10,10 L20,20".to_string(),
            ]
        );
    }

    #[test]
    fn describe_bitmap_vector_and_unsupported() {
        let png = png_fixture(24, 24, 8, 6);
        assert_eq!(
            describe("icon.png", &png),
            "icon.png: 24x24 PNG (8-bit RGBA)"
        );

        let xml = br#"<vector android:viewportWidth="24" android:viewportHeight="24">
            <path android:pathData="M0,0 L10,10"/>
            <path android:pathData="M10,10 L20,20"/>
            <path android:pathData="M20,20 L24,24"/>
        </vector>"#;
        assert_eq!(describe("ic.xml", xml), "ic.xml: vector 24x24, 3 path(s)");
        assert_eq!(describe("notes.txt", b"hello"), "unsupported");
    }

    #[test]
    fn summary_counts_bitmaps_and_vectors() {
        let items = vec![
            ("icon.png".to_string(), "bitmap".to_string()),
            ("photo.webp".to_string(), "bitmap".to_string()),
            ("ic.xml".to_string(), "vector".to_string()),
        ];
        assert_eq!(summary(&items), "3 drawable(s): 2 bitmap, 1 vector");
    }

    #[test]
    fn summary_empty_has_no_buckets() {
        assert_eq!(summary(&[]), "0 drawable(s)");
    }
}
