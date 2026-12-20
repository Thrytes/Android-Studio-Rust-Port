//! Maven publication to a local repository.
//!
//! A library is published with Gradle's `maven-publish` plugin and then
//! consumed from a separate build. The parity checks need the same answers
//! Gradle gives: the coordinates of the published artifact, whether a consumer
//! import resolves against them, and the task/repository lines involved. Those
//! rules live here so they can be checked without running Gradle.

use std::path::{Path, PathBuf};

/// One Maven publication and the repository it is published to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Publication {
    pub group: String,
    pub artifact: String,
    pub version: String,
    pub repository: String,
}

/// Parse a `publishing { }` block.
///
/// Missing coordinates stay empty and a missing repository stays `local`,
/// because `mavenLocal()` is the repository Gradle falls back to.
pub fn parse(text: &str) -> Publication {
    Publication {
        group: assignment(text, "groupId").unwrap_or_default(),
        artifact: assignment(text, "artifactId").unwrap_or_default(),
        version: assignment(text, "version").unwrap_or_default(),
        repository: repository(text),
    }
}

/// Maven coordinate of the publication, `group:artifact:version`.
pub fn coordinates(publication: &Publication) -> String {
    format!(
        "{}:{}:{}",
        publication.group, publication.artifact, publication.version
    )
}

/// Whether a consumer can import the published library.
///
/// An import matches when it is the full coordinate or names the same
/// artifact with another version (`group:artifact:...`). Requiring the colon
/// after the artifact keeps `com.app:library` from matching `com.app:lib`.
pub fn resolve(publication: &Publication, consumer_imports: &[String]) -> bool {
    let exact = coordinates(publication);
    let bare = format!("{}:{}", publication.group, publication.artifact);
    let versioned = format!("{bare}:");

    consumer_imports
        .iter()
        .any(|import| import == &exact || import == &bare || import.starts_with(&versioned))
}

/// Gradle task that publishes the release publication to the repository.
pub fn publish_task(publication: &Publication, module: &str) -> String {
    // Gradle task paths start with `:module:`; accept the module with or
    // without its leading colon so callers can pass a project path directly.
    let module = module.trim_matches(':');
    let repository = capitalize(&publication.repository);
    format!(":{module}:publishReleasePublicationTo{repository}Repository")
}

/// Repository declaration a consumer build needs to resolve the publication.
pub fn consumer_repo_line(repository: &str) -> String {
    format!("maven {{ url = uri(\"{repository}\") }}")
}

/// One-line publication summary used by the parity report.
pub fn summary(publication: &Publication) -> String {
    format!("{} -> {}", coordinates(publication), publication.repository)
}

/// Directory Maven uses for a publication inside a repository.
///
/// The group is a path (`com.app` -> `com/app`), then the artifact and the
/// version: `<root>/com/app/lib/1.0`. Empty coordinate parts are skipped so a
/// half-typed publication does not produce separator-only paths.
pub fn artifact_dir(repository_root: &Path, publication: &Publication) -> PathBuf {
    let mut dir = repository_root.to_path_buf();
    for segment in publication.group.split('.').filter(|part| !part.is_empty()) {
        dir.push(segment);
    }
    if !publication.artifact.is_empty() {
        dir.push(&publication.artifact);
    }
    if !publication.version.is_empty() {
        dir.push(&publication.version);
    }
    dir
}

/// The JAR and POM a local publication produces, in that order.
pub fn artifact_files(repository_root: &Path, publication: &Publication) -> (PathBuf, PathBuf) {
    let dir = artifact_dir(repository_root, publication);
    let stem = format!("{}-{}", publication.artifact, publication.version);
    (
        dir.join(format!("{stem}.jar")),
        dir.join(format!("{stem}.pom")),
    )
}

/// Publish-and-consume steps for one publication, as the dialog displays them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    /// Gradle task that publishes the release publication.
    pub task: String,
    /// `group:artifact:version` the consumer imports.
    pub coordinates: String,
    /// Repository block the consumer build needs.
    pub consumer: String,
    /// Expected JAR in the local repository.
    pub jar: PathBuf,
    /// Expected POM next to the JAR.
    pub pom: PathBuf,
}

/// Build the [`Plan`] for `publication` published from `module`.
pub fn plan(publication: &Publication, module: &str, repository_root: &Path) -> Plan {
    let (jar, pom) = artifact_files(repository_root, publication);
    Plan {
        task: publish_task(publication, module),
        coordinates: coordinates(publication),
        consumer: consumer_repo_line(&publication.repository),
        jar,
        pom,
    }
}

/// Repository name for the publication.
///
/// `mavenLocal()` means the machine-local `~/.m2` repository, which the parity
/// catalog calls `local`; a `maven { }` block can give its repository a name.
fn repository(text: &str) -> String {
    maven_block_name(text).unwrap_or_else(|| "local".to_string())
}

/// Name declared by the first `maven { }` repository block, if any.
fn maven_block_name(text: &str) -> Option<String> {
    let mut from = 0;
    while let Some(offset) = text[from..].find("maven") {
        let start = from + offset;
        let rest = text[start + "maven".len()..].trim_start();
        // `mavenLocal()` is not a block and carries no name of its own.
        if let Some(block) = rest.strip_prefix('{') {
            let end = matching_brace(block).unwrap_or(block.len());
            if let Some(name) = assignment(&block[..end], "name") {
                return Some(name);
            }
        }
        from = start + "maven".len();
    }
    None
}

/// Byte offset of the `}` closing a block whose opening brace was removed.
fn matching_brace(block: &str) -> Option<usize> {
    let mut depth = 1;
    for (index, byte) in block.bytes().enumerate() {
        match byte {
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(index);
                }
            }
            _ => {}
        }
    }
    None
}

/// Quoted value assigned to `key`, e.g. `groupId = "com.app"`.
fn assignment(text: &str, key: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut from = 0;
    while let Some(offset) = text[from..].find(key) {
        let start = from + offset;
        let end = start + key.len();
        // Token boundary: `version` must not match inside `pluginVersion`.
        let before_is_boundary = start == 0 || !is_identifier_byte(bytes[start - 1]);
        if before_is_boundary {
            let after_key = text[end..].trim_start();
            if let Some(rest) = after_key.strip_prefix('=') {
                if let Some(value) = quoted(rest.trim_start()) {
                    return Some(value);
                }
            }
        }
        from = end;
    }
    None
}

fn is_identifier_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// Read a single- or double-quoted string at the start of `text`.
fn quoted(text: &str) -> Option<String> {
    let mut chars = text.chars();
    let quote = chars.next()?;
    if quote != '"' && quote != '\'' {
        return None;
    }
    let mut value = String::new();
    for ch in chars {
        // Publishing blocks hold plain versions and paths, so the first
        // matching quote ends the value; escapes are not expected here.
        if ch == quote {
            return Some(value);
        }
        value.push(ch);
    }
    None
}

/// Upper-case the first character, as Gradle does in repository task names.
fn capitalize(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PUBLISHING: &str = r#"
        publishing {
            publications {
                release(MavenPublication) {
                    groupId = "com.app"
                    artifactId = "lib"
                    version = "1.0"
                }
            }
            repositories {
                maven {
                    url = uri("$buildDir/repo/m2")
                    name = "local"
                }
            }
        }
    "#;

    fn sample() -> Publication {
        Publication {
            group: "com.app".into(),
            artifact: "lib".into(),
            version: "1.0".into(),
            repository: "local".into(),
        }
    }

    #[test]
    fn parses_publication_fields() {
        let publication = parse(PUBLISHING);
        assert_eq!(publication.group, "com.app");
        assert_eq!(publication.artifact, "lib");
        assert_eq!(publication.version, "1.0");
        assert_eq!(publication.repository, "local");
    }

    #[test]
    fn maven_local_is_the_default_repository() {
        let publication = parse("publishing { repositories { mavenLocal() } }");
        assert_eq!(publication.repository, "local");
    }

    #[test]
    fn parses_inline_maven_block_name() {
        let publication = parse(r#"maven { url = uri("repo/m2") name = "staging" }"#);
        assert_eq!(publication.repository, "staging");
    }

    #[test]
    fn formats_coordinates() {
        assert_eq!(coordinates(&sample()), "com.app:lib:1.0");
    }

    #[test]
    fn resolves_by_exact_coordinates() {
        assert!(resolve(&sample(), &["com.app:lib:1.0".to_string()]));
    }

    #[test]
    fn resolves_by_artifact_prefix() {
        assert!(resolve(&sample(), &["com.app:lib:2.0".to_string()]));
        assert!(resolve(&sample(), &["com.app:lib".to_string()]));
        assert!(!resolve(&sample(), &["com.app:library:1.0".to_string()]));
    }

    #[test]
    fn does_not_resolve_other_imports() {
        assert!(!resolve(&sample(), &["com.other:lib:1.0".to_string()]));
        assert!(!resolve(&sample(), &[]));
    }

    #[test]
    fn builds_publish_task() {
        assert_eq!(
            publish_task(&sample(), "lib"),
            ":lib:publishReleasePublicationToLocalRepository"
        );
        assert_eq!(
            publish_task(&sample(), ":lib"),
            ":lib:publishReleasePublicationToLocalRepository"
        );
    }

    #[test]
    fn builds_consumer_repository_line() {
        assert_eq!(
            consumer_repo_line("local"),
            r#"maven { url = uri("local") }"#
        );
    }

    #[test]
    fn summarizes_publication() {
        assert_eq!(summary(&sample()), "com.app:lib:1.0 -> local");
    }

    #[test]
    fn empty_text_uses_defaults() {
        let publication = parse("");
        assert_eq!(publication.group, "");
        assert_eq!(publication.artifact, "");
        assert_eq!(publication.version, "");
        assert_eq!(publication.repository, "local");
    }

    #[test]
    fn artifact_dir_follows_the_group_path() {
        let expected = Path::new("repo")
            .join("com")
            .join("app")
            .join("lib")
            .join("1.0");
        assert_eq!(artifact_dir(Path::new("repo"), &sample()), expected);
    }

    #[test]
    fn artifact_files_are_jar_and_pom() {
        let dir = Path::new("repo")
            .join("com")
            .join("app")
            .join("lib")
            .join("1.0");
        let (jar, pom) = artifact_files(Path::new("repo"), &sample());
        assert_eq!(jar, dir.join("lib-1.0.jar"));
        assert_eq!(pom, dir.join("lib-1.0.pom"));
    }

    #[test]
    fn single_segment_group_and_empty_parts() {
        let publication = Publication {
            group: "app".into(),
            artifact: "core".into(),
            version: "2".into(),
            repository: "local".into(),
        };
        assert_eq!(
            artifact_dir(Path::new("m2"), &publication),
            Path::new("m2").join("app").join("core").join("2")
        );
        // A half-typed publication keeps the repository root instead of
        // producing separator-only segments.
        assert_eq!(
            artifact_dir(Path::new("m2"), &parse("")),
            PathBuf::from("m2")
        );
    }

    #[test]
    fn plan_collects_task_coordinates_and_paths() {
        let plan = plan(&sample(), "lib", Path::new("repo"));
        assert_eq!(plan.task, ":lib:publishReleasePublicationToLocalRepository");
        assert_eq!(plan.coordinates, "com.app:lib:1.0");
        assert_eq!(plan.consumer, r#"maven { url = uri("local") }"#);
        assert!(plan.jar.ends_with("lib-1.0.jar"));
        assert!(plan.pom.ends_with("lib-1.0.pom"));
        assert_eq!(plan.jar.parent(), plan.pom.parent());
    }
}
