//! Gradle Java toolchain discovery.
//!
//! Gradle itself runs on one JVM, but a build can pin a different JDK per
//! task through a "toolchain". Build scripts only name versions, so this
//! module scans their text for the declarations that select one; resolving
//! the version to an installation stays Gradle's job.

/// One toolchain declaration found in a build script.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Toolchain {
    /// `"java"` or `"kotlin"`.
    pub language: String,
    /// Requested major version, e.g. 17.
    pub version: u32,
    /// Vendor constant such as `"ADOPTIUM"` when the script pins one.
    pub vendor: Option<String>,
    /// Installation path when known; version-only declarations leave it `None`.
    pub path: Option<String>,
}

/// Toolchains declared in `text`, in source order, deduped by (language, version).
pub fn parse(text: &str) -> Vec<Toolchain> {
    let mut found: Vec<Toolchain> = Vec::new();
    for raw in text.lines() {
        let line = strip_comment(raw);
        if let Some((language, version)) = declaration(line) {
            found.push(Toolchain {
                language: language.to_string(),
                version,
                vendor: None,
                path: None,
            });
        }
        // `vendor` is a property of the preceding toolchain block, so it
        // decorates the most recent declaration instead of starting a new one.
        if let Some(vendor) = vendor_after(line) {
            if let Some(last) = found.last_mut() {
                last.vendor = Some(vendor);
            }
        }
    }
    dedupe(found)
}

/// The preferred toolchain: the first Java one, else the first Kotlin one.
pub fn chosen(toolchains: &[Toolchain], gradle_jvm: u32) -> Option<&Toolchain> {
    // The Gradle JVM only decides whether the caller displays the result;
    // selection order is fixed. A Java toolchain also constrains Kotlin
    // compilation (Kotlin compiles against the Java target), so it wins.
    let _ = gradle_jvm;
    toolchains
        .iter()
        .find(|toolchain| toolchain.language == "java")
        .or_else(|| {
            toolchains
                .iter()
                .find(|toolchain| toolchain.language == "kotlin")
        })
}

/// Whether `toolchain` compiles on a different version than `gradle_jvm`.
///
/// An absent toolchain never differs: the task simply runs on the Gradle JVM.
pub fn differs(toolchain: Option<&Toolchain>, gradle_jvm: u32) -> bool {
    match toolchain {
        Some(toolchain) => toolchain.version != gradle_jvm,
        None => false,
    }
}

/// One-line label for `toolchain`, naming both JDKs when they differ.
///
/// ```text
/// Java 17 (toolchain), Gradle runs on 21
/// Java 21 (Gradle JVM)
/// ```
pub fn describe(toolchain: &Toolchain, gradle_jvm: u32) -> String {
    let language = language_name(toolchain);
    if toolchain.version == gradle_jvm {
        format!("{language} {gradle_jvm} (Gradle JVM)")
    } else {
        format!(
            "{language} {} (toolchain), Gradle runs on {gradle_jvm}",
            toolchain.version
        )
    }
}

/// Count summary, e.g. `2 toolchain(s), 1 differs from Gradle JVM 21`.
pub fn summary(toolchains: &[Toolchain], gradle_jvm: u32) -> String {
    let differing = toolchains
        .iter()
        .filter(|toolchain| toolchain.version != gradle_jvm)
        .count();
    format!(
        "{} toolchain(s), {differing} differs from Gradle JVM {gradle_jvm}",
        toolchains.len()
    )
}

/// Major Java version from `java -version` or `javac -version` output.
///
/// Handles the modern `"17.0.9"` form and the old `"1.8.0_392"` scheme, which
/// means Java 8. Lines that carry no version are ignored.
pub fn parse_java_version(output: &str) -> Option<u32> {
    for line in output.lines() {
        let lower = line.to_ascii_lowercase();
        if !(lower.contains("version") || lower.starts_with("javac ") || lower.starts_with("java "))
        {
            continue;
        }
        // The version is the first quoted token, or the last word for the
        // unquoted `javac 21.0.1` form.
        let token = line
            .split('"')
            .nth(1)
            .unwrap_or_else(|| line.split_whitespace().last().unwrap_or(""));
        if let Some(major) = major_from_token(token) {
            return Some(major);
        }
    }
    None
}

/// Major version from a version-like token such as `17.0.9` or `1.8.0_392`.
///
/// The legacy `1.x` spelling means Java x, so `1.8` is 8.
fn major_from_token(token: &str) -> Option<u32> {
    let mut parts = token.split(|ch: char| !ch.is_ascii_digit());
    let first = parts.find_map(|part| part.parse::<u32>().ok())?;
    if first == 1 {
        if let Some(second) = parts.find_map(|part| part.parse::<u32>().ok()) {
            return Some(second);
        }
    }
    Some(first)
}

/// Major version from a JDK installation path, e.g. `jdk-17.0.9` -> 17.
///
/// Only the last path segment is read. A path without a version returns
/// `None` instead of guessing.
pub fn version_from_path(path: &str) -> Option<u32> {
    let segment = path.rsplit(['\\', '/']).find(|part| !part.is_empty())?;
    major_from_token(segment)
}

/// Combined toolchain view for one task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    pub chosen: Option<Toolchain>,
    pub gradle_jvm: u32,
    /// True when the chosen toolchain compiles on another JDK.
    pub differs: bool,
    /// `describe` of the chosen toolchain, or the Gradle JVM line.
    pub description: String,
    pub summary: String,
}

/// Build the report shown next to a task's build script.
pub fn report(build_scripts: &str, gradle_jvm: u32) -> Report {
    let toolchains = parse(build_scripts);
    let chosen = chosen(&toolchains, gradle_jvm).cloned();
    let differs = differs(chosen.as_ref(), gradle_jvm);
    let description = match &chosen {
        Some(toolchain) => describe(toolchain, gradle_jvm),
        None => format!("Java {gradle_jvm} (Gradle JVM)"),
    };
    Report {
        chosen,
        gradle_jvm,
        differs,
        description,
        summary: summary(&toolchains, gradle_jvm),
    }
}

/// Match the version-selecting declarations this IDE understands.
fn declaration(line: &str) -> Option<(&'static str, u32)> {
    // Order matters only for readability: the markers are mutually exclusive
    // on a real Gradle line, and each maps to a single language.
    if let Some(version) = number_after(line, "jvmToolchain(") {
        return Some(("kotlin", version));
    }
    if let Some(version) = number_after(line, "JavaLanguageVersion.of(") {
        return Some(("java", version));
    }
    // `compilerOptions.jvmTarget` belongs to the Kotlin compiler; Java's
    // equivalent is `options.release` or the source/target compatibility pair.
    if let Some(version) = number_after(line, "jvmTarget") {
        return Some(("kotlin", version));
    }
    if let Some(version) = number_after(line, "JavaVersion.VERSION_") {
        return Some(("java", version));
    }
    None
}

/// First run of digits following `marker`, e.g. 17 in `jvmToolchain(17)`.
fn number_after(text: &str, marker: &str) -> Option<u32> {
    let rest = &text[text.find(marker)? + marker.len()..];
    let digits: String = rest
        .chars()
        .skip_while(|c| !c.is_ascii_digit())
        .take_while(|c| c.is_ascii_digit())
        .collect();
    digits.parse().ok()
}

/// Vendor constant after `JvmVendorSpec.`, e.g. `ADOPTIUM`.
fn vendor_after(line: &str) -> Option<String> {
    let marker = "JvmVendorSpec.";
    let rest = &line[line.find(marker)? + marker.len()..];
    let name: String = rest
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect();
    if name.is_empty() {
        None
    } else {
        Some(name)
    }
}

/// Drop a trailing `//` comment so commented-out declarations stay ignored.
fn strip_comment(line: &str) -> &str {
    match line.find("//") {
        Some(index) => &line[..index],
        None => line,
    }
}

/// Keep the first declaration for each (language, version) pair.
fn dedupe(entries: Vec<Toolchain>) -> Vec<Toolchain> {
    let mut unique: Vec<Toolchain> = Vec::new();
    for entry in entries {
        let seen = unique
            .iter()
            .any(|kept| kept.language == entry.language && kept.version == entry.version);
        if !seen {
            unique.push(entry);
        }
    }
    unique
}

/// Display name for a toolchain language.
fn language_name(toolchain: &Toolchain) -> &'static str {
    match toolchain.language.as_str() {
        "kotlin" => "Kotlin",
        _ => "Java",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn first(text: &str) -> Toolchain {
        parse(text).remove(0)
    }

    #[test]
    fn parses_kotlin_jvm_toolchain() {
        let toolchain = first("kotlin {\n    jvmToolchain(17)\n}\n");
        assert_eq!(toolchain.language, "kotlin");
        assert_eq!(toolchain.version, 17);
        assert_eq!(toolchain.vendor, None);
        assert_eq!(toolchain.path, None);
    }

    #[test]
    fn parses_java_toolchain() {
        let text = "java {\n    toolchain {\n        languageVersion = JavaLanguageVersion.of(21)\n    }\n}";
        let toolchain = first(text);
        assert_eq!(toolchain.language, "java");
        assert_eq!(toolchain.version, 21);
    }

    #[test]
    fn parses_jvm_target() {
        let text = "kotlin {\n    compilerOptions {\n        jvmTarget = \"17\"\n    }\n}";
        let toolchain = first(text);
        assert_eq!(toolchain.language, "kotlin");
        assert_eq!(toolchain.version, 17);
    }

    #[test]
    fn parses_source_compatibility() {
        let toolchain =
            first("compileOptions {\n    sourceCompatibility = JavaVersion.VERSION_11\n}");
        assert_eq!(toolchain.language, "java");
        assert_eq!(toolchain.version, 11);
    }

    #[test]
    fn parses_vendor() {
        let text = "java {\n    toolchain {\n        languageVersion = JavaLanguageVersion.of(17)\n        vendor = JvmVendorSpec.ADOPTIUM\n    }\n}";
        let found = parse(text);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].vendor.as_deref(), Some("ADOPTIUM"));
    }

    #[test]
    fn dedupes_by_language_and_version() {
        let text = "kotlin { jvmToolchain(17) }\ncompilerOptions.jvmTarget = \"17\"\njava { toolchain { languageVersion = JavaLanguageVersion.of(21) } }";
        let found = parse(text);
        assert_eq!(found.len(), 2);
        assert_eq!(
            (found[0].language.as_str(), found[0].version),
            ("kotlin", 17)
        );
        assert_eq!((found[1].language.as_str(), found[1].version), ("java", 21));
    }

    #[test]
    fn ignores_commented_out_declarations() {
        assert!(parse("// jvmToolchain(8)\n").is_empty());
    }

    #[test]
    fn chooses_java_over_kotlin() {
        let text = "kotlin { jvmToolchain(17) }\njava { toolchain { languageVersion = JavaLanguageVersion.of(21) } }";
        let found = parse(text);
        let picked = chosen(&found, 21).expect("a toolchain");
        assert_eq!(picked.language, "java");
        assert_eq!(picked.version, 21);
    }

    #[test]
    fn chooses_none_when_empty() {
        assert!(chosen(&[], 21).is_none());
    }

    #[test]
    fn differs_when_versions_disagree() {
        let toolchain = first("jvmToolchain(17)");
        assert!(differs(Some(&toolchain), 21));
        assert!(!differs(Some(&toolchain), 17));
        assert!(!differs(None, 21));
    }

    #[test]
    fn describes_differing_and_equal() {
        let toolchain =
            first("java { toolchain { languageVersion = JavaLanguageVersion.of(17) } }");
        assert_eq!(
            describe(&toolchain, 21),
            "Java 17 (toolchain), Gradle runs on 21"
        );
        assert_eq!(describe(&toolchain, 17), "Java 17 (Gradle JVM)");
    }

    #[test]
    fn summarizes_counts() {
        let text = "kotlin { jvmToolchain(17) }\njava { toolchain { languageVersion = JavaLanguageVersion.of(21) } }";
        let found = parse(text);
        assert_eq!(
            summary(&found, 21),
            "2 toolchain(s), 1 differs from Gradle JVM 21"
        );
    }

    #[test]
    fn handles_empty_input() {
        assert!(parse("").is_empty());
        assert_eq!(
            summary(&[], 21),
            "0 toolchain(s), 0 differs from Gradle JVM 21"
        );
    }

    #[test]
    fn parses_java_versions_from_common_outputs() {
        assert_eq!(
            parse_java_version("openjdk version \"17.0.9\" 2023-10-17"),
            Some(17)
        );
        assert_eq!(parse_java_version("java version \"1.8.0_392\""), Some(8));
        assert_eq!(parse_java_version("javac 21.0.1"), Some(21));
        assert_eq!(parse_java_version("openjdk version \"21\""), Some(21));
        assert_eq!(
            parse_java_version("OpenJDK Runtime Environment (build 17.0.9+9)"),
            None
        );
        assert_eq!(parse_java_version(""), None);
    }

    #[test]
    fn report_names_a_differing_toolchain() {
        let text = "java { toolchain { languageVersion = JavaLanguageVersion.of(17) } }";
        let report = report(text, 21);
        assert!(report.differs);
        assert_eq!(report.chosen.unwrap().version, 17);
        assert_eq!(report.description, "Java 17 (toolchain), Gradle runs on 21");
        assert_eq!(
            report.summary,
            "1 toolchain(s), 1 differs from Gradle JVM 21"
        );
    }

    #[test]
    fn report_without_a_toolchain_uses_the_gradle_jvm() {
        let report = report("", 21);
        assert!(!report.differs);
        assert!(report.chosen.is_none());
        assert_eq!(report.description, "Java 21 (Gradle JVM)");
    }

    #[test]
    fn version_from_a_jdk_path() {
        assert_eq!(
            version_from_path("C:\\Program Files\\Java\\jdk-17"),
            Some(17)
        );
        assert_eq!(version_from_path("C:/Java/jdk-21.0.1"), Some(21));
        assert_eq!(version_from_path("C:\\Java\\jdk1.8.0_392"), Some(8));
        assert_eq!(version_from_path("C:\\Java\\java"), None);
        assert_eq!(version_from_path(""), None);
    }
}
