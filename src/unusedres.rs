//! Unused Android resource detection.
//!
//! A resource is declared either as a value entry in `res/values*/` XML
//! (`<string name="...">`, `<color>`, `<dimen>`, `<style>`) or as a whole file
//! such as `res/drawable/icon.png`. It is used when some file references it as
//! `@kind/name` (XML) or `R.kind.name` (Java/Kotlin); both spellings denote the
//! same identifier.
//!
//! Not every unreferenced resource is dead: `translatable="false"` marks a
//! brand or format string that is intentionally not translated, and lint's
//! `tools:keep` list in `res/raw/keep.xml` marks resources kept on purpose.
//! Both are excluded from [`unused`].
//!
//! This module is std-only and self-contained so it can be compiled and
//! tested on its own (`rustc --test src/unusedres.rs`).

use std::collections::BTreeSet;

/// One declared Android resource.
///
/// `line` is 1-based for a value entry and 0 for a whole-file resource, which
/// has no meaningful line inside the file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResourceDecl {
    pub kind: String,
    pub name: String,
    pub path: String,
    pub line: usize,
}

/// Every declared resource, sorted by kind, name, path and line.
pub fn declarations(files: &[(String, &str)]) -> Vec<ResourceDecl> {
    entries(files)
        .into_iter()
        .map(|entry| entry.decl)
        .collect()
}

/// Every `@kind/name` and `R.kind.name` token, deduplicated and sorted.
///
/// Tokens keep the spelling they had in the source; [`unused`] normalizes both
/// spellings to the same resource identity.
pub fn references(files: &[(String, &str)]) -> Vec<String> {
    let mut tokens = BTreeSet::new();
    for (_, text) in files {
        at_references(text, &mut tokens);
        r_references(text, &mut tokens);
    }
    tokens.into_iter().collect()
}

/// Declared resources that nothing references.
///
/// One row per resource identity: a string declared in `values` and several
/// `values-*` files is reported once, at its first sorted declaration.
pub fn unused(files: &[(String, &str)]) -> Vec<ResourceDecl> {
    let referenced: BTreeSet<(String, String)> = references(files)
        .iter()
        .filter_map(|token| reference_key(token))
        .collect();
    let patterns = keep_patterns(files);
    let all = entries(files);
    // `translatable="false"` on any configuration marks the whole resource
    // intentional; qualified copies often omit the attribute.
    let intentional: BTreeSet<(String, String)> = all
        .iter()
        .filter(|entry| entry.translatable_false)
        .map(|entry| (entry.decl.kind.clone(), entry.decl.name.clone()))
        .collect();
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for entry in all {
        let key = (entry.decl.kind.clone(), entry.decl.name.clone());
        if referenced.contains(&key) || intentional.contains(&key) {
            continue;
        }
        if kept(&patterns, &key.0, &key.1) {
            continue;
        }
        // One row per resource, at the first sorted declaration.
        if seen.insert(key) {
            out.push(entry.decl);
        }
    }
    out
}

/// Declarations reachable from `src/main/` or `src/<variant>/` only.
///
/// Source-set names are compared case-insensitively because Windows paths may
/// arrive with any casing. A combined set such as `freeDebug` is matched by
/// its exact name; the caller decides whether it also implies `free`/`debug`.
pub fn variant_reachable(files: &[(String, &str)], variant: &str) -> Vec<ResourceDecl> {
    let reachable: Vec<(String, &str)> = files
        .iter()
        .filter(|(path, _)| reachable_in_variant(path, variant))
        .cloned()
        .collect();
    declarations(&reachable)
}

/// `12 resource(s), 3 unused` for a status line.
pub fn summary(decls: &[ResourceDecl], unused: &[ResourceDecl]) -> String {
    format!("{} resource(s), {} unused", decls.len(), unused.len())
}

/// One parsed value entry plus the attribute [`unused`] needs.
struct Entry {
    decl: ResourceDecl,
    translatable_false: bool,
}

/// Every declaration in `files`, with the attributes needed by [`unused`].
fn entries(files: &[(String, &str)]) -> Vec<Entry> {
    let mut out = Vec::new();
    for (path, text) in files {
        let Some((folder, file)) = res_file(path) else {
            continue;
        };
        if folder_kind(folder) == "values" {
            if extension(file).is_some_and(|ext| ext.eq_ignore_ascii_case("xml")) {
                out.extend(value_entries(path, text));
            }
        } else if let Some(decl) = file_resource(path, folder, file) {
            out.push(Entry {
                decl,
                translatable_false: false,
            });
        }
    }
    // One stable order for every caller: identity first, then location.
    out.sort_by(|a, b| {
        a.decl
            .kind
            .cmp(&b.decl.kind)
            .then_with(|| a.decl.name.cmp(&b.decl.name))
            .then_with(|| a.decl.path.cmp(&b.decl.path))
            .then_with(|| a.decl.line.cmp(&b.decl.line))
    });
    out
}

/// Split a path on both separators, dropping empty and `.` segments.
fn segments(path: &str) -> Vec<&str> {
    path.split(|c| c == '/' || c == '\\')
        .filter(|segment| !segment.is_empty() && *segment != ".")
        .collect()
}

/// The `(folder, file)` pair directly under `res/`, if the path has one.
fn res_file(path: &str) -> Option<(&str, &str)> {
    let parts = segments(path);
    let index = parts.iter().position(|part| *part == "res")?;
    // Resources sit directly in their type folder; deeper nesting is some
    // other path that merely contains a `res` segment.
    if parts.len() != index + 3 {
        return None;
    }
    Some((parts[index + 1], parts[index + 2]))
}

/// The kind part of a `res/` folder: `values-night` -> `values`.
fn folder_kind(folder: &str) -> &str {
    folder.split('-').next().unwrap_or(folder)
}

/// Text after the last dot, or `None` when the file has no extension.
fn extension(file: &str) -> Option<&str> {
    file.rsplit_once('.').map(|(_, extension)| extension)
}

/// A whole-file resource such as `res/drawable/icon.png`.
fn file_resource(path: &str, folder: &str, file: &str) -> Option<ResourceDecl> {
    let kind = folder_kind(folder);
    // `values*` folders declare their entries, not the XML file itself.
    if kind == "values" {
        return None;
    }
    let (stem, extension) = file.rsplit_once('.')?;
    if !extension.eq_ignore_ascii_case("png") && !extension.eq_ignore_ascii_case("xml") {
        return None;
    }
    // `icon.9.png` is a nine-patch for the resource `icon`.
    let name = stem.strip_suffix(".9").unwrap_or(stem);
    if name.is_empty() {
        return None;
    }
    Some(ResourceDecl {
        kind: kind.to_string(),
        name: name.to_string(),
        path: path.to_string(),
        line: 0,
    })
}

/// Element names that declare a value resource.
const VALUE_TAGS: &[&str] = &["string", "color", "dimen", "style"];

/// Value entries of one `res/values*/` XML file, with 1-based lines.
fn value_entries(path: &str, text: &str) -> Vec<Entry> {
    let mut out = Vec::new();
    let mut pos = 0;
    let mut line = 1;
    while let Some(offset) = text[pos..].find('<') {
        let start = pos + offset;
        line += text[pos..start].matches('\n').count();
        // Comments may contain example tags; skip them whole.
        if text[start..].starts_with("<!--") {
            let Some(end) = text[start..].find("-->") else {
                break;
            };
            let next = start + end + "-->".len();
            line += text[start..next].matches('\n').count();
            pos = next;
            continue;
        }
        let Some(end) = text[start..].find('>') else {
            break;
        };
        let tag = &text[start + 1..start + end];
        if let Some(kind) = value_tag(tag) {
            if let Some(name) = attribute(tag, "name") {
                if !name.is_empty() {
                    out.push(Entry {
                        decl: ResourceDecl {
                            kind: kind.to_string(),
                            name: name.to_string(),
                            path: path.to_string(),
                            line,
                        },
                        translatable_false: attribute(tag, "translatable")
                            .is_some_and(|value| value.eq_ignore_ascii_case("false")),
                    });
                }
            }
        }
        pos = start + end + 1;
        line += text[start..pos].matches('\n').count();
    }
    out
}

/// The value element name at the start of a tag body, if it declares one.
fn value_tag(tag: &str) -> Option<&str> {
    let name = tag
        .split(|c: char| c.is_whitespace() || c == '/' || c == '>')
        .next()
        .unwrap_or("");
    VALUE_TAGS.iter().copied().find(|kind| *kind == name)
}

/// Value of attribute `name` in a tag body.
///
/// The attribute name must start a word, so `android:name` does not answer a
/// lookup for `name`.
fn attribute<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let mut from = 0;
    while let Some(offset) = tag[from..].find(name) {
        let start = from + offset;
        let before = tag[..start].chars().next_back();
        let after = tag[start + name.len()..].chars().next();
        if before.is_none_or(char::is_whitespace) && after == Some('=') {
            let rest = tag[start + name.len() + 1..].trim_start();
            let quote = rest.chars().next()?;
            if quote == '"' || quote == '\'' {
                let body = &rest[1..];
                return body.find(quote).map(|end| &body[..end]);
            }
        }
        from = start + name.len();
    }
    None
}

/// Characters that can appear in a resource kind.
fn is_kind_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// Characters that can appear in a resource name (styles contain dots).
fn is_name_char(c: char) -> bool {
    is_kind_char(c) || c == '.'
}

/// Collect `@kind/name` tokens from one text.
fn at_references(text: &str, out: &mut BTreeSet<String>) {
    let mut from = 0;
    while let Some(offset) = text[from..].find('@') {
        let at = from + offset;
        let mut rest = &text[at + 1..];
        // `@+id/x` creates an id; the `+` is not part of the identifier.
        if let Some(stripped) = rest.strip_prefix('+') {
            rest = stripped;
        }
        let kind_len = rest
            .find(|c: char| !is_kind_char(c))
            .unwrap_or(rest.len());
        let kind = &rest[..kind_len];
        if !kind.is_empty() {
            if let Some(after_slash) = rest[kind_len..].strip_prefix('/') {
                let name_len = after_slash
                    .find(|c: char| !is_name_char(c))
                    .unwrap_or(after_slash.len());
                let name = &after_slash[..name_len];
                if !name.is_empty() {
                    out.insert(format!("@{kind}/{name}"));
                }
            }
        }
        from = at + 1;
    }
}

/// Collect `R.kind.name` tokens from one text.
fn r_references(text: &str, out: &mut BTreeSet<String>) {
    let mut from = 0;
    while let Some(offset) = text[from..].find("R.") {
        let start = from + offset;
        // `SomeR.string.x` is a different class, not the generated `R`.
        if text[..start]
            .chars()
            .next_back()
            .is_some_and(is_name_char)
        {
            from = start + 2;
            continue;
        }
        let rest = &text[start + 2..];
        let kind_len = rest
            .find(|c: char| !is_kind_char(c))
            .unwrap_or(rest.len());
        let kind = &rest[..kind_len];
        if !kind.is_empty() {
            if let Some(after_dot) = rest[kind_len..].strip_prefix('.') {
                let name_len = after_dot
                    .find(|c: char| !is_name_char(c))
                    .unwrap_or(after_dot.len());
                let name = &after_dot[..name_len];
                if !name.is_empty() {
                    out.insert(format!("R.{kind}.{name}"));
                }
            }
        }
        from = start + 2;
    }
}

/// Split a reference token into the `(kind, name)` identity it denotes.
fn reference_key(token: &str) -> Option<(String, String)> {
    if let Some(rest) = token.strip_prefix('@') {
        let (kind, name) = rest.split_once('/')?;
        Some((kind.to_string(), name.to_string()))
    } else {
        let rest = token.strip_prefix("R.")?;
        let (kind, name) = rest.split_once('.')?;
        Some((kind.to_string(), name.to_string()))
    }
}

/// Patterns listed in `tools:keep` attributes, without the leading `@`.
fn keep_patterns(files: &[(String, &str)]) -> Vec<String> {
    let mut out = Vec::new();
    for (_, text) in files {
        let mut from = 0;
        while let Some(offset) = text[from..].find("tools:keep") {
            let start = from + offset;
            from = start + "tools:keep".len();
            let rest = text[from..].trim_start();
            let Some(rest) = rest.strip_prefix('=') else {
                continue;
            };
            let rest = rest.trim_start();
            let Some(quote) = rest.chars().next().filter(|c| *c == '"' || *c == '\'') else {
                continue;
            };
            let Some(end) = rest[1..].find(quote) else {
                continue;
            };
            for item in rest[1..1 + end].split(',') {
                let item = item.trim().trim_start_matches('@');
                if !item.is_empty() {
                    out.push(item.to_string());
                }
            }
        }
    }
    out
}

/// Does a `tools:keep` pattern cover this resource?
fn kept(patterns: &[String], kind: &str, name: &str) -> bool {
    patterns.iter().any(|pattern| {
        let Some((pattern_kind, pattern_name)) = pattern.split_once('/') else {
            return false;
        };
        pattern_kind == kind && glob(pattern_name, name)
    })
}

/// Wildcard match supporting `*`, as lint's keep lists allow (`@layout/main_*`).
fn glob(pattern: &str, text: &str) -> bool {
    let pattern: Vec<char> = pattern.chars().collect();
    let text: Vec<char> = text.chars().collect();
    let (mut p, mut t) = (0, 0);
    let mut star = None;
    let mut mark = 0;
    while t < text.len() {
        if p < pattern.len() && pattern[p] == text[t] {
            p += 1;
            t += 1;
        } else if p < pattern.len() && pattern[p] == '*' {
            star = Some(p);
            mark = t;
            p += 1;
        } else if let Some(star_pos) = star {
            // Backtrack: let the last `*` swallow one more character.
            p = star_pos + 1;
            mark += 1;
            t = mark;
        } else {
            return false;
        }
    }
    while p < pattern.len() && pattern[p] == '*' {
        p += 1;
    }
    p == pattern.len()
}

/// Is the file under `src/main/` or `src/<variant>/`?
fn reachable_in_variant(path: &str, variant: &str) -> bool {
    let parts = segments(path);
    for index in 0..parts.len().saturating_sub(1) {
        if parts[index].eq_ignore_ascii_case("src") {
            let set = parts[index + 1];
            if set.eq_ignore_ascii_case("main") || set.eq_ignore_ascii_case(variant) {
                return true;
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files<'a>(entries: &[(&str, &'a str)]) -> Vec<(String, &'a str)> {
        entries
            .iter()
            .map(|&(path, text)| (path.to_string(), text))
            .collect()
    }

    fn pairs(decls: &[ResourceDecl]) -> Vec<(&str, &str, usize)> {
        decls
            .iter()
            .map(|d| (d.kind.as_str(), d.name.as_str(), d.line))
            .collect()
    }

    #[test]
    fn declarations_read_value_entries_and_whole_files() {
        let input = files(&[
            (
                "app/src/main/res/values/strings.xml",
                "<resources>\n  <string name=\"hello\">Hello</string>\n  <color name=\"primary\">#ff0000</color>\n  <dimen name=\"gap\">8dp</dimen>\n  <style name=\"AppTheme\" parent=\"Base\" />\n</resources>\n",
            ),
            ("app/src/main/res/drawable/icon.png", ""),
            ("app/src/main/res/layout/main.xml", "<FrameLayout />"),
        ]);
        assert_eq!(
            pairs(&declarations(&input)),
            vec![
                ("color", "primary", 3),
                ("dimen", "gap", 4),
                ("drawable", "icon", 0),
                ("layout", "main", 0),
                ("string", "hello", 2),
                ("style", "AppTheme", 5),
            ]
        );
    }

    #[test]
    fn declarations_are_sorted_by_identity_then_location() {
        let input = files(&[
            ("res/values/b.xml", "<string name=\"zeta\">z</string>"),
            (
                "res/values/a.xml",
                "<string name=\"zeta\">z</string>\n<string name=\"alpha\">a</string>",
            ),
            ("res/drawable/z.png", ""),
            ("res/drawable/a.png", ""),
        ]);
        let decls = declarations(&input);
        let order: Vec<(&str, &str, &str)> = decls
            .iter()
            .map(|d| (d.kind.as_str(), d.name.as_str(), d.path.as_str()))
            .collect();
        assert_eq!(
            order,
            vec![
                ("drawable", "a", "res/drawable/a.png"),
                ("drawable", "z", "res/drawable/z.png"),
                ("string", "alpha", "res/values/a.xml"),
                ("string", "zeta", "res/values/a.xml"),
                ("string", "zeta", "res/values/b.xml"),
            ]
        );
    }

    #[test]
    fn resource_paths_accept_windows_separators_and_nine_patch() {
        let input = files(&[
            (r"app\src\main\res\drawable-hdpi\icon.9.png", ""),
            ("app/src/main/res/raw/notes.txt", "ignored"),
            (
                "app/src/main/res/values-night/colors.xml",
                "<color name=\"night_bg\">#000</color>",
            ),
        ]);
        assert_eq!(
            pairs(&declarations(&input)),
            vec![("color", "night_bg", 1), ("drawable", "icon", 0)]
        );
    }

    #[test]
    fn commented_and_array_tags_are_not_declarations() {
        let input = files(&[(
            "res/values/strings.xml",
            "<!-- <string name=\"commented\">x</string> -->\n<string-array name=\"items\"><item>a</item></string-array>\n<string name=\"real\">r</string>",
        )]);
        assert_eq!(pairs(&declarations(&input)), vec![("string", "real", 3)]);
    }

    #[test]
    fn references_find_at_and_r_tokens_once() {
        let input = files(&[(
            "app/src/main/java/Main.java",
            "setText(R.string.hello);\nint color = R.color.primary;\n// R.string.hello again\n@string/hello @drawable/icon @+id/button",
        )]);
        assert_eq!(
            references(&input),
            vec![
                "@drawable/icon",
                "@id/button",
                "@string/hello",
                "R.color.primary",
                "R.string.hello",
            ]
        );
    }

    #[test]
    fn unused_skips_referenced_resources() {
        let input = files(&[
            (
                "app/src/main/res/values/strings.xml",
                "<resources>\n  <string name=\"used\">u</string>\n  <string name=\"dead\">d</string>\n</resources>",
            ),
            (
                "app/src/main/java/Main.java",
                "String s = getString(R.string.used);",
            ),
        ]);
        assert_eq!(declarations(&input).len(), 2);
        assert_eq!(pairs(&unused(&input)), vec![("string", "dead", 3)]);
    }

    #[test]
    fn unused_keeps_untranslatable_strings() {
        let input = files(&[(
            "app/src/main/res/values/strings.xml",
            "<string name=\"brand\" translatable=\"false\">Brand</string>\n<string name=\"dead\">d</string>",
        )]);
        assert_eq!(pairs(&unused(&input)), vec![("string", "dead", 2)]);
    }

    #[test]
    fn unused_respects_tools_keep() {
        let input = files(&[
            (
                "app/src/main/res/values/strings.xml",
                "<string name=\"kept_string\">k</string>",
            ),
            ("app/src/main/res/layout/kept.xml", "<FrameLayout />"),
            (
                "app/src/main/res/raw/keep.xml",
                "<resources xmlns:tools=\"http://schemas.android.com/tools\" tools:keep=\"@string/kept_string,@layout/kept,@raw/keep\" />",
            ),
        ]);
        assert!(unused(&input).is_empty(), "{:?}", unused(&input));
    }

    #[test]
    fn variant_reachable_keeps_main_and_the_named_source_set() {
        let input = files(&[
            (
                "app/src/main/res/values/strings.xml",
                "<string name=\"main_only\">m</string>",
            ),
            (
                "app/src/free/res/values/strings.xml",
                "<string name=\"free_only\">f</string>",
            ),
            (
                "app/src/release/res/values/strings.xml",
                "<string name=\"release_only\">r</string>",
            ),
        ]);
        assert_eq!(
            pairs(&variant_reachable(&input, "FREE")),
            vec![("string", "free_only", 1), ("string", "main_only", 1)]
        );
    }

    #[test]
    fn summary_counts_declarations_and_unused() {
        let input = files(&[
            (
                "res/values/strings.xml",
                "<string name=\"used\">u</string>\n<string name=\"dead\">d</string>",
            ),
            ("res/drawable/icon.png", ""),
            ("res/layout/main.xml", "<FrameLayout />"),
            (
                "app/src/main/java/Main.java",
                "R.string.used; R.drawable.icon; R.layout.main;",
            ),
        ]);
        let all = declarations(&input);
        let dead = unused(&input);
        assert_eq!(all.len(), 4);
        assert_eq!(dead.len(), 1);
        assert_eq!(summary(&all, &dead), "4 resource(s), 1 unused");
    }

    #[test]
    fn empty_input_has_nothing() {
        assert!(declarations(&[]).is_empty());
        assert!(references(&[]).is_empty());
        assert!(unused(&[]).is_empty());
        assert!(variant_reachable(&[], "debug").is_empty());
        assert_eq!(summary(&[], &[]), "0 resource(s), 0 unused");
    }
}
