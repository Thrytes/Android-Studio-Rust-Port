//! Vector Asset Studio: turn simple SVG artwork into Android vector drawables.
//!
//! This is deliberately a small, dependency-free SVG reader. It understands
//! the subset that Vector Asset Studio imports - `<path>` elements, fills on
//! paths or enclosing groups, and an `svg` viewport - and ignores everything
//! else. Malformed markup is skipped rather than treated as a hard error, so a
//! partially edited SVG can never make the importer panic.

/// One imported path and its optional CSS fill.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SvgShape {
    pub path_data: String,
    pub fill: Option<String>,
}

/// A tag found in an SVG document.
#[derive(Clone, Copy, Debug)]
struct Tag<'a> {
    name: &'a str,
    /// Attribute text after the tag name, with any self-closing slash removed.
    attrs: &'a str,
    closing: bool,
    self_closing: bool,
}

/// Parse every `<path>` that has a `d` attribute.
///
/// A path's own `fill` wins; otherwise the nearest enclosing `<g fill=...>`
/// is used. Comments, `<rect>` and `<circle>` are intentionally ignored.
pub fn parse_svg(text: &str) -> Vec<SvgShape> {
    let mut shapes = Vec::new();
    // One entry per open <g>. `None` means that group had no fill attribute,
    // so lookup walks outward to the nearest ancestor that did.
    let mut groups: Vec<Option<String>> = Vec::new();

    for tag in tags(text) {
        if tag.closing {
            if tag.name == "g" {
                groups.pop();
            }
            continue;
        }

        match tag.name {
            "g" => {
                if !tag.self_closing {
                    groups.push(attr_value(tag.attrs, "fill"));
                }
            }
            "path" => {
                let Some(path_data) = attr_value(tag.attrs, "d") else {
                    continue;
                };
                let fill = attr_value(tag.attrs, "fill")
                    .or_else(|| groups.iter().rev().find_map(|fill| fill.as_ref().cloned()));
                shapes.push(SvgShape { path_data, fill });
            }
            _ => {}
        }
    }

    shapes
}

/// Read the document viewport.
///
/// `viewBox="minX minY W H"` wins over `width`/`height`, which may be plain
/// numbers or pixels. A missing or unusable size returns `None`.
pub fn viewport(text: &str) -> Option<(f64, f64)> {
    let tags = tags(text);

    for tag in &tags {
        if tag.closing || tag.name != "svg" {
            continue;
        }
        if let Some(value) = attr_value(tag.attrs, "viewBox") {
            if let Some(size) = parse_view_box(&value) {
                return Some(size);
            }
        }
    }

    for tag in &tags {
        if tag.closing || tag.name != "svg" {
            continue;
        }
        let (Some(width), Some(height)) = (
            attr_value(tag.attrs, "width").and_then(|value| parse_px(&value)),
            attr_value(tag.attrs, "height").and_then(|value| parse_px(&value)),
        ) else {
            continue;
        };
        return Some((width, height));
    }

    None
}

/// Normalize path data for display and export.
///
/// Runs of whitespace become one space, and whitespace before a comma is
/// removed. The path grammar is otherwise left alone: this is a clean-up, not
/// a path parser.
pub fn normalize_path_data(data: &str) -> String {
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

/// Convert a CSS color to Android's `#AARRGGBB` form.
///
/// Supports `#RGB`, `#RRGGBB`, `rgb(r, g, b)` and `none` (which is no color).
pub fn color_from_css(css: &str) -> Option<String> {
    let css = css.trim();
    if css.eq_ignore_ascii_case("none") {
        return None;
    }

    if let Some(hex) = css.strip_prefix('#') {
        if hex.len() == 3 && hex.chars().all(|ch| ch.is_ascii_hexdigit()) {
            let mut out = String::from("#FF");
            for ch in hex.chars() {
                let upper = ch.to_ascii_uppercase();
                out.push(upper);
                out.push(upper);
            }
            return Some(out);
        }
        if hex.len() == 6 && hex.chars().all(|ch| ch.is_ascii_hexdigit()) {
            return Some(format!("#FF{}", hex.to_ascii_uppercase()));
        }
        return None;
    }

    let lower = css.to_ascii_lowercase();
    if lower.starts_with("rgb(") && css.ends_with(')') {
        let inner = &css[4..css.len() - 1];
        let mut channels = Vec::new();
        for part in inner.split(',') {
            let value = part.trim().parse::<u16>().ok()?;
            if value > 255 {
                return None;
            }
            channels.push(value);
        }
        if channels.len() != 3 {
            return None;
        }
        return Some(format!(
            "#FF{:02X}{:02X}{:02X}",
            channels[0], channels[1], channels[2]
        ));
    }

    None
}

/// Build an Android vector drawable XML document.
///
/// The declared size is always 24dp; `width` and `height` describe the SVG
/// coordinate system and become the viewport. Missing path fills default to
/// opaque black.
pub fn to_vector_drawable(
    shapes: &[SvgShape],
    width: f64,
    height: f64,
    tint: Option<&str>,
) -> String {
    let mut out = String::new();
    out.push_str("<vector xmlns:android=\"http://schemas.android.com/apk/res/android\"");
    out.push_str(" android:width=\"24dp\"");
    out.push_str(" android:height=\"24dp\"");
    out.push_str(&format!(
        " android:viewportWidth=\"{}\"",
        format_number(width)
    ));
    out.push_str(&format!(
        " android:viewportHeight=\"{}\"",
        format_number(height)
    ));
    if let Some(tint) = tint {
        out.push_str(&format!(" android:tint=\"{}\"", escape_attr(tint)));
    }
    out.push_str(">\n");

    for shape in shapes {
        let fill = shape.fill.as_deref().unwrap_or("#FF000000");
        out.push_str("    <path android:fillColor=\"");
        out.push_str(&escape_attr(fill));
        out.push_str("\" android:pathData=\"");
        out.push_str(&escape_attr(&shape.path_data));
        out.push_str("\"/>\n");
    }

    out.push_str("</vector>");
    out
}

/// Import an SVG as an Android vector drawable.
///
/// A viewport and at least one supported path are required. The returned text
/// starts with a comment naming the source file.
pub fn import(name: &str, svg: &str) -> Result<String, String> {
    let (width, height) =
        viewport(svg).ok_or_else(|| "SVG has no usable viewport".to_string())?;
    let shapes = parse_svg(svg);
    if shapes.is_empty() {
        return Err("SVG contains no supported <path> elements".to_string());
    }

    let drawable = to_vector_drawable(&shapes, width, height, None);
    Ok(format!("<!-- imported from {} -->\n{}", name, drawable))
}

/// Every start, end and self-closing tag in document order.
fn tags(text: &str) -> Vec<Tag<'_>> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut index = 0;

    while index < bytes.len() {
        if bytes[index] != b'<' {
            index += 1;
            continue;
        }

        // Comments are opaque even when they contain path-like markup.
        if text[index..].starts_with("<!--") {
            match text[index + 4..].find("-->") {
                Some(offset) => index = index + 4 + offset + 3,
                None => break,
            }
            continue;
        }

        let Some(end) = tag_end(bytes, index) else {
            break;
        };
        let raw = text[index + 1..end].trim();
        index = end + 1;

        if raw.is_empty() || raw.starts_with('?') || raw.starts_with('!') {
            continue;
        }

        let (closing, raw) = match raw.strip_prefix('/') {
            Some(rest) => (true, rest.trim()),
            None => (false, raw),
        };
        let raw = raw.trim_end();
        let self_closing = !closing && raw.ends_with('/');
        let raw = if self_closing {
            raw[..raw.len() - 1].trim_end()
        } else {
            raw
        };

        let name_end = raw.find(|ch: char| ch.is_whitespace()).unwrap_or(raw.len());
        let name = &raw[..name_end];
        if name.is_empty() {
            continue;
        }
        out.push(Tag {
            name,
            attrs: raw[name_end..].trim(),
            closing,
            self_closing,
        });
    }

    out
}

/// Find the closing `>` of a tag, ignoring `>` inside quoted values.
fn tag_end(bytes: &[u8], start: usize) -> Option<usize> {
    let mut quote = None;
    let mut index = start + 1;

    while index < bytes.len() {
        let byte = bytes[index];
        match quote {
            Some(open) if byte == open => quote = None,
            Some(_) => {}
            None if byte == b'"' || byte == b'\'' => quote = Some(byte),
            None if byte == b'>' => return Some(index),
            None => {}
        }
        index += 1;
    }

    None
}

/// Value of one attribute, accepting single or double quotes.
fn attr_value(attrs: &str, wanted: &str) -> Option<String> {
    let bytes = attrs.as_bytes();
    let mut index = 0;

    while index < bytes.len() {
        while index < bytes.len() && bytes[index].is_ascii_whitespace() {
            index += 1;
        }
        if index >= bytes.len() {
            break;
        }

        let name_start = index;
        while index < bytes.len()
            && !bytes[index].is_ascii_whitespace()
            && bytes[index] != b'='
        {
            index += 1;
        }
        let name = &attrs[name_start..index];
        if name.is_empty() {
            index += 1;
            continue;
        }

        while index < bytes.len() && bytes[index].is_ascii_whitespace() {
            index += 1;
        }
        if index >= bytes.len() || bytes[index] != b'=' {
            // Boolean attribute: it has no value to return.
            continue;
        }
        index += 1;
        while index < bytes.len() && bytes[index].is_ascii_whitespace() {
            index += 1;
        }
        if index >= bytes.len() {
            break;
        }

        let quote = bytes[index];
        if quote == b'"' || quote == b'\'' {
            index += 1;
            let value_start = index;
            while index < bytes.len() && bytes[index] != quote {
                index += 1;
            }
            let value = &attrs[value_start..index];
            if index < bytes.len() {
                index += 1;
            }
            if name == wanted {
                return Some(value.to_string());
            }
        } else {
            let value_start = index;
            while index < bytes.len() && !bytes[index].is_ascii_whitespace() {
                index += 1;
            }
            if name == wanted {
                return Some(attrs[value_start..index].to_string());
            }
        }
    }

    None
}

/// Parse the four numbers in a `viewBox` and return its width and height.
fn parse_view_box(value: &str) -> Option<(f64, f64)> {
    let mut numbers = Vec::new();
    for part in value.split(|ch: char| ch.is_whitespace() || ch == ',') {
        if part.is_empty() {
            continue;
        }
        numbers.push(part.parse::<f64>().ok()?);
    }

    if numbers.len() < 4 {
        return None;
    }
    let (width, height) = (numbers[2], numbers[3]);
    if width.is_finite() && height.is_finite() && width > 0.0 && height > 0.0 {
        Some((width, height))
    } else {
        None
    }
}

/// Parse a width/height value, with an optional `px` suffix.
fn parse_px(value: &str) -> Option<f64> {
    let value = value.trim();
    let lower = value.to_ascii_lowercase();
    let number = if lower.ends_with("px") {
        &value[..value.len() - 2]
    } else {
        value
    };

    let parsed = number.trim().parse::<f64>().ok()?;
    if parsed.is_finite() && parsed > 0.0 {
        Some(parsed)
    } else {
        None
    }
}

/// Format an f64 without a trailing `.0`, which Android treats as an integer.
fn format_number(value: f64) -> String {
    if value == 0.0 {
        return "0".to_string();
    }
    let text = format!("{}", value);
    if text == "-0" {
        "0".to_string()
    } else {
        text
    }
}

/// Escape text for use inside a double-quoted XML attribute.
fn escape_attr(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            other => out.push(other),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_two_paths() {
        let svg = r##"
            <svg viewBox="0 0 24 24">
                <path d="M0 0 L1 1" />
                <path fill="#f00" d='M2 2 L3 3' />
            </svg>
        "##;
        let shapes = parse_svg(svg);
        assert_eq!(shapes.len(), 2);
        assert_eq!(shapes[0].path_data, "M0 0 L1 1");
        assert_eq!(shapes[1].path_data, "M2 2 L3 3");
    }

    #[test]
    fn group_fill_is_inherited() {
        let svg = r##"<svg><g fill="#0f0"><path d="M0 0" /></g></svg>"##;
        let shapes = parse_svg(svg);
        assert_eq!(shapes[0].fill.as_deref(), Some("#0f0"));
    }

    #[test]
    fn path_fill_wins_over_group() {
        let svg = r##"<svg><g fill="#0f0"><path d="M0 0" fill="#00f" /></g></svg>"##;
        let shapes = parse_svg(svg);
        assert_eq!(shapes[0].fill.as_deref(), Some("#00f"));
    }

    #[test]
    fn ignores_comments_rectangles_and_circles() {
        let svg = r#"
            <svg>
                <!-- <path d="M9 9" /> -->
                <rect width="10" height="10" />
                <circle cx="5" cy="5" r="5" />
                <path d="M0 0" />
            </svg>
        "#;
        let shapes = parse_svg(svg);
        assert_eq!(shapes.len(), 1);
        assert_eq!(shapes[0].path_data, "M0 0");
    }

    #[test]
    fn viewbox_defines_viewport() {
        assert_eq!(
            viewport(r#"<svg viewBox="0 0 24 12"></svg>"#),
            Some((24.0, 12.0))
        );
    }

    #[test]
    fn width_and_height_define_viewport() {
        assert_eq!(
            viewport(r#"<svg width="10px" height="20px"></svg>"#),
            Some((10.0, 20.0))
        );
    }

    #[test]
    fn missing_viewport_is_none() {
        assert_eq!(viewport(r#"<svg><path d="M0 0" /></svg>"#), None);
    }

    #[test]
    fn normalizes_whitespace() {
        assert_eq!(
            normalize_path_data("  M 0   0\n L 10 10  "),
            "M 0 0 L 10 10"
        );
        assert_eq!(normalize_path_data("M 0 , 0"), "M 0, 0");
    }

    #[test]
    fn converts_css_colors() {
        assert_eq!(color_from_css("#abc").as_deref(), Some("#FFAABBCC"));
        assert_eq!(color_from_css("#112233").as_deref(), Some("#FF112233"));
        assert_eq!(
            color_from_css("rgb(255, 0, 16)").as_deref(),
            Some("#FFFF0010")
        );
        assert_eq!(color_from_css("none"), None);
    }

    #[test]
    fn drawable_contains_vector_and_paths() {
        let shapes = [
            SvgShape {
                path_data: "M0 0 L1 1".to_string(),
                fill: Some("#FFFF0000".to_string()),
            },
            SvgShape {
                path_data: "M2 2 L3 3".to_string(),
                fill: None,
            },
        ];
        let xml = to_vector_drawable(&shapes, 24.0, 12.0, Some("#FF0000FF"));
        assert!(xml.starts_with("<vector"));
        assert!(xml.contains("android:viewportWidth=\"24\""));
        assert!(xml.contains("android:viewportHeight=\"12\""));
        assert!(xml.contains("android:tint=\"#FF0000FF\""));
        assert!(xml.contains("android:fillColor=\"#FFFF0000\""));
        assert!(xml.contains("android:fillColor=\"#FF000000\""));
        assert_eq!(xml.matches("<path").count(), 2);
        assert!(xml.ends_with("</vector>"));
    }

    #[test]
    fn import_errors_without_paths() {
        let result = import("empty.svg", r#"<svg viewBox="0 0 24 24"></svg>"#);
        assert!(result.is_err());
    }

    #[test]
    fn import_builds_drawable_with_source_comment() {
        let svg = r##"<svg viewBox="0 0 24 24"><path d="M0 0 L1 1" fill="#f00" /></svg>"##;
        let xml = import("icon.svg", svg).expect("import should succeed");
        assert!(xml.contains("<!-- imported from icon.svg -->"));
        assert!(xml.contains("<vector"));
        assert!(xml.contains("<path"));
        assert!(xml.ends_with("</vector>"));
    }
}
