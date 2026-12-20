//! File type association management.
//!
//! Each extension maps to the editor that should open it. User associations
//! are kept as a flat list so they can be persisted without a map type:
//! [`associate`] dedupes and sorts, and lookups consult the user list before
//! the built-in defaults. Extensions are compared case-insensitively because
//! the IDE targets Windows, where `Main.XML` and `main.xml` are the same kind
//! of file. Everything here is std only and never panics on odd input.

/// Built-in associations used when the user has not overridden one.
///
/// One list feeds both [`defaults`] and [`editor_for`], so they cannot drift.
const DEFAULT_ASSOCIATIONS: [(&str, &str); 3] =
    [("java", "java"), ("kt", "kotlin"), ("xml", "xml")];

/// Lowercase extension of `path` without the dot, or `None` when it has none.
///
/// Both `/` and `\` are separators because paths arrive from Explorer, shells
/// and build logs alike. A leading dot marks a hidden file (`.gitignore`), not
/// an extension, and a trailing dot is ignored rather than yielding an empty
/// extension.
pub fn extension_of(path: &str) -> Option<String> {
    let name = path.rsplit(|c| c == '/' || c == '\\').next().unwrap_or(path);
    let dot = name.rfind('.')?;
    if dot == 0 || dot + 1 == name.len() {
        return None;
    }
    Some(name[dot + 1..].to_ascii_lowercase())
}

/// Built-in (extension, editor) associations.
pub fn defaults() -> Vec<(String, String)> {
    DEFAULT_ASSOCIATIONS
        .iter()
        .map(|(extension, editor)| (extension.to_string(), editor.to_string()))
        .collect()
}

/// Editor that should open `extension`, or `None` when nothing is associated.
///
/// User associations win over defaults. A leading dot is tolerated so callers
/// can pass either `xml` or `.xml`; the last user entry wins when the list
/// still holds duplicates from an older settings file.
pub fn editor_for(extension: &str, associations: &[(String, String)]) -> Option<String> {
    let wanted = extension.trim_start_matches('.').to_ascii_lowercase();
    if let Some((_, editor)) = associations
        .iter()
        .rev()
        .find(|(ext, _)| ext.eq_ignore_ascii_case(&wanted))
    {
        return Some(editor.clone());
    }
    DEFAULT_ASSOCIATIONS
        .iter()
        .find(|(ext, _)| ext.eq_ignore_ascii_case(&wanted))
        .map(|(_, editor)| (*editor).to_string())
}

/// Return `associations` with `extension` bound to `editor`.
///
/// Existing entries for the same extension are dropped first so the result
/// has one entry per extension (last call wins). The list stays sorted by
/// extension, which makes persisted settings stable and diff-friendly.
pub fn associate(
    associations: &[(String, String)],
    extension: &str,
    editor: &str,
) -> Vec<(String, String)> {
    let extension = extension.trim_start_matches('.').to_ascii_lowercase();
    let mut updated: Vec<(String, String)> = associations
        .iter()
        .filter(|(ext, _)| !ext.eq_ignore_ascii_case(&extension))
        .cloned()
        .collect();
    updated.push((extension, editor.to_string()));
    updated.sort_by(|a, b| a.0.cmp(&b.0));
    updated
}

/// Return `associations` without any entry for `extension`.
pub fn disassociate(
    associations: &[(String, String)],
    extension: &str,
) -> Vec<(String, String)> {
    let wanted = extension.trim_start_matches('.').to_ascii_lowercase();
    associations
        .iter()
        .filter(|(ext, _)| !ext.eq_ignore_ascii_case(&wanted))
        .cloned()
        .collect()
}

/// One-line description such as `3 association(s): xml, java, kt`.
///
/// Entry order is preserved; an empty list renders as `0 association(s)`.
pub fn summary(associations: &[(String, String)]) -> String {
    if associations.is_empty() {
        return "0 association(s)".to_string();
    }
    let extensions: Vec<&str> = associations
        .iter()
        .map(|(extension, _)| extension.as_str())
        .collect();
    format!(
        "{} association(s): {}",
        associations.len(),
        extensions.join(", ")
    )
}

/// Language extension the editor should use for `path`, when the user's
/// associations change how the file would be treated.
///
/// Only real overrides are returned: `kt -> kotlin` is the built-in default
/// and must not turn a `.kt` buffer into an unknown `kotlin` extension, while
/// `myext -> xml` makes the file behave like XML. The associated editor name
/// is canonicalised so `kotlin` means the same thing as `kt`.
pub fn language_override(path: &str, associations: &[(String, String)]) -> Option<String> {
    let extension = extension_of(path)?;
    let assigned = editor_for(&extension, associations)?;
    if editor_for(&extension, &[]) == Some(assigned.clone()) {
        return None;
    }
    Some(canonical(&assigned).to_string())
}

/// Extension the editor uses for a language name.
fn canonical(language: &str) -> &str {
    match language {
        "kotlin" => "kt",
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Shorthand for building association lists in tests.
    fn pairs(entries: &[(&str, &str)]) -> Vec<(String, String)> {
        entries
            .iter()
            .map(|(extension, editor)| (extension.to_string(), editor.to_string()))
            .collect()
    }

    #[test]
    fn extension_of_path() {
        assert_eq!(extension_of("Main.kt"), Some("kt".to_string()));
        assert_eq!(extension_of("activity_main.XML"), Some("xml".to_string()));
        assert_eq!(
            extension_of("app/src/main/java/com/example/Main.KT"),
            Some("kt".to_string())
        );
        assert_eq!(
            extension_of("C:\\repo\\res\\layout\\activity_main.xml"),
            Some("xml".to_string())
        );
        // Only the last dot counts.
        assert_eq!(extension_of("archive.tar.GZ"), Some("gz".to_string()));
    }

    #[test]
    fn extension_of_none() {
        assert_eq!(extension_of("Makefile"), None);
        assert_eq!(extension_of("notes."), None);
        assert_eq!(extension_of(".gitignore"), None);
        assert_eq!(extension_of("C:\\repo\\.env"), None);
        // A dot in a directory must not leak into the extension.
        assert_eq!(extension_of("v1.2.3/build"), None);
    }

    #[test]
    fn defaults_cover_core_editors() {
        let defaults = defaults();
        assert!(defaults.contains(&("kt".to_string(), "kotlin".to_string())));
        assert!(defaults.contains(&("java".to_string(), "java".to_string())));
        assert!(defaults.contains(&("xml".to_string(), "xml".to_string())));
    }

    #[test]
    fn editor_for_default() {
        assert_eq!(editor_for("xml", &[]), Some("xml".to_string()));
        assert_eq!(editor_for("kt", &[]), Some("kotlin".to_string()));
        assert_eq!(editor_for("java", &[]), Some("java".to_string()));
        // Extension lookup is case-insensitive and tolerates a leading dot.
        assert_eq!(editor_for("XML", &[]), Some("xml".to_string()));
        assert_eq!(editor_for(".kt", &[]), Some("kotlin".to_string()));
    }

    #[test]
    fn editor_for_user_override() {
        let associations = pairs(&[("xml", "layout-editor")]);
        assert_eq!(
            editor_for("xml", &associations),
            Some("layout-editor".to_string())
        );
        // User association wins even when written with different case.
        assert_eq!(
            editor_for("XML", &associations),
            Some("layout-editor".to_string())
        );
        // Unrelated extensions still fall back to defaults.
        assert_eq!(editor_for("kt", &associations), Some("kotlin".to_string()));
    }

    #[test]
    fn editor_for_unknown_is_none() {
        assert_eq!(editor_for("png", &[]), None);
        assert_eq!(editor_for("", &[]), None);
        assert_eq!(editor_for("png", &pairs(&[("xml", "xml")])), None);
    }

    #[test]
    fn associate_adds_and_sorts() {
        let associations = associate(&[], "xml", "xml");
        assert_eq!(associations, pairs(&[("xml", "xml")]));

        let associations = associate(&associations, "kt", "kotlin");
        assert_eq!(associations, pairs(&[("kt", "kotlin"), ("xml", "xml")]));

        // Custom extension can reuse an existing editor: reopen as XML.
        let associations = associate(&associations, "myext", "xml");
        assert_eq!(
            editor_for("myext", &associations),
            Some("xml".to_string())
        );
    }

    #[test]
    fn associate_dedupes_last_wins() {
        let associations = pairs(&[("kt", "old-kotlin"), ("xml", "xml")]);
        let associations = associate(&associations, "KT", "kotlin");
        assert_eq!(
            associations,
            pairs(&[("kt", "kotlin"), ("xml", "xml")])
        );
    }

    #[test]
    fn disassociate_removes_extension() {
        let associations = pairs(&[("java", "java"), ("kt", "kotlin"), ("xml", "xml")]);
        assert_eq!(
            disassociate(&associations, "kt"),
            pairs(&[("java", "java"), ("xml", "xml")])
        );
        // Matching is case-insensitive; unknown extensions are a no-op.
        assert_eq!(
            disassociate(&associations, "XML"),
            pairs(&[("java", "java"), ("kt", "kotlin")])
        );
        assert_eq!(disassociate(&associations, "png"), associations);
    }

    #[test]
    fn summary_lists_extensions() {
        let associations = pairs(&[("xml", "xml"), ("java", "java"), ("kt", "kotlin")]);
        assert_eq!(summary(&associations), "3 association(s): xml, java, kt");
        assert_eq!(
            summary(&pairs(&[("kt", "kotlin")])),
            "1 association(s): kt"
        );
    }

    #[test]
    fn empty_associations() {
        assert_eq!(summary(&[]), "0 association(s)");
        assert_eq!(disassociate(&[], "xml"), Vec::<(String, String)>::new());
        assert_eq!(editor_for("xml", &[]), Some("xml".to_string()));
        assert_eq!(
            associate(&[], "xml", "xml"),
            pairs(&[("xml", "xml")])
        );
    }

    #[test]
    fn custom_extension_takes_the_associated_language() {
        let associations = associate(&[], "myext", "xml");
        assert_eq!(
            language_override("res/layout/screen.myext", &associations),
            Some("xml".to_string())
        );
        // Unassociated and extension-less files keep their own kind.
        assert_eq!(language_override("notes.other", &associations), None);
        assert_eq!(language_override("Makefile", &associations), None);
    }

    #[test]
    fn default_association_is_not_an_override() {
        // kt already behaves as kotlin; the buffer must keep the "kt" extension.
        let associations = associate(&[], "kt", "kotlin");
        assert_eq!(language_override("Main.kt", &associations), None);
        // Changing a built-in extension is a real override.
        let associations = associate(&associations, "kt", "xml");
        assert_eq!(
            language_override("Main.kt", &associations),
            Some("xml".to_string())
        );
    }

    #[test]
    fn kotlin_editor_name_canonicalises_to_kt() {
        let associations = associate(&[], "kts", "kotlin");
        assert_eq!(
            language_override("build.gradle.kts", &associations),
            Some("kt".to_string())
        );
    }
}
