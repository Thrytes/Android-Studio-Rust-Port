//! AndroidManifest.xml editing for the Settings Editor.
//!
//! The manifest is edited at text level: the document is scanned for start
//! tags, then an edit splices only the affected attribute value (or inserts one
//! attribute / element). Everything else - comments, namespaces, attribute
//! order, quote style and line endings - is preserved byte for byte.
//!
//! Self-contained on purpose: std only, no crate references and no external
//! crates, so this module compiles and verifies on its own.

/// The component elements that can carry `android:exported`.
const COMPONENT_KINDS: [&str; 5] = [
    "activity",
    "activity-alias",
    "service",
    "receiver",
    "provider",
];

/// One manifest component (activity, service, receiver, provider or alias).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Component {
    /// The element name, e.g. `activity`.
    pub kind: String,
    /// The `android:name` value.
    pub name: String,
    /// The `android:exported` value when it is a valid boolean.
    pub exported: Option<bool>,
}

/// The parts of a manifest the Settings Editor shows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ManifestModel {
    /// The `package` attribute of `<manifest>`, when present.
    pub package: Option<String>,
    /// Every `uses-permission` name, in document order.
    pub permissions: Vec<String>,
    /// Every `uses-feature` name, in document order.
    pub uses_features: Vec<String>,
    /// Activities, services, receivers, providers and aliases.
    pub components: Vec<Component>,
}

/// Parse the parts of a manifest the Settings Editor shows.
///
/// Attributes may appear in any order, values may use single or double
/// quotes, and both self-closing and paired elements are accepted. Elements
/// without the attribute they need (a `uses-feature` without a name, a
/// component without `android:name`) are skipped instead of aborting.
///
/// The only hard error is a document with no `<manifest>` start tag.
pub fn parse(xml: &str) -> Result<ManifestModel, String> {
    let tags = scan(xml);
    let manifest = manifest_tag(&tags).ok_or_else(|| "no <manifest> root".to_string())?;

    let mut model = ManifestModel {
        package: manifest.attr("package").map(|attr| attr.value.clone()),
        ..ManifestModel::default()
    };

    for tag in &tags {
        match tag.name.as_str() {
            "uses-permission" => {
                if let Some(attr) = tag.attr("android:name") {
                    model.permissions.push(attr.value.clone());
                }
            }
            "uses-feature" => {
                if let Some(attr) = tag.attr("android:name") {
                    model.uses_features.push(attr.value.clone());
                }
            }
            kind if COMPONENT_KINDS.contains(&kind) => {
                if let Some(attr) = tag.attr("android:name") {
                    model.components.push(Component {
                        kind: tag.name.clone(),
                        name: attr.value.clone(),
                        exported: tag
                            .attr("android:exported")
                            .and_then(|attr| parse_bool(&attr.value)),
                    });
                }
            }
            _ => {}
        }
    }

    Ok(model)
}

/// Set `android:exported` on the component whose `android:name` is exactly
/// `component`.
///
/// An existing attribute keeps its position, spacing and quote style; only the
/// value text changes. A missing attribute is inserted before the end of the
/// opening tag. Every other byte of `xml` is returned unchanged.
pub fn set_exported(xml: &str, component: &str, exported: bool) -> Result<String, String> {
    let tags = scan(xml);
    let tag = tags
        .iter()
        .find(|tag| {
            well_formed(xml, tag)
                && COMPONENT_KINDS.contains(&tag.name.as_str())
                && tag
                    .attr("android:name")
                    .map(|attr| attr.value == component)
                    .unwrap_or(false)
        })
        .ok_or_else(|| format!("component not found: {component}"))?;

    let value = if exported { "true" } else { "false" };

    if let Some(attr) = tag.attr("android:exported") {
        if attr.has_value {
            return Ok(splice(xml, attr.value_start, attr.value_end, value));
        }
        let replacement = format!("android:exported=\"{value}\"");
        return Ok(splice(xml, attr.start, attr.end, &replacement));
    }

    let replacement = format!(" android:exported=\"{value}\"");
    let position = insert_position(xml, tag);
    Ok(splice(xml, position, position, &replacement))
}

/// Add a `uses-permission` element for `permission`.
///
/// The element goes after the last existing `uses-permission` (or right after
/// the `<manifest>` start tag when there is none). Declaring the same
/// permission twice is refused. Every other byte of `xml` is returned
/// unchanged, including the line ending style.
pub fn add_permission(xml: &str, permission: &str) -> Result<String, String> {
    let tags = scan(xml);
    let manifest = manifest_tag(&tags).ok_or_else(|| "no <manifest> root".to_string())?;

    let already_declared = tags.iter().any(|tag| {
        tag.name == "uses-permission"
            && tag
                .attr("android:name")
                .map(|attr| attr.value == permission)
                .unwrap_or(false)
    });
    if already_declared {
        return Err(format!("permission already declared: {permission}"));
    }

    let newline = if xml.contains("\r\n") { "\r\n" } else { "\n" };
    let element = format!(
        "<uses-permission android:name=\"{}\"/>",
        escape_attr(permission)
    );
    let anchor = tags
        .iter()
        .filter(|tag| tag.name == "uses-permission" && well_formed(xml, tag))
        .next_back()
        .unwrap_or(manifest);

    let insertion = format!("{newline}    {element}");
    Ok(splice(xml, anchor.end, anchor.end, &insertion))
}

/// One attribute inside a start tag.
#[derive(Debug, Clone)]
struct Attr {
    name: String,
    value: String,
    /// Byte offset of the attribute name.
    start: usize,
    /// Whether the attribute has an `=` and a value.
    has_value: bool,
    /// Byte range of the value text (inside the quotes when quoted).
    value_start: usize,
    value_end: usize,
    /// Byte offset just after the attribute.
    end: usize,
}

/// One start tag found in the document.
#[derive(Debug, Clone)]
struct Tag {
    name: String,
    /// Byte offset of the `<`.
    start: usize,
    /// Byte offset just after the closing `>`.
    end: usize,
    attrs: Vec<Attr>,
}

impl Tag {
    fn attr(&self, name: &str) -> Option<&Attr> {
        self.attrs.iter().find(|attr| attr.name == name)
    }
}

/// The first `<manifest>` start tag, if any.
fn manifest_tag(tags: &[Tag]) -> Option<&Tag> {
    tags.iter().find(|tag| tag.name == "manifest")
}

/// Whether the scanner reached the tag's closing `>`.
fn well_formed(xml: &str, tag: &Tag) -> bool {
    tag.end > tag.start && tag.end <= xml.len() && xml.as_bytes()[tag.end - 1] == b'>'
}

/// Byte offset where a new attribute should go: after the last real content of
/// the opening tag, keeping any trailing whitespace before `>` or `/>`.
fn insert_position(xml: &str, tag: &Tag) -> usize {
    let bytes = xml.as_bytes();
    let mut position = tag.end - 1; // at `>`
    if position > tag.start && bytes[position - 1] == b'/' {
        position -= 1;
    }
    while position > tag.start && bytes[position - 1].is_ascii_whitespace() {
        position -= 1;
    }
    position
}

/// Replace `xml[start..end]` with `replacement`, keeping everything else.
fn splice(xml: &str, start: usize, end: usize, replacement: &str) -> String {
    let mut out = String::with_capacity(xml.len() + replacement.len());
    out.push_str(&xml[..start]);
    out.push_str(replacement);
    out.push_str(&xml[end..]);
    out
}

/// Parse an `android:exported` value. Anything but true/false is unknown.
fn parse_bool(value: &str) -> Option<bool> {
    let value = value.trim();
    if value.eq_ignore_ascii_case("true") {
        Some(true)
    } else if value.eq_ignore_ascii_case("false") {
        Some(false)
    } else {
        None
    }
}

/// Escape a value so it can sit inside a double-quoted XML attribute.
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

/// Every start tag in document order.
///
/// Comments, CDATA, declarations, processing instructions and closing tags are
/// skipped; quoted attribute values may contain `>` or `/` without ending the
/// tag. Byte offsets are used throughout so edits can splice the original text
/// exactly.
fn scan(xml: &str) -> Vec<Tag> {
    let bytes = xml.as_bytes();
    let mut tags = Vec::new();
    let mut index = 0;

    while index < bytes.len() {
        if bytes[index] != b'<' {
            index += 1;
            continue;
        }

        let rest = &xml[index..];
        if rest.starts_with("<!--") {
            index = match rest.find("-->") {
                Some(offset) => index + offset + 3,
                None => bytes.len(),
            };
            continue;
        }
        if rest.starts_with("<![CDATA[") {
            index = match rest.find("]]>") {
                Some(offset) => index + offset + 3,
                None => bytes.len(),
            };
            continue;
        }
        if rest.starts_with("<!") || rest.starts_with("<?") || rest.starts_with("</") {
            index = match rest.find('>') {
                Some(offset) => index + offset + 1,
                None => bytes.len(),
            };
            continue;
        }

        let tag_start = index;
        let mut cursor = index + 1;
        while cursor < bytes.len()
            && !bytes[cursor].is_ascii_whitespace()
            && bytes[cursor] != b'>'
            && bytes[cursor] != b'/'
        {
            cursor += 1;
        }
        let name = xml[index + 1..cursor].to_string();
        if name.is_empty() {
            index += 1;
            continue;
        }

        let mut attrs = Vec::new();
        loop {
            while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
                cursor += 1;
            }
            if cursor >= bytes.len() {
                break;
            }
            match bytes[cursor] {
                b'>' => {
                    cursor += 1;
                    break;
                }
                b'/' => {
                    while cursor < bytes.len() && bytes[cursor] != b'>' {
                        cursor += 1;
                    }
                    if cursor < bytes.len() {
                        cursor += 1;
                    }
                    break;
                }
                _ => {}
            }

            let attr_start = cursor;
            while cursor < bytes.len()
                && !bytes[cursor].is_ascii_whitespace()
                && bytes[cursor] != b'='
                && bytes[cursor] != b'>'
                && bytes[cursor] != b'/'
            {
                cursor += 1;
            }
            let attr_name = xml[attr_start..cursor].to_string();

            // An `=` may follow after whitespace.
            let mut lookahead = cursor;
            while lookahead < bytes.len() && bytes[lookahead].is_ascii_whitespace() {
                lookahead += 1;
            }

            let mut has_value = false;
            let mut value = String::new();
            let mut value_start = cursor;
            let mut value_end = cursor;
            if lookahead < bytes.len() && bytes[lookahead] == b'=' {
                has_value = true;
                cursor = lookahead + 1;
                while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
                    cursor += 1;
                }
                if cursor < bytes.len() && (bytes[cursor] == b'"' || bytes[cursor] == b'\'') {
                    let quote = bytes[cursor];
                    cursor += 1;
                    value_start = cursor;
                    while cursor < bytes.len() && bytes[cursor] != quote {
                        cursor += 1;
                    }
                    value_end = cursor;
                    value = xml[value_start..value_end].to_string();
                    if cursor < bytes.len() {
                        cursor += 1;
                    }
                } else {
                    value_start = cursor;
                    while cursor < bytes.len()
                        && !bytes[cursor].is_ascii_whitespace()
                        && bytes[cursor] != b'>'
                        && bytes[cursor] != b'/'
                    {
                        cursor += 1;
                    }
                    value_end = cursor;
                    value = xml[value_start..value_end].to_string();
                }
            }

            if attr_name.is_empty() {
                // Stray character: step over it instead of looping forever.
                cursor = cursor.max(attr_start + 1);
                continue;
            }
            attrs.push(Attr {
                name: attr_name,
                value,
                start: attr_start,
                has_value,
                value_start,
                value_end,
                end: cursor,
            });
        }

        tags.push(Tag {
            name,
            start: tag_start,
            end: cursor,
            attrs,
        });
        index = cursor.max(tag_start + 1);
    }

    tags
}

#[cfg(test)]
mod tests {
    use super::*;

    const MANIFEST: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<manifest xmlns:android="http://schemas.android.com/apk/res/android"
    package="com.example.demo">

    <uses-permission android:name="android.permission.INTERNET" />
    <uses-permission android:name="android.permission.CAMERA"/>
    <uses-feature android:name="android.hardware.camera" android:required="false" />
    <uses-feature android:glEsVersion="0x00020000" />

    <application
        android:label="Demo">
        <!-- A comment that mentions <activity android:name=".Ghost" /> -->
        <activity android:name=".MainActivity" android:exported="true" android:theme="@style/App">
            <intent-filter>
                <action android:name="android.intent.action.MAIN" />
            </intent-filter>
        </activity>
        <activity
            android:exported='false'
            android:label="Settings"
            android:name='.SettingsActivity' />
        <service android:name=".SyncService" />
        <receiver android:name=".BootReceiver" android:exported="false"/>
        <provider
            android:authorities="com.example.demo.files"
            android:name=".FileProvider"
            android:exported="true" />
    </application>
</manifest>
"#;

    #[test]
    fn parses_a_realistic_manifest() {
        let model = parse(MANIFEST).expect("manifest parses");

        assert_eq!(model.package.as_deref(), Some("com.example.demo"));
        assert_eq!(
            model.permissions,
            vec!["android.permission.INTERNET", "android.permission.CAMERA"]
        );
        // The glEsVersion-only uses-feature has no name, so it is skipped.
        assert_eq!(model.uses_features, vec!["android.hardware.camera"]);

        assert_eq!(model.components.len(), 5);
        assert_eq!(
            model.components[0],
            Component {
                kind: "activity".into(),
                name: ".MainActivity".into(),
                exported: Some(true),
            }
        );
        // Attribute order and quote style do not matter.
        assert_eq!(
            model.components[1],
            Component {
                kind: "activity".into(),
                name: ".SettingsActivity".into(),
                exported: Some(false),
            }
        );
        assert_eq!(
            model.components[2],
            Component {
                kind: "service".into(),
                name: ".SyncService".into(),
                exported: None,
            }
        );
        assert_eq!(model.components[3].kind, "receiver");
        assert_eq!(model.components[3].exported, Some(false));
        assert_eq!(model.components[4].kind, "provider");
        assert_eq!(model.components[4].name, ".FileProvider");
    }

    #[test]
    fn parses_a_minimal_manifest() {
        let model = parse("<manifest />").expect("empty manifest is valid");
        assert!(model.package.is_none());
        assert!(model.permissions.is_empty());
        assert!(model.uses_features.is_empty());
        assert!(model.components.is_empty());
    }

    #[test]
    fn rejects_a_document_without_manifest_root() {
        assert!(parse("<application />").is_err());
        assert!(parse("").is_err());
        assert!(parse("<?xml version=\"1.0\"?>\n<resources />").is_err());
    }

    #[test]
    fn set_exported_replaces_an_existing_value() {
        let xml =
            "<manifest>\n    <activity android:name=\".Main\" android:exported=\"false\" />\n</manifest>\n";
        let out = set_exported(xml, ".Main", true).expect("component exists");
        assert_eq!(
            out,
            "<manifest>\n    <activity android:name=\".Main\" android:exported=\"true\" />\n</manifest>\n"
        );
    }

    #[test]
    fn set_exported_keeps_the_original_quote_style() {
        let xml = "<manifest><activity android:name='.Main' android:exported='false'/></manifest>";
        let out = set_exported(xml, ".Main", true).expect("component exists");
        assert_eq!(
            out,
            "<manifest><activity android:name='.Main' android:exported='true'/></manifest>"
        );
    }

    #[test]
    fn set_exported_inserts_a_missing_attribute() {
        let xml = "<manifest>\n    <activity android:name=\".Main\">\n        <intent-filter />\n    </activity>\n</manifest>\n";
        let out = set_exported(xml, ".Main", true).expect("component exists");
        assert_eq!(
            out,
            "<manifest>\n    <activity android:name=\".Main\" android:exported=\"true\">\n        <intent-filter />\n    </activity>\n</manifest>\n"
        );
    }

    #[test]
    fn set_exported_inserts_in_a_self_closing_tag() {
        let xml = "<manifest><service android:name=\".S\" /></manifest>";
        let out = set_exported(xml, ".S", false).expect("component exists");
        assert_eq!(
            out,
            "<manifest><service android:name=\".S\" android:exported=\"false\" /></manifest>"
        );
    }

    #[test]
    fn set_exported_matches_the_exact_component_name() {
        let xml = "<manifest>\n    <activity android:name=\".Main\" android:exported=\"false\" />\n    <activity android:name=\".Main2\" android:exported=\"false\" />\n</manifest>";
        let out = set_exported(xml, ".Main", true).expect("component exists");
        assert!(out.contains("<activity android:name=\".Main\" android:exported=\"true\" />"));
        assert!(out.contains("<activity android:name=\".Main2\" android:exported=\"false\" />"));
    }

    #[test]
    fn set_exported_errors_when_the_component_is_missing() {
        let xml = "<manifest><activity android:name=\".Main\" /></manifest>";
        let error = set_exported(xml, ".Other", true).unwrap_err();
        assert!(error.contains(".Other"));
    }

    #[test]
    fn set_exported_preserves_crlf_line_endings() {
        let xml = "<manifest>\r\n    <activity android:name=\".Main\" android:exported=\"false\" />\r\n</manifest>\r\n";
        let out = set_exported(xml, ".Main", true).expect("component exists");
        assert_eq!(
            out,
            "<manifest>\r\n    <activity android:name=\".Main\" android:exported=\"true\" />\r\n</manifest>\r\n"
        );
        assert!(!out.replace("\r\n", "").contains('\n'));
    }

    #[test]
    fn add_permission_inserts_after_the_last_permission() {
        let xml = "<manifest xmlns:android=\"http://schemas.android.com/apk/res/android\">\n    <uses-permission android:name=\"android.permission.INTERNET\" />\n    <application />\n</manifest>\n";
        let out = add_permission(xml, "android.permission.CAMERA").expect("new permission");
        assert_eq!(
            out,
            "<manifest xmlns:android=\"http://schemas.android.com/apk/res/android\">\n    <uses-permission android:name=\"android.permission.INTERNET\" />\n    <uses-permission android:name=\"android.permission.CAMERA\"/>\n    <application />\n</manifest>\n"
        );
    }

    #[test]
    fn add_permission_inserts_after_manifest_when_none_exist() {
        let xml = "<manifest package=\"com.example\">\n    <application />\n</manifest>\n";
        let out = add_permission(xml, "android.permission.INTERNET").expect("new permission");
        assert_eq!(
            out,
            "<manifest package=\"com.example\">\n    <uses-permission android:name=\"android.permission.INTERNET\"/>\n    <application />\n</manifest>\n"
        );
    }

    #[test]
    fn add_permission_refuses_duplicates() {
        let xml = "<manifest>\n    <uses-permission android:name=\"android.permission.CAMERA\" />\n</manifest>";
        let error = add_permission(xml, "android.permission.CAMERA").unwrap_err();
        assert!(error.contains("android.permission.CAMERA"));
        assert!(error.to_lowercase().contains("already"));
    }

    #[test]
    fn add_permission_preserves_crlf_line_endings() {
        let xml = "<manifest>\r\n    <uses-permission android:name=\"android.permission.INTERNET\" />\r\n</manifest>\r\n";
        let out = add_permission(xml, "android.permission.CAMERA").expect("new permission");
        assert!(out.contains(
            "\r\n    <uses-permission android:name=\"android.permission.CAMERA\"/>"
        ));
        assert!(!out.replace("\r\n", "").contains('\n'));
    }

    #[test]
    fn add_permission_requires_a_manifest_root() {
        assert!(add_permission("<application />", "android.permission.CAMERA").is_err());
    }
}
