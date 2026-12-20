//! Gradle wrapper upgrade (parity item RS-506).
//!
//! The wrapper version lives in `gradle/wrapper/gradle-wrapper.properties`, not
//! in a build script. Gradle owns that file through the `wrapper` task, so this
//! module only parses the properties, plans the new URL and reports what the
//! next `./gradlew` invocation will use.
//!
//! The distribution URL carries both the version and the flavor
//! (`gradle-8.7-bin.zip` vs `gradle-8.7-all.zip`). Upgrading keeps the flavor
//! and drops `distributionSha256Sum`, which hashes one specific archive.

/// The wrapper state read from `gradle-wrapper.properties`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wrapper {
    /// Gradle version from the distribution URL, `""` when the URL is absent.
    pub version: String,
    /// Unescaped `distributionUrl`.
    pub distribution_url: String,
    /// `distributionSha256Sum`, when the archive is pinned.
    pub checksum: Option<String>,
}

/// Read the wrapper properties.
///
/// `distributionUrl` is the only required field: its file name carries the
/// version and the flavor. A missing or empty `distributionSha256Sum` means the
/// archive is not pinned.
pub fn parse(text: &str) -> Wrapper {
    let mut distribution_url = String::new();
    let mut checksum = None;

    for line in text.lines() {
        let line = line.trim();
        // `#` and `!` both start a properties comment.
        if line.is_empty() || line.starts_with('#') || line.starts_with('!') {
            continue;
        }
        let Some((key, value)) = split_property(line) else {
            continue;
        };
        let value = value.trim();
        match key.trim() {
            "distributionUrl" => distribution_url = unescape(value),
            "distributionSha256Sum" if !value.is_empty() => {
                checksum = Some(value.to_string())
            }
            _ => {}
        }
    }

    Wrapper {
        version: version_from_url(&distribution_url),
        distribution_url,
        checksum,
    }
}

/// Move the wrapper to `new_version`.
///
/// The flavor (`-bin` or `-all`) is preserved because it describes the
/// installed wrapper, not the version. The checksum is dropped: it is tied to
/// the archive it was computed from.
pub fn upgrade(wrapper: &Wrapper, new_version: &str) -> Wrapper {
    let flavor = flavor_of(&wrapper.distribution_url);
    Wrapper {
        version: new_version.to_string(),
        distribution_url: rewrite_url(&wrapper.distribution_url, new_version, flavor),
        checksum: None,
    }
}

/// The Gradle task that performs the upgrade, for the user to run.
pub fn command(new_version: &str) -> String {
    format!("./gradlew wrapper --gradle-version {new_version}")
}

/// What the next `./gradlew` invocation will run.
pub fn next_invocation(wrapper: &Wrapper) -> String {
    describe(wrapper)
}

/// One-line wrapper state for the UI.
pub fn summary(wrapper: &Wrapper) -> String {
    let checksum = if wrapper.checksum.is_some() {
        "checksum pinned"
    } else {
        "checksum absent"
    };
    format!("{}, {checksum}", describe(wrapper))
}

/// Check a version typed by the user before it reaches the URL.
///
/// Gradle releases are `major.minor[.patch]`; release candidates are written
/// `8.0-rc-1` (the `-rc1` spelling also exists).
pub fn validate_version(version: &str) -> Result<(), String> {
    let (numbers, rc) = match version.split_once("-rc") {
        Some((numbers, rc)) => (numbers, Some(rc)),
        None => (version, None),
    };

    let numeric = !numbers.is_empty()
        && numbers
            .split('.')
            .all(|part| !part.is_empty() && part.chars().all(|c| c.is_ascii_digit()));
    if !numeric {
        return Err(format!(
            "`{version}` is not a Gradle version: expected digits and dots"
        ));
    }

    if let Some(rc) = rc {
        // `-rc-1` and `-rc1` are both seen; the number is required.
        let digits = rc.strip_prefix('-').unwrap_or(rc);
        if digits.is_empty() || !digits.chars().all(|c| c.is_ascii_digit()) {
            return Err(format!(
                "`{version}` is not a Gradle version: expected a numeric -rc suffix"
            ));
        }
    }

    Ok(())
}

/// A previewed wrapper upgrade.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    /// State read from the properties text.
    pub current: Wrapper,
    /// State after the upgrade (checksum dropped, flavor kept).
    pub next: Wrapper,
    /// The Gradle task that performs it.
    pub command: String,
    /// `summary` of `next`, i.e. what the next invocation will use.
    pub summary: String,
}

/// Preview upgrading the wrapper to `new_version`.
///
/// Validates the version first, so a typo never reaches the URL or the task
/// command. Nothing is written: the caller runs `command` and re-reads the
/// properties file afterwards.
pub fn plan(text: &str, new_version: &str) -> Result<Plan, String> {
    validate_version(new_version)?;
    let current = parse(text);
    let next = upgrade(&current, new_version);
    Ok(Plan {
        summary: summary(&next),
        command: command(new_version),
        current,
        next,
    })
}

/// `Gradle 8.7 (bin)`, or `Gradle (bin)` when the URL carried no version.
fn describe(wrapper: &Wrapper) -> String {
    let flavor = flavor_of(&wrapper.distribution_url);
    if wrapper.version.is_empty() {
        format!("Gradle ({flavor})")
    } else {
        format!("Gradle {} ({flavor})", wrapper.version)
    }
}

/// The archive name inside a distribution URL (`gradle-8.7-bin.zip`).
fn file_name(url: &str) -> &str {
    url.rsplit('/').next().unwrap_or(url)
}

/// `-all` installs sources and docs; everything else behaves like `-bin`.
fn flavor_of(url: &str) -> &'static str {
    if file_name(url).ends_with("-all.zip") {
        "all"
    } else {
        "bin"
    }
}

/// Extract the version from `gradle-<version>-<flavor>.zip`.
fn version_from_url(url: &str) -> String {
    let name = file_name(url);
    let Some(rest) = name.strip_prefix("gradle-") else {
        return String::new();
    };
    let rest = rest.strip_suffix(".zip").unwrap_or(rest);
    // Drop the artifact suffix after the version; a bare version has no known
    // suffix and is kept whole.
    match rest.rsplit_once('-') {
        Some((version, suffix)) if matches!(suffix, "bin" | "all" | "src") => version.to_string(),
        _ => rest.to_string(),
    }
}

/// Replace the archive name while keeping the repository prefix and flavor.
fn rewrite_url(url: &str, version: &str, flavor: &str) -> String {
    let name = file_name(url);
    if !name.starts_with("gradle-") {
        // Not a Gradle distribution: leave the user's URL alone.
        return url.to_string();
    }
    let prefix = &url[..url.len() - name.len()];
    format!("{prefix}gradle-{version}-{flavor}.zip")
}

/// Split `key=value` on the first unescaped separator, as Java properties do.
fn split_property(line: &str) -> Option<(&str, &str)> {
    let mut escaped = false;
    for (index, ch) in line.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' => escaped = true,
            '=' | ':' => return Some((&line[..index], &line[index + 1..])),
            _ => {}
        }
    }
    None
}

/// Undo the properties escaping (`https\://` -> `https://`).
fn unescape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            // A trailing backslash is literal; otherwise the escape just
            // protects the next character (`\:` and `\\` are the common ones).
            match chars.next() {
                Some(next) => out.push(next),
                None => out.push('\\'),
            }
        } else {
            out.push(ch);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const PROPERTIES: &str = r"distributionBase=GRADLE_USER_HOME
distributionPath=wrapper/dists
distributionUrl=https\://services.gradle.org/distributions/gradle-8.7-bin.zip
distributionSha256Sum=544c35d6bd849ae8a5ed0bcea39ba677dc40f49df7d1835561582da2009b961d
zipStoreBase=GRADLE_USER_HOME
zipStorePath=wrapper/dists";

    const ALL_PROPERTIES: &str = r"distributionUrl=https\://services.gradle.org/distributions/gradle-8.7-all.zip";

    #[test]
    fn parses_version_and_flavor() {
        let wrapper = parse(PROPERTIES);
        assert_eq!(wrapper.version, "8.7");
        assert_eq!(
            wrapper.distribution_url,
            "https://services.gradle.org/distributions/gradle-8.7-bin.zip"
        );
        assert_eq!(next_invocation(&wrapper), "Gradle 8.7 (bin)");

        let wrapper = parse(ALL_PROPERTIES);
        assert_eq!(wrapper.version, "8.7");
        assert_eq!(next_invocation(&wrapper), "Gradle 8.7 (all)");
    }

    #[test]
    fn parses_missing_checksum_as_none() {
        assert_eq!(parse(ALL_PROPERTIES).checksum, None);
    }

    #[test]
    fn upgrade_keeps_bin_flavor() {
        let upgraded = upgrade(&parse(PROPERTIES), "9.0");
        assert_eq!(upgraded.version, "9.0");
        assert_eq!(
            upgraded.distribution_url,
            "https://services.gradle.org/distributions/gradle-9.0-bin.zip"
        );
    }

    #[test]
    fn upgrade_keeps_all_flavor() {
        let upgraded = upgrade(&parse(ALL_PROPERTIES), "9.0");
        assert_eq!(
            upgraded.distribution_url,
            "https://services.gradle.org/distributions/gradle-9.0-all.zip"
        );
    }

    #[test]
    fn upgrade_drops_checksum() {
        let wrapper = parse(PROPERTIES);
        assert!(wrapper.checksum.is_some());
        assert_eq!(upgrade(&wrapper, "9.0").checksum, None);
    }

    #[test]
    fn command_runs_the_wrapper_task() {
        assert_eq!(command("9.0"), "./gradlew wrapper --gradle-version 9.0");
    }

    #[test]
    fn next_invocation_reports_version_and_flavor() {
        assert_eq!(next_invocation(&parse(PROPERTIES)), "Gradle 8.7 (bin)");
        assert_eq!(next_invocation(&parse(ALL_PROPERTIES)), "Gradle 8.7 (all)");
    }

    #[test]
    fn validates_gradle_versions() {
        for version in ["8.7", "8.7.0", "10.0", "8.0-rc-1", "8.0-rc1"] {
            assert!(validate_version(version).is_ok(), "{version}");
        }
    }

    #[test]
    fn rejects_malformed_versions() {
        for version in [
            "", "8.", ".7", "8..7", "eight", "8.7-beta", "8.0-rc", "8.0-rc-",
        ] {
            assert!(validate_version(version).is_err(), "{version}");
        }
    }

    #[test]
    fn summarizes_checksum_state() {
        assert_eq!(
            summary(&parse(PROPERTIES)),
            "Gradle 8.7 (bin), checksum pinned"
        );
        assert_eq!(
            summary(&parse(ALL_PROPERTIES)),
            "Gradle 8.7 (all), checksum absent"
        );
    }

    #[test]
    fn plan_validates_and_previews_the_next_invocation() {
        let preview = plan(PROPERTIES, "8.9").unwrap();
        assert_eq!(preview.current.version, "8.7");
        assert_eq!(preview.next.version, "8.9");
        assert!(preview.next.checksum.is_none());
        assert_eq!(preview.command, "./gradlew wrapper --gradle-version 8.9");
        assert!(
            preview.summary.contains("Gradle 8.9 (bin)"),
            "{}",
            preview.summary
        );
        // A bad version is rejected before it reaches the URL or the task.
        assert!(plan(PROPERTIES, "eight").is_err());
        assert!(plan(PROPERTIES, "8.0-rc").is_err());
        let empty = plan("", "8.9").unwrap();
        assert_eq!(empty.current.version, "");
        assert_eq!(empty.next.version, "8.9");
    }
}
