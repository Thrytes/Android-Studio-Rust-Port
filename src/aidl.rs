//! AIDL authoring support: parcelable and interface parsing, cross-source-root
//! import resolution, generated binder paths and field validation.
//!
//! An AIDL project may have several source roots (`src/main/aidl`, a library's
//! own `aidl`, build variants, ...), so an import stays a package-qualified name
//! until a root is chosen. Resolution here is pure: it returns the first
//! candidate path in root order without touching the disk, leaving existence
//! checks and diagnostics to the caller.
//!
//! Everything is line/string based and std only, so the module compiles and
//! tests as its own crate root.

/// A parsed `parcelable` declaration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parcelable {
    pub name: String,
    pub package: String,
    /// Fields as `(type, name)`, in declaration order.
    pub fields: Vec<(String, String)>,
}

/// Field types the AIDL compiler accepts without an import.
const BUILTIN_TYPES: &[&str] = &[
    "int",
    "long",
    "float",
    "double",
    "boolean",
    "String",
    "CharSequence",
    "List<String>",
];

/// Parse the first `parcelable` declaration in `text`.
///
/// The package is optional (empty when no `package` line is present) because
/// callers also parse fragments and previews; only a missing parcelable makes
/// this return `None`. A `parcelable User;` declaration is kept with no fields.
pub fn parse_parcelable(text: &str) -> Option<Parcelable> {
    let package = package_of(text);
    let keyword = find_word(text, "parcelable")?;
    let (name, after_name) = identifier_after(text, keyword + "parcelable".len())?;
    // Only a `{` directly after the name starts a field list; otherwise this is
    // an opaque declaration and a later brace (an interface) must not be eaten.
    let fields = if text[after_name..].trim_start().starts_with('{') {
        braced_body(text, after_name)
            .map(|(body, _)| parse_fields(body))
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    Some(Parcelable {
        name,
        package,
        fields,
    })
}

/// `(return type, method name)` for every method of every interface in `text`.
///
/// The parameter list is irrelevant to the caller's outline, so only the
/// signature before `(` is kept. Results are sorted by method name so the
/// output does not depend on declaration order.
pub fn parse_interface(text: &str) -> Vec<(String, String)> {
    let mut methods = Vec::new();
    let mut from = 0;
    while let Some(offset) = find_word(&text[from..], "interface") {
        let keyword = from + offset;
        let Some((_, after_name)) = identifier_after(text, keyword + "interface".len()) else {
            from = keyword + "interface".len();
            continue;
        };
        match braced_body(text, after_name) {
            Some((body, after_body)) => {
                parse_methods(body, &mut methods);
                from = after_body;
            }
            None => from = after_name,
        }
    }
    methods.sort_by(|a, b| a.1.cmp(&b.1));
    methods
}

/// Resolve `import ... .<symbol>;` to the first candidate path in `source_roots`.
///
/// Roots are ordered by precedence, so the first one wins. No `exists` check is
/// done here: a caller that needs to know whether the file is real can test the
/// returned path, and a caller that only previews the import gets a stable
/// answer even on a machine without the sources.
pub fn resolve_import(text: &str, symbol: &str, source_roots: &[String]) -> Option<String> {
    if symbol.is_empty() {
        return None;
    }
    let suffix = format!(".{symbol}");
    let import = text.lines().find_map(|line| {
        let rest = line.trim().strip_prefix("import")?;
        // Reject identifiers like `important` that merely start with "import".
        if !rest.starts_with(char::is_whitespace) {
            return None;
        }
        let path = rest.trim().trim_end_matches(';').trim();
        (path == symbol || path.ends_with(&suffix)).then_some(path)
    })?;
    let package = import.rsplit_once('.').map_or("", |(package, _)| package);
    let relative = if package.is_empty() {
        format!("{symbol}.aidl")
    } else {
        format!("{}/{symbol}.aidl", package.replace('.', "/"))
    };
    source_roots.iter().find_map(|root| {
        let root = root.trim_end_matches(|c: char| c == '/' || c == '\\');
        (!root.is_empty()).then(|| format!("{root}/{relative}"))
    })
}

/// Java binder path generated for an AIDL type, always with forward slashes.
pub fn generated_path(package: &str, name: &str, module: &str) -> String {
    let package_path = package.replace('.', "/");
    if package_path.is_empty() {
        format!("{module}/build/generated/aidl_source_output_dir/debug/out/{name}.java")
    } else {
        format!(
            "{module}/build/generated/aidl_source_output_dir/debug/out/{package_path}/{name}.java"
        )
    }
}

/// Check that every parcelable field uses a builtin or imported AIDL type.
///
/// Imported types are dotted (`com.other.Address`, `List<com.other.Tag>`), which
/// is what distinguishes them from an unsupported primitive such as `byte`.
pub fn validate(parcelable: &Parcelable) -> Result<(), String> {
    for (field_type, field_name) in &parcelable.fields {
        if !is_supported_type(field_type) {
            return Err(format!(
                "{}: field `{}` has unsupported type `{}`",
                parcelable.name, field_name, field_type
            ));
        }
    }
    Ok(())
}

/// One-line label such as `User (com.app): 2 field(s)`.
pub fn summary(parcelable: &Parcelable) -> String {
    format!(
        "{} ({}): {} field(s)",
        parcelable.name,
        parcelable.package,
        parcelable.fields.len()
    )
}

/// Builtin AIDL types plus any imported type, which is dotted by convention.
fn is_supported_type(field_type: &str) -> bool {
    BUILTIN_TYPES.contains(&field_type) || field_type.contains('.')
}

/// Package declared by `package com.app;`, empty when absent.
fn package_of(text: &str) -> String {
    let Some(start) = find_word(text, "package") else {
        return String::new();
    };
    let rest = &text[start + "package".len()..];
    rest.split(';').next().unwrap_or("").trim().to_string()
}

/// Byte index of the first whole-word occurrence of `word`.
///
/// Word boundaries matter because `parcelable` also occurs inside identifiers
/// such as `MyParcelable`.
fn find_word(text: &str, word: &str) -> Option<usize> {
    let mut from = 0;
    while let Some(offset) = text[from..].find(word) {
        let start = from + offset;
        let end = start + word.len();
        let before_ok = text[..start]
            .chars()
            .next_back()
            .map_or(true, |c| !is_ident_char(c));
        let after_ok = text[end..]
            .chars()
            .next()
            .map_or(true, |c| !is_ident_char(c));
        if before_ok && after_ok {
            return Some(start);
        }
        from = end;
    }
    None
}

fn is_ident_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Identifier after `start`, with the index just past it.
fn identifier_after(text: &str, start: usize) -> Option<(String, usize)> {
    let rest = &text[start..];
    let trimmed = rest.trim_start();
    let skipped = rest.len() - trimmed.len();
    let end = trimmed
        .find(|c: char| !is_ident_char(c))
        .unwrap_or(trimmed.len());
    if end == 0 {
        return None;
    }
    Some((trimmed[..end].to_string(), start + skipped + end))
}

/// Body between the first `{` at or after `start` and its matching `}`, plus the
/// index just past the closing brace.
fn braced_body(text: &str, start: usize) -> Option<(&str, usize)> {
    let open = start + text[start..].find('{')?;
    let mut depth = 0usize;
    for (offset, c) in text[open..].char_indices() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some((&text[open + 1..open + offset], open + offset + 1));
                }
            }
            _ => {}
        }
    }
    None
}

/// `(type, name)` pairs from a parcelable body.
fn parse_fields(body: &str) -> Vec<(String, String)> {
    body.split(';')
        .filter_map(|field| {
            let field = field.trim();
            if field.is_empty() {
                return None;
            }
            // The last token is the name; keeping the rest whole preserves
            // generic types such as `List<String>`.
            let (field_type, name) = field.rsplit_once(|c: char| c.is_whitespace())?;
            let (field_type, name) = (field_type.trim(), name.trim());
            (!field_type.is_empty() && !name.is_empty())
                .then(|| (field_type.to_string(), name.to_string()))
        })
        .collect()
}

/// Collect `(return type, method name)` from one interface body.
fn parse_methods(body: &str, methods: &mut Vec<(String, String)>) {
    for statement in body.split(';') {
        let statement = statement.trim();
        let Some(open) = statement.find('(') else {
            continue;
        };
        let signature = statement[..open].trim();
        // `oneway` is a dispatch modifier, not part of the return type.
        let signature = signature
            .strip_prefix("oneway ")
            .map_or(signature, str::trim_start);
        let Some((return_type, name)) = signature.rsplit_once(|c: char| c.is_whitespace()) else {
            continue;
        };
        let name = name.trim();
        if !name.is_empty() {
            methods.push((return_type.trim().to_string(), name.to_string()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const USER: &str =
        "package com.app;\n\nparcelable User {\n    String name;\n    int age;\n}\n";

    #[test]
    fn parses_a_parcelable_with_package_and_fields() {
        let parcelable = parse_parcelable(USER).expect("parcelable");
        assert_eq!(parcelable.name, "User");
        assert_eq!(parcelable.package, "com.app");
        assert_eq!(
            parcelable.fields,
            vec![
                ("String".to_string(), "name".to_string()),
                ("int".to_string(), "age".to_string()),
            ]
        );
    }

    #[test]
    fn parses_a_parcelable_without_a_package() {
        let parcelable = parse_parcelable("parcelable Note { long id; }").expect("parcelable");
        assert_eq!(parcelable.name, "Note");
        assert_eq!(parcelable.package, "");
        assert_eq!(
            parcelable.fields,
            vec![("long".to_string(), "id".to_string())]
        );
    }

    #[test]
    fn returns_none_when_there_is_no_parcelable() {
        let text = "package com.app;\ninterface ICalc { int add(int a, int b); }\n";
        assert_eq!(parse_parcelable(text), None);
    }

    #[test]
    fn parses_interface_methods_sorted_by_name() {
        let text = "package com.app;\ninterface ICalc {\n    int add(int a, int b);\n    String name();\n}\n";
        assert_eq!(
            parse_interface(text),
            vec![
                ("int".to_string(), "add".to_string()),
                ("String".to_string(), "name".to_string()),
            ]
        );
    }

    #[test]
    fn resolves_an_import_against_the_first_source_root() {
        let text = "package com.app;\nimport com.other.User;\n";
        let roots = vec!["src/main/aidl".to_string(), "lib/aidl".to_string()];
        assert_eq!(
            resolve_import(text, "User", &roots).as_deref(),
            Some("src/main/aidl/com/other/User.aidl")
        );
    }

    #[test]
    fn returns_none_when_the_import_is_missing() {
        let text = "package com.app;\nimport com.other.User;\n";
        let roots = vec!["src/main/aidl".to_string()];
        assert_eq!(resolve_import(text, "Order", &roots), None);
        assert_eq!(resolve_import(text, "User", &[]), None);
    }

    #[test]
    fn builds_the_generated_binder_path() {
        assert_eq!(
            generated_path("com.app", "User", "app"),
            "app/build/generated/aidl_source_output_dir/debug/out/com/app/User.java"
        );
        assert_eq!(
            generated_path("", "User", "app"),
            "app/build/generated/aidl_source_output_dir/debug/out/User.java"
        );
    }

    #[test]
    fn validates_supported_and_imported_field_types() {
        let parcelable = Parcelable {
            name: "User".to_string(),
            package: "com.app".to_string(),
            fields: vec![
                ("int".to_string(), "age".to_string()),
                ("String".to_string(), "name".to_string()),
                ("List<String>".to_string(), "tags".to_string()),
                ("com.other.Address".to_string(), "address".to_string()),
            ],
        };
        assert_eq!(validate(&parcelable), Ok(()));
    }

    #[test]
    fn validate_names_the_field_with_an_unsupported_type() {
        let parcelable = Parcelable {
            name: "User".to_string(),
            package: "com.app".to_string(),
            fields: vec![("byte".to_string(), "flags".to_string())],
        };
        let error = validate(&parcelable).expect_err("byte is unsupported");
        assert!(
            error.contains("flags"),
            "error should name the field: {error}"
        );
    }

    #[test]
    fn summarizes_a_parcelable() {
        let parcelable = parse_parcelable(USER).expect("parcelable");
        assert_eq!(summary(&parcelable), "User (com.app): 2 field(s)");
    }

    #[test]
    fn empty_text_yields_no_declarations() {
        assert_eq!(parse_parcelable(""), None);
        assert!(parse_interface("").is_empty());
        assert_eq!(
            resolve_import("", "User", &["src/main/aidl".to_string()]),
            None
        );
    }
}
