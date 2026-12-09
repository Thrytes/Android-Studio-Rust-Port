//! Starter content for the editor's New File dialog.
//!
//! Android Studio does not create an empty buffer: a Kotlin file starts with its
//! package and class, a Java file with its package and public class, and an XML
//! file with the declaration every Android XML resource needs. Keeping these
//! rules here instead of in the dialog makes them testable without a window and
//! gives every extension one predictable answer.

use std::path::{Component, Path};

/// Starter text for a new file at `path` inside `project`.
///
/// Unknown extensions get an empty string: the caller can still create the file
/// and let the editor treat it as plain text.
pub fn template_for(path: &std::path::Path, project: &std::path::Path) -> String {
    match path.extension().and_then(|extension| extension.to_str()) {
        Some("kt") => kotlin(path, project),
        Some("java") => java(path, project),
        Some("xml") => "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n".to_string(),
        _ => String::new(),
    }
}

/// Kotlin files get a package only when the path sits below a source root.
fn kotlin(path: &Path, project: &Path) -> String {
    let mut text = package_header(path, project, "");
    text.push_str("class ");
    text.push_str(&class_name(path));
    text.push_str(" {\n}\n");
    text
}

/// Java files mirror Kotlin, with a semicolon after the package and a public class.
fn java(path: &Path, project: &Path) -> String {
    let mut text = package_header(path, project, ";");
    text.push_str("public class ");
    text.push_str(&class_name(path));
    text.push_str(" {\n}\n");
    text
}

/// `package ...` plus the blank line the templates use, or nothing when the
/// file is outside a `java`/`kotlin` source root.
fn package_header(path: &Path, project: &Path, terminator: &str) -> String {
    match package(path, project) {
        Some(package) => format!("package {package}{terminator}\n\n"),
        None => String::new(),
    }
}

/// Package directories after the last `java` or `kotlin` source root.
///
/// The path is made relative to the project first so a `java` directory in the
/// project's own location cannot leak into the package name.
fn package(path: &Path, project: &Path) -> Option<String> {
    let relative = path.strip_prefix(project).unwrap_or(path);
    let parent = relative.parent()?;
    let parts: Vec<String> = parent
        .components()
        .filter_map(|component| match component {
            Component::Normal(part) => Some(part.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect();

    let source_root = parts.iter().rposition(|part| is_source_root(part))?;
    let package = parts[source_root + 1..].join(".");
    if package.is_empty() {
        None
    } else {
        Some(package)
    }
}

/// Source roots are directory names, and Windows paths are case-insensitive.
fn is_source_root(component: &str) -> bool {
    if cfg!(windows) {
        component.eq_ignore_ascii_case("java") || component.eq_ignore_ascii_case("kotlin")
    } else {
        component == "java" || component == "kotlin"
    }
}

/// File stem reduced to identifier characters, with a stable fallback for
/// names such as `---.kt` that would otherwise produce an empty class name.
fn class_name(path: &Path) -> String {
    let stem = path
        .file_stem()
        .map(|stem| stem.to_string_lossy())
        .unwrap_or_default();
    let name: String = stem.chars().filter(|c| c.is_alphanumeric()).collect();
    if name.is_empty() {
        "Untitled".to_string()
    } else {
        name
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project() -> &'static Path {
        Path::new(r"C:\work\demo")
    }

    #[test]
    fn kotlin_under_java_source_root() {
        let path = project().join(r"app\src\main\java\com\example\MainActivity.kt");
        assert_eq!(
            template_for(&path, project()),
            "package com.example\n\nclass MainActivity {\n}\n"
        );
    }

    #[test]
    fn java_under_kotlin_source_root() {
        let path = project().join(r"app\src\main\kotlin\org\sample\Widget.java");
        assert_eq!(
            template_for(&path, project()),
            "package org.sample;\n\npublic class Widget {\n}\n"
        );
    }

    #[test]
    fn xml_gets_the_declaration() {
        let path = project().join(r"app\src\main\res\layout\activity_main.xml");
        assert_eq!(
            template_for(&path, project()),
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n"
        );
    }

    #[test]
    fn unknown_extension_is_empty() {
        let path = project().join("README.md");
        assert_eq!(template_for(&path, project()), "");
    }

    #[test]
    fn no_source_root_means_no_package() {
        let path = project().join(r"app\src\main\res\values\Thing.kt");
        assert_eq!(template_for(&path, project()), "class Thing {\n}\n");
    }
}
