//! Attaches source jars to resolved dependencies.
//!
//! A binary jar is what Gradle puts on the compile classpath, but navigation
//! and debugging need the matching sources jar. The metadata below is the small
//! hand-off between dependency resolution and the editor: one line per library,
//! with the binary path and, when the repository published one, the sources
//! path. Everything here is plain string handling so the rules stay testable
//! without a real Gradle cache.

/// One resolved dependency and the jars that belong to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Library {
    pub name: String,
    pub binary: String,
    pub sources: Option<String>,
}

/// Parse the dependency metadata feed into libraries sorted by name.
///
/// Each non-empty line starts with the coordinate, followed by whitespace
/// separated `key=value` fields:
///
/// ```text
/// androidx.core:core-ktx:1.12.0 binary=C:/caches/core.jar sources=C:/caches/core-sources.jar
/// ```
///
/// `sources` is optional. A line without a `binary` is skipped because there is
/// nothing to open; keeping it would only produce a dead entry in the view.
pub fn parse_metadata(text: &str) -> Vec<Library> {
    let mut libraries = Vec::new();

    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }

        let mut fields = line.split_whitespace();
        let Some(name) = fields.next() else { continue };

        let mut binary = None;
        let mut sources = None;
        for field in fields {
            if let Some(value) = field.strip_prefix("binary=") {
                binary = Some(value.to_string());
            } else if let Some(value) = field.strip_prefix("sources=") {
                // An empty value is the same as no sources jar; treating it as
                // absent keeps `resolve` from returning an unusable path.
                sources = (!value.is_empty()).then(|| value.to_string());
            }
        }

        let Some(binary) = binary else { continue };
        libraries.push(Library {
            name: name.to_string(),
            binary,
            sources,
        });
    }

    // The dependency view is name-oriented, so sort once here instead of
    // making every caller remember to do it.
    libraries.sort_by(|left, right| left.name.cmp(&right.name));
    libraries
}

/// Attach `sources` to the library named `name`.
///
/// Libraries are returned in their original order. When the name is not
/// present the list is unchanged: attaching must never invent a dependency.
pub fn attach(libraries: &[Library], name: &str, sources: &str) -> Vec<Library> {
    libraries
        .iter()
        .cloned()
        .map(|mut library| {
            if library.name == name {
                library.sources = Some(sources.to_string());
            }
            library
        })
        .collect()
}

/// The sources path attached to a library, if any.
pub fn resolve(library: &Library) -> Option<&str> {
    library.sources.as_deref()
}

/// Derive the conventional sources jar name from a Maven coordinate.
///
/// `androidx.core:core-ktx:1.12.0` becomes `core-ktx-1.12.0-sources.jar`.
/// Classifiers and other trailing fields do not participate: published source
/// jars are named from the artifact and version alone.
pub fn source_jar_name(coordinate: &str) -> String {
    let mut fields = coordinate.split(':');
    let _group = fields.next();
    let artifact = fields.next().unwrap_or("");
    let version = fields.next().filter(|version| !version.is_empty());

    match version {
        Some(version) => format!("{artifact}-{version}-sources.jar"),
        None => format!("{artifact}-sources.jar"),
    }
}

/// What the editor should open for this library.
///
/// Falling back to a fixed message makes the miss visible in the UI instead of
/// opening the binary jar as if it were readable source.
pub fn open_target(library: &Library) -> String {
    match resolve(library) {
        Some(sources) => sources.to_string(),
        None => "no sources attached - showing decompiled bytecode".to_string(),
    }
}

/// One-line status for the dependency list header.
pub fn summary(libraries: &[Library]) -> String {
    let with_sources = libraries
        .iter()
        .filter(|library| library.sources.is_some())
        .count();
    format!(
        "{} librar(ies), {} with sources",
        libraries.len(),
        with_sources
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn library(name: &str, sources: Option<&str>) -> Library {
        Library {
            name: name.to_string(),
            binary: format!("C:/caches/{name}.jar"),
            sources: sources.map(str::to_string),
        }
    }

    #[test]
    fn parses_two_libraries_and_sorts_by_name() {
        let text = "\
            com.google.guava:guava:33.0.0-jre binary=C:/caches/guava.jar\n\
            androidx.core:core-ktx:1.12.0 binary=C:/caches/core.jar sources=C:/caches/core-sources.jar\n";

        let libraries = parse_metadata(text);

        assert_eq!(libraries.len(), 2);
        assert_eq!(libraries[0].name, "androidx.core:core-ktx:1.12.0");
        assert_eq!(libraries[0].binary, "C:/caches/core.jar");
        assert_eq!(
            libraries[0].sources.as_deref(),
            Some("C:/caches/core-sources.jar")
        );
        assert_eq!(libraries[1].name, "com.google.guava:guava:33.0.0-jre");
        assert_eq!(libraries[1].sources, None);
    }

    #[test]
    fn parses_without_sources() {
        let libraries = parse_metadata("androidx.core:core-ktx:1.12.0 binary=C:/caches/core.jar");

        assert_eq!(libraries.len(), 1);
        assert_eq!(libraries[0].sources, None);
    }

    #[test]
    fn attach_sets_sources_on_matching_library() {
        let libraries = vec![library("core", None), library("guava", None)];

        let attached = attach(&libraries, "core", "C:/caches/core-sources.jar");

        assert_eq!(
            attached[0].sources.as_deref(),
            Some("C:/caches/core-sources.jar")
        );
        assert_eq!(attached[1].sources, None);
    }

    #[test]
    fn attach_missing_name_leaves_list_unchanged() {
        let libraries = vec![
            library("core", None),
            library("guava", Some("guava-sources.jar")),
        ];

        assert_eq!(attach(&libraries, "missing", "ignored.jar"), libraries);
    }

    #[test]
    fn resolve_returns_sources_or_none() {
        let with_sources = library("core", Some("C:/caches/core-sources.jar"));
        let without_sources = library("guava", None);

        assert_eq!(resolve(&with_sources), Some("C:/caches/core-sources.jar"));
        assert_eq!(resolve(&without_sources), None);
    }

    #[test]
    fn source_jar_name_uses_artifact_and_version() {
        assert_eq!(
            source_jar_name("androidx.core:core-ktx:1.12.0"),
            "core-ktx-1.12.0-sources.jar"
        );
        assert_eq!(source_jar_name("com.example:core"), "core-sources.jar");
    }

    #[test]
    fn open_target_prefers_sources_and_falls_back_to_message() {
        let with_sources = library("core", Some("C:/caches/core-sources.jar"));
        let without_sources = library("guava", None);

        assert_eq!(open_target(&with_sources), "C:/caches/core-sources.jar");
        assert_eq!(
            open_target(&without_sources),
            "no sources attached - showing decompiled bytecode"
        );
    }

    #[test]
    fn summary_counts_libraries_with_sources() {
        let libraries = vec![
            library("core", Some("core-sources.jar")),
            library("guava", Some("guava-sources.jar")),
            library("kotlin", None),
        ];

        assert_eq!(summary(&libraries), "3 librar(ies), 2 with sources");
    }

    #[test]
    fn empty_input_produces_empty_results() {
        assert!(parse_metadata("").is_empty());
        assert!(attach(&[], "core", "core-sources.jar").is_empty());
        assert_eq!(summary(&[]), "0 librar(ies), 0 with sources");
    }
}
