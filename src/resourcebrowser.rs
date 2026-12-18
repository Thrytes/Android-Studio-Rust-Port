//! Android resource browser: flatten values XML and file resources, then
//! group them by kind and name and resolve the active configuration.
//!
//! The browser only needs a path and, for `values/` files, the XML text. That
//! keeps it usable for a whole project index as well as for one file opened in
//! the editor, without depending on the project model.
//!
//! Drawable rows can also be inspected: [`preview`] reads a bitmap header or a
//! vector drawable through the preview helper and returns a renderable label
//! plus the vector path data.

use std::cmp::Ordering;
use std::collections::BTreeMap;

/// One resource declaration or resource file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Resource {
    pub kind: String,
    pub name: String,
    pub qualifier: String,
    pub path: String,
    /// 1-based line inside `path`; file-based resources start at line 1.
    pub line: usize,
}

/// `res/` folders that hold one resource per file.
const FILE_KINDS: &[&str] = &[
    "anim",
    "animator",
    "color",
    "drawable",
    "font",
    "interpolator",
    "layout",
    "menu",
    "mipmap",
    "navigation",
    "raw",
    "transition",
    "xml",
];

/// XML tags in `values/` that declare a browser resource.
const VALUES_TAGS: &[&str] = &[
    "string",
    "color",
    "dimen",
    "style",
    "bool",
    "integer",
    "string-array",
];

/// Parse one resource path.
///
/// Values XML contributes one entry per declaration; any other resource file
/// contributes one entry for the file itself. Both `/` and `\` separators are
/// accepted because paths arrive from Gradle and from Windows file dialogs.
pub fn parse(path: &str, text: &str) -> Vec<Resource> {
    if let Some(qualifier) = values_qualifier(path) {
        return parse_values(path, text, &qualifier);
    }
    file_resource(path).into_iter().collect()
}

/// Group by kind and name, with the default qualifier first inside each name.
pub fn group(resources: &[Resource]) -> Vec<(String, Vec<&Resource>)> {
    let mut groups: BTreeMap<&str, Vec<&Resource>> = BTreeMap::new();
    for resource in resources {
        groups.entry(&resource.kind).or_default().push(resource);
    }
    groups
        .into_iter()
        .map(|(kind, mut items)| {
            items.sort_by(|a, b| {
                a.name
                    .cmp(&b.name)
                    .then_with(|| qualifier_order(&a.qualifier, &b.qualifier))
                    .then_with(|| a.path.cmp(&b.path))
                    .then_with(|| a.line.cmp(&b.line))
            });
            (kind.to_string(), items)
        })
        .collect()
}

/// Qualifiers available for one kind/name pair, default (`""`) first.
pub fn variants(resources: &[Resource], kind: &str, name: &str) -> Vec<String> {
    let mut qualifiers: Vec<&str> = resources
        .iter()
        .filter(|resource| resource.kind == kind && resource.name == name)
        .map(|resource| resource.qualifier.as_str())
        .collect();
    qualifiers.sort_by(|a, b| qualifier_order(a, b));
    qualifiers.dedup();
    qualifiers.into_iter().map(str::to_string).collect()
}

/// Open the exact qualifier, falling back to the default resource.
pub fn open_target<'a>(
    resources: &'a [Resource],
    kind: &str,
    name: &str,
    qualifier: &str,
) -> Option<&'a Resource> {
    let find = |wanted: &str| {
        resources
            .iter()
            .find(|resource| {
                resource.kind == kind
                    && resource.name == name
                    && resource.qualifier == wanted
            })
    };
    find(qualifier).or_else(|| find(""))
}

/// One-line count summary, largest kind first.
pub fn summary(resources: &[Resource]) -> String {
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for resource in resources {
        *counts.entry(&resource.kind).or_default() += 1;
    }
    let mut counts: Vec<(&str, usize)> = counts.into_iter().collect();
    counts.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));

    let total = resources.len();
    let noun = if total == 1 { "resource" } else { "resources" };
    if counts.is_empty() {
        return format!("{total} {noun}");
    }
    let body = counts
        .iter()
        .map(|(kind, count)| format!("{count} {kind}"))
        .collect::<Vec<_>>()
        .join(", ");
    format!("{total} {noun}: {body}")
}

fn qualifier_order(a: &str, b: &str) -> Ordering {
    match (a.is_empty(), b.is_empty()) {
        (true, true) => Ordering::Equal,
        (true, false) => Ordering::Less,
        (false, true) => Ordering::Greater,
        (false, false) => a.cmp(b),
    }
}

fn path_segments(path: &str) -> Vec<&str> {
    path.split(|c| c == '/' || c == '\\')
        .filter(|segment| !segment.is_empty() && *segment != ".")
        .collect()
}

/// Qualifier encoded by a `values-*` directory, if this is a values file.
fn values_qualifier(path: &str) -> Option<String> {
    for segment in path_segments(path).iter().rev() {
        let Some(rest) = segment.strip_prefix("values") else {
            continue;
        };
        if rest.is_empty() {
            return Some(String::new());
        }
        if let Some(qualifier) = rest.strip_prefix('-') {
            return Some(qualifier.to_string());
        }
    }
    None
}

fn file_resource(path: &str) -> Option<Resource> {
    let segments = path_segments(path);
    let file = *segments.last()?;
    // Prefer the nearest type folder so a parent directory named `drawable`
    // cannot win over the real `res/drawable-hdpi` entry.
    let folder = segments[..segments.len().saturating_sub(1)]
        .iter()
        .rev()
        .find(|segment| FILE_KINDS.contains(&kind_of(segment)))?;
    let kind = kind_of(folder);
    let qualifier = folder.split_once('-').map(|(_, rest)| rest).unwrap_or("");
    Some(Resource {
        kind: kind.to_string(),
        name: file_stem(file)?.to_string(),
        qualifier: qualifier.to_string(),
        path: path.to_string(),
        line: 1,
    })
}

fn kind_of(folder: &str) -> &str {
    folder.split('-').next().unwrap_or(folder)
}

fn file_stem(file: &str) -> Option<&str> {
    let stem = file.rsplit_once('.').map(|(stem, _)| stem).unwrap_or(file);
    // Android's nine-patch suffix is part of the format, not the name.
    let stem = stem.strip_suffix(".9").unwrap_or(stem);
    if stem.is_empty() {
        None
    } else {
        Some(stem)
    }
}

fn parse_values(path: &str, text: &str, qualifier: &str) -> Vec<Resource> {
    let mut out = Vec::new();
    let mut line = 1;
    let mut cursor = 0;
    while cursor < text.len() {
        if text[cursor..].starts_with("<!--") {
            let Some(end) = text[cursor + 4..].find("-->") else {
                break;
            };
            let consumed = &text[cursor..cursor + 4 + end + 3];
            line += consumed.matches('\n').count();
            cursor += consumed.len();
            continue;
        }
        if text[cursor..].starts_with('<') {
            let Some(end) = find_tag_end(&text[cursor..]) else {
                break;
            };
            let tag_text = &text[cursor..=cursor + end];
            if let Some(kind) = opening_tag_kind(tag_text) {
                if let Some(name) = attribute_value(tag_text, "name") {
                    if !name.is_empty() {
                        out.push(Resource {
                            kind: kind.to_string(),
                            name,
                            qualifier: qualifier.to_string(),
                            path: path.to_string(),
                            line,
                        });
                    }
                }
            }
            line += tag_text.matches('\n').count();
            cursor += end + 1;
            continue;
        }
        // Skip text between tags without losing the line count.
        let next = text[cursor..]
            .find('<')
            .map(|offset| cursor + offset)
            .unwrap_or(text.len());
        line += text[cursor..next].matches('\n').count();
        cursor = next;
    }
    out
}

/// The resource kind declared by an opening values tag, if it is one.
fn opening_tag_kind(tag: &str) -> Option<&str> {
    let rest = tag.strip_prefix('<')?;
    if rest.starts_with('/') || rest.starts_with('!') || rest.starts_with('?') {
        return None;
    }
    let end = rest
        .find(|c: char| c.is_whitespace() || c == '>' || c == '/')
        .unwrap_or(rest.len());
    let name = &rest[..end];
    // Keep the tag as written: `string-array` stays its own browser kind.
    VALUES_TAGS.iter().copied().find(|known| *known == name)
}

/// Byte offset of the closing `>` of a tag, ignoring `>` inside quotes.
fn find_tag_end(tag: &str) -> Option<usize> {
    let mut quote = None;
    for (index, ch) in tag.char_indices() {
        match quote {
            Some(open) if ch == open => quote = None,
            Some(_) => {}
            None => match ch {
                '"' | '\'' => quote = Some(ch),
                '>' => return Some(index),
                _ => {}
            },
        }
    }
    None
}

/// Value of one attribute in an opening tag, without a full XML dependency.
fn attribute_value(tag: &str, wanted: &str) -> Option<String> {
    let mut rest = tag.strip_prefix('<')?;
    let tag_name_end = rest
        .find(|c: char| c.is_whitespace() || c == '>' || c == '/')
        .unwrap_or(rest.len());
    rest = &rest[tag_name_end..];
    loop {
        rest = rest.trim_start();
        if rest.is_empty() || rest.starts_with('>') || rest.starts_with("/>") {
            return None;
        }
        let name_end = rest
            .find(|c: char| c.is_whitespace() || c == '=' || c == '>' || c == '/')
            .unwrap_or(rest.len());
        if name_end == 0 {
            return None;
        }
        let name = &rest[..name_end];
        rest = rest[name_end..].trim_start();
        rest = rest.strip_prefix('=')?.trim_start();
        let quote = rest.chars().next()?;
        if quote != '"' && quote != '\'' {
            return None;
        }
        let value_body = &rest[1..];
        let end = value_body.find(quote)?;
        let value = &value_body[..end];
        if name == wanted {
            return Some(value.to_string());
        }
        rest = &value_body[end + 1..];
    }
}

/// What the resource list can show for one drawable row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Preview {
    /// One-line description, such as `icon.png: 24x24 PNG (8-bit RGBA)`.
    pub summary: String,
    /// Vector path lines; empty for bitmaps.
    pub paths: Vec<String>,
}

/// Inspect a drawable or mipmap resource from its file bytes.
///
/// Bitmaps are identified from their header and described with their pixel
/// size; vector XML is described and its viewport/path lines are returned so
/// the caller can render them. Non-drawable rows and unreadable content yield
/// `None`, which keeps the list's open-source action as the fallback.
pub fn preview(resource: &Resource, bytes: &[u8]) -> Option<Preview> {
    if resource.kind != "drawable" && resource.kind != "mipmap" {
        return None;
    }
    if crate::drawablepreview::image_info(&resource.path, bytes).is_some() {
        return Some(Preview {
            summary: crate::drawablepreview::describe(&resource.path, bytes),
            paths: Vec::new(),
        });
    }
    let xml = std::str::from_utf8(bytes).ok()?;
    let paths = crate::drawablepreview::vector_preview(xml);
    if paths.is_empty() {
        return None;
    }
    Some(Preview {
        summary: crate::drawablepreview::describe(&resource.path, bytes),
        paths,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resource(kind: &str, name: &str, qualifier: &str, path: &str) -> Resource {
        Resource {
            kind: kind.to_string(),
            name: name.to_string(),
            qualifier: qualifier.to_string(),
            path: path.to_string(),
            line: 1,
        }
    }

    #[test]
    fn parses_values_xml_with_directory_qualifier() {
        let text = "<resources>\n  <string name=\"app_name\">Demo</string>\n  <color name=\"primary\">#fff</color>\n</resources>";
        let parsed = parse("res/values-de-rDE/strings.xml", text);
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].kind, "string");
        assert_eq!(parsed[0].name, "app_name");
        assert_eq!(parsed[0].qualifier, "de-rDE");
        assert_eq!(parsed[0].line, 2);
        assert_eq!(parsed[1].kind, "color");
        assert_eq!(parsed[1].name, "primary");
    }

    #[test]
    fn parses_default_values() {
        let parsed = parse(
            "res/values/strings.xml",
            "<string name=\"title\">Hello</string>",
        );
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].qualifier, "");
        assert_eq!(parsed[0].path, "res/values/strings.xml");
    }

    #[test]
    fn parses_drawable_file() {
        let parsed = parse("res/drawable-hdpi/icon.png", "");
        assert_eq!(
            parsed,
            vec![Resource {
                kind: "drawable".to_string(),
                name: "icon".to_string(),
                qualifier: "hdpi".to_string(),
                path: "res/drawable-hdpi/icon.png".to_string(),
                line: 1,
            }]
        );
    }

    #[test]
    fn parses_mipmap_file() {
        let parsed = parse("res/mipmap-anydpi-v26/ic_launcher.xml", "");
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].kind, "mipmap");
        assert_eq!(parsed[0].name, "ic_launcher");
        assert_eq!(parsed[0].qualifier, "anydpi-v26");
    }

    #[test]
    fn skips_comments_including_multiline_ones() {
        let text = "<resources>\n<!-- <string name=\"hidden\">x</string> -->\n<string name=\"shown\">y</string>\n<!-- multi\nline -->\n<color name=\"after\">#000</color>\n</resources>";
        let parsed = parse("res/values/strings.xml", text);
        let names: Vec<&str> = parsed.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, vec!["shown", "after"]);
        assert_eq!(parsed[1].line, 6);
    }

    #[test]
    fn groups_by_kind_then_name_with_default_qualifier_first() {
        let resources = vec![
            resource("string", "z", "", "z.xml"),
            resource("drawable", "b", "hdpi", "b.png"),
            resource("drawable", "a", "hdpi", "a-hdpi.png"),
            resource("drawable", "a", "", "a.png"),
            resource("string", "a", "de", "a-de.xml"),
        ];
        let grouped = group(&resources);
        assert_eq!(grouped[0].0, "drawable");
        assert_eq!(grouped[1].0, "string");
        let drawables: Vec<(&str, &str)> = grouped[0]
            .1
            .iter()
            .map(|r| (r.name.as_str(), r.qualifier.as_str()))
            .collect();
        assert_eq!(drawables, vec![("a", ""), ("a", "hdpi"), ("b", "hdpi")]);
    }

    #[test]
    fn variants_put_default_first() {
        let resources = vec![
            resource("string", "x", "de", "x-de.xml"),
            resource("string", "x", "", "x.xml"),
            resource("string", "x", "night", "x-night.xml"),
            resource("string", "y", "", "y.xml"),
        ];
        assert_eq!(variants(&resources, "string", "x"), vec!["", "de", "night"]);
    }

    #[test]
    fn open_target_prefers_exact_and_falls_back_to_default() {
        let resources = vec![
            resource("string", "x", "", "x.xml"),
            resource("string", "x", "de", "x-de.xml"),
        ];
        assert_eq!(
            open_target(&resources, "string", "x", "de")
                .unwrap()
                .path,
            "x-de.xml"
        );
        assert_eq!(
            open_target(&resources, "string", "x", "fr")
                .unwrap()
                .path,
            "x.xml"
        );
        assert!(open_target(&resources, "drawable", "x", "").is_none());
    }

    #[test]
    fn summary_counts_kinds_largest_first() {
        let resources = vec![
            resource("string", "a", "", "a.xml"),
            resource("string", "b", "", "b.xml"),
            resource("drawable", "c", "", "c.png"),
            resource("color", "d", "", "d.xml"),
            resource("color", "e", "", "e.xml"),
            resource("color", "f", "", "f.xml"),
        ];
        assert_eq!(
            summary(&resources),
            "6 resources: 3 color, 2 string, 1 drawable"
        );
    }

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

    #[test]
    fn preview_reads_bitmap_dimensions() {
        let icon = resource("drawable", "icon", "hdpi", "res/drawable-hdpi/icon.png");
        let preview = preview(&icon, &png_fixture(24, 16, 8, 6)).unwrap();
        assert!(preview.paths.is_empty());
        assert!(preview.summary.contains("24x16 PNG"), "{}", preview.summary);
        assert!(preview.summary.contains("RGBA"), "{}", preview.summary);
    }

    #[test]
    fn preview_reads_vector_paths() {
        let icon = resource("drawable", "ic", "", "res/drawable/ic.xml");
        let xml = br#"<vector xmlns:android="http://schemas.android.com/apk/res/android"
            android:viewportWidth="24" android:viewportHeight="24">
            <path android:pathData="M0,0 L10,10"/>
            <path android:pathData="M10,10 L20,20"/>
        </vector>"#;
        let preview = preview(&icon, xml).unwrap();
        assert_eq!(
            preview.paths,
            vec![
                "viewport: 24x24",
                "path 1: M0,0 L10,10",
                "path 2: M10,10 L20,20"
            ]
        );
        assert!(
            preview.summary.contains("vector 24x24"),
            "{}",
            preview.summary
        );
        assert!(preview.summary.contains("2 path(s)"), "{}", preview.summary);
    }

    #[test]
    fn preview_accepts_mipmap_rows() {
        let icon = resource(
            "mipmap",
            "ic_launcher",
            "anydpi-v26",
            "res/mipmap-anydpi-v26/ic_launcher.xml",
        );
        let xml = br#"<vector android:viewportWidth="108" android:viewportHeight="108">
            <path android:pathData="M0,0 L1,1"/>
        </vector>"#;
        let preview = preview(&icon, xml).unwrap();
        assert_eq!(
            preview.paths,
            vec!["viewport: 108x108", "path 1: M0,0 L1,1"]
        );
    }

    #[test]
    fn preview_ignores_non_drawables_and_unreadable_content() {
        let title = resource("string", "title", "", "res/values/strings.xml");
        assert!(preview(&title, &png_fixture(1, 1, 8, 6)).is_none());

        let notes = resource("drawable", "notes", "", "res/drawable/notes.txt");
        assert!(preview(&notes, b"hello").is_none());

        let broken = resource("drawable", "broken", "", "res/drawable/broken.xml");
        assert!(preview(&broken, b"<vector><path").is_none());
    }
}
