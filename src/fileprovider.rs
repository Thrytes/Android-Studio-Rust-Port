//! Inspect FileProvider path mappings.
//!
//! A `FileProvider` declares its shared roots in `res/xml/*_paths.xml`: a
//! `<paths>` root with one child per root (`<files-path>`, `<cache-path>`,
//! `<external-path>`, ...), each carrying a `name` (the URI segment) and a
//! `path` (the filesystem directory it exposes). This module reads that file,
//! validates it, and turns a root name plus a relative path into the matching
//! `content://` URI. Paths are plain strings; nothing here touches the
//! filesystem.
//!
//! This module is std-only and self-contained so it can be compiled and tested
//! on its own (`rustc --test src/fileprovider.rs`).

use std::collections::BTreeMap;

/// One declared root: the tag `kind`, its URI `name`, and the `path` it serves.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PathMapping {
    pub kind: String,
    pub name: String,
    pub path: String,
}

/// The child tags Android accepts inside `<paths>`.
const PATH_TAGS: [&str; 6] = [
    "files-path",
    "cache-path",
    "external-path",
    "external-files-path",
    "external-cache-path",
    "external-media-path",
];

/// Read every declared mapping, sorted by name.
///
/// Parsing is tolerant: malformed structure is ignored rather than rejected,
/// because the IDE also shows half-written XML. Use [`validate`] when the
/// document must be correct.
pub fn parse(xml: &str) -> Vec<PathMapping> {
    let mut mappings = Vec::new();
    let mut depth: usize = 0;
    for token in tokenize(xml) {
        match token {
            Token::Open {
                name,
                attrs,
                self_closing,
            } => {
                let tag = local(&name);
                // Only direct children of the root are mappings; a nested
                // look-alike tag inside one of them is not a new root.
                if depth == 1 && is_path_tag(tag) {
                    mappings.push(PathMapping {
                        kind: tag.to_string(),
                        name: attr(&attrs, "name").unwrap_or("").trim().to_string(),
                        path: attr(&attrs, "path").unwrap_or("").trim().to_string(),
                    });
                }
                if !self_closing {
                    depth += 1;
                }
            }
            Token::Close { .. } => depth = depth.saturating_sub(1),
        }
    }
    // Sorted by name so menus and summaries do not depend on file order.
    mappings.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.kind.cmp(&b.kind)));
    mappings
}

/// Check that `xml` is a well-formed paths document.
///
/// The root must be `<paths>`, children must be known root tags, every name
/// must be non-empty, and no path may climb out with a `..` segment.
pub fn validate(xml: &str) -> Result<(), String> {
    let tokens = tokenize(xml);
    if tokens.is_empty() {
        return Err("empty paths document".to_string());
    }
    let mut stack: Vec<String> = Vec::new();
    let mut seen_root = false;
    for token in tokens {
        match token {
            Token::Open {
                name,
                attrs,
                self_closing,
            } => {
                let tag = local(&name).to_string();
                if stack.is_empty() {
                    if seen_root {
                        return Err("multiple root elements".to_string());
                    }
                    if tag != "paths" {
                        return Err(format!("root element must be <paths>, found <{tag}>"));
                    }
                    seen_root = true;
                } else if stack.len() == 1 {
                    if !is_path_tag(&tag) {
                        return Err(format!("unknown paths tag <{tag}>"));
                    }
                    validate_mapping(&tag, &attrs)?;
                } else {
                    return Err(format!("unexpected nested tag <{tag}>"));
                }
                if !self_closing {
                    stack.push(tag);
                }
            }
            Token::Close { name } => {
                let tag = local(&name).to_string();
                match stack.pop() {
                    Some(open) if open == tag => {}
                    Some(open) => {
                        return Err(format!("closing </{tag}> does not match <{open}>"));
                    }
                    None => return Err(format!("unexpected closing tag </{tag}>")),
                }
            }
        }
    }
    if !seen_root {
        return Err("missing <paths> root".to_string());
    }
    if let Some(open) = stack.last() {
        return Err(format!("unclosed tag <{open}>"));
    }
    Ok(())
}

/// The distinct root tag kinds in `xml`, sorted.
pub fn roots(xml: &str) -> Vec<String> {
    let mut kinds: Vec<String> = parse(xml).into_iter().map(|mapping| mapping.kind).collect();
    kinds.sort();
    kinds.dedup();
    kinds
}

/// The `content://` URI for a declared root `name` plus `relative`.
///
/// Returns `None` when the provider does not declare that root, since Android
/// would reject the URI anyway. Slashes are normalized to `/` and empty or `.`
/// segments are dropped.
pub fn resolve(xml: &str, authority: &str, name: &str, relative: &str) -> Option<String> {
    let mapping = parse(xml)
        .into_iter()
        .find(|mapping| mapping.name == name)?;
    let authority = authority.trim().trim_matches('/');
    let relative = normalize_relative(relative);
    let mut uri = format!("content://{authority}/{}", mapping.name);
    if !relative.is_empty() {
        uri.push('/');
        uri.push_str(&relative);
    }
    Some(uri)
}

/// One-line overview such as `3 mapping(s): 1 cache-path, 2 files-path`.
pub fn summary(xml: &str) -> String {
    let mappings = parse(xml);
    if mappings.is_empty() {
        return "0 mapping(s)".to_string();
    }
    // BTreeMap keeps the kind list alphabetical instead of file order.
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for mapping in &mappings {
        *counts.entry(mapping.kind.as_str()).or_insert(0) += 1;
    }
    let detail = counts
        .iter()
        .map(|(kind, count)| format!("{count} {kind}"))
        .collect::<Vec<_>>()
        .join(", ");
    format!("{} mapping(s): {detail}", mappings.len())
}

/// Reject a root that would be unusable or escape the shared directory.
fn validate_mapping(tag: &str, attrs: &[(String, String)]) -> Result<(), String> {
    let name = attr(attrs, "name").unwrap_or("");
    if name.trim().is_empty() {
        return Err(format!("<{tag}> needs a non-empty name"));
    }
    if let Some(path) = attr(attrs, "path") {
        if has_parent_segment(path) {
            return Err(format!("<{tag}> path must not contain '..': {path}"));
        }
    }
    Ok(())
}

/// Whether any `/` or `\` separated segment of `path` is exactly `..`.
fn has_parent_segment(path: &str) -> bool {
    path.split(['/', '\\']).any(|segment| segment == "..")
}

/// Forward-slash `relative` with duplicate, `.` and empty segments removed.
fn normalize_relative(relative: &str) -> String {
    relative
        .replace('\\', "/")
        .split('/')
        .filter(|segment| !segment.is_empty() && *segment != ".")
        .collect::<Vec<_>>()
        .join("/")
}

fn is_path_tag(tag: &str) -> bool {
    PATH_TAGS.contains(&tag)
}

/// Attribute lookup by full or local name, so `android:name` also works.
fn attr<'a>(attrs: &'a [(String, String)], name: &str) -> Option<&'a str> {
    attrs
        .iter()
        .find(|(key, _)| key == name || local(key) == name)
        .map(|(_, value)| value.as_str())
}

/// Drop an XML namespace prefix (`android:name` -> `name`).
fn local(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

/// One start or end tag from the document.
#[derive(Debug, PartialEq, Eq)]
enum Token {
    Open {
        name: String,
        attrs: Vec<(String, String)>,
        self_closing: bool,
    },
    Close {
        name: String,
    },
}

/// Find `needle` at or after `start` and return the offset just past it.
fn skip_past(bytes: &[u8], start: usize, needle: &[u8]) -> usize {
    let mut index = start;
    while index + needle.len() <= bytes.len() {
        if &bytes[index..index + needle.len()] == needle {
            return index + needle.len();
        }
        index += 1;
    }
    bytes.len()
}

/// Split XML into start/end tags. Text, comments, declarations and CDATA are
/// skipped; quoted attribute values may contain `>` without ending the tag.
fn tokenize(xml: &str) -> Vec<Token> {
    let bytes = xml.as_bytes();
    let mut tokens = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] != b'<' {
            index += 1;
            continue;
        }
        if xml[index..].starts_with("<!--") {
            index = skip_past(bytes, index + 4, b"-->");
            continue;
        }
        if xml[index..].starts_with("<![CDATA[") {
            index = skip_past(bytes, index + 9, b"]]>");
            continue;
        }
        if xml[index..].starts_with("<?") {
            index = skip_past(bytes, index + 2, b"?>");
            continue;
        }
        if xml[index..].starts_with("<!") {
            index = skip_past(bytes, index + 2, b">");
            continue;
        }
        if xml[index..].starts_with("</") {
            let mut cursor = index + 2;
            while cursor < bytes.len()
                && !bytes[cursor].is_ascii_whitespace()
                && bytes[cursor] != b'>'
            {
                cursor += 1;
            }
            let name = xml[index + 2..cursor].to_string();
            while cursor < bytes.len() && bytes[cursor] != b'>' {
                cursor += 1;
            }
            if cursor < bytes.len() {
                cursor += 1;
            }
            tokens.push(Token::Close { name });
            index = cursor;
            continue;
        }

        // Start tag: the name runs to whitespace, `>` or `/`.
        let mut cursor = index + 1;
        while cursor < bytes.len()
            && !bytes[cursor].is_ascii_whitespace()
            && bytes[cursor] != b'>'
            && bytes[cursor] != b'/'
        {
            cursor += 1;
        }
        let name = xml[index + 1..cursor].to_string();
        let mut attrs = Vec::new();
        let mut self_closing = false;
        loop {
            while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
                cursor += 1;
            }
            if cursor >= bytes.len() {
                break;
            }
            if bytes[cursor] == b'>' {
                cursor += 1;
                break;
            }
            if bytes[cursor] == b'/' {
                // `/>` closes the tag.
                self_closing = true;
                cursor += 1;
                if cursor < bytes.len() && bytes[cursor] == b'>' {
                    cursor += 1;
                }
                break;
            }
            let key_start = cursor;
            while cursor < bytes.len()
                && !bytes[cursor].is_ascii_whitespace()
                && bytes[cursor] != b'='
                && bytes[cursor] != b'>'
                && bytes[cursor] != b'/'
            {
                cursor += 1;
            }
            let key = xml[key_start..cursor].to_string();
            while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
                cursor += 1;
            }
            if cursor < bytes.len() && bytes[cursor] == b'=' {
                cursor += 1;
                while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
                    cursor += 1;
                }
                if cursor < bytes.len() && (bytes[cursor] == b'"' || bytes[cursor] == b'\'') {
                    let quote = bytes[cursor];
                    cursor += 1;
                    let value_start = cursor;
                    while cursor < bytes.len() && bytes[cursor] != quote {
                        cursor += 1;
                    }
                    attrs.push((key, xml[value_start..cursor].to_string()));
                    if cursor < bytes.len() {
                        cursor += 1;
                    }
                }
            }
        }
        tokens.push(Token::Open {
            name,
            attrs,
            self_closing,
        });
        index = cursor;
    }
    tokens
}

#[cfg(test)]
mod tests {
    use super::*;

    const PATHS: &str = r#"<paths>
        <files-path name="files" path="."/>
        <cache-path name="cache" path="cache/"/>
    </paths>"#;

    #[test]
    fn parse_two_sorted() {
        assert_eq!(
            parse(PATHS),
            vec![
                PathMapping {
                    kind: "cache-path".to_string(),
                    name: "cache".to_string(),
                    path: "cache/".to_string(),
                },
                PathMapping {
                    kind: "files-path".to_string(),
                    name: "files".to_string(),
                    path: ".".to_string(),
                },
            ]
        );
    }

    #[test]
    fn parse_empty() {
        assert!(parse("").is_empty());
        assert!(parse("<paths/>").is_empty());
    }

    #[test]
    fn validate_ok() {
        assert_eq!(validate(PATHS), Ok(()));
        assert_eq!(
            validate(
                r#"<paths><external-path name="ext" path="Download/"/>
                   <external-media-path name="media" path="media/"/></paths>"#
            ),
            Ok(())
        );
    }

    #[test]
    fn validate_unknown_tag_is_err() {
        assert!(validate(r#"<paths><root-path name="root" path="/"/></paths>"#).is_err());
    }

    #[test]
    fn validate_dotdot_is_err() {
        assert!(validate(r#"<paths><files-path name="files" path="../escape"/></paths>"#).is_err());
        assert!(validate(r#"<paths><files-path name="files" path="a\..\b"/></paths>"#).is_err());
    }

    #[test]
    fn validate_empty_name_is_err() {
        assert!(validate(r#"<paths><files-path name="" path="."/></paths>"#).is_err());
        assert!(validate(r#"<paths><files-path path="."/></paths>"#).is_err());
    }

    #[test]
    fn roots_unique_sorted() {
        let xml = r#"<paths>
            <files-path name="a" path="."/>
            <files-path name="b" path="b/"/>
            <cache-path name="c" path="c/"/>
        </paths>"#;
        assert_eq!(
            roots(xml),
            vec!["cache-path".to_string(), "files-path".to_string()]
        );
    }

    #[test]
    fn resolve_found_and_missing() {
        assert_eq!(
            resolve(
                PATHS,
                "com.example.app.fileprovider",
                "files",
                r"images\photo.jpg"
            ),
            Some("content://com.example.app.fileprovider/files/images/photo.jpg".to_string())
        );
        assert_eq!(
            resolve(PATHS, "com.example.app.fileprovider", "missing", "x"),
            None
        );
    }

    #[test]
    fn summary_counts_by_kind() {
        let xml = r#"<paths>
            <files-path name="files" path="."/>
            <files-path name="images" path="images/"/>
            <cache-path name="cache" path="cache/"/>
        </paths>"#;
        assert_eq!(summary(xml), "3 mapping(s): 1 cache-path, 2 files-path");
        assert_eq!(summary(""), "0 mapping(s)");
    }

    #[test]
    fn empty_xml_is_err() {
        assert!(validate("").is_err());
        assert!(validate("<?xml version=\"1.0\"?>").is_err());
        assert!(validate("<not-paths/>").is_err());
    }
}
