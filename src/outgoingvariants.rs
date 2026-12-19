//! Gradle outgoing-variant inspection (parity item RS-516).
//!
//! `./gradlew :module:outgoingVariants` prints what a module exposes to its
//! consumers: one block per variant, each with a description, capabilities,
//! an attribute set and the artifacts it publishes. This module turns that
//! plain-text report into a queryable model so the IDE can list a producer
//! module's artifacts, explain which variant a consumer would select, and
//! locate the file that belongs to a chosen variant.
//!
//! The report is not a machine format - Gradle changes its wording between
//! versions - so parsing is deliberately tolerant:
//!
//! ```text
//! --------------------------------------------------
//! Variant debugRuntimeElements
//! --------------------------------------------------
//! Description = Runtime elements for debug.
//! Capabilities
//!     - com.example:app:1.0 (default)
//! Attributes
//!     - org.gradle.category            = library
//!     - org.gradle.libraryelements     = jar
//!     - org.gradle.usage               = java-runtime
//! Artifacts
//!     - build/intermediates/classes/debug/classes.jar (artifactType = jar)
//! ```
//!
//! Unknown lines are ignored, missing sections stay empty, and malformed
//! entries never panic - an entry is either skipped or kept verbatim as a
//! path. Variants are returned in report order; a `Secondary Variants (*)`
//! section simply introduces more `Variant <name>` blocks.
//!
//! Self-contained on purpose: std only, no crate references and no external
//! crates, so the file compiles and verifies on its own
//! (`rustc --edition 2021 --test src/outgoingvariants.rs`).

/// How an artifact file is consumed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ArtifactKind {
    /// A packaged Android library (`.aar`).
    Aar,
    /// A packaged Android application (`.apk`).
    Apk,
    /// A JVM archive (`.jar`).
    Jar,
    /// A Kotlin library (`.klib`).
    Klib,
    /// Kotlin metadata (`.kotlin_module`, `.kotlin_metadata`).
    KotlinMetadata,
    /// A directory of compiled class files.
    Classes,
    /// A directory of Android resources or assets.
    Resources,
    /// Anything else.
    Other,
}

impl ArtifactKind {
    /// Classify an artifact path by its file extension or directory shape.
    ///
    /// Matching is ASCII case-insensitive and works on both `/` and `\`
    /// separators. The extension wins over a directory name, so
    /// `.../classes.jar` is a [`ArtifactKind::Jar`] and not
    /// [`ArtifactKind::Classes`].
    pub fn from_path(path: &str) -> ArtifactKind {
        let lower = path.to_ascii_lowercase();
        let file = lower
            .rsplit(|c| c == '/' || c == '\\')
            .next()
            .unwrap_or(&lower);
        if file.ends_with(".aar") {
            ArtifactKind::Aar
        } else if file.ends_with(".apk") {
            ArtifactKind::Apk
        } else if file.ends_with(".jar") {
            ArtifactKind::Jar
        } else if file.ends_with(".klib") {
            ArtifactKind::Klib
        } else if file.ends_with(".kotlin_module") || file.ends_with(".kotlin_metadata") {
            ArtifactKind::KotlinMetadata
        } else {
            // Directory checks treat both separators alike so a Windows path
            // classifies the same as a Unix one.
            let normalized = lower.replace('\\', "/");
            if normalized.ends_with("/classes")
                || normalized.contains("/classes/")
                || normalized.ends_with("/java")
                || normalized.contains("/java/")
            {
                ArtifactKind::Classes
            } else if normalized.ends_with("/res")
                || normalized.contains("/res/")
                || normalized.ends_with("/resources")
                || normalized.contains("/resources/")
            {
                ArtifactKind::Resources
            } else {
                ArtifactKind::Other
            }
        }
    }

    /// Short, stable label used in explanations and UI lists.
    pub fn label(self) -> &'static str {
        match self {
            ArtifactKind::Aar => "aar",
            ArtifactKind::Apk => "apk",
            ArtifactKind::Jar => "jar",
            ArtifactKind::Klib => "klib",
            ArtifactKind::KotlinMetadata => "kotlin-metadata",
            ArtifactKind::Classes => "classes",
            ArtifactKind::Resources => "resources",
            ArtifactKind::Other => "other",
        }
    }

    /// Preference when picking one artifact to open: packaged outputs first,
    /// intermediate directories last.
    fn rank(self) -> u8 {
        match self {
            ArtifactKind::Aar => 0,
            ArtifactKind::Apk => 1,
            ArtifactKind::Jar => 2,
            ArtifactKind::Klib => 3,
            ArtifactKind::KotlinMetadata => 4,
            ArtifactKind::Classes => 5,
            ArtifactKind::Resources => 6,
            ArtifactKind::Other => 7,
        }
    }
}

/// One artifact exposed by a variant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Artifact {
    /// Path as printed by Gradle, relative to the project directory.
    pub path: String,
    /// Parenthesized attributes such as `artifactType = aar`, in order.
    pub attributes: Vec<(String, String)>,
}

impl Artifact {
    /// The artifact's kind, derived from its path.
    pub fn kind(&self) -> ArtifactKind {
        ArtifactKind::from_path(&self.path)
    }

    /// Look up one of the parenthesized attributes (for example
    /// `artifactType`). The first occurrence wins.
    pub fn attribute(&self, key: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value.as_str())
    }
}

/// One capability (module identity) a variant provides.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Capability {
    /// `group:artifact:version`, exactly as printed.
    pub coordinates: String,
    /// Optional display name in parentheses, usually `default`.
    pub name: Option<String>,
}

/// A variant from the report and everything it exposes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutgoingVariant {
    /// Variant name after `Variant `, e.g. `debugRuntimeElements`.
    pub name: String,
    /// `Description = ...` line, when the report has one.
    pub description: Option<String>,
    /// Capabilities declared under `Capabilities`.
    pub capabilities: Vec<Capability>,
    /// Attribute pairs declared under `Attributes`, in report order.
    pub attributes: Vec<(String, String)>,
    /// Artifacts declared under `Artifacts`, in report order.
    pub artifacts: Vec<Artifact>,
}

impl OutgoingVariant {
    /// Create an empty variant with `name` (trimmed).
    pub fn new(name: &str) -> OutgoingVariant {
        OutgoingVariant {
            name: name.trim().to_string(),
            description: None,
            capabilities: Vec::new(),
            attributes: Vec::new(),
            artifacts: Vec::new(),
        }
    }

    /// Value of one attribute key. Keys are compared exactly, so
    /// `org.gradle.usage` never matches a bare `usage`. The first occurrence
    /// wins.
    pub fn attribute(&self, key: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value.as_str())
    }

    /// Value of `key`, or `default` when the attribute is absent.
    pub fn attribute_or<'a>(&'a self, key: &str, default: &'a str) -> &'a str {
        self.attribute(key).unwrap_or(default)
    }

    /// `org.gradle.usage`, the attribute that says whether this variant is a
    /// compile-time API or a runtime classpath.
    pub fn usage(&self) -> Option<&str> {
        self.attribute("org.gradle.usage")
    }

    /// Whether the variant publishes at least one artifact.
    pub fn is_consumable(&self) -> bool {
        !self.artifacts.is_empty()
    }

    /// Every artifact path, in report order.
    pub fn artifact_paths(&self) -> Vec<&str> {
        self.artifacts.iter().map(|a| a.path.as_str()).collect()
    }
}

/// A consumer's requested attribute set.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Request {
    /// Required `key = value` pairs.
    pub attributes: Vec<(String, String)>,
}

impl Request {
    /// An empty request, which every variant matches.
    pub fn new() -> Request {
        Request::default()
    }

    /// Add one required attribute (builder style).
    pub fn with(mut self, key: &str, value: &str) -> Request {
        self.attributes.push((key.to_string(), value.to_string()));
        self
    }

    /// Whether `variant` offers every requested attribute with the exact
    /// requested value.
    pub fn matches(&self, variant: &OutgoingVariant) -> bool {
        self.attributes
            .iter()
            .all(|(key, value)| variant.attribute(key) == Some(value.as_str()))
    }

    /// Every variant that satisfies the whole request, in report order.
    pub fn matching<'a>(&self, variants: &'a [OutgoingVariant]) -> Vec<&'a OutgoingVariant> {
        variants.iter().filter(|v| self.matches(v)).collect()
    }
}

/// A section of one variant block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Section {
    None,
    Capabilities,
    Attributes,
    Artifacts,
}

/// True for the dashed separator lines around variant headers.
fn is_separator(line: &str) -> bool {
    !line.is_empty() && line.chars().all(|c| c == '-')
}

/// Parse `key = value` text, trimming both sides.
fn parse_attribute(entry: &str) -> Option<(String, String)> {
    let (key, value) = entry.split_once('=')?;
    let key = key.trim();
    if key.is_empty() {
        return None;
    }
    Some((key.to_string(), value.trim().to_string()))
}

/// Parse the comma-separated attributes inside an artifact's parentheses.
fn parse_inline_attributes(text: &str) -> Vec<(String, String)> {
    text.split(',')
        .filter_map(parse_attribute)
        .collect()
}

/// Parse one capability entry such as `com.example:app:1.0 (default)`.
fn parse_capability(entry: &str) -> Capability {
    let entry = entry.trim();
    if entry.ends_with(')') {
        if let Some(open) = entry.rfind('(') {
            let coordinates = entry[..open].trim();
            let name = entry[open + 1..entry.len() - 1].trim();
            return Capability {
                coordinates: coordinates.to_string(),
                name: if name.is_empty() {
                    None
                } else {
                    Some(name.to_string())
                },
            };
        }
    }
    Capability {
        coordinates: entry.to_string(),
        name: None,
    }
}

/// Parse one artifact entry, splitting a trailing `(k = v, ...)` group.
///
/// A line whose parenthesis is never closed is kept verbatim as a path: the
/// report is human-oriented, so a damaged line should still be visible rather
/// than silently dropped.
fn parse_artifact(entry: &str) -> Option<Artifact> {
    let entry = entry.trim();
    if entry.is_empty() {
        return None;
    }
    if entry.ends_with(')') {
        if let Some(open) = entry.rfind('(') {
            let path = entry[..open].trim();
            if !path.is_empty() {
                return Some(Artifact {
                    path: path.to_string(),
                    attributes: parse_inline_attributes(&entry[open + 1..entry.len() - 1]),
                });
            }
        }
    }
    Some(Artifact {
        path: entry.to_string(),
        attributes: Vec::new(),
    })
}

/// Parse an `outgoingVariants` report.
///
/// Returns one [`OutgoingVariant`] per `Variant <name>` block in report order.
/// Text before the first block, unknown sections and malformed entries are
/// ignored; an empty or unrelated document yields an empty vector. The parser
/// never panics, whatever the input.
pub fn parse_report(text: &str) -> Vec<OutgoingVariant> {
    let mut variants: Vec<OutgoingVariant> = Vec::new();
    let mut current: Option<OutgoingVariant> = None;
    let mut section = Section::None;

    for line in text.lines() {
        let trimmed = line.trim();

        if let Some(rest) = trimmed.strip_prefix("Variant ") {
            let name = rest.trim();
            if let Some(done) = current.take() {
                variants.push(done);
            }
            if !name.is_empty() {
                current = Some(OutgoingVariant::new(name));
            }
            section = Section::None;
            continue;
        }

        let variant = match current.as_mut() {
            Some(variant) => variant,
            None => continue,
        };

        match trimmed {
            "" => continue,
            "Capabilities" => {
                section = Section::Capabilities;
                continue;
            }
            "Attributes" => {
                section = Section::Attributes;
                continue;
            }
            "Artifacts" => {
                section = Section::Artifacts;
                continue;
            }
            "Secondary Variants (*)" => {
                section = Section::None;
                continue;
            }
            _ => {}
        }

        if is_separator(trimmed) {
            continue;
        }

        if let Some(description) = trimmed.strip_prefix("Description =") {
            variant.description = Some(description.trim().to_string());
            section = Section::None;
            continue;
        }

        let entry = match trimmed.strip_prefix("- ") {
            Some(entry) => entry,
            None => continue,
        };

        match section {
            Section::Capabilities => variant.capabilities.push(parse_capability(entry)),
            Section::Attributes => {
                if let Some(pair) = parse_attribute(entry) {
                    variant.attributes.push(pair);
                }
            }
            Section::Artifacts => {
                if let Some(artifact) = parse_artifact(entry) {
                    variant.artifacts.push(artifact);
                }
            }
            Section::None => {}
        }
    }

    if let Some(done) = current.take() {
        variants.push(done);
    }
    variants
}

/// Find a variant by exact (trimmed) name.
pub fn find_variant<'a>(
    variants: &'a [OutgoingVariant],
    name: &str,
) -> Option<&'a OutgoingVariant> {
    let name = name.trim();
    variants.iter().find(|variant| variant.name == name)
}

/// Every artifact of one kind, in report order.
pub fn artifacts_of_kind<'a>(
    variant: &'a OutgoingVariant,
    kind: ArtifactKind,
) -> Vec<&'a Artifact> {
    variant
        .artifacts
        .iter()
        .filter(|artifact| artifact.kind() == kind)
        .collect()
}

/// The single artifact a UI should open for `variant`, if any.
///
/// Packaged outputs are preferred over intermediate directories:
/// AAR, APK, JAR, KLIB, Kotlin metadata, classes, resources, other. Ties keep
/// report order.
pub fn locate_artifact(variant: &OutgoingVariant) -> Option<&Artifact> {
    variant
        .artifacts
        .iter()
        .min_by_key(|artifact| artifact.kind().rank())
}

/// One-line human explanation of a variant: name, artifact count, the kinds
/// it exposes and its usage attribute.
pub fn explain(variant: &OutgoingVariant) -> String {
    let usage = variant.usage().unwrap_or("unspecified");
    if variant.artifacts.is_empty() {
        return format!("{}: no artifacts (usage {})", variant.name, usage);
    }
    let mut labels: Vec<&str> = Vec::new();
    for artifact in &variant.artifacts {
        let label = artifact.kind().label();
        if !labels.contains(&label) {
            labels.push(label);
        }
    }
    format!(
        "{}: {} artifact(s) [{}] usage {}",
        variant.name,
        variant.artifacts.len(),
        labels.join(", "),
        usage
    )
}

/// Why a [`Request`] cannot be satisfied, one line per troublesome attribute.
///
/// For each requested key the offered values across all variants are
/// collected: a key nobody offers is reported as missing, and a value that is
/// not among the offered ones is reported together with the alternatives.
/// An empty result means every requested attribute is available somewhere;
/// use [`Request::matching`] when they must hold on the same variant.
pub fn unsatisfied(request: &Request, variants: &[OutgoingVariant]) -> Vec<String> {
    let mut reasons = Vec::new();
    for (key, wanted) in &request.attributes {
        let mut offered: Vec<&str> = Vec::new();
        for variant in variants {
            if let Some(value) = variant.attribute(key) {
                if !offered.contains(&value) {
                    offered.push(value);
                }
            }
        }
        if offered.is_empty() {
            reasons.push(format!("{key}: not offered by any variant"));
        } else if !offered.iter().any(|value| value == wanted) {
            reasons.push(format!(
                "{key}: requested {wanted}, offered {}",
                offered.join(", ")
            ));
        }
    }
    reasons
}

#[cfg(test)]
mod tests {
    use super::*;

    const REPORT: &str = r#"--------------------------------------------------
Variant debugApiElements
--------------------------------------------------
Description = API elements for debug.
Capabilities
    - com.example:app:1.0 (default)
Attributes
    - org.gradle.category              = library
    - org.gradle.dependency.bundling   = external
    - org.gradle.libraryelements       = aar
    - org.gradle.usage                 = java-api
Artifacts
    - build/outputs/aar/app-debug.aar (artifactType = aar)

--------------------------------------------------
Variant debugRuntimeElements
--------------------------------------------------
Description = Runtime elements for debug.
Capabilities
    - com.example:app:1.0 (default)
Attributes
    - org.gradle.category              = library
    - org.gradle.libraryelements       = jar
    - org.gradle.usage                 = java-runtime
Artifacts
    - build/intermediates/runtime_library_classes_jar/debug/classes.jar (artifactType = jar)
    - build/intermediates/runtime_symbol_list/debug/R.txt
"#;

    fn report_variants() -> Vec<OutgoingVariant> {
        parse_report(REPORT)
    }

    #[test]
    fn parses_a_realistic_two_variant_report() {
        let variants = report_variants();
        assert_eq!(variants.len(), 2);
        assert_eq!(variants[0].name, "debugApiElements");
        assert_eq!(variants[1].name, "debugRuntimeElements");
        assert_eq!(
            variants[0].description.as_deref(),
            Some("API elements for debug.")
        );
        assert_eq!(variants[0].capabilities.len(), 1);
        assert_eq!(variants[0].capabilities[0].coordinates, "com.example:app:1.0");
        assert_eq!(variants[0].capabilities[0].name.as_deref(), Some("default"));
        assert_eq!(variants[0].attribute("org.gradle.usage"), Some("java-api"));
        assert_eq!(
            variants[1].attribute("org.gradle.libraryelements"),
            Some("jar")
        );
    }

    #[test]
    fn parses_artifacts_with_and_without_attributes() {
        let variants = report_variants();
        let runtime = &variants[1];
        assert_eq!(runtime.artifacts.len(), 2);
        assert_eq!(
            runtime.artifacts[0].path,
            "build/intermediates/runtime_library_classes_jar/debug/classes.jar"
        );
        assert_eq!(runtime.artifacts[0].attribute("artifactType"), Some("jar"));
        assert_eq!(
            runtime.artifacts[1].path,
            "build/intermediates/runtime_symbol_list/debug/R.txt"
        );
        assert!(runtime.artifacts[1].attributes.is_empty());
    }

    #[test]
    fn parses_secondary_variants_as_more_variants() {
        let text = r#"--------------------------------------------------
Variant mainApiPublication
--------------------------------------------------
Attributes
    - org.gradle.usage = java-api
Artifacts
    - build/publications/maven/module.json

Secondary Variants (*)

    --------------------------------------------------
    Variant mainApiPublicationAdhoc
    --------------------------------------------------
    Attributes
        - org.gradle.usage = java-api
    Artifacts
        - build/publications/maven/module-adhoc.json
"#;
        let variants = parse_report(text);
        assert_eq!(variants.len(), 2);
        assert_eq!(variants[0].name, "mainApiPublication");
        assert_eq!(variants[1].name, "mainApiPublicationAdhoc");
        assert_eq!(variants[1].artifact_paths(), vec!["build/publications/maven/module-adhoc.json"]);
    }

    #[test]
    fn description_is_optional() {
        let variants = parse_report("Variant v\nArtifacts\n- a.jar\n");
        assert_eq!(variants.len(), 1);
        assert_eq!(variants[0].description, None);
    }

    #[test]
    fn attribute_values_keep_inner_spaces() {
        let variants =
            parse_report("Variant v\nAttributes\n- org.gradle.jvm.version = 17\n- custom = a b c\n");
        assert_eq!(variants[0].attribute("custom"), Some("a b c"));
        assert_eq!(variants[0].attribute("org.gradle.jvm.version"), Some("17"));
    }

    #[test]
    fn attribute_lookup_requires_the_exact_key() {
        let variants = parse_report("Variant v\nAttributes\n- usage = java-api\n");
        assert_eq!(variants[0].attribute("usage"), Some("java-api"));
        assert_eq!(variants[0].attribute("org.gradle.usage"), None);
    }

    #[test]
    fn duplicate_attribute_lookup_uses_the_first() {
        let variants = parse_report("Variant v\nAttributes\n- k = one\n- k = two\n");
        assert_eq!(variants[0].attribute("k"), Some("one"));
    }

    #[test]
    fn capability_without_a_name() {
        let variants = parse_report("Variant v\nCapabilities\n- com.example:lib:2.0\n");
        assert_eq!(variants[0].capabilities[0].coordinates, "com.example:lib:2.0");
        assert_eq!(variants[0].capabilities[0].name, None);
    }

    #[test]
    fn capability_with_an_empty_name_is_none() {
        let variants = parse_report("Variant v\nCapabilities\n- com.example:lib:2.0 ()\n");
        assert_eq!(variants[0].capabilities[0].name, None);
    }

    #[test]
    fn artifact_with_multiple_inline_attributes() {
        let variants = parse_report(
            "Variant v\nArtifacts\n- out/lib.jar (artifactType = jar, classifier = debug, builtBy = :jar)\n",
        );
        let artifact = &variants[0].artifacts[0];
        assert_eq!(artifact.path, "out/lib.jar");
        assert_eq!(artifact.attribute("artifactType"), Some("jar"));
        assert_eq!(artifact.attribute("classifier"), Some("debug"));
        assert_eq!(artifact.attribute("builtBy"), Some(":jar"));
    }

    #[test]
    fn unterminated_artifact_parenthesis_is_kept_as_a_path() {
        let variants = parse_report("Variant v\nArtifacts\n- out/lib.jar (artifactType = jar\n");
        let artifact = &variants[0].artifacts[0];
        assert_eq!(artifact.path, "out/lib.jar (artifactType = jar");
        assert!(artifact.attributes.is_empty());
    }

    #[test]
    fn empty_artifact_entry_is_skipped() {
        let variants = parse_report("Variant v\nArtifacts\n- \n- real.jar\n");
        assert_eq!(variants[0].artifact_paths(), vec!["real.jar"]);
    }

    #[test]
    fn empty_report_has_no_variants() {
        assert!(parse_report("").is_empty());
        assert!(parse_report("\n \n\t\n").is_empty());
        assert!(parse_report("Capabilities\n- a:b:c\n").is_empty());
    }

    #[test]
    fn variant_without_any_sections_is_kept() {
        let variants = parse_report("Variant lonely\n\nVariant next\n");
        assert_eq!(variants.len(), 2);
        assert_eq!(variants[0].name, "lonely");
        assert!(!variants[0].is_consumable());
        assert_eq!(variants[1].name, "next");
    }

    #[test]
    fn empty_variant_header_is_ignored() {
        let variants = parse_report("Variant \nArtifacts\n- a.jar\n");
        assert!(variants.is_empty());
    }

    #[test]
    fn separators_of_any_length_are_ignored() {
        let variants = parse_report("-\n-----\nVariant v\n--------------------------------\nArtifacts\n- a.jar\n");
        assert_eq!(variants.len(), 1);
        assert_eq!(variants[0].artifact_paths(), vec!["a.jar"]);
    }

    #[test]
    fn attribute_line_without_equals_is_ignored() {
        let variants = parse_report("Variant v\nAttributes\n- no equals here\n- k = v\n");
        assert_eq!(variants[0].attributes, vec![("k".to_string(), "v".to_string())]);
    }

    #[test]
    fn crlf_input_parses_like_lf() {
        let crlf = REPORT.replace('\n', "\r\n");
        let variants = parse_report(&crlf);
        assert_eq!(variants.len(), 2);
        assert_eq!(variants[1].name, "debugRuntimeElements");
        assert_eq!(
            variants[1].artifacts[0].path,
            "build/intermediates/runtime_library_classes_jar/debug/classes.jar"
        );
    }

    #[test]
    fn garbage_input_never_panics() {
        let samples = [
            "",
            "\n\n\n",
            "Variant ",
            "Variant \u{1f600}",
            "Artifacts\n- \n- (\n- )\n- a(b",
            "----\nVariant x\n----\nAttributes\n- = value\n- key =\n- noequals\nArtifacts\n- (artifactType = )",
            "\0\u{1}\u{2}Variant y\nArtifacts\n- p\0q (x = y, , = z)",
            "Attributes\n- a = b\n",
            "Variant v\nArtifacts\n- ((((((",
        ];
        for sample in samples {
            let variants = parse_report(sample);
            for variant in &variants {
                let _ = variant.attribute("org.gradle.usage");
                let _ = variant.artifact_paths();
                let _ = locate_artifact(variant);
                let _ = explain(variant);
                let _ = artifacts_of_kind(variant, ArtifactKind::Jar);
            }
        }
    }

    #[test]
    fn very_long_lines_do_not_panic() {
        let path = "a/".repeat(50_000);
        let text = format!("Variant v\nArtifacts\n- {path}lib.jar (artifactType = jar)\n");
        let variants = parse_report(&text);
        assert_eq!(variants[0].artifacts[0].kind(), ArtifactKind::Jar);
    }

    #[test]
    fn classifies_packaged_artifacts() {
        assert_eq!(ArtifactKind::from_path("out/lib.aar"), ArtifactKind::Aar);
        assert_eq!(ArtifactKind::from_path("out/app.apk"), ArtifactKind::Apk);
        assert_eq!(ArtifactKind::from_path("out/classes.jar"), ArtifactKind::Jar);
        assert_eq!(ArtifactKind::from_path("out/lib.klib"), ArtifactKind::Klib);
        assert_eq!(
            ArtifactKind::from_path("out/main.kotlin_module"),
            ArtifactKind::KotlinMetadata
        );
    }

    #[test]
    fn classifies_intermediate_directories() {
        assert_eq!(
            ArtifactKind::from_path("build/intermediates/javac/debug/classes"),
            ArtifactKind::Classes
        );
        assert_eq!(
            ArtifactKind::from_path("build/generated/source/kapt/debug/java"),
            ArtifactKind::Classes
        );
        assert_eq!(
            ArtifactKind::from_path("build/intermediates/packaged_res/debug/res"),
            ArtifactKind::Resources
        );
        assert_eq!(
            ArtifactKind::from_path("build/intermediates/library_assets/debug/resources"),
            ArtifactKind::Resources
        );
    }

    #[test]
    fn classification_is_case_insensitive_and_backslash_aware() {
        assert_eq!(ArtifactKind::from_path("OUT\\LIB.AAR"), ArtifactKind::Aar);
        assert_eq!(
            ArtifactKind::from_path("build\\intermediates\\debug\\CLASSES"),
            ArtifactKind::Classes
        );
    }

    #[test]
    fn classifies_unknown_paths_as_other() {
        assert_eq!(ArtifactKind::from_path("module.json"), ArtifactKind::Other);
        assert_eq!(ArtifactKind::from_path(""), ArtifactKind::Other);
        assert_eq!(ArtifactKind::from_path("R.txt"), ArtifactKind::Other);
    }

    #[test]
    fn extension_wins_over_directory_name() {
        // `classes.jar` lives under a `classes` directory but is still a jar.
        assert_eq!(
            ArtifactKind::from_path("build/classes/classes.jar"),
            ArtifactKind::Jar
        );
    }

    #[test]
    fn locate_prefers_the_packaged_artifact() {
        let variant = parse_report(
            "Variant v\nArtifacts\n- build/intermediates/classes\n- build/outputs/aar/app.aar\n- build/tmp/classes.jar\n",
        )
        .remove(0);
        assert_eq!(locate_artifact(&variant).unwrap().path, "build/outputs/aar/app.aar");
    }

    #[test]
    fn locate_falls_back_to_the_first_artifact() {
        let variant = parse_report("Variant v\nArtifacts\n- notes.txt\n- table.csv\n").remove(0);
        assert_eq!(locate_artifact(&variant).unwrap().path, "notes.txt");
    }

    #[test]
    fn locate_returns_none_without_artifacts() {
        let variant = OutgoingVariant::new("empty");
        assert_eq!(locate_artifact(&variant), None);
    }

    #[test]
    fn request_matches_only_when_every_attribute_matches() {
        let variants = report_variants();
        let request = Request::new()
            .with("org.gradle.usage", "java-runtime")
            .with("org.gradle.libraryelements", "jar");
        assert!(request.matches(&variants[1]));
        assert!(!request.matches(&variants[0]));
        let too_specific = request.with("org.gradle.category", "platform");
        assert!(!too_specific.matches(&variants[1]));
    }

    #[test]
    fn empty_request_matches_everything() {
        let variants = report_variants();
        let request = Request::new();
        assert_eq!(request.matching(&variants).len(), 2);
    }

    #[test]
    fn matching_returns_every_compatible_variant_in_order() {
        let variants = report_variants();
        let request = Request::new().with("org.gradle.category", "library");
        let names: Vec<&str> = request
            .matching(&variants)
            .iter()
            .map(|v| v.name.as_str())
            .collect();
        assert_eq!(names, vec!["debugApiElements", "debugRuntimeElements"]);
    }

    #[test]
    fn unsatisfied_reports_a_missing_attribute() {
        let variants = report_variants();
        let request = Request::new().with("com.android.build.api.attributes.BuildTypeAttr", "release");
        let reasons = unsatisfied(&request, &variants);
        assert_eq!(reasons.len(), 1);
        assert!(reasons[0].contains("not offered by any variant"));
    }

    #[test]
    fn unsatisfied_reports_a_value_mismatch_with_the_offered_values() {
        let variants = report_variants();
        let request = Request::new().with("org.gradle.usage", "java-runtime-jvm");
        let reasons = unsatisfied(&request, &variants);
        assert_eq!(reasons.len(), 1);
        assert!(reasons[0].contains("requested java-runtime-jvm"));
        assert!(reasons[0].contains("java-api"));
        assert!(reasons[0].contains("java-runtime"));
    }

    #[test]
    fn unsatisfied_is_empty_for_a_satisfiable_request() {
        let variants = report_variants();
        let request = Request::new().with("org.gradle.usage", "java-api");
        assert!(unsatisfied(&request, &variants).is_empty());
    }

    #[test]
    fn find_variant_trims_and_matches_exactly() {
        let variants = report_variants();
        assert_eq!(
            find_variant(&variants, " debugRuntimeElements ").unwrap().name,
            "debugRuntimeElements"
        );
        assert_eq!(find_variant(&variants, "debugRuntim"), None);
    }

    #[test]
    fn explain_lists_distinct_artifact_kinds() {
        let variants = report_variants();
        let text = explain(&variants[1]);
        assert!(text.starts_with("debugRuntimeElements: 2 artifact(s)"));
        assert!(text.contains("jar"));
        assert!(text.contains("other"));
        assert!(text.contains("usage java-runtime"));
    }

    #[test]
    fn explain_handles_a_variant_without_artifacts() {
        let variant = OutgoingVariant::new("empty");
        assert_eq!(explain(&variant), "empty: no artifacts (usage unspecified)");
    }

    #[test]
    fn unicode_artifact_paths_are_preserved() {
        let variants = parse_report("Variant v\nArtifacts\n- build/ünïcode/类.jar\n");
        assert_eq!(variants[0].artifacts[0].path, "build/ünïcode/类.jar");
        assert_eq!(variants[0].artifacts[0].kind(), ArtifactKind::Jar);
    }

    #[test]
    fn artifact_paths_with_spaces_are_preserved() {
        let variants = parse_report("Variant v\nArtifacts\n- build/my outputs/app debug.aar\n");
        assert_eq!(variants[0].artifacts[0].path, "build/my outputs/app debug.aar");
        assert_eq!(variants[0].artifacts[0].kind(), ArtifactKind::Aar);
    }
}
