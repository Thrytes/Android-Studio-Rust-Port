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

/// Supported Android resource types for generalized lookup, usages, completion,
/// missing-reference checks, and rename planning.
pub const ANDROID_RES_KINDS: &[&str] = &[
    "string", "drawable", "layout", "id", "color", "style", "dimen", "bool", "integer",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResourceDecl {
    pub kind: String,
    pub name: String,
    pub file: std::path::PathBuf,
    pub line: usize,
    pub qualifier: String,
    pub module: String,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResourceUsage {
    pub file: std::path::PathBuf,
    pub line: usize,
    pub column: usize,
    pub syntax: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissingResource {
    pub kind: String,
    pub name: String,
    pub file: std::path::PathBuf,
    pub line: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResourceRenameEdit {
    pub file: std::path::PathBuf,
    pub line: usize,
    pub old_text: String,
    pub new_text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResourceRenamePlan {
    pub kind: String,
    pub old_name: String,
    pub new_name: String,
    pub edits: Vec<ResourceRenameEdit>,
    pub file_renames: Vec<(std::path::PathBuf, std::path::PathBuf)>,
}

/// Parse an Android resource reference (`R.<kind>.<name>` or `@<kind>/<name>` or `@+id/<name>`)
/// at `offset` (char index) inside `text`.
pub fn resource_ref_at(text: &str, offset: usize) -> Option<(String, String)> {
    let chars: Vec<char> = text.chars().collect();
    if chars.is_empty() {
        return None;
    }
    let idx = offset.min(chars.len().saturating_sub(1));
    let is_ref_ch = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '/' | '@' | '+');
    let mut start = idx;
    while start > 0 && is_ref_ch(chars[start - 1]) {
        start -= 1;
    }
    let mut end = idx;
    while end < chars.len() && is_ref_ch(chars[end]) {
        end += 1;
    }
    let tok: String = chars[start..end].iter().collect();
    if let Some(after_at) = tok.strip_prefix('@') {
        let after_plus = after_at.strip_prefix('+').unwrap_or(after_at);
        let (kind, name) = after_plus.split_once('/')?;
        if ANDROID_RES_KINDS.contains(&kind) && !name.is_empty() {
            return Some((kind.to_string(), name.to_string()));
        }
    }
    let parts: Vec<&str> = tok.rsplit('.').take(3).collect();
    if parts.len() == 3 && parts[2] == "R" && ANDROID_RES_KINDS.contains(&parts[1]) && !parts[0].is_empty() {
        return Some((parts[1].to_string(), parts[0].to_string()));
    }
    None
}

fn walk_project_files(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for entry in rd.flatten() {
        let p = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if p.is_dir() {
            if matches!(name.as_str(), ".git" | ".gradle" | "build" | "target" | "node_modules") {
                continue;
            }
            walk_project_files(&p, out);
        } else if matches!(
            p.extension().and_then(|e| e.to_str()).map(|s| s.to_ascii_lowercase()).as_deref(),
            Some("xml" | "kt" | "java" | "png" | "webp" | "jpg" | "jpeg")
        ) {
            out.push(p);
        }
    }
}

fn res_module_and_qualifier(path: &Path, root: &Path) -> (String, String) {
    let rel = path.strip_prefix(root).unwrap_or(path).to_string_lossy().replace('\\', "/");
    let module = rel
        .split("/src/")
        .next()
        .filter(|s| *s != rel)
        .unwrap_or("app")
        .to_string();
    let qualifier = path
        .parent()
        .and_then(|d| d.file_name())
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_string();
    (module, qualifier)
}

fn scan_all_resource_decls(root: &Path) -> Vec<ResourceDecl> {
    let mut files = Vec::new();
    walk_project_files(root, &mut files);
    let mut decls = Vec::new();
    for path in files {
        let norm = path.to_string_lossy().replace('\\', "/");
        if !norm.contains("/res/") {
            continue;
        }
        let (module, qualifier) = res_module_and_qualifier(&path, root);
        // File-based resources: res/drawable*/name.xml|.png, res/layout*/name.xml
        for kind in ["drawable", "layout"] {
            if qualifier == kind || qualifier.starts_with(&format!("{kind}-")) {
                if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                    let clean = stem.split('.').next().unwrap_or(stem);
                    decls.push(ResourceDecl {
                        kind: kind.to_string(),
                        name: clean.to_string(),
                        file: path.clone(),
                        line: 1,
                        qualifier: qualifier.clone(),
                        module: module.clone(),
                        value: format!("@{kind}/{clean}"),
                    });
                }
            }
        }
        if path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("xml")) {
            let Ok(text) = fs::read_to_string(&path) else { continue };
            for (i, line) in text.lines().enumerate() {
                // @+id/foo declarations inside layouts/menus
                let mut rest = line;
                while let Some(pos) = rest.find("@+id/") {
                    let after = &rest[pos + 5..];
                    let name: String = after.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
                    if !name.is_empty() {
                        decls.push(ResourceDecl {
                            kind: "id".to_string(),
                            name,
                            file: path.clone(),
                            line: i + 1,
                            qualifier: qualifier.clone(),
                            module: module.clone(),
                            value: String::new(),
                        });
                    }
                    rest = &after[..];
                }
                // <string|color|style|dimen|bool|integer name="...">value</...>
                for kind in ["string", "color", "style", "dimen", "bool", "integer"] {
                    let tag = format!("<{kind} ");
                    if let Some(tp) = line.find(&tag) {
                        let sub = &line[tp..];
                        if let Some(np) = sub.find("name=\"") {
                            let nrest = &sub[np + 6..];
                            if let Some(end) = nrest.find('"') {
                                let name = nrest[..end].to_string();
                                let value = sub
                                    .split_once('>')
                                    .map(|(_, r)| r.split('<').next().unwrap_or("").trim().to_string())
                                    .unwrap_or_default();
                                decls.push(ResourceDecl {
                                    kind: kind.to_string(),
                                    name,
                                    file: path.clone(),
                                    line: i + 1,
                                    qualifier: qualifier.clone(),
                                    module: module.clone(),
                                    value,
                                });
                            }
                        }
                    }
                }
            }
        }
    }
    decls
}

/// Find declarations for `(kind, name)` across all modules and resource qualifiers.
pub fn find_resource_declarations(root: &Path, kind: &str, name: &str) -> Vec<ResourceDecl> {
    scan_all_resource_decls(root)
        .into_iter()
        .filter(|d| d.kind == kind && d.name == name)
        .collect()
}

/// Return completion candidates for a resource `kind` matching `prefix`.
pub fn complete_resources(root: &Path, kind: &str, prefix: &str) -> Vec<String> {
    let mut names = std::collections::BTreeSet::new();
    let lower = prefix.to_ascii_lowercase();
    for d in scan_all_resource_decls(root) {
        if d.kind == kind && d.name.to_ascii_lowercase().starts_with(&lower) {
            names.insert(d.name);
        }
    }
    names.into_iter().collect()
}

/// Find all usages of `R.<kind>.<name>` and `@<kind>/<name>` across `.kt`, `.java`, and `.xml`.
pub fn find_resource_usages(root: &Path, kind: &str, name: &str) -> Vec<ResourceUsage> {
    let mut files = Vec::new();
    walk_project_files(root, &mut files);
    let r_pat = format!("R.{kind}.{name}");
    let xml_pat = format!("@{kind}/{name}");
    let mut usages = Vec::new();
    for path in files {
        let Some(ext) = path.extension().and_then(|e| e.to_str()) else { continue };
        if !matches!(ext.to_ascii_lowercase().as_str(), "kt" | "java" | "xml") {
            continue;
        }
        let Ok(text) = fs::read_to_string(&path) else { continue };
        for (i, line) in text.lines().enumerate() {
            for pat in [&r_pat, &xml_pat] {
                let mut off = 0usize;
                while let Some(rel) = line[off..].find(pat.as_str()) {
                    let abs = off + rel;
                    let after = line[abs + pat.len()..].chars().next();
                    if after.is_none_or(|c| !c.is_ascii_alphanumeric() && c != '_') {
                        usages.push(ResourceUsage {
                            file: path.clone(),
                            line: i + 1,
                            column: abs + 1,
                            syntax: pat.clone(),
                        });
                    }
                    off = abs + pat.len();
                }
            }
        }
    }
    usages
}

/// Detect dangling `R.<kind>.<name>` and `@<kind>/<name>` references with no declaration in `root`.
pub fn missing_resource_refs(root: &Path) -> Vec<MissingResource> {
    let decls = scan_all_resource_decls(root);
    let known: std::collections::HashSet<(String, String)> =
        decls.into_iter().map(|d| (d.kind, d.name)).collect();
    let mut files = Vec::new();
    walk_project_files(root, &mut files);
    let mut missing = Vec::new();
    for path in files {
        let Some(ext) = path.extension().and_then(|e| e.to_str()) else { continue };
        if !matches!(ext.to_ascii_lowercase().as_str(), "kt" | "java" | "xml") {
            continue;
        }
        let Ok(text) = fs::read_to_string(&path) else { continue };
        for (i, line) in text.lines().enumerate() {
            for kind in ANDROID_RES_KINDS {
                for prefix in [format!("R.{kind}."), format!("@{kind}/")] {
                    let mut off = 0usize;
                    while let Some(rel) = line[off..].find(&prefix) {
                        let start = off + rel + prefix.len();
                        let name: String = line[start..]
                            .chars()
                            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                            .collect();
                        if !name.is_empty() && !known.contains(&((*kind).to_string(), name.clone())) {
                            missing.push(MissingResource {
                                kind: (*kind).to_string(),
                                name,
                                file: path.clone(),
                                line: i + 1,
                            });
                        }
                        off = start;
                    }
                }
            }
        }
    }
    missing
}

/// Plan a safe rename of Android resource `(kind, old_name)` -> `new_name` across
/// declarations, references, and file-based resources (`drawable`/`layout`).
pub fn plan_resource_rename(
    root: &Path,
    kind: &str,
    old_name: &str,
    new_name: &str,
) -> Result<ResourceRenamePlan, String> {
    if !ANDROID_RES_KINDS.contains(&kind) {
        return Err(format!("Unsupported resource kind '{kind}'."));
    }
    let valid_new = !new_name.is_empty()
        && new_name.chars().next().is_some_and(|c| c.is_ascii_lowercase())
        && new_name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
    if !valid_new {
        return Err(format!(
            "Invalid Android resource name '{new_name}': must match [a-z][a-z0-9_]*."
        ));
    }
    let mut edits = Vec::new();
    let mut file_renames = Vec::new();
    for d in find_resource_declarations(root, kind, old_name) {
        if matches!(kind, "drawable" | "layout") {
            if let Some(ext) = d.file.extension().and_then(|e| e.to_str()) {
                file_renames.push((d.file.clone(), d.file.with_file_name(format!("{new_name}.{ext}"))));
            }
        } else if kind == "id" {
            edits.push(ResourceRenameEdit {
                file: d.file,
                line: d.line,
                old_text: format!("@+id/{old_name}"),
                new_text: format!("@+id/{new_name}"),
            });
        } else {
            edits.push(ResourceRenameEdit {
                file: d.file,
                line: d.line,
                old_text: format!("name=\"{old_name}\""),
                new_text: format!("name=\"{new_name}\""),
            });
        }
    }
    for u in find_resource_usages(root, kind, old_name) {
        let new_text = if u.syntax.starts_with("R.") {
            format!("R.{kind}.{new_name}")
        } else {
            format!("@{kind}/{new_name}")
        };
        edits.push(ResourceRenameEdit {
            file: u.file,
            line: u.line,
            old_text: u.syntax,
            new_text,
        });
    }
    Ok(ResourceRenamePlan {
        kind: kind.to_string(),
        old_name: old_name.to_string(),
        new_name: new_name.to_string(),
        edits,
        file_renames,
    })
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

    #[test]
    fn generalized_resources_lookup_qualifiers_missing_completion_and_rename() {
        let root = std::env::temp_dir().join(format!("rstudio-res-gen-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("app/src/main/res/values")).unwrap();
        fs::create_dir_all(root.join("app/src/main/res/values-night")).unwrap();
        fs::create_dir_all(root.join("app/src/main/res/values-fr")).unwrap();
        fs::create_dir_all(root.join("app/src/main/res/layout")).unwrap();
        fs::create_dir_all(root.join("app/src/main/java/com/ex")).unwrap();
        fs::write(root.join("app/src/main/res/values/strings.xml"), "<resources><string name=\"app_title\">Hi</string></resources>\n").unwrap();
        fs::write(root.join("app/src/main/res/values-fr/strings.xml"), "<resources><string name=\"app_title\">Salut</string></resources>\n").unwrap();
        fs::write(root.join("app/src/main/res/values-night/colors.xml"), "<resources><color name=\"surface\">#111</color></resources>\n").unwrap();
        fs::write(root.join("app/src/main/res/layout/activity_main.xml"), "<FrameLayout android:id=\"@+id/root\" android:background=\"@color/surface\" />\n").unwrap();
        fs::write(root.join("app/src/main/java/com/ex/Main.kt"), "val a = R.string.app_title\nval b = R.layout.activity_main\nval c = R.color.nope\n").unwrap();

        assert_eq!(resource_ref_at("val a = R.color.surface", 18), Some(("color".into(), "surface".into())));
        assert_eq!(resource_ref_at("android:id=\"@+id/root\"", 18), Some(("id".into(), "root".into())));

        let decls = find_resource_declarations(&root, "string", "app_title");
        assert_eq!(decls.len(), 2);
        assert!(decls.iter().any(|d| d.qualifier == "values-fr"));

        assert_eq!(complete_resources(&root, "string", "app_"), vec!["app_title"]);
        assert_eq!(find_resource_usages(&root, "color", "surface").len(), 1);
        let missing = missing_resource_refs(&root);
        assert_eq!(missing.len(), 1);
        assert_eq!((missing[0].kind.as_str(), missing[0].name.as_str()), ("color", "nope"));

        assert!(plan_resource_rename(&root, "string", "app_title", "BadName").is_err());
        let plan = plan_resource_rename(&root, "layout", "activity_main", "main_screen").unwrap();
        assert_eq!(plan.file_renames.len(), 1);
        assert_eq!(plan.edits.len(), 1);
        let _ = fs::remove_dir_all(&root);
    }
}
