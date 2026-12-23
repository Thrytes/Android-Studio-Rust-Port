//! Project resource index behind the Resource Manager.
//!
//! Every `res/` directory under a project root is walked (generated build
//! directories are skipped), file resources are classified by their directory
//! prefix (`layout`, `drawable-hdpi`, `mipmap-anydpi-v26`, ...) and value
//! entries are parsed out of `values*` XML (`<string>`, `<color>`, `<dimen>`,
//! `<style>` and typed `<item>` elements). Three cheap analyses sit on top of
//! the index: unused resources, missing translations and duplicate
//! declarations.
//!
//! Standard library only. Unreadable files and directories are skipped, never
//! fatal.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ResourceKind {
    Layout,
    Drawable,
    Mipmap,
    String,
    Color,
    Dimen,
    Style,
    Raw,
    Other,
}

impl ResourceKind {
    /// Android resource type name (`layout`, `string`, ...); `other` for
    /// unclassified resources.
    pub fn as_str(self) -> &'static str {
        match self {
            ResourceKind::Layout => "layout",
            ResourceKind::Drawable => "drawable",
            ResourceKind::Mipmap => "mipmap",
            ResourceKind::String => "string",
            ResourceKind::Color => "color",
            ResourceKind::Dimen => "dimen",
            ResourceKind::Style => "style",
            ResourceKind::Raw => "raw",
            ResourceKind::Other => "other",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Resource {
    pub kind: ResourceKind,
    pub name: String,
    /// Configuration qualifiers from the directory suffix (`night`, `hdpi`,
    /// `anydpi-v26`, ...); empty for the default configuration.
    pub qualifiers: String,
    /// File that declares the resource (the XML file for value entries).
    pub path: PathBuf,
}

/// Index every resource declared under the `res/` directories of `root`.
///
/// `root` may be a project root, a module directory, or a `res` directory
/// itself. Results are sorted by kind, name, qualifiers and path.
pub fn scan(root: &Path) -> Vec<Resource> {
    let mut resources = Vec::new();
    let mut res_dirs = Vec::new();
    let root_is_res = root.file_name().and_then(|name| name.to_str()) == Some("res");
    if root_is_res && root.is_dir() {
        res_dirs.push(root.to_path_buf());
    } else {
        collect_res_dirs(root, &mut res_dirs, 0);
    }
    for res_dir in res_dirs {
        scan_res_dir(&res_dir, &mut resources);
    }
    resources.sort_by(|a, b| {
        (
            a.kind,
            a.name.as_str(),
            a.qualifiers.as_str(),
            a.path.as_path(),
        )
            .cmp(&(
                b.kind,
                b.name.as_str(),
                b.qualifiers.as_str(),
                b.path.as_path(),
            ))
    });
    resources
}

/// Resources referenced by no project text.
///
/// A resource counts as used when any text contains `@type/name` or
/// `R.type.name`, where `type` is the resource kind (for `Other`, the type
/// comes from the parent directory prefix, e.g. `xml`). Name matching respects
/// identifier boundaries: `@string/app` does not match `@string/app_name`.
pub fn unused(resources: &[Resource], project_texts: &[(PathBuf, String)]) -> Vec<Resource> {
    resources
        .iter()
        .filter(|resource| !is_referenced(resource, project_texts))
        .cloned()
        .collect()
}

/// String names declared in the base values that at least one other
/// `values-*` locale lacks.
///
/// `base_qualifier` is usually `""` for `values/`. Every distinct qualifier
/// among the indexed strings (other than the base) is treated as a locale; a
/// base name is reported once if any locale is missing it.
pub fn missing_translations(resources: &[Resource], base_qualifier: &str) -> Vec<String> {
    let mut base_names: BTreeSet<&str> = BTreeSet::new();
    let mut locale_names: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for resource in resources
        .iter()
        .filter(|resource| resource.kind == ResourceKind::String)
    {
        if resource.qualifiers == base_qualifier {
            base_names.insert(resource.name.as_str());
        } else {
            locale_names
                .entry(resource.qualifiers.as_str())
                .or_default()
                .insert(resource.name.as_str());
        }
    }
    if locale_names.is_empty() {
        return Vec::new();
    }
    base_names
        .into_iter()
        .filter(|name| locale_names.values().any(|names| !names.contains(name)))
        .map(str::to_string)
        .collect()
}

/// Declarations repeated with the same kind, name and qualifiers.
///
/// Each repeated key is reported once, as `type/name` (with `[qualifiers]`
/// appended when the configuration is not the default).
pub fn duplicates(resources: &[Resource]) -> Vec<String> {
    let mut counts: BTreeMap<(ResourceKind, &str, &str), usize> = BTreeMap::new();
    for resource in resources {
        *counts
            .entry((
                resource.kind,
                resource.name.as_str(),
                resource.qualifiers.as_str(),
            ))
            .or_insert(0) += 1;
    }
    counts
        .into_iter()
        .filter(|(_, count)| *count > 1)
        .map(|((kind, name, qualifiers), _)| {
            if qualifiers.is_empty() {
                format!("{}/{}", kind.as_str(), name)
            } else {
                format!("{}/{} [{}]", kind.as_str(), name, qualifiers)
            }
        })
        .collect()
}

fn collect_res_dirs(dir: &Path, out: &mut Vec<PathBuf>, depth: usize) {
    // Depth cap keeps symlinked or pathological trees finite.
    if depth > 32 {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
    paths.sort();
    for path in paths {
        let Ok(metadata) = fs::metadata(&path) else {
            continue;
        };
        if !metadata.is_dir() {
            continue;
        }
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("");
        if name == "res" {
            out.push(path);
            continue;
        }
        if skip_dir(name) {
            continue;
        }
        collect_res_dirs(&path, out, depth + 1);
    }
}

fn skip_dir(name: &str) -> bool {
    name.starts_with('.')
        || matches!(
            name,
            "build" | "node_modules" | "target" | "intermediates" | "generated"
        )
}

fn scan_res_dir(res_dir: &Path, out: &mut Vec<Resource>) {
    let Ok(entries) = fs::read_dir(res_dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
    paths.sort();
    for path in paths {
        let Ok(metadata) = fs::metadata(&path) else {
            continue;
        };
        if metadata.is_dir() {
            let Some(dir_name) = path.file_name().and_then(|name| name.to_str()) else {
                continue;
            };
            let (type_name, qualifiers) = split_type_dir(dir_name);
            if type_name == "values" {
                scan_values_dir(&path, qualifiers, out);
            } else {
                scan_file_dir(&path, type_name, qualifiers, out);
            }
        } else if metadata.is_file() {
            if let Some(name) = resource_file_name(&path) {
                out.push(Resource {
                    kind: ResourceKind::Other,
                    name,
                    qualifiers: String::new(),
                    path,
                });
            }
        }
    }
}

fn split_type_dir(dir_name: &str) -> (&str, &str) {
    match dir_name.split_once('-') {
        Some((type_name, qualifiers)) => (type_name, qualifiers),
        None => (dir_name, ""),
    }
}

fn scan_file_dir(dir: &Path, type_name: &str, qualifiers: &str, out: &mut Vec<Resource>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let kind = kind_for_type(type_name);
    let mut paths: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
    paths.sort();
    for path in paths {
        if !path.is_file() {
            continue;
        }
        let Some(name) = resource_file_name(&path) else {
            continue;
        };
        out.push(Resource {
            kind,
            name,
            qualifiers: qualifiers.to_string(),
            path,
        });
    }
}

fn kind_for_type(type_name: &str) -> ResourceKind {
    match type_name {
        "layout" => ResourceKind::Layout,
        "drawable" => ResourceKind::Drawable,
        "mipmap" => ResourceKind::Mipmap,
        "color" => ResourceKind::Color,
        "raw" => ResourceKind::Raw,
        _ => ResourceKind::Other,
    }
}

fn resource_file_name(path: &Path) -> Option<String> {
    let file_name = path.file_name()?.to_str()?;
    if file_name.starts_with('.') {
        return None;
    }
    let stem = path.file_stem()?.to_string_lossy().into_owned();
    // Nine-patch drawables are `name.9.png`; the resource is `name`.
    let stem = stem.strip_suffix(".9").unwrap_or(&stem);
    if stem.is_empty() {
        None
    } else {
        Some(stem.to_string())
    }
}

fn scan_values_dir(dir: &Path, qualifiers: &str, out: &mut Vec<Resource>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension()
                .and_then(|extension| extension.to_str())
                .map(|extension| extension.eq_ignore_ascii_case("xml"))
                .unwrap_or(false)
        })
        .collect();
    files.sort();
    for file in files {
        let Ok(text) = fs::read_to_string(&file) else {
            continue;
        };
        for (kind, name) in parse_value_entries(&text) {
            out.push(Resource {
                kind,
                name,
                qualifiers: qualifiers.to_string(),
                path: file.clone(),
            });
        }
    }
}

fn parse_value_entries(text: &str) -> Vec<(ResourceKind, String)> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(position) = rest.find('<') {
        rest = &rest[position + 1..];
        if let Some(after) = rest.strip_prefix("!--") {
            rest = after.find("-->").map(|end| &after[end + 3..]).unwrap_or("");
            continue;
        }
        if let Some(after) = rest.strip_prefix("![CDATA[") {
            rest = after.find("]]>").map(|end| &after[end + 3..]).unwrap_or("");
            continue;
        }
        if rest.starts_with('!') || rest.starts_with('?') || rest.starts_with('/') {
            rest = match rest.find('>') {
                Some(end) => &rest[end + 1..],
                None => "",
            };
            continue;
        }
        let Some(gt) = rest.find('>') else {
            break;
        };
        let element = &rest[..=gt];
        let tag_end = element
            .find(|c: char| c.is_whitespace() || c == '>' || c == '/')
            .unwrap_or(element.len());
        let tag = &element[..tag_end];
        let kind = match tag {
            "string" => Some(ResourceKind::String),
            "color" => Some(ResourceKind::Color),
            "dimen" => Some(ResourceKind::Dimen),
            "style" => Some(ResourceKind::Style),
            "item" => attr_value(element, "type")
                .as_deref()
                .and_then(kind_for_value_type),
            _ => None,
        };
        if let Some(kind) = kind {
            if let Some(name) = attr_value(element, "name") {
                if !name.is_empty() {
                    out.push((kind, name));
                }
            }
        }
        rest = &rest[gt + 1..];
    }
    out
}

fn kind_for_value_type(value_type: &str) -> Option<ResourceKind> {
    match value_type {
        "string" => Some(ResourceKind::String),
        "color" => Some(ResourceKind::Color),
        "dimen" => Some(ResourceKind::Dimen),
        "style" => Some(ResourceKind::Style),
        _ => None,
    }
}

/// Value of `attr` inside one opening tag, for double or single quotes.
fn attr_value(tag: &str, attr: &str) -> Option<String> {
    for quote in ['"', '\''] {
        let needle = format!("{attr}={quote}");
        let mut from = 0;
        while let Some(relative) = tag[from..].find(&needle) {
            let at = from + relative;
            let prefixed = tag[..at]
                .chars()
                .next_back()
                .map(|c| c.is_alphanumeric() || c == ':' || c == '_')
                .unwrap_or(false);
            if !prefixed {
                let start = at + needle.len();
                if let Some(end) = tag[start..].find(quote) {
                    return Some(tag[start..start + end].to_string());
                }
            }
            from = at + needle.len();
        }
    }
    None
}

fn reference_type(resource: &Resource) -> String {
    if resource.kind != ResourceKind::Other {
        return resource.kind.as_str().to_string();
    }
    resource
        .path
        .parent()
        .and_then(|dir| dir.file_name())
        .and_then(|name| name.to_str())
        .map(|name| name.split('-').next().unwrap_or(name).to_string())
        .filter(|name| !name.is_empty() && name != "res")
        .unwrap_or_else(|| "other".to_string())
}

fn is_referenced(resource: &Resource, project_texts: &[(PathBuf, String)]) -> bool {
    let type_name = reference_type(resource);
    let xml_reference = format!("@{type_name}/{}", resource.name);
    let code_reference = format!("R.{type_name}.{}", resource.name);
    project_texts.iter().any(|(_, text)| {
        contains_reference(text, &xml_reference) || contains_reference(text, &code_reference)
    })
}

fn contains_reference(text: &str, pattern: &str) -> bool {
    let mut from = 0;
    while let Some(relative) = text[from..].find(pattern) {
        let end = from + relative + pattern.len();
        let continues = text[end..]
            .chars()
            .next()
            .map(|c| c.is_alphanumeric() || c == '_')
            .unwrap_or(false);
        if !continues {
            return true;
        }
        from = end;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempTree {
        root: PathBuf,
    }

    impl TempTree {
        fn new(tag: &str) -> Self {
            let root = std::env::temp_dir().join(format!(
                "rstudio-resourceindex-{}-{}",
                tag,
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&root);
            fs::create_dir_all(&root).unwrap();
            TempTree { root }
        }

        fn write(&self, relative: &str, text: &str) -> PathBuf {
            let path = self.root.join(relative);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, text).unwrap();
            path
        }
    }

    impl Drop for TempTree {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    #[test]
    fn scan_classifies_file_and_value_resources() {
        let tree = TempTree::new("scan");
        tree.write(
            "app/src/main/res/layout/activity_main.xml",
            "<LinearLayout/>",
        );
        tree.write(
            "app/src/main/res/layout-land/activity_main.xml",
            "<LinearLayout/>",
        );
        tree.write("app/src/main/res/drawable/icon.xml", "<shape/>");
        tree.write("app/src/main/res/drawable-hdpi/icon.png", "png");
        tree.write("app/src/main/res/drawable/button.9.png", "png");
        tree.write(
            "app/src/main/res/mipmap-anydpi-v26/ic_launcher.xml",
            "<adaptive-icon/>",
        );
        tree.write("app/src/main/res/raw/seed.json", "{}");
        tree.write("app/src/main/res/xml/backup_rules.xml", "<rules/>");
        tree.write(
            "app/src/main/res/values/strings.xml",
            r#"<resources>
  <string name="app_name">Demo</string>
  <string-array name="labels"><item>a</item></string-array>
  <color name="accent">#ff0000</color>
  <dimen name="gap">8dp</dimen>
  <style name="AppTheme" parent="Theme.Material"><item name="android:textColor">#fff</item></style>
  <item name="brand" type="color">#00ff00</item>
  <item name="count" type="integer">3</item>
</resources>"#,
        );
        tree.write(
            "app/src/main/res/values-night/strings.xml",
            "<resources><string name=\"app_name\">Night</string></resources>",
        );

        let resources = scan(&tree.root);
        let has = |kind: ResourceKind, name: &str, qualifiers: &str| {
            resources
                .iter()
                .any(|r| r.kind == kind && r.name == name && r.qualifiers == qualifiers)
        };
        assert!(has(ResourceKind::Layout, "activity_main", ""));
        assert!(has(ResourceKind::Layout, "activity_main", "land"));
        assert!(has(ResourceKind::Drawable, "icon", ""));
        assert!(has(ResourceKind::Drawable, "icon", "hdpi"));
        assert!(has(ResourceKind::Drawable, "button", ""));
        assert!(has(ResourceKind::Mipmap, "ic_launcher", "anydpi-v26"));
        assert!(has(ResourceKind::Raw, "seed", ""));
        assert!(has(ResourceKind::Other, "backup_rules", ""));
        assert!(has(ResourceKind::String, "app_name", ""));
        assert!(has(ResourceKind::String, "app_name", "night"));
        assert!(!has(ResourceKind::String, "labels", ""));
        assert!(has(ResourceKind::Color, "accent", ""));
        assert!(has(ResourceKind::Color, "brand", ""));
        assert!(has(ResourceKind::Dimen, "gap", ""));
        assert!(has(ResourceKind::Style, "AppTheme", ""));
        assert!(!has(ResourceKind::Other, "count", ""));

        assert!(resources
            .windows(2)
            .all(|w| { (w[0].kind, w[0].name.as_str()) <= (w[1].kind, w[1].name.as_str()) }));
    }

    #[test]
    fn scan_skips_generated_build_dirs() {
        let tree = TempTree::new("build");
        tree.write(
            "app/src/main/res/values/strings.xml",
            "<resources><string name=\"kept\">x</string></resources>",
        );
        tree.write(
            "app/build/intermediates/runtime_symbol_list/debug/R.txt",
            "",
        );
        tree.write(
            "app/build/generated/res/resValues/debug/values/generated.xml",
            "<resources><string name=\"generated\">x</string></resources>",
        );
        tree.write(
            "node_modules/pkg/android/res/values/x.xml",
            "<resources><string name=\"vendored\">x</string></resources>",
        );

        let resources = scan(&tree.root);
        assert_eq!(resources.len(), 1, "{resources:?}");
        assert_eq!(resources[0].name, "kept");
    }

    #[test]
    fn unused_reports_only_unreferenced_resources() {
        let tree = TempTree::new("unused");
        tree.write(
            "app/src/main/res/values/strings.xml",
            "<resources><string name=\"app_name\">A</string><string name=\"app\">B</string><string name=\"unused_label\">C</string></resources>",
        );
        tree.write(
            "app/src/main/res/layout/activity_main.xml",
            "<TextView android:text=\"@string/app_name\"/>",
        );
        tree.write("app/src/main/res/drawable/icon.xml", "<shape/>");
        tree.write(
            "app/src/main/res/values/colors.xml",
            "<resources><color name=\"accent\">#fff</color></resources>",
        );

        let resources = scan(&tree.root);
        let texts = vec![
            (
                tree.root.join("Main.kt"),
                "val title = R.string.app_name\nval icon = R.drawable.icon".to_string(),
            ),
            (
                tree.root.join("Theme.kt"),
                "setBackgroundResource(R.color.accent)".to_string(),
            ),
            (
                tree.root.join("activity_main.xml"),
                "<include layout=\"@layout/activity_main\"/>".to_string(),
            ),
        ];

        let unused_resources = unused(&resources, &texts);
        let unused_names: Vec<&str> = unused_resources.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(unused_names, vec!["app", "unused_label"]);
    }

    #[test]
    fn missing_translations_lists_names_absent_from_a_locale() {
        let tree = TempTree::new("i18n");
        tree.write(
            "app/src/main/res/values/strings.xml",
            "<resources><string name=\"hello\">Hello</string><string name=\"bye\">Bye</string><string name=\"only_base\">Base</string></resources>",
        );
        tree.write(
            "app/src/main/res/values-fr/strings.xml",
            "<resources><string name=\"hello\">Bonjour</string><string name=\"extra_fr\">Oui</string></resources>",
        );
        tree.write(
            "app/src/main/res/values-de/strings.xml",
            "<resources><string name=\"hello\">Hallo</string><string name=\"bye\">Tschuss</string></resources>",
        );

        let resources = scan(&tree.root);
        assert_eq!(
            missing_translations(&resources, ""),
            vec!["bye".to_string(), "only_base".to_string()]
        );

        let base_only: Vec<Resource> = resources
            .iter()
            .filter(|r| r.qualifiers.is_empty())
            .cloned()
            .collect();
        assert!(missing_translations(&base_only, "").is_empty());
    }

    #[test]
    fn duplicates_reports_repeated_kind_name_qualifier() {
        let tree = TempTree::new("dups");
        tree.write(
            "app/src/main/res/values/strings.xml",
            "<resources><string name=\"dup\">A</string><string name=\"unique\">U</string></resources>",
        );
        tree.write(
            "app/src/main/res/values/extra.xml",
            "<resources><string name=\"dup\">B</string></resources>",
        );
        tree.write(
            "app/src/main/res/values-fr/strings.xml",
            "<resources><string name=\"dup\">C</string></resources>",
        );

        let resources = scan(&tree.root);
        assert_eq!(duplicates(&resources), vec!["string/dup".to_string()]);
    }

    #[test]
    fn scan_without_a_res_dir_is_empty() {
        let tree = TempTree::new("nores");
        tree.write("app/src/main/AndroidManifest.xml", "<manifest/>");
        assert!(scan(&tree.root).is_empty());
        assert!(scan(&tree.root.join("does-not-exist")).is_empty());
    }
}
