//! Dependency verification metadata for Gradle builds.
//!
//! Gradle records trusted artifact checksums in
//! `gradle/verification-metadata.xml`. When a dependency changes, the build
//! fails with a checksum mismatch that points at a big XML file. This module
//! parses that metadata, compares it with the artifacts actually resolved and
//! produces the short problem list an editor can show next to the build error.

/// One trusted artifact checksum from `verification-metadata.xml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verification {
    /// Group and artifact name, joined as `group:name`.
    pub module: String,
    pub version: String,
    pub sha256: String,
}

/// Read one attribute value from a start tag.
///
/// Attributes are scanned in order instead of searching for `name="`, because
/// Gradle writes them in different orders (and a value may itself contain
/// text that looks like another attribute).
fn attribute(tag: &str, name: &str) -> Option<String> {
    let mut rest = tag;
    while let Some(equals) = rest.find('=') {
        let key = rest[..equals]
            .rsplit(|ch: char| ch.is_whitespace() || ch == '<' || ch == '/')
            .next()
            .unwrap_or("");
        let after_equals = rest[equals + 1..].trim_start();
        let Some(quoted) = after_equals.strip_prefix('"') else {
            rest = &rest[equals + 1..];
            continue;
        };
        let Some(end) = quoted.find('"') else {
            break;
        };
        if key == name {
            return Some(quoted[..end].to_string());
        }
        rest = &quoted[end + 1..];
    }
    None
}

/// Parse `<component>` entries and their `<sha256>` value.
///
/// The result is sorted so callers get a stable list regardless of how the
/// metadata file happens to be ordered.
pub fn parse(text: &str) -> Vec<Verification> {
    let mut out = Vec::new();
    // A component tag is followed by its artifact checksums, so remember it
    // until the first sha256 line consumes it.
    let mut component: Option<(String, String)> = None;
    for line in text.lines() {
        if let Some(start) = line.find("<component") {
            let tag = &line[start..];
            if let (Some(group), Some(name), Some(version)) = (
                attribute(tag, "group"),
                attribute(tag, "name"),
                attribute(tag, "version"),
            ) {
                component = Some((format!("{group}:{name}"), version));
            }
        }
        if let Some(start) = line.find("<sha256") {
            let Some((module, version)) = component.take() else {
                continue;
            };
            if let Some(sha256) = attribute(&line[start..], "value") {
                out.push(Verification {
                    module,
                    version,
                    sha256,
                });
            }
        }
    }
    out.sort_by(|a, b| (&a.module, &a.version, &a.sha256).cmp(&(&b.module, &b.version, &b.sha256)));
    out
}

/// Compare trusted metadata with the artifacts a build resolved.
///
/// `actual` holds `(module, version, sha256)` triples. Every difference is
/// reported as one human-readable line, sorted, so the editor can show all
/// problems at once instead of failing on the first one.
pub fn verify(expected: &[Verification], actual: &[(String, String, String)]) -> Vec<String> {
    let mut problems = Vec::new();
    for trusted in expected {
        let resolved = actual
            .iter()
            .find(|(module, version, _)| *module == trusted.module && *version == trusted.version);
        match resolved {
            Some((_, _, sha256)) if *sha256 != trusted.sha256 => problems.push(format!(
                "changed checksum for {}:{}",
                trusted.module, trusted.version
            )),
            Some(_) => {}
            None => problems.push(format!(
                "missing verification for {}:{}",
                trusted.module, trusted.version
            )),
        }
    }
    // Anything resolved but not trusted is just as suspicious as a mismatch:
    // it means a new dependency appeared without being reviewed.
    for (module, version, _) in actual {
        if !expected
            .iter()
            .any(|trusted| trusted.module == *module && trusted.version == *version)
        {
            problems.push(format!("unexpected artifact {module}:{version}"));
        }
    }
    problems.sort();
    problems
}

/// Command that regenerates the metadata after a reviewed dependency change.
pub fn generate_command(mode: &str) -> String {
    let mut command = String::from("./gradlew --write-verification-metadata sha256 help");
    if !mode.is_empty() {
        command.push(' ');
        command.push_str(mode);
    }
    command
}

/// Parse `module:version sha256` lines, e.g. from a build log or checksum file.
pub fn parse_checksums(text: &str) -> Vec<(String, String, String)> {
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.split_whitespace();
        let (Some(coordinate), Some(sha256)) = (parts.next(), parts.next()) else {
            continue;
        };
        // A coordinate is group:name:version; without two colons it is not a
        // dependency and must not be misread as module + version.
        if coordinate.matches(':').count() < 2 {
            continue;
        }
        let Some((module, version)) = coordinate.rsplit_once(':') else {
            continue;
        };
        out.push((module.to_string(), version.to_string(), sha256.to_string()));
    }
    out
}

/// One-line status for the build output or an editor banner.
pub fn summary(expected: &[Verification], problems: &[String]) -> String {
    format!(
        "{} verified artifact(s), {} problem(s)",
        expected.len(),
        problems.len()
    )
}

/// One artifact that failed Gradle's dependency verification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    /// `group:name` of the artifact; empty when the line named none.
    pub module: String,
    pub version: String,
    /// Checksum recorded in the metadata, when the line printed it.
    pub expected: Option<String>,
    /// Checksum of the resolved artifact, when the line printed it.
    pub actual: Option<String>,
    /// The failure line, trimmed, for display.
    pub reason: String,
}

/// The `(group:name:version)` component named by an artifact line, if any.
///
/// Gradle writes it in parentheses after the file name, e.g.
/// `- On artifact core-1.9.0.aar (androidx.core:core:1.9.0) in repository`.
fn component_in(line: &str) -> Option<(String, String)> {
    let start = line.rfind('(')?;
    let end = line[start..].find(')')? + start;
    let text = line[start + 1..end].trim();
    let (module, version) = text.rsplit_once(':')?;
    if module.is_empty() || version.is_empty() || !module.contains(':') {
        return None;
    }
    Some((module.to_string(), version.to_string()))
}

/// Long hex runs in a line, in order. Short numbers such as a version are not
/// digests, so anything under 32 hex digits is ignored.
fn hex_digests(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    for ch in line.chars() {
        if ch.is_ascii_hexdigit() {
            current.push(ch);
        } else {
            if current.len() >= 32 {
                out.push(current.clone());
            }
            current.clear();
        }
    }
    if current.len() >= 32 {
        out.push(current);
    }
    out
}

/// Parse the artifact failures Gradle prints when verification rejects a build.
///
/// The block is free-form and differs between Gradle versions, so this tracks
/// the last `(group:name:version)` component and attaches the following
/// checksum lines to it. Digests are taken in printed order: Gradle writes the
/// expected value before the actual one ("expected X but was Y"). Lines that
/// name no artifact are still kept with an empty module so nothing is hidden.
pub fn parse_failures(output: &str) -> Vec<Failure> {
    let mut failures = Vec::new();
    let mut component: Option<(String, String)> = None;
    for raw in output.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(found) = component_in(line) {
            component = Some(found);
        }
        let lower = line.to_ascii_lowercase();
        let relevant = lower.contains("checksum")
            || lower.contains("not trusted")
            || lower.contains("failed verification");
        if !relevant {
            continue;
        }
        let digests = hex_digests(line);
        if digests.is_empty() && !lower.contains("not trusted") && component.is_none() {
            continue;
        }
        let (module, version) = component.clone().unwrap_or_default();
        let (expected, actual) = match digests.len() {
            0 => (None, None),
            1 => (None, digests.first().cloned()),
            _ => (digests.first().cloned(), digests.get(1).cloned()),
        };
        failures.push(Failure {
            module,
            version,
            expected,
            actual,
            reason: line.to_string(),
        });
    }
    failures
}

/// One-line overview of parsed verification failures.
pub fn failures_summary(failures: &[Failure]) -> String {
    if failures.is_empty() {
        return "no verification failure".to_string();
    }
    let names = failures
        .iter()
        .map(|failure| {
            if failure.module.is_empty() {
                failure.reason.clone()
            } else {
                format!("{}:{}", failure.module, failure.version)
            }
        })
        .collect::<Vec<_>>()
        .join(", ");
    format!("{} verification failure(s): {names}", failures.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    const TWO_COMPONENTS: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<verification-metadata>
  <components>
    <component group="androidx.core" name="core" version="1.12.0">
      <sha256 value="aaa"/>
    </component>
    <component group="com.google.guava" name="guava" version="32.0.0">
      <sha256 value="bbb"/>
    </component>
  </components>
</verification-metadata>"#;

    fn trusted(module: &str, version: &str, sha256: &str) -> Verification {
        Verification {
            module: module.to_string(),
            version: version.to_string(),
            sha256: sha256.to_string(),
        }
    }

    #[test]
    fn parses_two_components() {
        let parsed = parse(TWO_COMPONENTS);
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].module, "androidx.core:core");
        assert_eq!(parsed[0].version, "1.12.0");
        assert_eq!(parsed[0].sha256, "aaa");
        assert_eq!(parsed[1].module, "com.google.guava:guava");
        assert_eq!(parsed[1].sha256, "bbb");
    }

    #[test]
    fn parses_sha256_attribute_in_any_order() {
        let xml = r#"<component version="1.12.0" name="core" group="androidx.core">
  <sha256 origin="Generated by Gradle" value="abc123"/>
</component>"#;
        let parsed = parse(xml);
        assert_eq!(
            parsed,
            vec![trusted("androidx.core:core", "1.12.0", "abc123")]
        );
    }

    #[test]
    fn verifies_changed_checksum() {
        let expected = vec![trusted("androidx.core:core", "1.12.0", "aaa")];
        let actual = vec![(
            "androidx.core:core".to_string(),
            "1.12.0".to_string(),
            "bbb".to_string(),
        )];
        assert_eq!(
            verify(&expected, &actual),
            vec!["changed checksum for androidx.core:core:1.12.0"]
        );
    }

    #[test]
    fn verifies_missing_artifact() {
        let expected = vec![trusted("androidx.core:core", "1.12.0", "aaa")];
        assert_eq!(
            verify(&expected, &[]),
            vec!["missing verification for androidx.core:core:1.12.0"]
        );
    }

    #[test]
    fn verifies_unexpected_artifact() {
        let actual = vec![(
            "com.google.guava:guava".to_string(),
            "32.0.0".to_string(),
            "ccc".to_string(),
        )];
        assert_eq!(
            verify(&[], &actual),
            vec!["unexpected artifact com.google.guava:guava:32.0.0"]
        );
    }

    #[test]
    fn verifies_matching_artifact_without_problems() {
        let expected = vec![trusted("androidx.core:core", "1.12.0", "aaa")];
        let actual = vec![(
            "androidx.core:core".to_string(),
            "1.12.0".to_string(),
            "aaa".to_string(),
        )];
        assert!(verify(&expected, &actual).is_empty());
    }

    #[test]
    fn generates_regeneration_command() {
        assert_eq!(
            generate_command(""),
            "./gradlew --write-verification-metadata sha256 help"
        );
        assert_eq!(
            generate_command("--dry-run"),
            "./gradlew --write-verification-metadata sha256 help --dry-run"
        );
    }

    #[test]
    fn parses_checksum_lines() {
        let text = "# resolved artifacts\nandroidx.core:core:1.12.0 abc123\ncom.google.guava:guava:32.0.0 def456\n";
        assert_eq!(
            parse_checksums(text),
            vec![
                (
                    "androidx.core:core".to_string(),
                    "1.12.0".to_string(),
                    "abc123".to_string()
                ),
                (
                    "com.google.guava:guava".to_string(),
                    "32.0.0".to_string(),
                    "def456".to_string()
                ),
            ]
        );
    }

    #[test]
    fn summarizes_counts() {
        let expected: Vec<Verification> = (0..12)
            .map(|index| trusted(&format!("group:artifact{index}"), "1.0", "aaa"))
            .collect();
        let problems = vec!["changed checksum for androidx.core:core:1.12.0".to_string()];
        assert_eq!(
            summary(&expected, &problems),
            "12 verified artifact(s), 1 problem(s)"
        );
    }

    #[test]
    fn parses_empty_xml() {
        assert!(parse("").is_empty());
        assert!(parse("<verification-metadata/>").is_empty());
    }

    const FAILED_BUILD: &str = "\
> Task :app:checkDebugRuntimeClasspath
Dependency verification failed for configuration ':app:debugRuntimeClasspath'
One artifact failed verification of 1 artifact(s) checked.
- On artifact core-1.9.0.aar (androidx.core:core:1.9.0) in repository 'Google':
  > Checksum failed: expected 'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa' but was 'bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb'
";

    #[test]
    fn parses_a_checksum_failure_with_its_component() {
        let failures = parse_failures(FAILED_BUILD);
        assert_eq!(failures.len(), 1);
        let failure = &failures[0];
        assert_eq!(failure.module, "androidx.core:core");
        assert_eq!(failure.version, "1.9.0");
        assert_eq!(failure.expected.as_deref(), Some("a".repeat(64).as_str()));
        assert_eq!(failure.actual.as_deref(), Some("b".repeat(64).as_str()));
        assert!(failure.reason.contains("Checksum failed"));
        assert_eq!(
            failures_summary(&failures),
            "1 verification failure(s): androidx.core:core:1.9.0"
        );
    }

    #[test]
    fn failure_without_a_component_is_still_reported() {
        let output = "artifact com.example:lib:1.0 is not trusted";
        let failures = parse_failures(output);
        assert_eq!(failures.len(), 1);
        assert!(failures[0].module.is_empty());
        assert!(failures[0].reason.contains("not trusted"));
        assert_eq!(parse_failures("BUILD SUCCESSFUL").len(), 0);
        assert_eq!(failures_summary(&[]), "no verification failure");
    }

    #[test]
    fn hex_digests_ignore_versions_and_short_runs() {
        assert_eq!(
            hex_digests("expected 'deadbeef' but was '0123456789abcdef0123456789abcdef'"),
            vec!["0123456789abcdef0123456789abcdef"]
        );
        assert!(hex_digests("version 1.9.0").is_empty());
    }
}
