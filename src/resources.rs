//! Variant-aware resolution of local Android resources.
//!
//! Declarations are read from the active variant's resource roots in AGP
//! overlay order (build type, flavors, main). A value declared in a
//! higher-priority root wins, regardless of the XML file name. Configuration
//! qualifiers are reported rather than guessed.

use std::fs;
use std::path::{Path, PathBuf};

use crate::sync::{ProjectModel, Variant};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Declaration {
    pub path: PathBuf,
    /// 1-based line of the element.
    pub line: usize,
    /// 1-based column of the first character of the name attribute value.
    pub name_start_col: usize,
    /// 1-based column just past the name attribute value.
    pub name_end_col: usize,
    pub value: String,
    pub qualified: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Resolution {
    Found(Declaration),
    /// Only qualified declarations exist (or the same name appears twice in one
    /// directory): show the candidates instead of picking one.
    Ambiguous(Vec<Declaration>),
    Missing,
}

impl Resolution {
    pub fn summary(&self, name: &str) -> String {
        match self {
            Resolution::Found(d) => {
                format!("Resolved @string/{name} to {}:{}", d.path.display(), d.line)
            }
            Resolution::Ambiguous(items) => format!(
                "@string/{name} has {} matching declaration(s); choose one explicitly:\n{}",
                items.len(),
                items
                    .iter()
                    .map(|d| format!("  {}:{}", d.path.display(), d.line))
                    .collect::<Vec<_>>()
                    .join("\n")
            ),
            Resolution::Missing => {
                format!("No declaration found for @string/{name} in this variant")
            }
        }
    }
}

/// Parse `<string name="...">` declarations in one values XML file.
pub fn parse_declarations(path: &Path, text: &str, qualified: bool) -> Vec<Declaration> {
    let mut out = Vec::new();
    for (index, line) in text.lines().enumerate() {
        let mut rest = line;
        while let Some(pos) = rest.find('<') {
            rest = &rest[pos..];
            let lower = rest.to_ascii_lowercase();
            let is_string = lower.starts_with("<string")
                && lower
                    .chars()
                    .nth(7)
                    .map(|c| c.is_whitespace() || c == '>')
                    .unwrap_or(false);
            if !is_string {
                rest = &rest[1..];
                continue;
            }
            let Some(name_rel) = rest.find("name=\"") else {
                break;
            };
            let value_start = name_rel + "name=\"".len();
            let Some(len_rel) = rest[value_start..].find('"') else {
                break;
            };
            let name = &rest[value_start..value_start + len_rel];
            // Value: text after the tag's closing '>' up to the next '<'.
            let element_value = rest
                .find('>')
                .and_then(|gt| {
                    let body = &rest[gt + 1..];
                    body.find('<').map(|end| body[..end].trim().to_string())
                })
                .unwrap_or_default();
            let col = line[..pos + value_start].chars().count() + 1;
            out.push(Declaration {
                path: path.to_path_buf(),
                line: index + 1,
                name_start_col: col,
                name_end_col: col + name.chars().count(),
                value: element_value,
                qualified,
            });
            break;
        }
    }
    out
}

fn values_subdirs(res_root: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(res_root) else {
        return Vec::new();
    };
    let mut dirs: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.is_dir()
                && path
                    .file_name()
                    .map(|n| n.to_string_lossy().starts_with("values"))
                    .unwrap_or(false)
        })
        .collect();
    dirs.sort();
    dirs
}

/// Every matching declaration in the variant's overlay order, highest first.
pub fn declarations_for(_model: &ProjectModel, variant: &Variant, name: &str) -> Vec<Declaration> {
    let mut seen_files = std::collections::HashSet::new();
    let mut found = Vec::new();
    for root in &variant.resource_dirs {
        for dir in values_subdirs(root) {
            let qualified = dir
                .file_name()
                .map(|n| n.to_string_lossy() != "values")
                .unwrap_or(false);
            let Ok(entries) = fs::read_dir(&dir) else {
                continue;
            };
            let mut files: Vec<PathBuf> = entries
                .flatten()
                .map(|e| e.path())
                .filter(|p| {
                    p.extension()
                        .and_then(|e| e.to_str())
                        .map(|e| e.eq_ignore_ascii_case("xml"))
                        .unwrap_or(false)
                })
                .collect();
            files.sort();
            for file in files {
                if !seen_files.insert(file.clone()) {
                    continue;
                }
                let Ok(text) = fs::read_to_string(&file) else {
                    continue;
                };
                for declaration in parse_declarations(&file, &text, qualified) {
                    if declaration_name(&declaration, &file, &text) == Some(name.to_string()) {
                        found.push(declaration);
                    }
                }
            }
        }
    }
    found
}

/// The declaration carries no name field; recover it from the file and line so
/// callers can filter without a second parser shape.
fn declaration_name(declaration: &Declaration, path: &Path, text: &str) -> Option<String> {
    let line = text.lines().nth(declaration.line - 1)?;
    let _ = path;
    let start = line.find("name=\"")? + 6;
    let end = line[start..].find('"')?;
    Some(line[start..start + end].to_string())
}

pub fn resolve_string(model: &ProjectModel, variant: &Variant, name: &str) -> Resolution {
    let all = declarations_for(model, variant, name);
    if all.is_empty() {
        return Resolution::Missing;
    }
    let unqualified: Vec<Declaration> = all.iter().filter(|d| !d.qualified).cloned().collect();
    if let Some(winner) = unqualified.first() {
        // Overlay order decides across roots. Two declarations in the same
        // values directory are a build error and cannot be ordered here.
        let same_dir = unqualified
            .iter()
            .filter(|d| d.path.parent() == winner.path.parent())
            .count();
        if same_dir > 1 {
            return Resolution::Ambiguous(unqualified);
        }
        return Resolution::Found(winner.clone());
    }
    // Only configuration-specific values exist: show candidates, never guess.
    Resolution::Ambiguous(all)
}

/// `@string/name` at `offset` (character index), if the caret is on one.
pub fn xml_string_reference_at(text: &str, offset: usize) -> Option<String> {
    let chars: Vec<char> = text.chars().collect();
    if chars.is_empty() {
        return None;
    }
    let offset = offset.min(chars.len().saturating_sub(1));
    // Scan the token around the caret; allow the caret just past the end.
    let mut start = offset;
    let mut end = offset;
    while start > 0
        && !chars[start - 1].is_whitespace()
        && chars[start - 1] != '"'
        && chars[start - 1] != '\''
        && chars[start - 1] != '<'
    {
        start -= 1;
    }
    while end < chars.len()
        && !chars[end].is_whitespace()
        && chars[end] != '"'
        && chars[end] != '\''
        && chars[end] != '>'
    {
        end += 1;
    }
    let token: String = chars[start..end].iter().collect();
    let token = token.trim_matches(|c: char| c == '{' || c == '}' || c == ',');
    if let Some(name) = token.strip_prefix("@string/") {
        if !name.is_empty()
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.')
        {
            return Some(name.to_string());
        }
    }
    None
}

pub fn package_of(text: &str) -> Option<String> {
    for line in text.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("package ") {
            return Some(rest.trim_end_matches(';').trim().to_string());
        }
    }
    None
}

/// If the file imports a different module's `R`, a bare `R.string.x` belongs to
/// that class and must not be resolved against this module's resources.
pub fn unrelated_r_import(text: &str) -> Option<String> {
    let own = package_of(text)?;
    for line in text.lines() {
        let trimmed = line.trim();
        let Some(rest) = trimmed.strip_prefix("import ") else {
            continue;
        };
        let path = rest.trim_end_matches(';').trim();
        if let Some(package) = path.strip_suffix(".R") {
            if package != own {
                return Some(package.to_string());
            }
        }
    }
    None
}

/// `R.string.name` in Java or Kotlin source. A bare `R` in another package is
/// still checked by the caller against the module's own package.
pub fn r_string_reference_at(text: &str, offset: usize) -> Option<String> {
    let chars: Vec<char> = text.chars().collect();
    if chars.is_empty() {
        return None;
    }
    let offset = offset.min(chars.len().saturating_sub(1));
    let mut start = offset;
    let mut end = offset;
    while start > 0
        && (chars[start - 1].is_alphanumeric()
            || chars[start - 1] == '_'
            || chars[start - 1] == '.')
    {
        start -= 1;
    }
    while end < chars.len()
        && (chars[end].is_alphanumeric() || chars[end] == '_' || chars[end] == '.')
    {
        end += 1;
    }
    let token: String = chars[start..end].iter().collect();
    let token = token.rsplit('.').take(3).collect::<Vec<_>>();
    // token was reversed; rebuild the last three components.
    let mut parts = token;
    parts.reverse();
    let joined = parts.join(".");
    joined
        .strip_prefix("R.string.")
        .filter(|name| !name.is_empty())
        .map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sync::Variant;

    fn variant(dir: &Path) -> Variant {
        Variant {
            module_path: ":mobile".into(),
            module_name: "mobile".into(),
            module_dir: dir.to_path_buf(),
            name: "freeDebug".into(),
            build_type: "debug".into(),
            flavors: vec!["free".into()],
            application_id: "com.example".into(),
            resource_dirs: vec![
                dir.join("src/debug/res"),
                dir.join("src/free/res"),
                dir.join("src/main/res"),
            ],
            java_dirs: vec![dir.join("src/main/java")],
            manifests: vec![dir.join("src/main/AndroidManifest.xml")],
        }
    }

    fn model(v: &Variant) -> ProjectModel {
        ProjectModel {
            gradle: "9.5".into(),
            agp: Some("9.3.1".into()),
            variants: vec![v.clone()],
            library_modules: vec![],
        }
    }

    fn write(path: &Path, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    #[test]
    fn overlay_order_picks_the_flavor_declaration_from_any_file() {
        let root = std::env::temp_dir().join(format!("rstudio-res-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let v = variant(&root);
        write(
            &root.join("src/main/res/values/strings.xml"),
            "<resources>\n  <string name=\"app_name\">Main App</string>\n</resources>\n",
        );
        write(
            &root.join("src/free/res/values/anything.xml"),
            "<resources>\n  <string name=\"app_name\">Free App</string>\n</resources>\n",
        );
        write(
            &root.join("src/debug/res/values/overlay.xml"),
            "<resources>\n  <string name=\"debug_only\">Debug</string>\n</resources>\n",
        );
        let model = model(&v);

        let found = resolve_string(&model, &v, "app_name");
        match found {
            Resolution::Found(d) => {
                assert!(
                    d.path.ends_with("src/free/res/values/anything.xml"),
                    "{d:?}"
                );
                assert_eq!(d.value, "Free App");
                assert_eq!(d.line, 2);
            }
            other => panic!("unexpected {other:?}"),
        }
        assert!(matches!(
            resolve_string(&model, &v, "debug_only"),
            Resolution::Found(_)
        ));
        assert!(matches!(
            resolve_string(&model, &v, "missing"),
            Resolution::Missing
        ));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn qualified_declarations_are_not_chosen_silently() {
        let root = std::env::temp_dir().join(format!("rstudio-res-q-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let v = variant(&root);
        write(
            &root.join("src/main/res/values-fr/strings.xml"),
            "<resources>\n  <string name=\"hello\">Bonjour</string>\n</resources>\n",
        );
        let model = model(&v);
        assert!(matches!(
            resolve_string(&model, &v, "hello"),
            Resolution::Ambiguous(items) if items.len() == 1 && items[0].qualified
        ));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn detects_references_at_the_caret_only() {
        let text = "<TextView android:text=\"@string/only_main\" />";
        let at = text.find("only_main").unwrap() + 3;
        assert_eq!(
            xml_string_reference_at(text, at).as_deref(),
            Some("only_main")
        );
        assert_eq!(
            xml_string_reference_at(text, text.find("TextView").unwrap()),
            None
        );

        let java = "label.setText(R.string.only_main);";
        let at = java.find("only_main").unwrap() + 2;
        assert_eq!(
            r_string_reference_at(java, at).as_deref(),
            Some("only_main")
        );
        assert_eq!(
            r_string_reference_at(java, java.find("setText").unwrap()),
            None
        );

        let own = "package com.example.variants;\n\nclass A { int x = R.string.app_name; }";
        assert_eq!(unrelated_r_import(own), None);
        let foreign = "package com.example.variants;\nimport com.other.R;\n\nclass A { int x = R.string.app_name; }";
        assert_eq!(unrelated_r_import(foreign).as_deref(), Some("com.other"));
    }
}
