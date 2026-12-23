//! NDK version selection.
//!
//! A Gradle project pins its native toolchain with `ndkVersion` in
//! `build.gradle`, while the SDK keeps several NDKs side by side under
//! `<sdk>/ndk/<version>`. This module parses the installed list, reads the pin
//! and resolves it to one directory so the IDE can report exactly which NDK a
//! build will use.

/// One NDK directory found under the SDK's `ndk` folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NdkInstall {
    /// Dotted version, e.g. `25.2.9519653`.
    pub version: String,
    /// Absolute installation directory.
    pub path: String,
}

/// Parse an NDK listing where each line pairs a version with a path.
///
/// The usual order is version first, but path-first lines are accepted too as
/// long as the path itself repeats the version; without that check a stray
/// number in a path could be mistaken for the version. Duplicate versions
/// collapse to one entry and the result is sorted newest first so callers can
/// simply take the first item.
pub fn parse_installs(text: &str) -> Vec<NdkInstall> {
    let mut installs: Vec<NdkInstall> = Vec::new();

    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((version, path)) = split_install_line(line) else {
            continue;
        };

        // The same NDK can be listed twice (merged SDK/NDK output). Keep the
        // first path so the result stays stable, and drop the later duplicate.
        if installs.iter().any(|install| install.version == version) {
            continue;
        }
        installs.push(NdkInstall {
            version: version.to_string(),
            path: path.to_string(),
        });
    }

    installs.sort_by(|left, right| compare_versions(&right.version, &left.version));
    installs
}

/// Split one listing line into `(version, path)`.
fn split_install_line(line: &str) -> Option<(&str, &str)> {
    let first = line.split_whitespace().next()?;
    if is_version(first) {
        // Version first: the rest of the line is the path, spaces included.
        let path = line[first.len()..].trim();
        return (!path.is_empty()).then_some((first, path));
    }

    // Path first: the version is a later token. Search from the right so the
    // version inside the path itself is not picked as the separator.
    let version = line
        .split_whitespace()
        .rev()
        .find(|token| is_version(token))?;
    let start = line.rfind(version)?;
    let path = line[..start].trim();
    if path.is_empty() || !path.contains(version) {
        return None;
    }
    Some((version, path))
}

/// Whether a token is a dotted numeric version such as `25.2.9519653`.
fn is_version(token: &str) -> bool {
    token.contains('.')
        && token
            .split('.')
            .all(|segment| !segment.is_empty() && segment.bytes().all(|byte| byte.is_ascii_digit()))
}

/// Read the NDK pin from `build.gradle` or `build.gradle.kts` text.
///
/// Groovy writes `ndkVersion "..."` and Kotlin writes `ndkVersion = "..."`;
/// both quote styles occur, so all four combinations are accepted. Commented
/// text is ignored: a stale pin in a comment must not select a toolchain.
pub fn pinned(build_gradle: &str) -> Option<String> {
    for line in build_gradle.lines() {
        // Cut line comments so both a commented-out pin and a trailing note
        // after a real assignment are handled the same way.
        let code = line.split("//").next().unwrap_or(line);
        let Some(start) = code.find("ndkVersion") else {
            continue;
        };
        // `myNdkVersion` is a different identifier, so require a boundary.
        if code[..start]
            .chars()
            .last()
            .is_some_and(|ch| ch.is_ascii_alphanumeric() || ch == '_')
        {
            continue;
        }

        let rest = code[start + "ndkVersion".len()..].trim_start();
        let rest = rest.strip_prefix('=').map(str::trim_start).unwrap_or(rest);
        let Some(quote) = rest.chars().next().filter(|ch| matches!(ch, '"' | '\'')) else {
            continue;
        };
        let body = &rest[quote.len_utf8()..];
        let Some(end) = body.find(quote) else {
            continue;
        };
        let version = body[..end].trim();
        if !version.is_empty() {
            return Some(version.to_string());
        }
    }
    None
}

/// Pick the NDK a build should use.
///
/// An explicit pin wins; without one the newest installed version is used,
/// mirroring AGP's own default. The error lists what is available so a missing
/// pin can be fixed without opening the SDK folder.
pub fn resolve<'a>(
    installs: &'a [NdkInstall],
    pinned: Option<&str>,
) -> Result<&'a NdkInstall, String> {
    match pinned {
        Some(version) => installs
            .iter()
            .find(|install| install.version == version)
            .ok_or_else(|| {
                format!(
                    "NDK {version} is not installed; available: {}",
                    available(installs)
                )
            }),
        None => installs
            .iter()
            .max_by(|left, right| compare_versions(&left.version, &right.version))
            .ok_or_else(|| "no NDK installations found".to_string()),
    }
}

/// Installed versions as one comma-separated, newest-first list.
fn available(installs: &[NdkInstall]) -> String {
    if installs.is_empty() {
        return "none".to_string();
    }
    let mut versions: Vec<&str> = installs
        .iter()
        .map(|install| install.version.as_str())
        .collect();
    versions.sort_by(|left, right| compare_versions(right, left));
    versions.join(", ")
}

/// Compare dotted numeric versions segment by segment.
///
/// Segments are compared as numbers, not text, so `25.2.10` is newer than
/// `25.2.9`. A missing segment counts as zero, matching how Gradle treats
/// `25.2` and `25.2.0` as the same version.
pub fn compare_versions(a: &str, b: &str) -> std::cmp::Ordering {
    let left: Vec<u64> = a.split('.').map(segment_value).collect();
    let right: Vec<u64> = b.split('.').map(segment_value).collect();
    for index in 0..left.len().max(right.len()) {
        let left = left.get(index).copied().unwrap_or(0);
        let right = right.get(index).copied().unwrap_or(0);
        match left.cmp(&right) {
            std::cmp::Ordering::Equal => continue,
            other => return other,
        }
    }
    std::cmp::Ordering::Equal
}

/// Numeric value of one version segment; non-numeric text sorts as zero.
fn segment_value(segment: &str) -> u64 {
    segment.trim().parse().unwrap_or(0)
}

/// Contents of `source.properties` for an NDK directory.
pub fn source_properties(version: &str) -> String {
    format!("Pkg.Desc = Android NDK\nPkg.Revision = {version}\n")
}

/// One-line label for an install.
pub fn summary(install: &NdkInstall) -> String {
    format!("NDK {} at {}", install.version, install.path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cmp::Ordering;

    const SDK: &str = r"C:\Android\Sdk\ndk";

    fn install(version: &str) -> NdkInstall {
        NdkInstall {
            version: version.to_string(),
            path: format!("{SDK}\\{version}"),
        }
    }

    #[test]
    fn parses_two_lines_sorted_newest_first() {
        let text = "23.1.7779620  C:\\Android\\Sdk\\ndk\\23.1.7779620\n\
                    25.2.9519653  C:\\Android\\Sdk\\ndk\\25.2.9519653\n";
        assert_eq!(
            parse_installs(text),
            vec![install("25.2.9519653"), install("23.1.7779620")]
        );
    }

    #[test]
    fn dedupes_by_version() {
        let text = "25.2.9519653  C:\\Android\\Sdk\\ndk\\25.2.9519653\n\
                    25.2.9519653  D:\\Other\\ndk\\25.2.9519653\n";
        let installs = parse_installs(text);
        assert_eq!(installs.len(), 1);
        assert_eq!(installs[0].path, r"C:\Android\Sdk\ndk\25.2.9519653");
    }

    #[test]
    fn accepts_path_before_version() {
        let text = "C:\\Android\\Sdk\\ndk\\25.2.9519653  25.2.9519653\n";
        assert_eq!(parse_installs(text), vec![install("25.2.9519653")]);

        // Path-first is only trusted when the path repeats the version.
        assert!(parse_installs("D:\\custom-ndk  25.2.9519653\n").is_empty());
    }

    #[test]
    fn reads_pinned_forms() {
        assert_eq!(
            pinned("android {\n    ndkVersion \"25.2.9519653\"\n}\n").as_deref(),
            Some("25.2.9519653")
        );
        assert_eq!(
            pinned("ndkVersion = \"25.2.9519653\"").as_deref(),
            Some("25.2.9519653")
        );
        assert_eq!(
            pinned("ndkVersion '23.1.7779620'").as_deref(),
            Some("23.1.7779620")
        );
        assert_eq!(
            pinned("ndkVersion = '23.1.7779620'").as_deref(),
            Some("23.1.7779620")
        );
    }

    #[test]
    fn no_pin_is_none() {
        assert_eq!(pinned("android {\n    compileSdk 34\n}\n"), None);
        assert_eq!(pinned("// ndkVersion \"25.2.9519653\""), None);
        assert_eq!(pinned(""), None);
    }

    #[test]
    fn resolves_the_pinned_install() {
        let installs = vec![install("23.1.7779620"), install("25.2.9519653")];
        let found = resolve(&installs, Some("23.1.7779620")).unwrap();
        assert_eq!(found.version, "23.1.7779620");
    }

    #[test]
    fn resolves_the_highest_without_a_pin() {
        let installs = vec![
            install("23.1.7779620"),
            install("25.2.9519653"),
            install("24.0.8215888"),
        ];
        assert_eq!(resolve(&installs, None).unwrap().version, "25.2.9519653");
    }

    #[test]
    fn missing_pin_reports_it_and_the_available_versions() {
        let installs = vec![install("23.1.7779620"), install("25.2.9519653")];
        let error = resolve(&installs, Some("26.1.10909125")).unwrap_err();
        assert!(error.contains("26.1.10909125"), "{error}");
        assert!(error.contains("25.2.9519653"), "{error}");
        assert!(error.contains("23.1.7779620"), "{error}");
    }

    #[test]
    fn compares_versions_numerically() {
        assert_eq!(compare_versions("25.2.10", "25.2.9"), Ordering::Greater);
        assert_eq!(compare_versions("25.2.9", "25.2.10"), Ordering::Less);
        assert_eq!(
            compare_versions("25.2.9519653", "25.2.9519653"),
            Ordering::Equal
        );
        assert_eq!(compare_versions("25.2", "25.2.0"), Ordering::Equal);
        assert_eq!(compare_versions("26.0.0", "25.9.9"), Ordering::Greater);
    }

    #[test]
    fn writes_source_properties() {
        assert_eq!(
            source_properties("25.2.9519653"),
            "Pkg.Desc = Android NDK\nPkg.Revision = 25.2.9519653\n"
        );
    }

    #[test]
    fn summarizes_an_install() {
        assert_eq!(
            summary(&install("25.2.9519653")),
            r"NDK 25.2.9519653 at C:\Android\Sdk\ndk\25.2.9519653"
        );
    }

    #[test]
    fn empty_input_yields_nothing() {
        assert!(parse_installs("").is_empty());
        assert!(parse_installs("   \n\n").is_empty());
        assert_eq!(
            resolve(&[], None).unwrap_err(),
            "no NDK installations found"
        );
        assert!(resolve(&[], Some("25.2.9519653")).is_err());
    }
}
