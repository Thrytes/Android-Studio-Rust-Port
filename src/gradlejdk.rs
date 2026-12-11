//! Which Java installation the Gradle wrapper will run.
//!
//! The wrapper picks a JDK before any build script executes, so a stale
//! `org.gradle.java.home` shows up later as an unrelated compile error.
//! Replaying Gradle's precedence over the two properties files and
//! `JAVA_HOME` lets the IDE show the chosen JDK without starting a daemon.

/// The JDK Gradle would use, plus a label for where the answer came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JdkChoice {
    /// `gradle.properties`, `JAVA_HOME`, `gradle-wrapper.properties` or `PATH`.
    pub source: String,
    /// Installation directory, or `java` for the PATH fallback.
    pub path: String,
}

/// Resolve the JDK Gradle will use, following Gradle's own precedence.
///
/// 1. `org.gradle.java.home` in `gradle.properties` (the daemon JVM).
/// 2. `JAVA_HOME`, which the wrapper script honours.
/// 3. `javaHome` / `java.home` pinned in `gradle-wrapper.properties`.
/// 4. `java` from `PATH`.
pub fn resolve(
    gradle_properties: &str,
    java_home: Option<&str>,
    wrapper_properties: &str,
) -> Option<JdkChoice> {
    if let Some(path) = property(gradle_properties, "org.gradle.java.home").filter(|path| !path.is_empty()) {
        return Some(choice("gradle.properties", path));
    }

    if let Some(home) = java_home.map(str::trim).filter(|home| !home.is_empty()) {
        return Some(choice("JAVA_HOME", home.to_string()));
    }

    // Older wrappers pin `javaHome`, newer ones `java.home`; either wins over PATH.
    for key in ["javaHome", "java.home"] {
        if let Some(path) = property(wrapper_properties, key).filter(|path| !path.is_empty()) {
            return Some(choice("gradle-wrapper.properties", path));
        }
    }

    // Nothing configured: the wrapper launches whatever `java` resolves to.
    // The actual PATH lookup happens when the process starts, not here.
    Some(choice("PATH", "java".to_string()))
}

/// One property from Java-properties style text, such as a Gradle file.
///
/// Values keep their backslashes, so a Windows path like
/// `C:\Program Files\Java\jdk-17` survives unchanged. One pair of surrounding
/// quotes is removed because Gradle accepts quoted paths. As with
/// `java.util.Properties`, the last assignment of a key wins.
pub fn property(text: &str, key: &str) -> Option<String> {
    let mut found = None;
    for line in text.lines() {
        let line = line.trim_start();
        // `#` and `!` both start a comment in Java properties files.
        if line.is_empty() || line.starts_with('#') || line.starts_with('!') {
            continue;
        }
        let (name, value) = split_property(line);
        if name == key {
            found = Some(unquote(value.trim()));
        }
    }
    found
}

/// Human-readable line for a status bar or tooltip.
pub fn describe(choice: &JdkChoice) -> String {
    format!("JDK from {}: {}", choice.source, choice.path)
}

/// Version of the Gradle distribution pinned by `distributionUrl`.
///
/// The URL ends in `gradle-<version>-bin.zip`, so the file name is reduced to
/// the version and the packaging label is dropped. `None` when the wrapper
/// does not pin a distribution.
pub fn wrapper_version(wrapper_properties: &str) -> Option<String> {
    let url = property(wrapper_properties, "distributionUrl")?;
    let file = url.rsplit('/').next()?.trim();
    let stem = file.strip_suffix(".zip").unwrap_or(file);
    let stem = stem.strip_prefix("gradle-").unwrap_or(stem);
    // `8.7-bin`, `8.7-all` or `8.7-rc-1-bin`: the version is everything before
    // the trailing packaging label.
    let version = match stem.rsplit_once('-') {
        Some((version, kind)) if matches!(kind, "bin" | "all" | "src") => version,
        _ => stem,
    };
    if version.is_empty() {
        None
    } else {
        Some(version.to_string())
    }
}

fn choice(source: &str, path: String) -> JdkChoice {
    JdkChoice {
        source: source.to_string(),
        path,
    }
}

/// Split one line at the first unescaped separator, Java style.
///
/// The separator is `=`, `:` or whitespace. After a whitespace separator Java
/// also skips one `=` or `:`, which is why `key = value` works everywhere.
fn split_property(line: &str) -> (&str, &str) {
    let mut escaped = false;
    let mut separator = None;
    for (offset, character) in line.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match character {
            '\\' => escaped = true,
            '=' | ':' => {
                separator = Some((offset, character));
                break;
            }
            character if is_property_space(character) => {
                separator = Some((offset, character));
                break;
            }
            _ => {}
        }
    }

    let Some((offset, separator)) = separator else {
        // A line with no separator is a key with an empty value.
        return (line, "");
    };
    let name = &line[..offset];
    let mut value = &line[offset + separator.len_utf8()..];
    if is_property_space(separator) {
        value = value.trim_start_matches(is_property_space);
        if let Some(first) = value.chars().next() {
            if first == '=' || first == ':' {
                value = &value[first.len_utf8()..];
            }
        }
        value = value.trim_start_matches(is_property_space);
    }
    (name, value)
}

fn is_property_space(character: char) -> bool {
    matches!(character, ' ' | '\t' | '\u{000C}')
}

/// Drop one pair of matching surrounding quotes.
///
/// Backslashes inside stay literal, so a quoted Windows path is not mangled
/// by escape processing it never asked for.
fn unquote(value: &str) -> String {
    let bytes = value.as_bytes();
    if bytes.len() >= 2 {
        let first = bytes[0];
        let last = bytes[bytes.len() - 1];
        if (first == b'"' || first == b'\'') && first == last {
            // Quotes are ASCII, so both cut points are char boundaries.
            return value[1..value.len() - 1].to_string();
        }
    }
    value.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picked(source: &str, path: &str) -> JdkChoice {
        JdkChoice {
            source: source.to_string(),
            path: path.to_string(),
        }
    }

    #[test]
    fn gradle_properties_wins() {
        let gradle = "org.gradle.java.home=C:\\Java\\jdk-17\n";
        let wrapper = "java.home=C:\\Java\\wrapper-jdk\n";
        assert_eq!(
            resolve(gradle, Some("C:\\Java\\env-jdk"), wrapper),
            Some(picked("gradle.properties", "C:\\Java\\jdk-17"))
        );
    }

    #[test]
    fn java_home_fallback() {
        assert_eq!(
            resolve("", Some("C:\\Program Files\\Java\\jdk-17"), "javaHome=C:\\pinned"),
            Some(picked("JAVA_HOME", "C:\\Program Files\\Java\\jdk-17"))
        );
    }

    #[test]
    fn wrapper_entry() {
        let wrapper = "distributionUrl=https\\://services.gradle.org/distributions/gradle-8.7-bin.zip\n\
                       java.home=C:\\Java\\wrapper-jdk\n";
        assert_eq!(
            resolve("", None, wrapper),
            Some(picked("gradle-wrapper.properties", "C:\\Java\\wrapper-jdk"))
        );
    }

    #[test]
    fn java_fallback() {
        assert_eq!(resolve("", None, ""), Some(picked("PATH", "java")));
        // An empty JAVA_HOME is not a JDK, so it is skipped like an absent one.
        assert_eq!(resolve("", Some("  "), ""), Some(picked("PATH", "java")));
    }

    #[test]
    fn quoted_value() {
        let gradle = "org.gradle.java.home=\"C:\\Program Files\\Java\\jdk-17\"\n";
        assert_eq!(
            resolve(gradle, None, ""),
            Some(picked("gradle.properties", "C:\\Program Files\\Java\\jdk-17"))
        );
    }

    #[test]
    fn comment_ignored() {
        let gradle = "# org.gradle.java.home=C:\\Java\\commented\n\
                      ! also a comment\n";
        assert_eq!(property(gradle, "org.gradle.java.home"), None);
        assert_eq!(
            resolve(gradle, Some("C:\\Java\\env-jdk"), ""),
            Some(picked("JAVA_HOME", "C:\\Java\\env-jdk"))
        );
    }

    #[test]
    fn property_lookup() {
        let text = "a=1\nb : two\n  c three\nd=last\n# d=ignored\nd=final\n";
        assert_eq!(property(text, "a").as_deref(), Some("1"));
        assert_eq!(property(text, "b").as_deref(), Some("two"));
        assert_eq!(property(text, "c").as_deref(), Some("three"));
        // java.util.Properties keeps the last assignment of a key.
        assert_eq!(property(text, "d").as_deref(), Some("final"));
        assert_eq!(property(text, "missing"), None);
    }

    #[test]
    fn describe_choice() {
        assert_eq!(
            describe(&picked("JAVA_HOME", "C:\\Program Files\\Java\\jdk-17")),
            "JDK from JAVA_HOME: C:\\Program Files\\Java\\jdk-17"
        );
    }

    #[test]
    fn wrapper_version_from_distribution_url() {
        let stable =
            "distributionUrl=https\\://services.gradle.org/distributions/gradle-8.7-bin.zip\n";
        assert_eq!(wrapper_version(stable).as_deref(), Some("8.7"));

        let rc =
            "distributionUrl=https\\://services.gradle.org/distributions/gradle-9.0-rc-1-all.zip\n";
        assert_eq!(wrapper_version(rc).as_deref(), Some("9.0-rc-1"));

        assert_eq!(wrapper_version("distributionUrl=\n"), None);
    }

    #[test]
    fn empty_inputs_are_none() {
        assert_eq!(property("", "org.gradle.java.home"), None);
        assert_eq!(property("other=value\n", "org.gradle.java.home"), None);
        assert_eq!(wrapper_version(""), None);
    }
}
