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
    if let Some(path) =
        property(gradle_properties, "org.gradle.java.home").filter(|path| !path.is_empty())
    {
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

/// One line naming the wrapper and the Java installation it will run.
///
/// This is the acceptance-check line: it always names the installation, and
/// adds the pinned Gradle version when the wrapper properties declare one.
pub fn status(choice: &JdkChoice, wrapper: Option<&str>) -> String {
    let installation = format!("{} (from {})", choice.path, choice.source);
    match wrapper {
        Some(version) => format!("Gradle wrapper {version} will run on {installation}"),
        None => format!("Gradle wrapper will run on {installation}"),
    }
}

/// Property that pins the JDK Gradle runs on.
const JAVA_HOME_KEY: &str = "org.gradle.java.home";

/// JDK installations the selector can offer.
///
/// `JAVA_HOME` comes first, then every detected installation. Entries are
/// trimmed, compared like Windows paths (case and separator insensitive) and
/// deduplicated, so `JAVA_HOME` wins over an identical installed directory.
/// The result is sorted for a stable list.
pub fn candidates(env: Option<&str>, installed: &[String]) -> Vec<String> {
    let mut seen: Vec<String> = Vec::new();
    let mut result = Vec::new();
    for candidate in env.into_iter().chain(installed.iter().map(String::as_str)) {
        let candidate = candidate.trim();
        if candidate.is_empty() {
            continue;
        }
        let key = normalize_path(candidate);
        if seen.contains(&key) {
            continue;
        }
        seen.push(key);
        result.push(candidate.to_string());
    }
    result.sort_by(|left, right| {
        normalize_path(left)
            .cmp(&normalize_path(right))
            .then_with(|| left.cmp(right))
    });
    result
}

/// Use `chosen` as the JDK, labelling the result as a user selection.
///
/// An empty `chosen` keeps the current choice, which is what the dialog does
/// when the selector is cleared.
pub fn select(current: &JdkChoice, chosen: &str) -> JdkChoice {
    let chosen = chosen.trim();
    if chosen.is_empty() {
        return current.clone();
    }
    choice("selected", chosen.to_string())
}

/// One installation offered by the JDK selector.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JdkOption {
    /// Installation directory, or `java` for the PATH fallback.
    pub path: String,
    /// True for the installation the wrapper would run right now.
    pub current: bool,
}

/// Installations the selector offers: the current choice first, then the rest.
///
/// `JAVA_HOME` and discovered installations are deduplicated like Windows
/// paths. The current choice is always included, because a JDK pinned in
/// `gradle.properties` may live outside both lists and must stay selectable
/// (and visibly selected) in the dialog.
pub fn options(current: &JdkChoice, env: Option<&str>, installed: &[String]) -> Vec<JdkOption> {
    let mut paths = candidates(env, installed);
    let current_path = current.path.trim();
    let mut result = Vec::new();
    if !current_path.is_empty() {
        let key = normalize_path(current_path);
        paths.retain(|path| normalize_path(path) != key);
        result.push(JdkOption {
            path: current_path.to_string(),
            current: true,
        });
    }
    result.extend(paths.into_iter().map(|path| JdkOption {
        path,
        current: false,
    }));
    result
}

/// Set `org.gradle.java.home` while keeping every other property line.
///
/// An existing assignment is replaced in place and later duplicates are
/// dropped, matching `java.util.Properties` where the last value wins. A file
/// without the property gets it appended. Original line endings are kept.
pub fn persist(properties: &str, chosen: &str) -> String {
    let chosen = chosen.trim();
    let mut out = String::new();
    let mut replaced = false;
    for line in properties.split_inclusive('\n') {
        if is_java_home_assignment(line_body(line)) {
            if !replaced {
                out.push_str(JAVA_HOME_KEY);
                out.push('=');
                out.push_str(chosen);
                let ending = line_ending(line);
                out.push_str(if ending.is_empty() {
                    default_ending(properties)
                } else {
                    ending
                });
                replaced = true;
            }
        } else {
            out.push_str(line);
        }
    }
    if !replaced {
        let ending = default_ending(properties);
        if !out.is_empty() && !out.ends_with('\n') {
            out.push_str(ending);
        }
        out.push_str(JAVA_HOME_KEY);
        out.push('=');
        out.push_str(chosen);
        out.push_str(ending);
    }
    out
}

/// Drop every `org.gradle.java.home` assignment, leaving the rest untouched.
pub fn remove_pin(properties: &str) -> String {
    let mut out = String::new();
    for line in properties.split_inclusive('\n') {
        if !is_java_home_assignment(line_body(line)) {
            out.push_str(line);
        }
    }
    out
}

/// Whether `org.gradle.java.home` resolves to `expected`.
///
/// The comparison follows Windows path rules: case, separator style and a
/// trailing separator are ignored. An absent or empty pin never matches.
pub fn verify(properties: &str, expected: &str) -> bool {
    let expected = normalize_path(expected);
    if expected.is_empty() {
        return false;
    }
    property(properties, JAVA_HOME_KEY)
        .map(|path| normalize_path(&path) == expected)
        .unwrap_or(false)
}

/// Persist a selector choice and report whether the file now reads it back.
///
/// A non-empty choice is written with [`persist`] and checked with [`verify`].
/// An empty choice clears the pin instead of writing an empty path, and is
/// verified by the absence of the property. This is everything the dialog's
/// Apply button needs: the new text and the result of re-reading it.
pub fn apply_choice(properties: &str, chosen: &str) -> (String, bool) {
    let chosen = chosen.trim();
    if chosen.is_empty() {
        let updated = remove_pin(properties);
        let cleared = property(&updated, JAVA_HOME_KEY).is_none();
        return (updated, cleared);
    }
    let updated = persist(properties, chosen);
    let verified = verify(&updated, chosen);
    (updated, verified)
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
        Some((version, "bin" | "all" | "src")) => version,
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

/// Whether one line assigns `org.gradle.java.home` (comments do not count).
fn is_java_home_assignment(line: &str) -> bool {
    let trimmed = line.trim_start();
    !trimmed.is_empty()
        && !trimmed.starts_with('#')
        && !trimmed.starts_with('!')
        && split_property(trimmed).0 == JAVA_HOME_KEY
}

/// One line without its `\n` or `\r\n` ending.
fn line_body(line: &str) -> &str {
    line.trim_end_matches('\n').trim_end_matches('\r')
}

/// The `\n` or `\r\n` ending of one line, empty for the last line.
fn line_ending(line: &str) -> &str {
    if line.ends_with("\r\n") {
        "\r\n"
    } else if line.ends_with('\n') {
        "\n"
    } else {
        ""
    }
}

/// Line ending new lines should use: CRLF when the file already uses it.
fn default_ending(text: &str) -> &'static str {
    if text.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    }
}

/// Compare Windows paths: case, separator style and trailing separator ignored.
fn normalize_path(path: &str) -> String {
    path.trim()
        .trim_end_matches(['\\', '/'])
        .replace('/', "\\")
        .to_lowercase()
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
            resolve(
                "",
                Some("C:\\Program Files\\Java\\jdk-17"),
                "javaHome=C:\\pinned"
            ),
            Some(picked("JAVA_HOME", "C:\\Program Files\\Java\\jdk-17"))
        );
    }

    #[test]
    fn wrapper_entry() {
        let wrapper =
            "distributionUrl=https\\://services.gradle.org/distributions/gradle-8.7-bin.zip\n\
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
            Some(picked(
                "gradle.properties",
                "C:\\Program Files\\Java\\jdk-17"
            ))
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

    #[test]
    fn candidates_merge_environment_and_installed() {
        let installed = [
            "C:\\Java\\jdk-21".to_string(),
            "c:\\java\\JDK-17".to_string(),
            String::new(),
            "C:\\Java\\jdk-11".to_string(),
        ];
        assert_eq!(
            candidates(Some("C:\\Java\\jdk-17"), &installed),
            vec![
                "C:\\Java\\jdk-11".to_string(),
                "C:\\Java\\jdk-17".to_string(),
                "C:\\Java\\jdk-21".to_string(),
            ]
        );
    }

    #[test]
    fn candidates_treat_windows_path_spellings_as_equal() {
        let installed = ["C:/Java/jdk-17".to_string()];
        assert_eq!(
            candidates(Some("C:\\Java\\jdk-17"), &installed),
            vec!["C:\\Java\\jdk-17".to_string()]
        );
    }

    #[test]
    fn candidates_skip_empty_entries() {
        assert!(candidates(None, &[]).is_empty());
        assert!(candidates(Some("   "), &[String::new()]).is_empty());
    }

    #[test]
    fn select_marks_the_choice_as_selected() {
        let current = picked("JAVA_HOME", "C:\\Java\\jdk-17");
        assert_eq!(
            select(&current, " C:\\Java\\jdk-21 "),
            picked("selected", "C:\\Java\\jdk-21")
        );
    }

    #[test]
    fn select_without_a_path_keeps_the_current_choice() {
        let current = picked("PATH", "java");
        assert_eq!(select(&current, "  "), current);
    }

    #[test]
    fn persist_adds_the_pin() {
        assert_eq!(
            persist("org.gradle.jvmargs=-Xmx2g\n", "C:\\Java\\jdk-21"),
            "org.gradle.jvmargs=-Xmx2g\norg.gradle.java.home=C:\\Java\\jdk-21\n"
        );
        assert_eq!(
            persist("", "C:\\Java\\jdk-21"),
            "org.gradle.java.home=C:\\Java\\jdk-21\n"
        );
    }

    #[test]
    fn persist_replaces_in_place_and_keeps_other_lines() {
        let properties = "# keep me\n\
                          org.gradle.jvmargs=-Xmx2g\n\
                          org.gradle.java.home=C:\\old\n\
                          android.useAndroidX=true\n";
        assert_eq!(
            persist(properties, "C:\\new"),
            "# keep me\n\
             org.gradle.jvmargs=-Xmx2g\n\
             org.gradle.java.home=C:\\new\n\
             android.useAndroidX=true\n"
        );
    }

    #[test]
    fn persist_does_not_touch_comments_and_collapses_duplicates() {
        let properties = "# org.gradle.java.home=C:\\commented\n\
                          org.gradle.java.home=C:\\one\n\
                          org.gradle.java.home=C:\\two\n";
        assert_eq!(
            persist(properties, "C:\\chosen"),
            "# org.gradle.java.home=C:\\commented\norg.gradle.java.home=C:\\chosen\n"
        );
    }

    #[test]
    fn persist_keeps_windows_line_endings() {
        let properties = "a=1\r\norg.gradle.java.home=C:\\old\r\nb=2\r\n";
        assert_eq!(
            persist(properties, "C:\\new"),
            "a=1\r\norg.gradle.java.home=C:\\new\r\nb=2\r\n"
        );
    }

    #[test]
    fn persist_appends_after_a_line_without_a_newline() {
        assert_eq!(
            persist("a=1", "C:\\new"),
            "a=1\norg.gradle.java.home=C:\\new\n"
        );
    }

    #[test]
    fn persist_result_reads_back() {
        let properties = persist("a=1\n", "C:\\Java\\jdk-21");
        assert_eq!(
            property(&properties, "org.gradle.java.home").as_deref(),
            Some("C:\\Java\\jdk-21")
        );
    }

    #[test]
    fn remove_pin_drops_only_the_assignment() {
        let properties = "a=1\n\
                          org.gradle.java.home=C:\\old\n\
                          # org.gradle.java.home=C:\\commented\n\
                          b=2\n";
        assert_eq!(
            remove_pin(properties),
            "a=1\n# org.gradle.java.home=C:\\commented\nb=2\n"
        );
        assert_eq!(remove_pin("a=1\n"), "a=1\n");
        assert_eq!(remove_pin(""), "");
    }

    #[test]
    fn verify_matches_the_resolved_jdk() {
        let properties = "org.gradle.java.home=C:\\Java\\jdk-21\n";
        assert!(verify(properties, "C:\\Java\\jdk-21"));
        // Windows paths are case-insensitive and accept either separator.
        assert!(verify(properties, "c:/java/JDK-21"));
        assert!(!verify(properties, "C:\\Java\\jdk-17"));
        assert!(!verify("", "C:\\Java\\jdk-21"));
        assert!(!verify("org.gradle.java.home=\n", ""));
    }

    #[test]
    fn status_names_the_wrapper_and_the_installation() {
        let choice = picked("JAVA_HOME", "C:\\Java\\jdk-17");
        assert_eq!(
            status(&choice, Some("8.7")),
            "Gradle wrapper 8.7 will run on C:\\Java\\jdk-17 (from JAVA_HOME)"
        );
        assert_eq!(
            status(&choice, None),
            "Gradle wrapper will run on C:\\Java\\jdk-17 (from JAVA_HOME)"
        );
    }

    #[test]
    fn options_put_the_current_choice_first() {
        let installed = ["C:\\Java\\jdk-21".to_string(), "C:/Java/JDK-17".to_string()];
        let current = picked("gradle.properties", "C:\\Java\\jdk-17");
        assert_eq!(
            options(&current, Some("C:\\Java\\jdk-17"), &installed),
            vec![
                JdkOption {
                    path: "C:\\Java\\jdk-17".to_string(),
                    current: true,
                },
                JdkOption {
                    path: "C:\\Java\\jdk-21".to_string(),
                    current: false,
                },
            ]
        );

        // A pinned JDK discovery did not find is still offered and selected.
        let current = picked("gradle.properties", "D:\\SDK\\jbr-17");
        let offered = options(&current, None, &[]);
        assert_eq!(
            offered,
            vec![JdkOption {
                path: "D:\\SDK\\jbr-17".to_string(),
                current: true,
            }]
        );

        // The PATH fallback is a candidate like any other.
        let current = picked("PATH", "java");
        assert_eq!(
            options(&current, None, &[]),
            vec![JdkOption {
                path: "java".to_string(),
                current: true,
            }]
        );
    }

    #[test]
    fn apply_choice_persists_or_clears_and_verifies() {
        let properties = "a=1\norg.gradle.java.home=C:\\old\n";
        let (updated, ok) = apply_choice(properties, " C:\\Java\\jdk-21 ");
        assert!(ok);
        assert_eq!(updated, "a=1\norg.gradle.java.home=C:\\Java\\jdk-21\n");
        assert!(verify(&updated, "C:\\Java\\jdk-21"));

        // An empty choice removes the pin rather than writing an empty path.
        let (cleared, ok) = apply_choice(&updated, "   ");
        assert!(ok);
        assert_eq!(cleared, "a=1\n");
        assert_eq!(property(&cleared, JAVA_HOME_KEY), None);
    }
}
