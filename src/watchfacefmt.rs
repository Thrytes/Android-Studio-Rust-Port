//! Watch Face Format resource validation.
//!
//! A watch face package is a small pile of XML - the `watch_face_info.xml`
//! metadata file and one or more scene files - plus the drawables and raw
//! resources those files reference. This module checks the two things that
//! break a package before it reaches a watch: the XML roots are the elements
//! the runtime expects, and every `resource="@drawable/..."` / `"@raw/..."`
//! reference has a matching packaged file.
//!
//! It is a scanner, not an XML parser: watch face XML is small, and a strict
//! parser would reject the deliberately broken packages this module exists to
//! explain. Everything is std only and free of crate references, so the file
//! compiles on its own with `rustc --edition 2021 --test src/watchfacefmt.rs`.

/// Package-relative name of the watch face metadata file.
const INFO_FILE: &str = "watch_face_info.xml";

/// Root element the metadata file must declare.
const INFO_ROOT: &str = "WatchFace";

/// Root element a scene file must declare.
const SCENE_ROOT: &str = "Scene";

/// Message for an XML file whose root element is not the expected one.
const MISSING_ROOT: &str = "missing root element";

/// Message for a resource reference with no packaged file behind it.
const MISSING_RESOURCE: &str = "missing packaged resource";

/// Elements a usable watch face scene is built from.
static REQUIRED_ELEMENTS: &[&str] = &[SCENE_ROOT, "Group", "PartImage", "PartText"];

/// One problem found while validating a package.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResourceIssue {
    /// Package path of the file the problem was found in.
    pub file: String,
    /// Offending element: the missing root name or the unresolved reference.
    pub element: String,
    /// Human-readable explanation.
    pub message: String,
}

/// Validate a watch face package.
///
/// `package_files` is every packaged file as `(path, contents)`; non-XML files
/// only need to be present, their contents are ignored. Issues are sorted by
/// file and then element so the same package always reports the same order.
pub fn validate(package_files: &[(String, &str)]) -> Vec<ResourceIssue> {
    let declared = declared_resources(package_files);
    let mut issues = Vec::new();

    for (path, xml) in package_files {
        let file = path.clone();
        if file_name(path) == INFO_FILE {
            check_root(&mut issues, &file, xml, INFO_ROOT);
        } else if is_scene(path, xml) {
            check_root(&mut issues, &file, xml, SCENE_ROOT);
        }

        // References are checked in every file: the metadata file can point
        // at a preview drawable just as a scene can.
        let mut reported: Vec<String> = Vec::new();
        for reference in resource_references(xml) {
            if reported.contains(&reference) {
                continue; // one issue per reference per file
            }
            reported.push(reference.clone());
            if !is_declared(&reference, &declared) {
                issues.push(ResourceIssue {
                    file: file.clone(),
                    element: reference,
                    message: MISSING_RESOURCE.to_string(),
                });
            }
        }
    }

    issues.sort_by(|left, right| {
        left.file
            .cmp(&right.file)
            .then_with(|| left.element.cmp(&right.element))
    });
    issues
}

/// First `@drawable/` or `@raw/` reference in `xml` that `packaged` cannot satisfy.
///
/// `packaged` accepts package paths (`res/drawable/foo.png`) and already
/// declared names (`drawable/foo`); both are normalised to `type/name`.
pub fn broken_reference(xml: &str, packaged: &[String]) -> Option<String> {
    let names: Vec<String> = packaged
        .iter()
        .filter_map(|entry| packaged_resource(entry))
        .collect();
    resource_references(xml)
        .into_iter()
        .find(|reference| !is_declared(reference, &names))
}

/// Resource names declared by files under `res/`, sorted and deduplicated.
///
/// `res/drawable/foo.png` becomes `drawable/foo`. Qualifier directories such
/// as `drawable-hdpi` collapse to their type, so the same resource is listed
/// once no matter how many densities package it.
pub fn declared_resources(files: &[(String, &str)]) -> Vec<String> {
    let mut names: Vec<String> = files
        .iter()
        .filter_map(|(path, _)| declared_resource(path))
        .collect();
    names.sort();
    names.dedup();
    names
}

/// Elements a scene is expected to use, in document order.
pub fn required_elements() -> &'static [&'static str] {
    REQUIRED_ELEMENTS
}

/// One-line summary of a validation run.
///
/// Example: `2 issue(s): 1 missing resource, 1 missing root`.
pub fn summary(issues: &[ResourceIssue]) -> String {
    let missing_resource = issues
        .iter()
        .filter(|issue| issue.message == MISSING_RESOURCE)
        .count();
    let missing_root = issues
        .iter()
        .filter(|issue| issue.message == MISSING_ROOT)
        .count();

    let mut parts = Vec::new();
    if missing_resource > 0 {
        parts.push(format!("{missing_resource} missing resource"));
    }
    if missing_root > 0 {
        parts.push(format!("{missing_root} missing root"));
    }
    if parts.is_empty() {
        return format!("{} issue(s)", issues.len());
    }
    format!("{} issue(s): {}", issues.len(), parts.join(", "))
}

/// Record an issue when `xml` does not have `expected` as its root element.
fn check_root(issues: &mut Vec<ResourceIssue>, file: &str, xml: &str, expected: &str) {
    if root_element(xml) == Some(expected) {
        return;
    }
    issues.push(ResourceIssue {
        file: file.to_string(),
        element: expected.to_string(),
        message: MISSING_ROOT.to_string(),
    });
}

/// Whether `reference` (`@drawable/x`) names one of `declared` (`drawable/x`).
fn is_declared(reference: &str, declared: &[String]) -> bool {
    let Some(name) = reference.strip_prefix('@') else {
        return false;
    };
    declared.iter().any(|resource| resource == name)
}

/// Last path component, for both `/` and `\` separated paths.
fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

/// Whether `path` names an XML file.
fn is_xml(path: &str) -> bool {
    file_name(path).to_ascii_lowercase().ends_with(".xml")
}

/// Whether `xml` is a scene file rather than arbitrary raw XML.
///
/// The metadata file is handled by name. Any other XML that declares a
/// `Scene` root, or mentions the scene element vocabulary, is treated as a
/// scene: a broken scene usually still contains its parts after the root is
/// wrong. Unrelated raw XML such as a hand-written data file stays untouched.
fn is_scene(path: &str, xml: &str) -> bool {
    if !is_xml(path) || file_name(path) == INFO_FILE {
        return false;
    }
    if root_element(xml) == Some(SCENE_ROOT) {
        return true;
    }
    required_elements().iter().any(|element| {
        let needle = format!("<{element}");
        xml.contains(needle.as_str())
    })
}

/// Root element name of `xml`, skipping declaration, comments and doctype.
fn root_element(xml: &str) -> Option<&str> {
    let mut rest = xml.trim_start_matches('\u{feff}');
    loop {
        rest = rest.trim_start();
        if rest.starts_with("<?") {
            rest = &rest[rest.find("?>")? + 2..];
        } else if rest.starts_with("<!--") {
            rest = &rest[rest.find("-->")? + 3..];
        } else if rest.starts_with("<!") {
            rest = skip_declaration(rest)?;
        } else {
            break;
        }
    }
    let tag = rest.strip_prefix('<')?;
    if matches!(tag.chars().next(), Some('/' | '!' | '?')) {
        return None;
    }
    let name = tag
        .split(|ch: char| ch.is_whitespace() || matches!(ch, '>' | '/'))
        .next()
        .unwrap_or("");
    (!name.is_empty()).then_some(name)
}

/// Text after a `<!...>` declaration, respecting a `[ ... ]` internal subset.
fn skip_declaration(text: &str) -> Option<&str> {
    let mut depth = 0usize;
    for (index, ch) in text.char_indices() {
        match ch {
            '[' => depth += 1,
            ']' => depth = depth.saturating_sub(1),
            '>' if depth == 0 => return Some(&text[index + 1..]),
            _ => {}
        }
    }
    None
}

/// Values of `resource` attributes that name a drawable or raw resource.
fn resource_references(xml: &str) -> Vec<String> {
    let xml = without_comments(xml);
    let mut references = Vec::new();
    let mut search = 0;
    while let Some(relative) = xml[search..].find("resource") {
        let start = search + relative;
        let after = start + "resource".len();
        search = after;
        // Only a whole attribute name counts: `myresource=` is a different
        // attribute and must not be read as a resource reference.
        if xml[..start].chars().next_back().is_some_and(is_name_char) {
            continue;
        }
        let Some(value) = attribute_value(&xml[after..]) else {
            continue;
        };
        if value.starts_with("@drawable/") || value.starts_with("@raw/") {
            references.push(value.to_string());
        }
    }
    references
}

/// Quoted value of `= "..."` (single or double quotes), if present.
fn attribute_value(text: &str) -> Option<&str> {
    let rest = text.trim_start().strip_prefix('=')?;
    let rest = rest.trim_start();
    let quote = rest.chars().next().filter(|ch| *ch == '"' || *ch == '\'')?;
    let rest = &rest[quote.len_utf8()..];
    let end = rest.find(quote)?;
    Some(&rest[..end])
}

/// Characters that can continue an XML attribute name.
fn is_name_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '.' | ':')
}

/// `xml` with comments removed, so commented-out markup is not validated.
fn without_comments(xml: &str) -> String {
    let mut out = String::with_capacity(xml.len());
    let mut rest = xml;
    while let Some(start) = rest.find("<!--") {
        out.push_str(&rest[..start]);
        let Some(end) = rest[start + 4..].find("-->") else {
            return out; // unterminated comment: drop the tail
        };
        rest = &rest[start + 4 + end + 3..];
    }
    out.push_str(rest);
    out
}

/// Declared resource for a packaged path, which must sit under `res/`.
fn declared_resource(path: &str) -> Option<String> {
    let path = path.replace('\\', "/");
    let relative = res_relative(&path)?;
    canonical_name(relative)
}

/// Resource name for a `packaged` entry, accepting a path or a declared name.
fn packaged_resource(entry: &str) -> Option<String> {
    let entry = entry.replace('\\', "/");
    let relative = res_relative(&entry).unwrap_or(&entry);
    canonical_name(relative)
}

/// Path relative to the resource root, when the path contains a `res` folder.
fn res_relative(path: &str) -> Option<&str> {
    if let Some(rest) = path.strip_prefix("res/") {
        return Some(rest);
    }
    // Resources normally live in `.../src/main/res`; match the folder by
    // component instead of a substring that `resources/` could also satisfy.
    path.split_once("/res/").map(|(_, rest)| rest)
}

/// `type/name` for a path relative to `res/`, without qualifier or extension.
fn canonical_name(relative: &str) -> Option<String> {
    let (directory, file) = relative.rsplit_once('/')?;
    let kind = directory.rsplit('/').next()?.split('-').next()?;
    if kind.is_empty() || file.is_empty() {
        return None;
    }
    // `.9.png` is a nine-patch suffix, not part of the resource name.
    let stem = if let Some(stem) = file.strip_suffix(".9.png") {
        stem
    } else {
        file.rsplit_once('.').map_or(file, |(stem, _)| stem)
    };
    if stem.is_empty() {
        return None;
    }
    Some(format!("{kind}/{stem}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file<'a>(path: &str, text: &'a str) -> (String, &'a str) {
        (path.to_string(), text)
    }

    fn issue(file: &str, element: &str, message: &str) -> ResourceIssue {
        ResourceIssue {
            file: file.to_string(),
            element: element.to_string(),
            message: message.to_string(),
        }
    }

    #[test]
    fn validate_accepts_a_complete_package() {
        let files = vec![
            file(
                "res/raw/watch_face_info.xml",
                r#"<WatchFace><Scene resource="@drawable/background"/></WatchFace>"#,
            ),
            file(
                "res/raw/watchface.xml",
                r#"<Scene><PartImage resource="@raw/hour_hand"/></Scene>"#,
            ),
            file("res/drawable/background.png", ""),
            file("res/raw/hour_hand.xml", "<clock_hands/>"),
        ];
        assert_eq!(validate(&files), Vec::new());
    }

    #[test]
    fn validate_reports_missing_drawable() {
        let files = vec![
            file("res/raw/watch_face_info.xml", "<WatchFace/>"),
            file(
                "res/raw/watchface.xml",
                r#"<Scene><PartImage resource="@drawable/missing"/></Scene>"#,
            ),
        ];
        assert_eq!(
            validate(&files),
            vec![issue(
                "res/raw/watchface.xml",
                "@drawable/missing",
                MISSING_RESOURCE
            )]
        );
    }

    #[test]
    fn validate_reports_missing_root() {
        let info = vec![file("res/raw/watch_face_info.xml", "<WatchFaceInfo/>")];
        assert_eq!(
            validate(&info),
            vec![issue(
                "res/raw/watch_face_info.xml",
                "WatchFace",
                MISSING_ROOT
            )]
        );

        let scene = vec![file(
            "res/raw/watchface.xml",
            r#"<Group><PartText text="12"/></Group>"#,
        )];
        assert_eq!(
            validate(&scene),
            vec![issue("res/raw/watchface.xml", "Scene", MISSING_ROOT)]
        );
    }

    #[test]
    fn validate_sorts_by_file_then_element() {
        let files = vec![
            file("res/raw/watch_face_info.xml", "<WatchFace/>"),
            file(
                "res/raw/watchface.xml",
                r#"<Scene><PartImage resource="@raw/z"/><PartImage resource="@drawable/a"/></Scene>"#,
            ),
        ];
        let issues = validate(&files);
        let elements: Vec<&str> = issues.iter().map(|issue| issue.element.as_str()).collect();
        assert_eq!(elements, vec!["@drawable/a", "@raw/z"]);
    }

    #[test]
    fn broken_reference_none_when_all_packaged() {
        let packaged = vec!["res/drawable/background.png".to_string()];
        assert_eq!(
            broken_reference(r#"<Scene resource="@drawable/background"/>"#, &packaged),
            None
        );
    }

    #[test]
    fn broken_reference_finds_first_unpackaged() {
        let packaged = vec!["res/drawable/background.png".to_string()];
        assert_eq!(
            broken_reference(
                r#"<Scene><PartImage resource="@drawable/missing"/><PartImage resource="@raw/other"/></Scene>"#,
                &packaged
            ),
            Some("@drawable/missing".to_string())
        );
    }

    #[test]
    fn broken_reference_accepts_declared_names() {
        let packaged = vec!["drawable/background".to_string()];
        assert_eq!(
            broken_reference(r#"<Scene resource="@drawable/background"/>"#, &packaged),
            None
        );
    }

    #[test]
    fn declared_resources_normalises_paths() {
        let files = vec![
            file("res/drawable/foo.png", ""),
            file("res/drawable-hdpi/foo.png", ""),
            file("res/raw/bar.xml", "<raw/>"),
            file("app/src/main/res/drawable/baz.webp", ""),
            file("AndroidManifest.xml", "<manifest/>"),
        ];
        assert_eq!(
            declared_resources(&files),
            vec!["drawable/baz", "drawable/foo", "raw/bar"]
        );
    }

    #[test]
    fn required_elements_lists_scene_vocabulary() {
        assert_eq!(
            required_elements(),
            &["Scene", "Group", "PartImage", "PartText"][..]
        );
    }

    #[test]
    fn summary_counts_categories() {
        let issues = vec![
            issue("a.xml", "@drawable/x", MISSING_RESOURCE),
            issue("b.xml", "Scene", MISSING_ROOT),
        ];
        assert_eq!(
            summary(&issues),
            "2 issue(s): 1 missing resource, 1 missing root"
        );
    }

    #[test]
    fn empty_package_has_no_issues() {
        assert!(validate(&[]).is_empty());
        assert!(declared_resources(&[]).is_empty());
        assert_eq!(broken_reference("", &[]), None);
        assert_eq!(summary(&[]), "0 issue(s)");
    }

    #[test]
    fn comments_and_single_quotes_are_handled() {
        let xml = r#"<Scene><!-- <PartImage resource="@drawable/gone"/> --><PartImage resource='@raw/ok'/></Scene>"#;
        assert_eq!(broken_reference(xml, &["res/raw/ok.xml".to_string()]), None);
    }

    #[test]
    fn root_element_skips_prolog() {
        let xml = "<?xml version=\"1.0\"?>\n<!-- scene -->\n<!DOCTYPE Scene>\n<Scene/>";
        assert_eq!(root_element(xml), Some("Scene"));
    }
}
