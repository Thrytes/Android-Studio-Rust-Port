//! Extract an inline Gradle dependency into a version catalog.
//!
//! Build scripts often declare a dependency directly, as in
//! `implementation("group:artifact:version")`. Moving that coordinate into
//! `gradle/libs.versions.toml` keeps the resolved version in one place. This
//! module parses the declaration, derives the catalog alias and accessor,
//! renders the catalog entry and rewrites the build script line.

/// Parse a quoted Gradle dependency declaration.
///
/// Returns `(configuration, module, version)` where `module` is
/// `group:artifact`. Both Kotlin (`implementation("g:a:v")`) and Groovy
/// (`implementation 'g:a:v'`) call styles are accepted. Lines without a
/// quoted coordinate, including commented-out lines, yield `None`.
pub fn parse_dependency(line: &str) -> Option<(String, String, String)> {
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.starts_with("//") {
        return None;
    }

    let (start, _, module, version) = find_quoted_coordinate(line, None)?;
    let configuration = configuration(&line[..start])?;
    Some((configuration, module, version))
}

/// Turn a module coordinate into its catalog alias.
///
/// `androidx.core:core-ktx` becomes `core-ktx`: the alias names the artifact,
/// not the group, which is what the catalog accessor is built from.
pub fn alias(module: &str) -> String {
    module
        .rsplit(':')
        .next()
        .unwrap_or(module)
        .trim()
        .to_string()
}

/// Build the version catalog accessor for a module.
///
/// Gradle maps `:` and `-` in an alias to `.`, so
/// `androidx.core:core-ktx` is referenced as `libs.androidx.core.core.ktx`.
pub fn accessor(module: &str) -> String {
    let dotted: String = module
        .trim()
        .chars()
        .map(|ch| match ch {
            ':' | '-' => '.',
            other => other,
        })
        .collect();
    format!("libs.{dotted}")
}

/// Render a catalog entry for a module and its resolved version.
pub fn catalog_entry(module: &str, version: &str) -> String {
    format!(
        "{} = {{ module = \"{}\", version = \"{}\" }}",
        alias(module),
        module.trim(),
        version.trim()
    )
}

/// Replace the coordinate for `module` with its catalog accessor.
///
/// The surrounding quotes are removed with the coordinate because an accessor
/// is a Kotlin/Groovy expression, not a string: `implementation("g:a:v")`
/// becomes `implementation(libs.g.a)`.
pub fn replace(line: &str, module: &str) -> String {
    let target = module.trim();
    let Some((start, end, _, _)) = find_quoted_coordinate(line, Some(target)) else {
        return line.to_string();
    };

    let mut replaced = String::with_capacity(line.len());
    replaced.push_str(&line[..start]);
    replaced.push_str(&accessor(target));
    replaced.push_str(&line[end..]);
    replaced
}

/// True when the version declared for the coordinate still appears in the
/// catalog text.
///
/// Extraction is only safe if the catalog keeps the exact resolved version;
/// a prefix such as `1.1` must not match `1.12.0`, so whole tokens are compared.
pub fn preserves_version(before: &str, catalog: &str) -> bool {
    let Some(version) = coordinate_version(before) else {
        return false;
    };

    catalog
        .split(|ch: char| {
            ch.is_whitespace() || matches!(ch, ',' | '=' | '{' | '}' | '"' | '\'')
        })
        .any(|token| token == version)
}

/// Count catalog entries and describe the extraction.
pub fn summary(catalog: &str) -> String {
    let count = catalog.lines().filter(|line| is_catalog_entry(line)).count();
    format!("{count} catalog entr(ies) extracted")
}

/// Parse `group:artifact:version[:classifier]` into `(module, version)`.
///
/// The classifier is deliberately dropped: a catalog alias identifies the
/// module, and the version catalog entry carries the version only.
fn parse_coordinate(text: &str) -> Option<(String, String)> {
    let fields: Vec<&str> = text.split(':').map(str::trim).collect();
    if fields.len() < 3 {
        return None;
    }

    let group = fields[0];
    let artifact = fields[1];
    let version = fields[2];
    if group.is_empty() || artifact.is_empty() || version.is_empty() {
        return None;
    }

    Some((format!("{group}:{artifact}"), version.to_string()))
}

/// Find the first quoted coordinate, optionally restricted to one module.
///
/// Returns the byte span including the quotes so callers can either rewrite
/// the whole quoted expression or just read the parsed module and version.
fn find_quoted_coordinate(
    line: &str,
    want_module: Option<&str>,
) -> Option<(usize, usize, String, String)> {
    let mut open: Option<(usize, char)> = None;

    for (index, ch) in line.char_indices() {
        match open {
            None => {
                if ch == '"' || ch == '\'' {
                    open = Some((index, ch));
                }
            }
            Some((start, quote)) => {
                if ch == quote {
                    if let Some((module, version)) = parse_coordinate(&line[start + 1..index]) {
                        let matches = want_module.map_or(true, |want| want == module.as_str());
                        if matches {
                            return Some((start, index + ch.len_utf8(), module, version));
                        }
                    }
                    // Not a usable coordinate: keep scanning after this pair.
                    open = None;
                }
            }
        }
    }

    None
}

/// The Gradle configuration name in front of the coordinate, if it is one.
fn configuration(prefix: &str) -> Option<String> {
    let before_call = prefix.trim_end().trim_end_matches('(').trim_end();
    let token = before_call.split_whitespace().last()?;

    // Configuration names are identifiers; this rejects arbitrary text such
    // as `val x =` that happens to contain a quoted coordinate.
    if token
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '-')
    {
        Some(token.to_string())
    } else {
        None
    }
}

/// Read the version from either a full declaration line or a bare coordinate.
fn coordinate_version(text: &str) -> Option<String> {
    if let Some((_, _, _, version)) = find_quoted_coordinate(text, None) {
        return Some(version);
    }
    parse_coordinate(text.trim()).map(|(_, version)| version)
}

/// One non-empty catalog line that assigns an entry.
fn is_catalog_entry(line: &str) -> bool {
    let line = line.trim();
    !line.is_empty() && !line.starts_with('#') && !line.starts_with('[') && line.contains('=')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_kts_dependency() {
        let parsed = parse_dependency("implementation(\"androidx.core:core-ktx:1.12.0\")");
        assert_eq!(
            parsed,
            Some((
                "implementation".to_string(),
                "androidx.core:core-ktx".to_string(),
                "1.12.0".to_string()
            ))
        );
    }

    #[test]
    fn parses_groovy_dependency() {
        let parsed = parse_dependency("implementation 'androidx.core:core-ktx:1.12.0'");
        assert_eq!(
            parsed,
            Some((
                "implementation".to_string(),
                "androidx.core:core-ktx".to_string(),
                "1.12.0".to_string()
            ))
        );
    }

    #[test]
    fn rejects_lines_without_coordinate() {
        assert_eq!(parse_dependency("implementation(libs.core.ktx)"), None);
        assert_eq!(parse_dependency("// implementation(\"a:b:1.0\")"), None);
        assert_eq!(parse_dependency("implementation project(':core')"), None);
    }

    #[test]
    fn derives_alias_and_accessor() {
        assert_eq!(alias("androidx.core:core-ktx"), "core-ktx");
        assert_eq!(
            accessor("androidx.core:core-ktx"),
            "libs.androidx.core.core.ktx"
        );
    }

    #[test]
    fn renders_catalog_entry() {
        assert_eq!(
            catalog_entry("androidx.core:core-ktx", "1.12.0"),
            "core-ktx = { module = \"androidx.core:core-ktx\", version = \"1.12.0\" }"
        );
    }

    #[test]
    fn replaces_coordinate_with_accessor() {
        assert_eq!(
            replace(
                "implementation(\"androidx.core:core-ktx:1.12.0\")",
                "androidx.core:core-ktx"
            ),
            "implementation(libs.androidx.core.core.ktx)"
        );
        assert_eq!(
            replace(
                "implementation 'androidx.core:core-ktx:1.12.0'",
                "androidx.core:core-ktx"
            ),
            "implementation libs.androidx.core.core.ktx"
        );
    }

    #[test]
    fn preserves_resolved_version() {
        let before = "implementation(\"androidx.core:core-ktx:1.12.0\")";
        let matching = catalog_entry("androidx.core:core-ktx", "1.12.0");
        let drifted = catalog_entry("androidx.core:core-ktx", "1.11.0");

        assert!(preserves_version(before, &matching));
        assert!(!preserves_version(before, &drifted));
    }

    #[test]
    fn summarizes_catalog_entries() {
        let catalog = format!(
            "{}\n{}",
            catalog_entry("androidx.core:core-ktx", "1.12.0"),
            catalog_entry("androidx.appcompat:appcompat", "1.6.1")
        );
        assert_eq!(summary(&catalog), "2 catalog entr(ies) extracted");
    }

    #[test]
    fn handles_empty_input() {
        assert_eq!(parse_dependency(""), None);
        assert_eq!(summary(""), "0 catalog entr(ies) extracted");
        assert_eq!(replace("", "androidx.core:core-ktx"), "");
    }
}
