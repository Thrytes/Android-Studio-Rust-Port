//! Gradle user home resolution (catalog item RS-520).
//!
//! Gradle picks its user home from, in order, the command line (`-g`),
//! `GRADLE_USER_HOME`, the `gradle.user.home` property in `gradle.properties`,
//! or its default (`~/.gradle`). Keeping that precedence in one place lets the
//! IDE show the cache a build will really use, and lets a fixture point at an
//! isolated cache without touching the developer's own.

/// Resolve the effective Gradle user home.
///
/// Precedence is CLI > environment > `gradle.user.home` property > `default`.
/// Blank values are skipped: a set-but-empty variable must not hide a value
/// from a lower-precedence source.
pub fn effective(
    cli: Option<&str>,
    env: Option<&str>,
    gradle_properties: Option<&str>,
    default: &str,
) -> String {
    if let Some(value) = usable(cli) {
        return value.to_string();
    }
    if let Some(value) = usable(env) {
        return value.to_string();
    }
    if let Some(value) = gradle_properties.and_then(user_home_property) {
        return value;
    }
    default.trim().to_string()
}

/// Canonical spelling for display and comparison: forward slashes, no trailing
/// slash. Gradle itself accepts both separators on Windows, but two paths that
/// mean the same directory should compare equal in the UI.
pub fn normalize(path: &str) -> String {
    path.replace('\\', "/").trim_end_matches('/').to_string()
}

/// Reject a home that is empty after trimming; any non-empty path is accepted
/// here because existence is checked later, when the directory is opened.
pub fn validate(path: &str) -> Result<(), String> {
    if path.trim().is_empty() {
        return Err("Gradle home path is empty".to_string());
    }
    Ok(())
}

/// Module cache under a Gradle home.
pub fn cache_dir(home: &str) -> String {
    format!("{}/caches/modules-2", normalize(home))
}

/// Wrapper distribution directory for one Gradle version.
pub fn wrapper_dir(home: &str, version: &str) -> String {
    format!("{}/wrapper/dists/gradle-{version}-bin", normalize(home))
}

/// One-line description of the effective home and its module cache.
pub fn summary(home: &str) -> String {
    format!("Gradle home: {} (cache {})", normalize(home), cache_dir(home))
}

/// Trimmed candidate, or `None` when absent or blank.
fn usable(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|value| !value.is_empty())
}

/// Value of `gradle.user.home` from a properties document, unquoted.
///
/// Only `=` is treated as the separator: a Windows path contains `:`, so
/// splitting on `:` (which Java properties also allows) would cut `C:\cache`
/// in half. Later assignments win, matching `java.util.Properties`.
fn user_home_property(properties: &str) -> Option<String> {
    let mut found = None;
    for line in properties.lines() {
        let line = line.trim();
        // `#` and `!` are the comment markers Gradle inherits from Java.
        if line.is_empty() || line.starts_with('#') || line.starts_with('!') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if key.trim() != "gradle.user.home" {
            continue;
        }
        let value = unquote(value.trim());
        if !value.is_empty() {
            found = Some(value.to_string());
        }
    }
    found
}

/// Strip one matching pair of surrounding single or double quotes.
fn unquote(value: &str) -> &str {
    let bytes = value.as_bytes();
    if bytes.len() >= 2 {
        let first = bytes[0];
        let last = bytes[bytes.len() - 1];
        if (first == b'"' && last == b'"') || (first == b'\'' && last == b'\'') {
            // The outer bytes are ASCII quotes, so the inner slice is a valid
            // UTF-8 boundary even when the value itself is non-ASCII.
            return value[1..value.len() - 1].trim();
        }
    }
    value
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cli_wins() {
        assert_eq!(
            effective(
                Some("D:/cli"),
                Some("D:/env"),
                Some("gradle.user.home=D:/prop"),
                "D:/default"
            ),
            "D:/cli"
        );
    }

    #[test]
    fn env_wins_over_property() {
        assert_eq!(
            effective(None, Some("D:/env"), Some("gradle.user.home=D:/prop"), "D:/default"),
            "D:/env"
        );
    }

    #[test]
    fn property_used() {
        assert_eq!(
            effective(None, None, Some("gradle.user.home=D:/prop"), "D:/default"),
            "D:/prop"
        );
    }

    #[test]
    fn property_parsed_among_other_lines() {
        let properties = "# local settings\norg.gradle.jvmargs=-Xmx2g\ngradle.user.home = D:/cache\n";
        assert_eq!(effective(None, None, Some(properties), "D:/default"), "D:/cache");
    }

    #[test]
    fn default_fallback() {
        assert_eq!(effective(None, None, None, "D:/default"), "D:/default");
    }

    #[test]
    fn property_quoted() {
        assert_eq!(
            effective(None, None, Some(r#"gradle.user.home="C:\cache""#), "D:/default"),
            r"C:\cache"
        );
        assert_eq!(
            effective(None, None, Some("gradle.user.home='D:/other cache'"), "D:/default"),
            "D:/other cache"
        );
    }

    #[test]
    fn normalize_slashes_and_trailing() {
        assert_eq!(normalize(r"C:\gradle\cache\"), "C:/gradle/cache");
        assert_eq!(normalize("D:/gradle-cache/"), "D:/gradle-cache");
        assert_eq!(normalize("D:/gradle-cache"), "D:/gradle-cache");
        assert_eq!(normalize(""), "");
    }

    #[test]
    fn validate_rejects_empty() {
        assert!(validate("").is_err());
        assert!(validate("   ").is_err());
        assert!(validate("D:/gradle-cache").is_ok());
    }

    #[test]
    fn cache_dir_joins_modules() {
        assert_eq!(cache_dir("D:/gradle-cache"), "D:/gradle-cache/caches/modules-2");
        assert_eq!(cache_dir(r"D:\gradle-cache\"), "D:/gradle-cache/caches/modules-2");
    }

    #[test]
    fn wrapper_dir_joins_version() {
        assert_eq!(
            wrapper_dir("D:/gradle-cache", "8.7"),
            "D:/gradle-cache/wrapper/dists/gradle-8.7-bin"
        );
    }

    #[test]
    fn summary_names_home_and_cache() {
        assert_eq!(
            summary("D:/gradle-cache"),
            "Gradle home: D:/gradle-cache (cache D:/gradle-cache/caches/modules-2)"
        );
    }

    #[test]
    fn empty_inputs_fall_through() {
        assert_eq!(effective(None, None, None, ""), "");
        assert_eq!(effective(Some("  "), Some(""), None, "D:/default"), "D:/default");
        assert_eq!(
            effective(None, None, Some("gradle.user.home=   "), "D:/default"),
            "D:/default"
        );
    }
}
