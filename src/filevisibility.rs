//! Project-tree file visibility rules.
//!
//! The Android view hides compiled output (`*.class`, `*.dex`, `*.jar`,
//! `*.apk`, `*.aar`) by default so the tree stays focused on editable sources,
//! while a toggle can bring compiled files back for inspection. Everything
//! else - Kotlin/Java sources, `res/` XML and assets - stays visible.
//!
//! This module is deliberately standalone: it uses only `std`, so it can also
//! be compiled as its own crate root.

use std::path::Path;

/// What a project-tree entry represents.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileKind {
    Source,
    Compiled,
    Resource,
    Asset,
    Other,
}

/// Classify one tree entry by its extension and location.
pub fn kind(path: &str) -> FileKind {
    // Extension checks come first: a compiled file stays compiled wherever it
    // sits, and Kotlin/Java sources win over any folder rule.
    if has_extension(path, &["kt", "java", "kts"]) {
        return FileKind::Source;
    }
    if has_extension(path, &["class", "dex", "jar", "apk", "aar"]) {
        return FileKind::Compiled;
    }
    // Plain XML is just data; only XML inside a `res/` tree is a resource.
    if has_extension(path, &["xml"]) && has_dir(path, "res") {
        return FileKind::Resource;
    }
    // Raw files under `assets/`, or media by extension, are assets even when
    // they live outside that folder (e.g. an icon pasted into a module root).
    if has_dir(path, "assets") || has_extension(path, &["png", "jpg", "webp"]) {
        return FileKind::Asset;
    }
    FileKind::Other
}

/// Whether an entry of this kind is shown in the tree.
pub fn visible(kind: FileKind, show_compiled: bool) -> bool {
    // Only compiled output is toggled; sources, resources and assets always stay.
    kind != FileKind::Compiled || show_compiled
}

/// Keep the entries that should be visible, preserving their order.
pub fn filter(files: &[String], show_compiled: bool) -> Vec<&String> {
    files
        .iter()
        .filter(|file| visible(kind(file), show_compiled))
        .collect()
}

/// Flip the "show compiled files" setting.
pub fn toggle(show_compiled: bool) -> bool {
    !show_compiled
}

/// How many entries the tree would hide under the current setting.
pub fn hidden_count(files: &[String], show_compiled: bool) -> usize {
    files
        .iter()
        .filter(|file| !visible(kind(file), show_compiled))
        .count()
}

/// One-line status for the tree header, e.g. `12 file(s), 3 hidden`.
pub fn summary(files: &[String], show_compiled: bool) -> String {
    format!(
        "{} file(s), {} hidden",
        files.len(),
        hidden_count(files, show_compiled)
    )
}

/// Lowercased-by-comparison extension, or `""` when the name has none.
fn extension(path: &str) -> &str {
    Path::new(path)
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or("")
}

/// Whether the file name ends in one of `wanted`.
fn has_extension(path: &str, wanted: &[&str]) -> bool {
    wanted.contains(&extension(path))
}

/// Whether any path segment is exactly `name`.
///
/// Splits on both separators because the IDE runs on Windows but sees
/// Gradle-style paths with `/`.
fn has_dir(path: &str, name: &str) -> bool {
    path.split(['/', '\\']).any(|segment| segment == name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(paths: &[&str]) -> Vec<String> {
        paths.iter().map(|path| (*path).to_string()).collect()
    }

    #[test]
    fn classifies_each_kind() {
        assert_eq!(kind("app/src/main/java/MainActivity.kt"), FileKind::Source);
        assert_eq!(kind("app/src/main/java/Legacy.java"), FileKind::Source);
        assert_eq!(kind("build.gradle.kts"), FileKind::Source);

        assert_eq!(kind("build/classes/MainActivity.class"), FileKind::Compiled);
        assert_eq!(kind("app/build/outputs/apk/app.apk"), FileKind::Compiled);
        assert_eq!(kind("classes.dex"), FileKind::Compiled);
        assert_eq!(kind("libs/support.jar"), FileKind::Compiled);
        assert_eq!(kind("libs/support.aar"), FileKind::Compiled);

        assert_eq!(
            kind("app/src/main/res/layout/activity_main.xml"),
            FileKind::Resource
        );
        assert_eq!(kind("res\\values\\strings.xml"), FileKind::Resource);

        assert_eq!(kind("app/src/main/assets/seed.json"), FileKind::Asset);
        assert_eq!(kind("app/src/main/res/drawable/icon.png"), FileKind::Asset);
        assert_eq!(kind("photo.jpg"), FileKind::Asset);
        assert_eq!(kind("hero.webp"), FileKind::Asset);

        assert_eq!(kind("README.md"), FileKind::Other);
        assert_eq!(kind("AndroidManifest.xml"), FileKind::Other);
        assert_eq!(kind("settings.gradle"), FileKind::Other);
    }

    #[test]
    fn res_xml_is_resource_but_plain_xml_is_not() {
        assert_eq!(kind("res/layout/main.xml"), FileKind::Resource);
        assert_eq!(
            kind("app/src/main/res/xml/backup_rules.xml"),
            FileKind::Resource
        );
        assert_eq!(kind("AndroidManifest.xml"), FileKind::Other);
        assert_eq!(kind("config/values.xml"), FileKind::Other);
    }

    #[test]
    fn assets_png_is_an_asset() {
        assert_eq!(kind("app/src/main/assets/logo.png"), FileKind::Asset);
        assert_eq!(kind("assets/logo.png"), FileKind::Asset);
        assert_eq!(kind("logo.png"), FileKind::Asset);
    }

    #[test]
    fn filter_hides_compiled_by_default() {
        let tree = files(&[
            "Main.kt",
            "Main.class",
            "classes.dex",
            "res/layout/main.xml",
            "logo.png",
            "README.md",
        ]);
        let shown: Vec<&str> = filter(&tree, false)
            .into_iter()
            .map(|file| file.as_str())
            .collect();
        assert_eq!(
            shown,
            ["Main.kt", "res/layout/main.xml", "logo.png", "README.md"]
        );
    }

    #[test]
    fn filter_shows_compiled_when_toggled() {
        let tree = files(&["Main.kt", "Main.class", "classes.dex"]);
        assert_eq!(filter(&tree, true).len(), tree.len());
        assert_eq!(filter(&tree, false).len(), 1);
    }

    #[test]
    fn kotlin_is_always_visible() {
        assert!(visible(FileKind::Source, false));
        assert!(visible(FileKind::Source, true));
        assert!(visible(FileKind::Resource, false));
        assert!(visible(FileKind::Asset, false));
        assert!(visible(FileKind::Other, false));
        assert!(!visible(FileKind::Compiled, false));
        assert!(visible(FileKind::Compiled, true));
    }

    #[test]
    fn toggle_flips_the_setting() {
        assert!(toggle(false));
        assert!(!toggle(true));
    }

    #[test]
    fn hidden_count_matches_the_filter() {
        let tree = files(&[
            "Main.kt",
            "Main.class",
            "classes.dex",
            "res/layout/main.xml",
            "logo.png",
        ]);
        assert_eq!(hidden_count(&tree, false), 2);
        assert_eq!(hidden_count(&tree, true), 0);
        assert_eq!(
            hidden_count(&tree, false),
            tree.len() - filter(&tree, false).len()
        );
    }

    #[test]
    fn summary_reports_totals() {
        let tree = files(&[
            "Main.kt",
            "Main.class",
            "classes.dex",
            "res/layout/main.xml",
            "logo.png",
        ]);
        assert_eq!(summary(&tree, false), "5 file(s), 2 hidden");
        assert_eq!(summary(&tree, true), "5 file(s), 0 hidden");
    }

    #[test]
    fn empty_input_is_quiet() {
        let tree: Vec<String> = Vec::new();
        assert!(filter(&tree, false).is_empty());
        assert_eq!(hidden_count(&tree, false), 0);
        assert_eq!(summary(&tree, false), "0 file(s), 0 hidden");
    }
}
