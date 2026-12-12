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
        .or_else(|| toolchains.iter().find(|toolchain| toolchain.language == "kotlin"))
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
        let toolchain = first("compileOptions {\n    sourceCompatibility = JavaVersion.VERSION_11\n}");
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
        assert_eq!((found[0].language.as_str(), found[0].version), ("kotlin", 17));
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
        let toolchain = first("java { toolchain { languageVersion = JavaLanguageVersion.of(17) } }");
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
        assert_eq!(summary(&found, 21), "2 toolchain(s), 1 differs from Gradle JVM 21");
    }

    #[test]
    fn handles_empty_input() {
        assert!(parse("").is_empty());
        assert_eq!(summary(&[], 21), "0 toolchain(s), 0 differs from Gradle JVM 21");
    }
}
