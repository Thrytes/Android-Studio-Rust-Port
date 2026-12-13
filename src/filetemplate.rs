//! Custom file templates.
//!
//! A template is plain text with `${NAME}` placeholders and an optional
//! `# name = Activity` header. This module parses that text, validates and
//! renders it, and works out where the generated Kotlin file belongs.

/// Default template name used when the text has no `# name = ...` header.
const DEFAULT_NAME: &str = "Template";

/// A parsed file template.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Template {
    /// Template name, from the header or `DEFAULT_NAME`.
    pub name: String,
    /// Body text with the header line removed.
    pub text: String,
    /// `${...}` placeholders in first-seen order, without duplicates.
    pub fields: Vec<String>,
}

/// Parse a template.
///
/// The first line may be a `# name = Activity` header; everything after it is
/// the body. Without a header the whole text is the body and the name falls
/// back to `DEFAULT_NAME`.
pub fn parse(text: &str) -> Template {
    let (first, rest) = text.split_once('\n').unwrap_or((text, ""));
    let header = first.trim().strip_prefix("# name =").map(|name| name.trim());
    let (name, body) = match header {
        Some(name) if !name.is_empty() => (name.to_string(), rest),
        // Not a header: keep the original text so the first line stays in the body.
        _ => (DEFAULT_NAME.to_string(), text),
    };
    let fields = collect_fields(body);
    Template {
        name,
        text: body.to_string(),
        fields,
    }
}

/// Render a template with the supplied field values.
///
/// Returns an error naming the first field that has no value.
pub fn render(template: &Template, values: &[(String, String)]) -> Result<String, String> {
    for field in &template.fields {
        if !values.iter().any(|(key, _)| key == field) {
            return Err(format!("missing value for field: {}", field));
        }
    }
    Ok(replace_placeholders(&template.text, values))
}

/// Ensure the text declares `package <package>`.
///
/// An existing package declaration is left untouched; otherwise the
/// declaration is prepended with a blank line separator.
pub fn with_package(text: &str, package: &str) -> String {
    if has_package_declaration(text) {
        return text.to_string();
    }
    format!("package {}\n\n{}", package, text)
}

/// Path of the generated Kotlin file: `<root>/<package path>/<Name>.kt`.
pub fn file_path(package: &str, name: &str, source_root: &str) -> String {
    let root = source_root.trim_end_matches(|c| c == '/' || c == '\\');
    let package_path = package.replace('.', "/");
    match (root.is_empty(), package_path.is_empty()) {
        (true, true) => format!("{}.kt", name),
        (true, false) => format!("{}/{}.kt", package_path, name),
        (false, true) => format!("{}/{}.kt", root, name),
        (false, false) => format!("{}/{}/{}.kt", root, package_path, name),
    }
}

/// Check that a template name is a PascalCase identifier (for example `Activity`).
pub fn validate_name(name: &str) -> Result<(), String> {
    let first = match name.chars().next() {
        Some(first) => first,
        None => return Err("template name is empty; expected PascalCase identifier".to_string()),
    };
    if !first.is_uppercase() {
        return Err(format!(
            "invalid template name '{}': must start with an uppercase letter",
            name
        ));
    }
    if let Some(bad) = name.chars().find(|c| !c.is_alphanumeric()) {
        return Err(format!(
            "invalid template name '{}': character '{}' is not allowed",
            name, bad
        ));
    }
    Ok(())
}

/// Short human-readable description, e.g. `Activity: 2 field(s)`.
pub fn summary(template: &Template) -> String {
    format!("{}: {} field(s)", template.name, template.fields.len())
}

/// Collect `${...}` placeholders in first-seen order, skipping empty ones.
fn collect_fields(text: &str) -> Vec<String> {
    let mut fields: Vec<String> = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0;
    while i + 1 < bytes.len() {
        if bytes[i] == b'$' && bytes[i + 1] == b'{' {
            if let Some(len) = text[i + 2..].find('}') {
                let field = &text[i + 2..i + 2 + len];
                // `${}` is not a field, and duplicates keep their first position.
                if !field.is_empty() && !fields.iter().any(|known| known == field) {
                    fields.push(field.to_string());
                }
                i += 2 + len + 1;
                continue;
            }
        }
        i += 1;
    }
    fields
}

/// Replace placeholders in a single pass.
///
/// A single pass matters: a value that itself contains `${...}` must be
/// inserted literally, not expanded again.
fn replace_placeholders(text: &str, values: &[(String, String)]) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("${") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        match after.find('}') {
            Some(end) => {
                let field = &after[..end];
                match values.iter().find(|(key, _)| key == field) {
                    Some((_, value)) => out.push_str(value),
                    // Keep placeholders that parse() did not treat as fields (e.g. `${}`).
                    None => out.push_str(&rest[start..start + 2 + end + 1]),
                }
                rest = &after[end + 1..];
            }
            None => {
                // Unclosed `${`: the remainder is literal text.
                out.push_str(&rest[start..]);
                return out;
            }
        }
    }
    out.push_str(rest);
    out
}

/// Whether the text already contains a real `package ...` line.
fn has_package_declaration(text: &str) -> bool {
    text.lines().any(|line| {
        let line = line.trim_start();
        if line.starts_with("//") {
            return false;
        }
        match line.strip_prefix("package ") {
            Some(rest) => rest
                .chars()
                .next()
                .map_or(false, |c| c.is_alphanumeric() || c == '_'),
            None => false,
        }
    })
}

/// Starter content for a newly created file at `path` inside `project`.
///
/// The file name decides the template: Kotlin/Java get a package declaration
/// derived from the source-set path plus a class named after the file, XML
/// values files get a resources skeleton and everything else starts empty.
pub fn template_for(path: &std::path::Path, project: &std::path::Path) -> String {
    let extension = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    let package = package_of(path, project);
    let package_line = if package.is_empty() {
        String::new()
    } else {
        format!("package {package}\n\n")
    };
    match extension.as_str() {
        "kt" => format!("{package_line}class {stem} {{\n}}\n"),
        "java" => format!("{package_line}public class {stem} {{\n}}\n"),
        "xml" => {
            let normalized = path.to_string_lossy().replace('\\', "/");
            if normalized.contains("/res/values") {
                "<resources>\n</resources>\n".to_string()
            } else if normalized.contains("/res/") {
                "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<LinearLayout\n    xmlns:android=\"http://schemas.android.com/apk/res/android\"\n    android:layout_width=\"match_parent\"\n    android:layout_height=\"match_parent\">\n</LinearLayout>\n".to_string()
            } else {
                "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n".to_string()
            }
        }
        "kts" | "gradle" => format!("// {stem}\n"),
        "md" => format!("# {stem}\n"),
        _ => String::new(),
    }
}

/// Package name derived from the directory after `java/` or `kotlin/`.
fn package_of(path: &std::path::Path, project: &std::path::Path) -> String {
    let Ok(relative) = path.strip_prefix(project) else {
        return String::new();
    };
    let segments: Vec<String> = relative
        .parent()
        .map(|parent| {
            parent
                .components()
                .map(|c| c.as_os_str().to_string_lossy().to_string())
                .collect()
        })
        .unwrap_or_default();
    let start = segments
        .iter()
        .rposition(|s| s == "java" || s == "kotlin")
        .map(|index| index + 1)
        .unwrap_or(segments.len());
    segments[start..].join(".")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_with_name_header() {
        let template = parse("# name = Activity\npackage ${PACKAGE}\n\nclass ${NAME}");
        assert_eq!(template.name, "Activity");
        assert_eq!(template.text, "package ${PACKAGE}\n\nclass ${NAME}");
        assert_eq!(template.fields, vec!["PACKAGE", "NAME"]);
    }

    #[test]
    fn parse_without_header_uses_default_name() {
        let template = parse("class ${NAME}\n");
        assert_eq!(template.name, "Template");
        assert_eq!(template.text, "class ${NAME}\n");
        assert_eq!(template.fields, vec!["NAME"]);
    }

    #[test]
    fn fields_keep_first_seen_order_without_duplicates() {
        let template = parse("${ONE} ${TWO} ${ONE} ${THREE} ${TWO}");
        assert_eq!(template.fields, vec!["ONE", "TWO", "THREE"]);
    }

    #[test]
    fn render_replaces_every_placeholder() {
        let template = parse("# name = Activity\nclass ${NAME} {}\n// ${NAME} again");
        let values = vec![("NAME".to_string(), "MainActivity".to_string())];
        assert_eq!(
            render(&template, &values).unwrap(),
            "class MainActivity {}\n// MainActivity again"
        );
    }

    #[test]
    fn render_missing_field_is_err_naming_it() {
        let template = parse("${FIRST} ${SECOND}");
        let err = render(
            &template,
            &[("SECOND".to_string(), "second".to_string())],
        )
        .unwrap_err();
        assert!(err.contains("FIRST"), "error was: {}", err);
    }

    #[test]
    fn with_package_inserts_declaration() {
        assert_eq!(
            with_package("class Activity", "com.example.app"),
            "package com.example.app\n\nclass Activity"
        );
    }

    #[test]
    fn with_package_keeps_existing_declaration() {
        let text = "package com.other\n\nclass Activity";
        assert_eq!(with_package(text, "com.example.app"), text);
    }

    #[test]
    fn file_path_joins_package_and_name() {
        assert_eq!(
            file_path("com.example.app", "MainActivity", "src/main/kotlin"),
            "src/main/kotlin/com/example/app/MainActivity.kt"
        );
        assert_eq!(file_path("", "MainActivity", "src/"), "src/MainActivity.kt");
    }

    #[test]
    fn validate_name_accepts_pascal_case() {
        assert!(validate_name("Activity").is_ok());
        assert!(validate_name("MainActivity2").is_ok());
    }

    #[test]
    fn validate_name_rejects_bad_identifiers() {
        for bad in ["", "activity", "Main Activity", "Main_Activity", "1Activity"] {
            assert!(
                validate_name(bad).is_err(),
                "expected {:?} to be rejected",
                bad
            );
        }
    }

    #[test]
    fn summary_counts_fields() {
        let template = parse("# name = Activity\n${A} ${B} ${A}");
        assert_eq!(summary(&template), "Activity: 2 field(s)");
    }

    #[test]
    fn template_with_no_fields_renders_unchanged() {
        let template = parse("# name = Plain\nclass Plain");
        assert!(template.fields.is_empty());
        assert_eq!(render(&template, &[]).unwrap(), "class Plain");
        assert_eq!(summary(&template), "Plain: 0 field(s)");
    }
}
